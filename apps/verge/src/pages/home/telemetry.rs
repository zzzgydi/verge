//! Bounded realtime telemetry entities updated without directly notifying `MainView`.
mod chart;
use super::number_flow::{NumberFlowState, render_number_flow};
use crate::appearance::{self, metrics};
use crate::kubai_icons::{
    KubaiIconSlot, KubaiIcons, KubaiLineIcon, ToolbarIconSlot, kubai_line_icon,
};
use crate::ui::{CoreStatus, Page, UiState};
use crate::view::MainView;
use crate::{
    domain::{MemoryEvent, ProxySnapshot, RealtimeEvent, RunMode, TrafficEvent},
    format,
    i18n::{self, Lang, tr},
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex, tooltip::Tooltip, v_flex};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::collections::VecDeque;
#[cfg(not(test))]
use std::time::Instant;

const HISTORY_SAMPLES: usize = 40;
const MAX_NESTED_ROUTE_DEPTH: usize = 16;

fn is_group_kind(kind: &str) -> bool {
    ["selector", "urltest", "fallback", "loadbalance", "relay"]
        .iter()
        .any(|group_kind| kind.eq_ignore_ascii_case(group_kind))
}

fn is_proxy_group(snapshot: &ProxySnapshot, name: &str) -> bool {
    snapshot.groups.iter().any(|group| group.name == name)
        || snapshot
            .proxies
            .get(name)
            .is_some_and(|detail| detail.selected.is_some() || is_group_kind(&detail.kind))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PrimaryLatencyState {
    Direct,
    Offline,
    #[default]
    Unavailable,
    Measured {
        delay_ms: u32,
        node_name: String,
    },
    Timeout {
        node_name: String,
    },
    Untested {
        node_name: String,
    },
    TailnetOnly {
        node_name: String,
    },
}

pub fn resolve_leaf<'a>(snapshot: &'a ProxySnapshot, start: &'a str) -> Option<&'a str> {
    let mut current = start;
    let mut visited: Vec<&str> = Vec::with_capacity(8);
    for _ in 0..MAX_NESTED_ROUTE_DEPTH {
        if !visited.contains(&current) {
            visited.push(current);
        }
        let next = snapshot
            .proxies
            .get(current)
            .and_then(|detail| detail.selected.as_deref())
            .or_else(|| {
                snapshot
                    .groups
                    .iter()
                    .find(|group| group.name == current)
                    .and_then(|group| group.selected.as_deref())
            });
        match next {
            Some(next) => {
                if visited.contains(&next) {
                    return None;
                }
                current = next;
            }
            None => {
                return (!is_proxy_group(snapshot, current)).then_some(current);
            }
        }
    }
    (!is_proxy_group(snapshot, current)).then_some(current)
}

pub fn resolve_primary_latency(state: &UiState) -> PrimaryLatencyState {
    if state.core_status == CoreStatus::Offline {
        return PrimaryLatencyState::Offline;
    }
    if state.mode == Some(RunMode::Direct) {
        return PrimaryLatencyState::Direct;
    }
    let first_group = state.proxies.groups.iter().find(|group| {
        (state.mode == Some(RunMode::Global)) == (group.name == "GLOBAL")
            && !state
                .proxies
                .proxies
                .get(&group.name)
                .is_some_and(|proxy| proxy.hidden)
    });
    let Some(selected) = first_group.and_then(|group| group.selected.as_deref()) else {
        return PrimaryLatencyState::Unavailable;
    };
    let Some(leaf) = resolve_leaf(&state.proxies, selected) else {
        return PrimaryLatencyState::Unavailable;
    };
    if state.is_tailnet_only(leaf) {
        return PrimaryLatencyState::TailnetOnly {
            node_name: leaf.to_owned(),
        };
    }
    if state.delay_errors.contains_key(leaf) {
        return PrimaryLatencyState::Timeout {
            node_name: leaf.to_owned(),
        };
    }
    let delay = state.delays.get(leaf).copied().or_else(|| {
        state
            .proxies
            .proxies
            .get(leaf)
            .and_then(|proxy| proxy.delay)
    });
    match delay {
        Some(0) => PrimaryLatencyState::Timeout {
            node_name: leaf.to_owned(),
        },
        Some(delay_ms) => PrimaryLatencyState::Measured {
            delay_ms,
            node_name: leaf.to_owned(),
        },
        None => PrimaryLatencyState::Untested {
            node_name: leaf.to_owned(),
        },
    }
}

pub fn format_primary_latency(
    state: &PrimaryLatencyState,
    lang: Lang,
    cx: &App,
) -> (String, String, Hsla) {
    match state {
        PrimaryLatencyState::Measured {
            delay_ms,
            node_name,
        } => (
            format!("{delay_ms} ms"),
            node_name.clone(),
            appearance::delay_color(*delay_ms, cx),
        ),
        PrimaryLatencyState::Timeout { node_name } => (
            tr(lang, "proxies.timeout").into(),
            node_name.clone(),
            cx.theme().danger,
        ),
        PrimaryLatencyState::Untested { node_name } => (
            "—".into(),
            format!("{} · {node_name}", tr(lang, "home.nodes_untested")),
            cx.theme().muted_foreground,
        ),
        PrimaryLatencyState::TailnetOnly { node_name } => (
            "—".into(),
            format!(
                "{} · {node_name}",
                tr(lang, "proxies.tailscale_tailnet_only")
            ),
            cx.theme().muted_foreground,
        ),
        PrimaryLatencyState::Direct => (
            tr(lang, "home.mode.direct").into(),
            tr(lang, "home.direct_bypass").into(),
            cx.theme().chart_2,
        ),
        PrimaryLatencyState::Offline => (
            "—".into(),
            tr(lang, "home.core.offline").into(),
            cx.theme().muted_foreground,
        ),
        PrimaryLatencyState::Unavailable => ("—".into(), "—".into(), cx.theme().muted_foreground),
    }
}

pub struct Telemetry {
    history: VecDeque<TrafficEvent>,
    memory: Option<MemoryEvent>,
    connections: Option<usize>,
    totals: Option<(u64, u64)>,
    traffic_revision: u64,
    reconnecting: bool,
    language: Lang,
}

impl Telemetry {
    pub fn new() -> Self {
        Self {
            history: VecDeque::new(),
            memory: None,
            connections: None,
            totals: None,
            traffic_revision: 0,
            reconnecting: false,
            language: Lang::En,
        }
    }

    pub fn set_language(&mut self, language: Lang, cx: &mut Context<Self>) {
        if self.language != language {
            self.language = language;
            cx.notify();
        }
    }

    pub fn apply(&mut self, events: &[RealtimeEvent], cx: &mut Context<Self>) {
        let mut changed = false;
        for event in events {
            match event {
                RealtimeEvent::Traffic(traffic) => {
                    if self.history.len() == HISTORY_SAMPLES {
                        self.history.pop_front();
                    }
                    self.history.push_back(traffic.clone());
                    self.traffic_revision = self.traffic_revision.wrapping_add(1);
                    self.reconnecting = false;
                    changed = true;
                }
                RealtimeEvent::Memory(memory) => {
                    changed |= self.memory.as_ref() != Some(memory);
                    self.memory = Some(memory.clone());
                }
                RealtimeEvent::Connections(snapshot) => {
                    let totals = (snapshot.download_total, snapshot.upload_total);
                    changed |= self.connections != Some(snapshot.connection_count);
                    changed |= self.totals != Some(totals);
                    self.connections = Some(snapshot.connection_count);
                    self.totals = Some(totals);
                }
                RealtimeEvent::Reconnecting { .. } if !self.reconnecting => {
                    self.reconnecting = true;
                    changed = true;
                }
                _ => {}
            }
        }
        if changed {
            cx.notify();
        }
    }

    pub fn traffic_revision(&self) -> u64 {
        self.traffic_revision
    }

    pub fn is_reconnecting(&self) -> bool {
        self.reconnecting
    }

    pub fn latest_download(&self) -> Option<u64> {
        self.history.back().map(|sample| sample.down)
    }

    pub fn latest_upload(&self) -> Option<u64> {
        self.history.back().map(|sample| sample.up)
    }

    pub fn download_peak(&self) -> Option<u64> {
        self.history.iter().map(|sample| sample.down).max()
    }

    pub fn upload_peak(&self) -> Option<u64> {
        self.history.iter().map(|sample| sample.up).max()
    }

    pub fn totals(&self) -> Option<(u64, u64)> {
        self.totals
    }

    pub fn connections(&self) -> Option<usize> {
        self.connections
    }

    pub fn memory_inuse(&self) -> Option<u64> {
        self.memory.as_ref().map(|memory| memory.inuse)
    }

    fn chart_summary(&self, axis: &chart::Axis) -> String {
        let lang = self.language;
        if self.history.is_empty() {
            return tr(lang, "home.chart_empty").into();
        }
        let mut summary = i18n::fmt(
            lang,
            "home.chart_summary",
            &[
                ("count", &self.history.len().to_string()),
                ("maximum", &axis.label(1.)),
                ("unit", axis.unit),
            ],
        );
        for upload in [false, true] {
            let values: Vec<_> = self
                .history
                .iter()
                .map(|s| if upload { s.up } else { s.down })
                .collect();
            let (peak_index, peak) = values
                .iter()
                .enumerate()
                .max_by_key(|(_, value)| *value)
                .unwrap();
            summary.push(' ');
            summary.push_str(&i18n::fmt(
                lang,
                "home.chart_series",
                &[
                    (
                        "series",
                        tr(
                            lang,
                            if upload {
                                "home.upload"
                            } else {
                                "home.download"
                            },
                        ),
                    ),
                    ("first", &format::rate(values[0])),
                    ("last", &format::rate(*values.last().unwrap())),
                    ("peak", &format::rate(*peak)),
                    ("index", &(peak_index + 1).to_string()),
                ],
            ));
        }
        summary
    }
}

impl Render for Telemetry {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.language;
        let axis = chart::Axis::new(
            self.history
                .iter()
                .map(|t| t.up.max(t.down))
                .max()
                .unwrap_or(0),
        );
        let ticks = [1., 0.5, 0.].map(|fraction| axis.label(fraction));
        let tick_width = ticks
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(axis.unit))
            .fold(px(28.), |width, label| {
                let run = TextRun {
                    len: label.len(),
                    font: window.text_style().font(),
                    ..Default::default()
                };
                width.max(
                    window
                        .text_system()
                        .shape_line(SharedString::from(label.to_owned()), px(12.), &[run], None)
                        .width()
                        .ceil()
                        + px(2.),
                )
            });
        let maximum = axis.maximum;
        let samples = self.history.clone();
        let colors = [cx.theme().chart_1, cx.theme().chart_2];
        let dark = cx.theme().is_dark();
        let grid_color = cx.theme().border.opacity(if dark { 0.5 } else { 0.75 });
        let dot_ring_bg = cx.theme().background;
        let chart = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let bounds = chart::plot_bounds(bounds);
                // Minimal Linear/Activity-Monitor horizontal guides only (top, mid, baseline).
                for row in 0..=2 {
                    let y = bounds.top() + bounds.size.height * (row as f32 / 2.);
                    let mut guide = if row == 2 {
                        PathBuilder::stroke(px(1.))
                    } else {
                        PathBuilder::stroke(px(1.)).dash_array(&[px(3.), px(4.)])
                    };
                    guide.move_to(point(bounds.left(), y));
                    guide.line_to(point(bounds.right(), y));
                    if let Ok(path) = guide.build() {
                        window.paint_path(path, grid_color);
                    }
                }
                if samples.len() < 2 {
                    return;
                }
                let series: [Vec<f64>; 2] = [
                    samples.iter().map(|sample| sample.down as f64).collect(),
                    samples.iter().map(|sample| sample.up as f64).collect(),
                ];
                // Paint translucent gradient fills before strokes so neither series obscures the other.
                for (values, color) in series.iter().zip(colors) {
                    let mut area = PathBuilder::fill();
                    chart::curve(&mut area, values, bounds, maximum, HISTORY_SAMPLES, true);
                    if let Ok(path) = area.build() {
                        let fill = linear_gradient(
                            180.,
                            linear_color_stop(color.opacity(if dark { 0.22 } else { 0.14 }), 0.),
                            linear_color_stop(color.opacity(0.0), 1.),
                        );
                        window.paint_path(path, fill);
                    }
                }
                for (index, (values, color)) in series.iter().zip(colors).enumerate() {
                    let mut line = chart::series_stroke(index == 1);
                    chart::curve(&mut line, values, bounds, maximum, HISTORY_SAMPLES, false);
                    if let Ok(path) = line.build() {
                        window.paint_path(path, color);
                    }
                    if let Some(end) = chart::last_point(values, bounds, maximum, HISTORY_SAMPLES) {
                        let halo = Bounds::new(end - point(px(5.), px(5.)), size(px(10.), px(10.)));
                        window.paint_quad(
                            gpui_kit::fill(halo, color.opacity(0.24)).corner_radii(px(5.)),
                        );
                        let dot = Bounds::new(end - point(px(3.), px(3.)), size(px(6.), px(6.)));
                        window.paint_quad(
                            gpui_kit::fill(dot, color)
                                .corner_radii(px(3.))
                                .border_widths(px(1.))
                                .border_color(dot_ring_bg),
                        );
                    }
                }
            },
        )
        .size_full();
        v_flex()
            .debug_selector(|| "home-telemetry-panel".into())
            .min_w_0()
            .min_h_0()
            .flex_1()
            .h_full()
            .px(px(20.))
            .py(px(12.))
            .gap(px(6.))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .text_xs()
                    .line_height(px(16.))
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        div()
                            .id("traffic-scale")
                            .debug_selector(|| "home-traffic-unit".into())
                            .w(tick_width)
                            .flex_shrink_0()
                            .text_right()
                            .whitespace_nowrap()
                            .font_features(appearance::tabular_nums())
                            .child(axis.unit)
                            .tooltip(move |window, cx| {
                                Tooltip::new(tr(lang, "home.chart_scale")).build(window, cx)
                            }),
                    )
                    .child(h_flex().gap_3().children([false, true].map(|upload| {
                        let color = colors[usize::from(upload)];
                        h_flex()
                            .gap_1()
                            .text_color(color)
                            .child(
                                canvas(
                                    |_, _, _| (),
                                    move |bounds, _, window, _| {
                                        let mut line = chart::series_stroke(upload);
                                        line.move_to(point(bounds.left(), bounds.center().y));
                                        line.line_to(point(bounds.right(), bounds.center().y));
                                        if let Ok(path) = line.build() {
                                            window.paint_path(path, color);
                                        }
                                    },
                                )
                                .w(px(24.))
                                .h(px(12.)),
                            )
                            .child(tr(
                                lang,
                                if upload {
                                    "home.upload"
                                } else {
                                    "home.download"
                                },
                            ))
                    }))),
            )
            .child(
                h_flex()
                    .id("traffic-chart")
                    .role(Role::Image)
                    .aria_label(self.chart_summary(&axis))
                    .debug_selector(|| "home-traffic-chart".into())
                    .flex_1()
                    .min_h(px(metrics::OVERVIEW_CHART_MIN_HEIGHT))
                    .gap_2()
                    .items_stretch()
                    .child(
                        v_flex()
                            .w(tick_width)
                            .flex_shrink_0()
                            .justify_between()
                            .text_xs()
                            .line_height(px(12.))
                            .text_right()
                            .font_features(appearance::tabular_nums())
                            .text_color(cx.theme().muted_foreground)
                            .children(ticks.into_iter().enumerate().map(|(index, label)| {
                                div()
                                    .debug_selector(move || format!("home-traffic-tick-{index}"))
                                    .whitespace_nowrap()
                                    .child(label)
                            })),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(chart)
                            .when(self.history.is_empty(), |this| {
                                this.child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tr(lang, "home.traffic_waiting")),
                                )
                            }),
                    )
                    .test_support(),
            )
            .child(
                h_flex()
                    .pl(tick_width + px(8.))
                    .justify_between()
                    .text_xs()
                    .line_height(px(16.))
                    .text_color(cx.theme().muted_foreground)
                    .child(tr(lang, "home.recent"))
                    .child(tr(lang, "home.now")),
            )
    }
}

pub struct TelemetryKpiStrip {
    telemetry: Entity<Telemetry>,
    view: WeakEntity<MainView>,
    kubai_icons: Entity<KubaiIcons>,
    lang: Lang,
    primary_latency: PrimaryLatencyState,
    compact: bool,
    on_home: bool,
    window_active: bool,
    snap_next_render: bool,
    #[cfg(not(test))]
    epoch: Instant,
    download_flow: NumberFlowState,
    upload_flow: NumberFlowState,
    latency_flow: NumberFlowState,
    connections_flow: NumberFlowState,
    _telemetry_subscription: Subscription,
    #[cfg(test)]
    test_time_offset_ms: f64,
    #[cfg(test)]
    frames_requested: usize,
}

impl TelemetryKpiStrip {
    pub fn new(
        telemetry: Entity<Telemetry>,
        view: WeakEntity<MainView>,
        kubai_icons: Entity<KubaiIcons>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscription = cx.observe(&telemetry, |this, _, cx| {
            if !this.on_home {
                this.snap_all();
                return;
            }
            cx.notify();
        });
        Self {
            telemetry,
            view,
            kubai_icons,
            lang: Lang::En,
            primary_latency: PrimaryLatencyState::Unavailable,
            compact: false,
            on_home: true,
            window_active: true,
            snap_next_render: false,
            #[cfg(not(test))]
            epoch: Instant::now(),
            download_flow: NumberFlowState::new(),
            upload_flow: NumberFlowState::new(),
            latency_flow: NumberFlowState::new(),
            connections_flow: NumberFlowState::new(),
            _telemetry_subscription: subscription,
            #[cfg(test)]
            test_time_offset_ms: 0.0,
            #[cfg(test)]
            frames_requested: 0,
        }
    }

    fn now_ms(&self) -> f64 {
        #[cfg(test)]
        {
            self.test_time_offset_ms
        }
        #[cfg(not(test))]
        {
            self.epoch.elapsed().as_secs_f64() * 1000.0
        }
    }

    fn snap_all(&mut self) -> bool {
        self.download_flow.snap_to_target()
            | self.upload_flow.snap_to_target()
            | self.latency_flow.snap_to_target()
            | self.connections_flow.snap_to_target()
    }

    pub fn set_on_home(&mut self, on_home: bool, cx: &mut Context<Self>) {
        if self.on_home == on_home {
            return;
        }
        self.on_home = on_home;
        if !on_home {
            self.snap_next_render = true;
            if self.snap_all() {
                cx.notify();
            }
        }
    }

    pub fn set_window_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.window_active == active {
            return;
        }
        self.window_active = active;
        if !active && self.snap_all() {
            cx.notify();
        }
    }

    pub fn sync(
        &mut self,
        lang: Lang,
        primary_latency: PrimaryLatencyState,
        compact: bool,
        on_home: bool,
        cx: &mut Context<Self>,
    ) {
        if self.lang == lang
            && self.primary_latency == primary_latency
            && self.compact == compact
            && self.on_home == on_home
        {
            return;
        }
        self.lang = lang;
        self.primary_latency = primary_latency;
        self.compact = compact;
        self.on_home = on_home;
        if !on_home {
            self.snap_next_render = true;
            self.snap_all();
        }
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn primary_latency_state(&self) -> &PrimaryLatencyState {
        &self.primary_latency
    }

    #[cfg(test)]
    pub(crate) fn advance_test_clock_ms(&mut self, delta_ms: f64) {
        self.test_time_offset_ms += delta_ms;
    }

    #[cfg(test)]
    pub(crate) fn is_animating(&self) -> bool {
        self.download_flow.is_animating()
            || self.upload_flow.is_animating()
            || self.latency_flow.is_animating()
            || self.connections_flow.is_animating()
    }

    #[cfg(test)]
    pub(crate) fn frames_requested(&self) -> usize {
        self.frames_requested
    }

    #[cfg(test)]
    pub(crate) fn download_flow(&self) -> &NumberFlowState {
        &self.download_flow
    }

    #[cfg(test)]
    pub(crate) fn connections_flow(&self) -> &NumberFlowState {
        &self.connections_flow
    }
}

impl Render for TelemetryKpiStrip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.lang;
        let (
            down_raw,
            up_raw,
            down_rate,
            up_rate,
            down_sub,
            up_sub,
            conn_raw,
            connections_value,
            memory_sub,
        ) = {
            let snapshot = self.telemetry.read(cx);
            let down_raw = snapshot.latest_download();
            let up_raw = snapshot.latest_upload();
            let down_rate = down_raw.map_or_else(|| "—".into(), format::rate);
            let up_rate = up_raw.map_or_else(|| "—".into(), format::rate);
            let totals = snapshot.totals();
            let down_sub = format!(
                "{} {} · {} {}",
                tr(lang, "home.kpi_total"),
                totals.map_or_else(|| "—".into(), |(down, _)| format::bytes(down)),
                tr(lang, "home.kpi_peak"),
                snapshot
                    .download_peak()
                    .map_or_else(|| "—".into(), format::rate),
            );
            let up_sub = format!(
                "{} {} · {} {}",
                tr(lang, "home.kpi_total"),
                totals.map_or_else(|| "—".into(), |(_, up)| format::bytes(up)),
                tr(lang, "home.kpi_peak"),
                snapshot
                    .upload_peak()
                    .map_or_else(|| "—".into(), format::rate),
            );
            let conn_raw = snapshot.connections();
            let connections_value = conn_raw.map_or_else(|| "—".into(), |count| count.to_string());
            let memory_sub = format!(
                "{} {}",
                tr(lang, "home.core_memory"),
                snapshot
                    .memory_inuse()
                    .map_or_else(|| "—".into(), format::bytes),
            );
            (
                down_raw,
                up_raw,
                down_rate,
                up_rate,
                down_sub,
                up_sub,
                conn_raw,
                connections_value,
                memory_sub,
            )
        };

        let (latency_value, latency_sub, latency_color) =
            format_primary_latency(&self.primary_latency, lang, cx);
        let latency_mag = match self.primary_latency {
            PrimaryLatencyState::Measured { delay_ms, .. } => Some(f64::from(delay_ms)),
            _ => None,
        };

        let window_active = window.is_window_active();
        self.window_active = window_active;
        let snap_reentry = std::mem::take(&mut self.snap_next_render);
        let animate = self.on_home && window_active && !cx.reduce_motion() && !snap_reentry;
        let now_ms = self.now_ms();

        self.download_flow
            .set_target(&down_rate, down_raw.map(|v| v as f64), now_ms, animate);
        self.upload_flow
            .set_target(&up_rate, up_raw.map(|v| v as f64), now_ms, animate);
        self.latency_flow
            .set_target(&latency_value, latency_mag, now_ms, animate);
        self.connections_flow.set_target(
            &connections_value,
            conn_raw.map(|v| v as f64),
            now_ms,
            animate,
        );

        let pause_motion = !animate;
        let any_animating = self.download_flow.sample(now_ms, pause_motion)
            | self.upload_flow.sample(now_ms, pause_motion)
            | self.latency_flow.sample(now_ms, pause_motion)
            | self.connections_flow.sample(now_ms, pause_motion);
        if any_animating {
            #[cfg(test)]
            {
                self.frames_requested += 1;
            }
            window.request_animation_frame();
        }

        let hairline = cx
            .theme()
            .border
            .opacity(if cx.theme().is_dark() { 0.85 } else { 0.9 });
        let chart_1 = cx.theme().chart_1;
        let chart_2 = cx.theme().chart_2;
        let mono_font = cx.theme().mono_font_family.clone();

        let dl_slot = KubaiIconSlot::Toolbar(ToolbarIconSlot::HomeKpiDownload);
        let dl_icon = kubai_line_icon(
            self.kubai_icons.clone(),
            dl_slot,
            KubaiLineIcon::ArrowDown,
            px(13.),
            chart_1,
        )
        .stroke_width(1.5)
        .into_any_element();
        let download_cell = kpi_cell(
            "home-kpi-download",
            Some(dl_icon),
            tr(lang, "home.tile.download"),
            &down_rate,
            render_number_flow(
                &self.download_flow,
                mono_font.clone(),
                px(28.),
                px(36.),
                chart_1,
                window,
            ),
            down_sub,
            cx,
        )
        .on_hover(cx.listener(move |this, hovered, window, cx| {
            let active = window.is_window_active();
            this.kubai_icons.update(cx, |icons, cx| {
                icons.set_hovered(dl_slot, KubaiLineIcon::ArrowDown, *hovered, active, cx);
            });
            cx.notify();
        }));
        let ul_slot = KubaiIconSlot::Toolbar(ToolbarIconSlot::HomeKpiUpload);
        let ul_icon = kubai_line_icon(
            self.kubai_icons.clone(),
            ul_slot,
            KubaiLineIcon::ArrowUp,
            px(13.),
            chart_2,
        )
        .stroke_width(1.5)
        .into_any_element();
        let upload_cell = kpi_cell(
            "home-kpi-upload",
            Some(ul_icon),
            tr(lang, "home.tile.upload"),
            &up_rate,
            render_number_flow(
                &self.upload_flow,
                mono_font.clone(),
                px(28.),
                px(36.),
                chart_2,
                window,
            ),
            up_sub,
            cx,
        )
        .on_hover(cx.listener(move |this, hovered, window, cx| {
            let active = window.is_window_active();
            this.kubai_icons.update(cx, |icons, cx| {
                icons.set_hovered(ul_slot, KubaiLineIcon::ArrowUp, *hovered, active, cx);
            });
            cx.notify();
        }));
        let latency_cell = kpi_cell(
            "home-kpi-latency",
            None,
            tr(lang, "home.primary_latency"),
            &latency_value,
            render_number_flow(
                &self.latency_flow,
                mono_font.clone(),
                px(28.),
                px(36.),
                latency_color,
                window,
            ),
            latency_sub,
            cx,
        );

        let view_for_click = self.view.clone();
        let connections_tooltip = tr(lang, "connections.title");
        let connections_cell = kpi_cell(
            "home-kpi-connections",
            None,
            tr(lang, "home.active_connections"),
            &connections_value,
            render_number_flow(
                &self.connections_flow,
                mono_font,
                px(28.),
                px(36.),
                cx.theme().foreground,
                window,
            ),
            memory_sub,
            cx,
        )
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(connections_tooltip)
        .hover(|style| style.bg(cx.theme().list_hover))
        .tooltip(move |window, cx| Tooltip::new(connections_tooltip).build(window, cx))
        .on_click(move |_, _, cx| {
            if let Some(view) = view_for_click.upgrade() {
                view.update(cx, |main, cx| main.navigate(Page::Connections, cx));
            }
        });

        if self.compact {
            v_flex()
                .debug_selector(|| "home-kpi-strip".into())
                .w_full()
                .child(
                    h_flex()
                        .w_full()
                        .items_stretch()
                        .child(
                            download_cell
                                .border_r_1()
                                .border_color(hairline)
                                .test_support(),
                        )
                        .child(upload_cell.test_support()),
                )
                .child(
                    h_flex()
                        .w_full()
                        .items_stretch()
                        .border_t_1()
                        .border_color(hairline)
                        .child(
                            latency_cell
                                .border_r_1()
                                .border_color(hairline)
                                .test_support(),
                        )
                        .child(connections_cell.test_support()),
                )
                .into_any_element()
        } else {
            h_flex()
                .debug_selector(|| "home-kpi-strip".into())
                .w_full()
                .items_stretch()
                .child(
                    download_cell
                        .border_r_1()
                        .border_color(hairline)
                        .test_support(),
                )
                .child(
                    upload_cell
                        .border_r_1()
                        .border_color(hairline)
                        .test_support(),
                )
                .child(
                    latency_cell
                        .border_r_1()
                        .border_color(hairline)
                        .test_support(),
                )
                .child(connections_cell.test_support())
                .into_any_element()
        }
    }
}

fn kpi_cell(
    id: &'static str,
    icon: Option<AnyElement>,
    label: &'static str,
    value_text: &str,
    value_element: AnyElement,
    subtitle: String,
    cx: &App,
) -> Stateful<Div> {
    let tooltip_subtitle = subtitle.clone();
    let aria_text = format!("{label}: {value_text} ({subtitle})");
    v_flex()
        .id(id)
        .debug_selector(move || id.into())
        .aria_label(aria_text)
        .flex_1()
        .min_w_0()
        .min_h(px(metrics::OVERVIEW_KPI_MIN_HEIGHT))
        .justify_center()
        .px(px(20.))
        .py(px(20.))
        .gap(px(6.))
        .child(
            h_flex()
                .h(px(16.))
                .gap_1()
                .items_center()
                .text_size(px(11.))
                .font_medium()
                .text_color(cx.theme().muted_foreground)
                .when_some(icon, |row, element| row.child(element))
                .child(label),
        )
        .child(value_element)
        .child(
            div()
                .id((id, 1usize))
                .text_size(px(11.))
                .line_height(px(16.))
                .font_features(appearance::tabular_nums())
                .text_color(cx.theme().muted_foreground)
                .truncate()
                .child(subtitle)
                .tooltip(move |window, cx| {
                    Tooltip::new(tooltip_subtitle.clone()).build(window, cx)
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::{HISTORY_SAMPLES, Telemetry};
    use crate::domain::{ConnectionSnapshot, RealtimeEvent, TrafficEvent};
    use gpui_kit::{AppContext as _, TestAppContext};

    #[gpui_kit::test]
    fn chart_summary_describes_actual_samples_in_both_languages(cx: &mut TestAppContext) {
        use crate::i18n::{Lang, tr};
        let telemetry = cx.new(|_| Telemetry::new());
        for lang in [Lang::En, Lang::ZhCn] {
            telemetry.update(cx, |t, cx| {
                t.language = lang;
                t.history.clear();
                let axis = super::chart::Axis::new(4096);
                assert_eq!(t.chart_summary(&axis), tr(lang, "home.chart_empty"));
                t.apply(
                    &[RealtimeEvent::Traffic(TrafficEvent { down: 1024, up: 0 })],
                    cx,
                );
                let single = t.chart_summary(&axis);
                assert!(single.contains("1.0 KB/s"));
                assert!(single.contains("0 B/s"));
                t.apply(
                    &[
                        RealtimeEvent::Traffic(TrafficEvent { down: 4096, up: 0 }),
                        RealtimeEvent::Traffic(TrafficEvent {
                            down: 1024,
                            up: 2048,
                        }),
                    ],
                    cx,
                );
                let summary = t.chart_summary(&axis);
                assert!(summary.contains("4.0 KB/s"));
                assert!(summary.contains("2.0 KB/s"));
                assert!(summary.contains(if lang == Lang::En {
                    "at sample 2"
                } else {
                    "第 2 个采样"
                }));
                assert!(summary.contains(if lang == Lang::En {
                    "upload is dashed"
                } else {
                    "上传为虚线"
                }));
            });
        }
    }

    #[gpui_kit::test]
    fn chart_exposes_its_summary_as_an_image_name(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|window, cx| {
            let telemetry = cx.new(|_| Telemetry::new());
            gpui_kit::component::Root::new(telemetry, window, cx)
        });
        cx.run_until_parked();
        cx.update(|window, _| {
            let snapshots = gpui_kit::base::test_support::snapshots(window);
            let chart = snapshots
                .iter()
                .find(|s| {
                    s.path()
                        .contains(&gpui_kit::ElementId::from("traffic-chart"))
                })
                .unwrap();
            assert_eq!(chart.role(), Some(gpui_kit::Role::Image));
            assert_eq!(
                chart.label(),
                Some(crate::i18n::tr(crate::i18n::Lang::En, "home.chart_empty"))
            );
        });
    }

    #[gpui_kit::test]
    fn long_running_traffic_keeps_only_recent_samples(cx: &mut TestAppContext) {
        let telemetry = cx.new(|_| Telemetry::new());
        telemetry.update(cx, |telemetry, cx| {
            for up in 0..10_000 {
                telemetry.apply(&[RealtimeEvent::Traffic(TrafficEvent { up, down: 0 })], cx);
            }
            assert_eq!(telemetry.history.len(), HISTORY_SAMPLES);
            assert_eq!(telemetry.history.front().unwrap().up, 9_960);
            assert_eq!(telemetry.history.back().unwrap().up, 9_999);
        });
    }

    #[gpui_kit::test]
    fn traffic_totals_update_while_connection_count_stays_the_same(cx: &mut TestAppContext) {
        use std::{cell::Cell, rc::Rc};

        let telemetry = cx.new(|_| Telemetry::new());
        let notifications = Rc::new(Cell::new(0));
        let observed = notifications.clone();
        let _subscription =
            cx.update(|cx| cx.observe(&telemetry, move |_, _| observed.set(observed.get() + 1)));
        for (index, (download_total, upload_total)) in [(1_024, 512), (8_192, 2_048), (0, 0)]
            .into_iter()
            .enumerate()
        {
            telemetry.update(cx, |telemetry, cx| {
                telemetry.apply(
                    &[RealtimeEvent::Connections(ConnectionSnapshot {
                        connection_count: 2,
                        connections: Vec::new(),
                        download_total,
                        upload_total,
                    })],
                    cx,
                );
                assert_eq!(telemetry.connections, Some(2));
                assert_eq!(telemetry.totals, Some((download_total, upload_total)));
            });
            cx.run_until_parked();
            assert_eq!(notifications.get(), index + 1);
        }
        telemetry.update(cx, |telemetry, cx| {
            telemetry.apply(
                &[RealtimeEvent::Connections(ConnectionSnapshot {
                    connection_count: 2,
                    connections: Vec::new(),
                    download_total: 0,
                    upload_total: 0,
                })],
                cx,
            );
        });
        cx.run_until_parked();
        assert_eq!(notifications.get(), 3, "unchanged counters need no redraw");
    }

    #[test]
    fn primary_latency_marks_tailnet_only_tailscale_as_non_timeout() {
        use super::{PrimaryLatencyState, resolve_primary_latency};
        use crate::domain::{
            CoreNetworkSettings, ProxyDetails, ProxyGroup, ProxySnapshot, RunMode, TAILSCALE_PROXY,
            TailscaleSettings,
        };
        use crate::ui::{CoreStatus, UiState};
        use std::sync::Arc;

        let mut no_exit = CoreNetworkSettings::default();
        *no_exit.tailscale = TailscaleSettings::from_inputs("verge", "", "").unwrap();
        let mut snapshot = ProxySnapshot {
            groups: vec![ProxyGroup {
                name: "GLOBAL".into(),
                kind: "Selector".into(),
                selected: Some(TAILSCALE_PROXY.into()),
                members: vec![TAILSCALE_PROXY.into()],
            }],
            ..Default::default()
        };
        snapshot.proxies.insert(
            TAILSCALE_PROXY.into(),
            ProxyDetails {
                kind: "Tailscale".into(),
                delay: Some(0),
                tailscale_exit_node: Some(false),
                ..Default::default()
            },
        );
        let mut state = UiState::default();
        state.core_status = CoreStatus::Running;
        state.mode = Some(RunMode::Global);
        state.core_network_settings = Some(no_exit);
        state.proxies = Arc::new(snapshot);
        assert_eq!(
            resolve_primary_latency(&state),
            PrimaryLatencyState::TailnetOnly {
                node_name: TAILSCALE_PROXY.into(),
            }
        );
    }
}
