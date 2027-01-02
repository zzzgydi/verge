pub(crate) mod nodes;
pub mod number_flow;
pub mod optimization;
pub mod pipeline_beam;
pub mod telemetry;

use super::components::{PageHeader, full_bleed_topbar, mode_selector_full_width};
use crate::appearance::metrics;
use crate::cell_bridge;
use crate::domain::{ProfileSource, ProxyGroup, RunMode};
use crate::pages::settings::SettingsCategory;
use crate::ui::{CoreStatus, Page, UiAction};
use crate::{
    i18n::{Lang, tr},
    view::MainView,
};
use cell_ui::palette as c;
use cell_ui::prelude::*;
use cell_ui::theme::is_dark;
use cell_ui::tokens::{icon as I, radius, role::line, space};
use cell_ui::{
    Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Icon, Switch, SwitchSize, skin, style,
};
use gpui_kit::component::{
    StyledExt as _, WindowExt as _, h_flex, notification::Notification,
    scroll::ScrollableElement as _, v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;
#[cfg(not(test))]
use std::time::Instant;

const HOVER_OPEN_DELAY: Duration = Duration::from_millis(300);
const HOVER_CLOSE_DELAY: Duration = Duration::from_millis(180);
const POPOVER_ENTER_DURATION_MS: f64 = 180.0;
const POPOVER_EXIT_DURATION_MS: f64 = 130.0;
const POPOVER_ENTER_OFFSET_PX: f32 = 12.0;
const POPOVER_EXIT_OFFSET_PX: f32 = 10.0;
const PILLAR_HIGHLIGHT_ENTER_MS: f64 = 160.0;
const PILLAR_HIGHLIGHT_EXIT_MS: f64 = 130.0;
const OVERVIEW_ROUTE_CARD_HEIGHT: f32 = 50.;
const OVERVIEW_ROUTE_CARD_GAP: f32 = 6.;
const OVERVIEW_ROUTES_LIST_HEIGHT: f32 = OVERVIEW_ROUTE_CARD_HEIGHT * 2. + OVERVIEW_ROUTE_CARD_GAP;
// Column padding (18 * 2) + header (20) + header gap (8) + 2 route cards (106) = 170px,
// matching the 2-card Rule layout so switching to Global or Direct keeps height constant.
const OVERVIEW_PIPELINE_HEIGHT: f32 =
    if 18. * 2. + 20. + 8. + OVERVIEW_ROUTES_LIST_HEIGHT > metrics::OVERVIEW_PIPELINE_MIN_HEIGHT {
        18. * 2. + 20. + 8. + OVERVIEW_ROUTES_LIST_HEIGHT
    } else {
        metrics::OVERVIEW_PIPELINE_MIN_HEIGHT
    };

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
    node_summary: nodes::NodeSummaryCache,
    #[cfg(not(test))]
    epoch: Instant,
    active: Option<HomePopoverKind>,
    pinned: Option<HomePopoverKind>,
    trigger_hovered: Option<HomePopoverKind>,
    popover_hovered: Option<HomePopoverKind>,
    pending_open_kind: Option<HomePopoverKind>,
    open_task: Option<Task<()>>,
    close_task: Option<Task<()>>,
    latency_trigger_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    optimization_trigger_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    latency_popover: PopoverTransition,
    optimization_popover: PopoverTransition,
    pillar_highlight: ScalarTransition,
    body_scroll: ScrollHandle,
    capsules_scroll: ScrollHandle,
    latency_scroll: ScrollHandle,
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
            node_summary: nodes::NodeSummaryCache::default(),
            active: None,
            pinned: None,
            trigger_hovered: None,
            popover_hovered: None,
            pending_open_kind: None,
            open_task: None,
            close_task: None,
            latency_trigger_bounds: Rc::new(Cell::new(None)),
            optimization_trigger_bounds: Rc::new(Cell::new(None)),
            latency_popover: PopoverTransition::default(),
            optimization_popover: PopoverTransition::default(),
            pillar_highlight: ScalarTransition::default(),
            body_scroll: ScrollHandle::new(),
            capsules_scroll: ScrollHandle::new(),
            latency_scroll: ScrollHandle::new(),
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

    fn is_popover_mounted(&self, kind: HomePopoverKind) -> bool {
        match kind {
            HomePopoverKind::Latency => self.latency_popover.is_mounted(),
            HomePopoverKind::Optimization => self.optimization_popover.is_mounted(),
        }
    }

    fn cancel_pending_open(&mut self) -> bool {
        let had_pending = self.pending_open_kind.is_some() || self.open_task.is_some();
        self.pending_open_kind = None;
        self.open_task = None;
        had_pending
    }

    fn sync_targets_at(&mut self, now_ms: f64, reduce_motion: bool) -> bool {
        let active = self.active();
        let latency_open = active == Some(HomePopoverKind::Latency);
        let optimization_open = active == Some(HomePopoverKind::Optimization);
        let pillar_active = latency_open
            || self.is_pinned(HomePopoverKind::Latency)
            || self.popover_hovered == Some(HomePopoverKind::Latency);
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
        let had_pending = self.cancel_pending_open();
        self.active = None;
        self.pinned = None;
        self.trigger_hovered = None;
        self.popover_hovered = None;
        self.close_task = None;
        let m1 = self.latency_popover.snap_closed();
        let m2 = self.optimization_popover.snap_closed();
        let m3 = self.pillar_highlight.snap_closed();
        had_state || had_pending || m1 || m2 || m3
    }

    pub fn close_animated(&mut self, cx: &mut Context<MainView>) -> bool {
        let had_state = self.active.is_some()
            || self.pinned.is_some()
            || self.trigger_hovered.is_some()
            || self.popover_hovered.is_some()
            || self.close_task.is_some();
        let had_pending = self.cancel_pending_open();
        self.active = None;
        self.pinned = None;
        self.trigger_hovered = None;
        self.popover_hovered = None;
        self.close_task = None;
        let motion_changed = self.sync_targets(cx.reduce_motion());
        had_state || had_pending || motion_changed
    }

    pub fn set_trigger_hovered(
        &mut self,
        kind: HomePopoverKind,
        hovered: bool,
        cx: &mut Context<MainView>,
    ) {
        if hovered {
            self.trigger_hovered = Some(kind);
            if self.popover_hovered != Some(kind) {
                self.popover_hovered = None;
            }
            self.close_task = None;
            if kind == HomePopoverKind::Latency
                && self.active != Some(kind)
                && self.pinned != Some(kind)
                && !self.is_popover_mounted(kind)
            {
                if self.pending_open_kind != Some(kind) || self.open_task.is_none() {
                    self.pending_open_kind = Some(kind);
                    self.schedule_open(kind, cx);
                }
            } else {
                let changed = self.active != Some(kind);
                self.cancel_pending_open();
                self.active = Some(kind);
                let motion_changed = self.sync_targets(cx.reduce_motion());
                if changed || motion_changed {
                    cx.notify();
                }
            }
        } else {
            if self.trigger_hovered == Some(kind) {
                self.trigger_hovered = None;
            }
            if self.pending_open_kind == Some(kind) {
                self.cancel_pending_open();
            }
            if self.active == Some(kind)
                && self.popover_hovered != Some(kind)
                && self.pinned != Some(kind)
            {
                self.schedule_close(kind, cx);
            }
            if self.sync_targets(cx.reduce_motion()) {
                cx.notify();
            }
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
            self.cancel_pending_open();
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
        self.cancel_pending_open();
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

    fn schedule_open(&mut self, kind: HomePopoverKind, cx: &mut Context<MainView>) {
        self.open_task = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(HOVER_OPEN_DELAY).await;
            let _ = view.update(cx, |this, cx| {
                this.home_overlay.open_task = None;
                let still_pending = this.home_overlay.pending_open_kind == Some(kind);
                if still_pending {
                    this.home_overlay.pending_open_kind = None;
                }
                if still_pending
                    && this.home_overlay.trigger_hovered == Some(kind)
                    && this.home_overlay.active != Some(kind)
                {
                    this.home_overlay.active = Some(kind);
                    this.home_overlay.sync_targets(cx.reduce_motion());
                    cx.notify();
                }
            });
        }));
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
        self.open_task.is_some() || self.close_task.is_some()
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
    let sidebar_width = if view.sidebar_collapsed() {
        metrics::SIDEBAR_COLLAPSED_WIDTH
    } else {
        metrics::SIDEBAR_EXPANDED_WIDTH
    };
    let chrome_inset = metrics::WINDOW_INSET + 2.;
    let content_width = f32::from(window.bounds().size.width) - sidebar_width - chrome_inset;
    let compact = content_width < metrics::OVERVIEW_COMPACT_BREAKPOINT;
    let hairline = ink(c::HAIRLINE, cx);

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

    let (core_status, core_variant) = match view.state.core_status {
        CoreStatus::Running => (tr(lang, "home.core.running"), BadgeVariant::Success),
        CoreStatus::Offline => (tr(lang, "home.core.offline"), BadgeVariant::Secondary),
        CoreStatus::Unknown => (tr(lang, "common.unknown"), BadgeVariant::Secondary),
    };
    let is_offline = view.state.core_status == CoreStatus::Offline;
    let core_badge = div()
        .id("home-core-status")
        .debug_selector(|| "home-core-status".into())
        .flex_shrink_0()
        .child(Badge::new(core_status).variant(core_variant).dot(true))
        .when(is_offline, |badge| {
            badge.tooltip(tip(tr(lang, "home.core_offline_hint")))
        });

    let title_suffix = h_flex()
        .gap_1p5()
        .when(crate::identity::AppChannel::current().is_dev(), |row| {
            row.child(
                div()
                    .debug_selector(|| "home-dev-tag".into())
                    .flex_shrink_0()
                    .child(Badge::new("Dev").variant(BadgeVariant::Tinted)),
            )
        })
        .child(core_badge);

    let groups = visible_route_groups(view);
    let group_count = groups.len();

    let local_col = local_proxy_column(view, cx);
    let profile_col = profile_column(view, group_count, cx);
    let routes_col = routes_column(view, &groups, cx);

    let col_divider = |cx: &App| {
        div()
            .w(px(line::HAIRLINE))
            .my_n(space::_20)
            .bg(ink(c::HAIRLINE_SUBTLE, cx))
            .flex_shrink_0()
    };
    let band_pipeline = if compact {
        v_flex()
            .debug_selector(|| "home-configuration".into())
            .w_full()
            .flex_shrink_0()
            .child(
                h_flex()
                    .w_full()
                    .min_h(px(OVERVIEW_PIPELINE_HEIGHT))
                    .items_stretch()
                    .child(local_col)
                    .child(col_divider(cx))
                    .child(routes_col),
            )
            .child(cell_bridge::cell_list_divider(cx))
            .child(profile_col)
            .into_any_element()
    } else {
        div()
            .relative()
            .debug_selector(|| "home-configuration".into())
            .w_full()
            .flex_shrink_0()
            .min_h(px(OVERVIEW_PIPELINE_HEIGHT))
            .child(div().absolute().inset_0().child(view.pipeline_beam.clone()))
            .child(
                h_flex()
                    .w_full()
                    .min_h(px(OVERVIEW_PIPELINE_HEIGHT))
                    .items_stretch()
                    .child(local_col)
                    .child(col_divider(cx))
                    .child(profile_col)
                    .child(col_divider(cx))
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
                .child(view.traffic_chart.clone()),
        )
        .child(health_rail(view, hairline, cx));

    let refreshing = view.is_pending(&["runtime_settings", "mode", "system_proxy"]);
    let disconnected = view.state.connection_notice.is_some();
    let refresh_view = cx.entity().downgrade();
    let diag_view = cx.entity().downgrade();
    let refresh_btn = if refreshing {
        Button::new("refresh-home")
            .variant(ButtonVariant::Icon)
            .icon_slot(cell_ui::motion::spinner(
                "refresh-home-spin",
                I::MD,
                ink(c::GLYPH, cx),
            ))
            .disabled(true)
    } else {
        Button::new("refresh-home")
            .variant(ButtonVariant::Icon)
            .icon(Icon::RotateCw)
            .on_click(move |_, _, cx| {
                if let Some(view) = refresh_view.upgrade() {
                    view.update(cx, |this, cx| this.dispatch(UiAction::RefreshHome, cx));
                }
            })
    };

    v_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(
            full_bleed_topbar("home-topbar", hairline).child(
                PageHeader::new(tr(lang, "home.title"))
                    .title_suffix(title_suffix)
                    .child(
                        div()
                            .id("refresh-home-wrap")
                            .debug_selector(|| "refresh-home".into())
                            .tooltip(tip(tr(lang, "common.refresh")))
                            .child(refresh_btn),
                    )
                    .child(
                        div()
                            .id("home-health-check-wrap")
                            .debug_selector(|| "home-health-check".into())
                            .child(
                                Button::new("home-health-check")
                                    .variant(ButtonVariant::Primary)
                                    .size(ControlSize::Small)
                                    .leading(Icon::Activity)
                                    .label(tr(lang, "optimization.check"))
                                    .disabled(disconnected)
                                    .on_click(move |_, window, cx| {
                                        if let Some(view) = diag_view.upgrade() {
                                            view.update(cx, |this, cx| {
                                                this.open_optimization(false, window, cx);
                                                let stale = this
                                                    .state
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
                                                    && (this.state.optimization.report.is_none()
                                                        || stale)
                                                {
                                                    this.dispatch(
                                                        UiAction::Optimization(
                                                            crate::optimization::Command::Check,
                                                        ),
                                                        cx,
                                                    );
                                                    this.sync_form_inputs(window, cx);
                                                }
                                            });
                                        }
                                    }),
                            ),
                    ),
            ),
        )
        .child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(ScrollEdgeOverlay::page_frost(
                    v_flex()
                        .id("home-body")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&view.home_overlay.body_scroll)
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
                    view.home_overlay.body_scroll.clone(),
                    ink(c::BACKGROUND, cx),
                ))
                .vertical_scrollbar(&view.home_overlay.body_scroll),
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
    let desktop_proxy_supported = view.state.desktop_capabilities.system_proxy_supported;
    let proxy_available = desktop_proxy_supported
        && (view
            .state
            .runtime_settings
            .as_ref()
            .is_some_and(crate::domain::RuntimeSettings::supports_system_proxy)
            || view.state.system_proxy_enabled());
    let listen_port = view.state.runtime_settings.as_ref().and_then(|settings| {
        if settings.system_proxy_endpoint.port > 0 {
            Some(settings.system_proxy_endpoint.port)
        } else {
            settings
                .system_proxy_socks_endpoint
                .as_ref()
                .filter(|ep| ep.port > 0)
                .map(|ep| ep.port)
        }
    });
    let port_display = listen_port
        .map(|port| port.to_string())
        .unwrap_or_else(|| "—".into());
    let proxy_address = crate::pages::settings::system_proxy::resolve_proxy_address(
        view.state.runtime_settings.as_ref(),
    );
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
    let system_proxy_disabled = crate::identity::AppChannel::current().is_dev()
        || !desktop_proxy_supported
        || !proxy_available
        || view.state.system_proxy_switching()
        || view.is_pending(&["system_proxy"]);
    let copy_env_tooltip = proxy_env
        .as_ref()
        .map(|command| format!("{} · {command}", tr(lang, "proxy_env.copy")))
        .unwrap_or_else(|| tr(lang, "proxy_env.unavailable").to_owned());
    let port_hint = tr(lang, "home.proxy_port_hint");
    let port_accessible = format!(
        "{} {port_display} · {port_hint}",
        tr(lang, "home.listen_port")
    );
    let unsupported_panel = (!desktop_proxy_supported).then(|| {
        let dark = is_dark(cx);
        let summary = crate::pages::settings::system_proxy::unsupported_desktop_summary(
            &view.state.desktop_capabilities,
            lang,
        );
        let addr_copy = proxy_address.clone();
        let addr_disabled = addr_copy.is_none();
        let cmd_copy = proxy_env.clone();
        let cmd_disabled = cmd_copy.is_none();
        let glyph_fg = ink(c::GLYPH, cx);
        let secondary_fill = ink(c::CARD, cx);
        let hover_bg = ink(c::ACCENT, cx);
        let press_bg = ink(c::ACCENT_PRESSED, cx);
        let fg_ink = ink(c::FOREGROUND, cx);
        v_flex()
            .debug_selector(|| "home-system-proxy-unsupported".into())
            .w_full()
            .gap_n(space::_6)
            .p_n(space::_8)
            .rounded(px(radius::MD))
            .bg(ink_alpha(c::WARNING, if dark { 0.11 } else { 0.07 }, cx))
            .child(
                div()
                    .type_style(style::CAPTION.in_line(15.))
                    .fg(cx)
                    .child(summary),
            )
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap_n(space::_4)
                    .child(
                        click_row("home-unsupported-copy-address", space::_4)
                            .debug_selector(|| "home-unsupported-copy-address".into())
                            .h_n(22.)
                            .px_n(space::_8)
                            .type_style(style::CAPTION)
                            .fg(cx)
                            .tooltip(tip(
                                addr_copy
                                    .clone()
                                    .unwrap_or_else(|| tr(lang, "proxy_env.unavailable").into()),
                            ))
                            .when(addr_disabled, |b| b.opacity(0.45).cursor_not_allowed())
                            .when(!addr_disabled, |b| {
                                b.on_click(move |_, window, cx| {
                                    if let Some(address) = addr_copy.clone() {
                                        cx.write_to_clipboard(ClipboardItem::new_string(address));
                                        window.push_notification(
                                            Notification::success(tr(lang, "proxy.address_copied")),
                                            cx,
                                        );
                                    }
                                })
                            })
                            .child(Icon::Copy.el(I::XS, glyph_fg))
                            .child(cell_bridge::fade_text(
                                tr(lang, "proxy.copy_address"),
                                style::CAPTION,
                                false,
                                fg_ink,
                                cx,
                            ))
                            .capsule_look(
                                Look::new()
                                    .fill(secondary_fill)
                                    .hover(hover_bg)
                                    .press(press_bg),
                            ),
                    )
                    .child(
                        click_row("home-unsupported-copy-env", space::_4)
                            .debug_selector(|| "home-unsupported-copy-env".into())
                            .h_n(22.)
                            .px_n(space::_8)
                            .type_style(style::CAPTION)
                            .fg(cx)
                            .tooltip(tip(tr(lang, "proxy.unsupported_desktop.hint")))
                            .when(cmd_disabled, |b| b.opacity(0.45).cursor_not_allowed())
                            .when(!cmd_disabled, |b| {
                                b.on_click(move |_, window, cx| {
                                    if let Some(command) = cmd_copy.clone() {
                                        cx.write_to_clipboard(ClipboardItem::new_string(command));
                                        window.push_notification(
                                            Notification::success(tr(lang, "proxy_env.copied")),
                                            cx,
                                        );
                                    }
                                })
                            })
                            .child(Icon::Copy.el(I::XS, glyph_fg))
                            .child(cell_bridge::fade_text(
                                tr(lang, "proxy.unsupported_desktop.copy_command"),
                                style::CAPTION,
                                false,
                                fg_ink,
                                cx,
                            ))
                            .capsule_look(
                                Look::new()
                                    .fill(secondary_fill)
                                    .hover(hover_bg)
                                    .press(press_bg),
                            ),
                    )
                    .child(
                        click_row("home-unsupported-open-tun", space::_4)
                            .debug_selector(|| "home-unsupported-open-tun".into())
                            .h_n(22.)
                            .px_n(space::_8)
                            .type_style(style::CAPTION)
                            .fg(cx)
                            .tooltip(tip(tr(lang, "proxy.unsupported_desktop.tun_guidance")))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.navigate_to_settings_category(SettingsCategory::Network, cx);
                            }))
                            .child(cell_bridge::fade_text(
                                tr(lang, "proxy.unsupported_desktop.open_tun"),
                                style::CAPTION,
                                false,
                                fg_ink,
                                cx,
                            ))
                            .capsule_look(
                                Look::new()
                                    .fill(secondary_fill)
                                    .hover(hover_bg)
                                    .press(press_bg),
                            ),
                    ),
            )
    });

    let proxy_view = cx.entity().downgrade();
    let accent = ink(c::ACCENT, cx);
    let pressed = ink(c::ACCENT_PRESSED, cx);
    let glyph_fg = ink(c::GLYPH, cx);

    v_flex()
        .flex_1()
        .min_w_0()
        .px(px(metrics::PAGE_INSET))
        .py_n(space::_16)
        .justify_between()
        .gap_n(space::_8)
        .child(
            h_flex()
                .h(px(18.))
                .justify_between()
                .items_center()
                .gap_n(space::_8)
                .child(
                    div()
                        .type_style(style::CAPTION)
                        .muted_fg(cx)
                        .child(tr(lang, "home.local_proxy")),
                ),
        )
        .child(
            v_flex()
                .debug_selector(|| "home-controls".into())
                .min_w_0()
                .gap_n(space::_14)
                .child(
                    h_flex()
                        .debug_selector(|| "home-system-proxy-row".into())
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_n(space::_8)
                        .min_w_0()
                        .child(
                            div()
                                .flex_shrink_0()
                                .type_style(style::BASE)
                                .fg(cx)
                                .child(tr(lang, "home.system_proxy")),
                        )
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap_n(space::_8)
                                .when(view.state.system_proxy_switching(), |row| {
                                    row.child(super::components::proxy_switch_progress(cx))
                                })
                                .child(
                                    Switch::new(
                                        "system-proxy",
                                        desktop_proxy_supported
                                            && view.state.system_proxy_enabled(),
                                    )
                                    .size(SwitchSize::Medium)
                                    .disabled(system_proxy_disabled)
                                    .on_change(move |checked, _, cx| {
                                        if let Some(view) = proxy_view.upgrade() {
                                            view.update(cx, |this, cx| {
                                                this.dispatch(
                                                    UiAction::SetSystemProxy { enabled: checked },
                                                    cx,
                                                );
                                            });
                                        }
                                    }),
                                ),
                        ),
                )
                .children(unsupported_panel)
                .child(
                    h_flex()
                        .debug_selector(|| "home-proxy-endpoint-row".into())
                        .w_full()
                        .min_w_0()
                        .h(px(24.))
                        .gap_n(space::_8)
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex_shrink_0()
                                .type_style(style::BASE)
                                .fg(cx)
                                .child(tr(lang, "home.listen_port")),
                        )
                        .child(
                            h_flex()
                                .min_w_0()
                                .items_center()
                                .gap_n(space::_4)
                                .child(
                                    click_row("home-proxy-port", 0.)
                                        .debug_selector(|| "home-proxy-port".into())
                                        .h_n(22.)
                                        .px_n(space::_4)
                                        .aria_label(port_accessible)
                                        .tooltip(tip(port_hint))
                                        .child(cell_bridge::fade_text(
                                            port_display,
                                            style::BASE.tabular(),
                                            true,
                                            if listen_port.is_some() {
                                                ink(c::FOREGROUND, cx)
                                            } else {
                                                ink(c::MUTED_FOREGROUND, cx)
                                            },
                                            cx,
                                        ))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.navigate_to_settings_category(
                                                SettingsCategory::Network,
                                                cx,
                                            );
                                        }))
                                        .squircle_look(
                                            radius::SM,
                                            Look::new().hover(accent).press(pressed),
                                        ),
                                )
                                .child(
                                    click_center_sq("home-copy-proxy-env", 22.)
                                        .debug_selector(|| "home-copy-proxy-env".into())
                                        .aria_label(tr(lang, "proxy_env.copy"))
                                        .tooltip(tip(copy_env_tooltip))
                                        .when(copy_env_disabled, |b| {
                                            b.opacity(0.4).cursor_not_allowed()
                                        })
                                        .when(!copy_env_disabled, |b| {
                                            b.on_click(move |_, window, cx| {
                                                if let Some(command) = proxy_env.clone() {
                                                    cx.write_to_clipboard(
                                                        ClipboardItem::new_string(command),
                                                    );
                                                    window.push_notification(
                                                        Notification::success(tr(
                                                            lang,
                                                            "proxy_env.copied",
                                                        )),
                                                        cx,
                                                    );
                                                }
                                            })
                                        })
                                        .child(Icon::Copy.el(I::SM, glyph_fg))
                                        .squircle_look(
                                            radius::SM,
                                            if copy_env_disabled {
                                                Look::new()
                                            } else {
                                                Look::new().hover(accent).press(pressed)
                                            },
                                        ),
                                ),
                        ),
                ),
        )
        .child(network_capsules(view, cx))
}

fn resolve_network_interface<'a>(
    scene_interface: Option<&'a str>,
    local_interface: Option<&'a str>,
) -> Option<&'a str> {
    scene_interface
        .map(str::trim)
        .filter(|iface| !iface.is_empty())
        .or_else(|| {
            local_interface
                .map(str::trim)
                .filter(|iface| !iface.is_empty())
        })
}

fn active_network_interface(view: &MainView, cx: &App) -> Option<String> {
    let scene = view
        .state
        .application_settings
        .as_ref()
        .and_then(|settings| {
            settings
                .network_scene_status
                .context
                .primary_interface
                .as_deref()
        });
    if let Some(iface) = resolve_network_interface(scene, None) {
        return Some(iface.to_owned());
    }
    let local = view.test_page.read(cx);
    resolve_network_interface(
        None,
        local
            .local_network
            .as_ref()
            .and_then(|snapshot| snapshot.interface_name.as_deref()),
    )
    .map(ToOwned::to_owned)
}

fn network_capsules(view: &MainView, cx: &mut Context<MainView>) -> impl IntoElement {
    let lang = view.lang();
    let dark = is_dark(cx);
    let network = view.state.network_settings.as_ref();
    let hint = tr(lang, "home.network_settings_hint");
    let hover_bg = ink(c::ACCENT, cx);
    let press_bg = ink(c::ACCENT_PRESSED, cx);

    let interface_name = active_network_interface(view, cx);
    let interface_display = interface_name.clone().unwrap_or_else(|| "—".into());
    let interface_tooltip = format!(
        "{}: {} · {}",
        tr(lang, "home.network_interface"),
        interface_name
            .as_deref()
            .unwrap_or_else(|| tr(lang, "common.unknown")),
        tr(lang, "home.network_interface_hint"),
    );
    let interface_pill = click_row("home-net-interface", 0.)
        .debug_selector(|| "home-net-interface".into())
        .flex_shrink_0()
        .h_n(22.)
        .px_n(space::_8)
        .aria_label(interface_tooltip.clone())
        .tooltip(tip(interface_tooltip))
        .child(
            cell_bridge::fade_text(
                interface_display,
                style::CAPTION,
                true,
                if interface_name.is_some() {
                    ink(c::FOREGROUND, cx)
                } else {
                    ink(c::MUTED_FOREGROUND, cx)
                },
                cx,
            )
            .max_w_n(52.),
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.navigate(Page::Test, cx);
        }))
        .capsule_look(
            Look::new()
                .fill(ink(c::MUTED, cx))
                .hover(hover_bg)
                .press(press_bg),
        );

    let items: [(&'static str, &'static str, Option<bool>); 3] = [
        ("home-net-tun", "TUN", network.map(|s| s.tun_enabled)),
        ("home-net-dns", "DNS", network.map(|s| s.dns_enabled)),
        ("home-net-ipv6", "IPv6", network.map(|s| s.ipv6_enabled)),
    ];

    div()
        .relative()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .child(ScrollEdgeOverlay::icon_rims_x(
            h_flex()
                .id("home-network-status")
                .debug_selector(|| "home-network-status".into())
                .w_full()
                .min_w_0()
                .overflow_x_scroll()
                .track_scroll(&view.home_overlay.capsules_scroll)
                .items_center()
                .gap_n(5.)
                .child(interface_pill)
                .children(items.into_iter().map(|(id, label, active)| {
                    let (state_short, state_long) = match active {
                        Some(true) => (tr(lang, "home.pill_on"), tr(lang, "home.enabled")),
                        Some(false) => (tr(lang, "home.pill_off"), tr(lang, "home.disabled")),
                        None => ("—", tr(lang, "common.unknown")),
                    };
                    let warning = if id == "home-net-dns" {
                        view.tun_dns_notice()
                    } else {
                        None
                    };
                    let tone = if warning.is_some() {
                        c::WARNING
                    } else {
                        c::SUCCESS
                    };
                    let color = ink(tone, cx);
                    let state_short = if warning.is_some() {
                        tr(lang, "tun.dns.check")
                    } else {
                        state_short
                    };
                    let tooltip_text = warning
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("{label}: {state_long} · {hint}"));
                    let highlighted = warning.is_some() || active == Some(true);
                    let pill_bg = if highlighted {
                        ink_alpha(tone, if dark { 0.14 } else { 0.09 }, cx)
                    } else {
                        ink(c::MUTED, cx)
                    };

                    click_row(id, space::_4)
                        .debug_selector(move || id.into())
                        .flex_shrink_0()
                        .h_n(22.)
                        .px_n(space::_8)
                        .aria_label(tooltip_text.clone())
                        .tooltip(tip(tooltip_text))
                        .type_style(style::CAPTION)
                        .child(
                            div()
                                .type_style(style::CAPTION)
                                .text_color(if active == Some(true) {
                                    ink(c::FOREGROUND, cx)
                                } else {
                                    ink(c::MUTED_FOREGROUND, cx)
                                })
                                .child(label),
                        )
                        .child(
                            div()
                                .text_color(if highlighted {
                                    color
                                } else {
                                    ink(c::MUTED_FOREGROUND, cx)
                                })
                                .child(state_short),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.navigate_to_settings_category(SettingsCategory::Network, cx);
                        }))
                        .capsule_look(Look::new().fill(pill_bg).hover(hover_bg).press(press_bg))
                })),
            view.home_overlay.capsules_scroll.clone(),
            ink(c::BACKGROUND, cx),
        ))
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
        .px(px(metrics::PAGE_INSET))
        .py_n(space::_16)
        .justify_between()
        .gap_n(space::_10)
        .child(
            h_flex()
                .h(px(18.))
                .justify_between()
                .items_center()
                .gap_n(space::_8)
                .child(
                    div()
                        .flex_shrink_0()
                        .type_style(style::CAPTION)
                        .muted_fg(cx)
                        .child(tr(lang, "home.active_profile")),
                )
                .when_some(profile, |row, item| {
                    row.child(
                        h_flex()
                            .min_w_0()
                            .items_center()
                            .gap_n(space::_6)
                            .child(
                                Badge::new(tr(
                                    lang,
                                    match item.source {
                                        ProfileSource::Local => "profiles.source.local",
                                        ProfileSource::Composed => "profiles.composed_badge",
                                        ProfileSource::Remote { .. } => "profiles.source.remote",
                                    },
                                ))
                                .variant(BadgeVariant::Secondary),
                            )
                            .child(cell_bridge::fade_text(
                                crate::format::updated_at(lang, item.updated_at),
                                style::CAPTION,
                                false,
                                ink(c::MUTED_FOREGROUND, cx),
                                cx,
                            )),
                    )
                }),
        )
        .child(
            v_flex()
                .min_w_0()
                .gap_n(space::_4)
                .child(
                    cell_bridge::fade_text(
                        profile_name.clone(),
                        style::PROSE,
                        false,
                        ink(c::FOREGROUND, cx),
                        cx,
                    )
                    .id("home-profile-name")
                    .debug_selector(|| "home-profile-name".into())
                    .w_full()
                    .tooltip(tip(profile_name.clone())),
                )
                .when(show_stats, |col| {
                    col.child(profile_resource_stats(view, group_count, cx))
                })
                .when(!show_stats, |col| {
                    col.child(
                        cell_bridge::fade_text(
                            tr(lang, "home.profile_hint"),
                            style::LABEL,
                            false,
                            ink(c::MUTED_FOREGROUND, cx),
                            cx,
                        )
                        .h(px(18.))
                        .w_full(),
                    )
                }),
        )
        .child(mode_selector_full_width(view, cx))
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
        click_row(id, space::_4)
            .debug_selector(move || id.into())
            .h_n(18.)
            .px_n(space::_4)
            .aria_label(accessible)
            .tooltip(tip(tooltip))
            .type_style(style::LABEL.tabular())
            .child(div().muted_fg(cx).child(label))
            .child(
                div()
                    .type_style(style::LABEL.tabular())
                    .fg(cx)
                    .child(count.to_string()),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.navigate(target, cx)))
            .squircle_look(
                radius::SM,
                Look::new()
                    .hover(ink(c::ACCENT, cx))
                    .press(ink(c::ACCENT_PRESSED, cx)),
            )
    };
    let sep = |cx: &App| {
        div()
            .type_style(style::LABEL)
            .tone_fg(c::BORDER, cx)
            .child("·")
    };

    h_flex()
        .debug_selector(|| "home-resource-stats".into())
        .w_full()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap_x_n(space::_2)
        .gap_y_n(space::_2)
        .mx_n(-space::_4)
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

fn routes_column_dimmed(state: &crate::ui::UiState) -> bool {
    state.mode == Some(RunMode::Direct)
        || (!state.system_proxy_enabled()
            && !state
                .network_settings
                .as_ref()
                .is_some_and(|network| network.tun_enabled))
}

fn routes_column(view: &MainView, groups: &[&ProxyGroup], cx: &mut Context<MainView>) -> Div {
    let lang = view.lang();
    let dimmed = routes_column_dimmed(&view.state);

    let mut rows = v_flex()
        .min_w_0()
        .min_h(px(OVERVIEW_ROUTES_LIST_HEIGHT));
    if groups.is_empty() {
        rows = rows.child(
            div()
                .py_1()
                .type_style(style::LABEL.in_line(18.))
                .muted_fg(cx)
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
        let mut list = v_flex().w_full().min_w_0().squircle_look(
            radius::CARD,
            Look::new()
                .fill(ink(c::CARD, cx))
                .border(line::HAIRLINE, ink(c::HAIRLINE_SUBTLE, cx))
                .clip(),
        );
        for (index, group) in groups.iter().take(2).enumerate() {
            if index > 0 {
                list = list.child(cell_bridge::cell_list_divider(cx));
            }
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
            let hover_bg = ink(c::ACCENT, cx);
            let press_bg = ink(c::ACCENT_PRESSED, cx);
            let node_text_color = if dimmed {
                ink(c::MUTED_FOREGROUND, cx)
            } else {
                ink(c::FOREGROUND, cx)
            };
            let muted_fg = ink(c::MUTED_FOREGROUND, cx);
            let dot_color = if dimmed {
                ink_alpha(c::MUTED_FOREGROUND, 0.45, cx)
            } else if let Some(ms) = delay {
                match cell_bridge::delay_badge_variant(ms) {
                    BadgeVariant::Danger => ink(c::DESTRUCTIVE, cx),
                    BadgeVariant::Success => ink(c::SUCCESS, cx),
                    BadgeVariant::Warning => ink(c::WARNING, cx),
                    _ => ink(c::PRIMARY, cx),
                }
            } else {
                ink_alpha(c::MUTED_FOREGROUND, 0.6, cx)
            };

            list = list.child(
                v_flex()
                    .id(("home-route-row", index))
                    .debug_selector(move || format!("home-route-{index}"))
                    .cursor_pointer()
                    .w_full()
                    .min_w_0()
                    .h(px(OVERVIEW_ROUTE_CARD_HEIGHT + 2.))
                    .justify_center()
                    .px_n(space::_12)
                    .py_n(5.)
                    .gap_n(space::_2)
                    .hover(move |s| s.bg(hover_bg))
                    .active(move |s| s.bg(press_bg))
                    .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Proxies, cx)))
                    .child(
                        h_flex()
                            .gap_n(space::_8)
                            .items_center()
                            .justify_between()
                            .type_style(style::CAPTION.in_line(15.))
                            .muted_fg(cx)
                            .child(
                                h_flex()
                                    .min_w_0()
                                    .items_center()
                                    .gap_n(space::_6)
                                    .child(
                                        div()
                                            .size(px(5.))
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .bg(dot_color),
                                    )
                                    .child(
                                        cell_bridge::fade_text(
                                            group.name.clone(),
                                            style::CAPTION,
                                            false,
                                            muted_fg,
                                            cx,
                                        )
                                        .id(("home-route-group", index))
                                        .tooltip(tip(group_name.clone())),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .type_style(style::CAPTION.tabular())
                                    .child(format!(
                                        "{} {}",
                                        group.members.len(),
                                        tr(lang, "home.nodes")
                                    )),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_n(space::_8)
                            .items_center()
                            .child(
                                cell_bridge::fade_text(
                                    selected.to_owned(),
                                    style::CHAT.in_line(19.),
                                    false,
                                    node_text_color,
                                    cx,
                                )
                                .id(("home-route-node", index))
                                .flex_1()
                                .tooltip(tip(selected_tooltip.clone())),
                            )
                            .when(tailnet_only, |row| {
                                row.child(
                                    Badge::new(tr(lang, "proxies.tailscale_tailnet_only"))
                                        .variant(BadgeVariant::Secondary),
                                )
                            })
                            .when_some(delay, |row, ms| {
                                row.child(
                                    div().flex_shrink_0().child(
                                        Badge::new(if ms == 0 {
                                            tr(lang, "proxies.timeout").into()
                                        } else {
                                            format!("{ms} ms")
                                        })
                                        .variant(cell_bridge::delay_badge_variant(ms)),
                                    ),
                                )
                            }),
                    ),
            );
        }
        rows = rows.child(list);
    }

    let glyph_fg = ink(c::GLYPH, cx);
    let muted_fg = ink(c::MUTED_FOREGROUND, cx);
    v_flex()
        .flex_1()
        .min_w_0()
        .px(px(metrics::PAGE_INSET))
        .py_n(space::_16)
        .gap_n(space::_8)
        .child(
            h_flex()
                .h(px(20.))
                .justify_between()
                .items_center()
                .gap_n(space::_8)
                .child(
                    div()
                        .type_style(style::CAPTION)
                        .muted_fg(cx)
                        .child(tr(lang, "home.routes")),
                )
                .child(
                    click_row("home-view-routes", space::_4)
                        .debug_selector(|| "home-view-routes".into())
                        .h_n(22.)
                        .px_n(space::_6)
                        .type_style(style::LABEL)
                        .muted_fg(cx)
                        .aria_label(tr(lang, "proxies.title"))
                        .tooltip(tip(tr(lang, "proxies.title")))
                        .child(
                            cell_bridge::fade_text(
                                tr(lang, "home.all_proxies"),
                                style::LABEL,
                                false,
                                muted_fg,
                                cx,
                            )
                            .debug_selector(|| "home-view-routes-label".into()),
                        )
                        .child(
                            div()
                                .debug_selector(|| "home-view-routes-icon".into())
                                .flex()
                                .items_center()
                                .flex_shrink_0()
                                .child(Icon::ChevronRight.el(I::XS, glyph_fg)),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Proxies, cx)))
                        .capsule_look(
                            Look::new()
                                .hover(ink(c::ACCENT, cx))
                                .press(ink(c::ACCENT_PRESSED, cx)),
                        ),
                ),
        )
        .child(rows)
}

#[derive(Clone, Copy)]
enum ScrollEdgeKind {
    PageFrost,
    ListRims,
    IconRimsX,
}

/// Paints CrommaCode progressive scroll blur rims (`top_frost`, `list_rims`, `icon_rims_x`)
/// after child prepaint using the child's live `ScrollHandle` offset without extra layout boxes.
pub(super) struct ScrollEdgeOverlay {
    child: AnyElement,
    scroll: ScrollHandle,
    tone: Hsla,
    kind: ScrollEdgeKind,
}

impl ScrollEdgeOverlay {
    pub(super) fn page_frost(child: impl IntoElement, scroll: ScrollHandle, tone: Hsla) -> Self {
        Self {
            child: child.into_any_element(),
            scroll,
            tone,
            kind: ScrollEdgeKind::PageFrost,
        }
    }

    pub(super) fn list_rims(child: impl IntoElement, scroll: ScrollHandle, tone: Hsla) -> Self {
        Self {
            child: child.into_any_element(),
            scroll,
            tone,
            kind: ScrollEdgeKind::ListRims,
        }
    }

    pub(super) fn icon_rims_x(child: impl IntoElement, scroll: ScrollHandle, tone: Hsla) -> Self {
        Self {
            child: child.into_any_element(),
            scroll,
            tone,
            kind: ScrollEdgeKind::IconRimsX,
        }
    }
}

impl IntoElement for ScrollEdgeOverlay {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for ScrollEdgeOverlay {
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
        let mut overlay = div().size_full();
        match self.kind {
            ScrollEdgeKind::PageFrost => {
                let above = (-f32::from(self.scroll.offset().y)).max(0.);
                let max = f32::from(self.scroll.max_offset().y).max(0.);
                let rest = (max - above).max(0.);
                overlay = overlay
                    .child(cell_bridge::top_frost(self.tone, above, cx))
                    .child(cell_bridge::list_rims(self.tone, 0., rest, cx));
            }
            ScrollEdgeKind::ListRims => {
                let above = (-f32::from(self.scroll.offset().y)).max(0.);
                let max = f32::from(self.scroll.max_offset().y).max(0.);
                overlay = overlay.child(cell_bridge::list_rims(
                    self.tone,
                    above,
                    (max - above).max(0.),
                    cx,
                ));
            }
            ScrollEdgeKind::IconRimsX => {
                let scrolled = (-f32::from(self.scroll.offset().x)).max(0.);
                let max = f32::from(self.scroll.max_offset().x).max(0.);
                overlay = overlay.child(cell_bridge::icon_rims_x(
                    self.tone,
                    scrolled,
                    (max - scrolled).max(0.),
                    cx,
                ));
            }
        }
        let mut overlay = overlay.into_any_element();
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

fn health_rail(view: &MainView, hairline: Hsla, cx: &mut Context<MainView>) -> impl IntoElement {
    let summary = view.home_overlay.node_summary.get(&view.state);
    let batch_state = batch_test_state(view, summary.total(), cx);

    v_flex()
        .debug_selector(|| "home-health-rail".into())
        .w(px(metrics::OVERVIEW_HEALTH_RAIL_WIDTH))
        .flex_shrink_0()
        .min_h_0()
        .border_l_1()
        .border_color(hairline)
        .py_n(space::_10)
        .gap_n(space::_10)
        .items_center()
        .child(test_all_rail_button(view, &batch_state, cx))
        .child(nodes::render_pillar(view, &summary, &batch_state, cx))
}

fn test_all_rail_button(
    view: &MainView,
    batch_state: &BatchTestState,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    let lang = view.lang();
    let weak = cx.entity().downgrade();

    match batch_state {
        BatchTestState::RunningCancellable { done, total } => {
            let tooltip = crate::i18n::fmt(
                lang,
                "proxies.testing_progress",
                &[("done", &done.to_string()), ("total", &total.to_string())],
            );
            div()
                .id("home-test-all-nodes-wrap")
                .debug_selector(|| "home-test-all-nodes".into())
                .tooltip(tip(tooltip))
                .child(
                    Button::new("home-test-all-nodes")
                        .variant(ButtonVariant::Danger)
                        .square()
                        .icon(Icon::ToolKill)
                        .icon_size(I::MD)
                        .on_click(move |_, _, cx| {
                            if let Some(view) = weak.upgrade() {
                                view.update(cx, |this, cx| this.cancel_all_node_tests(cx));
                            }
                        }),
                )
        }
        BatchTestState::RunningFinishing { done, total } => {
            let tooltip = crate::i18n::fmt(
                lang,
                "home.testing_finishing",
                &[("done", &done.to_string()), ("total", &total.to_string())],
            );
            div()
                .id("home-test-all-nodes-wrap")
                .debug_selector(|| "home-test-all-nodes".into())
                .tooltip(tip(tooltip))
                .child(
                    Button::new("home-test-all-nodes")
                        .variant(ButtonVariant::Secondary)
                        .square()
                        .icon_slot(cell_ui::motion::spinner(
                            "home-rail-test-spin",
                            I::MD,
                            ink(c::GLYPH, cx),
                        ))
                        .disabled(true),
                )
        }
        BatchTestState::Disabled { reason } => div()
            .id("home-test-all-nodes-wrap")
            .debug_selector(|| "home-test-all-nodes".into())
            .tooltip(tip(tr(lang, reason)))
            .child(
                Button::new("home-test-all-nodes")
                    .variant(ButtonVariant::Ghost)
                    .square()
                    .icon(Icon::Bolt)
                    .icon_size(I::MD)
                    .disabled(true),
            ),
        BatchTestState::Idle => {
            let label = tr(lang, "home.test_all_nodes");
            div()
                .id("home-test-all-nodes-wrap")
                .debug_selector(|| "home-test-all-nodes".into())
                .tooltip(tip(label))
                .child(
                    Button::new("home-test-all-nodes")
                        .variant(ButtonVariant::Ghost)
                        .square()
                        .icon(Icon::Bolt)
                        .icon_size(I::MD)
                        .on_click(move |_, _, cx| {
                            if let Some(view) = weak.upgrade() {
                                view.update(cx, |this, cx| this.test_all_nodes(cx));
                            }
                        }),
                )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{OVERVIEW_PIPELINE_HEIGHT, resolve_network_interface, routes_column_dimmed};
    use crate::domain::{
        AutoProxyState, NetworkSettings, ProxyEndpoint, ProxyProtocolState, RunMode,
        RuntimeSettings, SystemProxyServiceState, SystemProxyState,
    };
    use crate::ui::UiState;

    fn enabled_system_proxy_state() -> (RuntimeSettings, SystemProxyState) {
        let endpoint = ProxyEndpoint::new("127.0.0.1", 7897).unwrap();
        let protocol = ProxyProtocolState {
            enabled: true,
            endpoint: endpoint.clone(),
        };
        let runtime = RuntimeSettings {
            system_proxy_services: vec!["Wi-Fi".into()],
            system_proxy_endpoint: endpoint,
            system_proxy_socks_endpoint: Some(protocol.endpoint.clone()),
            system_proxy_unified: true,
        };
        let proxy = SystemProxyState {
            services: vec![SystemProxyServiceState {
                service: "Wi-Fi".into(),
                web: protocol.clone(),
                secure_web: protocol.clone(),
                socks: protocol,
                auto_proxy: AutoProxyState {
                    enabled: false,
                    url: None,
                },
                bypass: vec![],
            }],
            recovery_pending: false,
        };
        (runtime, proxy)
    }

    #[test]
    fn routes_column_stays_bright_when_only_tun_is_enabled() {
        let mut state = UiState::default();
        state.mode = Some(RunMode::Rule);
        state.network_settings = Some(NetworkSettings {
            tun_enabled: false,
            ..NetworkSettings::default()
        });
        assert!(routes_column_dimmed(&state));

        state.network_settings = Some(NetworkSettings {
            tun_enabled: true,
            ..NetworkSettings::default()
        });
        assert!(!routes_column_dimmed(&state));

        state.mode = Some(RunMode::Direct);
        assert!(routes_column_dimmed(&state));

        let (runtime, proxy) = enabled_system_proxy_state();
        state.mode = Some(RunMode::Rule);
        state.runtime_settings = Some(runtime);
        state.system_proxy = Some(proxy);
        state.network_settings = Some(NetworkSettings {
            tun_enabled: false,
            ..NetworkSettings::default()
        });
        assert!(!routes_column_dimmed(&state));
    }

    #[gpui_kit::test]
    fn latency_popover_requires_300ms_hover_intent_and_pins_immediately(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use super::HomePopoverKind;
        use crate::domain::{ProxyDetails, ProxyGroup, ProxySnapshot};
        use crate::ui::{CoreStatus, Page};
        use crate::view::MainView;
        use gpui_kit::component::Root;
        use gpui_kit::{AppContext as _, Modifiers, point, px, size};
        use std::{
            cell::RefCell,
            collections::BTreeMap,
            rc::Rc,
            sync::{Arc, mpsc},
            time::Duration,
        };

        cx.update(gpui_kit::init);
        let (tx, _rx) = mpsc::sync_channel(32);
        let holder = Rc::new(RefCell::new(None));
        let slot = holder.clone();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| MainView::new(tx, window, cx));
            *slot.borrow_mut() = Some(view.clone());
            Root::new(view, window, cx)
        });
        let view = holder.borrow().clone().unwrap();
        cx.simulate_resize(size(px(1200.), px(760.)));
        cx.update(|window, app| {
            app.set_reduce_motion(false);
            window.activate_window();
            view.update(app, |v, cx| {
                v.state.page = Page::Home;
                v.state.core_status = CoreStatus::Running;
                v.state.mode = Some(RunMode::Rule);
                v.state.proxies = Arc::new(ProxySnapshot {
                    groups: vec![ProxyGroup {
                        name: "Proxy".into(),
                        kind: "Selector".into(),
                        selected: Some("Fast".into()),
                        members: vec!["Fast".into(), "Slow".into()],
                    }],
                    proxies: BTreeMap::from([
                        (
                            "Fast".into(),
                            ProxyDetails {
                                kind: "Shadowsocks".into(),
                                delay: Some(42),
                                ..Default::default()
                            },
                        ),
                        (
                            "Slow".into(),
                            ProxyDetails {
                                kind: "Vless".into(),
                                delay: Some(260),
                                ..Default::default()
                            },
                        ),
                    ]),
                });
                v.sync_proxies(cx);
                v.sync_form_inputs(window, cx);
                cx.notify();
            });
        });
        cx.run_until_parked();
        let kpi = cx.read_entity(&view, |v, _| v.telemetry_kpi.clone());
        cx.update(|window, app| {
            kpi.update(app, |k, _| k.advance_test_clock_ms(500.0));
            let _ = window.simulate_next_frame(app);
        });
        cx.run_until_parked();

        let pillar = cx.debug_bounds("home-latency-pillar").unwrap();
        let frames_before = cx.read_entity(&view, |v, _| v.home_overlay.frames_requested());

        // Quick sweep onto the latency pillar and away before 300ms never opens the popover.
        cx.simulate_mouse_move(pillar.center(), None, Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("home-latency-popover").is_none());
        assert!(cx.read_entity(&view, |v, _| v.home_overlay.has_pending_timer()));
        assert_eq!(
            cx.read_entity(&view, |v, _| v.home_overlay.frames_requested()),
            frames_before
        );
        assert_eq!(cx.update(|window, app| window.simulate_next_frame(app)), 0);

        cx.executor().advance_clock(Duration::from_millis(150));
        cx.run_until_parked();
        assert!(cx.debug_bounds("home-latency-popover").is_none());

        cx.simulate_mouse_move(point(px(24.), px(24.)), None, Modifiers::default());
        cx.run_until_parked();
        assert!(!cx.read_entity(&view, |v, _| v.home_overlay.has_pending_timer()));

        cx.executor().advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
        assert!(cx.debug_bounds("home-latency-popover").is_none());
        assert_eq!(cx.read_entity(&view, |v, _| v.home_overlay.active()), None);
        assert_eq!(
            cx.read_entity(&view, |v, _| v.home_overlay.frames_requested()),
            frames_before
        );
        assert_eq!(cx.update(|window, app| window.simulate_next_frame(app)), 0);

        // Hovering >= 300ms opens the popover smoothly.
        cx.simulate_mouse_move(pillar.center(), None, Modifiers::default());
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        assert!(cx.debug_bounds("home-latency-popover").is_none());
        cx.executor().advance_clock(Duration::from_millis(120));
        cx.run_until_parked();
        assert!(cx.debug_bounds("home-latency-popover").is_some());
        assert_eq!(
            cx.read_entity(&view, |v, _| v.home_overlay.active()),
            Some(HomePopoverKind::Latency)
        );

        // Leave and settle closed, then verify clicking the pillar pins immediately without 300ms wait.
        cx.simulate_mouse_move(point(px(24.), px(24.)), None, Modifiers::default());
        cx.executor().advance_clock(Duration::from_millis(250));
        cx.run_until_parked();
        for _ in 0..3 {
            cx.update(|window, app| {
                view.update(app, |v, _| v.home_overlay.advance_test_clock_ms(200.0));
                let _ = window.simulate_next_frame(app);
            });
            cx.run_until_parked();
        }
        assert!(cx.debug_bounds("home-latency-popover").is_none());

        cx.simulate_click(pillar.center(), Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("home-latency-popover").is_some());
        assert!(cx.read_entity(&view, |v, _| {
            v.home_overlay.is_pinned(HomePopoverKind::Latency)
        }));
    }

    #[test]
    fn resolve_network_interface_prefers_scene_then_local_and_ignores_blank() {
        const {
            assert!(
                OVERVIEW_PIPELINE_HEIGHT
                    >= crate::appearance::metrics::OVERVIEW_PIPELINE_MIN_HEIGHT
            );
        }
        assert_eq!(
            resolve_network_interface(Some(" en0 "), Some("en1")),
            Some("en0")
        );
        assert_eq!(
            resolve_network_interface(Some("   "), Some("en1")),
            Some("en1")
        );
        assert_eq!(
            resolve_network_interface(None, Some("utun4")),
            Some("utun4")
        );
        assert_eq!(resolve_network_interface(None, Some("  ")), None);
        assert_eq!(resolve_network_interface(None, None), None);
    }

    #[gpui_kit::test]
    fn overview_pipeline_height_stays_stable_across_modes_and_interface_pill_opens_test(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use crate::domain::{
            ApplicationSettings, ApplicationSettingsSnapshot, NetworkContext, NetworkSceneStatus,
            ProxyDetails, ProxyGroup, ProxySnapshot,
        };
        use crate::ui::{CoreStatus, Page};
        use crate::view::MainView;
        use gpui_kit::component::Root;
        use gpui_kit::{AppContext as _, Modifiers, px, size};
        use std::{
            cell::RefCell,
            collections::BTreeMap,
            rc::Rc,
            sync::{Arc, mpsc},
        };

        cx.update(gpui_kit::init);
        let (tx, _rx) = mpsc::sync_channel(32);
        let holder = Rc::new(RefCell::new(None));
        let slot = holder.clone();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| MainView::new(tx, window, cx));
            *slot.borrow_mut() = Some(view.clone());
            Root::new(view, window, cx)
        });
        let view = holder.borrow().clone().unwrap();

        cx.update(|window, app| {
            app.set_reduce_motion(true);
            window.activate_window();
            view.update(app, |v, cx| {
                v.state.page = Page::Home;
                v.state.core_status = CoreStatus::Running;
                v.state.mihomo_version = Some("v1.19.2".into());
                v.state.mode = Some(RunMode::Rule);
                v.state.network_settings = Some(NetworkSettings {
                    tun_enabled: false,
                    dns_enabled: false,
                    ipv6_enabled: true,
                });
                v.state.application_settings = Some(ApplicationSettingsSnapshot {
                    settings: ApplicationSettings::default(),
                    data_directory: "/tmp/verge-home-test".into(),
                    app_version: None,
                    network_scene_status: NetworkSceneStatus {
                        context: NetworkContext {
                            primary_interface: Some("en0".into()),
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                });
                v.state.proxies = Arc::new(ProxySnapshot {
                    groups: vec![
                        ProxyGroup {
                            name: "Proxy".into(),
                            kind: "Selector".into(),
                            selected: Some("HK-01".into()),
                            members: vec!["HK-01".into(), "JP-01".into()],
                        },
                        ProxyGroup {
                            name: "Media".into(),
                            kind: "Selector".into(),
                            selected: Some("JP-01".into()),
                            members: vec!["JP-01".into()],
                        },
                        ProxyGroup {
                            name: "GLOBAL".into(),
                            kind: "Selector".into(),
                            selected: Some("HK-01".into()),
                            members: vec!["HK-01".into(), "JP-01".into()],
                        },
                    ],
                    proxies: BTreeMap::from([
                        (
                            "HK-01".into(),
                            ProxyDetails {
                                kind: "Shadowsocks".into(),
                                delay: Some(46),
                                udp: Some(true),
                                ..Default::default()
                            },
                        ),
                        (
                            "JP-01".into(),
                            ProxyDetails {
                                kind: "Vless".into(),
                                delay: Some(88),
                                udp: Some(true),
                                ..Default::default()
                            },
                        ),
                    ]),
                });
                v.sync_proxies(cx);
                v.sync_form_inputs(window, cx);
                cx.notify();
            });
        });

        for (width, height) in [(1200., 760.), (900., 760.)] {
            cx.simulate_resize(size(px(width), px(height)));
            let mut heights = Vec::new();
            for mode in [RunMode::Rule, RunMode::Global, RunMode::Direct] {
                cx.update(|_, app| {
                    view.update(app, |v, cx| {
                        v.state.mode = Some(mode);
                        cx.notify();
                    });
                });
                cx.run_until_parked();
                let bounds = cx.debug_bounds("home-configuration").unwrap();
                heights.push(bounds.size.height);
            }
            assert_eq!(
                heights[0], heights[1],
                "pipeline height must stay stable from Rule to Global at {width}x{height}"
            );
            assert_eq!(
                heights[0], heights[2],
                "pipeline height must stay stable from Rule to Direct at {width}x{height}"
            );
        }

        // Interface pill sits before TUN and navigates to the Test page on click.
        cx.simulate_resize(size(px(1200.), px(760.)));
        cx.run_until_parked();
        let iface = cx.debug_bounds("home-net-interface").unwrap();
        let tun = cx.debug_bounds("home-net-tun").unwrap();
        assert!(
            iface.right() <= tun.left(),
            "home-net-interface ({iface:?}) must appear before home-net-tun ({tun:?})"
        );
        cx.simulate_click(iface.center(), Modifiers::default());
        cx.run_until_parked();
        assert_eq!(cx.read_entity(&view, |v, _| v.state.page), Page::Test);
    }
}
