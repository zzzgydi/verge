mod nodes;
pub mod optimization;
pub mod telemetry;

use super::components::{PageHeader, hero_panel, inset_well, panel, status_pill, tag_pill};
use crate::appearance;
use crate::domain::{ProfileSource, RunMode};
use crate::ui::{CoreStatus, Page, UiAction};
use crate::{
    i18n::{Lang, tr},
    view::MainView,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    scroll::ScrollableElement as _,
    switch::Switch,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

pub fn mode_label(lang: Lang, mode: RunMode) -> &'static str {
    tr(
        lang,
        match mode {
            RunMode::Rule => "home.mode.rule",
            RunMode::Global => "home.mode.global",
            RunMode::Direct => "home.mode.direct",
        },
    )
}

pub fn render(view: &MainView, window: &Window, cx: &mut Context<MainView>) -> AnyElement {
    let wide = window.bounds().size.width >= px(1180.);
    let lang = view.lang();
    let (core_status, status_color) = match view.state.core_status {
        CoreStatus::Running => (tr(lang, "home.core.running"), cx.theme().success),
        CoreStatus::Offline => (tr(lang, "home.core.offline"), cx.theme().muted_foreground),
        CoreStatus::Unknown => (tr(lang, "common.unknown"), cx.theme().muted_foreground),
    };
    let profile = view
        .state
        .profiles
        .iter()
        .find(|p| Some(&p.id) == view.state.selected_profile.as_ref());
    let profile_name = profile.map_or_else(
        || tr(lang, "home.no_profile").to_owned(),
        |p| p.name.clone(),
    );
    let proxy_available =
        view.state.runtime_settings.is_some() || view.state.system_proxy_enabled();
    let dark = cx.theme().is_dark();

    let connection = hero_panel(cx)
        .debug_selector(|| "home-configuration".into())
        .gap_4()
        .child(
            h_flex()
                .gap_3()
                .child(
                    div()
                        .size(px(44.))
                        .flex_shrink_0()
                        .rounded(px(10.))
                        .bg(appearance::emblem_surface(cx))
                        .border_1()
                        .border_color(cx.theme().list_active_border.opacity(if dark {
                            0.5
                        } else {
                            0.65
                        }))
                        .shadow(appearance::elevated_pill_shadows(cx))
                        .text_color(cx.theme().primary)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::new(IconName::Globe).size_5()),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_medium()
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(
                                    lang,
                                    if profile.is_some() {
                                        "home.active_profile"
                                    } else {
                                        "home.profile_hint"
                                    },
                                )),
                        )
                        .child(
                            div()
                                .id("home-profile-name")
                                .debug_selector(|| "home-profile-name".into())
                                .line_height(px(24.))
                                .text_xl()
                                .font_semibold()
                                .truncate()
                                .child(profile_name.clone())
                                .tooltip(move |window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(profile_name.clone())
                                        .build(window, cx)
                                }),
                        )
                        .when_some(profile, |this, profile| {
                            this.child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(tag_pill(
                                        tr(
                                            lang,
                                            match profile.source {
                                                ProfileSource::Local => "profiles.source.local",
                                                ProfileSource::Remote { .. } => {
                                                    "profiles.source.remote"
                                                }
                                            },
                                        ),
                                        false,
                                        cx,
                                    ))
                                    .child(
                                        div()
                                            .text_xs()
                                            .line_height(px(16.))
                                            .text_color(cx.theme().muted_foreground)
                                            .child(format!(
                                                "{} {}",
                                                tr(lang, "profiles.updated_at"),
                                                crate::format::updated_at(lang, profile.updated_at),
                                            )),
                                    ),
                            )
                        }),
                )
                .child(
                    v_flex()
                        .items_end()
                        .gap_1p5()
                        .text_xs()
                        .child(status_pill(status_color, core_status, cx))
                        .when_some(view.state.mihomo_version.as_ref(), |this, version| {
                            this.child(
                                div()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .font_features(appearance::tabular_nums())
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("Mihomo {version}")),
                            )
                        }),
                )
                .child(
                    Button::new("manage-profiles")
                        .small()
                        .outline()
                        .label(tr(lang, "home.manage_profiles"))
                        .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Profiles, cx))),
                ),
        )
        .child(
            h_flex()
                .debug_selector(|| "home-controls".into())
                .justify_between()
                .items_center()
                .gap_4()
                .pt_4()
                .border_t_1()
                .border_color(cx.theme().border.opacity(0.8))
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_3()
                        .px_3()
                        .h(px(crate::appearance::metrics::CONTROL))
                        .rounded(px(8.))
                        .bg(appearance::well_background(cx))
                        .border_1()
                        .border_color(cx.theme().border.opacity(0.75))
                        .text_sm()
                        .font_medium()
                        .child(tr(lang, "home.system_proxy"))
                        .child(
                            Switch::new("system-proxy")
                                .accessibility_label(tr(lang, "home.system_proxy"))
                                .checked(view.state.system_proxy_enabled())
                                .disabled(
                                    crate::identity::AppChannel::current().is_dev()
                                        || !proxy_available
                                        || view.state.system_proxy_switching()
                                        || view.is_pending(&["system_proxy"]),
                                )
                                .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                    this.dispatch(
                                        UiAction::SetSystemProxy { enabled: *checked },
                                        cx,
                                    );
                                })),
                        )
                        .when(view.state.system_proxy_switching(), |this| {
                            this.child(
                                div()
                                    .id("home-proxy-switching")
                                    .debug_selector(|| "home-proxy-switching".into())
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(tr(lang, "proxy.switching")),
                            )
                        }),
                )
                .when(wide, |row| {
                    row.child(div().flex_1().min_w_0().child(network_status(view, cx)))
                })
                .child(super::components::mode_selector(view, cx)),
        )
        .when(!wide, |group| group.child(network_status(view, cx)));

    v_flex()
        .flex_1()
        .min_h_0()
        .gap_4()
        .child(
            PageHeader::new(tr(lang, "home.title"))
                .child(
                    Button::new("home-health-check")
                        .debug_selector(|| "home-health-check".into())
                        .small()
                        .label(tr(lang, "optimization.check"))
                        .disabled(
                            view.state.connection_notice.is_some()
                                || view.state.optimization.busy()
                                || view.is_pending(&["optimization_write"]),
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_optimization(false, window, cx);
                            this.dispatch(
                                UiAction::Optimization(crate::optimization::Command::Check),
                                cx,
                            );
                            this.sync_form_inputs(window, cx);
                        })),
                )
                .child(
                    Button::new("home-health-optimize")
                        .debug_selector(|| "home-health-optimize".into())
                        .small()
                        .label(tr(lang, "optimization.optimize"))
                        .disabled(view.state.connection_notice.is_some())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_optimization(true, window, cx);
                            if !this.state.optimization.busy()
                                && this.state.optimization.report.is_none()
                            {
                                this.dispatch(
                                    UiAction::Optimization(crate::optimization::Command::Check),
                                    cx,
                                );
                                this.sync_form_inputs(window, cx);
                            }
                        })),
                )
                .child(crate::kubai_icons::attach_kubai_button_icon(
                    Button::new("refresh-home")
                        .ghost()
                        .small()
                        .w(px(crate::appearance::metrics::COMPACT_CONTROL))
                        .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                        .accessibility_label(tr(lang, "common.refresh"))
                        .tooltip(tr(lang, "common.refresh"))
                        .on_click(
                            cx.listener(|this, _, _, cx| this.dispatch(UiAction::RefreshHome, cx)),
                        ),
                    view.kubai_icons.clone(),
                    crate::kubai_icons::KubaiIconSlot::Toolbar(
                        crate::kubai_icons::ToolbarIconSlot::HomeRefresh,
                    ),
                    crate::kubai_icons::KubaiLineIcon::RotateCw,
                    px(14.),
                    None,
                    false,
                    view.is_pending(&["runtime_settings", "mode", "system_proxy"]),
                )),
        )
        .child(
            v_flex()
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .id("home-body")
                .child(
                    v_flex().gap_4().child(connection).child(
                        h_flex()
                            .debug_selector(|| "home-dashboard".into())
                            .min_h(px(crate::appearance::metrics::OVERVIEW_MIN_HEIGHT))
                            .gap_4()
                            .items_stretch()
                            .child(
                                div()
                                    .flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(view.telemetry.clone()),
                            )
                            .child(
                                v_flex()
                                    .w(px(if wide { 288. } else { 252. }))
                                    .flex_shrink_0()
                                    .gap_4()
                                    .child(nodes::render(view, cx))
                                    .child(overview_details(view, cx)),
                            ),
                    ),
                ),
        )
        .into_any_element()
}

fn network_status(view: &MainView, cx: &App) -> impl IntoElement {
    let lang = view.lang();
    let unknown = tr(lang, "common.unknown");
    let enabled = |value: Option<bool>| match value {
        Some(true) => tr(lang, "home.enabled"),
        Some(false) => tr(lang, "home.disabled"),
        None => unknown,
    };
    let chip = |label: &str, value: String, active: Option<bool>, mono: bool| {
        let dot_color = match active {
            Some(true) => Some(cx.theme().success),
            Some(false) => Some(cx.theme().muted_foreground.opacity(0.45)),
            None => None,
        };
        inset_well(cx)
            .min_w_0()
            .px_2p5()
            .py(px(4.))
            .gap(px(2.))
            .text_xs()
            .line_height(px(15.))
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(cx.theme().muted_foreground)
                    .child(label.to_owned()),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .min_w_0()
                    .when_some(dot_color, |row, color| {
                        row.child(div().size(px(5.)).flex_shrink_0().rounded_full().bg(color))
                    })
                    .child(
                        div()
                            .truncate()
                            .font_medium()
                            .font_features(appearance::tabular_nums())
                            .when(mono, |el| {
                                el.font_family(cx.theme().mono_font_family.clone())
                            })
                            .when(active == Some(false), |el| {
                                el.text_color(cx.theme().muted_foreground)
                            })
                            .child(value),
                    ),
            )
    };
    let network = view.state.network_settings.as_ref();
    let port = view
        .state
        .runtime_settings
        .as_ref()
        .map(|s| s.system_proxy_endpoint.port.to_string())
        .unwrap_or_else(|| "—".into());
    div()
        .debug_selector(|| "home-network-status".into())
        .grid()
        .grid_cols(4)
        .gap_2()
        .child(chip(tr(lang, "home.port"), port, None, true))
        .child(chip(
            "TUN",
            enabled(network.map(|s| s.tun_enabled)).into(),
            network.map(|s| s.tun_enabled),
            false,
        ))
        .child(chip(
            "DNS",
            enabled(network.map(|s| s.dns_enabled)).into(),
            network.map(|s| s.dns_enabled),
            false,
        ))
        .child(chip(
            "IPv6",
            enabled(network.map(|s| s.ipv6_enabled)).into(),
            network.map(|s| s.ipv6_enabled),
            false,
        ))
}

fn overview_details(view: &MainView, cx: &mut Context<MainView>) -> impl IntoElement {
    let lang = view.lang();
    let mut routes = v_flex().gap_2();
    let panel = panel(cx)
        .debug_selector(|| "home-routes-panel".into())
        .min_w_0()
        .flex_1()
        .gap_3()
        .child(
            h_flex()
                .h(px(24.))
                .justify_between()
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .child(tr(lang, "home.routes")),
                )
                .child(
                    Button::new("home-view-routes")
                        .debug_selector(|| "home-view-routes".into())
                        .small()
                        .ghost()
                        .label(tr(lang, "home.view_all"))
                        .icon(IconName::ChevronRight)
                        .accessibility_label(tr(lang, "proxies.title"))
                        .tooltip(tr(lang, "proxies.title"))
                        .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Proxies, cx))),
                ),
        );
    let groups: Vec<_> = view
        .state
        .proxies
        .groups
        .iter()
        .filter(|g| {
            view.state.mode != Some(RunMode::Direct)
                && (view.state.mode == Some(RunMode::Global)) == (g.name == "GLOBAL")
                && !view
                    .state
                    .proxies
                    .proxies
                    .get(&g.name)
                    .is_some_and(|p| p.hidden)
        })
        .collect();
    let group_count = groups.len();
    if groups.is_empty() {
        routes = routes.child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(tr(
                    lang,
                    if view.state.mode == Some(RunMode::Direct) {
                        "proxies.direct.desc"
                    } else {
                        "home.no_routes"
                    },
                )),
        );
    }
    for (index, group) in groups.into_iter().take(2).enumerate() {
        let selected = group.selected.as_deref().unwrap_or("—");
        let details = view.state.proxies.proxies.get(selected);
        let delay = view.state.delays.get(selected).copied().or_else(|| {
            view.state
                .proxies
                .proxies
                .get(selected)
                .and_then(|p| p.delay)
        });
        let description = details.map(|details| {
            let mut parts = vec![details.kind.clone()];
            if details.udp == Some(true) {
                parts.push("UDP".into());
            }
            parts.join(" · ")
        });
        let group_name = group.name.clone();
        let selected_name = match description {
            Some(description) => format!("{selected} · {description}"),
            None => selected.to_owned(),
        };
        routes = routes.child(
            inset_well(cx)
                .debug_selector(move || format!("home-route-{index}"))
                .px_3()
                .py_2()
                .gap_1p5()
                .child(
                    h_flex()
                        .gap_2()
                        .justify_between()
                        .text_size(px(11.))
                        .line_height(px(16.))
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            div()
                                .id(("home-route-group", index))
                                .min_w_0()
                                .truncate()
                                .font_medium()
                                .child(group.name.clone())
                                .tooltip(move |window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(group_name.clone())
                                        .build(window, cx)
                                }),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_features(appearance::tabular_nums())
                                .child(format!(
                                    "{} {}",
                                    group.members.len(),
                                    tr(lang, "home.nodes")
                                )),
                        ),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .line_height(px(20.))
                        .child(
                            div()
                                .id(("home-route-node", index))
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_medium()
                                .child(selected.to_owned())
                                .tooltip(move |window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(
                                        selected_name.clone(),
                                    )
                                    .build(window, cx)
                                }),
                        )
                        .when_some(delay, |row, delay| {
                            let color = crate::appearance::delay_color(delay, cx);
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .px_1p5()
                                    .py(px(1.))
                                    .rounded(px(5.))
                                    .bg(color.opacity(if cx.theme().is_dark() {
                                        0.13
                                    } else {
                                        0.08
                                    }))
                                    .text_size(px(11.))
                                    .font_semibold()
                                    .font_features(appearance::tabular_nums())
                                    .text_color(color)
                                    .child(if delay == 0 {
                                        tr(lang, "proxies.timeout").into()
                                    } else {
                                        format!("{delay} ms")
                                    }),
                            )
                        }),
                ),
        );
    }
    panel.child(routes).child(
        v_flex()
            .mt_auto()
            .gap_2()
            .pt_3()
            .border_t_1()
            .border_color(cx.theme().border.opacity(0.8))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_1p5()
                    .font_features(appearance::tabular_nums())
                    .child(tag_pill(
                        format!("{} {group_count}", tr(lang, "home.groups")),
                        false,
                        cx,
                    ))
                    .child(tag_pill(
                        format!("{} {}", tr(lang, "rules.title"), view.state.rules.len()),
                        false,
                        cx,
                    ))
                    .child(tag_pill(
                        format!(
                            "{} {}",
                            tr(lang, "rules.providers"),
                            view.state.providers.len()
                        ),
                        false,
                        cx,
                    )),
            )
            .child(
                Button::new("home-health-report")
                    .debug_selector(|| "home-health-report".into())
                    .small()
                    .ghost()
                    .w_full()
                    .rounded(px(6.))
                    .bg(appearance::well_background(cx))
                    .border_1()
                    .border_color(cx.theme().border.opacity(0.75))
                    .accessibility_label(tr(lang, "optimization.details"))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .justify_between()
                            .gap_2()
                            .child(div().flex_1().min_w_0().truncate().text_xs().child(format!(
                                "{} · {}",
                                tr(lang, "optimization.title"),
                                tr(lang, optimization::status(&view.state.optimization))
                            )))
                            .child(
                                Icon::new(IconName::ChevronRight)
                                    .size_3p5()
                                    .flex_shrink_0()
                                    .text_color(cx.theme().muted_foreground),
                            ),
                    )
                    .tooltip(tr(lang, "optimization.details"))
                    .on_click(
                        cx.listener(|this, _, window, cx| {
                            this.open_optimization(false, window, cx)
                        }),
                    ),
            ),
    )
}
