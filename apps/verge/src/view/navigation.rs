use super::*;
use crate::kubai_icons::{KubaiLineIcon, SidebarIconSlot, kubai_line_icon};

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
        self.sidebar_icons.update(cx, |icons, cx| {
            icons.trigger_play(SidebarIconSlot::SidebarToggle, toggle_icon, cx);
        });
        cx.notify();
    }

    pub(super) fn sidebar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sidebar_icons.update(cx, |icons, cx| {
            icons.begin_frame(window, cx);
        });

        let collapsed = self.sidebar_collapsed;
        let expanded = if collapsed { 0. } else { 1. };
        let lang = self.lang();
        let dark = cx.theme().is_dark();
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
            let slot = SidebarIconSlot::Nav(page);
            let hovered = self.sidebar_icons.read(cx).is_hovered(slot);
            let icon_color = if active {
                cx.theme().sidebar_accent_foreground
            } else if hovered {
                cx.theme().foreground
            } else {
                cx.theme().sidebar_foreground
            };
            let icons_for_hover = self.sidebar_icons.clone();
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
                            self.sidebar_icons.clone(),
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
                            sidebar_motion(11. * expanded),
                            |row, gap| row.gap(px(gap.max(0.))),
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

        let toggle_slot = SidebarIconSlot::SidebarToggle;
        let toggle_icon = if collapsed {
            KubaiLineIcon::PanelLeftOpen
        } else {
            KubaiLineIcon::PanelLeftClose
        };
        let toggle_hovered = self.sidebar_icons.read(cx).is_hovered(toggle_slot);
        let toggle_color = if toggle_hovered {
            cx.theme().foreground
        } else {
            cx.theme().sidebar_foreground
        };
        let icons_for_toggle = self.sidebar_icons.clone();

        v_flex()
            .id("verge-sidebar")
            .debug_selector(|| "verge-sidebar".into())
            .h_full()
            .flex_shrink_0()
            .px(px(6.))
            .bg(cx.theme().sidebar)
            .overflow_hidden()
            .gap_2()
            .child(
                h_flex()
                    .h(px(56.))
                    .w_full()
                    .flex_shrink_0()
                    .px(px(6.))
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
                                    .border_color(cx.theme().list_active_border.opacity(if dark {
                                        0.48
                                    } else {
                                        0.65
                                    }))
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
                                        self.sidebar_icons.clone(),
                                        toggle_slot,
                                        toggle_icon,
                                        px(16.),
                                        toggle_color,
                                    ))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_sidebar(cx);
                                    })),
                            ),
                    ),
            )
            .child(navigation)
            .child(div().flex_1())
            .with_spring(
                "sidebar-width",
                sidebar_motion(56. + 148. * expanded),
                |sidebar, width| sidebar.w(px(width.clamp(56., 204.))),
            )
    }
}
