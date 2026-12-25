use super::{
    ProxyPage,
    model::{NODE_ROW_HEIGHT, NodeRow},
};
use crate::{
    appearance::{self, metrics},
    domain::{AppError, TAILSCALE_PROXY, TailscaleOutboundMode, TailscaleStatus},
    i18n::{Lang, fmt, tr},
    ui::UiAction,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex,
    menu::{ContextMenuExt as _, PopupMenuItem},
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

pub(super) struct TailnetStatusPresentation {
    pub(super) label: String,
    pub(super) tooltip: String,
    pub(super) dot_color: Hsla,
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
                    dot_color: cx.theme().success,
                };
            }
            TailscaleStatus::Authorized { ipv4: None } => {
                return TailnetStatusPresentation {
                    label: tr(lang, "proxies.tailscale_tailnet_only").to_owned(),
                    tooltip: tr(lang, "proxies.tailscale_authorized_tooltip").to_owned(),
                    dot_color: cx.theme().success,
                };
            }
            TailscaleStatus::SignIn(_) => {
                return TailnetStatusPresentation {
                    label: tr(lang, "proxies.tailscale_sign_in").to_owned(),
                    tooltip: tr(lang, "proxies.tailscale_sign_in_tooltip").to_owned(),
                    dot_color: cx.theme().warning,
                };
            }
            TailscaleStatus::AwaitingApproval => {
                return TailnetStatusPresentation {
                    label: tr(lang, "proxies.tailscale_approval").to_owned(),
                    tooltip: tr(lang, "proxies.tailscale_approval_tooltip").to_owned(),
                    dot_color: cx.theme().warning,
                };
            }
            TailscaleStatus::Unconfirmed => {
                return TailnetStatusPresentation {
                    label: tr(lang, "proxies.tailscale_unconfirmed").to_owned(),
                    tooltip: tr(lang, "proxies.tailscale_unconfirmed_tooltip").to_owned(),
                    dot_color: cx.theme().warning,
                };
            }
            TailscaleStatus::Unchecked => {}
        }
    }
    TailnetStatusPresentation {
        label: tr(lang, "proxies.tailscale_tailnet_only").to_owned(),
        tooltip: tr(lang, "proxies.tailscale_tailnet_tooltip").to_owned(),
        dot_color: cx.theme().muted_foreground.opacity(0.65),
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
    cx: &App,
) -> AnyElement {
    let tooltip = status.tooltip.clone();
    h_flex()
        .id(id.into())
        .debug_selector(move || debug_id.clone())
        .h(px(metrics::COMPACT_CONTROL))
        .px_2()
        .gap_1p5()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .rounded(px(6.))
        .bg(appearance::well_background(cx))
        .border_1()
        .border_color(cx.theme().border.opacity(0.8))
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .child(
            div()
                .size(px(6.))
                .rounded_full()
                .flex_shrink_0()
                .bg(status.dot_color),
        )
        .child(
            div()
                .text_size(px(11.5))
                .font_medium()
                .whitespace_nowrap()
                .text_color(cx.theme().muted_foreground)
                .child(status.label),
        )
        .into_any_element()
}

fn protocol_badge(text: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(5.))
        .py(px(0.5))
        .rounded(px(4.))
        .text_size(px(11.))
        .line_height(px(15.))
        .font_medium()
        .bg(cx.theme().muted.opacity(0.85))
        .border_1()
        .border_color(cx.theme().border.opacity(0.65))
        .text_color(cx.theme().foreground.opacity(0.78))
        .child(text.into())
}

fn capability_badge(text: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(4.5))
        .py(px(0.5))
        .rounded(px(4.))
        .text_size(px(10.5))
        .line_height(px(15.))
        .bg(appearance::well_background(cx))
        .border_1()
        .border_color(cx.theme().border.opacity(0.55))
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

pub(super) fn render_group_nav_row(
    ix: usize,
    active: bool,
    match_count: Option<usize>,
    compact: bool,
    page: &ProxyPage,
    hairline: Hsla,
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
    let count_text = match match_count {
        Some(matched) => format!("{matched}/{}", group.members.len()),
        None => group.members.len().to_string(),
    };
    let dark = cx.theme().is_dark();
    let label_id = format!("proxy-group-{ix}");
    let delay_pill_width = px(if compact { 48. } else { 52. });

    let right_pill = if active_tailnet_only {
        let leaf = route.as_ref().map_or("", |r| r.leaf.as_str());
        let status = tailnet_status_presentation(leaf, &page.tailscale_status, page.lang, cx);
        let tip = status.tooltip.clone();
        h_flex()
            .id(SharedString::from(format!("group-delay-{ix}")))
            .debug_selector(move || format!("group-delay-{ix}"))
            .flex_shrink_0()
            .w(delay_pill_width)
            .h(px(20.))
            .px(px(3.))
            .gap_1()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .bg(cx.theme().muted)
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .child(
                div()
                    .size(px(5.))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(status.dot_color),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(10.5))
                    .font_medium()
                    .text_color(cx.theme().muted_foreground)
                    .child(status.label),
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
            .h(px(20.))
            .px(px(4.))
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .bg(color.opacity(if dark { 0.12 } else { 0.07 }))
            .text_size(px(11.))
            .font_semibold()
            .font_features(appearance::tabular_nums())
            .text_color(color)
            .whitespace_nowrap()
            .child(pill_text)
            .into_any_element()
    } else {
        div()
            .debug_selector(move || format!("group-delay-{ix}"))
            .flex_shrink_0()
            .w(delay_pill_width)
            .h(px(20.))
            .into_any_element()
    };

    div()
        .id(SharedString::from(label_id.clone()))
        .debug_selector(move || label_id.clone())
        .role(Role::Tab)
        .aria_label(group.name.clone())
        .aria_selected(active)
        .relative()
        .w_full()
        .pl(px(if compact { 10. } else { 12. }))
        .pr(px(if compact { 12. } else { 14. }))
        .py(px(10.))
        .border_b_1()
        .border_color(hairline)
        .cursor_pointer()
        .when(active, |row| row.bg(cx.theme().list_active))
        .when(!active, |row| row.hover(|s| s.bg(cx.theme().list_hover)))
        .on_click(cx.listener(move |this, _, _, cx| this.select_group(ix, cx)))
        .when(active, |row| {
            row.child(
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
            v_flex()
                .w_full()
                .min_w_0()
                .gap(px(5.))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .id(SharedString::from(format!("group-nav-name-{ix}")))
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.))
                                .line_height(px(18.))
                                .when(active, |t| t.font_semibold())
                                .when(!active, |t| t.font_medium())
                                .text_color(if active {
                                    cx.theme().accent_foreground
                                } else {
                                    cx.theme().foreground
                                })
                                .tooltip(move |window, cx| {
                                    Tooltip::new(group_name_tip.clone()).build(window, cx)
                                })
                                .child(group_name),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .px(px(5.))
                                .py(px(1.))
                                .rounded(px(4.))
                                .bg(if active {
                                    cx.theme().primary.opacity(if dark { 0.2 } else { 0.12 })
                                } else {
                                    cx.theme().muted.opacity(0.8)
                                })
                                .text_size(px(10.5))
                                .line_height(px(14.))
                                .text_color(if active {
                                    cx.theme().accent_foreground
                                } else {
                                    cx.theme().muted_foreground
                                })
                                .child(group_type_label(&group.kind, page.lang)),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(11.))
                                .font_features(appearance::tabular_nums())
                                .text_color(if match_count.is_some() {
                                    cx.theme().primary
                                } else {
                                    cx.theme().muted_foreground
                                })
                                .child(count_text),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap_1p5()
                        .child(
                            div()
                                .id(SharedString::from(format!("group-nav-sel-{ix}")))
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(11.5))
                                .line_height(px(16.))
                                .text_color(cx.theme().muted_foreground)
                                .tooltip(move |window, cx| {
                                    Tooltip::new(selected_tip.clone()).build(window, cx)
                                })
                                .child(selected_label),
                        )
                        .child(right_pill),
                ),
        )
        .into_any_element()
}

pub(super) fn render_group_strip_pill(
    ix: usize,
    active: bool,
    match_count: Option<usize>,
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
        Some(route) if route.error.is_some() || route.delay == Some(0) => cx.theme().danger,
        Some(route) => match route.delay {
            Some(ms) => appearance::delay_color(ms, cx),
            None => cx.theme().muted_foreground.opacity(0.45),
        },
        None => cx.theme().muted_foreground.opacity(0.45),
    };
    let label_id = format!("proxy-group-{ix}");
    let count_text = match match_count {
        Some(matched) => format!("{matched}/{}", group.members.len()),
        None => group.members.len().to_string(),
    };
    h_flex()
        .id(SharedString::from(label_id.clone()))
        .debug_selector(move || label_id.clone())
        .flex_shrink_0()
        .h(px(28.))
        .px_2p5()
        .gap_1p5()
        .items_center()
        .rounded(px(6.))
        .border_1()
        .cursor_pointer()
        .when(active, |pill| {
            pill.bg(cx.theme().list_active)
                .border_color(cx.theme().list_active_border)
                .text_color(cx.theme().accent_foreground)
        })
        .when(!active, |pill| {
            pill.bg(cx.theme().group_box)
                .border_color(cx.theme().border)
                .text_color(cx.theme().foreground)
                .hover(|s| s.bg(cx.theme().list_hover))
        })
        .on_click(cx.listener(move |this, _, _, cx| this.select_group(ix, cx)))
        .child(
            div()
                .size(px(6.))
                .rounded_full()
                .flex_shrink_0()
                .bg(dot_color),
        )
        .child(
            div()
                .text_xs()
                .font_medium()
                .whitespace_nowrap()
                .child(group.name.clone()),
        )
        .child(
            div()
                .text_size(px(10.5))
                .font_features(appearance::tabular_nums())
                .text_color(cx.theme().muted_foreground)
                .child(count_text),
        )
        .into_any_element()
}

pub(super) fn render_node_row(
    row: &NodeRow,
    page: &ProxyPage,
    hairline: Hsla,
    cx: &mut Context<ProxyPage>,
) -> AnyElement {
    let cols = page.columns.max(1);
    let mut line = h_flex()
        .w_full()
        .h(px(NODE_ROW_HEIGHT))
        .border_b_1()
        .border_color(hairline)
        .items_stretch();
    for col in 0..cols {
        let has_right_hairline = col + 1 < cols;
        if let Some(&member) = row.members.get(col) {
            line = line.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .when(has_right_hairline, |slot| {
                        slot.border_r_1().border_color(hairline)
                    })
                    .child(card(row.group, member, page, cx)),
            );
        } else {
            line = line.child(div().flex_1().min_w_0().h_full());
        }
    }
    line.into_any_element()
}

pub(super) fn jump_target_group(page: &ProxyPage, proxy: &str) -> Option<usize> {
    (page.mode != Some(crate::domain::RunMode::Global))
        .then(|| page.group_index_by_name(proxy))
        .flatten()
}

fn card(group: usize, member: usize, page: &ProxyPage, cx: &mut Context<ProxyPage>) -> AnyElement {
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
    let nested_leaf = nested_route.as_ref().map(|route| route.leaf.clone());
    let tailnet_target_name = if direct_tailnet_only {
        proxy.as_str()
    } else {
        nested_leaf.as_deref().unwrap_or(proxy.as_str())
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
    let mut metadata = h_flex()
        .gap_1p5()
        .items_center()
        .min_w_0()
        .overflow_hidden()
        .child(protocol_badge(
            detail.map_or("Unknown", |p| p.kind.as_str()).to_owned(),
            cx,
        ));
    if let Some(details) = detail {
        for (enabled, name) in [
            (details.udp == Some(true), "UDP"),
            (details.xudp, "XUDP"),
            (details.tfo, "TFO"),
            (details.mptcp, "MPTCP"),
            (details.smux, "SMUX"),
        ] {
            if enabled {
                metadata = metadata.child(capability_badge(name, cx));
            }
        }
        if let Some(leaf) = nested_leaf.as_ref() {
            let dark = cx.theme().is_dark();
            metadata = metadata.child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .min_w_0()
                    .px(px(5.))
                    .py(px(0.5))
                    .rounded(px(4.))
                    .bg(if selected {
                        cx.theme().primary.opacity(if dark { 0.16 } else { 0.12 })
                    } else {
                        cx.theme().accent.opacity(0.85)
                    })
                    .border_1()
                    .border_color(cx.theme().list_active_border.opacity(if selected {
                        0.75
                    } else {
                        0.5
                    }))
                    .child(
                        Icon::new(gpui_kit::assets::IconName::Layers)
                            .size(px(10.5))
                            .flex_shrink_0()
                            .text_color(cx.theme().accent_foreground),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.))
                            .line_height(px(15.))
                            .text_color(cx.theme().accent_foreground)
                            .child(leaf.clone()),
                    ),
            );
        }
        if let Some(ip) = tailnet_ip {
            metadata = metadata.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(5.))
                    .py(px(0.5))
                    .rounded(px(4.))
                    .bg(cx.theme().muted.opacity(0.7))
                    .text_size(px(10.5))
                    .line_height(px(15.))
                    .font_features(appearance::tabular_nums())
                    .text_color(cx.theme().muted_foreground)
                    .child(ip),
            );
        }
    }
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
    let cursor = page.keyboard_cursor();
    let dark = cx.theme().is_dark();
    gpui_kit::base::Button::new(SharedString::from(id.clone()))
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
        .focus_visible(|s| s.border_2().border_color(cx.theme().ring))
        .tooltip(move |window, cx| Tooltip::new(full_name.clone()).build(window, cx))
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
        .px(px(metrics::ITEM_INSET))
        .gap(px(metrics::ITEM_GAP))
        .when(selected, |this| this.bg(cx.theme().list_active))
        .when(!selected && located, |this| {
            this.bg(cx.theme().accent.opacity(0.65))
        })
        .when(located, |this| {
            this.border_1()
                .border_color(cx.theme().primary.opacity(0.75))
        })
        .when(selected, |this| {
            this.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(3.))
                    .bg(selection_color(cx)),
            )
        })
        .when(selectable, |this| {
            this.cursor_pointer().when(!selected, |this| {
                this.hover(|this| this.bg(cx.theme().list_hover))
            })
        })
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
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .debug_selector(move || format!("proxy-name-{group}-{member}"))
                                .flex_1()
                                .min_w_0()
                                .text_size(px(13.5))
                                .line_height(px(18.))
                                .when(selected, |title| title.font_semibold())
                                .when(!selected, |title| title.font_medium())
                                .text_color(if failed && !selected {
                                    cx.theme().muted_foreground
                                } else {
                                    cx.theme().foreground
                                })
                                .truncate()
                                .child(proxy.clone()),
                        )
                        .when(selected, |title_row| {
                            title_row.child(
                                div()
                                    .debug_selector(move || {
                                        format!("proxy-marker-{group}-{member}")
                                    })
                                    .flex_shrink_0()
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(px(4.))
                                    .bg(cx.theme().primary.opacity(if dark { 0.2 } else { 0.12 }))
                                    .text_size(px(10.5))
                                    .line_height(px(14.))
                                    .font_semibold()
                                    .text_color(cx.theme().accent_foreground)
                                    .child(tr(page.lang, "proxies.active_badge")),
                            )
                        }),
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
                .min_w(px(DELAY_BUTTON_MIN_WIDTH))
                .h(px(DELAY_BUTTON_HEIGHT))
                .px(px(DELAY_BUTTON_PADDING_X))
                .flex_shrink_0()
                .rounded(px(5.))
                .border_1()
                .border_color(delay_view.color.opacity(0.24))
                .custom(delay_view.button_style(cx))
                // Keep the foreground on the content as well: pointer/disabled styles
                // must never replace the color of a newly received measurement.
                .child(delay_view.content(effective_pending, group, member))
                .disabled(detail.is_none())
                .loading(effective_pending)
                .when_some(failure_tooltip, |this, tip| this.tooltip(tip))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.dispatch(
                        UiAction::TestDelay {
                            proxy: test_proxy.clone(),
                            url: "https://www.gstatic.com/generate_204".into(),
                            timeout_ms: 5_000,
                        },
                        cx,
                    );
                }))
                .into_any_element()
        })
        .context_menu(move |menu, _, _| {
            let name = copy_name.clone();
            let mut menu = menu;
            if selectable && !selected {
                let entity = menu_entity.clone();
                let group_name = menu_group.clone();
                let proxy_name = menu_proxy.clone();
                menu = menu.item(PopupMenuItem::new(select_label).on_click(move |_, _, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        this.dispatch(
                            UiAction::SelectProxy {
                                group: group_name.clone(),
                                proxy: proxy_name.clone(),
                            },
                            cx,
                        );
                    });
                }));
            }
            if can_test_delay {
                let entity = menu_entity.clone();
                let proxy_name = menu_test_proxy.clone();
                menu = menu.item(PopupMenuItem::new(test_label).on_click(move |_, _, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        this.dispatch(
                            UiAction::TestDelay {
                                proxy: proxy_name.clone(),
                                url: "https://www.gstatic.com/generate_204".into(),
                                timeout_ms: 5_000,
                            },
                            cx,
                        );
                    });
                }));
            }
            if let Some(target_group) = nested_group {
                let entity = menu_entity.clone();
                menu = menu.item(
                    PopupMenuItem::new(jump_label).on_click(move |_, window, cx| {
                        let _ = entity.update(cx, |this, cx| {
                            this.jump_to_group(target_group, window, cx);
                        });
                    }),
                );
            }
            menu.item(PopupMenuItem::new(copy_label).on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(name.clone()));
            }))
        })
        .into_any_element()
}

fn selection_color(cx: &App) -> Hsla {
    cx.theme().primary
}

pub(super) const DELAY_BUTTON_MIN_WIDTH: f32 = 76.0;
pub(super) const DELAY_BUTTON_HEIGHT: f32 = 24.0;
const DELAY_BUTTON_PADDING_X: f32 = 7.5;
const SIGNAL_BAR_HEIGHTS: [f32; 4] = [3.5, 6.0, 8.5, 11.0];
const SIGNAL_BAR_WIDTH: f32 = 2.0;
const SIGNAL_BAR_GAP: f32 = 1.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DelayIcon {
    SignalBars(u8),
    Glyph(gpui_kit::assets::IconName),
}

fn signal_bars_for_delay(ms: u32) -> u8 {
    if ms < 100 {
        4
    } else if ms < 200 {
        3
    } else if ms < 500 {
        2
    } else {
        1
    }
}

fn render_signal_bars(active_bars: u8, color: Hsla, group: usize, member: usize) -> AnyElement {
    let inactive_color = color.opacity(0.22);
    h_flex()
        .h(px(12.))
        .items_end()
        .gap(px(SIGNAL_BAR_GAP))
        .flex_shrink_0()
        .children(
            SIGNAL_BAR_HEIGHTS
                .into_iter()
                .enumerate()
                .map(move |(ix, height)| {
                    let bar_color = if (ix as u8) < active_bars {
                        color
                    } else {
                        inactive_color
                    };
                    div()
                        .debug_selector(move || format!("delay-signal-bar-{group}-{member}-{ix}"))
                        .w(px(SIGNAL_BAR_WIDTH))
                        .h(px(height))
                        .flex_shrink_0()
                        .rounded(px(1.))
                        .bg(bar_color)
                }),
        )
        .into_any_element()
}

/// Text and color are derived together, including while the pointer stays on the button.
pub(super) struct DelayPresentation {
    pub(super) label: String,
    pub(super) color: Hsla,
    pub(super) icon: Option<DelayIcon>,
}

impl DelayPresentation {
    pub(super) fn new(
        pending: bool,
        delay: Option<u32>,
        error: Option<&crate::domain::AppError>,
        lang: crate::i18n::Lang,
        cx: &App,
    ) -> Self {
        let neutral = crate::appearance::delay_neutral(cx);
        let (label, color, icon) = if pending {
            (tr(lang, "proxies.testing").into(), neutral, None)
        } else if let Some(error) = error {
            (
                tr(
                    lang,
                    if error.code == crate::domain::ErrorCode::RequestTimeout {
                        "proxies.timeout"
                    } else {
                        "proxies.delay_failed"
                    },
                )
                .into(),
                cx.theme().danger,
                Some(DelayIcon::Glyph(gpui_kit::assets::IconName::CircleAlert)),
            )
        } else {
            match delay {
                Some(0) => (
                    tr(lang, "proxies.timeout").into(),
                    cx.theme().danger,
                    Some(DelayIcon::Glyph(gpui_kit::assets::IconName::CircleAlert)),
                ),
                Some(ms) => (
                    format!("{ms} ms"),
                    crate::appearance::delay_color(ms, cx),
                    Some(DelayIcon::SignalBars(signal_bars_for_delay(ms))),
                ),
                None => (
                    tr(lang, "proxies.test_delay").into(),
                    neutral,
                    Some(DelayIcon::Glyph(gpui_kit::assets::IconName::Gauge)),
                ),
            }
        };
        Self { label, color, icon }
    }

    pub(super) fn content(&self, pending: bool, group: usize, member: usize) -> AnyElement {
        let color = self.color;
        h_flex()
            .debug_selector(move || format!("delay-content-{group}-{member}"))
            .flex_shrink_0()
            .gap_1()
            .items_center()
            .justify_center()
            .when_some(self.icon.filter(|_| !pending), |row, icon| {
                let visual = match icon {
                    DelayIcon::SignalBars(active_bars) => {
                        render_signal_bars(active_bars, color, group, member)
                    }
                    DelayIcon::Glyph(glyph) => Icon::new(glyph)
                        .size(px(12.))
                        .flex_shrink_0()
                        .text_color(color)
                        .into_any_element(),
                };
                row.child(
                    h_flex()
                        .debug_selector(move || format!("delay-icon-{group}-{member}"))
                        .flex_shrink_0()
                        .px(px(1.))
                        .items_center()
                        .justify_center()
                        .child(visual),
                )
            })
            .child(
                div()
                    .debug_selector(move || format!("delay-label-{group}-{member}"))
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(11.5))
                    .line_height(px(15.))
                    .font_semibold()
                    .font_features(appearance::tabular_nums())
                    .text_color(color)
                    .child(self.label.clone()),
            )
            .into_any_element()
    }

    pub(super) fn button_style(&self, cx: &App) -> ButtonCustomVariant {
        let [normal, hover, active] = if cx.theme().is_dark() {
            [0.09, 0.13, 0.16]
        } else {
            [0.04, 0.06, 0.08]
        };
        ButtonCustomVariant::new(cx)
            .foreground(self.color)
            .color(self.color.opacity(normal))
            .hover(self.color.opacity(hover))
            .active(self.color.opacity(active))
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
                .h(px(metrics::COMPACT_CONTROL))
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
        let expected = cx.update(|_, cx| cx.theme().success);
        assert_eq!(*color.borrow(), Some(expected));
        cx.simulate_mouse_down(bounds.center(), MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        assert_eq!(*color.borrow(), Some(expected));
        cx.simulate_mouse_up(bounds.center(), MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(point(px(300.), px(300.)), None, Modifiers::default());
        cx.run_until_parked();
        assert_eq!(*color.borrow(), Some(expected));
    }
}
