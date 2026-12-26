use std::rc::Rc;

use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    scroll::Scrollbar,
    tooltip::Tooltip,
    v_flex, v_virtual_list,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use crate::{
    appearance::{self, metrics},
    domain::{Connection, ConnectionPinCandidates, ProxySnapshot},
    format,
    i18n::{Lang, tr},
    pages::components::tag_pill,
    pages::filters::{is_direct_connection, is_tailscale_connection},
    ui::UiAction,
    view::MainView,
};

use super::{
    ConnectionGroup, ConnectionLayout, ConnectionOutboundKind, ConnectionSelection, ConnectionTab,
};

pub const STREAM_ROW_HEIGHT: f32 = 60.;
pub const RADAR_GROUP_HEIGHT: f32 = 62.;
pub const STREAM_GROUP_HEIGHT: f32 = 46.;
pub const GROUP_CHILD_HEIGHT: f32 = 54.;
pub const GROUP_HEADER_LEFT_INSET: f32 = metrics::PAGE_INSET - 2.;
pub const GROUP_CHILD_INDENT: f32 = 38.;
pub const GROUP_SHARE_WIDTH: f32 = 40.;
pub const GROUP_SHARE_PIE_SIZE: f32 = 15.;

#[derive(Clone, Debug)]
pub enum CardListItem {
    Single { list_ix: usize, entry_ix: usize },
    GroupHeader { group_ix: usize, radar: bool },
    GroupChild { entry_ix: usize, is_last: bool },
}

impl CardListItem {
    pub fn height(&self) -> Pixels {
        px(match self {
            Self::Single { .. } => STREAM_ROW_HEIGHT,
            Self::GroupHeader { radar: true, .. } => RADAR_GROUP_HEIGHT,
            Self::GroupHeader { radar: false, .. } => STREAM_GROUP_HEIGHT,
            Self::GroupChild { .. } => GROUP_CHILD_HEIGHT,
        })
    }
}

pub fn outbound_kind(
    connection: &Connection,
    proxies: Option<&ProxySnapshot>,
) -> ConnectionOutboundKind {
    if is_tailscale_connection(connection, proxies) {
        ConnectionOutboundKind::Tailscale
    } else if is_direct_connection(connection, proxies) {
        ConnectionOutboundKind::Direct
    } else {
        ConnectionOutboundKind::Proxy
    }
}

pub fn outbound_color(kind: ConnectionOutboundKind, cx: &App) -> Hsla {
    let dark = cx.theme().is_dark();
    let hex = match kind {
        ConnectionOutboundKind::Proxy => {
            if dark {
                0xa78bfa
            } else {
                0x7c3aed
            }
        }
        ConnectionOutboundKind::Direct => {
            if dark {
                0x4ade80
            } else {
                0x16a34a
            }
        }
        ConnectionOutboundKind::Tailscale => {
            if dark {
                0x38bdf8
            } else {
                0x0284c7
            }
        }
    };
    Hsla::from(rgb(hex))
}

pub fn outbound_label(lang: Lang, kind: ConnectionOutboundKind) -> &'static str {
    match kind {
        ConnectionOutboundKind::Proxy => tr(lang, "connections.outbound.proxy"),
        ConnectionOutboundKind::Direct => tr(lang, "connections.outbound.direct"),
        ConnectionOutboundKind::Tailscale => tr(lang, "connections.outbound.tailscale"),
    }
}

pub fn outbound_badge(kind: ConnectionOutboundKind, lang: Lang, cx: &App) -> Div {
    let dark = cx.theme().is_dark();
    let color = outbound_color(kind, cx);
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(4.))
        .text_size(px(10.5))
        .line_height(px(15.))
        .font_medium()
        .bg(color.opacity(if dark { 0.16 } else { 0.09 }))
        .border_1()
        .border_color(color.opacity(if dark { 0.34 } else { 0.24 }))
        .text_color(color)
        .child(outbound_label(lang, kind))
}

pub fn bandwidth_share_bar(
    share_ratio: f32,
    fill_color: Hsla,
    fixed_width: Option<f32>,
    cx: &App,
) -> Div {
    const BAR_HEIGHT: f32 = 5.0;
    const BAR_RADIUS: f32 = BAR_HEIGHT / 2.0;
    let ratio = share_ratio.clamp(0.0, 1.0);
    div()
        .when_some(fixed_width, |bar, width| bar.w(px(width)))
        .when(fixed_width.is_none(), |bar| bar.w_full())
        .h(px(BAR_HEIGHT))
        .rounded(px(BAR_RADIUS))
        .bg(cx.theme().muted)
        .when(ratio > 0.001, |bar| {
            bar.child(
                div()
                    .h_full()
                    .w(relative(ratio))
                    .min_w(px(BAR_HEIGHT))
                    .rounded(px(BAR_RADIUS))
                    .bg(fill_color),
            )
        })
}

pub fn bandwidth_share_pie(
    share_ratio: f32,
    fill_color: Hsla,
    debug_id: Option<String>,
    cx: &App,
) -> Div {
    let dark = cx.theme().is_dark();
    let ratio = share_ratio.clamp(0.0, 1.0);
    let track_fill = fill_color.opacity(if dark { 0.14 } else { 0.10 });
    let track_ring = fill_color.opacity(if dark { 0.36 } else { 0.30 });

    let mut container = div().size(px(GROUP_SHARE_PIE_SIZE)).flex_shrink_0();
    if let Some(id) = debug_id {
        container = container.debug_selector(move || id.clone());
    }
    container.child(
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                const CIRCLE_STEPS: usize = 32;
                let cx_pt = f32::from(bounds.left()) + f32::from(bounds.size.width) * 0.5;
                let cy_pt = f32::from(bounds.top()) + f32::from(bounds.size.height) * 0.5;
                let radius =
                    (f32::from(bounds.size.width).min(f32::from(bounds.size.height)) * 0.5 - 0.75)
                        .max(1.0);

                let mut track = PathBuilder::fill();
                for step in 0..CIRCLE_STEPS {
                    let angle = -std::f32::consts::FRAC_PI_2
                        + std::f32::consts::TAU * (step as f32 / CIRCLE_STEPS as f32);
                    let pt = point(
                        px(cx_pt + radius * angle.cos()),
                        px(cy_pt + radius * angle.sin()),
                    );
                    if step == 0 {
                        track.move_to(pt);
                    } else {
                        track.line_to(pt);
                    }
                }
                track.close();
                if let Ok(path) = track.build() {
                    window.paint_path(path, track_fill);
                }

                let mut ring = PathBuilder::stroke(px(1.0));
                for step in 0..=CIRCLE_STEPS {
                    let angle = -std::f32::consts::FRAC_PI_2
                        + std::f32::consts::TAU
                            * ((step % CIRCLE_STEPS) as f32 / CIRCLE_STEPS as f32);
                    let pt = point(
                        px(cx_pt + radius * angle.cos()),
                        px(cy_pt + radius * angle.sin()),
                    );
                    if step == 0 {
                        ring.move_to(pt);
                    } else {
                        ring.line_to(pt);
                    }
                }
                if let Ok(path) = ring.build() {
                    window.paint_path(path, track_ring);
                }

                if ratio >= 0.995 {
                    let mut full = PathBuilder::fill();
                    for step in 0..CIRCLE_STEPS {
                        let angle = -std::f32::consts::FRAC_PI_2
                            + std::f32::consts::TAU * (step as f32 / CIRCLE_STEPS as f32);
                        let pt = point(
                            px(cx_pt + radius * angle.cos()),
                            px(cy_pt + radius * angle.sin()),
                        );
                        if step == 0 {
                            full.move_to(pt);
                        } else {
                            full.line_to(pt);
                        }
                    }
                    full.close();
                    if let Ok(path) = full.build() {
                        window.paint_path(path, fill_color);
                    }
                } else if ratio > 0.005 {
                    let sweep = std::f32::consts::TAU * ratio;
                    let steps =
                        ((ratio * CIRCLE_STEPS as f32).ceil() as usize).clamp(4, CIRCLE_STEPS);
                    let mut slice = PathBuilder::fill();
                    slice.move_to(point(px(cx_pt), px(cy_pt)));
                    for step in 0..=steps {
                        let angle =
                            -std::f32::consts::FRAC_PI_2 + sweep * (step as f32 / steps as f32);
                        slice.line_to(point(
                            px(cx_pt + radius * angle.cos()),
                            px(cy_pt + radius * angle.sin()),
                        ));
                    }
                    slice.close();
                    if let Ok(path) = slice.build() {
                        window.paint_path(path, fill_color);
                    }
                }
            },
        )
        .size_full(),
    )
}

pub fn connection_host_port(connection: &Connection) -> String {
    if connection.host.is_empty() {
        if connection.destination.is_empty() {
            return "—".to_owned();
        }
        return connection.destination.clone();
    }
    if let Some((_, port)) = connection.destination.rsplit_once(':')
        && !port.is_empty()
        && port.bytes().all(|b| b.is_ascii_digit())
        && !connection.host.ends_with(&format!(":{port}"))
    {
        return format!("{}:{port}", connection.host);
    }
    connection.host.clone()
}

pub fn connection_target(connection: &Connection) -> String {
    if connection.host.is_empty() {
        connection.destination.clone()
    } else {
        connection.host.clone()
    }
}

pub fn connection_rule(connection: &Connection) -> String {
    if connection.rule_payload.is_empty() {
        connection.rule.clone()
    } else {
        format!("{} · {}", connection.rule, connection.rule_payload)
    }
}

pub fn connection_chain_label(lang: Lang, connection: &Connection) -> String {
    if connection.chains.is_empty() {
        tr(lang, "connections.direct").into()
    } else {
        connection.chains.join(" → ")
    }
}

pub fn is_direct_chain(connection: &Connection, proxies: Option<&ProxySnapshot>) -> bool {
    is_direct_connection(connection, proxies)
}

pub fn render_cards(view: &MainView, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let (items, sizes, tab, layout) = {
        let table = view.connections_table.read(cx);
        let delegate = table.delegate();
        (
            delegate.card_items.clone(),
            delegate.card_sizes.clone(),
            delegate.tab,
            delegate.layout,
        )
    };
    let list = v_virtual_list(
        cx.entity(),
        "connections-card-list",
        sizes,
        move |this, range, _, cx| {
            enum VisibleRow {
                Single {
                    connection: Connection,
                    rate: (u64, u64),
                    closed_at: Option<i64>,
                    list_ix: usize,
                    selected: bool,
                },
                GroupHeader {
                    group: Box<ConnectionGroup>,
                    rep_connection: Option<Connection>,
                    group_ix: usize,
                    expanded: bool,
                    selected: bool,
                    radar: bool,
                },
                GroupChild {
                    connection: Connection,
                    rate: (u64, u64),
                    closed_at: Option<i64>,
                    is_last: bool,
                    selected: bool,
                },
                Blank(Pixels),
            }
            let visible: Vec<VisibleRow> = {
                let table = this.connections_table.read(cx);
                let delegate = table.delegate();
                let selection = delegate.selected.as_ref();
                range
                    .map(|ix| match &items[ix] {
                        CardListItem::Single { list_ix, entry_ix } => {
                            if let Some((connection, rate, closed_at)) = delegate.entry(*entry_ix) {
                                let selected = matches!(
                                    selection,
                                    Some(ConnectionSelection::Connection(id))
                                        if id == &connection.id
                                );
                                VisibleRow::Single {
                                    connection: connection.clone(),
                                    rate,
                                    closed_at,
                                    list_ix: *list_ix,
                                    selected,
                                }
                            } else {
                                VisibleRow::Blank(px(STREAM_ROW_HEIGHT))
                            }
                        }
                        CardListItem::GroupHeader { group_ix, radar } => {
                            if let Some(group) = delegate.card_groups.get(*group_ix) {
                                let rep_connection = group
                                    .representative_entry
                                    .and_then(|ix| delegate.entry(ix))
                                    .map(|(conn, _, _)| conn.clone());
                                let selected = matches!(
                                    selection,
                                    Some(ConnectionSelection::Group(key)) if key == &group.key
                                );
                                VisibleRow::GroupHeader {
                                    expanded: delegate.expanded_groups.contains(&group.key),
                                    group: Box::new(group.clone()),
                                    rep_connection,
                                    group_ix: *group_ix,
                                    selected,
                                    radar: *radar,
                                }
                            } else {
                                VisibleRow::Blank(px(if *radar {
                                    RADAR_GROUP_HEIGHT
                                } else {
                                    STREAM_GROUP_HEIGHT
                                }))
                            }
                        }
                        CardListItem::GroupChild { entry_ix, is_last } => {
                            if let Some((connection, rate, closed_at)) = delegate.entry(*entry_ix) {
                                let selected = matches!(
                                    selection,
                                    Some(ConnectionSelection::Connection(id))
                                        if id == &connection.id
                                );
                                VisibleRow::GroupChild {
                                    connection: connection.clone(),
                                    rate,
                                    closed_at,
                                    is_last: *is_last,
                                    selected,
                                }
                            } else {
                                VisibleRow::Blank(px(GROUP_CHILD_HEIGHT))
                            }
                        }
                    })
                    .collect()
            };
            visible
                .into_iter()
                .map(|row| match row {
                    VisibleRow::Single {
                        connection,
                        rate,
                        closed_at,
                        list_ix,
                        selected,
                    } => render_connection_row(
                        this,
                        &connection,
                        rate,
                        closed_at,
                        tab,
                        Some(list_ix),
                        false,
                        false,
                        selected,
                        lang,
                        cx,
                    ),
                    VisibleRow::GroupHeader {
                        group,
                        rep_connection,
                        group_ix,
                        expanded,
                        selected,
                        radar,
                    } => render_group_header(
                        &group,
                        rep_connection,
                        group_ix,
                        expanded,
                        selected,
                        radar,
                        layout == ConnectionLayout::Radar,
                        tab,
                        lang,
                        cx,
                    ),
                    VisibleRow::GroupChild {
                        connection,
                        rate,
                        closed_at,
                        is_last,
                        selected,
                    } => render_connection_row(
                        this,
                        &connection,
                        rate,
                        closed_at,
                        tab,
                        None,
                        true,
                        is_last,
                        selected,
                        lang,
                        cx,
                    ),
                    VisibleRow::Blank(height) => div().h(height).into_any_element(),
                })
                .collect()
        },
    )
    .track_scroll(&view.connections_scroll);

    div()
        .debug_selector(|| "connections-card-list".into())
        .relative()
        .flex_1()
        .min_h_0()
        .overflow_hidden()
        .bg(cx.theme().background)
        .child(list)
        .child(Scrollbar::vertical(&view.connections_scroll))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_connection_row(
    view: &MainView,
    connection: &Connection,
    rate: (u64, u64),
    closed_at: Option<i64>,
    tab: ConnectionTab,
    close_selector_ix: Option<usize>,
    nested: bool,
    is_last_child: bool,
    selected: bool,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let host_port = connection_host_port(connection);
    let target_tooltip = if !connection.host.is_empty() && !connection.destination.is_empty() {
        format!("{} ({})", connection.host, connection.destination)
    } else {
        host_port.clone()
    };
    let rule = connection_rule(connection);
    let chain_label = connection_chain_label(lang, connection);
    let outbound = outbound_kind(connection, Some(view.state.proxies.as_ref()));
    let accent = outbound_color(outbound, cx);
    let protocol = if connection.network.is_empty() {
        "TCP".to_owned()
    } else {
        connection.network.to_ascii_uppercase()
    };
    let is_udp = protocol == "UDP";
    let duration = match closed_at {
        Some(end) => format::elapsed_between(&connection.start, end),
        None => format::elapsed_since(&connection.start),
    };
    let (up_rate, down_rate) = rate;
    let has_rate = tab == ConnectionTab::Active && (up_rate > 0 || down_rate > 0);
    let detail_conn = connection.clone();
    let select_id = connection.id.clone();
    let pin_conn = connection.clone();
    let can_pin = !ConnectionPinCandidates::from_connection(connection).is_empty();
    let close_id = connection.id.clone();
    let row_id = SharedString::from(format!(
        "conn-card-{}-{}",
        if nested { "c" } else { "s" },
        connection.id
    ));
    let child_selector_id = connection.id.clone();
    let divider_selector_id = connection.id.clone();
    let target_id = SharedString::from(format!(
        "conn-card-target-{}-{}",
        if nested { "c" } else { "s" },
        connection.id
    ));
    let chain_id = SharedString::from(format!(
        "conn-card-chain-{}-{}",
        if nested { "c" } else { "s" },
        connection.id
    ));
    let rule_id = SharedString::from(format!(
        "conn-card-rule-{}-{}",
        if nested { "c" } else { "s" },
        connection.id
    ));
    let height = if nested {
        px(GROUP_CHILD_HEIGHT)
    } else {
        px(STREAM_ROW_HEIGHT)
    };

    let mut row = v_flex()
        .id(row_id)
        .h(height)
        .w_full()
        .justify_center()
        .gap_1()
        .pl(px(if nested {
            GROUP_CHILD_INDENT
        } else {
            metrics::PAGE_INSET
        }))
        .pr(px(metrics::PAGE_INSET))
        .when(selected, |el| el.bg(cx.theme().list_active))
        .when(!selected && nested, |el| {
            el.bg(appearance::well_background(cx).opacity(0.4))
        })
        .when(!nested || is_last_child, |el| {
            el.border_b_1().border_color(cx.theme().border)
        })
        .hover(|style| {
            if selected {
                style.bg(cx.theme().list_active)
            } else {
                style.bg(cx.theme().list_hover)
            }
        })
        .cursor_pointer()
        .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
            view.handle_connection_row_click(
                &select_id,
                event.click_count(),
                (detail_conn.clone(), tab == ConnectionTab::Active, closed_at),
                window,
                cx,
            );
        }));

    if let Some(ix) = close_selector_ix {
        row = row.debug_selector(move || format!("connection-row-{ix}"));
    } else if nested {
        row = row.debug_selector(move || format!("connection-child-{child_selector_id}"));
    }

    let row = row
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .gap_2()
                .items_center()
                .justify_between()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1p5()
                        .items_center()
                        .child(protocol_badge(&protocol, is_udp, cx))
                        .child(
                            div()
                                .id(target_id)
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_medium()
                                .text_color(cx.theme().foreground)
                                .child(host_port)
                                .tooltip(move |window, cx| {
                                    Tooltip::new(target_tooltip.clone()).build(window, cx)
                                }),
                        )
                        .when(!nested, |el| el.child(outbound_badge(outbound, lang, cx)))
                        .when(!connection.process.is_empty(), |el| {
                            el.child(tag_pill(connection.process.clone(), false, cx))
                        }),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_1p5()
                        .items_center()
                        .when(has_rate, |el| {
                            el.child(live_rate_group(up_rate, down_rate, cx))
                        })
                        .when_some(duration, |el, text| {
                            el.child(
                                div()
                                    .text_xs()
                                    .font_features(appearance::tabular_nums())
                                    .text_color(cx.theme().muted_foreground)
                                    .child(text),
                            )
                        })
                        .when(can_pin, |el| {
                            let mut wrap = div().on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            });
                            if let Some(ix) = close_selector_ix {
                                wrap = wrap.debug_selector(move || format!("pin-connection-{ix}"));
                            }
                            el.child(
                                wrap.child(
                                    Button::new(SharedString::from(format!(
                                        "pin-card-conn-{}",
                                        connection.id
                                    )))
                                    .icon(IconName::Plus)
                                    .tooltip(tr(lang, "connections.pin_route"))
                                    .accessibility_label(tr(lang, "connections.pin_route"))
                                    .xsmall()
                                    .ghost()
                                    .w(px(22.))
                                    .h(px(22.))
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.open_pin_route_dialog(pin_conn.clone(), window, cx);
                                    })),
                                ),
                            )
                        })
                        .when(tab == ConnectionTab::Active, |el| {
                            let mut wrap = div().on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            });
                            if let Some(ix) = close_selector_ix {
                                wrap =
                                    wrap.debug_selector(move || format!("close-connection-{ix}"));
                            }
                            el.child(
                                wrap.child(
                                    Button::new(SharedString::from(format!(
                                        "close-card-conn-{}",
                                        connection.id
                                    )))
                                    .icon(IconName::Close)
                                    .tooltip(tr(lang, "connections.close_menu"))
                                    .accessibility_label(tr(lang, "connections.close_menu"))
                                    .xsmall()
                                    .ghost()
                                    .w(px(22.))
                                    .h(px(22.))
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.dispatch(
                                            UiAction::CloseConnection(close_id.clone()),
                                            cx,
                                        );
                                    })),
                                ),
                            )
                        }),
                ),
        )
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .gap_2()
                .items_center()
                .justify_between()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .overflow_hidden()
                        .child(chain_pill(chain_id, chain_label, outbound, cx))
                        .when(!rule.is_empty(), |el| {
                            let rule_tip = rule.clone();
                            el.child(
                                div()
                                    .id(rule_id)
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(rule)
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(rule_tip.clone()).build(window, cx)
                                    }),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .font_features(appearance::tabular_nums())
                        .text_color(cx.theme().muted_foreground)
                        .child(format!(
                            "↑ {} · ↓ {}",
                            format::bytes(connection.upload),
                            format::bytes(connection.download)
                        )),
                ),
        );

    div()
        .relative()
        .w_full()
        .h(height)
        .child(row)
        .when(!nested, |el| {
            el.child(
                div()
                    .absolute()
                    .left(px(0.))
                    .top(px(0.))
                    .bottom(px(0.))
                    .w(px(2.5))
                    .bg(accent),
            )
        })
        .when(nested, |el| {
            el.child(
                div()
                    .debug_selector(move || {
                        format!("connection-child-divider-{divider_selector_id}")
                    })
                    .absolute()
                    .left(px(GROUP_CHILD_INDENT))
                    .right(px(0.))
                    .top(px(0.))
                    .h(px(1.))
                    .bg(cx.theme().border),
            )
        })
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_group_header(
    group: &ConnectionGroup,
    rep_connection: Option<Connection>,
    group_ix: usize,
    expanded: bool,
    selected: bool,
    radar: bool,
    expose_row_selectors: bool,
    tab: ConnectionTab,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let group_key = group.key.clone();
    let title = group.title.clone();
    let title_tip = title.clone();
    let subtitle = group.subtitle.clone();
    let count = group.items.len();
    let active_ids = group.active_ids.clone();
    let outbound = group.outbound;
    let accent = outbound_color(outbound, cx);
    let has_rate =
        tab == ConnectionTab::Active && (group.upload_rate > 0 || group.download_rate > 0);
    let can_pin = group.can_pin && rep_connection.is_some();
    let height = px(if radar {
        RADAR_GROUP_HEIGHT
    } else {
        STREAM_GROUP_HEIGHT
    });

    let row = h_flex()
        .id(SharedString::from(format!("conn-group-{group_ix}")))
        .debug_selector(move || format!("connection-group-{group_ix}"))
        .h(height)
        .w_full()
        .pl(px(GROUP_HEADER_LEFT_INSET))
        .pr(px(metrics::PAGE_INSET))
        .gap_2p5()
        .items_center()
        .justify_between()
        .when(selected, |el| el.bg(cx.theme().list_active))
        .when(!selected && expanded, |el| {
            el.bg(appearance::well_background(cx).opacity(0.65))
        })
        .when(!expanded || count == 0, |el| {
            el.border_b_1().border_color(cx.theme().border)
        })
        .hover(|style| {
            if selected {
                style.bg(cx.theme().list_active)
            } else {
                style.bg(cx.theme().list_hover)
            }
        })
        .cursor_pointer()
        .on_click(cx.listener(move |view, _, _, cx| {
            view.select_and_toggle_connection_group(&group_key, cx);
        }))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_2()
                .items_center()
                .child(
                    Icon::new(if expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .size(px(13.))
                    .text_color(cx.theme().muted_foreground),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(if radar { 3. } else { 0. }))
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap_1p5()
                                .items_center()
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "conn-group-title-{group_ix}"
                                        )))
                                        .min_w_0()
                                        .truncate()
                                        .text_sm()
                                        .font_semibold()
                                        .text_color(cx.theme().foreground)
                                        .child(title)
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(title_tip.clone()).build(window, cx)
                                        }),
                                )
                                .child(outbound_badge(outbound, lang, cx))
                                .child(tag_pill(count.to_string(), true, cx))
                                .when(!radar && !subtitle.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(subtitle.clone()),
                                    )
                                }),
                        )
                        .when(radar && !subtitle.is_empty(), |col| {
                            col.child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(subtitle),
                            )
                        }),
                ),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .gap_2()
                .items_center()
                .child(
                    v_flex()
                        .debug_selector(move || format!("connection-group-traffic-{group_ix}"))
                        .flex_shrink_0()
                        .items_end()
                        .gap_0p5()
                        .when(has_rate, |col| {
                            col.child(live_rate_group(group.upload_rate, group.download_rate, cx))
                        })
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_xs()
                                .font_features(appearance::tabular_nums())
                                .text_color(cx.theme().muted_foreground)
                                .child(format!(
                                    "↑ {} · ↓ {}",
                                    format::bytes(group.upload),
                                    format::bytes(group.download)
                                )),
                        ),
                )
                .when(radar, |el| {
                    let pct = (group.share_ratio * 100.0).round() as u32;
                    el.child(
                        v_flex()
                            .debug_selector(move || format!("connection-group-share-{group_ix}"))
                            .w(px(GROUP_SHARE_WIDTH))
                            .flex_shrink_0()
                            .items_center()
                            .justify_center()
                            .gap(px(2.))
                            .child(bandwidth_share_pie(
                                group.share_ratio,
                                accent,
                                Some(format!("connection-group-share-pie-{group_ix}")),
                                cx,
                            ))
                            .child(
                                div()
                                    .debug_selector(move || {
                                        format!("connection-group-share-pct-{group_ix}")
                                    })
                                    .whitespace_nowrap()
                                    .text_center()
                                    .text_size(px(10.))
                                    .line_height(px(12.))
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .font_medium()
                                    .font_features(appearance::tabular_nums())
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("{pct}%")),
                            ),
                    )
                })
                .when(can_pin, |el| {
                    let conn = rep_connection.clone().unwrap();
                    let mut wrap = div().on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    });
                    if expose_row_selectors {
                        wrap = wrap.debug_selector(move || format!("pin-connection-{group_ix}"));
                    }
                    el.child(
                        wrap.child(
                            Button::new(SharedString::from(format!("pin-group-{group_ix}")))
                                .debug_selector(move || format!("pin-connection-group-{group_ix}"))
                                .icon(IconName::Plus)
                                .tooltip(tr(lang, "connections.pin_route"))
                                .accessibility_label(tr(lang, "connections.pin_route"))
                                .xsmall()
                                .ghost()
                                .w(px(22.))
                                .h(px(22.))
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.open_pin_route_dialog(conn.clone(), window, cx);
                                })),
                        ),
                    )
                })
                .when(
                    tab == ConnectionTab::Active && !active_ids.is_empty(),
                    |el| {
                        let mut wrap = div().on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        });
                        if expose_row_selectors {
                            wrap =
                                wrap.debug_selector(move || format!("close-connection-{group_ix}"));
                        }
                        el.child(
                            wrap.child(
                                Button::new(SharedString::from(format!("close-group-{group_ix}")))
                                    .debug_selector(move || {
                                        format!("close-connection-group-{group_ix}")
                                    })
                                    .icon(IconName::Close)
                                    .tooltip(tr(lang, "connections.close_group"))
                                    .accessibility_label(tr(lang, "connections.close_group"))
                                    .xsmall()
                                    .ghost()
                                    .w(px(22.))
                                    .h(px(22.))
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.close_connection_group(&active_ids, cx);
                                    })),
                            ),
                        )
                    },
                ),
        );

    div()
        .relative()
        .w_full()
        .h(height)
        .child(row)
        .child(
            div()
                .absolute()
                .left(px(0.))
                .top(px(0.))
                .bottom(px(0.))
                .w(px(2.5))
                .bg(accent),
        )
        .into_any_element()
}

pub fn protocol_badge(label: &str, is_udp: bool, cx: &App) -> Div {
    let dark = cx.theme().is_dark();
    div()
        .flex_shrink_0()
        .px(px(5.))
        .py(px(1.))
        .rounded(px(4.))
        .text_size(px(10.5))
        .line_height(px(15.))
        .font_medium()
        .font_family(cx.theme().mono_font_family.clone())
        .border_1()
        .when(is_udp, |el| {
            el.bg(cx.theme().chart_2.opacity(if dark { 0.18 } else { 0.1 }))
                .border_color(cx.theme().chart_2.opacity(if dark { 0.4 } else { 0.28 }))
                .text_color(cx.theme().chart_2)
        })
        .when(!is_udp, |el| {
            el.bg(cx.theme().muted.opacity(if dark { 0.85 } else { 0.7 }))
                .border_color(cx.theme().border.opacity(0.65))
                .text_color(cx.theme().muted_foreground)
        })
        .child(label.to_owned())
}

pub fn chain_pill(
    id: SharedString,
    label: String,
    outbound: ConnectionOutboundKind,
    cx: &App,
) -> Stateful<Div> {
    let dark = cx.theme().is_dark();
    let color = outbound_color(outbound, cx);
    let tip = label.clone();
    div()
        .id(id)
        .flex_shrink_0()
        .max_w(px(220.))
        .truncate()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(5.))
        .text_size(px(11.))
        .line_height(px(16.))
        .font_medium()
        .border_1()
        .bg(color.opacity(if dark { 0.16 } else { 0.09 }))
        .border_color(color.opacity(if dark { 0.34 } else { 0.24 }))
        .text_color(color)
        .child(label)
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
}

pub fn live_rate_group(up_rate: u64, down_rate: u64, cx: &App) -> Div {
    h_flex()
        .flex_shrink_0()
        .gap_1p5()
        .text_xs()
        .font_medium()
        .font_features(appearance::tabular_nums())
        .when(up_rate > 0, |el| {
            el.child(
                div()
                    .text_color(cx.theme().chart_2)
                    .child(format!("↑ {}", format::rate(up_rate))),
            )
        })
        .when(down_rate > 0, |el| {
            el.child(
                div()
                    .text_color(cx.theme().chart_1)
                    .child(format!("↓ {}", format::rate(down_rate))),
            )
        })
}

pub fn card_sizes(items: &[CardListItem]) -> Rc<Vec<Size<Pixels>>> {
    Rc::new(
        items
            .iter()
            .map(|item| size(px(0.), item.height()))
            .collect(),
    )
}
