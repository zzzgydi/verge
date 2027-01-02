use super::{
    ProxyPage,
    model::{NODE_ROW_HEIGHT, NodeRow},
};
use crate::{
    cell_bridge,
    domain::{AppError, TAILSCALE_PROXY, TailscaleOutboundMode, TailscaleStatus},
    i18n::{Lang, fmt, tr},
    ui::UiAction,
};
use cell_ui::palette as c;
use cell_ui::prelude::{
    Badge, BadgeVariant, Icon as CellIcon, Look, Menu as CellMenu, MenuItem, TwExt as _,
    TwSurfaceExt as _, ink, ink_alpha,
};
use cell_ui::theme::is_dark;
use cell_ui::tokens::{icon as I, radius, space, style};
use cell_ui::{motion, skin, tip};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

fn delay_semantic_tone(delay_ms: u32) -> cell_ui::Tone {
    match delay_ms {
        0 => c::DESTRUCTIVE,
        1..200 => c::SUCCESS,
        200..800 => c::WARNING,
        _ => c::PRIMARY,
    }
}

pub(super) struct TailnetStatusPresentation {
    pub(super) label: String,
    pub(super) tooltip: String,
    pub(super) dot_color: Hsla,
    pub(super) badge_variant: BadgeVariant,
}

pub(super) fn tailnet_status_presentation(
    name: &str,
    status: &TailscaleStatus,
    lang: Lang,
    cx: &App,
) -> TailnetStatusPresentation {
    if name == TAILSCALE_PROXY {
        match status {
            TailscaleStatus::Authorized { ipv4: Some(ip) } => {
                return TailnetStatusPresentation {
                    label: tr(lang, "proxies.tailscale_tailnet_only").to_owned(),
                    tooltip: fmt(
                        lang,
                        "proxies.tailscale_authorized_ip_tooltip",
                        &[("ip", &ip.to_string())],
                    ),
                    dot_color: ink(c::SUCCESS, cx),
                    badge_variant: BadgeVariant::Success,
                };
            }
            TailscaleStatus::Authorized { ipv4: None } => {
                return TailnetStatusPresentation {
                    label: tr(lang, "proxies.tailscale_tailnet_only").to_owned(),
                    tooltip: tr(lang, "proxies.tailscale_authorized_tooltip").to_owned(),
                    dot_color: ink(c::SUCCESS, cx),
                    badge_variant: BadgeVariant::Success,
                };
            }
            TailscaleStatus::SignIn(_) => {
                return TailnetStatusPresentation {
                    label: tr(lang, "proxies.tailscale_sign_in").to_owned(),
                    tooltip: tr(lang, "proxies.tailscale_sign_in_tooltip").to_owned(),
                    dot_color: ink(c::WARNING, cx),
                    badge_variant: BadgeVariant::Warning,
                };
            }
            TailscaleStatus::AwaitingApproval => {
                return TailnetStatusPresentation {
                    label: tr(lang, "proxies.tailscale_approval").to_owned(),
                    tooltip: tr(lang, "proxies.tailscale_approval_tooltip").to_owned(),
                    dot_color: ink(c::WARNING, cx),
                    badge_variant: BadgeVariant::Warning,
                };
            }
            TailscaleStatus::Unconfirmed => {
                return TailnetStatusPresentation {
                    label: tr(lang, "proxies.tailscale_unconfirmed").to_owned(),
                    tooltip: tr(lang, "proxies.tailscale_unconfirmed_tooltip").to_owned(),
                    dot_color: ink(c::WARNING, cx),
                    badge_variant: BadgeVariant::Warning,
                };
            }
            TailscaleStatus::Unchecked => {}
        }
    }
    TailnetStatusPresentation {
        label: tr(lang, "proxies.tailscale_tailnet_only").to_owned(),
        tooltip: tr(lang, "proxies.tailscale_tailnet_tooltip").to_owned(),
        dot_color: ink_alpha(c::MUTED_FOREGROUND, 0.65, cx),
        badge_variant: BadgeVariant::Secondary,
    }
}

pub(super) fn tailnet_ipv4(name: &str, status: &TailscaleStatus) -> Option<String> {
    if name != TAILSCALE_PROXY {
        return None;
    }
    match status {
        TailscaleStatus::Authorized { ipv4: Some(ip) } => Some(ip.to_string()),
        _ => None,
    }
}

fn group_type_label(kind: &str, lang: Lang) -> SharedString {
    match kind {
        "Selector" => tr(lang, "proxies.type.selector").into(),
        "URLTest" => tr(lang, "proxies.type.url_test").into(),
        "Fallback" => tr(lang, "proxies.type.fallback").into(),
        "LoadBalance" => tr(lang, "proxies.type.load_balance").into(),
        "Relay" => tr(lang, "proxies.type.relay").into(),
        other => other.to_owned().into(),
    }
}

pub(super) fn delay_failure_tooltip(
    tailscale_mode: TailscaleOutboundMode,
    error: Option<&AppError>,
    delay: Option<u32>,
    lang: Lang,
) -> Option<String> {
    if tailscale_mode == TailscaleOutboundMode::ExitNode && (error.is_some() || delay == Some(0)) {
        return Some(tr(lang, "proxies.tailscale_exit_failed_tooltip").to_owned());
    }
    error.map(|err| format!("{}: {}", tr(lang, "proxies.delay_retry"), err.message))
}

pub(super) fn render_tailnet_status_badge(
    id: impl Into<SharedString>,
    debug_id: String,
    status: TailnetStatusPresentation,
    _cx: &App,
) -> AnyElement {
    let tooltip = status.tooltip.clone();
    div()
        .id(id.into())
        .debug_selector(move || debug_id)
        .flex_shrink_0()
        .tooltip(tip(tooltip))
        .child(
            Badge::new(status.label)
                .variant(status.badge_variant)
                .dot(true),
        )
        .into_any_element()
}

pub(super) fn render_group_nav_row(
    ix: usize,
    active: bool,
    compact: bool,
    page: &ProxyPage,
    _hairline: Hsla,
    cx: &mut Context<ProxyPage>,
) -> AnyElement {
    let group = &page.snapshot.groups[ix];
    let route = group
        .selected
        .as_deref()
        .map(|selected| page.resolve_route(selected));
    let active_tailnet_only = route
        .as_ref()
        .is_some_and(|route| route.tailscale_mode == TailscaleOutboundMode::TailnetOnly);
    let delay_view = route.as_ref().map(|route| {
        DelayPresentation::new(route.pending, route.delay, route.error, page.lang, cx)
    });
    let group_name = group.name.clone();
    let group_name_tip = group.name.clone();
    let selected_label = group.selected.clone().unwrap_or_else(|| "—".into());
    let selected_tip = match route.as_ref() {
        Some(route) if route.chained => format!("{selected_label} → {}", route.leaf),
        _ => selected_label.clone(),
    };
    let label_id = format!("proxy-group-{ix}");
    let delay_pill_width = px(if compact { 48. } else { 56. });

    let right_pill = if active_tailnet_only {
        let leaf = route.as_ref().map_or("", |r| r.leaf.as_str());
        let status = tailnet_status_presentation(leaf, &page.tailscale_status, page.lang, cx);
        let tip_text = status.tooltip.clone();
        h_flex()
            .id(SharedString::from(format!("group-delay-{ix}")))
            .debug_selector(move || format!("group-delay-{ix}"))
            .flex_shrink_0()
            .min_w(delay_pill_width)
            .h_n(20.)
            .items_center()
            .justify_end()
            .tooltip(tip(tip_text))
            .child(
                Badge::new(status.label)
                    .variant(status.badge_variant)
                    .dot(true),
            )
            .into_any_element()
    } else if let Some(delay_view) = delay_view {
        let color = delay_view.color;
        let pill_text = if route.as_ref().is_some_and(|r| r.pending) {
            tr(page.lang, "proxies.testing").to_owned()
        } else if route
            .as_ref()
            .is_some_and(|r| r.error.is_some() || r.delay == Some(0))
        {
            delay_view.label
        } else if let Some(ms) = route.as_ref().and_then(|r| r.delay) {
            format!("{ms} ms")
        } else {
            "—".into()
        };
        h_flex()
            .id(SharedString::from(format!("group-delay-{ix}")))
            .debug_selector(move || format!("group-delay-{ix}"))
            .flex_shrink_0()
            .min_w(delay_pill_width)
            .h_n(20.)
            .items_center()
            .justify_end()
            .mono()
            .type_style(style::CAPTION.tabular())
            .text_color(color)
            .whitespace_nowrap()
            .child(pill_text)
            .into_any_element()
    } else {
        div()
            .debug_selector(move || format!("group-delay-{ix}"))
            .flex_shrink_0()
            .w(delay_pill_width)
            .h_n(20.)
            .into_any_element()
    };

    let row_look = if active {
        Look::new()
            .fill(ink(c::SIDEBAR_SELECTED, cx))
            .shadows(skin::selected(cx))
    } else {
        Look::new()
            .hover(ink(c::ACCENT, cx))
            .press(ink(c::ACCENT_PRESSED, cx))
    };

    div()
        .id(SharedString::from(label_id.clone()))
        .debug_selector(move || label_id)
        .role(Role::Tab)
        .aria_label(group.name.clone())
        .aria_selected(active)
        .relative()
        .w_full()
        .pxy(if compact { space::_10 } else { space::_12 }, space::_8)
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| this.select_group(ix, cx)))
        .when(active, |d| {
            d.child(
                div()
                    .absolute()
                    .left(px(3.))
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .w(px(2.5))
                            .h(px(14.))
                            .round_full()
                            .bg(cx.theme().primary),
                    ),
            )
        })
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap_n(space::_4)
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .gap_n(space::_8)
                        .child(
                            div()
                                .id(SharedString::from(format!("group-nav-name-{ix}")))
                                .debug_selector(move || format!("group-nav-name-{ix}"))
                                .grow()
                                .tooltip(tip(group_name_tip))
                                .child(
                                    cell_bridge::fade_text(
                                        group_name,
                                        style::LABEL,
                                        false,
                                        ink(c::FOREGROUND, cx),
                                        cx,
                                    )
                                    .w_full(),
                                ),
                        )
                        .child(
                            div()
                                .debug_selector(move || format!("group-type-{ix}"))
                                .flex_shrink_0()
                                .child(
                                    Badge::new(group_type_label(&group.kind, page.lang)).variant(
                                        if active {
                                            BadgeVariant::Tinted
                                        } else {
                                            BadgeVariant::Secondary
                                        },
                                    ),
                                ),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap_n(space::_8)
                        .child(
                            div()
                                .id(SharedString::from(format!("group-nav-sel-{ix}")))
                                .grow()
                                .tooltip(tip(selected_tip))
                                .child(
                                    cell_bridge::fade_text(
                                        selected_label,
                                        style::CAPTION,
                                        false,
                                        ink(c::MUTED_FOREGROUND, cx),
                                        cx,
                                    )
                                    .w_full(),
                                ),
                        )
                        .child(right_pill),
                ),
        )
        .squircle_look(radius::CONTROL, row_look)
        .into_any_element()
}

pub(super) fn render_group_strip_pill(
    ix: usize,
    active: bool,
    page: &ProxyPage,
    cx: &mut Context<ProxyPage>,
) -> AnyElement {
    let group = &page.snapshot.groups[ix];
    let route = group
        .selected
        .as_deref()
        .map(|selected| page.resolve_route(selected));
    let dot_color = match route.as_ref() {
        Some(route) if route.tailscale_mode == TailscaleOutboundMode::TailnetOnly => {
            tailnet_status_presentation(&route.leaf, &page.tailscale_status, page.lang, cx)
                .dot_color
        }
        Some(route) if route.error.is_some() || route.delay == Some(0) => {
            ink(c::DESTRUCTIVE, cx)
        }
        Some(route) => match route.delay {
            Some(ms) => ink(delay_semantic_tone(ms), cx),
            None => ink_alpha(c::MUTED_FOREGROUND, 0.45, cx),
        },
        None => ink_alpha(c::MUTED_FOREGROUND, 0.45, cx),
    };
    let label_id = format!("proxy-group-{ix}");
    let pill_look = if active {
        Look::new()
            .fill(ink(c::SIDEBAR_SELECTED, cx))
            .shadows(skin::selected(cx))
    } else {
        Look::new()
            .fill(ink(c::CARD, cx))
            .hover(ink(c::ACCENT, cx))
            .press(ink(c::ACCENT_PRESSED, cx))
    };
    h_flex()
        .id(SharedString::from(label_id.clone()))
        .debug_selector(move || label_id)
        .flex_shrink_0()
        .h_n(28.)
        .px_n(space::_10)
        .gap_n(space::_6)
        .items_center()
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| this.select_group(ix, cx)))
        .child(div().sq(6.).round_full().bg(dot_color))
        .child(
            cell_bridge::fade_text(
                group.name.clone(),
                style::LABEL,
                false,
                ink(c::FOREGROUND, cx),
                cx,
            )
            .max_w_n(180.),
        )
        .squircle_look(radius::CONTROL, pill_look)
        .into_any_element()
}

pub(super) fn render_node_row(
    row: &NodeRow,
    page: &ProxyPage,
    cursor: Option<(usize, usize)>,
    _hairline: Hsla,
    window: &mut Window,
    cx: &mut Context<ProxyPage>,
) -> AnyElement {
    let cols = page.columns.max(1);
    let mut line = h_flex().w_full().h_n(NODE_ROW_HEIGHT).items_stretch();
    for col in 0..cols {
        if let Some(&member) = row.members.get(col) {
            line = line.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .p_n(space::_4)
                    .child(card(row.group, member, page, cursor, window, cx)),
            );
        } else {
            line = line.child(div().flex_1().min_w_0().h_full().p_n(space::_4));
        }
    }
    line.into_any_element()
}

pub(super) fn jump_target_group(page: &ProxyPage, proxy: &str) -> Option<usize> {
    (page.mode != Some(crate::domain::RunMode::Global))
        .then(|| page.group_index_by_name(proxy))
        .flatten()
}

fn card(
    group: usize,
    member: usize,
    page: &ProxyPage,
    cursor: Option<(usize, usize)>,
    window: &mut Window,
    cx: &mut Context<ProxyPage>,
) -> AnyElement {
    let entry = &page.snapshot.groups[group];
    let proxy = &entry.members[member];
    let detail = page.snapshot.proxies.get(proxy);
    let has_detail = detail.is_some();
    let selected = entry.selected.as_ref() == Some(proxy);
    let located = page.is_located(&entry.name, proxy);
    let selectable =
        has_detail && matches!(entry.kind.as_str(), "Selector" | "URLTest" | "Fallback");
    let direct_tailscale_mode = page.tailscale_mode(proxy);
    let direct_tailnet_only = direct_tailscale_mode == TailscaleOutboundMode::TailnetOnly;
    let delay = if direct_tailnet_only {
        None
    } else {
        page.delays
            .get(proxy)
            .copied()
            .or_else(|| detail.and_then(|p| p.delay))
    };
    let error = (!direct_tailnet_only)
        .then(|| page.delay_errors.get(proxy))
        .flatten();
    let pending = !direct_tailnet_only && page.pending.contains(proxy);
    let nested_route = detail
        .and_then(|details| details.selected.as_deref())
        .map(|_| page.resolve_route(proxy));
    let effective_tailscale_mode = if direct_tailscale_mode != TailscaleOutboundMode::NotTailscale {
        direct_tailscale_mode
    } else {
        nested_route
            .as_ref()
            .map_or(TailscaleOutboundMode::NotTailscale, |route| {
                route.tailscale_mode
            })
    };
    let tailnet_only = effective_tailscale_mode == TailscaleOutboundMode::TailnetOnly;
    let effective_delay = delay.or_else(|| nested_route.as_ref().and_then(|r| r.delay));
    let effective_error = error.or_else(|| nested_route.as_ref().and_then(|r| r.error));
    let effective_pending = pending || nested_route.as_ref().is_some_and(|r| r.pending);
    let delay_view = DelayPresentation::new(
        effective_pending,
        effective_delay,
        effective_error,
        page.lang,
        cx,
    );
    let failed = !tailnet_only && (effective_error.is_some() || effective_delay == Some(0));
    let failure_tooltip = delay_failure_tooltip(
        effective_tailscale_mode,
        effective_error,
        effective_delay,
        page.lang,
    );
    let nested_group = jump_target_group(page, proxy);
    let nested_leaf = nested_route.as_ref().map(|route| route.leaf.as_str());
    let tailnet_target_name = if direct_tailnet_only {
        proxy.as_str()
    } else {
        nested_leaf.unwrap_or(proxy.as_str())
    };
    let tailnet_ip = tailnet_only
        .then(|| tailnet_ipv4(tailnet_target_name, &page.tailscale_status))
        .flatten();
    let can_test_delay = has_detail && !tailnet_only;
    let select_group = entry.name.clone();
    let select_proxy = proxy.clone();
    let test_proxy = proxy.clone();
    let id = format!(
        "proxy-card-{}-{}",
        entry.name.len(),
        entry.name.clone() + proxy
    );
    let protocol_label: SharedString = detail
        .map_or("Unknown", |p| p.kind.as_str())
        .to_owned()
        .into();
    let mut cap_tags: Vec<&'static str> = Vec::with_capacity(5);
    if let Some(details) = detail {
        for (enabled, label) in [
            (details.udp == Some(true), "UDP"),
            (details.xudp, "XUDP"),
            (details.tfo, "TFO"),
            (details.mptcp, "MPTCP"),
            (details.smux, "SMUX"),
        ] {
            if enabled {
                cap_tags.push(label);
            }
        }
    }
    let metadata = h_flex()
        .debug_selector(move || format!("proxy-meta-{group}-{member}"))
        .gap_n(space::_4)
        .items_center()
        .flex_nowrap()
        .min_w_0()
        .overflow_hidden()
        .child(
            div()
                .flex_shrink_0()
                .child(Badge::new(protocol_label).variant(BadgeVariant::Secondary)),
        )
        .children(cap_tags.into_iter().map(|label| {
            let variant = if label == "UDP" {
                BadgeVariant::Info
            } else {
                BadgeVariant::Secondary
            };
            div()
                .flex_shrink_0()
                .child(Badge::new(label).variant(variant))
        }))
        .when_some(tailnet_ip, |row, ip| {
            row.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .mono()
                    .type_style(style::CAPTION.tabular())
                    .faint_fg(cx)
                    .child(ip),
            )
        });
    let full_name = proxy.clone();
    let copy_name = proxy.clone();
    let menu_group = entry.name.clone();
    let menu_proxy = proxy.clone();
    let menu_test_proxy = proxy.clone();
    let menu_entity = cx.entity().downgrade();
    let keyboard_name = proxy.clone();
    let copy_label = tr(page.lang, "common.copy");
    let select_label = tr(page.lang, "proxies.select_node");
    let test_label = tr(page.lang, "proxies.test_delay");
    let jump_label = tr(page.lang, "proxies.jump_to_group");
    let card_look = if selected {
        Look::new()
            .fill(ink(c::SIDEBAR_SELECTED, cx))
            .shadows(skin::selected(cx))
            .clip()
    } else if located {
        Look::new()
            .fill(ink(c::ACCENT, cx))
            .border(1.5, cx.theme().primary)
            .clip()
    } else if selectable {
        Look::new()
            .fill(ink(c::CARD, cx))
            .hover(ink(c::ACCENT, cx))
            .press(ink(c::ACCENT_PRESSED, cx))
            .clip()
    } else {
        Look::new()
            .fill(ink(c::MUTED, cx))
            .clip()
    };
    let name_color = if failed && !selected {
        ink(c::MUTED_FOREGROUND, cx)
    } else {
        ink(c::FOREGROUND, cx)
    };
    let surface_id = format!("{id}-surface");
    let ctx_id = format!("{id}-ctx");
    let card_button = gpui_kit::base::Button::new(SharedString::from(id))
        .role(Role::RadioButton)
        .accessibility_label(format!("{}: {}", entry.name, proxy))
        .aria_selected(selected)
        .aria_toggled(if selected {
            accesskit::Toggled::True
        } else {
            accesskit::Toggled::False
        })
        .disabled(!selectable)
        .tab_stop(cursor == Some((group, member)))
        .when(cursor == Some((group, member)), |button| {
            button.track_focus(&page.node_focus)
        })
        .focus_visible(|s| {
            s.border_2()
                .border_color(ink(c::RING, cx))
                .rounded(px(radius::CARD))
        })
        .tooltip(tip(full_name))
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers.platform && event.keystroke.key == "c" {
                cx.write_to_clipboard(ClipboardItem::new_string(keyboard_name.clone()));
                cx.stop_propagation();
            } else if matches!(
                event.keystroke.key.as_str(),
                "up" | "down" | "left" | "right"
            ) {
                this.move_cursor(group, member, &event.keystroke.key, window, cx);
                cx.stop_propagation();
            }
        }))
        .debug_selector(move || format!("proxy-card-{group}-{member}"))
        .relative()
        .overflow_hidden()
        .size_full()
        .min_w_0()
        .pl_n(space::_14)
        .pr_n(space::_12)
        .gap_n(space::_10)
        .when(selectable, |this| this.cursor_pointer())
        .on_click(cx.listener(move |this, _, window, cx| {
            if selectable {
                this.cursor = Some((group, member));
                this.located_node = None;
                this.node_focus.focus(window, cx);
                this.dispatch(
                    UiAction::SelectProxy {
                        group: select_group.clone(),
                        proxy: select_proxy.clone(),
                    },
                    cx,
                );
            }
        }))
        .when(selected, |d| {
            d.child(
                div()
                    .absolute()
                    .left(px(4.))
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .w(px(2.5))
                            .h(px(20.))
                            .round_full()
                            .bg(cx.theme().primary),
                    ),
            )
        })
        .child(
            v_flex()
                .grow()
                .gap_n(space::_2)
                .child(
                    div()
                        .debug_selector(move || format!("proxy-name-{group}-{member}"))
                        .w_full()
                        .min_w_0()
                        .child(
                            cell_bridge::fade_text(
                                proxy.clone(),
                                style::BASE,
                                false,
                                name_color,
                                cx,
                            )
                            .w_full(),
                        ),
                )
                .child(metadata),
        )
        .child(if tailnet_only {
            let status = tailnet_status_presentation(
                tailnet_target_name,
                &page.tailscale_status,
                page.lang,
                cx,
            );
            render_tailnet_status_badge(
                format!("tailnet-status-{group}-{member}"),
                format!("tailnet-status-{group}-{member}"),
                status,
                cx,
            )
        } else {
            Button::new(SharedString::from(format!("delay-{group}-{member}")))
                .debug_selector(move || format!("delay-{group}-{member}"))
                .accessibility_label(format!("{}: {}", proxy, delay_view.label))
                .xsmall()
                .h_n(DELAY_BUTTON_HEIGHT)
                .px_n(DELAY_BUTTON_PADDING_X)
                .justify_center()
                .flex_shrink_0()
                .rounded(px(radius::FULL))
                .custom(delay_view.button_style(cx))
                .child(
                    h_flex()
                        .items_center()
                        .gap_n(space::_4)
                        .when(effective_pending, |row| {
                            row.child(motion::spin(
                                CellIcon::Spinner.el(I::XS, delay_view.color),
                                SharedString::from(format!("delay-spin-{group}-{member}")),
                            ))
                        })
                        .child(delay_view.content(group, member)),
                )
                .when(detail.is_some() && !effective_pending, |button| {
                    button.cursor_pointer()
                })
                .disabled(detail.is_none())
                .when_some(failure_tooltip, |this, tip_text| this.tooltip(tip_text))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.dispatch(this.delay_action(&test_proxy), cx);
                }))
                .into_any_element()
        });

    let card_surface = div()
        .id(SharedString::from(surface_id))
        .w_full()
        .h_n(NODE_ROW_HEIGHT - space::_8)
        .min_w_0()
        .child(card_button)
        .squircle_look(radius::CARD, card_look);

    cell_bridge::cell_context_menu(
        SharedString::from(ctx_id),
        card_surface,
        window,
        cx,
        move |dismiss| {
            let mut menu = CellMenu::new(SharedString::from(format!(
                "proxy-ctx-menu-{group}-{member}"
            )))
            .width(196.);
            if selectable && !selected {
                let entity = menu_entity.clone();
                let group_name = menu_group.clone();
                let proxy_name = menu_proxy.clone();
                let dismiss_item = dismiss.clone();
                menu = menu.item(
                    MenuItem::new(
                        SharedString::from(format!("ctx-select-{group}-{member}")),
                        select_label,
                    )
                    .icon(CellIcon::Check)
                    .on_click(move |_, window, cx| {
                        dismiss_item(window, cx);
                        let _ = entity.update(cx, |this, cx| {
                            this.dispatch(
                                UiAction::SelectProxy {
                                    group: group_name.clone(),
                                    proxy: proxy_name.clone(),
                                },
                                cx,
                            );
                        });
                    }),
                );
            }
            if can_test_delay {
                let entity = menu_entity.clone();
                let proxy_name = menu_test_proxy.clone();
                let dismiss_item = dismiss.clone();
                menu = menu.item(
                    MenuItem::new(
                        SharedString::from(format!("ctx-test-{group}-{member}")),
                        test_label,
                    )
                    .icon(CellIcon::Bolt)
                    .on_click(move |_, window, cx| {
                        dismiss_item(window, cx);
                        let _ = entity.update(cx, |this, cx| {
                            this.dispatch(this.delay_action(&proxy_name), cx);
                        });
                    }),
                );
            }
            if let Some(target_group) = nested_group {
                let entity = menu_entity.clone();
                let dismiss_item = dismiss.clone();
                menu = menu.item(
                    MenuItem::new(
                        SharedString::from(format!("ctx-jump-{group}-{member}")),
                        jump_label,
                    )
                    .icon(CellIcon::Globe)
                    .on_click(move |_, window, cx| {
                        dismiss_item(window, cx);
                        let _ = entity.update(cx, |this, cx| {
                            this.jump_to_group(target_group, window, cx);
                        });
                    }),
                );
            }
            let name = copy_name.clone();
            let dismiss_item = dismiss.clone();
            menu.item(
                MenuItem::new(
                    SharedString::from(format!("ctx-copy-{group}-{member}")),
                    copy_label,
                )
                .icon(CellIcon::Copy)
                .on_click(move |_, window, cx| {
                    dismiss_item(window, cx);
                    cx.write_to_clipboard(ClipboardItem::new_string(name.clone()));
                }),
            )
        },
    )
}

pub(super) const DELAY_BUTTON_HEIGHT: f32 = 22.0;
const DELAY_BUTTON_PADDING_X: f32 = space::_8;
const DELAY_TEXT_STYLE: style::TypeStyle = style::CAPTION.tabular().in_line(14.);
const DELAY_COMPACT_TEXT_STYLE: style::TypeStyle = style::TypeStyle {
    size: 10.0,
    ..DELAY_TEXT_STYLE
};

pub(super) fn delay_button_hover_bg(cx: &App) -> Hsla {
    ink(c::ACCENT, cx)
}

pub(super) fn delay_button_active_bg(cx: &App) -> Hsla {
    ink(c::ACCENT_PRESSED, cx)
}

/// Text and color are derived together, including while the pointer stays on the button.
pub(super) struct DelayPresentation {
    pub(super) label: String,
    pub(super) color: Hsla,
    pill_bg: Hsla,
    text_style: style::TypeStyle,
}

impl DelayPresentation {
    pub(super) fn new(
        pending: bool,
        delay: Option<u32>,
        error: Option<&crate::domain::AppError>,
        lang: crate::i18n::Lang,
        cx: &App,
    ) -> Self {
        let dark = is_dark(cx);
        let neutral = ink(c::MUTED_FOREGROUND, cx);
        let danger_tone = c::DESTRUCTIVE;
        let tint_alpha = if dark { 0.16 } else { 0.11 };
        let (key, color, pill_bg) = if pending {
            ("proxies.testing", neutral, transparent_black())
        } else if let Some(error) = error {
            let key = if error.code == crate::domain::ErrorCode::RequestTimeout {
                "proxies.timeout"
            } else {
                "proxies.delay_failed"
            };
            (
                key,
                ink(danger_tone, cx),
                ink_alpha(danger_tone, tint_alpha, cx),
            )
        } else {
            match delay {
                Some(0) => (
                    "proxies.timeout",
                    ink(danger_tone, cx),
                    ink_alpha(danger_tone, tint_alpha, cx),
                ),
                Some(ms) => {
                    let (color, pill_bg) = match cell_bridge::delay_badge_variant(ms) {
                        BadgeVariant::Danger => (
                            ink(c::DESTRUCTIVE_TEXT, cx),
                            ink_alpha(c::DESTRUCTIVE, tint_alpha, cx),
                        ),
                        BadgeVariant::Success => (
                            ink(c::SUCCESS, cx),
                            ink_alpha(c::SUCCESS, tint_alpha, cx),
                        ),
                        BadgeVariant::Warning => (
                            ink(c::WARNING, cx),
                            ink_alpha(c::WARNING, tint_alpha, cx),
                        ),
                        _ => {
                            let primary = cx.theme().primary;
                            (primary, primary.opacity(tint_alpha))
                        }
                    };
                    return Self {
                        label: format!("{ms} ms"),
                        color,
                        pill_bg,
                        text_style: DELAY_TEXT_STYLE,
                    };
                }
                None => ("proxies.test_delay", neutral, transparent_black()),
            }
        };
        let label = tr(lang, key);
        Self {
            label: label.into(),
            color,
            pill_bg,
            text_style: if label.is_ascii() && label.len() > 6 {
                DELAY_COMPACT_TEXT_STYLE
            } else {
                DELAY_TEXT_STYLE
            },
        }
    }

    fn content(&self, group: usize, member: usize) -> Div {
        div()
            .debug_selector(move || format!("delay-label-{group}-{member}"))
            .flex_shrink_0()
            .whitespace_nowrap()
            .mono()
            .type_style(self.text_style)
            .text_color(self.color)
            .child(self.label.clone())
    }

    pub(super) fn button_style(&self, cx: &App) -> ButtonCustomVariant {
        ButtonCustomVariant::new(cx)
            .foreground(self.color)
            .color(self.pill_bg)
            .hover(delay_button_hover_bg(cx))
            .active(delay_button_active_bg(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use std::{cell::RefCell, rc::Rc};

    struct DelayProbe {
        pending: bool,
        delay: Option<u32>,
        color: Rc<RefCell<Option<Hsla>>>,
    }
    impl Render for DelayProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let presentation =
                DelayPresentation::new(self.pending, self.delay, None, crate::i18n::Lang::En, cx);
            let color = self.color.clone();
            Button::new("delay-probe")
                .debug_selector(|| "delay-probe".into())
                .w(px(120.))
                .h_n(DELAY_BUTTON_HEIGHT)
                .custom(presentation.button_style(cx))
                .loading(self.pending)
                .label(presentation.label)
                .child(
                    canvas(
                        |_, _, _| (),
                        move |_, _, window, _| {
                            *color.borrow_mut() = Some(window.text_style().color);
                        },
                    )
                    .size(px(1.)),
                )
                .on_click(|_, _, _| {})
        }
    }

    #[gpui_kit::test]
    fn completed_delay_keeps_its_color_under_hover_and_press(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let color = Rc::new(RefCell::new(None));
        let probe_color = color.clone();
        let (probe, cx) = cx.add_window_view(|_, _| DelayProbe {
            pending: true,
            delay: None,
            color: probe_color,
        });
        cx.run_until_parked();
        let bounds = cx.debug_bounds("delay-probe").unwrap();
        cx.simulate_mouse_move(bounds.center(), None, Modifiers::default());
        // The pointer does not move when a result arrives.
        cx.update(|_, cx| {
            probe.update(cx, |probe, cx| {
                probe.pending = false;
                probe.delay = Some(42);
                cx.notify();
            })
        });
        cx.run_until_parked();
        let expected = cx.update(|_, cx| ink(delay_semantic_tone(42), cx));
        assert_eq!(*color.borrow(), Some(expected));
        cx.simulate_mouse_down(bounds.center(), MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        assert_eq!(*color.borrow(), Some(expected));
        cx.simulate_mouse_up(bounds.center(), MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(point(px(300.), px(300.)), None, Modifiers::default());
        cx.run_until_parked();
        assert_eq!(*color.borrow(), Some(expected));
    }

    #[gpui_kit::test]
    fn delay_presentation_uses_compact_long_labels_and_distinct_hover_fills(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::component::theme::ThemeMode;

        cx.update(gpui_kit::init);
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            cx.update(|cx| {
                crate::appearance::apply(mode, cx);
                let normal = DelayPresentation::new(false, Some(76), None, Lang::En, cx);
                assert_eq!(normal.label, "76 ms");
                assert_eq!(normal.text_style, DELAY_TEXT_STYLE);
                let timeout = DelayPresentation::new(false, Some(0), None, Lang::ZhCn, cx);
                assert_eq!(timeout.text_style, normal.text_style);
                assert_eq!(timeout.color, ink(c::DESTRUCTIVE, cx));
                let english = DelayPresentation::new(false, Some(0), None, Lang::En, cx);
                assert!(english.text_style.size < normal.text_style.size);

                let failed_err = AppError::new(
                    crate::domain::ErrorCode::ProxyDelayFailed,
                    "connection refused",
                );
                let failed = DelayPresentation::new(false, None, Some(&failed_err), Lang::En, cx);
                assert_eq!(failed.label, "Failed");
                assert_eq!(failed.color, ink(c::DESTRUCTIVE, cx));

                let hover = delay_button_hover_bg(cx);
                let active = delay_button_active_bg(cx);
                assert_ne!(hover, active);
                assert_eq!(
                    normal.button_style(cx),
                    ButtonCustomVariant::new(cx)
                        .foreground(normal.color)
                        .color(normal.pill_bg)
                        .hover(hover)
                        .active(active)
                );
            });
        }
    }
}
