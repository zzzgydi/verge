use super::*;

pub(crate) const ENTRIES: [(Page, &str, IconName); 8] = [
    (Page::Home, "home.title", IconName::LayoutDashboard),
    (Page::Proxies, "proxies.title", IconName::Globe),
    (Page::Profiles, "profiles.title", IconName::File),
    (Page::Rules, "rules.title", IconName::BookOpen),
    (Page::Connections, "connections.title", IconName::Network),
    (Page::Logs, "logs.title", IconName::SquareTerminal),
    (Page::Ai, "ai.title", IconName::Bot),
    (Page::Settings, "settings.title", IconName::Settings),
];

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
            Page::Ai => KeyBinding::new(&key, GoToAi, Some("Verge")),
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
        cx.notify();
    }

    pub(super) fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
                        .child(Icon::new(icon).size(px(17.)).flex_shrink_0().text_color(
                            if active {
                                cx.theme().primary
                            } else {
                                cx.theme().sidebar_foreground
                            },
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
            navigation =
                navigation.child(div().relative().w_full().child(button).when(active, |row| {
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
                }));
        }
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
                        Button::new("sidebar-toggle")
                            .debug_selector(|| "sidebar-toggle".into())
                            .ghost()
                            .small()
                            .size(px(32.))
                            .accessibility_label(tr(lang, "sidebar.toggle"))
                            .tooltip(tr(lang, "sidebar.toggle"))
                            .icon(if collapsed {
                                IconName::PanelLeftOpen
                            } else {
                                IconName::PanelLeftClose
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_sidebar(cx);
                            })),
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
