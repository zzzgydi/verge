//! Bounded realtime telemetry entities updated without directly notifying `MainView`.
pub(crate) mod chart;
use super::number_flow::{NumberFlowState, render_number_flow};
use crate::appearance::metrics;
use crate::cell_bridge;
use crate::ui::{CoreStatus, Page, UiState};
use crate::view::MainView;
use crate::{
    domain::{MemoryEvent, ProxySnapshot, RealtimeEvent, RunMode, TrafficEvent},
    format,
    i18n::{self, Lang, tr},
};
use cell_ui::palette as c;
use cell_ui::prelude::*;
use cell_ui::theme::is_dark;
use cell_ui::tokens::{icon as I, space};
use cell_ui::{BadgeVariant, Icon, style};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::collections::VecDeque;
use std::rc::Rc;
#[cfg(test)]
use std::time::Duration;
#[cfg(not(test))]
use std::time::Instant;

const HISTORY_SAMPLES: usize = 40;
const HISTORY_BUFFER_CAP: usize = HISTORY_SAMPLES + 1;
const SAMPLE_INTERVAL_MS: f64 = 1_000.0;
const SAMPLE_STALE_TIMEOUT_MS: f64 = 1_500.0;
#[cfg(test)]
const FRAME_INTERVAL_MS: u64 = 50;
const SCALE_UP_DAMPING_LAMBDA: f64 = 10.0;
const SCALE_DOWN_DAMPING_LAMBDA: f64 = 5.0;
const SCALE_SETTLE_REL_EPS: f64 = 0.005;
const PHASE_CARRY_DECAY_MS: f64 = 160.0;
const RIPPLE_PERIOD_SECS: f32 = 1.85;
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
            match cell_bridge::delay_badge_variant(*delay_ms) {
                BadgeVariant::Danger => ink(c::DESTRUCTIVE, cx),
                BadgeVariant::Success => ink(c::SUCCESS, cx),
                BadgeVariant::Warning => ink(c::WARNING, cx),
                _ => cx.theme().primary,
            },
        ),
        PrimaryLatencyState::Timeout { node_name } => (
            tr(lang, "proxies.timeout").into(),
            node_name.clone(),
            ink(c::DESTRUCTIVE, cx),
        ),
        PrimaryLatencyState::Untested { node_name } => (
            "—".into(),
            format!("{} · {node_name}", tr(lang, "home.nodes_untested")),
            ink(c::MUTED_FOREGROUND, cx),
        ),
        PrimaryLatencyState::TailnetOnly { node_name } => (
            "—".into(),
            format!(
                "{} · {node_name}",
                tr(lang, "proxies.tailscale_tailnet_only")
            ),
            ink(c::MUTED_FOREGROUND, cx),
        ),
        PrimaryLatencyState::Direct => (
            tr(lang, "home.mode.direct").into(),
            tr(lang, "home.direct_bypass").into(),
            ink(c::INFO, cx),
        ),
        PrimaryLatencyState::Offline => (
            "—".into(),
            tr(lang, "home.core.offline").into(),
            ink(c::MUTED_FOREGROUND, cx),
        ),
        PrimaryLatencyState::Unavailable => ("—".into(), "—".into(), ink(c::MUTED_FOREGROUND, cx)),
    }
}

pub struct Telemetry {
    history: VecDeque<TrafficEvent>,
    session_peak_up: u64,
    session_peak_down: u64,
    memory: Option<MemoryEvent>,
    connections: Option<usize>,
    totals: Option<(u64, u64)>,
    traffic_revision: u64,
    seed_revision: u64,
    live_traffic_revision: u64,
    last_traffic_was_seed: bool,
    kpi_revision: u64,
    reconnecting: bool,
    language: Lang,
}

impl Telemetry {
    pub fn new() -> Self {
        Self {
            history: VecDeque::with_capacity(HISTORY_BUFFER_CAP),
            session_peak_up: 0,
            session_peak_down: 0,
            memory: None,
            connections: None,
            totals: None,
            traffic_revision: 0,
            seed_revision: 0,
            live_traffic_revision: 0,
            last_traffic_was_seed: false,
            kpi_revision: 0,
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

    pub fn language(&self) -> Lang {
        self.language
    }

    pub fn seed_initial(
        &mut self,
        history: &[TrafficEvent],
        peak_up: u64,
        peak_down: u64,
        total_up: u64,
        total_down: u64,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        if peak_up > self.session_peak_up {
            self.session_peak_up = peak_up;
            changed = true;
        }
        if peak_down > self.session_peak_down {
            self.session_peak_down = peak_down;
            changed = true;
        }
        if (total_up > 0 || total_down > 0) && self.totals.is_none() {
            self.totals = Some((total_down, total_up));
            changed = true;
        }
        if !history.is_empty() {
            self.history.clear();
            if history.len() >= HISTORY_BUFFER_CAP {
                let start = history.len() - HISTORY_BUFFER_CAP;
                self.history.extend(history[start..].iter().cloned());
            } else {
                let pad = HISTORY_BUFFER_CAP - history.len();
                for _ in 0..pad {
                    self.history.push_back(TrafficEvent { up: 0, down: 0 });
                }
                self.history.extend(history.iter().cloned());
            }
            for sample in history {
                self.session_peak_up = self.session_peak_up.max(sample.up);
                self.session_peak_down = self.session_peak_down.max(sample.down);
            }
            self.reconnecting = false;
            self.traffic_revision = self.traffic_revision.wrapping_add(1);
            self.seed_revision = self.seed_revision.wrapping_add(1);
            self.last_traffic_was_seed = true;
            changed = true;
        }
        if changed {
            self.kpi_revision = self.kpi_revision.wrapping_add(1);
            cx.notify();
        }
    }

    pub fn apply(&mut self, events: &[RealtimeEvent], cx: &mut Context<Self>) {
        let mut changed = false;
        for event in events {
            match event {
                RealtimeEvent::Traffic(traffic) => {
                    if self.history.len() == HISTORY_BUFFER_CAP {
                        self.history.pop_front();
                    }
                    self.history.push_back(traffic.clone());
                    self.session_peak_up = self.session_peak_up.max(traffic.up);
                    self.session_peak_down = self.session_peak_down.max(traffic.down);
                    self.traffic_revision = self.traffic_revision.wrapping_add(1);
                    self.live_traffic_revision = self.live_traffic_revision.wrapping_add(1);
                    self.last_traffic_was_seed = false;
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
            self.kpi_revision = self.kpi_revision.wrapping_add(1);
            cx.notify();
        }
    }

    pub fn traffic_revision(&self) -> u64 {
        self.traffic_revision
    }

    fn seed_revision(&self) -> u64 {
        self.seed_revision
    }

    fn live_traffic_revision(&self) -> u64 {
        self.live_traffic_revision
    }

    fn last_traffic_was_seed(&self) -> bool {
        self.last_traffic_was_seed
    }

    pub fn kpi_revision(&self) -> u64 {
        self.kpi_revision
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
        let window_max = self.history.iter().map(|sample| sample.down).max();
        match window_max {
            Some(max) => Some(max.max(self.session_peak_down)),
            None if self.session_peak_down > 0 => Some(self.session_peak_down),
            None => None,
        }
    }

    pub fn upload_peak(&self) -> Option<u64> {
        let window_max = self.history.iter().map(|sample| sample.up).max();
        match window_max {
            Some(max) => Some(max.max(self.session_peak_up)),
            None if self.session_peak_up > 0 => Some(self.session_peak_up),
            None => None,
        }
    }

    pub(crate) fn recent_samples(&self, max_len: usize) -> Vec<(u64, u64)> {
        let len = self.history.len();
        let start = len.saturating_sub(max_len);
        self.history
            .iter()
            .skip(start)
            .map(|sample| (sample.up, sample.down))
            .collect()
    }

    fn visible_peak(&self) -> u64 {
        self.history
            .iter()
            .map(|sample| sample.up.max(sample.down))
            .max()
            .unwrap_or(0)
    }

    fn has_nonzero_waveform(&self) -> bool {
        self.history
            .iter()
            .any(|sample| sample.up > 0 || sample.down > 0)
    }

    #[cfg(test)]
    pub(crate) fn history_len(&self) -> usize {
        self.history.len()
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
        for upload in [true, false] {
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

struct TrafficCurves {
    revision: u64,
    series: [Vec<[f64; 4]>; 2],
}

/// 独立的 Home 流量曲线渲染与 120Hz 原生 ProMotion VSync 平滑左滑 + 头部星辉涟漪实体。
/// 生产态直接绑定 GPUI `window.request_animation_frame()`（macOS CVDisplayLink 120Hz 锁帧），
/// 零 50ms 定时器抖动；只通知本视图重绘，绝不唤醒 `Telemetry`、`TelemetryKpiStrip` 或 `SidebarTrafficStrip`。
pub struct TrafficChartView {
    telemetry: Entity<Telemetry>,
    curves: Option<Rc<TrafficCurves>>,
    cached_tick_key: Option<(u64, &'static str)>,
    cached_tick_width: Pixels,
    last_seed_revision: u64,
    last_live_traffic_revision: u64,
    last_language: Lang,
    last_reconnecting: bool,
    on_home: bool,
    last_sample_at_ms: Option<f64>,
    last_frame_at_ms: Option<f64>,
    sample_interval_ema_ms: f64,
    phase_carry: f32,
    displayed_maximum: Option<f64>,
    #[cfg(test)]
    scroll_timer: Option<Task<()>>,
    _telemetry_subscription: Subscription,
    #[cfg(not(test))]
    epoch: Instant,
    #[cfg(test)]
    test_time_ms: f64,
    #[cfg(test)]
    scroll_frames_scheduled: usize,
}

impl TrafficChartView {
    pub fn new(telemetry: Entity<Telemetry>, cx: &mut Context<Self>) -> Self {
        let (
            initial_seed_revision,
            initial_live_revision,
            initial_language,
            initial_reconnecting,
            initial_displayed_maximum,
        ) = {
            let snapshot = telemetry.read(cx);
            let displayed = (!snapshot.history.is_empty())
                .then(|| chart::Axis::new(snapshot.visible_peak()).maximum);
            (
                snapshot.seed_revision(),
                snapshot.live_traffic_revision(),
                snapshot.language(),
                snapshot.is_reconnecting(),
                displayed,
            )
        };
        let subscription = cx.observe(&telemetry, |this, telemetry, cx| {
            let snapshot = telemetry.read(cx);
            let seed_revision = snapshot.seed_revision();
            let live_revision = snapshot.live_traffic_revision();
            let language = snapshot.language();
            let reconnecting = snapshot.is_reconnecting();
            let last_was_seed = snapshot.last_traffic_was_seed();
            let peak = snapshot.visible_peak();
            let now_ms = this.now_ms();
            let mut changed = false;
            if seed_revision != this.last_seed_revision {
                this.last_seed_revision = seed_revision;
                this.displayed_maximum = Some(chart::Axis::new(peak).maximum);
                this.last_sample_at_ms = None;
                this.last_frame_at_ms = Some(now_ms);
                this.sample_interval_ema_ms = SAMPLE_INTERVAL_MS;
                this.phase_carry = 0.0;
                #[cfg(test)]
                {
                    this.scroll_timer = None;
                }
                changed = true;
            }
            if live_revision != this.last_live_traffic_revision {
                this.last_live_traffic_revision = live_revision;
                if !last_was_seed {
                    #[cfg(not(test))]
                    if let Some(prev_at) = this.last_sample_at_ms {
                        let actual_dt = (now_ms - prev_at).max(0.0);
                        if actual_dt < SAMPLE_STALE_TIMEOUT_MS {
                            let prev_p = this.raw_scroll_progress(prev_at, now_ms);
                            this.phase_carry = (prev_p - 1.0).clamp(-0.35, 0.0);
                            if (700.0..=1_400.0).contains(&actual_dt) {
                                this.sample_interval_ema_ms =
                                    this.sample_interval_ema_ms * 0.8 + actual_dt * 0.2;
                            }
                        } else {
                            this.phase_carry = 0.0;
                            this.sample_interval_ema_ms = SAMPLE_INTERVAL_MS;
                        }
                    }
                    this.last_sample_at_ms = Some(now_ms);
                }
                #[cfg(test)]
                {
                    this.scroll_timer = None;
                }
                changed = true;
            }
            if reconnecting != this.last_reconnecting {
                this.last_reconnecting = reconnecting;
                #[cfg(test)]
                if reconnecting {
                    this.scroll_timer = None;
                }
                changed = true;
            }
            if language != this.last_language {
                this.last_language = language;
                changed = true;
            }
            if changed {
                cx.notify();
            }
        });
        Self {
            telemetry,
            curves: None,
            cached_tick_key: None,
            cached_tick_width: px(28.),
            last_seed_revision: initial_seed_revision,
            last_live_traffic_revision: initial_live_revision,
            last_language: initial_language,
            last_reconnecting: initial_reconnecting,
            on_home: true,
            last_sample_at_ms: None,
            last_frame_at_ms: None,
            sample_interval_ema_ms: SAMPLE_INTERVAL_MS,
            phase_carry: 0.0,
            displayed_maximum: initial_displayed_maximum,
            #[cfg(test)]
            scroll_timer: None,
            _telemetry_subscription: subscription,
            #[cfg(not(test))]
            epoch: Instant::now(),
            #[cfg(test)]
            test_time_ms: 0.0,
            #[cfg(test)]
            scroll_frames_scheduled: 0,
        }
    }

    fn now_ms(&self) -> f64 {
        #[cfg(test)]
        {
            self.test_time_ms
        }
        #[cfg(not(test))]
        {
            self.epoch.elapsed().as_secs_f64() * 1000.0
        }
    }

    pub fn set_on_home(&mut self, on_home: bool, cx: &mut Context<Self>) {
        if self.on_home == on_home {
            return;
        }
        self.on_home = on_home;
        if !on_home {
            #[cfg(test)]
            {
                self.scroll_timer = None;
            }
        } else {
            cx.notify();
        }
    }

    #[cfg(not(test))]
    fn raw_scroll_progress(&self, last_at: f64, now_ms: f64) -> f32 {
        let elapsed = (now_ms - last_at).max(0.0);
        let interval = self.sample_interval_ema_ms.max(250.0);
        let linear = (elapsed / interval).clamp(0.0, 1.0) as f32;
        let carry = if self.phase_carry.abs() > 0.0005 {
            self.phase_carry * (-elapsed / PHASE_CARRY_DECAY_MS).exp() as f32
        } else {
            0.0
        };
        (linear + carry).clamp(-0.35, 1.0)
    }

    fn curves_for(&mut self, telemetry: &Telemetry) -> Rc<TrafficCurves> {
        let revision = telemetry.traffic_revision();
        if let Some(curves) = &self.curves
            && curves.revision == revision
        {
            return Rc::clone(curves);
        }
        let series = [false, true].map(|upload| {
            let values: Vec<_> = telemetry
                .history
                .iter()
                .map(|sample| (if upload { sample.up } else { sample.down }) as f64)
                .collect();
            chart::segments(&values)
        });
        let curves = Rc::new(TrafficCurves { revision, series });
        self.curves = Some(Rc::clone(&curves));
        curves
    }

    fn scroll_progress_at(&self, telemetry: &Telemetry, now_ms: f64, reduce_motion: bool) -> f32 {
        if reduce_motion
            || telemetry.reconnecting
            || telemetry.history.len() < 2
            || !telemetry.has_nonzero_waveform()
        {
            return 1.0;
        }
        match self.last_sample_at_ms {
            Some(last_at) => {
                #[cfg(not(test))]
                {
                    self.raw_scroll_progress(last_at, now_ms)
                }
                #[cfg(test)]
                {
                    ((now_ms - last_at).max(0.0) / SAMPLE_INTERVAL_MS).clamp(0.0, 1.0) as f32
                }
            }
            None => 1.0,
        }
    }

    fn sample_displayed_maximum(
        &mut self,
        target_maximum: f64,
        now_ms: f64,
        reduce_motion: bool,
    ) -> f64 {
        let dt_ms = self
            .last_frame_at_ms
            .map(|prev| (now_ms - prev).max(0.0))
            .unwrap_or(0.0);
        self.last_frame_at_ms = Some(now_ms);
        if reduce_motion {
            self.displayed_maximum = Some(target_maximum);
            return target_maximum;
        }
        let Some(current) = self.displayed_maximum else {
            self.displayed_maximum = Some(target_maximum);
            return target_maximum;
        };
        let eps = target_maximum.max(1.0) * SCALE_SETTLE_REL_EPS;
        if (current - target_maximum).abs() <= eps {
            self.displayed_maximum = Some(target_maximum);
            return target_maximum;
        }
        if dt_ms <= 0.0 {
            return current;
        }
        let lambda = if target_maximum > current {
            SCALE_UP_DAMPING_LAMBDA
        } else {
            SCALE_DOWN_DAMPING_LAMBDA
        };
        let alpha = 1.0 - (-lambda * (dt_ms / 1000.0)).exp();
        let next = current + (target_maximum - current) * alpha;
        let settled = if (next - target_maximum).abs() <= eps {
            target_maximum
        } else {
            next
        };
        self.displayed_maximum = Some(settled);
        settled
    }

    fn should_continue_scrolling(
        &self,
        telemetry: &Telemetry,
        now_ms: f64,
        target_maximum: f64,
        displayed_maximum: f64,
        reduce_motion: bool,
    ) -> bool {
        if !self.on_home || reduce_motion || telemetry.reconnecting || telemetry.history.len() < 2 {
            return false;
        }
        let Some(last_at) = self.last_sample_at_ms else {
            return false;
        };
        let elapsed = (now_ms - last_at).max(0.0);
        if elapsed >= SAMPLE_STALE_TIMEOUT_MS {
            return false;
        }
        let eps = target_maximum.max(1.0) * SCALE_SETTLE_REL_EPS;
        let scale_moving = (displayed_maximum - target_maximum).abs() > eps;
        #[cfg(not(test))]
        let wave_moving = telemetry.has_nonzero_waveform() && elapsed < SAMPLE_STALE_TIMEOUT_MS;
        #[cfg(test)]
        let wave_moving = telemetry.has_nonzero_waveform() && elapsed < SAMPLE_INTERVAL_MS;
        wave_moving || scale_moving
    }

    #[cfg(test)]
    fn arm_scroll_timer(&mut self, cx: &mut Context<Self>) {
        if self.scroll_timer.is_some() {
            return;
        }
        self.scroll_frames_scheduled += 1;
        let timer = cx
            .background_executor()
            .timer(Duration::from_millis(FRAME_INTERVAL_MS));
        self.scroll_timer = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |chart, cx| {
                chart.scroll_timer = None;
                chart.test_time_ms += FRAME_INTERVAL_MS as f64;
                if chart.on_home
                    && !cx.reduce_motion()
                    && !chart.telemetry.read(cx).is_reconnecting()
                {
                    cx.notify();
                }
            });
        }));
    }

    #[cfg(test)]
    pub(crate) fn advance_test_clock_ms(&mut self, delta_ms: f64) {
        self.test_time_ms += delta_ms;
    }

    #[cfg(test)]
    pub(crate) fn has_pending_scroll_timer(&self) -> bool {
        self.scroll_timer.is_some()
    }

    #[cfg(test)]
    pub(crate) fn scroll_frames_scheduled(&self) -> usize {
        self.scroll_frames_scheduled
    }

    #[cfg(test)]
    pub(crate) fn current_scroll_progress(&self, reduce_motion: bool, cx: &App) -> f32 {
        let telemetry = self.telemetry.read(cx);
        self.scroll_progress_at(telemetry, self.now_ms(), reduce_motion)
    }

    #[cfg(test)]
    pub(crate) fn displayed_maximum(&self) -> Option<f64> {
        self.displayed_maximum
    }
}

impl Render for TrafficChartView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let reduce_motion = cx.reduce_motion();
        let now_ms = self.now_ms();
        let (lang, axis, curves, summary, is_empty, scroll_progress) = {
            let telemetry = self.telemetry.read(cx);
            let axis = chart::Axis::new(telemetry.visible_peak());
            let scroll_progress = self.scroll_progress_at(telemetry, now_ms, reduce_motion);
            let summary = telemetry.chart_summary(&axis);
            (
                telemetry.language,
                axis,
                self.curves_for(telemetry),
                summary,
                telemetry.history.is_empty(),
                scroll_progress,
            )
        };
        let mut displayed_maximum =
            self.sample_displayed_maximum(axis.maximum, now_ms, reduce_motion);
        let continue_scrolling = {
            let telemetry = self.telemetry.read(cx);
            self.should_continue_scrolling(
                telemetry,
                now_ms,
                axis.maximum,
                displayed_maximum,
                reduce_motion,
            )
        };
        if continue_scrolling {
            #[cfg(not(test))]
            {
                // Native macOS ProMotion 120Hz CVDisplayLink VSync — zero timer jitter,
                // wakes only this TrafficChartView entity.
                window.request_animation_frame();
            }
            #[cfg(test)]
            {
                self.arm_scroll_timer(cx);
            }
        } else {
            #[cfg(test)]
            {
                self.scroll_timer = None;
            }
            if self
                .last_sample_at_ms
                .is_some_and(|at| (now_ms - at).max(0.0) >= SAMPLE_STALE_TIMEOUT_MS)
            {
                self.displayed_maximum = Some(axis.maximum);
                displayed_maximum = axis.maximum;
            }
        }
        let ticks = [1., 0.5, 0.].map(|fraction| axis.label(fraction));
        let tick_key = (axis.maximum.to_bits(), axis.unit);
        let tick_width = if self.cached_tick_key == Some(tick_key) {
            self.cached_tick_width
        } else {
            let measured = ticks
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
                            .shape_line(
                                SharedString::from(label.to_owned()),
                                px(style::LABEL.size),
                                &[run],
                                None,
                            )
                            .width()
                            .ceil()
                            + px(2.),
                    )
                });
            self.cached_tick_key = Some(tick_key);
            self.cached_tick_width = measured;
            measured
        };
        let maximum = displayed_maximum;
        // Verge palette: Primary Violet for download (series[0]), restrained slate blue for upload (series[1]).
        let colors = [cx.theme().primary, ink(c::INFO, cx)];
        let dark = is_dark(cx);
        let grid_color = ink_alpha(c::HAIRLINE, if dark { 0.85 } else { 0.95 }, cx);
        let dot_ring_bg = ink(c::CARD, cx);
        let beacon_time_s = (now_ms / 1000.0) as f32;
        let beacon_live = continue_scrolling && !reduce_motion;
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
                if curves.series[0].is_empty() {
                    return;
                }
                let curve_mask = Bounds::new(
                    point(bounds.left(), bounds.top() - px(4.)),
                    size(bounds.size.width, bounds.size.height + px(8.)),
                );
                window.with_content_mask(Some(ContentMask { bounds: curve_mask }), |window| {
                    // Paint translucent gradient fills before strokes so neither series obscures the other.
                    for (controls, color) in curves.series.iter().zip(colors) {
                        let mut area = PathBuilder::fill();
                        chart::curve_scrolled(
                            &mut area,
                            controls,
                            bounds,
                            maximum,
                            HISTORY_SAMPLES,
                            scroll_progress,
                            true,
                        );
                        if let Ok(path) = area.build() {
                            let fill = linear_gradient(
                                180.,
                                linear_color_stop(
                                    color.opacity(if dark { 0.24 } else { 0.14 }),
                                    0.,
                                ),
                                linear_color_stop(color.opacity(0.0), 1.),
                            );
                            window.paint_path(path, fill);
                        }
                    }
                    // Subtle GPU bloom under-stroke on primary Download curve for optical depth.
                    let mut glow = chart::series_glow_stroke();
                    chart::curve_scrolled(
                        &mut glow,
                        &curves.series[0],
                        bounds,
                        maximum,
                        HISTORY_SAMPLES,
                        scroll_progress,
                        false,
                    );
                    if let Ok(path) = glow.build() {
                        window.paint_path(
                            path,
                            colors[0].opacity(if dark { 0.18 } else { 0.11 }),
                        );
                    }
                    for (index, (controls, color)) in curves.series.iter().zip(colors).enumerate() {
                        let mut line = chart::series_stroke(index == 1);
                        chart::curve_scrolled(
                            &mut line,
                            controls,
                            bounds,
                            maximum,
                            HISTORY_SAMPLES,
                            scroll_progress,
                            false,
                        );
                        if let Ok(path) = line.build() {
                            window.paint_path(path, color);
                        }
                    }
                });
                // Paint 120Hz sonar ripples + analytical Metal SDF shimmer beacons unclipped
                // inside the right breathing zone (Upload first, primary Download on top).
                for index in [1usize, 0usize] {
                    let controls = &curves.series[index];
                    let color = colors[index];
                    if let Some((end, norm)) = chart::last_point_with_energy(
                        controls,
                        bounds,
                        maximum,
                        HISTORY_SAMPLES,
                        scroll_progress,
                    ) {
                        let energy = norm.sqrt().clamp(0.18, 1.0);
                        let phase_offset = if index == 0 { 0.0 } else { 0.34 };
                        paint_live_beacon(
                            window,
                            end,
                            color,
                            dot_ring_bg,
                            beacon_time_s,
                            phase_offset,
                            energy,
                            dark,
                            beacon_live,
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
            .px_n(space::_20)
            .py_n(space::_12)
            .gap_n(space::_6)
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .type_style(style::LABEL)
                    .muted_fg(cx)
                    .child(
                        div()
                            .id("traffic-scale")
                            .debug_selector(|| "home-traffic-unit".into())
                            .w(tick_width)
                            .flex_shrink_0()
                            .text_right()
                            .whitespace_nowrap()
                            .type_style(style::LABEL.tabular())
                            .child(axis.unit)
                            .tooltip(tip(tr(lang, "home.chart_scale"))),
                    )
                    .child(h_flex().gap_3().children([true, false].map(|upload| {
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
                    .aria_label(summary)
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
                            .type_style(style::LABEL.tabular().in_line(12.))
                            .text_right()
                            .muted_fg(cx)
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
                            .when(is_empty, |this| {
                                this.child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .type_style(style::BASE)
                                        .muted_fg(cx)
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
                    .type_style(style::LABEL)
                    .muted_fg(cx)
                    .child(tr(lang, "home.recent"))
                    .child(tr(lang, "home.now")),
            )
    }
}

/// 120Hz GPU-accelerated chart head beacon: dual staggered expanding sonar ripples,
/// analytical Metal SDF Gaussian shimmer glow (`paint_drop_shadows`), breathing bezel
/// core dot, and twinkling specular center highlight.
#[allow(clippy::too_many_arguments)]
fn paint_live_beacon(
    window: &mut Window,
    center: Point<Pixels>,
    color: Hsla,
    dot_ring_bg: Hsla,
    time_s: f32,
    phase_offset: f32,
    energy: f32,
    dark: bool,
    live: bool,
) {
    if !live {
        let halo = Bounds::new(center - point(px(6.), px(6.)), size(px(12.), px(12.)));
        window.paint_quad(gpui_kit::fill(halo, color.opacity(0.20)).corner_radii(px(6.)));
        let dot = Bounds::new(center - point(px(3.5), px(3.5)), size(px(7.), px(7.)));
        window.paint_quad(
            gpui_kit::fill(dot, color)
                .corner_radii(px(3.5))
                .border_widths(px(1.25))
                .border_color(dot_ring_bg),
        );
        return;
    }

    // 1. Dual staggered expanding sonar ripples (crisp antialiased Metal SDF rings).
    let max_r = 12.5 + 4.5 * energy;
    for wave in 0..2 {
        let p = ((time_s / RIPPLE_PERIOD_SECS) + phase_offset + wave as f32 * 0.5).fract();
        let inv = 1.0 - p;
        let ease = 1.0 - inv * inv * inv;
        let fade = inv * inv;
        let r = 3.4 + (max_r - 3.4) * ease;
        let intensity = 0.68 + 0.32 * energy;
        let ring_alpha = fade * (if dark { 0.64 } else { 0.50 }) * intensity;
        let mist_alpha = fade * (if dark { 0.14 } else { 0.08 }) * intensity;
        let stroke_w = 1.45 - 0.8 * ease;
        let ring_bounds = Bounds::new(
            center - point(px(r), px(r)),
            size(px(r * 2.0), px(r * 2.0)),
        );
        window.paint_quad(
            gpui_kit::fill(ring_bounds, color.opacity(mist_alpha))
                .corner_radii(px(r))
                .border_widths(px(stroke_w))
                .border_color(color.opacity(ring_alpha)),
        );
    }

    // 2. Dual-harmonic breathing + shimmering analytical Metal SDF Gaussian bloom.
    let tau = std::f32::consts::TAU;
    let breath = 0.5 + 0.5 * (time_s * tau * 1.15 + phase_offset * 4.0).sin();
    let twinkle = (0.5 + 0.5 * (time_s * tau * 2.45 + phase_offset * 7.0).sin()).powi(2);

    let glow_r = 3.5 + 0.55 * breath;
    let glow_bounds = Bounds::new(
        center - point(px(glow_r), px(glow_r)),
        size(px(glow_r * 2.0), px(glow_r * 2.0)),
    );
    let shadows = [
        BoxShadow {
            color: color.opacity((if dark { 0.42 } else { 0.28 }) + 0.22 * breath),
            offset: point(px(0.), px(0.)),
            blur_radius: px(5.5 + 3.5 * breath + 1.5 * energy),
            spread_radius: px(0.8 + 1.1 * breath),
            inset: false,
        },
        BoxShadow {
            color: color.opacity((if dark { 0.58 } else { 0.42 }) + 0.34 * twinkle),
            offset: point(px(0.), px(0.)),
            blur_radius: px(2.0 + 1.6 * twinkle),
            spread_radius: px(0.35 + 0.45 * twinkle),
            inset: false,
        },
    ];
    window.paint_drop_shadows(glow_bounds, Corners::all(px(glow_r)), &shadows);

    // 3. Breathing bezel core dot + twinkling specular star-pin center.
    let core_r = 3.45 + 0.45 * breath + 0.22 * twinkle;
    let core_bounds = Bounds::new(
        center - point(px(core_r), px(core_r)),
        size(px(core_r * 2.0), px(core_r * 2.0)),
    );
    window.paint_quad(
        gpui_kit::fill(core_bounds, color)
            .corner_radii(px(core_r))
            .border_widths(px(1.35))
            .border_color(dot_ring_bg),
    );
    let glint_r = 1.1 + 0.45 * twinkle;
    let glint_bounds = Bounds::new(
        center - point(px(glint_r), px(glint_r)),
        size(px(glint_r * 2.0), px(glint_r * 2.0)),
    );
    window.paint_quad(
        gpui_kit::fill(
            glint_bounds,
            gpui_kit::white().opacity(0.38 + 0.54 * twinkle),
        )
        .corner_radii(px(glint_r)),
    );
}

pub struct TelemetryKpiStrip {
    telemetry: Entity<Telemetry>,
    last_kpi_revision: u64,
    view: WeakEntity<MainView>,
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
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_kpi_revision = telemetry.read(cx).kpi_revision();
        let subscription = cx.observe(&telemetry, |this, telemetry, cx| {
            let revision = telemetry.read(cx).kpi_revision();
            if revision == this.last_kpi_revision {
                return;
            }
            this.last_kpi_revision = revision;
            if !this.on_home {
                this.snap_all();
                return;
            }
            cx.notify();
        });
        Self {
            telemetry,
            last_kpi_revision: initial_kpi_revision,
            view,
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

        let hairline = ink(c::HAIRLINE, cx);
        let download_color = cx.theme().primary;
        let upload_color = ink(c::INFO, cx);
        let mono_font = SharedString::new_static(cell_ui::typeface::MONO);

        let dl_icon = Icon::ArrowDown
            .el(I::XS, download_color)
            .into_any_element();
        let download_cell = kpi_cell(
            "home-kpi-download",
            Some(dl_icon),
            tr(lang, "home.tile.download"),
            &down_rate,
            render_number_flow(
                &self.download_flow,
                mono_font.clone(),
                px(style::PAGE.size),
                px(style::PAGE.line),
                download_color,
                window,
            ),
            down_sub,
            cx,
        );
        let ul_icon = Icon::ArrowUp.el(I::XS, upload_color).into_any_element();
        let upload_cell = kpi_cell(
            "home-kpi-upload",
            Some(ul_icon),
            tr(lang, "home.tile.upload"),
            &up_rate,
            render_number_flow(
                &self.upload_flow,
                mono_font.clone(),
                px(style::PAGE.size),
                px(style::PAGE.line),
                upload_color,
                window,
            ),
            up_sub,
            cx,
        );
        let latency_cell = kpi_cell(
            "home-kpi-latency",
            None,
            tr(lang, "home.primary_latency"),
            &latency_value,
            render_number_flow(
                &self.latency_flow,
                mono_font.clone(),
                px(style::PAGE.size),
                px(style::PAGE.line),
                latency_color,
                window,
            ),
            latency_sub,
            cx,
        );

        let view_for_click = self.view.clone();
        let connections_tooltip = tr(lang, "connections.title");
        let hover_bg = ink(c::ACCENT, cx);
        let connections_cell = kpi_cell(
            "home-kpi-connections",
            None,
            tr(lang, "home.active_connections"),
            &connections_value,
            render_number_flow(
                &self.connections_flow,
                mono_font,
                px(style::PAGE.size),
                px(style::PAGE.line),
                ink(c::FOREGROUND, cx),
                window,
            ),
            memory_sub,
            cx,
        )
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(connections_tooltip)
        .hover(move |style| style.bg(hover_bg))
        .tooltip(tip(connections_tooltip))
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
                            upload_cell
                                .border_r_1()
                                .border_color(hairline)
                                .test_support(),
                        )
                        .child(download_cell.test_support()),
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
                    upload_cell
                        .border_r_1()
                        .border_color(hairline)
                        .test_support(),
                )
                .child(
                    download_cell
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
    let muted_fg = ink(c::MUTED_FOREGROUND, cx);
    v_flex()
        .id(id)
        .debug_selector(move || id.into())
        .aria_label(aria_text)
        .flex_1()
        .min_w_0()
        .min_h(px(metrics::OVERVIEW_KPI_MIN_HEIGHT))
        .justify_center()
        .px_n(space::_20)
        .py_n(space::_20)
        .gap_n(space::_6)
        .child(
            h_flex()
                .h(px(16.))
                .min_w_0()
                .gap_n(space::_4)
                .items_center()
                .when_some(icon, |row, element| row.child(element))
                .child(
                    cell_bridge::fade_text(label, style::CAPTION, false, muted_fg, cx).flex_1(),
                ),
        )
        .child(value_element)
        .child(
            cell_bridge::fade_text(subtitle, style::CAPTION.tabular(), false, muted_fg, cx)
                .id((id, 1usize))
                .w_full()
                .tooltip(tip(tooltip_subtitle.clone())),
        )
}

#[cfg(test)]
mod tests {
    use super::{HISTORY_BUFFER_CAP, Telemetry};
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
                    "Upload is dashed"
                } else {
                    "上传为虚线"
                }));
            });
        }
    }

    #[gpui_kit::test]
    fn chart_reuses_controls_until_live_or_seeded_history_changes(cx: &mut TestAppContext) {
        use super::chart::{SEGMENT_BUILDS, last_point_scrolled};
        use gpui_kit::{Bounds, point, px, size};

        cx.update(gpui_kit::init);
        let telemetry = cx.new(|_| Telemetry::new());
        let seed = |t: &mut Telemetry, cx: &mut gpui_kit::Context<Telemetry>| {
            t.seed_initial(&[TrafficEvent { down: 40, up: 60 }], 0, 0, 0, 0, cx);
        };
        telemetry.update(cx, seed);
        let chart = cx.new(|cx| super::TrafficChartView::new(telemetry.clone(), cx));
        let view = chart.clone();
        let (_, cx) =
            cx.add_window_view(move |window, cx| gpui_kit::component::Root::new(view, window, cx));
        cx.run_until_parked();
        let initial = SEGMENT_BUILDS.get();
        telemetry.update(cx, |t, cx| t.set_language(crate::i18n::Lang::ZhCn, cx));
        cx.run_until_parked();
        assert_eq!(SEGMENT_BUILDS.get(), initial, "unchanged traffic revision");

        telemetry.update(cx, |t, cx| {
            t.apply(
                &[RealtimeEvent::Traffic(TrafficEvent { down: 80, up: 20 })],
                cx,
            );
        });
        cx.run_until_parked();
        assert_eq!(SEGMENT_BUILDS.get(), initial + 2, "one build per series");
        cx.update(|_, cx| {
            let curves = chart.read(cx).curves.as_ref().unwrap();
            let bounds = Bounds::new(point(px(0.), px(0.)), size(px(390.), px(100.)));
            for (controls, heights) in curves.series.iter().zip([[60., 40., 20.], [40., 55., 80.]])
            {
                for (progress, y) in [0., 0.5, 1.].into_iter().zip(heights) {
                    let end = last_point_scrolled(controls, bounds, 100., 40, progress).unwrap();
                    assert_eq!(end.x, bounds.right());
                    assert!((f32::from(end.y) - y).abs() < 1e-4);
                }
            }
        });
        telemetry.update(cx, seed);
        cx.run_until_parked();
        assert_eq!(SEGMENT_BUILDS.get(), initial + 4, "reseed both series");
    }

    #[gpui_kit::test]
    fn chart_exposes_its_summary_as_an_image_name(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|window, cx| {
            let telemetry = cx.new(|_| Telemetry::new());
            let chart = cx.new(|cx| super::TrafficChartView::new(telemetry, cx));
            gpui_kit::component::Root::new(chart, window, cx)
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
            assert_eq!(telemetry.history.len(), HISTORY_BUFFER_CAP);
            assert_eq!(telemetry.history.front().unwrap().up, 9_959);
            assert_eq!(telemetry.history.back().unwrap().up, 9_999);
        });
    }

    #[gpui_kit::test]
    fn seed_initial_pads_short_history_and_truncates_long_history(cx: &mut TestAppContext) {
        let telemetry = cx.new(|_| Telemetry::new());
        let chart = cx.new(|cx| super::TrafficChartView::new(telemetry.clone(), cx));
        telemetry.update(cx, |t, cx| {
            let short = vec![
                TrafficEvent { up: 100, down: 200 },
                TrafficEvent { up: 300, down: 400 },
            ];
            t.seed_initial(&short, 500, 800, 10_000, 20_000, cx);
            assert_eq!(t.history_len(), HISTORY_BUFFER_CAP);
            assert_eq!(t.history.front(), Some(&TrafficEvent { up: 0, down: 0 }));
            assert_eq!(t.latest_upload(), Some(300));
            assert_eq!(t.latest_download(), Some(400));
            assert_eq!(t.upload_peak(), Some(500));
            assert_eq!(t.download_peak(), Some(800));
            assert_eq!(t.totals(), Some((20_000, 10_000)));
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(chart.read(cx).current_scroll_progress(false, cx), 1.0);
        });
        telemetry.update(cx, |t, cx| {
            let long: Vec<TrafficEvent> = (0..60)
                .map(|i| TrafficEvent {
                    up: i * 10,
                    down: i * 20,
                })
                .collect();
            t.seed_initial(&long, 999, 1_999, 0, 0, cx);
            assert_eq!(t.history_len(), HISTORY_BUFFER_CAP);
            assert_eq!(t.history.front().unwrap().up, 190);
            assert_eq!(t.history.back().unwrap().up, 590);
            assert_eq!(t.upload_peak(), Some(999));
            assert_eq!(t.download_peak(), Some(1_999));
        });
    }

    #[gpui_kit::test]
    fn scroll_progress_is_linear_and_damps_scale_smoothly(cx: &mut TestAppContext) {
        let telemetry = cx.new(|_| Telemetry::new());
        let chart = cx.new(|cx| super::TrafficChartView::new(telemetry.clone(), cx));
        telemetry.update(cx, |t, cx| {
            t.apply(
                &[RealtimeEvent::Traffic(TrafficEvent {
                    up: 1_000,
                    down: 2_000,
                })],
                cx,
            );
        });
        cx.run_until_parked();
        chart.update(cx, |c, _| c.advance_test_clock_ms(1_000.0));
        telemetry.update(cx, |t, cx| {
            t.apply(
                &[RealtimeEvent::Traffic(TrafficEvent {
                    up: 10_000,
                    down: 50_000,
                })],
                cx,
            );
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert!((chart.read(cx).current_scroll_progress(false, cx) - 0.0).abs() < 1e-6);
        });
        chart.update(cx, |c, _| c.advance_test_clock_ms(250.0));
        cx.update(|cx| {
            assert!((chart.read(cx).current_scroll_progress(false, cx) - 0.25).abs() < 1e-6);
        });
        chart.update(cx, |c, _| c.advance_test_clock_ms(250.0));
        cx.update(|cx| {
            assert!((chart.read(cx).current_scroll_progress(false, cx) - 0.5).abs() < 1e-6);
            assert_eq!(chart.read(cx).current_scroll_progress(true, cx), 1.0);
        });
        chart.update(cx, |c, _| c.advance_test_clock_ms(600.0));
        cx.update(|cx| {
            assert!((chart.read(cx).current_scroll_progress(false, cx) - 1.0).abs() < 1e-6);
        });
        chart.update(cx, |c, _| {
            let first = c.sample_displayed_maximum(10_000.0, 2_000.0, false);
            assert_eq!(first, 10_000.0);
            let mid = c.sample_displayed_maximum(100_000.0, 2_050.0, false);
            assert!(mid > 10_000.0 && mid < 100_000.0);
            let snapped = c.sample_displayed_maximum(100_000.0, 2_100.0, true);
            assert_eq!(snapped, 100_000.0);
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
