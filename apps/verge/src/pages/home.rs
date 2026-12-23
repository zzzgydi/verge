pub(crate) mod nodes;
pub mod number_flow;
pub mod optimization;
pub mod pipeline_beam;
pub mod telemetry;

use super::components::{PageHeader, full_bleed_topbar, status_pill, tag_pill};
use crate::appearance::{self, metrics};
use crate::domain::{ProfileSource, ProxyGroup, RunMode};
use crate::optimization::Severity;
use crate::pages::settings::SettingsCategory;
use crate::ui::{CoreStatus, Page, UiAction};
use crate::{
    i18n::{Lang, tr},
    view::MainView,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, Size as ComponentSize,
    StyledExt as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    notification::Notification,
    scroll::ScrollableElement as _,
    spinner::Spinner,
    switch::Switch,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;
#[cfg(not(test))]
use std::time::Instant;

const HOVER_CLOSE_DELAY: Duration = Duration::from_millis(180);
const POPOVER_ENTER_DURATION_MS: f64 = 180.0;
const POPOVER_EXIT_DURATION_MS: f64 = 130.0;
const POPOVER_ENTER_OFFSET_PX: f32 = 12.0;
const POPOVER_EXIT_OFFSET_PX: f32 = 10.0;
const PILLAR_HIGHLIGHT_ENTER_MS: f64 = 160.0;
const PILLAR_HIGHLIGHT_EXIT_MS: f64 = 130.0;

fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

fn ease_out_quad(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomePopoverKind {
    Latency,
    Optimization,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PopoverFrame {
    pub(super) mounted: bool,
    pub(super) opacity: f32,
    pub(super) slide_x_px: f32,
}

#[derive(Clone, Copy, Debug)]
struct PopoverTransition {
    opacity: f32,
    slide_x_px: f32,
    from_opacity: f32,
    from_slide_x_px: f32,
    target_open: bool,
    started_at_ms: f64,
    duration_ms: f64,
    animating: bool,
}

impl Default for PopoverTransition {
    fn default() -> Self {
        Self {
            opacity: 0.0,
            slide_x_px: POPOVER_ENTER_OFFSET_PX,
            from_opacity: 0.0,
            from_slide_x_px: POPOVER_ENTER_OFFSET_PX,
            target_open: false,
            started_at_ms: 0.0,
            duration_ms: 0.0,
            animating: false,
        }
    }
}

impl PopoverTransition {
    fn is_mounted(&self) -> bool {
        self.target_open || self.opacity > 0.001
    }

    fn frame(&self) -> PopoverFrame {
        PopoverFrame {
            mounted: self.is_mounted(),
            opacity: self.opacity.clamp(0.0, 1.0),
            slide_x_px: self.slide_x_px,
        }
    }

    fn set_target(&mut self, open: bool, now_ms: f64, reduce_motion: bool) -> bool {
        self.sample(now_ms, reduce_motion);
        if reduce_motion {
            let next_opacity = if open { 1.0 } else { 0.0 };
            let next_slide = if open { 0.0 } else { POPOVER_ENTER_OFFSET_PX };
            let changed = self.target_open != open
                || (self.opacity - next_opacity).abs() > 0.0001
                || (self.slide_x_px - next_slide).abs() > 0.0001
                || self.animating;
            self.target_open = open;
            self.opacity = next_opacity;
            self.slide_x_px = next_slide;
            self.from_opacity = next_opacity;
            self.from_slide_x_px = next_slide;
            self.duration_ms = 0.0;
            self.animating = false;
            return changed;
        }
        if self.target_open == open {
            return false;
        }
        self.target_open = open;
        if open {
            if self.opacity <= 0.001 {
                self.opacity = 0.0;
                self.slide_x_px = POPOVER_ENTER_OFFSET_PX;
                self.from_opacity = 0.0;
                self.from_slide_x_px = POPOVER_ENTER_OFFSET_PX;
                self.duration_ms = POPOVER_ENTER_DURATION_MS;
            } else {
                self.from_opacity = self.opacity;
                self.from_slide_x_px = self.slide_x_px;
                let remaining = (1.0 - self.opacity).clamp(0.0, 1.0) as f64;
                self.duration_ms = (POPOVER_ENTER_DURATION_MS * remaining).max(16.0);
            }
            self.started_at_ms = now_ms;
            self.animating = true;
        } else if self.opacity <= 0.001 {
            self.opacity = 0.0;
            self.slide_x_px = POPOVER_ENTER_OFFSET_PX;
            self.from_opacity = 0.0;
            self.from_slide_x_px = POPOVER_ENTER_OFFSET_PX;
            self.duration_ms = 0.0;
            self.animating = false;
        } else {
            self.from_opacity = self.opacity;
            self.from_slide_x_px = self.slide_x_px;
            let remaining = self.opacity.clamp(0.0, 1.0) as f64;
            self.duration_ms = (POPOVER_EXIT_DURATION_MS * remaining).max(16.0);
            self.started_at_ms = now_ms;
            self.animating = true;
        }
        true
    }

    fn sample(&mut self, now_ms: f64, reduce_motion: bool) -> bool {
        if reduce_motion {
            self.opacity = if self.target_open { 1.0 } else { 0.0 };
            self.slide_x_px = if self.target_open {
                0.0
            } else {
                POPOVER_ENTER_OFFSET_PX
            };
            self.animating = false;
            return false;
        }
        if !self.animating {
            return false;
        }
        let elapsed = (now_ms - self.started_at_ms).max(0.0);
        let t = if self.duration_ms <= 0.0 {
            1.0
        } else {
            (elapsed / self.duration_ms).clamp(0.0, 1.0) as f32
        };
        if t >= 1.0 {
            self.opacity = if self.target_open { 1.0 } else { 0.0 };
            self.slide_x_px = if self.target_open {
                0.0
            } else {
                POPOVER_EXIT_OFFSET_PX
            };
            self.animating = false;
            return false;
        }
        let eased = if self.target_open {
            ease_out_cubic(t)
        } else {
            ease_out_quad(t)
        };
        let target_opacity = if self.target_open { 1.0 } else { 0.0 };
        let target_slide_x = if self.target_open {
            0.0
        } else {
            POPOVER_EXIT_OFFSET_PX
        };
        self.opacity = self.from_opacity + (target_opacity - self.from_opacity) * eased;
        self.slide_x_px = self.from_slide_x_px + (target_slide_x - self.from_slide_x_px) * eased;
        true
    }

    fn snap_closed(&mut self) -> bool {
        let had = self.target_open || self.opacity > 0.001 || self.animating;
        *self = Self::default();
        had
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct ScalarTransition {
    value: f32,
    from: f32,
    target: f32,
    started_at_ms: f64,
    duration_ms: f64,
    animating: bool,
}

impl ScalarTransition {
    fn set_target(&mut self, active: bool, now_ms: f64, reduce_motion: bool) -> bool {
        self.sample(now_ms, reduce_motion);
        let next_target = if active { 1.0 } else { 0.0 };
        if reduce_motion {
            let changed = (self.value - next_target).abs() > 0.0001
                || (self.target - next_target).abs() > 0.0001
                || self.animating;
            self.value = next_target;
            self.from = next_target;
            self.target = next_target;
            self.duration_ms = 0.0;
            self.animating = false;
            return changed;
        }
        if (self.target - next_target).abs() <= 0.0001 {
            return false;
        }
        self.target = next_target;
        self.from = self.value;
        let delta = (next_target - self.value).abs();
        if delta <= 0.0001 {
            self.value = next_target;
            self.duration_ms = 0.0;
            self.animating = false;
            return false;
        }
        let base_ms = if active {
            PILLAR_HIGHLIGHT_ENTER_MS
        } else {
            PILLAR_HIGHLIGHT_EXIT_MS
        };
        self.duration_ms = (base_ms * delta as f64).max(16.0);
        self.started_at_ms = now_ms;
        self.animating = true;
        true
    }

    fn sample(&mut self, now_ms: f64, reduce_motion: bool) -> bool {
        if reduce_motion {
            self.value = self.target;
            self.animating = false;
            return false;
        }
        if !self.animating {
            return false;
        }
        let elapsed = (now_ms - self.started_at_ms).max(0.0);
        let t = if self.duration_ms <= 0.0 {
            1.0
        } else {
            (elapsed / self.duration_ms).clamp(0.0, 1.0) as f32
        };
        if t >= 1.0 {
            self.value = self.target;
            self.animating = false;
            return false;
        }
        let eased = if self.target > self.from {
            ease_out_cubic(t)
        } else {
            ease_out_quad(t)
        };
        self.value = self.from + (self.target - self.from) * eased;
        true
    }

    fn snap_closed(&mut self) -> bool {
        let had = self.value > 0.001 || self.target > 0.001 || self.animating;
        *self = Self::default();
        had
    }
}

pub struct HomeOverlayState {
    #[cfg(not(test))]
    epoch: Instant,
    active: Option<HomePopoverKind>,
    pinned: Option<HomePopoverKind>,
    trigger_hovered: Option<HomePopoverKind>,
    popover_hovered: Option<HomePopoverKind>,
    close_task: Option<Task<()>>,
    latency_trigger_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    optimization_trigger_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    latency_popover: PopoverTransition,
    optimization_popover: PopoverTransition,
    pillar_highlight: ScalarTransition,
    #[cfg(test)]
    test_time_offset_ms: f64,
    #[cfg(test)]
    frames_requested: usize,
}

impl Default for HomeOverlayState {
    fn default() -> Self {
        Self {
            #[cfg(not(test))]
            epoch: Instant::now(),
            active: None,
            pinned: None,
            trigger_hovered: None,
            popover_hovered: None,
            close_task: None,
            latency_trigger_bounds: Rc::new(Cell::new(None)),
            optimization_trigger_bounds: Rc::new(Cell::new(None)),
            latency_popover: PopoverTransition::default(),
            optimization_popover: PopoverTransition::default(),
            pillar_highlight: ScalarTransition::default(),
            #[cfg(test)]
            test_time_offset_ms: 0.0,
            #[cfg(test)]
            frames_requested: 0,
        }
    }
}

impl HomeOverlayState {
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

    pub fn active(&self) -> Option<HomePopoverKind> {
        self.active.or(self.pinned)
    }

    pub fn is_pinned(&self, kind: HomePopoverKind) -> bool {
        self.pinned == Some(kind)
    }

    pub fn is_hovered(&self, kind: HomePopoverKind) -> bool {
        self.trigger_hovered == Some(kind) || self.popover_hovered == Some(kind)
    }

    pub(super) fn allows_popover_hover(&self, kind: HomePopoverKind) -> bool {
        self.active().is_none_or(|active| active == kind)
    }

    pub(super) fn popover_priority(&self, kind: HomePopoverKind) -> usize {
        if self.active() == Some(kind) {
            gpui_kit::base::POPUP_PRIORITY
        } else {
            gpui_kit::base::POPUP_PRIORITY.saturating_sub(1)
        }
    }

    pub(super) fn popover_frame(&self, kind: HomePopoverKind) -> PopoverFrame {
        match kind {
            HomePopoverKind::Latency => self.latency_popover.frame(),
            HomePopoverKind::Optimization => self.optimization_popover.frame(),
        }
    }

    pub(super) fn pillar_highlight(&self) -> f32 {
        self.pillar_highlight.value.clamp(0.0, 1.0)
    }

    pub(super) fn trigger_bounds(&self, kind: HomePopoverKind) -> Rc<Cell<Option<Bounds<Pixels>>>> {
        match kind {
            HomePopoverKind::Latency => self.latency_trigger_bounds.clone(),
            HomePopoverKind::Optimization => self.optimization_trigger_bounds.clone(),
        }
    }

    fn sync_targets_at(&mut self, now_ms: f64, reduce_motion: bool) -> bool {
        let active = self.active();
        let latency_open = active == Some(HomePopoverKind::Latency);
        let optimization_open = active == Some(HomePopoverKind::Optimization);
        let pillar_active = latency_open
            || self.is_pinned(HomePopoverKind::Latency)
            || self.is_hovered(HomePopoverKind::Latency);
        let c1 = self
            .latency_popover
            .set_target(latency_open, now_ms, reduce_motion);
        let c2 = self
            .optimization_popover
            .set_target(optimization_open, now_ms, reduce_motion);
        let c3 = self
            .pillar_highlight
            .set_target(pillar_active, now_ms, reduce_motion);
        c1 || c2 || c3
    }

    fn sync_targets(&mut self, reduce_motion: bool) -> bool {
        let now_ms = self.now_ms();
        self.sync_targets_at(now_ms, reduce_motion)
    }

    pub fn begin_frame(&mut self, window: &Window, cx: &App) {
        let now_ms = self.now_ms();
        let reduce_motion = cx.reduce_motion();
        self.sync_targets_at(now_ms, reduce_motion);
        let a1 = self.latency_popover.sample(now_ms, reduce_motion);
        let a2 = self.optimization_popover.sample(now_ms, reduce_motion);
        let a3 = self.pillar_highlight.sample(now_ms, reduce_motion);
        if a1 || a2 || a3 {
            #[cfg(test)]
            {
                self.frames_requested += 1;
            }
            window.request_animation_frame();
        }
    }

    pub fn dismiss_all(&mut self) -> bool {
        let had_state = self.active.is_some()
            || self.pinned.is_some()
            || self.trigger_hovered.is_some()
            || self.popover_hovered.is_some()
            || self.close_task.is_some();
        self.active = None;
        self.pinned = None;
        self.trigger_hovered = None;
        self.popover_hovered = None;
        self.close_task = None;
        let m1 = self.latency_popover.snap_closed();
        let m2 = self.optimization_popover.snap_closed();
        let m3 = self.pillar_highlight.snap_closed();
        had_state || m1 || m2 || m3
    }

    pub fn close_animated(&mut self, cx: &mut Context<MainView>) -> bool {
        let had_state = self.active.is_some()
            || self.pinned.is_some()
            || self.trigger_hovered.is_some()
            || self.popover_hovered.is_some()
            || self.close_task.is_some();
        self.active = None;
        self.pinned = None;
        self.trigger_hovered = None;
        self.popover_hovered = None;
        self.close_task = None;
        let motion_changed = self.sync_targets(cx.reduce_motion());
        had_state || motion_changed
    }

    pub fn set_trigger_hovered(
        &mut self,
        kind: HomePopoverKind,
        hovered: bool,
        cx: &mut Context<MainView>,
    ) {
        if hovered {
            let changed = self.trigger_hovered != Some(kind) || self.active != Some(kind);
            self.trigger_hovered = Some(kind);
            if self.popover_hovered != Some(kind) {
                self.popover_hovered = None;
            }
            self.active = Some(kind);
            self.close_task = None;
            let motion_changed = self.sync_targets(cx.reduce_motion());
            if changed || motion_changed {
                cx.notify();
            }
        } else {
            if self.trigger_hovered == Some(kind) {
                self.trigger_hovered = None;
            }
            if self.active == Some(kind)
                && self.popover_hovered != Some(kind)
                && self.pinned != Some(kind)
            {
                self.schedule_close(kind, cx);
            }
            self.sync_targets(cx.reduce_motion());
            cx.notify();
        }
    }

    pub fn set_popover_hovered(
        &mut self,
        kind: HomePopoverKind,
        hovered: bool,
        cx: &mut Context<MainView>,
    ) {
        if !self.allows_popover_hover(kind) {
            if !hovered && self.popover_hovered == Some(kind) {
                self.popover_hovered = None;
            }
            return;
        }
        if hovered {
            let changed = self.popover_hovered != Some(kind) || self.active != Some(kind);
            self.popover_hovered = Some(kind);
            self.active = Some(kind);
            self.close_task = None;
            let motion_changed = self.sync_targets(cx.reduce_motion());
            if changed || motion_changed {
                cx.notify();
            }
        } else {
            if self.popover_hovered == Some(kind) {
                self.popover_hovered = None;
            }
            if self.active == Some(kind)
                && self.trigger_hovered != Some(kind)
                && self.pinned != Some(kind)
            {
                self.schedule_close(kind, cx);
            }
            self.sync_targets(cx.reduce_motion());
            cx.notify();
        }
    }

    pub fn toggle_pin(&mut self, kind: HomePopoverKind, cx: &mut Context<MainView>) {
        self.close_task = None;
        if self.pinned == Some(kind) {
            self.pinned = None;
            self.active = None;
        } else {
            self.pinned = Some(kind);
            self.active = Some(kind);
        }
        self.sync_targets(cx.reduce_motion());
        cx.notify();
    }

    fn schedule_close(&mut self, kind: HomePopoverKind, cx: &mut Context<MainView>) {
        self.close_task = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(HOVER_CLOSE_DELAY).await;
            let _ = view.update(cx, |this, cx| {
                this.home_overlay.close_task = None;
                if this.home_overlay.trigger_hovered != Some(kind)
                    && this.home_overlay.popover_hovered != Some(kind)
                    && this.home_overlay.pinned != Some(kind)
                    && this.home_overlay.active == Some(kind)
                {
                    this.home_overlay.active = this.home_overlay.pinned;
                    this.home_overlay.sync_targets(cx.reduce_motion());
                    cx.notify();
                }
            });
        }));
    }

    #[cfg(test)]
    pub(crate) fn has_pending_timer(&self) -> bool {
        self.close_task.is_some()
    }

    #[cfg(test)]
    pub(crate) fn advance_test_clock_ms(&mut self, delta_ms: f64) {
        self.test_time_offset_ms += delta_ms;
    }

    #[cfg(test)]
    pub(crate) fn is_animating(&self) -> bool {
        self.latency_popover.animating
            || self.optimization_popover.animating
            || self.pillar_highlight.animating
    }

    #[cfg(test)]
    pub(crate) fn frames_requested(&self) -> usize {
        self.frames_requested
    }

    #[cfg(test)]
    pub(crate) fn popover_progress(&self, kind: HomePopoverKind) -> (f32, f32) {
        let frame = self.popover_frame(kind);
        (frame.opacity, frame.slide_x_px)
    }

    #[cfg(test)]
    pub(crate) fn pillar_highlight_progress(&self) -> f32 {
        self.pillar_highlight()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum BatchTestState {
    Disabled { reason: &'static str },
    Idle,
    RunningCancellable { done: usize, total: usize },
    RunningFinishing { done: usize, total: usize },
}

fn batch_test_state(view: &MainView, total_nodes: usize, cx: &App) -> BatchTestState {
    if view.state.connection_notice.is_some() {
        return BatchTestState::Disabled {
            reason: "connection.action_unavailable",
        };
    }
    if view.state.core_status == CoreStatus::Offline {
        return BatchTestState::Disabled {
            reason: "home.test_all_offline",
        };
    }
    let proxy_page = view.proxy_page.read(cx);
    if let Some((done, total)) = proxy_page.batch_progress() {
        if proxy_page.queued_test_count() > 0 {
            return BatchTestState::RunningCancellable { done, total };
        }
        return BatchTestState::RunningFinishing { done, total };
    }
    if total_nodes == 0 {
        return BatchTestState::Disabled {
            reason: "home.test_all_empty",
        };
    }
    BatchTestState::Idle
}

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
    let lang = view.lang();
    let dark = cx.theme().is_dark();
    let sidebar_width = if view.sidebar_collapsed() {
        metrics::SIDEBAR_COLLAPSED_WIDTH
    } else {
        metrics::SIDEBAR_EXPANDED_WIDTH
    };
    let chrome_inset = metrics::WINDOW_INSET + 2.;
    let content_width = f32::from(window.bounds().size.width) - sidebar_width - chrome_inset;
    let compact = content_width < metrics::OVERVIEW_COMPACT_BREAKPOINT;
    let hairline = cx.theme().border.opacity(if dark { 0.85 } else { 0.9 });

    let primary_latency = telemetry::resolve_primary_latency(&view.state);
    view.telemetry_kpi.update(cx, |kpi, cx| {
        kpi.sync(lang, primary_latency, compact, true, cx);
    });
    view.pipeline_beam.update(cx, |beam, cx| {
        beam.sync(
            pipeline_beam::PipelineBeamState {
                on_home: true,
                window_active: window.is_window_active(),
                system_proxy_enabled: view.state.system_proxy_enabled(),
                core_running: view.state.core_status == CoreStatus::Running,
                compact,
                mode: view.state.mode,
            },
            cx,
        );
    });

    let (core_status, status_color) = match view.state.core_status {
        CoreStatus::Running => (tr(lang, "home.core.running"), cx.theme().success),
        CoreStatus::Offline => (tr(lang, "home.core.offline"), cx.theme().muted_foreground),
        CoreStatus::Unknown => (tr(lang, "common.unknown"), cx.theme().muted_foreground),
    };
    let is_offline = view.state.core_status == CoreStatus::Offline;
    let core_badge = h_flex()
        .min_w_0()
        .items_center()
        .gap_2()
        .child(
            div()
                .id("home-core-status")
                .flex_shrink_0()
                .child(status_pill(status_color, core_status, cx))
                .when(is_offline, |badge| {
                    badge.tooltip(move |window, cx| {
                        Tooltip::new(tr(lang, "home.core_offline_hint")).build(window, cx)
                    })
                }),
        )
        .when_some(view.state.mihomo_version.as_ref(), |row, version| {
            row.child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(cx.theme().mono_font_family.clone())
                    .font_features(appearance::tabular_nums())
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("Mihomo {version}")),
            )
        });

    let groups = visible_route_groups(view);
    let group_count = groups.len();

    let local_col = local_proxy_column(view, cx);
    let profile_col = profile_column(view, group_count, cx);
    let routes_col = routes_column(view, &groups, cx);

    let band_pipeline = if compact {
        v_flex()
            .debug_selector(|| "home-configuration".into())
            .w_full()
            .flex_shrink_0()
            .child(
                h_flex()
                    .w_full()
                    .items_stretch()
                    .child(local_col.border_r_1().border_color(hairline))
                    .child(routes_col),
            )
            .child(profile_col.border_t_1().border_color(hairline))
            .into_any_element()
    } else {
        div()
            .relative()
            .debug_selector(|| "home-configuration".into())
            .w_full()
            .flex_shrink_0()
            .min_h(px(metrics::OVERVIEW_PIPELINE_MIN_HEIGHT))
            .child(div().absolute().inset_0().child(view.pipeline_beam.clone()))
            .child(
                h_flex()
                    .w_full()
                    .min_h(px(metrics::OVERVIEW_PIPELINE_MIN_HEIGHT))
                    .items_stretch()
                    .child(local_col.border_r_1().border_color(hairline))
                    .child(profile_col.border_r_1().border_color(hairline))
                    .child(routes_col),
            )
            .into_any_element()
    };

    let band_kpi = div()
        .w_full()
        .flex_shrink_0()
        .border_b_1()
        .border_color(hairline)
        .child(view.telemetry_kpi.clone());

    let band_dashboard = h_flex()
        .debug_selector(|| "home-dashboard".into())
        .flex_1()
        .min_h(px(metrics::OVERVIEW_MIN_HEIGHT))
        .border_b_1()
        .border_color(hairline)
        .items_stretch()
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(view.telemetry.clone()),
        )
        .child(health_rail(view, hairline, cx));

    v_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(
            full_bleed_topbar("home-topbar", hairline).child(
                PageHeader::new(tr(lang, "home.title"))
                    .title_suffix(core_badge)
                    .child(crate::kubai_icons::attach_kubai_button_icon(
                        Button::new("home-health-check")
                            .debug_selector(|| "home-health-check".into())
                            .small()
                            .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                            .primary()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_optimization(false, window, cx);
                                let stale =
                                    this.state
                                        .optimization
                                        .report
                                        .as_ref()
                                        .is_some_and(|report| {
                                            report
                                                .findings
                                                .iter()
                                                .any(|finding| finding.code == "stale")
                                        });
                                if !this.state.optimization.busy()
                                    && !this.is_pending(&["optimization_write"])
                                    && (this.state.optimization.report.is_none() || stale)
                                {
                                    this.dispatch(
                                        UiAction::Optimization(crate::optimization::Command::Check),
                                        cx,
                                    );
                                    this.sync_form_inputs(window, cx);
                                }
                            })),
                        view.kubai_icons.clone(),
                        crate::kubai_icons::KubaiIconSlot::Toolbar(
                            crate::kubai_icons::ToolbarIconSlot::HomeDiagnostics,
                        ),
                        crate::kubai_icons::KubaiLineIcon::Sparkles,
                        px(14.),
                        Some(tr(lang, "optimization.check").into()),
                        view.state.connection_notice.is_some(),
                        false,
                    ))
                    .child(crate::kubai_icons::attach_kubai_button_icon(
                        Button::new("refresh-home")
                            .ghost()
                            .small()
                            .w(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                            .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                            .accessibility_label(tr(lang, "common.refresh"))
                            .tooltip(tr(lang, "common.refresh"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dispatch(UiAction::RefreshHome, cx)
                            })),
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
            ),
        )
        .child(
            v_flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .id("home-body")
                .debug_selector(|| "home-body".into())
                .child(
                    v_flex()
                        .debug_selector(|| "home-e2-panel".into())
                        .w_full()
                        .min_h_full()
                        .child(band_kpi)
                        .child(band_dashboard)
                        .child(band_pipeline),
                ),
        )
        .into_any_element()
}

fn visible_route_groups(view: &MainView) -> Vec<&ProxyGroup> {
    view.state
        .proxies
        .groups
        .iter()
        .filter(|group| {
            view.state.mode != Some(RunMode::Direct)
                && (view.state.mode == Some(RunMode::Global)) == (group.name == "GLOBAL")
                && !view
                    .state
                    .proxies
                    .proxies
                    .get(&group.name)
                    .is_some_and(|proxy| proxy.hidden)
        })
        .collect()
}

fn local_proxy_column(view: &MainView, cx: &mut Context<MainView>) -> Div {
    let lang = view.lang();
    let dark = cx.theme().is_dark();
    let proxy_available = view
        .state
        .runtime_settings
        .as_ref()
        .is_some_and(crate::domain::RuntimeSettings::supports_system_proxy)
        || view.state.system_proxy_enabled();
    let listen_endpoint = view.state.runtime_settings.as_ref().and_then(|settings| {
        if settings.system_proxy_endpoint.port > 0 {
            Some((
                settings.system_proxy_endpoint.host.as_str(),
                settings.system_proxy_endpoint.port,
            ))
        } else {
            settings
                .system_proxy_socks_endpoint
                .as_ref()
                .filter(|ep| ep.port > 0)
                .map(|ep| (ep.host.as_str(), ep.port))
        }
    });
    let port_display = listen_endpoint
        .map(|(host, port)| {
            let trimmed = host.trim();
            let unbracketed = trimmed
                .strip_prefix('[')
                .and_then(|value| value.strip_suffix(']'))
                .unwrap_or(trimmed);
            let display_host = if unbracketed.is_empty() || unbracketed == "0.0.0.0" {
                "127.0.0.1".to_owned()
            } else if unbracketed == "::" {
                "[::1]".to_owned()
            } else if unbracketed.contains(':') {
                format!("[{unbracketed}]")
            } else {
                unbracketed.to_owned()
            };
            format!("{display_host}:{port}")
        })
        .unwrap_or_else(|| "—".into());
    let proxy_env = view.state.runtime_settings.as_ref().and_then(|settings| {
        let http = (settings.system_proxy_endpoint.port > 0).then_some((
            settings.system_proxy_endpoint.host.as_str(),
            settings.system_proxy_endpoint.port,
        ));
        let socks = settings
            .system_proxy_socks_endpoint
            .as_ref()
            .filter(|endpoint| endpoint.port > 0)
            .map(|endpoint| (endpoint.host.as_str(), endpoint.port));
        crate::format::proxy_env_command_from_endpoints(http, socks)
    });
    let copy_env_disabled = proxy_env.is_none();
    let copy_env_tooltip = proxy_env
        .as_ref()
        .map(|command| format!("{} · {command}", tr(lang, "proxy_env.copy")))
        .unwrap_or_else(|| tr(lang, "proxy_env.unavailable").to_owned());
    let port_hint = tr(lang, "home.proxy_port_hint");
    let port_accessible = format!(
        "{} {port_display} · {port_hint}",
        tr(lang, "home.listen_port")
    );

    v_flex()
        .flex_1()
        .min_w_0()
        .px(px(20.))
        .py(px(18.))
        .justify_between()
        .gap(px(8.))
        .child(
            h_flex()
                .h(px(18.))
                .justify_between()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_size(px(11.))
                        .font_medium()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(lang, "home.local_proxy")),
                ),
        )
        .child(
            v_flex()
                .debug_selector(|| "home-controls".into())
                .min_w_0()
                .gap(px(8.))
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_sm()
                                .line_height(px(20.))
                                .font_semibold()
                                .child(tr(lang, "home.system_proxy")),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h(px(18.))
                                .flex()
                                .items_center()
                                .justify_end()
                                .when(view.state.system_proxy_switching(), |slot| {
                                    slot.child(
                                        div()
                                            .id("home-proxy-switching")
                                            .debug_selector(|| "home-proxy-switching".into())
                                            .text_xs()
                                            .truncate()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(tr(lang, "proxy.switching")),
                                    )
                                }),
                        )
                        .child(
                            div().flex_shrink_0().child(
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
                            ),
                        ),
                )
                .child(
                    h_flex()
                        .debug_selector(|| "home-proxy-endpoint-row".into())
                        .w_full()
                        .min_w_0()
                        .h(px(28.))
                        .px(px(8.))
                        .gap(px(6.))
                        .items_center()
                        .justify_between()
                        .rounded(px(6.))
                        .bg(cx.theme().muted.opacity(if dark { 0.55 } else { 0.65 }))
                        .border_1()
                        .border_color(cx.theme().border.opacity(if dark { 0.65 } else { 0.75 }))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .line_height(px(16.))
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(lang, "home.listen_port")),
                        )
                        .child(
                            h_flex()
                                .min_w_0()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    Button::new("home-proxy-port")
                                        .debug_selector(|| "home-proxy-port".into())
                                        .ghost()
                                        .xsmall()
                                        .h(px(22.))
                                        .px(px(5.))
                                        .rounded(px(4.))
                                        .cursor_pointer()
                                        .accessibility_label(port_accessible)
                                        .tooltip(port_hint)
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(cx.theme().mono_font_family.clone())
                                                .font_features(appearance::tabular_nums())
                                                .text_xs()
                                                .line_height(px(16.))
                                                .font_medium()
                                                .text_color(if listen_endpoint.is_some() {
                                                    cx.theme().foreground
                                                } else {
                                                    cx.theme().muted_foreground
                                                })
                                                .child(port_display),
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.navigate_to_settings_category(
                                                SettingsCategory::Network,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new("home-copy-proxy-env")
                                        .debug_selector(|| "home-copy-proxy-env".into())
                                        .ghost()
                                        .xsmall()
                                        .w(px(22.))
                                        .h(px(22.))
                                        .rounded(px(4.))
                                        .bg(cx.theme().group_box)
                                        .border_1()
                                        .border_color(cx.theme().border.opacity(if dark {
                                            0.75
                                        } else {
                                            0.85
                                        }))
                                        .icon(IconName::Copy)
                                        .accessibility_label(tr(lang, "proxy_env.copy"))
                                        .tooltip(copy_env_tooltip)
                                        .disabled(copy_env_disabled)
                                        .on_click(move |_, window, cx| {
                                            if let Some(command) = proxy_env.clone() {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    command,
                                                ));
                                                window.push_notification(
                                                    Notification::success(tr(
                                                        lang,
                                                        "proxy_env.copied",
                                                    )),
                                                    cx,
                                                );
                                            }
                                        }),
                                ),
                        ),
                ),
        )
        .child(network_capsules(view, cx))
}

fn network_capsules(view: &MainView, cx: &mut Context<MainView>) -> impl IntoElement {
    let lang = view.lang();
    let dark = cx.theme().is_dark();
    let network = view.state.network_settings.as_ref();
    let hint = tr(lang, "home.network_settings_hint");

    let items: [(&'static str, &'static str, Option<bool>); 3] = [
        ("home-net-tun", "TUN", network.map(|s| s.tun_enabled)),
        ("home-net-dns", "DNS", network.map(|s| s.dns_enabled)),
        ("home-net-ipv6", "IPv6", network.map(|s| s.ipv6_enabled)),
    ];

    h_flex()
        .debug_selector(|| "home-network-status".into())
        .items_center()
        .gap_1p5()
        .children(items.into_iter().map(|(id, label, active)| {
            let (dot_color, state_short, state_long) = match active {
                Some(true) => (
                    Some(cx.theme().success),
                    tr(lang, "home.pill_on"),
                    tr(lang, "home.enabled"),
                ),
                Some(false) => (
                    Some(cx.theme().muted_foreground.opacity(0.45)),
                    tr(lang, "home.pill_off"),
                    tr(lang, "home.disabled"),
                ),
                None => (None, "—", tr(lang, "common.unknown")),
            };
            let tooltip_text = format!("{label}: {state_long} · {hint}");
            let pill_bg = if active == Some(true) {
                cx.theme().success.opacity(if dark { 0.14 } else { 0.10 })
            } else {
                cx.theme().group_box
            };
            let pill_border = if active == Some(true) {
                cx.theme().success.opacity(if dark { 0.34 } else { 0.28 })
            } else {
                cx.theme().border.opacity(if dark { 0.75 } else { 0.85 })
            };

            Button::new(id)
                .debug_selector(move || id.into())
                .ghost()
                .xsmall()
                .h(px(24.))
                .px(px(8.))
                .rounded(px(5.))
                .bg(pill_bg)
                .border_1()
                .border_color(pill_border)
                .accessibility_label(tooltip_text.clone())
                .tooltip(tooltip_text)
                .child(
                    h_flex()
                        .gap(px(5.))
                        .items_center()
                        .text_size(px(11.))
                        .line_height(px(14.))
                        .when_some(dot_color, |row, color| {
                            row.child(div().size(px(5.)).flex_shrink_0().rounded_full().bg(color))
                        })
                        .child(
                            div()
                                .font_medium()
                                .text_color(if active == Some(true) {
                                    cx.theme().foreground
                                } else {
                                    cx.theme().muted_foreground
                                })
                                .child(label),
                        )
                        .child(
                            div()
                                .text_color(if active == Some(true) {
                                    cx.theme().success
                                } else {
                                    cx.theme().muted_foreground
                                })
                                .child(state_short),
                        ),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.navigate_to_settings_category(SettingsCategory::Network, cx);
                }))
        }))
}

fn profile_column(view: &MainView, group_count: usize, cx: &mut Context<MainView>) -> Div {
    let lang = view.lang();
    let profile = view
        .state
        .profiles
        .iter()
        .find(|item| Some(&item.id) == view.state.selected_profile.as_ref());
    let profile_name = profile.map_or_else(
        || tr(lang, "home.no_profile").to_owned(),
        |item| item.name.clone(),
    );
    let show_stats = profile.is_some()
        || group_count > 0
        || !view.state.rules.is_empty()
        || !view.state.providers.is_empty();

    v_flex()
        .flex_1()
        .min_w_0()
        .px(px(20.))
        .py(px(18.))
        .justify_between()
        .gap(px(10.))
        .child(
            h_flex()
                .h(px(18.))
                .justify_between()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(11.))
                        .font_medium()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(lang, "home.active_profile")),
                )
                .when_some(profile, |row, item| {
                    row.child(
                        h_flex()
                            .min_w_0()
                            .items_center()
                            .gap_1p5()
                            .child(tag_pill(
                                tr(
                                    lang,
                                    match item.source {
                                        ProfileSource::Local => "profiles.source.local",
                                        ProfileSource::Remote { .. } => "profiles.source.remote",
                                    },
                                ),
                                false,
                                cx,
                            ))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(11.))
                                    .line_height(px(16.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(crate::format::updated_at(lang, item.updated_at)),
                            ),
                    )
                }),
        )
        .child(
            v_flex()
                .min_w_0()
                .gap(px(4.))
                .child(
                    div()
                        .id("home-profile-name")
                        .debug_selector(|| "home-profile-name".into())
                        .text_size(px(15.))
                        .line_height(px(21.))
                        .font_semibold()
                        .truncate()
                        .child(profile_name.clone())
                        .tooltip(move |window, cx| {
                            Tooltip::new(profile_name.clone()).build(window, cx)
                        }),
                )
                .when(show_stats, |col| {
                    col.child(profile_resource_stats(view, group_count, cx))
                })
                .when(!show_stats, |col| {
                    col.child(
                        div()
                            .text_xs()
                            .line_height(px(16.))
                            .truncate()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr(lang, "home.profile_hint")),
                    )
                }),
        )
        .child(super::components::mode_selector_full_width(view, cx))
}

fn profile_resource_stats(
    view: &MainView,
    group_count: usize,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    let lang = view.lang();
    let item = |id: &'static str,
                label_key: &'static str,
                count: usize,
                target: Page,
                tooltip_key: &'static str,
                cx: &mut Context<MainView>| {
        let label = tr(lang, label_key);
        let tooltip = tr(lang, tooltip_key);
        let accessible = format!("{label} {count}");
        Button::new(id)
            .debug_selector(move || id.into())
            .ghost()
            .xsmall()
            .h(px(18.))
            .px(px(4.))
            .rounded(px(4.))
            .accessibility_label(accessible)
            .tooltip(tooltip)
            .child(
                h_flex()
                    .items_center()
                    .gap(px(4.))
                    .text_xs()
                    .line_height(px(16.))
                    .font_features(appearance::tabular_nums())
                    .child(div().text_color(cx.theme().muted_foreground).child(label))
                    .child(
                        div()
                            .font_semibold()
                            .text_color(cx.theme().foreground)
                            .child(count.to_string()),
                    ),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.navigate(target, cx)))
    };
    let sep = |cx: &App| {
        div()
            .text_xs()
            .line_height(px(16.))
            .text_color(cx.theme().border)
            .child("·")
    };

    h_flex()
        .debug_selector(|| "home-resource-stats".into())
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap_x(px(2.))
        .gap_y(px(2.))
        .mx(px(-4.))
        .child(item(
            "home-view-groups",
            "home.groups",
            group_count,
            Page::Proxies,
            "proxies.title",
            cx,
        ))
        .child(sep(cx))
        .child(item(
            "home-view-rules",
            "rules.title",
            view.state.rules.len(),
            Page::Rules,
            "rules.title",
            cx,
        ))
        .child(sep(cx))
        .child(item(
            "home-view-providers",
            "rules.providers",
            view.state.providers.len(),
            Page::Profiles,
            "profiles.title",
            cx,
        ))
}

fn routes_column(view: &MainView, groups: &[&ProxyGroup], cx: &mut Context<MainView>) -> Div {
    let lang = view.lang();
    let dark = cx.theme().is_dark();
    let dimmed = view.state.mode == Some(RunMode::Direct) || !view.state.system_proxy_enabled();
    let card_border = cx.theme().border.opacity(if dark { 0.75 } else { 0.85 });

    let mut rows = v_flex().min_w_0().gap(px(6.));
    if groups.is_empty() {
        rows = rows.child(
            div()
                .py_1()
                .text_xs()
                .line_height(px(18.))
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
    } else {
        for (index, group) in groups.iter().take(2).enumerate() {
            let selected = group.selected.as_deref().unwrap_or("—");
            let details = view.state.proxies.proxies.get(selected);
            let leaf = group
                .selected
                .as_deref()
                .and_then(|name| telemetry::resolve_leaf(&view.state.proxies, name));
            let tailnet_only = leaf.is_some_and(|name| view.state.is_tailnet_only(name));
            let delay = (!tailnet_only).then_some(leaf).flatten().and_then(|leaf| {
                if view.state.delay_errors.contains_key(leaf) {
                    Some(0)
                } else {
                    view.state
                        .delays
                        .get(leaf)
                        .copied()
                        .or_else(|| view.state.proxies.proxies.get(leaf).and_then(|p| p.delay))
                }
            });
            let description = details.map(|info| {
                let mut parts = vec![info.kind.clone()];
                if info.udp == Some(true) {
                    parts.push("UDP".into());
                }
                parts.join(" · ")
            });
            let group_name = group.name.clone();
            let selected_tooltip = match description {
                Some(description) => format!("{selected} · {description}"),
                None => selected.to_owned(),
            };
            let hover_bg = cx.theme().list_hover;
            let node_text_color = if dimmed {
                cx.theme().muted_foreground
            } else {
                cx.theme().foreground
            };
            let dot_color = if dimmed {
                cx.theme().muted_foreground.opacity(0.45)
            } else if let Some(ms) = delay {
                appearance::delay_color(ms, cx)
            } else {
                cx.theme().muted_foreground.opacity(0.6)
            };

            rows = rows.child(
                v_flex()
                    .id(("home-route-row", index))
                    .debug_selector(move || format!("home-route-{index}"))
                    .cursor_pointer()
                    .min_w_0()
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(7.))
                    .bg(cx.theme().group_box)
                    .border_1()
                    .border_color(card_border)
                    .gap(px(2.))
                    .hover(move |style| style.bg(hover_bg))
                    .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Proxies, cx)))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .justify_between()
                            .text_size(px(11.))
                            .line_height(px(15.))
                            .text_color(cx.theme().muted_foreground)
                            .child(
                                h_flex()
                                    .min_w_0()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .size(px(5.))
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .bg(dot_color),
                                    )
                                    .child(
                                        div()
                                            .id(("home-route-group", index))
                                            .min_w_0()
                                            .truncate()
                                            .font_medium()
                                            .child(group.name.clone())
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(group_name.clone()).build(window, cx)
                                            }),
                                    ),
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
                            .items_center()
                            .line_height(px(19.))
                            .child(
                                div()
                                    .id(("home-route-node", index))
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(13.))
                                    .font_medium()
                                    .text_color(node_text_color)
                                    .child(selected.to_owned())
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(selected_tooltip.clone()).build(window, cx)
                                    }),
                            )
                            .when(tailnet_only, |row| {
                                row.child(
                                    div()
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .px_1p5()
                                        .py(px(1.))
                                        .rounded(px(5.))
                                        .bg(cx.theme().muted)
                                        .text_size(px(11.))
                                        .line_height(px(14.))
                                        .font_medium()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tr(lang, "proxies.tailscale_tailnet_only")),
                                )
                            })
                            .when_some(delay, |row, ms| {
                                let color = appearance::delay_color(ms, cx);
                                row.child(
                                    div()
                                        .flex_shrink_0()
                                        .px_1p5()
                                        .py(px(1.))
                                        .rounded(px(5.))
                                        .bg(color.opacity(if dark { 0.13 } else { 0.08 }))
                                        .text_size(px(11.))
                                        .line_height(px(14.))
                                        .font_semibold()
                                        .font_features(appearance::tabular_nums())
                                        .text_color(color)
                                        .child(if ms == 0 {
                                            tr(lang, "proxies.timeout").into()
                                        } else {
                                            format!("{ms} ms")
                                        }),
                                )
                            }),
                    ),
            );
        }
    }

    v_flex()
        .flex_1()
        .min_w_0()
        .px(px(20.))
        .py(px(18.))
        .gap(px(8.))
        .child(
            h_flex()
                .h(px(20.))
                .justify_between()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_size(px(11.))
                        .font_medium()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(lang, "home.routes")),
                )
                .child(
                    Button::new("home-view-routes")
                        .debug_selector(|| "home-view-routes".into())
                        .xsmall()
                        .ghost()
                        .h(px(20.))
                        .accessibility_label(tr(lang, "proxies.title"))
                        .tooltip(tr(lang, "proxies.title"))
                        .child(
                            div()
                                .debug_selector(|| "home-view-routes-label".into())
                                .min_w_0()
                                .whitespace_nowrap()
                                .child(tr(lang, "home.all_proxies")),
                        )
                        .child(
                            div()
                                .debug_selector(|| "home-view-routes-icon".into())
                                .flex()
                                .items_center()
                                .flex_shrink_0()
                                .child(Icon::new(IconName::ChevronRight).xsmall()),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Proxies, cx))),
                ),
        )
        .child(rows)
}

fn health_rail(view: &MainView, hairline: Hsla, cx: &mut Context<MainView>) -> impl IntoElement {
    let summary = nodes::NodeSummary::from_snapshot(
        &view.state.proxies,
        &view.state.delays,
        &view.state.delay_errors,
        view.state.tailscale_settings(),
    );
    let batch_state = batch_test_state(view, summary.total(), cx);

    v_flex()
        .debug_selector(|| "home-health-rail".into())
        .w(px(metrics::OVERVIEW_HEALTH_RAIL_WIDTH))
        .flex_shrink_0()
        .min_h_0()
        .border_l_1()
        .border_color(hairline)
        .py(px(10.))
        .gap(px(10.))
        .items_center()
        .child(test_all_rail_button(view, &batch_state, cx))
        .child(nodes::render_pillar(view, &summary, &batch_state, cx))
        .child(ai_optimization_rail_button(view, cx))
}

fn test_all_rail_button(
    view: &MainView,
    batch_state: &BatchTestState,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    let lang = view.lang();
    let dark = cx.theme().is_dark();
    let slot = crate::kubai_icons::KubaiIconSlot::Toolbar(
        crate::kubai_icons::ToolbarIconSlot::HomeTestAll,
    );
    let border_color = cx.theme().border.opacity(if dark { 0.8 } else { 0.9 });

    match batch_state {
        BatchTestState::RunningCancellable { done, total } => {
            let tooltip = crate::i18n::fmt(
                lang,
                "proxies.testing_progress",
                &[("done", &done.to_string()), ("total", &total.to_string())],
            );
            crate::kubai_icons::attach_kubai_button_icon(
                Button::new("home-test-all-nodes")
                    .debug_selector(|| "home-test-all-nodes".into())
                    .small()
                    .danger()
                    .size(px(30.))
                    .rounded(px(8.))
                    .accessibility_label(tooltip.clone())
                    .tooltip(tooltip)
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_all_node_tests(cx))),
                view.kubai_icons.clone(),
                slot,
                crate::kubai_icons::KubaiLineIcon::CircleStop,
                px(15.),
                None,
                false,
                false,
            )
        }
        BatchTestState::RunningFinishing { done, total } => {
            let tooltip = crate::i18n::fmt(
                lang,
                "home.testing_finishing",
                &[("done", &done.to_string()), ("total", &total.to_string())],
            );
            crate::kubai_icons::attach_kubai_button_icon(
                Button::new("home-test-all-nodes")
                    .debug_selector(|| "home-test-all-nodes".into())
                    .small()
                    .ghost()
                    .size(px(30.))
                    .rounded(px(8.))
                    .bg(cx.theme().group_box)
                    .border_1()
                    .border_color(border_color)
                    .accessibility_label(tooltip.clone())
                    .tooltip(tooltip),
                view.kubai_icons.clone(),
                slot,
                crate::kubai_icons::KubaiLineIcon::Zap,
                px(15.),
                None,
                true,
                true,
            )
        }
        BatchTestState::Disabled { reason } => {
            let tooltip = tr(lang, reason);
            crate::kubai_icons::attach_kubai_button_icon(
                Button::new("home-test-all-nodes")
                    .debug_selector(|| "home-test-all-nodes".into())
                    .small()
                    .ghost()
                    .size(px(30.))
                    .rounded(px(8.))
                    .bg(cx.theme().group_box)
                    .border_1()
                    .border_color(border_color)
                    .accessibility_label(tr(lang, "home.test_all_nodes"))
                    .tooltip(tooltip),
                view.kubai_icons.clone(),
                slot,
                crate::kubai_icons::KubaiLineIcon::Zap,
                px(15.),
                None,
                true,
                false,
            )
        }
        BatchTestState::Idle => {
            let label = tr(lang, "home.test_all_nodes");
            crate::kubai_icons::attach_kubai_button_icon(
                Button::new("home-test-all-nodes")
                    .debug_selector(|| "home-test-all-nodes".into())
                    .small()
                    .ghost()
                    .size(px(30.))
                    .rounded(px(8.))
                    .bg(cx.theme().group_box)
                    .border_1()
                    .border_color(border_color)
                    .accessibility_label(label)
                    .tooltip(label)
                    .on_click(cx.listener(|this, _, _, cx| this.test_all_nodes(cx))),
                view.kubai_icons.clone(),
                slot,
                crate::kubai_icons::KubaiLineIcon::Zap,
                px(15.),
                None,
                false,
                false,
            )
        }
    }
}

fn optimization_dot_color(
    disconnected: bool,
    status_key: &'static str,
    severity: Severity,
    cx: &App,
) -> Option<Hsla> {
    if disconnected {
        return Some(cx.theme().danger);
    }
    match severity {
        Severity::Warning => Some(cx.theme().danger),
        Severity::Pass => Some(cx.theme().success),
        Severity::Notice => match status_key {
            "health.stale" | "health.candidate" | "health.insufficient" => Some(cx.theme().warning),
            "health.ready" => None,
            _ => Some(cx.theme().primary),
        },
        Severity::Unknown => Some(cx.theme().muted_foreground),
    }
}

fn ai_optimization_rail_button(view: &MainView, cx: &mut Context<MainView>) -> impl IntoElement {
    let lang = view.lang();
    let dark = cx.theme().is_dark();
    let disconnected = view.state.connection_notice.is_some();
    let write_pending = view.is_pending(&["optimization_write"]);
    let pending_start = write_pending && !view.state.optimization.busy();
    let ai_busy = view.state.optimization.busy() || write_pending;
    let (status_key, detail_key, severity) = if disconnected {
        (
            "health.disconnected",
            "connection.action_unavailable",
            Severity::Unknown,
        )
    } else if pending_start {
        (
            "health.starting",
            "health.starting_detail",
            Severity::Notice,
        )
    } else {
        (
            optimization::status(&view.state.optimization),
            optimization::status_detail(&view.state.optimization),
            optimization::status_severity(&view.state.optimization),
        )
    };
    let status_dot = optimization_dot_color(disconnected, status_key, severity, cx);
    let show_popover = view.home_overlay.active() == Some(HomePopoverKind::Optimization);
    let popover_frame = view
        .home_overlay
        .popover_frame(HomePopoverKind::Optimization);
    let ai_slot = crate::kubai_icons::KubaiIconSlot::Toolbar(
        crate::kubai_icons::ToolbarIconSlot::HomeAiOptimize,
    );
    let ai_icon = crate::kubai_icons::KubaiLineIcon::Sparkles;
    let ai_hovered = view.kubai_icons.read(cx).is_hovered(ai_slot)
        || view.home_overlay.is_hovered(HomePopoverKind::Optimization);
    let icons_for_hover = view.kubai_icons.clone();
    let bounds_cell = view
        .home_overlay
        .trigger_bounds(HomePopoverKind::Optimization);
    let bounds_tracker = canvas(
        |_, _, _| (),
        move |bounds, _, _, _| {
            bounds_cell.set(Some(bounds));
        },
    )
    .absolute()
    .size_full();

    let ai_button_base = Button::new("home-health-report")
        .debug_selector(|| "home-health-report".into())
        .ghost()
        .small()
        .size(px(30.))
        .rounded(px(15.))
        .bg(if ai_hovered || show_popover || ai_busy {
            cx.theme().accent
        } else {
            cx.theme().group_box
        })
        .border_1()
        .border_color(if ai_hovered || show_popover || ai_busy {
            cx.theme().primary.opacity(0.75)
        } else {
            cx.theme().border.opacity(if dark { 0.8 } else { 0.9 })
        })
        .text_color(if ai_hovered || show_popover {
            cx.theme().accent_foreground
        } else {
            cx.theme().primary
        })
        .accessibility_label(tr(lang, "health.title"))
        .on_click(cx.listener(|this, _, window, cx| {
            this.open_optimization(false, window, cx);
        }));
    let ai_button = if ai_busy {
        // Keep the button clickable while checking/optimizing so users can open
        // the diagnostic Sheet to inspect progress or cancel.
        ai_button_base
            .px_0()
            .child(Spinner::new().with_size(ComponentSize::Size(px(15.))))
    } else {
        crate::kubai_icons::kubai_button_content(
            ai_button_base,
            view.kubai_icons.clone(),
            ai_slot,
            ai_icon,
            px(15.),
            None,
            false,
            false,
        )
    };

    div()
        .id("home-optimization-trigger")
        .relative()
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .on_hover(cx.listener(move |this, hovered, window, cx| {
            let active = window.is_window_active();
            icons_for_hover.update(cx, |icons, cx| {
                icons.set_hovered_interactive(ai_slot, ai_icon, *hovered, active, !ai_busy, cx);
            });
            if active {
                this.home_overlay
                    .set_trigger_hovered(HomePopoverKind::Optimization, *hovered, cx);
            }
        }))
        .child(bounds_tracker)
        .child(div().relative().size(px(30.)).child(ai_button).when_some(
            status_dot.filter(|_| !ai_busy),
            |wrap, dot_color| {
                wrap.child(
                    div()
                        .debug_selector(|| "home-health-status-dot".into())
                        .absolute()
                        .top(px(0.))
                        .right(px(0.))
                        .size(px(8.))
                        .rounded(px(4.))
                        .bg(dot_color)
                        .border_1()
                        .border_color(cx.theme().background),
                )
            },
        ))
        .when(popover_frame.mounted, |slot| {
            slot.child(
                div().absolute().bottom_0().left_0().size_0().child(
                    deferred(
                        anchored()
                            .anchor(Anchor::BottomRight)
                            .offset(point(px(4.), px(0.)))
                            .snap_to_window_with_margin(Edges::all(px(12.)))
                            .child(optimization_popover_card(
                                view,
                                status_key,
                                detail_key,
                                status_dot.unwrap_or(cx.theme().primary),
                                popover_frame,
                                cx,
                            )),
                    )
                    .with_priority(
                        view.home_overlay
                            .popover_priority(HomePopoverKind::Optimization),
                    ),
                ),
            )
        })
}

fn optimization_popover_card(
    view: &MainView,
    status_key: &'static str,
    detail_key: &'static str,
    dot_color: Hsla,
    popover_frame: PopoverFrame,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    let lang = view.lang();
    let dark = cx.theme().is_dark();
    let hairline = cx.theme().border.opacity(if dark { 0.8 } else { 0.9 });
    let trigger_bounds = view
        .home_overlay
        .trigger_bounds(HomePopoverKind::Optimization);
    let allows_hover = view
        .home_overlay
        .allows_popover_hover(HomePopoverKind::Optimization);

    div()
        .id("home-optimization-popover-bridge")
        .pr(px(12.))
        .when(allows_hover, |bridge| {
            bridge.on_hover(cx.listener(|this, hovered, window, cx| {
                if window.is_window_active() {
                    this.home_overlay.set_popover_hovered(
                        HomePopoverKind::Optimization,
                        *hovered,
                        cx,
                    );
                }
            }))
        })
        .on_mouse_down_out(cx.listener(move |this, event: &MouseDownEvent, _, cx| {
            if this.home_overlay.active() == Some(HomePopoverKind::Optimization)
                && !trigger_bounds
                    .get()
                    .is_some_and(|bounds| bounds.contains(&event.position))
                && this.home_overlay.close_animated(cx)
            {
                cx.notify();
            }
        }))
        .child(
            v_flex()
                .id("home-optimization-popover")
                .debug_selector(|| "home-optimization-popover".into())
                .relative()
                .left(px(popover_frame.slide_x_px))
                .opacity(popover_frame.opacity)
                .w(px(300.))
                .p(px(14.))
                .gap(px(8.))
                .rounded(px(metrics::PANEL_RADIUS))
                .bg(cx.theme().popover)
                .border_1()
                .border_color(cx.theme().border)
                .shadow(appearance::panel_shadows(cx))
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .size(px(7.))
                                .flex_shrink_0()
                                .rounded(px(3.5))
                                .bg(dot_color),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_medium()
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(lang, "health.title")),
                        ),
                )
                .child(
                    div()
                        .debug_selector(|| "home-optimization-status-title".into())
                        .text_sm()
                        .line_height(px(20.))
                        .font_semibold()
                        .whitespace_normal()
                        .text_color(cx.theme().popover_foreground)
                        .child(tr(lang, status_key)),
                )
                .child(
                    div()
                        .debug_selector(|| "home-optimization-status-detail".into())
                        .text_xs()
                        .line_height(px(18.))
                        .whitespace_normal()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(lang, detail_key)),
                )
                .child(
                    h_flex()
                        .pt(px(8.))
                        .border_t_1()
                        .border_color(hairline)
                        .justify_end()
                        .child(
                            Button::new("home-optimization-open-report")
                                .debug_selector(|| "home-optimization-open-report".into())
                                .xsmall()
                                .ghost()
                                .label(tr(lang, "home.optimization_view_report"))
                                .child(Icon::new(IconName::ChevronRight).xsmall())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_optimization(false, window, cx);
                                })),
                        ),
                ),
        )
}
