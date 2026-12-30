use super::*;
use crate::kubai_icons::{KubaiIconSlot, KubaiLineIcon, kubai_line_icon};
use gpui_kit::component::tooltip::Tooltip;

const SIDEBAR_SPARKLINE_SAMPLES: usize = 36;

fn compact_rate(bytes_per_second: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let value = bytes_per_second as f64;
    if value >= GIB {
        format!("{:.1}G", value / GIB)
    } else if value >= MIB {
        format!("{:.1}M", value / MIB)
    } else if value >= KIB {
        let kib = value / KIB;
        if kib >= 100.0 {
            format!("{kib:.0}K")
        } else {
            format!("{kib:.1}K")
        }
    } else {
        format!("{bytes_per_second}B")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RenderedTrafficState {
    visible: bool,
    collapsed: bool,
    offline: bool,
    lang: Lang,
    down_text: String,
    up_text: String,
    tooltip_text: String,
    has_down: bool,
    has_up: bool,
    sparkline: Vec<(u64, u64)>,
}

impl Default for RenderedTrafficState {
    fn default() -> Self {
        Self {
            visible: false,
            collapsed: false,
            offline: false,
            lang: Lang::En,
            down_text: String::new(),
            up_text: String::new(),
            tooltip_text: String::new(),
            has_down: false,
            has_up: false,
            sparkline: Vec::new(),
        }
    }
}

pub struct SidebarTrafficStrip {
    telemetry: Entity<pages::home::telemetry::Telemetry>,
    visible: bool,
    collapsed: bool,
    synced_offline: bool,
    offline_until_traffic_revision: Option<u64>,
    lang: Lang,
    rendered: RenderedTrafficState,
    _telemetry_subscription: Subscription,
}

impl SidebarTrafficStrip {
    pub fn new(
        telemetry: Entity<pages::home::telemetry::Telemetry>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.observe(&telemetry, |this, _, cx| {
            if !this.visible {
                return;
            }
            let revision = this.telemetry.read(cx).traffic_revision();
            if this
                .offline_until_traffic_revision
                .is_some_and(|offline_rev| offline_rev != revision)
            {
                this.offline_until_traffic_revision = None;
            }
            let next = this.compute_rendered(cx);
            if next != this.rendered {
                this.rendered = next;
                cx.notify();
            }
        });
        Self {
            telemetry,
            visible: false,
            collapsed: false,
            synced_offline: false,
            offline_until_traffic_revision: None,
            lang: Lang::En,
            rendered: RenderedTrafficState::default(),
            _telemetry_subscription: subscription,
        }
    }

    fn compute_rendered(&self, cx: &App) -> RenderedTrafficState {
        let snapshot = self.telemetry.read(cx);
        let offline = snapshot.is_reconnecting()
            || self.offline_until_traffic_revision == Some(snapshot.traffic_revision());
        let (down_raw, up_raw) = if offline {
            (None, None)
        } else {
            (snapshot.latest_download(), snapshot.latest_upload())
        };
        let down_full = down_raw.map_or_else(|| "—".into(), crate::format::rate);
        let up_full = up_raw.map_or_else(|| "—".into(), crate::format::rate);
        let tooltip_text = format!("↑ {up_full} · ↓ {down_full}");
        let (down_text, up_text) = if self.collapsed {
            (
                down_raw.map_or_else(|| "—".into(), compact_rate),
                up_raw.map_or_else(|| "—".into(), compact_rate),
            )
        } else {
            (down_full, up_full)
        };
        let sparkline = if self.collapsed || offline {
            Vec::new()
        } else {
            let recent = snapshot.recent_samples(SIDEBAR_SPARKLINE_SAMPLES);
            if recent.iter().all(|&(up, down)| up == 0 && down == 0) {
                Vec::new()
            } else if recent.len() < SIDEBAR_SPARKLINE_SAMPLES {
                let mut padded = vec![(0, 0); SIDEBAR_SPARKLINE_SAMPLES - recent.len()];
                padded.extend(recent);
                padded
            } else {
                recent
            }
        };
        RenderedTrafficState {
            visible: self.visible,
            collapsed: self.collapsed,
            offline,
            lang: self.lang,
            down_text,
            up_text,
            tooltip_text,
            has_down: down_raw.is_some(),
            has_up: up_raw.is_some(),
            sparkline,
        }
    }

    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        if visible {
            self.rendered = self.compute_rendered(cx);
        } else {
            self.rendered.visible = false;
        }
    }

    pub fn sync(
        &mut self,
        visible: bool,
        collapsed: bool,
        offline: bool,
        lang: Lang,
        cx: &mut Context<Self>,
    ) {
        let was_visible = self.visible;
        self.visible = visible;
        self.collapsed = collapsed;
        self.lang = lang;
        if offline && !self.synced_offline {
            let revision = self.telemetry.read(cx).traffic_revision();
            self.offline_until_traffic_revision = Some(revision);
        } else if !offline {
            self.offline_until_traffic_revision = None;
        }
        self.synced_offline = offline;
        if !visible {
            self.rendered.visible = false;
            return;
        }
        let next = self.compute_rendered(cx);
        if next != self.rendered {
            self.rendered = next;
            if was_visible {
                cx.notify();
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn rendered_rates(&self) -> (&str, &str, bool) {
        (
            &self.rendered.down_text,
            &self.rendered.up_text,
            self.rendered.offline,
        )
    }

    #[cfg(test)]
    pub(crate) fn has_sparkline_samples(&self) -> bool {
        !self.rendered.sparkline.is_empty()
    }
}

impl Render for SidebarTrafficStrip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = cx.theme().is_dark();
        self.rendered = self.compute_rendered(cx);
        let lang = self.rendered.lang;
        let tooltip_text = self.rendered.tooltip_text.clone();
        let down_text = self.rendered.down_text.clone();
        let up_text = self.rendered.up_text.clone();
        let mono = cx.theme().mono_font_family.clone();
        let down_accent = cx.theme().chart_1;
        let up_accent = cx.theme().chart_2;
        let down_color = if self.rendered.has_down {
            cx.theme().foreground
        } else {
            cx.theme().muted_foreground
        };
        let up_color = if self.rendered.has_up {
            cx.theme().foreground
        } else {
            cx.theme().muted_foreground
        };

        if self.rendered.collapsed {
            return v_flex()
                .id("sidebar-traffic")
                .debug_selector(|| "sidebar-traffic".into())
                .w_full()
                .overflow_hidden()
                .px(px(4.))
                .pt(px(8.))
                .pb(px(16.))
                .gap(px(3.))
                .tooltip(move |window, cx| Tooltip::new(tooltip_text.clone()).build(window, cx))
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_center()
                        .gap(px(2.))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(10.))
                                .line_height(px(13.))
                                .font_semibold()
                                .text_color(up_accent)
                                .child("↑"),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(mono.clone())
                                .font_features(crate::appearance::tabular_nums())
                                .text_size(px(10.5))
                                .line_height(px(13.))
                                .font_medium()
                                .text_color(up_color)
                                .child(up_text),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_center()
                        .gap(px(2.))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(10.))
                                .line_height(px(13.))
                                .font_semibold()
                                .text_color(down_accent)
                                .child("↓"),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(mono)
                                .font_features(crate::appearance::tabular_nums())
                                .text_size(px(10.5))
                                .line_height(px(13.))
                                .font_medium()
                                .text_color(down_color)
                                .child(down_text),
                        ),
                )
                .into_any_element();
        }

        let sparkline_samples = self.rendered.sparkline.clone();
        let baseline_color = cx.theme().border.opacity(if dark { 0.45 } else { 0.6 });
        let sparkline = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let plot = Bounds::new(
                    bounds.origin + point(px(1.), px(2.)),
                    bounds.size - size(px(2.), px(4.)),
                );
                if plot.size.width <= px(0.) || plot.size.height <= px(0.) {
                    return;
                }
                if sparkline_samples.len() < 2 {
                    let mut baseline = PathBuilder::stroke(px(1.));
                    baseline.move_to(point(plot.left(), plot.bottom()));
                    baseline.line_to(point(plot.right(), plot.bottom()));
                    if let Ok(path) = baseline.build() {
                        window.paint_path(path, baseline_color);
                    }
                    return;
                }
                let peak = sparkline_samples
                    .iter()
                    .map(|&(up, down)| up.max(down))
                    .max()
                    .unwrap_or(1)
                    .max(1);
                let maximum = (peak as f64) * 1.1;
                let down_values: Vec<f64> = sparkline_samples
                    .iter()
                    .map(|&(_, down)| down as f64)
                    .collect();
                let up_values: Vec<f64> =
                    sparkline_samples.iter().map(|&(up, _)| up as f64).collect();
                let series = [
                    (&down_values, down_accent, false),
                    (&up_values, up_accent, true),
                ];
                for (values, color, _) in series {
                    let mut area = PathBuilder::fill();
                    pages::home::telemetry::chart::curve(
                        &mut area,
                        values,
                        plot,
                        maximum,
                        SIDEBAR_SPARKLINE_SAMPLES,
                        true,
                    );
                    if let Ok(path) = area.build() {
                        let fill = linear_gradient(
                            180.,
                            linear_color_stop(color.opacity(if dark { 0.16 } else { 0.10 }), 0.),
                            linear_color_stop(color.opacity(0.0), 1.),
                        );
                        window.paint_path(path, fill);
                    }
                }
                for (values, color, upload) in series {
                    let mut line = pages::home::telemetry::chart::sparkline_stroke(upload);
                    pages::home::telemetry::chart::curve(
                        &mut line,
                        values,
                        plot,
                        maximum,
                        SIDEBAR_SPARKLINE_SAMPLES,
                        false,
                    );
                    if let Ok(path) = line.build() {
                        window.paint_path(path, color);
                    }
                }
            },
        )
        .size_full();

        v_flex()
            .id("sidebar-traffic")
            .debug_selector(|| "sidebar-traffic".into())
            .w_full()
            .overflow_hidden()
            .px(px(8.))
            .pt(px(8.))
            .pb(px(16.))
            .gap(px(6.))
            .tooltip(move |window, cx| Tooltip::new(tooltip_text.clone()).build(window, cx))
            .child(
                div()
                    .id("sidebar-traffic-sparkline")
                    .debug_selector(|| "sidebar-traffic-sparkline".into())
                    .w_full()
                    .h(px(26.))
                    .child(sparkline),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap(px(3.))
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                h_flex()
                                    .min_w_0()
                                    .items_center()
                                    .gap(px(5.))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_xs()
                                            .line_height(px(15.))
                                            .font_semibold()
                                            .text_color(up_accent)
                                            .child("↑"),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(11.5))
                                            .line_height(px(15.))
                                            .text_color(cx.theme().muted_foreground)
                                            .child(tr(lang, "home.upload")),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .font_family(mono.clone())
                                    .font_features(crate::appearance::tabular_nums())
                                    .text_size(px(11.5))
                                    .line_height(px(15.))
                                    .font_medium()
                                    .text_color(up_color)
                                    .child(up_text),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                h_flex()
                                    .min_w_0()
                                    .items_center()
                                    .gap(px(5.))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_xs()
                                            .line_height(px(15.))
                                            .font_semibold()
                                            .text_color(down_accent)
                                            .child("↓"),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(11.5))
                                            .line_height(px(15.))
                                            .text_color(cx.theme().muted_foreground)
                                            .child(tr(lang, "home.download")),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .font_family(mono)
                                    .font_features(crate::appearance::tabular_nums())
                                    .text_size(px(11.5))
                                    .line_height(px(15.))
                                    .font_medium()
                                    .text_color(down_color)
                                    .child(down_text),
                            ),
                    ),
            )
            .into_any_element()
    }
}

pub(crate) const ENTRIES: [(Page, &str, KubaiLineIcon); 9] = [
    (Page::Home, "home.title", KubaiLineIcon::LayoutDashboard),
    (Page::Proxies, "proxies.title", KubaiLineIcon::Globe),
    (Page::Profiles, "profiles.title", KubaiLineIcon::FileText),
    (Page::Rules, "rules.title", KubaiLineIcon::BookOpen),
    (
        Page::Connections,
        "connections.title",
        KubaiLineIcon::Network,
    ),
    (Page::Test, "test.title", KubaiLineIcon::Zap),
    (Page::Mitm, "mitm.title", KubaiLineIcon::Inspect),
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
        Page::Test => KubaiLineIcon::Zap,
        Page::Mitm => KubaiLineIcon::Inspect,
        Page::Logs => KubaiLineIcon::SquareTerminal,
        Page::Settings => KubaiLineIcon::Settings,
    }
}

pub(crate) fn key_bindings(modifier: &str) -> Vec<KeyBinding> {
    let (settings_key, page_keys): (&'static str, [&'static str; 9]) = match modifier {
        "cmd" => (
            "cmd-,",
            [
                "cmd-1", "cmd-2", "cmd-3", "cmd-4", "cmd-5", "cmd-6", "cmd-7", "cmd-8", "cmd-9",
            ],
        ),
        "ctrl" => (
            "ctrl-,",
            [
                "ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-5", "ctrl-6", "ctrl-7", "ctrl-8",
                "ctrl-9",
            ],
        ),
        other => panic!("unsupported navigation key modifier: {other}"),
    };
    let page_bindings = ENTRIES
        .iter()
        .zip(page_keys)
        .map(|((page, _, _), key)| match page {
            Page::Home => KeyBinding::new(key, GoToHome, Some("Verge")),
            Page::Proxies => KeyBinding::new(key, GoToProxies, Some("Verge")),
            Page::Profiles => KeyBinding::new(key, GoToProfiles, Some("Verge")),
            Page::Rules => KeyBinding::new(key, GoToRules, Some("Verge")),
            Page::Connections => KeyBinding::new(key, GoToConnections, Some("Verge")),
            Page::Test => KeyBinding::new(key, GoToTest, Some("Verge")),
            Page::Mitm => KeyBinding::new(key, GoToMitm, Some("Verge")),
            Page::Logs => KeyBinding::new(key, GoToLogs, Some("Verge")),
            Page::Settings => KeyBinding::new(key, GoToSettings, Some("Verge")),
        });
    // AppKit displays the first binding for an action; keep the standard shortcut first.
    std::iter::once(KeyBinding::new(settings_key, GoToSettings, Some("Verge")))
        .chain(page_bindings)
        .collect()
}

// Critically damped: responsive without overshoot. Stable IDs preserve position
// and velocity when a second click reverses an unfinished transition.
fn sidebar_motion(target: f32) -> SpringAnimation<f32> {
    SpringAnimation::new(SpringConfig::new(625., 50., 1.)).to(target)
}

fn is_han(ch: char) -> bool {
    matches!(ch, '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}')
}

fn sidebar_nav_label(lang: Lang, text: &str) -> String {
    if lang != Lang::ZhCn {
        return text.to_string();
    }
    let mut chars = text.chars();
    match (chars.next(), chars.next(), chars.next()) {
        (Some(first), Some(second), None) if is_han(first) && is_han(second) => {
            format!("{first} {second}")
        }
        _ => text.to_string(),
    }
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
        } else if crate::view::uses_desktop_titlebar(window) {
            0.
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
        for (page, label, icon) in ENTRIES {
            if page == Page::Settings {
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
                .cursor_pointer()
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
                                .child(sidebar_nav_label(lang, tr(lang, label))),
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
                    })
                    .when(page == Page::Mitm && self.state.tap_status.running, |row| {
                        let dot_color = if self
                            .state
                            .tap_status
                            .diagnosis
                            .as_ref()
                            .is_some_and(|d| !d.taken_over)
                        {
                            cx.theme().warning
                        } else {
                            cx.theme().success
                        };
                        row.child(
                            div()
                                .debug_selector(|| "nav-mitm-live-dot".into())
                                .absolute()
                                .right(px(if collapsed { 9. } else { 11. }))
                                .top(px(if collapsed { 8. } else { 15. }))
                                .size(px(6.))
                                .rounded_full()
                                .bg(dot_color),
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

        let show_traffic = self.state.page != Page::Home;
        let offline = self.state.core_status == crate::ui::CoreStatus::Offline;
        self.sidebar_traffic.update(cx, |strip, cx| {
            strip.sync(show_traffic, collapsed, offline, lang, cx);
        });

        v_flex()
            .id("verge-sidebar")
            .debug_selector(|| "verge-sidebar".into())
            .h_full()
            .flex_shrink_0()
            // The parent already paints the sidebar through the rounded frame.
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
                                            .cursor_pointer()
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
                    .when(show_traffic, |col| col.child(self.sidebar_traffic.clone())),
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

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn sidebar_nav_label_spaces_two_han_chars_in_zh_cn_only() {
        let mut zh_labels = Vec::new();
        for (_, key, _) in ENTRIES {
            zh_labels.push(sidebar_nav_label(Lang::ZhCn, tr(Lang::ZhCn, key)));
        }
        assert_eq!(
            zh_labels,
            vec![
                "概 览", "代 理", "配 置", "规 则", "连 接", "测 试", "抓 包", "日 志", "设 置",
            ]
        );

        for (_, key, _) in ENTRIES {
            let en = tr(Lang::En, key);
            assert_eq!(sidebar_nav_label(Lang::En, en), en);
        }

        assert_eq!(sidebar_nav_label(Lang::ZhCn, "抓包"), "抓 包");
        assert_eq!(sidebar_nav_label(Lang::En, "MitM"), "MitM");
        assert_eq!(sidebar_nav_label(Lang::ZhCn, "家"), "家");
        assert_eq!(sidebar_nav_label(Lang::ZhCn, "主菜单"), "主菜单");
        assert_eq!(sidebar_nav_label(Lang::ZhCn, "UI"), "UI");
        assert_eq!(sidebar_nav_label(Lang::ZhCn, "A览"), "A览");
        assert_eq!(sidebar_nav_label(Lang::En, "概览"), "概览");
    }
}
