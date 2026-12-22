use super::*;
use crate::kubai_icons::{KubaiIconSlot, KubaiLineIcon, kubai_line_icon};

pub(crate) const ENTRIES: [(Page, &str, KubaiLineIcon); 7] = [
    (Page::Home, "home.title", KubaiLineIcon::LayoutDashboard),
    (Page::Proxies, "proxies.title", KubaiLineIcon::Globe),
    (Page::Profiles, "profiles.title", KubaiLineIcon::FileText),
    (Page::Rules, "rules.title", KubaiLineIcon::BookOpen),
    (
        Page::Connections,
        "connections.title",
        KubaiLineIcon::Network,
    ),
    (Page::Logs, "logs.title", KubaiLineIcon::SquareTerminal),
    (Page::Settings, "settings.title", KubaiLineIcon::Settings),
];

pub(crate) const fn icon_for_page(page: Page) -> KubaiLineIcon {
    match page {
        Page::Home => KubaiLineIcon::LayoutDashboard,
        Page::Proxies => KubaiLineIcon::Globe,
        Page::Profiles => KubaiLineIcon::FileText,
        Page::Rules => KubaiLineIcon::BookOpen,
        Page::Connections => KubaiLineIcon::Network,
        Page::Logs => KubaiLineIcon::SquareTerminal,
        Page::Settings => KubaiLineIcon::Settings,
    }
}

pub(crate) fn key_bindings(modifier: &str) -> Vec<KeyBinding> {
    let page_bindings = ENTRIES.iter().enumerate().map(|(index, (page, _, _))| {
        let key = format!("{modifier}-{}", index + 1);
        match page {
            Page::Home => KeyBinding::new(&key, GoToHome, Some("Verge")),
            Page::Proxies => KeyBinding::new(&key, GoToProxies, Some("Verge")),
            Page::Profiles => KeyBinding::new(&key, GoToProfiles, Some("Verge")),
            Page::Rules => KeyBinding::new(&key, GoToRules, Some("Verge")),
            Page::Connections => KeyBinding::new(&key, GoToConnections, Some("Verge")),
            Page::Logs => KeyBinding::new(&key, GoToLogs, Some("Verge")),
            Page::Settings => KeyBinding::new(&key, GoToSettings, Some("Verge")),
        }
    });
    // AppKit displays the first binding for an action; keep the standard shortcut first.
    std::iter::once(KeyBinding::new(
        &format!("{modifier}-,"),
        GoToSettings,
        Some("Verge"),
    ))
    .chain(page_bindings)
    .collect()
}

// Critically damped: responsive without overshoot. Stable IDs preserve position
// and velocity when a second click reverses an unfinished transition.
fn sidebar_motion(target: f32) -> SpringAnimation<f32> {
    SpringAnimation::new(SpringConfig::new(625., 50., 1.)).to(target)
}

fn reveal(element: Div, id: impl Into<ElementId>, expanded: f32) -> impl IntoElement {
    element.with_spring(id, sidebar_motion(expanded), |element, value| {
        element.opacity(value.clamp(0., 1.))
    })
}

impl MainView {
    pub(crate) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
        let toggle_icon = if self.sidebar_collapsed {
            KubaiLineIcon::PanelLeftOpen
        } else {
            KubaiLineIcon::PanelLeftClose
        };
        self.kubai_icons.update(cx, |icons, cx| {
            icons.trigger_play(KubaiIconSlot::SidebarToggle, toggle_icon, cx);
        });
        cx.notify();
    }

    pub(super) fn sidebar(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        use crate::appearance::metrics;
        let collapsed = self.sidebar_collapsed;
        let expanded = if collapsed { 0. } else { 1. };
        let lang = self.lang();
        let dark = cx.theme().is_dark();
        let top_safe_height = if cfg!(target_os = "macos") && !window.is_fullscreen() {
            metrics::MACOS_TRAFFIC_LIGHT_SAFE_HEIGHT
        } else {
            metrics::WINDOW_INSET
        };
        let drag_strip =
            crate::pages::components::window_drag_region("sidebar-window-drag", window, cx)
                .debug_selector(|| "sidebar-window-drag".into())
                .w_full()
                .h(px(top_safe_height))
                .flex_shrink_0();
        let mut navigation = v_flex().gap(px(3.));
        for (index, (page, label, icon)) in ENTRIES.into_iter().enumerate() {
            if index == 6 {
                navigation = navigation.child(
                    div()
                        .h(px(1.))
                        .mx_2()
                        .my_1()
                        .bg(cx.theme().border.opacity(if dark { 0.85 } else { 0.9 })),
                );
            }
            let active = self.state.page == page;
            let slot = KubaiIconSlot::SidebarNav(page);
            let hovered = self.kubai_icons.read(cx).is_hovered(slot);
            let icon_color = if active {
                cx.theme().sidebar_accent_foreground
            } else if hovered {
                cx.theme().foreground
            } else {
                cx.theme().sidebar_foreground
            };
            let icons_for_hover = self.kubai_icons.clone();
            let button = Button::new(format!("nav-{page:?}"))
                .debug_selector(move || format!("nav-{page:?}"))
                .ghost()
                .w_full()
                .h(px(crate::appearance::metrics::NAV_ROW))
                // Leave room for the icon and button borders when collapsed.
                .px(px(11.))
                .rounded(px(8.))
                .border_1()
                .border_color(gpui_kit::transparent_black())
                .text_color(if active {
                    cx.theme().foreground
                } else {
                    cx.theme().sidebar_foreground
                })
                .accessibility_label(tr(lang, label))
                .toggled(active)
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .child(kubai_line_icon(
                            self.kubai_icons.clone(),
                            slot,
                            icon,
                            px(17.),
                            icon_color,
                        ))
                        .child(reveal(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(px(13.5))
                                .child(tr(lang, label)),
                            SharedString::from(format!("sidebar-label-{page:?}")),
                            expanded,
                        ))
                        .with_spring(
                            SharedString::from(format!("sidebar-label-gap-{page:?}")),
                            sidebar_motion(expanded),
                            |row, value| {
                                let value = value.clamp(0., 1.);
                                row.gap(px(11. * value)).pl(px(11.5 * (1. - value)))
                            },
                        ),
                )
                .when(active, |button| {
                    button
                        .bg(cx.theme().sidebar_accent)
                        .border_color(cx.theme().list_active_border.opacity(if dark {
                            0.5
                        } else {
                            0.7
                        }))
                        .shadow(crate::appearance::elevated_pill_shadows(cx))
                        .font_medium()
                })
                .tooltip(tr(lang, label))
                .on_click(cx.listener(move |this, _, _, cx| this.navigate(page, cx)));
            navigation = navigation.child(
                div()
                    .id(SharedString::from(format!("nav-row-{page:?}")))
                    .relative()
                    .w_full()
                    .on_hover(move |is_hovered, window, cx| {
                        let window_active = window.is_window_active();
                        icons_for_hover.update(cx, |icons, cx| {
                            icons.set_hovered(slot, icon, *is_hovered, window_active, cx);
                        });
                    })
                    .child(button)
                    .when(active, |row| {
                        row.child(
                            div()
                                .absolute()
                                .left(px(2.))
                                .top(px(9.))
                                .bottom(px(9.))
                                .w(px(3.))
                                .rounded_full()
                                .bg(cx.theme().primary),
                        )
                    }),
            );
        }

        let toggle_slot = KubaiIconSlot::SidebarToggle;
        let toggle_icon = if collapsed {
            KubaiLineIcon::PanelLeftOpen
        } else {
            KubaiLineIcon::PanelLeftClose
        };
        let toggle_hovered = self.kubai_icons.read(cx).is_hovered(toggle_slot);
        let toggle_color = if toggle_hovered {
            cx.theme().foreground
        } else {
            cx.theme().sidebar_foreground
        };
        let icons_for_toggle = self.kubai_icons.clone();

        let preference = self
            .state
            .application_settings
            .as_ref()
            .map_or(ThemePreference::System, |snapshot| snapshot.settings.theme);
        let (theme_icon, theme_label, theme_tooltip) = match preference {
            ThemePreference::System => (
                KubaiLineIcon::Palette,
                tr(lang, "sidebar.theme.system"),
                tr(lang, "titlebar.theme.system"),
            ),
            ThemePreference::Light => (
                KubaiLineIcon::Sun,
                tr(lang, "sidebar.theme.light"),
                tr(lang, "titlebar.theme.light"),
            ),
            ThemePreference::Dark => (
                KubaiLineIcon::Moon,
                tr(lang, "sidebar.theme.dark"),
                tr(lang, "titlebar.theme.dark"),
            ),
        };
        let theme_slot = KubaiIconSlot::TitlebarTheme;
        let theme_hovered = self.kubai_icons.read(cx).is_hovered(theme_slot);
        let theme_color = if theme_hovered {
            cx.theme().foreground
        } else {
            cx.theme().sidebar_foreground
        };
        let theme_button = Button::new("theme-toggle")
            .debug_selector(|| "theme-toggle".into())
            .ghost()
            .w_full()
            .h(px(metrics::NAV_ROW))
            .px(px(11.))
            .rounded(px(8.))
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .text_color(theme_color)
            .accessibility_label(theme_tooltip)
            .tooltip(theme_tooltip)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .child(kubai_line_icon(
                        self.kubai_icons.clone(),
                        theme_slot,
                        theme_icon,
                        px(17.),
                        theme_color,
                    ))
                    .child(reveal(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .truncate()
                            .whitespace_nowrap()
                            .text_size(px(13.))
                            .child(theme_label),
                        "sidebar-theme-label",
                        expanded,
                    ))
                    .with_spring(
                        "sidebar-theme-gap",
                        sidebar_motion(expanded),
                        |row, value| {
                            let value = value.clamp(0., 1.);
                            row.gap(px(11. * value)).pl(px(11.5 * (1. - value)))
                        },
                    ),
            )
            .on_click(cx.listener(|this, _, _, cx| this.cycle_theme(cx)));
        let theme_row = crate::kubai_icons::kubai_hover_wrap(
            theme_button,
            self.kubai_icons.clone(),
            theme_slot,
            theme_icon,
            true,
        )
        .w_full();

        v_flex()
            .id("verge-sidebar")
            .debug_selector(|| "verge-sidebar".into())
            .h_full()
            .flex_shrink_0()
            .bg(cx.theme().sidebar)
            .overflow_hidden()
            .child(drag_strip)
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .px(px(6.))
                    .pb(px(metrics::WINDOW_INSET))
                    .gap_2()
                    .child(
                        h_flex()
                            .h(px(44.))
                            .w_full()
                            .flex_shrink_0()
                            .child(reveal(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .gap_2p5()
                                    .whitespace_nowrap()
                                    .child(
                                        div()
                                            .size(px(28.))
                                            .flex_shrink_0()
                                            .rounded(px(8.))
                                            .bg(crate::appearance::emblem_surface(cx))
                                            .border_1()
                                            .border_color(
                                                cx.theme().list_active_border.opacity(if dark {
                                                    0.48
                                                } else {
                                                    0.65
                                                }),
                                            )
                                            .shadow(crate::appearance::elevated_pill_shadows(cx))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                svg()
                                                    .path("branding/logo.svg")
                                                    .size(px(17.))
                                                    .text_color(cx.theme().primary),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_base()
                                            .font_semibold()
                                            .text_color(cx.theme().foreground)
                                            .child("Verge"),
                                    ),
                                "sidebar-brand",
                                expanded,
                            ))
                            .child(
                                div()
                                    .id("sidebar-toggle-hover")
                                    .on_hover(move |is_hovered, window, cx| {
                                        let window_active = window.is_window_active();
                                        icons_for_toggle.update(cx, |icons, cx| {
                                            icons.set_hovered(
                                                toggle_slot,
                                                toggle_icon,
                                                *is_hovered,
                                                window_active,
                                                cx,
                                            );
                                        });
                                    })
                                    .child(
                                        Button::new("sidebar-toggle")
                                            .debug_selector(|| "sidebar-toggle".into())
                                            .ghost()
                                            .small()
                                            .p_0()
                                            .size(px(32.))
                                            .accessibility_label(tr(lang, "sidebar.toggle"))
                                            .tooltip(tr(lang, "sidebar.toggle"))
                                            .child(kubai_line_icon(
                                                self.kubai_icons.clone(),
                                                toggle_slot,
                                                toggle_icon,
                                                px(16.),
                                                toggle_color,
                                            ))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_sidebar(cx);
                                            })),
                                    ),
                            )
                            .with_spring(
                                "sidebar-brand-px",
                                sidebar_motion(6. + 10. * (1. - expanded)),
                                |row, pad| row.px(px(pad.max(0.))),
                            ),
                    )
                    .child(navigation)
                    .child(div().flex_1())
                    .child(theme_row),
            )
            .with_spring(
                "sidebar-width",
                sidebar_motion(
                    metrics::SIDEBAR_COLLAPSED_WIDTH
                        + (metrics::SIDEBAR_EXPANDED_WIDTH - metrics::SIDEBAR_COLLAPSED_WIDTH)
                            * expanded,
                ),
                |sidebar, width| {
                    sidebar.w(px(width.clamp(
                        metrics::SIDEBAR_COLLAPSED_WIDTH,
                        metrics::SIDEBAR_EXPANDED_WIDTH,
                    )))
                },
            )
    }
}
