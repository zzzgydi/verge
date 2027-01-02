use crate::cell_bridge;
use super::*;
use cell_ui::palette as c;
use cell_ui::theme::ink;
use cell_ui::tokens::{
    icon as cell_icon, radius as cell_radius, role::line, space,
};
use cell_ui::{
    Icon as CellIcon, Lamp, LampState, Look, Rounding, SidebarButton, SurfaceExt as _, TwExt as _,
    TwSurfaceExt as _, click_center_sq, hrule_subtle, row, style,
};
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
        let down_accent = cx.theme().primary;
        let up_accent = ink(c::INFO, cx);
        let down_color = if self.rendered.has_down {
            ink(c::FOREGROUND, cx)
        } else {
            ink(c::MUTED_FOREGROUND, cx)
        };
        let up_color = if self.rendered.has_up {
            ink(c::FOREGROUND, cx)
        } else {
            ink(c::MUTED_FOREGROUND, cx)
        };

        if self.rendered.collapsed {
            return v_flex()
                .id("sidebar-traffic")
                .debug_selector(|| "sidebar-traffic".into())
                .w_full()
                .overflow_hidden()
                .px(px(space::_4))
                .pt(px(space::_8))
                .pb(px(space::_16))
                .gap(px(space::_2))
                .tooltip(move |window, cx| Tooltip::new(tooltip_text.clone()).build(window, cx))
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_center()
                        .gap(px(space::_2))
                        .child(
                            div()
                                .flex_shrink_0()
                                .type_style(style::CAPTION)
                                .text_color(up_accent)
                                .child("↑"),
                        )
                        .child(
                            cell_bridge::fade_text(
                                up_text,
                                style::CAPTION.tabular(),
                                true,
                                up_color,
                                cx,
                            ),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_center()
                        .gap(px(space::_2))
                        .child(
                            div()
                                .flex_shrink_0()
                                .type_style(style::CAPTION)
                                .text_color(down_accent)
                                .child("↓"),
                        )
                        .child(
                            cell_bridge::fade_text(
                                down_text,
                                style::CAPTION.tabular(),
                                true,
                                down_color,
                                cx,
                            ),
                        ),
                )
                .into_any_element();
        }

        let sparkline_samples = self.rendered.sparkline.clone();
        let baseline_color = ink(c::HAIRLINE, cx);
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
            .px(px(space::_8))
            .pt(px(space::_8))
            .pb(px(space::_16))
            .gap(px(space::_6))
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
                    .gap(px(space::_2))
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
                                    .gap(px(space::_4))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .type_style(style::CAPTION)
                                            .text_color(up_accent)
                                            .child("↑"),
                                    )
                                    .child(
                                        cell_bridge::fade_text(
                                            tr(lang, "home.upload"),
                                            style::CAPTION,
                                            false,
                                            ink(c::MUTED_FOREGROUND, cx),
                                            cx,
                                        )
                                        .flex_1(),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .type_style(style::CAPTION.tabular())
                                    .mono()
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
                                    .gap(px(space::_4))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .type_style(style::CAPTION)
                                            .text_color(down_accent)
                                            .child("↓"),
                                    )
                                    .child(
                                        cell_bridge::fade_text(
                                            tr(lang, "home.download"),
                                            style::CAPTION,
                                            false,
                                            ink(c::MUTED_FOREGROUND, cx),
                                            cx,
                                        )
                                        .flex_1(),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .type_style(style::CAPTION.tabular())
                                    .mono()
                                    .text_color(down_color)
                                    .child(down_text),
                            ),
                    ),
            )
            .into_any_element()
    }
}

pub(crate) const ENTRIES: [(Page, &str, CellIcon); 9] = [
    (Page::Home, "home.title", CellIcon::Dashboard),
    (Page::Proxies, "proxies.title", CellIcon::Globe),
    (Page::Profiles, "profiles.title", CellIcon::FileText),
    (Page::Rules, "rules.title", CellIcon::BookOpen),
    (Page::Connections, "connections.title", CellIcon::Activity),
    (Page::Test, "test.title", CellIcon::Bolt),
    (Page::Mitm, "mitm.title", CellIcon::Inspect),
    (Page::Logs, "logs.title", CellIcon::SquareTerminal),
    (Page::Settings, "settings.title", CellIcon::Settings),
];

pub(crate) const DESIGN_SYSTEM_ENTRY: (Page, &str, CellIcon) =
    (Page::DesignSystem, "nav.design_system", CellIcon::Palette);

#[allow(dead_code)]
pub(crate) const fn icon_for_page(page: Page) -> CellIcon {
    match page {
        Page::Home => CellIcon::Dashboard,
        Page::Proxies => CellIcon::Globe,
        Page::Profiles => CellIcon::FileText,
        Page::Rules => CellIcon::BookOpen,
        Page::Connections => CellIcon::Activity,
        Page::Test => CellIcon::Bolt,
        Page::Mitm => CellIcon::Inspect,
        Page::Logs => CellIcon::SquareTerminal,
        Page::Settings => CellIcon::Settings,
        Page::DesignSystem => CellIcon::Palette,
    }
}

pub(crate) fn key_bindings(modifier: &str) -> Vec<KeyBinding> {
    let (settings_key, design_system_key, page_keys): (&'static str, &'static str, [&'static str; 9]) =
        match modifier {
            "cmd" => (
                "cmd-,",
                "cmd-0",
                [
                    "cmd-1", "cmd-2", "cmd-3", "cmd-4", "cmd-5", "cmd-6", "cmd-7", "cmd-8",
                    "cmd-9",
                ],
            ),
            "ctrl" => (
                "ctrl-,",
                "ctrl-0",
                [
                    "ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-5", "ctrl-6", "ctrl-7",
                    "ctrl-8", "ctrl-9",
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
            Page::DesignSystem => KeyBinding::new(key, GoToDesignSystem, Some("Verge")),
        });
    // AppKit displays the first binding for an action; keep the standard shortcut first.
    std::iter::once(KeyBinding::new(settings_key, GoToSettings, Some("Verge")))
        .chain(page_bindings)
        .chain(std::iter::once(KeyBinding::new(
            design_system_key,
            GoToDesignSystem,
            Some("Verge"),
        )))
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

/// Overlays `cell_bridge::list_rims` measured strictly post-prepaint so progressive
/// vertical blur edges track the live scroll position with zero stale-frame lag.
struct SidebarScrollRims {
    child: AnyElement,
    handle: ScrollHandle,
    tone: Hsla,
}

impl IntoElement for SidebarScrollRims {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for SidebarScrollRims {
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
        let scrolled = (-f32::from(self.handle.offset().y)).max(0.);
        let rest = (f32::from(self.handle.max_offset().y) - scrolled).max(0.);
        let mut overlay = div()
            .size_full()
            .child(cell_bridge::list_rims(self.tone, scrolled, rest, cx))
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

impl MainView {
    pub(crate) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
        cx.notify();
    }

    fn render_sidebar_nav_item(
        &self,
        page: Page,
        label_key: &'static str,
        icon: CellIcon,
        collapsed: bool,
        lang: Lang,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.state.page == page;
        let label_raw = tr(lang, label_key);
        let tooltip_label: SharedString = label_raw.into();
        let mitm_lamp_state = (page == Page::Mitm && self.state.tap_status.running).then(|| {
            if self
                .state
                .tap_status
                .diagnosis
                .as_ref()
                .is_some_and(|d| !d.taken_over)
            {
                LampState::Waiting
            } else {
                LampState::Running
            }
        });

        if collapsed {
            let icon_color = if active {
                cx.theme().primary
            } else {
                ink(c::GLYPH, cx)
            };
            let look = if active {
                Look::new()
                    .fill(ink(c::SIDEBAR_SELECTED, cx))
                    .border(line::HAIRLINE, cell_ui::skin::hairline(cx))
                    .shadows(cell_ui::skin::selected(cx))
            } else {
                Look::new()
                    .hover(ink(c::HOVER, cx))
                    .press(ink(c::ACCENT_PRESSED, cx))
            };
            let dot_ring = if active {
                ink(c::SIDEBAR_SELECTED, cx)
            } else {
                ink(c::WINDOW, cx)
            };
            let collapsed_dot = mitm_lamp_state.map(|state| {
                let dot_color = match state {
                    LampState::Waiting => ink(c::WARNING, cx),
                    _ => ink(c::SUCCESS, cx),
                };
                div()
                    .debug_selector(|| "nav-mitm-live-dot".into())
                    .absolute()
                    .top(px(space::_4))
                    .right(px(space::_6))
                    .size(px(space::_8))
                    .rounded_full()
                    .border_1()
                    .border_color(dot_ring)
                    .bg(dot_color)
            });
            let button = div()
                .id(SharedString::from(format!("nav-{page:?}")))
                .debug_selector(move || format!("nav-{page:?}"))
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .w(px(crate::appearance::metrics::SIDEBAR_COLLAPSED_ITEM_W))
                .h(px(crate::appearance::metrics::SIDEBAR_COLLAPSED_ITEM_H))
                .cursor_pointer()
                .tooltip(move |window, cx| {
                    Tooltip::new(tooltip_label.clone()).build(window, cx)
                })
                .on_click(cx.listener(move |this, _, _, cx| this.navigate(page, cx)))
                .child(icon.el(cell_icon::MD, icon_color))
                .when_some(collapsed_dot, |el, dot| el.child(dot))
                .surface(Rounding::squircle(cell_radius::CONTROL), look);
            return row()
                .id(SharedString::from(format!("nav-row-{page:?}")))
                .w_full()
                .justify_center()
                .child(button)
                .into_any_element();
        }

        let display_label = sidebar_nav_label(lang, label_raw);
        let mut nav_button = SidebarButton::new(SharedString::from(format!("nav-btn-{page:?}")))
            .label(display_label)
            .active(active)
            .on_click(cx.listener(move |this, _, _, cx| this.navigate(page, cx)));
        nav_button = if active {
            nav_button.leading(icon.el(cell_icon::MD, cx.theme().primary))
        } else {
            nav_button.icon(icon)
        };
        if let Some(state) = mitm_lamp_state {
            nav_button = nav_button.trailing(
                div()
                    .debug_selector(|| "nav-mitm-live-dot".into())
                    .flex_shrink_0()
                    .child(Lamp::new(state).size(space::_12)),
            );
        }
        div()
            .id(SharedString::from(format!("nav-row-{page:?}")))
            .debug_selector(move || format!("nav-{page:?}"))
            .relative()
            .w_full()
            .tooltip(move |window, cx| Tooltip::new(tooltip_label.clone()).build(window, cx))
            .child(nav_button)
            .into_any_element()
    }

    /// Windows / Linux CSD unified 48px header (macOS uses zero top header bar).
    pub(super) fn desktop_header(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        use crate::appearance::metrics;
        let lang = self.lang();
        let toggle_tip: SharedString = tr(lang, "sidebar.toggle").into();
        let toggle_btn = click_center_sq("sidebar-toggle", cell_ui::tokens::role::control::SMALL)
            .debug_selector(|| "sidebar-toggle".into())
            .flex_shrink_0()
            .tooltip(move |window, cx| Tooltip::new(toggle_tip.clone()).build(window, cx))
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_sidebar(cx);
            }))
            .child(CellIcon::SidebarOpen.el(cell_icon::MD, ink(c::GLYPH, cx)))
            .capsule_look(
                Look::new()
                    .hover(ink(c::HOVER, cx))
                    .press(ink(c::ACCENT_PRESSED, cx)),
            );

        let brand = h_flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(space::_6))
            .pl(px(space::_4))
            .child(
                svg()
                    .path("branding/logo.svg")
                    .size(px(cell_icon::MD))
                    .text_color(ink(c::GLYPH, cx)),
            )
            .child(
                div()
                    .type_style(style::LABEL)
                    .text_color(ink(c::MUTED_FOREGROUND, cx))
                    .child("Verge"),
            );

        let drag_middle =
            crate::pages::components::window_drag_region("window-header-drag", window, cx)
                .debug_selector(|| "window-header-drag".into())
                .flex_1()
                .min_w_0()
                .h_full();

        let content = h_flex()
            .id("window-header")
            .debug_selector(|| "window-header".into())
            .w_full()
            .h(px(metrics::WINDOW_HEADER_HEIGHT))
            .flex_shrink_0()
            .items_center()
            .pl(px(metrics::WINDOW_INSET))
            .bg(ink(c::WINDOW, cx))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(space::_4))
                    .child(toggle_btn)
                    .child(brand),
            )
            .child(drag_middle);

        div()
            .debug_selector(|| "desktop-window-titlebar".into())
            .w_full()
            .flex_shrink_0()
            .child(
                TitleBar::new()
                    .h(px(metrics::WINDOW_HEADER_HEIGHT))
                    .bg(ink(c::WINDOW, cx))
                    .border_b_0()
                    .child(content.flex_1().min_w_0()),
            )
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
        let desktop_titlebar = crate::view::uses_desktop_titlebar(window);
        let top_safe_height = if cfg!(target_os = "macos") && !window.is_fullscreen() {
            metrics::MACOS_TRAFFIC_LIGHT_SAFE_HEIGHT
        } else if desktop_titlebar {
            0.
        } else {
            metrics::WINDOW_INSET
        };
        let drag_strip = (!desktop_titlebar).then(|| {
            crate::pages::components::window_drag_region("sidebar-window-drag", window, cx)
                .debug_selector(|| "sidebar-window-drag".into())
                .w_full()
                .h(px(top_safe_height))
                .flex_shrink_0()
        });

        let mut navigation = v_flex().gap(px(space::_2));
        for (page, label_key, icon) in ENTRIES {
            if page == Page::Settings {
                navigation = navigation.child(
                    div()
                        .px(px(space::_8))
                        .py(px(space::_4))
                        .child(hrule_subtle(cx)),
                );
            }
            navigation = navigation.child(self.render_sidebar_nav_item(
                page,
                label_key,
                icon,
                collapsed,
                lang,
                cx,
            ));
        }

        // Dedicated Design System entry below Settings (`cmd-0` / `ctrl-0`).
        let (ds_page, ds_label, ds_icon) = DESIGN_SYSTEM_ENTRY;
        navigation = navigation.child(self.render_sidebar_nav_item(
            ds_page,
            ds_label,
            ds_icon,
            collapsed,
            lang,
            cx,
        ));

        let show_traffic = self.state.page != Page::Home;
        let offline = self.state.core_status == crate::ui::CoreStatus::Offline;
        self.sidebar_traffic.update(cx, |strip, cx| {
            strip.sync(show_traffic, collapsed, offline, lang, cx);
        });

        let toggle_tip: SharedString = tr(lang, "sidebar.toggle").into();
        let top_slot = (!desktop_titlebar).then(|| {
            if collapsed {
                // Collapsed: ONLY the clean centered sidebar button (no logo).
                row()
                    .w_full()
                    .h(px(metrics::SIDEBAR_COLLAPSED_ITEM_H + space::_8))
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .id("sidebar-toggle")
                            .debug_selector(|| "sidebar-toggle".into())
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(metrics::SIDEBAR_COLLAPSED_ITEM_W))
                            .h(px(metrics::SIDEBAR_COLLAPSED_ITEM_H))
                            .cursor_pointer()
                            .tooltip(move |window, cx| {
                                Tooltip::new(toggle_tip.clone()).build(window, cx)
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_sidebar(cx);
                            }))
                            .child(CellIcon::SidebarOpen.el(cell_icon::MD, ink(c::GLYPH, cx)))
                            .surface(
                                Rounding::squircle(cell_radius::CONTROL),
                                Look::new()
                                    .hover(ink(c::HOVER, cx))
                                    .press(ink(c::ACCENT_PRESSED, cx)),
                            ),
                    )
                    .into_any_element()
            } else {
                // Expanded: ONLY the clean logo + Verge wordmark at rest; subtle collapse icon on row hover.
                let brand_emblem = div()
                    .size(px(space::_24))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        svg()
                            .path("branding/logo.svg")
                            .size(px(cell_icon::MD))
                            .text_color(ink(c::FOREGROUND, cx)),
                    );
                let hover_collapse = div()
                    .id("sidebar-toggle")
                    .debug_selector(|| "sidebar-toggle".into())
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .size(px(space::_28))
                    .opacity(0.)
                    .group_hover("sidebar-brand-row", |s| s.opacity(1.))
                    .cursor_pointer()
                    .tooltip(move |window, cx| Tooltip::new(toggle_tip.clone()).build(window, cx))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_sidebar(cx);
                    }))
                    .child(CellIcon::SidebarOpen.el(cell_icon::SM, ink(c::GLYPH, cx)))
                    .surface(
                        Rounding::squircle(cell_radius::MD),
                        Look::new()
                            .hover(ink(c::HOVER, cx))
                            .press(ink(c::ACCENT_PRESSED, cx)),
                    );
                h_flex()
                    .id("sidebar-brand-row")
                    .group("sidebar-brand-row")
                    .w_full()
                    .h(px(metrics::SIDEBAR_COLLAPSED_ITEM_H + space::_8))
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .px(px(space::_8))
                    .gap(px(space::_6))
                    .child(
                        h_flex()
                            .min_w_0()
                            .flex_1()
                            .items_center()
                            .gap(px(space::_8))
                            .child(brand_emblem)
                            .child(
                                cell_bridge::fade_text(
                                    "Verge",
                                    style::PROSE,
                                    false,
                                    ink(c::FOREGROUND, cx),
                                    cx,
                                )
                                .flex_1(),
                            ),
                    )
                    .child(hover_collapse)
                    .into_any_element()
            }
        });

        let nav_scroll_handle = window
            .use_keyed_state("sidebar-nav-scroll", cx, |_, _| ScrollHandle::new())
            .read(cx)
            .clone();
        let nav_viewport = SidebarScrollRims {
            child: div()
                .id("sidebar-nav-scroll-area")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&nav_scroll_handle)
                .child(navigation.py(px(space::_2)).pb(px(space::_8)))
                .into_any_element(),
            handle: nav_scroll_handle,
            tone: ink(c::WINDOW, cx),
        };

        v_flex()
            .id("verge-sidebar")
            .debug_selector(|| "verge-sidebar".into())
            .h_full()
            .flex_shrink_0()
            .overflow_hidden()
            .when_some(drag_strip, |el, drag| el.child(drag))
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .px(px(space::_6))
                    .pb(px(metrics::WINDOW_INSET))
                    .gap(px(space::_4))
                    .when_some(top_slot, |col, slot| col.child(slot))
                    .child(div().flex_1().min_h_0().w_full().child(nav_viewport))
                    .when(show_traffic, |col| {
                        col.child(
                            v_flex()
                                .flex_shrink_0()
                                .w_full()
                                .gap(px(space::_4))
                                .child(div().px(px(space::_8)).child(hrule_subtle(cx)))
                                .child(self.sidebar_traffic.clone()),
                        )
                    }),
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
    use crate::cell_bridge;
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
