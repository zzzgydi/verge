use std::rc::Rc;

use cell_ui::{
    Badge, BadgeVariant, Icon as CellIcon, Look, TwExt as _, TwSurfaceExt as _,
    palette as c,
    theme::{ink, ink_alpha, is_dark},
    tip,
    tokens::{icon as I, role::line, space, style},
};
use gpui_kit::component::{
    VirtualListScrollHandle, h_flex, scroll::Scrollbar, v_flex, v_virtual_list,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use crate::{
    appearance::metrics,
    cell_bridge,
    domain::{Connection, ProxySnapshot},
    format,
    i18n::{Lang, tr},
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
pub const GROUP_SHARE_WIDTH: f32 = 28.;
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
    match kind {
        ConnectionOutboundKind::Proxy => ink(c::PRIMARY, cx),
        ConnectionOutboundKind::Direct => ink(c::SUCCESS, cx),
        ConnectionOutboundKind::Tailscale => ink(c::WARNING, cx),
    }
}

pub fn outbound_badge_variant(kind: ConnectionOutboundKind) -> BadgeVariant {
    match kind {
        ConnectionOutboundKind::Proxy => BadgeVariant::Tinted,
        ConnectionOutboundKind::Direct => BadgeVariant::Success,
        ConnectionOutboundKind::Tailscale => BadgeVariant::Warning,
    }
}

pub fn outbound_label(lang: Lang, kind: ConnectionOutboundKind) -> &'static str {
    match kind {
        ConnectionOutboundKind::Proxy => tr(lang, "connections.outbound.proxy"),
        ConnectionOutboundKind::Direct => tr(lang, "connections.outbound.direct"),
        ConnectionOutboundKind::Tailscale => tr(lang, "connections.outbound.tailscale"),
    }
}

pub fn outbound_badge(kind: ConnectionOutboundKind, lang: Lang, _cx: &App) -> impl IntoElement {
    Badge::new(outbound_label(lang, kind)).variant(outbound_badge_variant(kind))
}

pub fn bandwidth_share_bar(
    share_ratio: f32,
    fill_color: Hsla,
    fixed_width: Option<f32>,
    cx: &App,
) -> impl IntoElement {
    const BAR_HEIGHT: f32 = 5.0;
    let ratio = share_ratio.clamp(0.0, 1.0);
    div()
        .when_some(fixed_width, |bar, width| bar.w_n(width))
        .when(fixed_width.is_none(), |bar| bar.w_full())
        .h_n(BAR_HEIGHT)
        .when(ratio > 0.001, |bar| {
            bar.child(
                div()
                    .h_full()
                    .w(relative(ratio))
                    .min_w_n(BAR_HEIGHT)
                    .capsule_look(Look::new().fill(fill_color)),
            )
        })
        .capsule_look(Look::new().fill(ink(c::MUTED, cx)).clip())
}

pub fn bandwidth_share_pie(
    share_ratio: f32,
    fill_color: Hsla,
    debug_id: Option<String>,
    cx: &App,
) -> Div {
    let dark = is_dark(cx);
    let ratio = share_ratio.clamp(0.0, 1.0);
    let track_fill = fill_color.opacity(if dark { 0.14 } else { 0.10 });
    let track_ring = fill_color.opacity(if dark { 0.36 } else { 0.30 });

    let mut container = div().size(px(GROUP_SHARE_PIE_SIZE)).flex_shrink_0();
    if let Some(id) = debug_id {
        container = container.debug_selector(move || id);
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

struct CardListRims {
    child: AnyElement,
    handle: VirtualListScrollHandle,
    tone: Hsla,
}

impl IntoElement for CardListRims {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for CardListRims {
    type RequestLayoutState = ();
    type PrepaintState = AnyElement;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.child.prepaint(window, cx);
        let base = self.handle.base_handle();
        let scrolled = (-f32::from(base.offset().y)).max(0.);
        let rest = (f32::from(base.max_offset().y) - scrolled).max(0.);
        let mut overlay = div()
            .size_full()
            .child(cell_bridge::top_frost(self.tone, scrolled, cx))
            .child(cell_bridge::list_rims(self.tone, 0., rest, cx))
            .into_any_element();
        overlay.prepaint_as_root(
            bounds.origin,
            bounds.size.map(AvailableSpace::Definite),
            window,
            cx,
        );
        overlay
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        overlay: &mut AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        overlay.paint(window, cx);
    }
}

pub fn render_cards(view: &MainView, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let card_tone = ink(c::CARD, cx);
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
                    group: Rc<ConnectionGroup>,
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
                                let selected = matches!(
                                    selection,
                                    Some(ConnectionSelection::Group(key)) if key == &group.key
                                );
                                VisibleRow::GroupHeader {
                                    expanded: delegate.expanded_groups.contains(&group.key),
                                    group: Rc::clone(group),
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
                        group_ix,
                        expanded,
                        selected,
                        radar,
                    } => render_group_header(
                        group,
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

    let rimmed_list = CardListRims {
        child: list.into_any_element(),
        handle: view.connections_scroll.clone(),
        tone: card_tone,
    };

    div()
        .debug_selector(|| "connections-card-list".into())
        .relative()
        .flex_1()
        .min_h_0()
        .overflow_hidden()
        .bg_card(cx)
        .child(rimmed_list)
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
        .gap_n(space::_4)
        .pl_n(if nested {
            GROUP_CHILD_INDENT
        } else {
            metrics::PAGE_INSET
        })
        .pr_n(metrics::PAGE_INSET)
        .when(selected, |el| el.bg_tone(c::SIDEBAR_SELECTED, cx))
        .when(!selected && nested, |el| {
            el.bg_tone_alpha(c::MUTED, 0.34, cx)
        })
        .when(!selected && !nested, |el| el.bg_card(cx))
        .hover(|style| {
            if selected {
                style.bg(ink(c::SIDEBAR_SELECTED, cx))
            } else {
                style.bg(ink_alpha(c::ACCENT, 0.65, cx))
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
                .gap_n(space::_8)
                .items_center()
                .justify_between()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_n(space::_6)
                        .items_center()
                        .child(protocol_badge(&protocol, is_udp, cx))
                        .child(
                            div()
                                .id(target_id)
                                .flex_1()
                                .min_w_0()
                                .tooltip(tip(target_tooltip))
                                .child(
                                    cell_bridge::fade_text(
                                        host_port,
                                        style::LABEL,
                                        false,
                                        ink(c::FOREGROUND, cx),
                                        cx,
                                    )
                                    .w_full(),
                                ),
                        )
                        .when(!nested, |el| el.child(outbound_badge(outbound, lang, cx)))
                        .when(!connection.process.is_empty(), |el| {
                            let proc_name = connection.process.clone();
                            el.child(
                                div()
                                    .flex_none()
                                    .max_w_n(124.)
                                    .overflow_hidden()
                                    .px_n(space::_8)
                                    .py_n(space::_2)
                                    .child(cell_bridge::fade_text(
                                        proc_name,
                                        style::CAPTION,
                                        false,
                                        ink(c::MUTED_FOREGROUND, cx),
                                        cx,
                                    ))
                                    .capsule_look(Look::new().fill(ink(c::MUTED, cx))),
                            )
                        }),
                )
                .child(
                    h_flex()
                        .shrink0()
                        .gap_n(space::_6)
                        .items_center()
                        .when(has_rate, |el| {
                            el.child(live_rate_group(up_rate, down_rate, cx))
                        })
                        .when_some(duration, |el, text| {
                            el.child(
                                div()
                                    .type_style(style::CAPTION.tabular())
                                    .mono()
                                    .muted_fg(cx)
                                    .child(text),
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
                                    div()
                                        .id(SharedString::from(format!(
                                            "close-card-conn-{}",
                                            connection.id
                                        )))
                                        .sq(22.)
                                        .centered()
                                        .cursor_pointer()
                                        .tooltip(tip(tr(lang, "connections.close_menu")))
                                        .child(CellIcon::Close.el(I::XS, ink(c::GLYPH, cx)))
                                        .on_click(cx.listener(move |view, _, _, cx| {
                                            cx.stop_propagation();
                                            view.dispatch(
                                                UiAction::CloseConnection(close_id.clone()),
                                                cx,
                                            );
                                        }))
                                        .capsule_look(
                                            Look::new()
                                                .hover(ink(c::ACCENT, cx))
                                                .press(ink(c::ACCENT_PRESSED, cx)),
                                        ),
                                ),
                            )
                        }),
                ),
        )
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .gap_n(space::_8)
                .items_center()
                .justify_between()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_n(space::_8)
                        .items_center()
                        .overflow_hidden()
                        .child(chain_pill(chain_id, chain_label, outbound, cx))
                        .when(!rule.is_empty(), |el| {
                            let rule_tip = rule.clone();
                            el.child(
                                div()
                                    .id(rule_id)
                                    .flex_1()
                                    .min_w_0()
                                    .tooltip(tip(rule_tip))
                                    .child(
                                        cell_bridge::fade_text(
                                            rule,
                                            style::CAPTION,
                                            false,
                                            ink(c::MUTED_FOREGROUND, cx),
                                            cx,
                                        )
                                        .w_full(),
                                    ),
                            )
                        }),
                )
                .child(
                    div()
                        .shrink0()
                        .type_style(style::CAPTION.tabular())
                        .mono()
                        .muted_fg(cx)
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
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w_n(2.)
                    .bg(accent.opacity(if selected { 0.95 } else { 0.72 })),
            )
        })
        .when(!nested || is_last_child, |el| {
            el.child(
                div()
                    .absolute()
                    .left(px(metrics::PAGE_INSET))
                    .right(px(metrics::PAGE_INSET))
                    .bottom_0()
                    .h_n(line::HAIRLINE)
                    .bg_tone(c::HAIRLINE_SUBTLE, cx),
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
                    .right(px(metrics::PAGE_INSET))
                    .top_0()
                    .h_n(line::HAIRLINE)
                    .bg_tone(c::HAIRLINE_SUBTLE, cx),
            )
        })
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_group_header(
    group: Rc<ConnectionGroup>,
    group_ix: usize,
    expanded: bool,
    selected: bool,
    radar: bool,
    expose_row_selectors: bool,
    tab: ConnectionTab,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let toggle_group = Rc::clone(&group);
    let title = group.title.clone();
    let title_tip = title.clone();
    let subtitle = group.subtitle.clone();
    let count = group.items.len();
    let outbound = group.outbound;
    let accent = outbound_color(outbound, cx);
    let has_rate =
        tab == ConnectionTab::Active && (group.upload_rate > 0 || group.download_rate > 0);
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
        .pl_n(GROUP_HEADER_LEFT_INSET)
        .pr_n(metrics::PAGE_INSET)
        .gap_n(space::_10)
        .items_center()
        .justify_between()
        .when(selected, |el| el.bg_tone(c::SIDEBAR_SELECTED, cx))
        .when(!selected && expanded, |el| {
            el.bg_tone_alpha(c::MUTED, 0.40, cx)
        })
        .when(!selected && !expanded, |el| el.bg_card(cx))
        .hover(|style| {
            if selected {
                style.bg(ink(c::SIDEBAR_SELECTED, cx))
            } else {
                style.bg(ink_alpha(c::ACCENT, 0.65, cx))
            }
        })
        .cursor_pointer()
        .on_click(cx.listener(move |view, _, _, cx| {
            view.select_and_toggle_connection_group(&toggle_group.key, cx);
        }))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap_n(space::_8)
                .items_center()
                .child(
                    if expanded {
                        CellIcon::ChevronDown
                    } else {
                        CellIcon::ChevronRight
                    }
                    .el(I::SM, ink(c::GLYPH, cx)),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_n(if radar { 3. } else { 0. })
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap_n(space::_6)
                                .items_center()
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "conn-group-title-{group_ix}"
                                        )))
                                        .min_w_0()
                                        .flex_shrink(1.)
                                        .tooltip(tip(title_tip))
                                        .child(cell_bridge::fade_text(
                                            title,
                                            style::CHAT,
                                            false,
                                            ink(c::FOREGROUND, cx),
                                            cx,
                                        )),
                                )
                                .child(outbound_badge(outbound, lang, cx))
                                .child(
                                    Badge::new(count.to_string())
                                        .variant(BadgeVariant::Secondary),
                                )
                                .when(!radar && !subtitle.is_empty(), |el| {
                                    el.child(
                                        cell_bridge::fade_text(
                                            subtitle.clone(),
                                            style::CAPTION,
                                            false,
                                            ink(c::MUTED_FOREGROUND, cx),
                                            cx,
                                        )
                                        .flex_1(),
                                    )
                                }),
                        )
                        .when(radar && !subtitle.is_empty(), |col| {
                            col.child(
                                cell_bridge::fade_text(
                                    subtitle,
                                    style::CAPTION,
                                    false,
                                    ink(c::MUTED_FOREGROUND, cx),
                                    cx,
                                )
                                .w_full(),
                            )
                        }),
                ),
        )
        .child(
            h_flex()
                .shrink0()
                .gap_n(space::_6)
                .items_center()
                .child(
                    v_flex()
                        .debug_selector(move || format!("connection-group-traffic-{group_ix}"))
                        .shrink0()
                        .items_end()
                        .gap_n(space::_2)
                        .when(has_rate, |col| {
                            col.child(live_rate_group(group.upload_rate, group.download_rate, cx))
                        })
                        .child(
                            div()
                                .whitespace_nowrap()
                                .type_style(style::CAPTION.tabular())
                                .mono()
                                .muted_fg(cx)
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
                            .w_n(GROUP_SHARE_WIDTH)
                            .shrink0()
                            .items_center()
                            .justify_center()
                            .gap_n(space::_2)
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
                                    .type_style(style::CAPTION.tabular().in_line(12.))
                                    .mono()
                                    .muted_fg(cx)
                                    .child(format!("{pct}%")),
                            ),
                    )
                })
                .when(
                    tab == ConnectionTab::Active && !group.active_ids.is_empty(),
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
                                div()
                                    .id(SharedString::from(format!("close-group-{group_ix}")))
                                    .debug_selector(move || {
                                        format!("close-connection-group-{group_ix}")
                                    })
                                    .sq(22.)
                                    .centered()
                                    .cursor_pointer()
                                    .tooltip(tip(tr(lang, "connections.close_group")))
                                    .child(CellIcon::Close.el(I::XS, ink(c::GLYPH, cx)))
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        cx.stop_propagation();
                                        view.close_connection_group(&group.active_ids, cx);
                                    }))
                                    .capsule_look(
                                        Look::new()
                                            .hover(ink(c::ACCENT, cx))
                                            .press(ink(c::ACCENT_PRESSED, cx)),
                                    ),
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
        .when(!expanded || count == 0, |el| {
            el.child(
                div()
                    .absolute()
                    .left(px(metrics::PAGE_INSET))
                    .right(px(metrics::PAGE_INSET))
                    .bottom_0()
                    .h_n(line::HAIRLINE)
                    .bg_tone(c::HAIRLINE_SUBTLE, cx),
            )
        })
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w_n(2.)
                .bg(accent.opacity(if selected { 0.95 } else { 0.72 })),
        )
        .into_any_element()
}

pub fn protocol_badge(label: &str, is_udp: bool, _cx: &App) -> impl IntoElement {
    let variant = if is_udp {
        BadgeVariant::Tinted
    } else {
        BadgeVariant::Secondary
    };
    Badge::new(label.to_owned()).variant(variant)
}

pub fn chain_pill(
    id: SharedString,
    label: String,
    outbound: ConnectionOutboundKind,
    cx: &App,
) -> impl IntoElement {
    let wash = if is_dark(cx) { 0.16 } else { 0.11 };
    let tone = match outbound {
        ConnectionOutboundKind::Proxy => c::PRIMARY,
        ConnectionOutboundKind::Direct => c::SUCCESS,
        ConnectionOutboundKind::Tailscale => c::WARNING,
    };
    let fg = ink(tone, cx);
    let bg = ink_alpha(tone, wash, cx);
    let tip_text = label.clone();
    div()
        .id(id)
        .flex_none()
        .max_w_n(220.)
        .min_w_0()
        .overflow_hidden()
        .tooltip(tip(tip_text))
        .child(
            h_flex()
                .max_w_full()
                .min_w_0()
                .overflow_hidden()
                .items_center()
                .px_n(space::_8)
                .py_n(space::_2)
                .child(cell_bridge::fade_text(label, style::CAPTION, false, fg, cx))
                .capsule_look(Look::new().fill(bg)),
        )
}

pub fn live_rate_group(up_rate: u64, down_rate: u64, cx: &App) -> Div {
    h_flex()
        .shrink0()
        .gap_n(space::_6)
        .type_style(style::CAPTION.tabular())
        .mono()
        .when(up_rate > 0, |el| {
            el.child(
                div()
                    .tone_fg(c::INFO, cx)
                    .child(format!("↑ {}", format::rate(up_rate))),
            )
        })
        .when(down_rate > 0, |el| {
            el.child(
                div()
                    .tone_fg(c::PRIMARY, cx)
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
