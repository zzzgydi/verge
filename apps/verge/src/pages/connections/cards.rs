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
    domain::Connection,
    format,
    i18n::{Lang, tr},
    pages::components::tag_pill,
    ui::UiAction,
    view::MainView,
};

use super::{ConnectionGroup, ConnectionTab};

pub const CARD_ROW_HEIGHT: f32 = 68.;
pub const GROUP_HEADER_HEIGHT: f32 = 54.;
pub const GROUP_CHILD_HEIGHT: f32 = 64.;

#[derive(Clone, Debug)]
pub enum CardListItem {
    Single { list_ix: usize, entry_ix: usize },
    GroupHeader(usize),
    GroupChild { entry_ix: usize },
}

impl CardListItem {
    pub fn height(&self) -> Pixels {
        px(match self {
            Self::Single { .. } => CARD_ROW_HEIGHT,
            Self::GroupHeader(_) => GROUP_HEADER_HEIGHT,
            Self::GroupChild { .. } => GROUP_CHILD_HEIGHT,
        })
    }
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

pub fn is_direct_chain(connection: &Connection) -> bool {
    connection.chains.is_empty()
        || connection
            .chains
            .first()
            .is_some_and(|chain| chain.eq_ignore_ascii_case("direct"))
}

pub fn render_cards(view: &MainView, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let (items, sizes, tab) = {
        let table = view.connections_table.read(cx);
        let delegate = table.delegate();
        (
            delegate.card_items.clone(),
            delegate.card_sizes.clone(),
            delegate.tab,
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
                },
                GroupHeader {
                    group: ConnectionGroup,
                    group_ix: usize,
                    expanded: bool,
                },
                GroupChild {
                    connection: Connection,
                    rate: (u64, u64),
                    closed_at: Option<i64>,
                },
                Blank(Pixels),
            }
            let visible: Vec<VisibleRow> = {
                let table = this.connections_table.read(cx);
                let delegate = table.delegate();
                range
                    .map(|ix| match &items[ix] {
                        CardListItem::Single { list_ix, entry_ix } => {
                            if let Some((connection, rate, closed_at)) = delegate.entry(*entry_ix) {
                                VisibleRow::Single {
                                    connection: connection.clone(),
                                    rate,
                                    closed_at,
                                    list_ix: *list_ix,
                                }
                            } else {
                                VisibleRow::Blank(px(CARD_ROW_HEIGHT))
                            }
                        }
                        CardListItem::GroupHeader(group_ix) => {
                            if let Some(group) = delegate.card_groups.get(*group_ix) {
                                VisibleRow::GroupHeader {
                                    expanded: delegate.expanded_groups.contains(&group.key),
                                    group: group.clone(),
                                    group_ix: *group_ix,
                                }
                            } else {
                                VisibleRow::Blank(px(GROUP_HEADER_HEIGHT))
                            }
                        }
                        CardListItem::GroupChild { entry_ix } => {
                            if let Some((connection, rate, closed_at)) = delegate.entry(*entry_ix) {
                                VisibleRow::GroupChild {
                                    connection: connection.clone(),
                                    rate,
                                    closed_at,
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
                    } => render_connection_card(
                        &connection,
                        rate,
                        closed_at,
                        tab,
                        Some(list_ix),
                        false,
                        lang,
                        cx,
                    ),
                    VisibleRow::GroupHeader {
                        group,
                        group_ix,
                        expanded,
                    } => render_group_header(&group, group_ix, expanded, tab, lang, cx),
                    VisibleRow::GroupChild {
                        connection,
                        rate,
                        closed_at,
                    } => render_connection_card(
                        &connection,
                        rate,
                        closed_at,
                        tab,
                        None,
                        true,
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
        .bg(cx.theme().group_box)
        .border_1()
        .border_color(cx.theme().border)
        .rounded(px(metrics::PANEL_RADIUS))
        .shadow(appearance::panel_shadows(cx))
        .child(list)
        .child(Scrollbar::vertical(&view.connections_scroll))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_connection_card(
    connection: &Connection,
    rate: (u64, u64),
    closed_at: Option<i64>,
    tab: ConnectionTab,
    close_selector_ix: Option<usize>,
    nested: bool,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let target = connection_target(connection);
    let target_tooltip = if !connection.host.is_empty() && !connection.destination.is_empty() {
        format!("{} ({})", connection.host, connection.destination)
    } else {
        target.clone()
    };
    let rule = connection_rule(connection);
    let chain_label = connection_chain_label(lang, connection);
    let direct = is_direct_chain(connection);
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
    let pin_conn = connection.clone();
    let can_pin = !crate::domain::ConnectionPinCandidates::from_connection(connection).is_empty();
    let close_id = connection.id.clone();
    let row_id = SharedString::from(format!(
        "conn-card-{}-{}",
        if nested { "c" } else { "s" },
        connection.id
    ));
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
        px(CARD_ROW_HEIGHT)
    };

    let row = v_flex()
        .id(row_id)
        .h(height)
        .w_full()
        .justify_center()
        .gap_1p5()
        .px_3p5()
        .when(nested, |el| {
            el.pl_7().bg(appearance::well_background(cx).opacity(0.45))
        })
        .border_b_1()
        .border_color(cx.theme().border.opacity(0.45))
        .hover(|style| style.bg(cx.theme().list_hover))
        .cursor_pointer()
        .on_click(cx.listener(move |view, _, window, cx| {
            view.open_connection_details_with_status(
                detail_conn.clone(),
                tab == ConnectionTab::Active,
                closed_at,
                window,
                cx,
            );
        }))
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
                                .child(target)
                                .tooltip(move |window, cx| {
                                    Tooltip::new(target_tooltip.clone()).build(window, cx)
                                }),
                        ),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_2()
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
                                    .w(px(24.))
                                    .h(px(24.))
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
                                    .w(px(24.))
                                    .h(px(24.))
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
                        .child(chain_pill(chain_id, chain_label, direct, cx))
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
                        })
                        .when(!connection.process.is_empty(), |el| {
                            el.child(tag_pill(connection.process.clone(), false, cx))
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

    if nested {
        div()
            .relative()
            .w_full()
            .h(height)
            .child(row)
            .child(
                div()
                    .absolute()
                    .left(px(18.))
                    .top(px(0.))
                    .bottom(px(0.))
                    .w(px(2.))
                    .bg(cx.theme().border.opacity(0.75)),
            )
            .into_any_element()
    } else {
        row.into_any_element()
    }
}

fn render_group_header(
    group: &ConnectionGroup,
    group_ix: usize,
    expanded: bool,
    tab: ConnectionTab,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let group_key = group.key.clone();
    let title = group.title.clone();
    let subtitle = group.subtitle.clone();
    let count = group.items.len();
    let active_ids = group.active_ids.clone();
    let has_rate =
        tab == ConnectionTab::Active && (group.upload_rate > 0 || group.download_rate > 0);

    h_flex()
        .id(SharedString::from(format!("conn-group-{group_ix}")))
        .debug_selector(move || format!("connection-group-{group_ix}"))
        .h(px(GROUP_HEADER_HEIGHT))
        .w_full()
        .px_3p5()
        .gap_2()
        .items_center()
        .justify_between()
        .when(expanded, |el| el.bg(appearance::well_background(cx)))
        .border_b_1()
        .border_color(cx.theme().border.opacity(0.55))
        .hover(|style| style.bg(cx.theme().list_hover))
        .cursor_pointer()
        .on_click(cx.listener(move |view, _, _, cx| {
            view.toggle_connection_group(&group_key, cx);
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
                    .size(px(14.))
                    .text_color(cx.theme().muted_foreground),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .font_semibold()
                        .text_color(cx.theme().foreground)
                        .child(title),
                )
                .child(tag_pill(count.to_string(), true, cx))
                .when(!subtitle.is_empty(), |el| {
                    el.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(subtitle),
                    )
                }),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .gap_2p5()
                .items_center()
                .when(has_rate, |el| {
                    el.child(live_rate_group(group.upload_rate, group.download_rate, cx))
                })
                .child(
                    div()
                        .text_xs()
                        .font_features(appearance::tabular_nums())
                        .text_color(cx.theme().muted_foreground)
                        .child(format!(
                            "↑ {} · ↓ {}",
                            format::bytes(group.upload),
                            format::bytes(group.download)
                        )),
                )
                .when(
                    tab == ConnectionTab::Active && !active_ids.is_empty(),
                    |el| {
                        el.child(
                            div()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "close-group-{group_ix}"
                                    )))
                                    .debug_selector(move || {
                                        format!("close-connection-group-{group_ix}")
                                    })
                                    .icon(IconName::Close)
                                    .tooltip(tr(lang, "connections.close_group"))
                                    .accessibility_label(tr(lang, "connections.close_group"))
                                    .xsmall()
                                    .ghost()
                                    .w(px(24.))
                                    .h(px(24.))
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        for id in &active_ids {
                                            view.dispatch(
                                                UiAction::CloseConnection(id.clone()),
                                                cx,
                                            );
                                        }
                                    })),
                                ),
                        )
                    },
                ),
        )
        .into_any_element()
}

fn protocol_badge(label: &str, is_udp: bool, cx: &App) -> Div {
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

pub fn chain_pill(id: SharedString, label: String, direct: bool, cx: &App) -> Stateful<Div> {
    let dark = cx.theme().is_dark();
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
        .when(!direct, |el| {
            el.bg(cx.theme().accent)
                .border_color(
                    cx.theme()
                        .list_active_border
                        .opacity(if dark { 0.55 } else { 0.75 }),
                )
                .text_color(cx.theme().accent_foreground)
        })
        .when(direct, |el| {
            el.bg(cx.theme().success.opacity(if dark { 0.14 } else { 0.08 }))
                .border_color(cx.theme().success.opacity(if dark { 0.32 } else { 0.22 }))
                .text_color(cx.theme().success)
        })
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
