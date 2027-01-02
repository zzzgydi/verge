use cell_ui::{
    Button as CellButton, ButtonVariant, Empty, EmptySize, Icon as CellIcon, Look, TwExt as _,
    TwSurfaceExt as _, palette as c,
    theme::{ink, ink_alpha, is_dark},
    tip,
    tokens::{icon as I, radius, role::line, space, style},
};
use gpui_kit::component::{h_flex, scroll::ScrollableElement as _, v_flex};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::rc::Rc;
#[cfg(not(test))]
use std::time::Instant;

use crate::{
    appearance::metrics,
    domain::{Connection, ConnectionPinCandidates},
    format,
    i18n::{Lang, tr},
    ui::UiAction,
    view::MainView,
};

use super::{
    ConnectionGroup, ConnectionOutboundKind, ConnectionSelection, ConnectionTab,
    cards::{
        bandwidth_share_bar, connection_host_port, connection_rule, connection_target,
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
        group: Rc<ConnectionGroup>,
        rep_connection: Option<Box<Connection>>,
        tab: ConnectionTab,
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
    let hairline = ink(c::HAIRLINE, cx);
    let subject = {
        let table = view.connections_table.read(cx);
        let d = table.delegate();
        match d.selected.as_ref() {
            Some(ConnectionSelection::Group(key)) => {
                if let Some(group) = d.card_groups.iter().find(|g| &g.key == key) {
                    let rep_connection = group
                        .representative_entry
                        .and_then(|ix| d.entry(ix))
                        .map(|(conn, _, _)| Box::new(conn.clone()));
                    InspectorSubject::Group {
                        group: Rc::clone(group),
                        rep_connection,
                        tab: d.tab,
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
        } => render_group_inspector(
            view,
            group,
            rep_connection.map(|c| *c),
            tab,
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
            .w_n(width * progress)
            .shrink0()
            .h_full()
            .min_h_0()
            .overflow_hidden()
            .hairline_l(cx)
            .bg_card(cx)
            .child(
                v_flex()
                    .w_n(width)
                    .h_full()
                    .min_h_0()
                    .opacity(progress)
                    .child(inner),
            )
            .into_any_element(),
    )
}

fn render_empty_inspector(lang: Lang, _cx: &App) -> AnyElement {
    v_flex()
        .debug_selector(|| "connections-inspector-empty".into())
        .flex_1()
        .size_full()
        .items_center()
        .justify_center()
        .child(
            Empty::new(tr(lang, "connections.inspector.empty_title"))
                .size(EmptySize::Small)
                .icon(CellIcon::Network)
                .description(tr(lang, "connections.inspector.empty_desc")),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_group_inspector(
    view: &MainView,
    group: Rc<ConnectionGroup>,
    rep_connection: Option<Connection>,
    tab: ConnectionTab,
    lang: Lang,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let is_active = tab == ConnectionTab::Active;
    let pct = (group.share_ratio * 100.0).round() as u32;
    let bar_color = outbound_color(group.outbound, cx);
    let title_tip = group.title.clone();
    let can_pin = group.can_pin && rep_connection.is_some();
    let can_close = is_active && !group.active_ids.is_empty();

    let outbound_value = if let Some(primary_chain) = group.chains.first() {
        let first_hop = primary_chain.split(" → ").next().unwrap_or("");
        let direct = primary_chain.eq_ignore_ascii_case("direct")
            || primary_chain == tr(lang, "connections.direct");
        let is_ts = if let Some(detail) = view.state.proxies.proxies.get(first_hop) {
            crate::domain::is_tailscale_proxy_kind(&detail.kind)
        } else {
            first_hop.eq_ignore_ascii_case(crate::domain::TAILSCALE_PROXY)
        };
        let pill_tone = if direct {
            c::SUCCESS
        } else if is_ts {
            c::WARNING
        } else {
            c::AZURE
        };
        let all_chains_tip = SharedString::from(group.chains.join("\n"));
        let extra = group.chains.len().saturating_sub(1);
        h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .justify_end()
            .gap_n(space::_4)
            .child(inspector_value_pill(
                "insp-group-chain-0".into(),
                primary_chain.clone(),
                all_chains_tip.clone(),
                Some(pill_tone),
                cx,
            ))
            .when(extra > 0, |row| {
                row.child(inspector_overflow_pill(
                    "insp-group-chain-more".into(),
                    extra,
                    all_chains_tip,
                    cx,
                ))
            })
            .into_any_element()
    } else {
        div()
            .type_style(style::CAPTION)
            .muted_fg(cx)
            .child("—")
            .into_any_element()
    };

    let processes_value = if let Some(primary_proc) = group.processes.first() {
        let all_procs_tip = SharedString::from(group.processes.join(", "));
        let extra = group.processes.len().saturating_sub(1);
        h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .justify_end()
            .gap_n(space::_4)
            .child(inspector_value_pill(
                "insp-group-proc-0".into(),
                primary_proc.clone(),
                all_procs_tip.clone(),
                None,
                cx,
            ))
            .when(extra > 0, |row| {
                row.child(inspector_overflow_pill(
                    "insp-group-proc-more".into(),
                    extra,
                    all_procs_tip,
                    cx,
                ))
            })
            .into_any_element()
    } else {
        div()
            .type_style(style::CAPTION)
            .muted_fg(cx)
            .child(tr(lang, "connections.unknown_process"))
            .into_any_element()
    };

    v_flex()
        .debug_selector(|| "connections-inspector-group".into())
        .flex_1()
        .size_full()
        .min_h_0()
        .child(
            v_flex()
                .debug_selector(|| "connections-inspector-group-header".into())
                .shrink0()
                .pxy(space::_16, space::_12)
                .gap_n(space::_6)
                .border_b_1()
                .border_color(hairline)
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_n(space::_8)
                        .child(
                            div()
                                .type_style(style::CAPTION_MEDIUM)
                                .muted_fg(cx)
                                .child(tr(lang, "connections.inspector.group_eyebrow")),
                        )
                        .child(outbound_badge(group.outbound, lang, cx)),
                )
                .child(
                    div()
                        .id("inspector-group-title")
                        .w_full()
                        .truncate_line()
                        .type_style(style::TITLE)
                        .fg(cx)
                        .child(group.title.clone())
                        .tooltip(tip(title_tip)),
                ),
        )
        .child(
            div()
                .shrink0()
                .pxy(space::_12, space::_10)
                .border_b_1()
                .border_color(hairline)
                .child(
                    v_flex()
                        .debug_selector(|| "connections-inspector-metrics".into())
                        .w_full()
                        .pxy(space::_12, space::_10)
                        .gap_n(space::_8)
                        .child(inspector_metric_row(
                            "connections-inspector-live-speed",
                            tr(lang, "connections.inspector.live_speed"),
                            live_speed_value(is_active, group.upload_rate, group.download_rate, cx),
                            cx,
                        ))
                        .child(inspector_metric_row(
                            "connections-inspector-total-traffic",
                            tr(lang, "connections.summary.total"),
                            div()
                                .type_style(style::LABEL_MEDIUM.tabular())
                                .mono()
                                .fg(cx)
                                .child(format::bytes(group.upload.saturating_add(group.download)))
                                .into_any_element(),
                            cx,
                        ))
                        .child(inspector_metric_row(
                            "connections-inspector-share",
                            tr(lang, "connections.inspector.share"),
                            h_flex()
                                .items_center()
                                .gap_n(space::_8)
                                .child(bandwidth_share_bar(
                                    group.share_ratio,
                                    bar_color,
                                    Some(56.),
                                    cx,
                                ))
                                .child(
                                    div()
                                        .type_style(style::LABEL_MEDIUM.tabular())
                                        .mono()
                                        .fg(cx)
                                        .child(format!("{pct}%")),
                                )
                                .into_any_element(),
                            cx,
                        ))
                        .hairline_card(radius::CARD, c::MUTED, cx),
                ),
        )
        .child(
            v_flex()
                .id("connections-inspector-group-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .pxy(space::_16, space::_12)
                .gap_n(space::_12)
                .child(inspector_meta_row(
                    "connections-inspector-outbounds",
                    tr(lang, "connections.inspector.outbounds"),
                    outbound_value,
                    cx,
                ))
                .child(inspector_meta_row(
                    "connections-inspector-processes",
                    tr(lang, "connections.inspector.processes"),
                    processes_value,
                    cx,
                ))
                .child(inspector_section(
                    "connections-inspector-rules",
                    tr(lang, "connections.inspector.rules"),
                    if group.rules.is_empty() {
                        div()
                            .type_style(style::CAPTION)
                            .muted_fg(cx)
                            .child("—")
                            .into_any_element()
                    } else {
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .pxy(space::_10, space::_8)
                            .gap_n(space::_4)
                            .children(group.rules.iter().map(|rule| {
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .type_style(style::CAPTION)
                                    .mono()
                                    .fg(cx)
                                    .whitespace_normal()
                                    .child(rule.clone())
                            }))
                            .hairline_card(radius::CARD, c::MUTED, cx)
                            .into_any_element()
                    },
                    cx,
                )),
        )
        .when(can_pin || can_close, |panel| {
            let add_route_label = tr(lang, "connections.inspector.add_route");
            let close_group_label = tr(lang, "connections.inspector.close_group");
            panel.child(
                h_flex()
                    .debug_selector(|| "connections-inspector-actions".into())
                    .shrink0()
                    .w_full()
                    .p_n(space::_12)
                    .gap_n(space::_8)
                    .items_center()
                    .border_t_1()
                    .border_color(hairline)
                    .when(can_pin, |actions| {
                        let conn = rep_connection.unwrap();
                        let view_pin = cx.entity().downgrade();
                        actions.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .debug_selector(|| "connections-inspector-pin".into())
                                .child(
                                    inspector_action_button(
                                        "connections-inspector-pin",
                                        CellIcon::Plus,
                                        add_route_label,
                                        true,
                                    )
                                    .on_click(move |_, window, cx| {
                                        let _ = view_pin.update(cx, |view, cx| {
                                            view.open_pin_route_dialog(conn.clone(), window, cx);
                                        });
                                    }),
                                ),
                        )
                    })
                    .when(can_close, |actions| {
                        let view_close = cx.entity().downgrade();
                        let active_ids = group.active_ids.clone();
                        actions.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .debug_selector(|| "connections-inspector-close-group".into())
                                .child(
                                    inspector_action_button(
                                        "connections-inspector-close-group",
                                        CellIcon::Close,
                                        close_group_label,
                                        false,
                                    )
                                    .on_click(move |_, _, cx| {
                                        let _ = view_close.update(cx, |view, cx| {
                                            view.close_connection_group(&active_ids, cx);
                                        });
                                    }),
                                ),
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
    let duration = match closed_at {
        Some(end) => format::elapsed_between(&connection.start, end),
        None => format::elapsed_since(&connection.start),
    };
    let route_nodes: Vec<String> = if connection.chains.is_empty() {
        vec![tr(lang, "connections.direct").into()]
    } else {
        connection.chains.iter().rev().cloned().collect()
    };
    let route_text = route_nodes.join(" → ");
    let can_pin = !ConnectionPinCandidates::from_connection(&connection).is_empty();
    let pin_conn = connection.clone();
    let close_id = connection.id.clone();
    let (up_rate, down_rate) = rate;

    let outbound_tone = match outbound {
        ConnectionOutboundKind::Proxy => c::AZURE,
        ConnectionOutboundKind::Direct => c::SUCCESS,
        ConnectionOutboundKind::Tailscale => c::WARNING,
    };

    let process_value = if connection.process.is_empty() {
        div()
            .type_style(style::CAPTION)
            .muted_fg(cx)
            .child(tr(lang, "connections.unknown_process"))
            .into_any_element()
    } else {
        inspector_value_pill(
            "insp-conn-process".into(),
            connection.process.clone(),
            connection.process.clone(),
            None,
            cx,
        )
        .into_any_element()
    };

    v_flex()
        .debug_selector(|| "connections-inspector-connection".into())
        .flex_1()
        .size_full()
        .min_h_0()
        .child(
            v_flex()
                .shrink0()
                .pxy(space::_16, space::_12)
                .gap_n(space::_6)
                .border_b_1()
                .border_color(hairline)
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_n(space::_6)
                        .child(
                            h_flex()
                                .items_center()
                                .gap_n(space::_6)
                                .child(
                                    div()
                                        .type_style(style::CAPTION_MEDIUM)
                                        .muted_fg(cx)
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
                        .gap_n(space::_4)
                        .child(
                            div()
                                .id("inspector-conn-title")
                                .flex_1()
                                .truncate_line()
                                .type_style(style::BASE_MEDIUM)
                                .fg(cx)
                                .child(host_port)
                                .tooltip(tip(title_tip)),
                        )
                        .when(!target_copy.is_empty(), |row| {
                            row.child(
                                div()
                                    .id("inspector-copy-target")
                                    .sq(24.)
                                    .centered()
                                    .cursor_pointer()
                                    .tooltip(tip(tr(lang, "connections.copy_target")))
                                    .child(CellIcon::Copy.el(I::SM, ink(c::GLYPH, cx)))
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            target_copy.clone(),
                                        ));
                                    })
                                    .capsule_look(
                                        Look::new()
                                            .hover(ink(c::ACCENT, cx))
                                            .press(ink(c::ACCENT_PRESSED, cx)),
                                    ),
                            )
                        }),
                ),
        )
        .child(
            div()
                .shrink0()
                .pxy(space::_12, space::_10)
                .border_b_1()
                .border_color(hairline)
                .child(
                    v_flex()
                        .debug_selector(|| "connections-inspector-metrics".into())
                        .w_full()
                        .pxy(space::_12, space::_10)
                        .gap_n(space::_8)
                        .child(inspector_metric_row(
                            "connections-inspector-live-speed",
                            tr(lang, "connections.inspector.live_speed"),
                            live_speed_value(is_active, up_rate, down_rate, cx),
                            cx,
                        ))
                        .child(inspector_metric_row(
                            "connections-inspector-total-traffic",
                            tr(lang, "connections.summary.total"),
                            div()
                                .type_style(style::LABEL_MEDIUM.tabular())
                                .mono()
                                .fg(cx)
                                .whitespace_nowrap()
                                .child(format!(
                                    "↑ {} · ↓ {}",
                                    format::bytes(connection.upload),
                                    format::bytes(connection.download)
                                ))
                                .into_any_element(),
                            cx,
                        ))
                        .child(inspector_metric_row(
                            "connections-inspector-duration",
                            tr(lang, "connections.duration"),
                            div()
                                .type_style(style::LABEL_MEDIUM.tabular())
                                .mono()
                                .fg(cx)
                                .child(duration.unwrap_or_else(|| "—".into()))
                                .into_any_element(),
                            cx,
                        ))
                        .hairline_card(radius::CARD, c::MUTED, cx),
                ),
        )
        .child(
            v_flex()
                .id("connections-inspector-conn-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .pxy(space::_16, space::_12)
                .gap_n(space::_12)
                .child(inspector_meta_row(
                    "connections-inspector-route",
                    tr(lang, "connections.route"),
                    inspector_value_pill(
                        "insp-conn-route".into(),
                        route_text.clone(),
                        route_text,
                        Some(outbound_tone),
                        cx,
                    )
                    .into_any_element(),
                    cx,
                ))
                .child(inspector_meta_row(
                    "connections-inspector-process",
                    tr(lang, "connections.col.process"),
                    process_value,
                    cx,
                ))
                .child(inspector_section(
                    "connections-inspector-rules",
                    tr(lang, "connections.col.rule"),
                    div()
                        .w_full()
                        .min_w_0()
                        .pxy(space::_10, space::_8)
                        .type_style(style::CAPTION)
                        .mono()
                        .whitespace_normal()
                        .fg(cx)
                        .child(if rule_text.is_empty() {
                            "—".into()
                        } else {
                            rule_text
                        })
                        .hairline_card(radius::CARD, c::MUTED, cx)
                        .into_any_element(),
                    cx,
                ))
                .child(inspector_section(
                    "connections-inspector-endpoints",
                    tr(lang, "connections.inspector.endpoints"),
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .pxy(space::_10, space::_8)
                        .gap_n(space::_6)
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
                        .hairline_card(radius::CARD, c::MUTED, cx)
                        .into_any_element(),
                    cx,
                )),
        )
        .when(can_pin || (is_active && !close_id.is_empty()), |panel| {
            let add_route_label = tr(lang, "connections.inspector.add_route");
            let close_one_label = tr(lang, "connections.inspector.close_one");
            panel.child(
                h_flex()
                    .debug_selector(|| "connections-inspector-actions".into())
                    .shrink0()
                    .w_full()
                    .p_n(space::_12)
                    .gap_n(space::_8)
                    .items_center()
                    .border_t_1()
                    .border_color(hairline)
                    .when(can_pin, |actions| {
                        let view_pin = cx.entity().downgrade();
                        actions.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .debug_selector(|| "connections-inspector-pin".into())
                                .child(
                                    inspector_action_button(
                                        "connections-inspector-pin",
                                        CellIcon::Plus,
                                        add_route_label,
                                        true,
                                    )
                                    .on_click(move |_, window, cx| {
                                        let _ = view_pin.update(cx, |view, cx| {
                                            view.open_pin_route_dialog(
                                                pin_conn.clone(),
                                                window,
                                                cx,
                                            );
                                        });
                                    }),
                                ),
                        )
                    })
                    .when(is_active && !close_id.is_empty(), |actions| {
                        let view_close = cx.entity().downgrade();
                        actions.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .debug_selector(|| "connections-inspector-close".into())
                                .child(
                                    inspector_action_button(
                                        "connections-inspector-close",
                                        CellIcon::Close,
                                        close_one_label,
                                        false,
                                    )
                                    .on_click(move |_, _, cx| {
                                        let _ = view_close.update(cx, |view, cx| {
                                            view.dispatch(
                                                UiAction::CloseConnection(close_id.clone()),
                                                cx,
                                            );
                                        });
                                    }),
                                ),
                        )
                    }),
            )
        })
        .into_any_element()
}

fn live_speed_value(is_active: bool, up_rate: u64, down_rate: u64, cx: &App) -> AnyElement {
    if !is_active {
        return div()
            .type_style(style::CAPTION.tabular())
            .mono()
            .muted_fg(cx)
            .child("—")
            .into_any_element();
    }
    h_flex()
        .shrink0()
        .items_center()
        .gap_n(space::_4)
        .type_style(style::LABEL_MEDIUM.tabular())
        .mono()
        .child(
            div()
                .whitespace_nowrap()
                .text_color(if up_rate > 0 {
                    ink(c::NEON_TYPE, cx)
                } else {
                    ink(c::MUTED_FOREGROUND, cx)
                })
                .child(format!("↑ {}", format::rate(up_rate))),
        )
        .child(div().whisper_fg(cx).child("·"))
        .child(
            div()
                .whitespace_nowrap()
                .text_color(if down_rate > 0 {
                    ink(c::AZURE, cx)
                } else {
                    ink(c::MUTED_FOREGROUND, cx)
                })
                .child(format!("↓ {}", format::rate(down_rate))),
        )
        .into_any_element()
}

fn inspector_metric_row(
    debug_id: &'static str,
    label: &'static str,
    value: AnyElement,
    cx: &App,
) -> Div {
    h_flex()
        .debug_selector(move || debug_id.into())
        .w_full()
        .min_w_0()
        .items_center()
        .justify_between()
        .gap_n(space::_8)
        .child(
            div()
                .debug_selector(move || format!("{debug_id}-label"))
                .shrink0()
                .type_style(style::CAPTION)
                .muted_fg(cx)
                .child(label),
        )
        .child(
            h_flex()
                .debug_selector(move || format!("{debug_id}-value"))
                .min_w_0()
                .items_center()
                .justify_end()
                .child(value),
        )
}

fn inspector_meta_row(
    debug_id: &'static str,
    label: &'static str,
    value: AnyElement,
    cx: &App,
) -> Div {
    h_flex()
        .debug_selector(move || debug_id.into())
        .w_full()
        .min_w_0()
        .items_center()
        .justify_between()
        .gap_n(space::_8)
        .child(
            div()
                .debug_selector(move || format!("{debug_id}-label"))
                .shrink0()
                .type_style(style::CAPTION_MEDIUM)
                .muted_fg(cx)
                .child(label),
        )
        .child(
            h_flex()
                .debug_selector(move || format!("{debug_id}-value"))
                .flex_1()
                .min_w_0()
                .items_center()
                .justify_end()
                .child(value),
        )
}

fn inspector_value_pill(
    id: SharedString,
    label: impl Into<SharedString>,
    tooltip_text: impl Into<SharedString>,
    accent: Option<cell_ui::Tone>,
    cx: &App,
) -> impl IntoElement {
    let tooltip_text = tooltip_text.into();
    let dark = is_dark(cx);
    let (fg, look) = match accent {
        Some(tone) => (
            ink(tone, cx),
            Look::new()
                .fill(ink_alpha(tone, if dark { 0.16 } else { 0.10 }, cx))
                .border(
                    line::HAIRLINE,
                    ink_alpha(tone, if dark { 0.34 } else { 0.24 }, cx),
                ),
        ),
        None => (
            ink(c::MUTED_FOREGROUND, cx),
            Look::new()
                .fill(ink(c::MUTED, cx))
                .border(line::HAIRLINE, ink(c::HAIRLINE, cx)),
        ),
    };
    div()
        .id(id)
        .max_w_full()
        .truncate_line()
        .px_n(space::_6)
        .py(px(1.))
        .type_style(style::CAPTION_MEDIUM)
        .text_color(fg)
        .child(label.into())
        .tooltip(tip(tooltip_text))
        .squircle_look(radius::SM, look)
}

fn inspector_overflow_pill(
    id: SharedString,
    extra_count: usize,
    tooltip_text: SharedString,
    cx: &App,
) -> impl IntoElement {
    div()
        .id(id)
        .fixed_box()
        .whitespace_nowrap()
        .px(px(5.))
        .py(px(1.))
        .type_style(style::CAPTION_MEDIUM.tabular())
        .muted_fg(cx)
        .child(format!("+{extra_count}"))
        .tooltip(tip(tooltip_text))
        .squircle_look(
            radius::SM,
            Look::new()
                .fill(ink(c::MUTED, cx))
                .border(line::HAIRLINE, ink(c::HAIRLINE, cx)),
        )
}

fn inspector_action_button(
    id: &'static str,
    icon: CellIcon,
    label: &'static str,
    primary: bool,
) -> CellButton {
    CellButton::new(id)
        .variant(if primary {
            ButtonVariant::Primary
        } else {
            ButtonVariant::Danger
        })
        .leading(icon)
        .label(label)
        .full_width()
}

fn inspector_section(
    debug_id: &'static str,
    label: &'static str,
    content: AnyElement,
    cx: &App,
) -> Div {
    v_flex()
        .debug_selector(move || debug_id.into())
        .w_full()
        .min_w_0()
        .gap_n(space::_6)
        .child(
            div()
                .debug_selector(move || format!("{debug_id}-label"))
                .type_style(style::CAPTION_MEDIUM)
                .muted_fg(cx)
                .child(label),
        )
        .child(
            div()
                .debug_selector(move || format!("{debug_id}-value"))
                .w_full()
                .min_w_0()
                .child(content),
        )
}

fn endpoint_row(label: &'static str, value: &str, cx: &App) -> Div {
    v_flex()
        .gap_n(space::_2)
        .child(div().type_style(style::CAPTION).muted_fg(cx).child(label))
        .child(
            div()
                .type_style(style::CAPTION)
                .mono()
                .fg(cx)
                .whitespace_normal()
                .child(if value.trim().is_empty() {
                    "—".to_owned()
                } else {
                    value.to_owned()
                }),
        )
}
