use super::{
    ProxyPage,
    model::{GROUP_HEIGHT, NODES_HEIGHT, Row},
};
use crate::{
    appearance::{self, metrics},
    domain::{AppError, TAILSCALE_PROXY, TailscaleOutboundMode, TailscaleStatus},
    i18n::{Lang, fmt, tr},
    pages::components::tag_pill,
    ui::UiAction,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, StyledExt as _,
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

fn render_tailnet_status_badge(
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
        .px_2p5()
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
                .text_size(px(12.))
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

fn health_column(stats: &super::GroupStats, cx: &App) -> AnyElement {
    let dark = cx.theme().is_dark();
    let tested = stats.tested();
    let total = stats.testable.max(tested);
    let usable = stats.fast + stats.medium + stats.slow;
    let bad = stats.slow + stats.failed;
    let untested = total.saturating_sub(tested);

    let total_w = 72.0_f32;
    let gap = 2.0_f32;
    let min_seg = 6.0_f32;
    let fill_opacity = if dark { 0.9 } else { 0.92 };
    let track_color = cx
        .theme()
        .muted_foreground
        .opacity(if dark { 0.2 } else { 0.22 });

    let mut segments: Vec<(usize, Hsla)> = Vec::with_capacity(4);
    if tested > 0 {
        if stats.fast > 0 {
            segments.push((stats.fast, cx.theme().success.opacity(fill_opacity)));
        }
        if stats.medium > 0 {
            segments.push((stats.medium, cx.theme().warning.opacity(fill_opacity)));
        }
        if bad > 0 {
            segments.push((bad, cx.theme().danger.opacity(fill_opacity)));
        }
        if untested > 0 {
            segments.push((untested, track_color));
        }
    }

    let bar = if segments.is_empty() {
        h_flex()
            .w(px(total_w))
            .h(px(5.))
            .items_center()
            .child(div().w_full().h(px(5.)).rounded_full().bg(track_color))
    } else {
        let count_sum = segments.iter().map(|(count, _)| *count).sum::<usize>() as f32;
        let gaps_w = gap * segments.len().saturating_sub(1) as f32;
        let usable_w = (total_w - gaps_w).max(0.0);
        let min_each = min_seg.min(usable_w / segments.len() as f32);
        let extra_w = (usable_w - min_each * segments.len() as f32).max(0.0);

        let mut row = h_flex()
            .w(px(total_w))
            .h(px(5.))
            .gap(px(gap))
            .items_center();
        for (count, color) in segments {
            let width = min_each + extra_w * (count as f32 / count_sum);
            row = row.child(div().w(px(width)).h(px(5.)).rounded_full().bg(color));
        }
        row
    };

    v_flex()
        .w(px(total_w))
        .flex_shrink_0()
        .gap(px(4.))
        .items_end()
        .child(
            h_flex()
                .gap(px(1.))
                .items_baseline()
                .text_size(px(10.5))
                .line_height(px(12.))
                .font_features(appearance::tabular_nums())
                .child(
                    div()
                        .font_medium()
                        .text_color(if tested > 0 {
                            cx.theme().foreground.opacity(0.78)
                        } else {
                            cx.theme().muted_foreground.opacity(0.55)
                        })
                        .child(if tested > 0 {
                            usable.to_string()
                        } else {
                            "—".into()
                        }),
                )
                .when(total > 0, |row| {
                    row.child(
                        div()
                            .text_color(cx.theme().muted_foreground.opacity(0.72))
                            .child(format!("/{total}")),
                    )
                }),
        )
        .child(bar)
        .into_any_element()
}

pub fn render(row: &Row, page: &ProxyPage, cx: &mut Context<ProxyPage>) -> AnyElement {
    match row {
        Row::Group(index) => {
            let ix = *index;
            let group = &page.snapshot.groups[ix];
            let expanded = if page.query.trim().is_empty() {
                page.expanded.contains(&group.name)
            } else {
                !page.filter_collapsed.contains(&group.name)
            };
            let label = format!("proxy-group-{ix}");
            let stats = page.group_stats(ix);
            let route = group
                .selected
                .as_deref()
                .map(|selected| page.resolve_route(selected));
            let active_delay_view = route.as_ref().map(|route| {
                DelayPresentation::new(route.pending, route.delay, route.error, page.lang, cx)
            });
            let active_tailnet_only = route
                .as_ref()
                .is_some_and(|route| route.tailscale_mode == TailscaleOutboundMode::TailnetOnly);
            let active_failure_tooltip = route.as_ref().and_then(|route| {
                delay_failure_tooltip(route.tailscale_mode, route.error, route.delay, page.lang)
            });
            let active_leaf_target = route
                .as_ref()
                .filter(|route| page.is_delay_testable(&route.leaf))
                .map(|route| route.leaf.clone());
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
            let dark = cx.theme().is_dark();
            div()
                .h(px(GROUP_HEIGHT))
                .pb(px(metrics::ITEM_GAP))
                .child(
                    gpui_kit::base::Button::new(SharedString::from(label.clone()))
                        .accessibility_label(group.name.clone())
                        .aria_expanded(expanded)
                        .focus_visible(|s| s.border_color(cx.theme().ring))
                        .debug_selector(move || label.clone())
                        .relative()
                        .overflow_hidden()
                        .size_full()
                        .px(px(metrics::ITEM_INSET))
                        .gap(px(metrics::ITEM_GAP))
                        .rounded(px(10.))
                        .bg(cx.theme().group_box)
                        .border_1()
                        .border_color(if expanded {
                            cx.theme().list_active_border.opacity(if dark {
                                0.72
                            } else {
                                0.85
                            })
                        } else {
                            cx.theme().border
                        })
                        .shadow(appearance::panel_shadows(cx))
                        .cursor_pointer()
                        .hover(|s| s.bg(cx.theme().list_hover))
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle(ix, cx)))
                        .when(expanded, |card| {
                            card.child(
                                div()
                                    .absolute()
                                    .left(px(0.))
                                    .top(px(12.))
                                    .bottom(px(12.))
                                    .w(px(3.))
                                    .rounded_r_full()
                                    .bg(cx.theme().primary),
                            )
                        })
                        .child(
                            h_flex()
                                .size(px(22.))
                                .flex_shrink_0()
                                .justify_center()
                                .rounded(px(6.))
                                .bg(if expanded {
                                    cx.theme().accent
                                } else {
                                    cx.theme().muted.opacity(0.6)
                                })
                                .child(
                                    Icon::new(if expanded {
                                        IconName::ChevronDown
                                    } else {
                                        IconName::ChevronRight
                                    })
                                    .size(px(14.))
                                    .text_color(if expanded {
                                        cx.theme().accent_foreground
                                    } else {
                                        cx.theme().muted_foreground
                                    }),
                                ),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .min_w_0()
                                                .text_size(px(14.))
                                                .line_height(px(20.))
                                                .font_semibold()
                                                .text_color(cx.theme().foreground)
                                                .truncate()
                                                .child(group.name.clone()),
                                        )
                                        .child(tag_pill(
                                            group.kind.clone(),
                                            group.kind == "Selector",
                                            cx,
                                        ))
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .px_1p5()
                                                .py(px(1.))
                                                .rounded(px(5.))
                                                .bg(cx.theme().muted.opacity(0.75))
                                                .border_1()
                                                .border_color(cx.theme().border.opacity(0.55))
                                                .text_size(px(11.))
                                                .font_semibold()
                                                .font_features(appearance::tabular_nums())
                                                .text_color(cx.theme().muted_foreground)
                                                .child(group.members.len().to_string()),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .size(px(6.))
                                                .rounded_full()
                                                .flex_shrink_0()
                                                .bg(dot_color),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .text_size(px(12.))
                                                .font_medium()
                                                .truncate()
                                                .text_color(cx.theme().foreground.opacity(0.82))
                                                .child(
                                                    group
                                                        .selected
                                                        .clone()
                                                        .unwrap_or_else(|| "—".into()),
                                                ),
                                        )
                                        .when_some(
                                            route.as_ref().filter(|route| route.chained),
                                            |row, route| {
                                                row.child(
                                                    Icon::new(
                                                        gpui_kit::assets::IconName::ArrowRight,
                                                    )
                                                    .size(px(11.))
                                                    .flex_shrink_0()
                                                    .text_color(cx.theme().muted_foreground),
                                                )
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .text_size(px(12.))
                                                        .truncate()
                                                        .text_color(cx.theme().muted_foreground)
                                                        .child(route.leaf.clone()),
                                                )
                                            },
                                        ),
                                ),
                        )
                        .child(health_column(&stats, cx))
                        .when_some(active_delay_view, |card, delay_view| {
                            if active_tailnet_only {
                                let leaf = route
                                    .as_ref()
                                    .map_or("", |route| route.leaf.as_str());
                                let status = tailnet_status_presentation(
                                    leaf,
                                    &page.tailscale_status,
                                    page.lang,
                                    cx,
                                );
                                return card.child(render_tailnet_status_badge(
                                    format!("group-delay-{ix}"),
                                    format!("group-delay-{ix}"),
                                    status,
                                    cx,
                                ));
                            }
                            let target = active_leaf_target.clone();
                            let pending = route.as_ref().is_some_and(|route| route.pending);
                            let test_disabled = target.is_none();
                            let failure_tooltip = active_failure_tooltip.clone();
                            card.child(
                                Button::new(SharedString::from(format!("group-delay-{ix}")))
                                    .debug_selector(move || format!("group-delay-{ix}"))
                                    .small()
                                    .w(px(82.))
                                    .h(px(metrics::COMPACT_CONTROL))
                                    .flex_shrink_0()
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(delay_view.color.opacity(0.24))
                                    .custom(delay_view.button_style(cx))
                                    .loading(pending)
                                    .disabled(test_disabled)
                                    .child(delay_view.content(pending))
                                    .when_some(failure_tooltip, |this, tip| this.tooltip(tip))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        if let Some(proxy) = &target {
                                            this.dispatch(
                                                UiAction::TestDelay {
                                                    proxy: proxy.clone(),
                                                    url: "https://www.gstatic.com/generate_204"
                                                        .into(),
                                                    timeout_ms: 5_000,
                                                },
                                                cx,
                                            );
                                        }
                                    })),
                            )
                        })
                        .child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .flex_shrink_0()
                                .child(if stats.queued > 0 {
                                    crate::kubai_icons::attach_kubai_button_icon(
                                        Button::new(SharedString::from(format!("test-group-{ix}")))
                                            .debug_selector(move || format!("test-group-{ix}"))
                                            .small()
                                            .w(px(metrics::COMPACT_CONTROL))
                                            .h(px(metrics::COMPACT_CONTROL))
                                            .rounded(px(6.))
                                            .accessibility_label(tr(
                                                page.lang,
                                                "proxies.stop_testing",
                                            ))
                                            .tooltip(tr(page.lang, "proxies.stop_testing"))
                                            .danger()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.cancel_group_tests(ix, cx);
                                            })),
                                        page.kubai_icons.clone(),
                                        crate::kubai_icons::KubaiIconSlot::ProxyGroupAction(
                                            ix,
                                            crate::kubai_icons::ProxyGroupActionSlot::HeaderTestOrStop,
                                        ),
                                        crate::kubai_icons::KubaiLineIcon::CircleStop,
                                        px(14.),
                                        None,
                                        false,
                                        false,
                                    )
                                } else {
                                    crate::kubai_icons::attach_kubai_button_icon(
                                        Button::new(SharedString::from(format!("test-group-{ix}")))
                                            .debug_selector(move || format!("test-group-{ix}"))
                                            .small()
                                            .w(px(metrics::COMPACT_CONTROL))
                                            .h(px(metrics::COMPACT_CONTROL))
                                            .rounded(px(6.))
                                            .accessibility_label(tr(page.lang, "proxies.test_all"))
                                            .tooltip(tr(page.lang, "proxies.test_all"))
                                            .ghost()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.test_all(ix, cx);
                                            })),
                                        page.kubai_icons.clone(),
                                        crate::kubai_icons::KubaiIconSlot::ProxyGroupAction(
                                            ix,
                                            crate::kubai_icons::ProxyGroupActionSlot::HeaderTestOrStop,
                                        ),
                                        crate::kubai_icons::KubaiLineIcon::Gauge,
                                        px(14.),
                                        None,
                                        false,
                                        false,
                                    )
                                })
                                .child(
                                    crate::kubai_icons::attach_kubai_button_icon(
                                        Button::new(SharedString::from(format!("locate-{ix}")))
                                            .small()
                                            .debug_selector(move || format!("locate-{ix}"))
                                            .accessibility_label(tr(page.lang, "proxies.locate"))
                                            .tooltip(tr(page.lang, "proxies.locate"))
                                            .w(px(metrics::COMPACT_CONTROL))
                                            .h(px(metrics::COMPACT_CONTROL))
                                            .rounded(px(6.))
                                            .ghost()
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                cx.stop_propagation();
                                                this.locate(ix, window, cx);
                                            })),
                                        page.kubai_icons.clone(),
                                        crate::kubai_icons::KubaiIconSlot::ProxyGroupAction(
                                            ix,
                                            crate::kubai_icons::ProxyGroupActionSlot::HeaderLocate,
                                        ),
                                        crate::kubai_icons::KubaiLineIcon::LocateFixed,
                                        px(14.),
                                        None,
                                        group.selected.is_none(),
                                        false,
                                    ),
                                ),
                        ),
                )
                .into_any_element()
        }
        Row::Toolbar(group) => super::tools::render(*group, page, cx),
        Row::Nodes { group, members } => {
            let global = page.mode == Some(crate::domain::RunMode::Global);
            let mut row = h_flex()
                .relative()
                .w_full()
                .when(!global, |row| {
                    row.pl(px(metrics::PROXY_GROUP_INSET)).child(
                        div()
                            .absolute()
                            .left(px(14.))
                            .top(px(0.))
                            .bottom(px(0.))
                            .w(px(1.))
                            .bg(cx.theme().border.opacity(0.5)),
                    )
                })
                .h(px(NODES_HEIGHT))
                .pb(px(metrics::ITEM_GAP))
                .gap(px(metrics::ITEM_GAP))
                .items_stretch();
            for &member in members {
                row = row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(card(*group, member, page, cx)),
                );
            }
            for _ in members.len()..page.columns {
                row = row.child(div().flex_1().min_w_0().h_full());
            }
            row.into_any_element()
        }
    }
}

fn card(group: usize, member: usize, page: &ProxyPage, cx: &mut Context<ProxyPage>) -> AnyElement {
    let entry = &page.snapshot.groups[group];
    let proxy = &entry.members[member];
    let detail = page.snapshot.proxies.get(proxy);
    let has_detail = detail.is_some();
    let selected = entry.selected.as_ref() == Some(proxy);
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
    let nested_group = page.group_index_by_name(proxy);
    let nested_leaf = nested_route.as_ref().map(|route| route.leaf.clone());
    let tailnet_target_name = if direct_tailnet_only {
        proxy.as_str()
    } else {
        nested_leaf.as_deref().unwrap_or(proxy.as_str())
    };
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
        .rounded(px(8.))
        .border_1()
        .border_color(if selected {
            cx.theme().list_active_border
        } else {
            cx.theme().border.opacity(0.8)
        })
        .bg(if selected {
            cx.theme().list_active
        } else {
            cx.theme().group_box
        })
        .when(selected, |this| {
            this.shadow(appearance::elevated_pill_shadows(cx)).child(
                div()
                    .absolute()
                    .left(px(0.))
                    .top(px(16.))
                    .bottom(px(16.))
                    .w(px(3.))
                    .rounded_r_full()
                    .bg(selection_color(cx)),
            )
        })
        .when(selectable, |this| {
            this.cursor_pointer().when(!selected, |this| {
                this.hover(|this| {
                    this.bg(cx.theme().list_hover)
                        .border_color(cx.theme().border)
                })
            })
        })
        .on_click(cx.listener(move |this, _, window, cx| {
            if selectable {
                this.cursor = Some((group, member));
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
            h_flex()
                .debug_selector(move || format!("proxy-marker-{group}-{member}"))
                .size(px(20.))
                .flex_shrink_0()
                .justify_center()
                .rounded_full()
                .border_1()
                .border_color(if selected {
                    selection_color(cx)
                } else {
                    cx.theme().border
                })
                .when(!selected, |this| this.bg(appearance::well_background(cx)))
                .when(selected, |this| {
                    let primary = selection_color(cx);
                    this.bg(primary)
                        .shadow(vec![BoxShadow {
                            color: primary.opacity(if dark { 0.4 } else { 0.25 }),
                            offset: point(px(0.), px(0.)),
                            blur_radius: px(6.),
                            spread_radius: px(0.),
                            inset: false,
                        }])
                        .child(
                            Icon::new(IconName::Check)
                                .size(px(12.))
                                .text_color(cx.theme().primary_foreground),
                        )
                }),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(
                    div()
                        .debug_selector(move || format!("proxy-name-{group}-{member}"))
                        .flex_1()
                        .min_w_0()
                        .text_size(px(14.))
                        .line_height(px(20.))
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
                .min_w(px(78.))
                .h(px(metrics::COMPACT_CONTROL))
                .flex_shrink_0()
                .rounded(px(6.))
                .border_1()
                .border_color(delay_view.color.opacity(0.24))
                .custom(delay_view.button_style(cx))
                // Keep the foreground on the content as well: pointer/disabled styles
                // must never replace the color of a newly received measurement.
                .child(delay_view.content(effective_pending))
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
                menu = menu.item(PopupMenuItem::new(jump_label).on_click(move |_, _, cx| {
                    let _ = entity.update(cx, |this, cx| {
                        this.jump_to_group(target_group, cx);
                    });
                }));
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

/// Text and color are derived together, including while the pointer stays on the button.
struct DelayPresentation {
    label: String,
    color: Hsla,
    icon: Option<gpui_kit::assets::IconName>,
}

impl DelayPresentation {
    fn new(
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
                Some(gpui_kit::assets::IconName::CircleAlert),
            )
        } else {
            match delay {
                Some(0) => (
                    tr(lang, "proxies.timeout").into(),
                    cx.theme().danger,
                    Some(gpui_kit::assets::IconName::CircleAlert),
                ),
                Some(ms) => (
                    format!("{ms} ms"),
                    crate::appearance::delay_color(ms, cx),
                    Some(if ms < 200 {
                        gpui_kit::assets::IconName::SignalHigh
                    } else if ms < 500 {
                        gpui_kit::assets::IconName::SignalMedium
                    } else {
                        gpui_kit::assets::IconName::SignalLow
                    }),
                ),
                None => (
                    tr(lang, "proxies.test_delay").into(),
                    neutral,
                    Some(gpui_kit::assets::IconName::Gauge),
                ),
            }
        };
        Self { label, color, icon }
    }

    fn content(&self, pending: bool) -> AnyElement {
        h_flex()
            .gap_1()
            .items_center()
            .when_some(self.icon.filter(|_| !pending), |row, icon| {
                row.child(Icon::new(icon).size(px(12.)).text_color(self.color))
            })
            .child(
                div()
                    .text_size(px(12.))
                    .font_semibold()
                    .font_features(appearance::tabular_nums())
                    .text_color(self.color)
                    .child(self.label.clone()),
            )
            .into_any_element()
    }

    fn button_style(&self, cx: &App) -> ButtonCustomVariant {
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
