use super::ProxyPage;
use crate::{
    appearance::{self, metrics},
    i18n::{fmt, tr},
    pages::home::nodes::{
        NodeSummary, horizontal_segment_radii, lerp_hsla, pillar_geometry, scale_shadows,
        tier_colors, vertical_segment_radii,
    },
};
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::cell::Cell;
use std::collections::HashSet;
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
const GRADIENT_BAR_HEIGHT: f32 = 10.0;
const TIER_TRACK_HEIGHT: f32 = 5.0;

fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

fn ease_out_quad(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct PopoverFrame {
    mounted: bool,
    opacity: f32,
    slide_x_px: f32,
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

pub struct ProxyRailOverlay {
    #[cfg(not(test))]
    epoch: Instant,
    open: bool,
    pinned: bool,
    trigger_hovered: bool,
    popover_hovered: bool,
    close_task: Option<Task<()>>,
    trigger_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    popover: PopoverTransition,
    pillar_highlight: ScalarTransition,
    #[cfg(test)]
    test_time_offset_ms: f64,
    #[cfg(test)]
    frames_requested: usize,
}

impl Default for ProxyRailOverlay {
    fn default() -> Self {
        Self {
            #[cfg(not(test))]
            epoch: Instant::now(),
            open: false,
            pinned: false,
            trigger_hovered: false,
            popover_hovered: false,
            close_task: None,
            trigger_bounds: Rc::new(Cell::new(None)),
            popover: PopoverTransition::default(),
            pillar_highlight: ScalarTransition::default(),
            #[cfg(test)]
            test_time_offset_ms: 0.0,
            #[cfg(test)]
            frames_requested: 0,
        }
    }
}

impl ProxyRailOverlay {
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

    pub fn is_active(&self) -> bool {
        self.open
            || self.pinned
            || self.trigger_hovered
            || self.popover_hovered
            || self.close_task.is_some()
            || self.popover.is_mounted()
            || self.popover.animating
            || self.pillar_highlight.value > 0.001
            || self.pillar_highlight.animating
    }

    fn is_open(&self) -> bool {
        self.open || self.pinned
    }

    fn sync_targets_at(&mut self, now_ms: f64, reduce_motion: bool) -> bool {
        let open = self.is_open();
        let pillar_active = open || self.trigger_hovered || self.popover_hovered;
        let c1 = self.popover.set_target(open, now_ms, reduce_motion);
        let c2 = self
            .pillar_highlight
            .set_target(pillar_active, now_ms, reduce_motion);
        c1 || c2
    }

    fn sync_targets(&mut self, reduce_motion: bool) -> bool {
        let now_ms = self.now_ms();
        self.sync_targets_at(now_ms, reduce_motion)
    }

    pub fn begin_frame(&mut self, window: &Window, cx: &App) {
        let now_ms = self.now_ms();
        let reduce_motion = cx.reduce_motion();
        self.sync_targets_at(now_ms, reduce_motion);
        let a1 = self.popover.sample(now_ms, reduce_motion);
        let a2 = self.pillar_highlight.sample(now_ms, reduce_motion);
        if a1 || a2 {
            #[cfg(test)]
            {
                self.frames_requested += 1;
            }
            window.request_animation_frame();
        }
    }

    pub fn dismiss(&mut self) -> bool {
        let had_state = self.open
            || self.pinned
            || self.trigger_hovered
            || self.popover_hovered
            || self.close_task.is_some();
        self.open = false;
        self.pinned = false;
        self.trigger_hovered = false;
        self.popover_hovered = false;
        self.close_task = None;
        let m1 = self.popover.snap_closed();
        let m2 = self.pillar_highlight.snap_closed();
        had_state || m1 || m2
    }

    fn close_animated(&mut self, cx: &mut Context<ProxyPage>) -> bool {
        let had_state = self.open
            || self.pinned
            || self.trigger_hovered
            || self.popover_hovered
            || self.close_task.is_some();
        self.open = false;
        self.pinned = false;
        self.trigger_hovered = false;
        self.popover_hovered = false;
        self.close_task = None;
        let motion_changed = self.sync_targets(cx.reduce_motion());
        had_state || motion_changed
    }

    fn set_trigger_hovered(&mut self, hovered: bool, cx: &mut Context<ProxyPage>) {
        if hovered {
            let changed = !self.trigger_hovered || !self.open;
            self.trigger_hovered = true;
            self.open = true;
            self.close_task = None;
            let motion_changed = self.sync_targets(cx.reduce_motion());
            if changed || motion_changed {
                cx.notify();
            }
        } else {
            self.trigger_hovered = false;
            if self.open && !self.popover_hovered && !self.pinned {
                self.schedule_close(cx);
            }
            self.sync_targets(cx.reduce_motion());
            cx.notify();
        }
    }

    fn set_popover_hovered(&mut self, hovered: bool, cx: &mut Context<ProxyPage>) {
        if hovered {
            let changed = !self.popover_hovered || !self.open;
            self.popover_hovered = true;
            self.open = true;
            self.close_task = None;
            let motion_changed = self.sync_targets(cx.reduce_motion());
            if changed || motion_changed {
                cx.notify();
            }
        } else {
            self.popover_hovered = false;
            if self.open && !self.trigger_hovered && !self.pinned {
                self.schedule_close(cx);
            }
            self.sync_targets(cx.reduce_motion());
            cx.notify();
        }
    }

    fn toggle_pin(&mut self, cx: &mut Context<ProxyPage>) {
        self.close_task = None;
        if self.pinned {
            self.pinned = false;
            self.open = false;
        } else {
            self.pinned = true;
            self.open = true;
        }
        self.sync_targets(cx.reduce_motion());
        cx.notify();
    }

    fn schedule_close(&mut self, cx: &mut Context<ProxyPage>) {
        self.close_task = Some(cx.spawn(async move |page, cx| {
            cx.background_executor().timer(HOVER_CLOSE_DELAY).await;
            let _ = page.update(cx, |this, cx| {
                this.rail_overlay.close_task = None;
                if !this.rail_overlay.trigger_hovered
                    && !this.rail_overlay.popover_hovered
                    && !this.rail_overlay.pinned
                    && this.rail_overlay.open
                {
                    this.rail_overlay.open = false;
                    this.rail_overlay.sync_targets(cx.reduce_motion());
                    cx.notify();
                }
            });
        }));
    }

    #[cfg(test)]
    pub(crate) fn advance_test_clock_ms(&mut self, delta_ms: f64) {
        self.test_time_offset_ms += delta_ms;
    }

    #[cfg(test)]
    pub(crate) fn is_animating(&self) -> bool {
        self.popover.animating || self.pillar_highlight.animating
    }

    #[cfg(test)]
    pub(crate) fn frames_requested(&self) -> usize {
        self.frames_requested
    }

    #[cfg(test)]
    pub(crate) fn popover_progress(&self) -> (f32, f32) {
        let frame = self.popover.frame();
        (frame.opacity, frame.slide_x_px)
    }

    #[cfg(test)]
    pub(crate) fn pillar_highlight_progress(&self) -> f32 {
        self.pillar_highlight.value.clamp(0.0, 1.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum GroupTestState {
    Disabled { reason: &'static str },
    Idle,
    RunningCancellable { done: usize, total: usize },
    RunningFinishing { done: usize, total: usize },
}

pub(super) fn group_test_state(
    page: &ProxyPage,
    group_index: usize,
    summary: &NodeSummary,
) -> GroupTestState {
    if page.disconnected {
        return GroupTestState::Disabled {
            reason: "connection.action_unavailable",
        };
    }
    if page.core_status == crate::ui::CoreStatus::Offline {
        return GroupTestState::Disabled {
            reason: "home.test_all_offline",
        };
    }
    let Some(entry) = page.snapshot.groups.get(group_index) else {
        return GroupTestState::Disabled {
            reason: "home.test_all_empty",
        };
    };
    let stats = page.group_stats(group_index);
    let mut seen: HashSet<&str> = HashSet::with_capacity(entry.members.len());
    let mut batch_total = 0usize;
    let mut batch_queued = 0usize;
    let mut batch_pending = 0usize;
    for member in &entry.members {
        if !seen.insert(member.as_str()) || !page.is_delay_testable(member) {
            continue;
        }
        if page.batch_targets.contains(member.as_str()) {
            batch_total += 1;
            if page.test_queued.contains(member.as_str()) {
                batch_queued += 1;
            } else if page.pending.contains(member.as_str()) {
                batch_pending += 1;
            }
        }
    }
    let remaining = batch_queued + batch_pending;
    if batch_total > 0 && remaining > 0 {
        let done = batch_total.saturating_sub(remaining);
        return if batch_queued > 0 {
            GroupTestState::RunningCancellable {
                done,
                total: batch_total,
            }
        } else {
            GroupTestState::RunningFinishing {
                done,
                total: batch_total,
            }
        };
    }
    if summary.total() == 0 && stats.testable == 0 {
        return GroupTestState::Disabled {
            reason: "home.test_all_empty",
        };
    }
    GroupTestState::Idle
}

pub(super) fn render(
    group_index: usize,
    page: &ProxyPage,
    hairline: Hsla,
    cx: &mut Context<ProxyPage>,
) -> AnyElement {
    let summary = NodeSummary::from_group(
        &page.snapshot,
        group_index,
        &page.delays,
        &page.delay_errors,
        page.tailscale_settings.as_ref(),
    );
    let state = group_test_state(page, group_index, &summary);
    let total = summary.total();
    let total_tooltip = fmt(
        page.lang,
        "proxies.group_nodes_total",
        &[("count", &total.to_string())],
    );

    v_flex()
        .debug_selector(|| "proxies-health-rail".into())
        .w(px(metrics::PROXIES_HEALTH_RAIL_WIDTH))
        .flex_shrink_0()
        .min_h_0()
        .border_l_1()
        .border_color(hairline)
        .py(px(10.))
        .gap(px(10.))
        .items_center()
        .child(render_top_test_button(group_index, page, &state, cx))
        .child(render_pillar(group_index, page, &summary, &state, cx))
        .child(
            div()
                .id("proxies-rail-total")
                .debug_selector(|| "proxies-rail-total".into())
                .w_full()
                .h(px(22.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.))
                .font_medium()
                .font_features(appearance::tabular_nums())
                .text_color(cx.theme().muted_foreground)
                .tooltip(move |window, cx| Tooltip::new(total_tooltip.clone()).build(window, cx))
                .child(total.to_string()),
        )
        .into_any_element()
}

fn render_top_test_button(
    group_index: usize,
    page: &ProxyPage,
    state: &GroupTestState,
    cx: &mut Context<ProxyPage>,
) -> impl IntoElement {
    let lang = page.lang;
    let dark = cx.theme().is_dark();
    let slot = crate::kubai_icons::KubaiIconSlot::Toolbar(
        crate::kubai_icons::ToolbarIconSlot::ProxiesRailTestGroup,
    );
    let border_color = cx.theme().border.opacity(if dark { 0.8 } else { 0.9 });

    match state {
        GroupTestState::RunningCancellable { done, total } => {
            let tooltip = fmt(
                lang,
                "proxies.testing_progress",
                &[("done", &done.to_string()), ("total", &total.to_string())],
            );
            crate::kubai_icons::attach_kubai_button_icon(
                Button::new("proxies-rail-test-group")
                    .debug_selector(|| "proxies-rail-test-group".into())
                    .small()
                    .danger()
                    .size(px(30.))
                    .rounded(px(8.))
                    .accessibility_label(tooltip.clone())
                    .tooltip(tooltip)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.cancel_group_tests(group_index, cx);
                    })),
                page.kubai_icons.clone(),
                slot,
                crate::kubai_icons::KubaiLineIcon::CircleStop,
                px(15.),
                None,
                false,
                false,
            )
        }
        GroupTestState::RunningFinishing { done, total } => {
            let tooltip = fmt(
                lang,
                "home.testing_finishing",
                &[("done", &done.to_string()), ("total", &total.to_string())],
            );
            crate::kubai_icons::attach_kubai_button_icon(
                Button::new("proxies-rail-test-group")
                    .debug_selector(|| "proxies-rail-test-group".into())
                    .small()
                    .ghost()
                    .size(px(30.))
                    .rounded(px(8.))
                    .bg(cx.theme().group_box)
                    .border_1()
                    .border_color(border_color)
                    .accessibility_label(tooltip.clone())
                    .tooltip(tooltip),
                page.kubai_icons.clone(),
                slot,
                crate::kubai_icons::KubaiLineIcon::Zap,
                px(15.),
                None,
                true,
                true,
            )
        }
        GroupTestState::Disabled { reason } => {
            let tooltip = tr(lang, reason);
            crate::kubai_icons::attach_kubai_button_icon(
                Button::new("proxies-rail-test-group")
                    .debug_selector(|| "proxies-rail-test-group".into())
                    .small()
                    .ghost()
                    .size(px(30.))
                    .rounded(px(8.))
                    .bg(cx.theme().group_box)
                    .border_1()
                    .border_color(border_color)
                    .accessibility_label(tr(lang, "proxies.test_group"))
                    .tooltip(tooltip),
                page.kubai_icons.clone(),
                slot,
                crate::kubai_icons::KubaiLineIcon::Zap,
                px(15.),
                None,
                true,
                false,
            )
        }
        GroupTestState::Idle => {
            let label = tr(lang, "proxies.test_group");
            crate::kubai_icons::attach_kubai_button_icon(
                Button::new("proxies-rail-test-group")
                    .debug_selector(|| "proxies-rail-test-group".into())
                    .small()
                    .ghost()
                    .size(px(30.))
                    .rounded(px(8.))
                    .bg(cx.theme().group_box)
                    .border_1()
                    .border_color(border_color)
                    .accessibility_label(label)
                    .tooltip(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.test_all(group_index, cx);
                    })),
                page.kubai_icons.clone(),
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

fn render_pillar(
    group_index: usize,
    page: &ProxyPage,
    summary: &NodeSummary,
    state: &GroupTestState,
    cx: &mut Context<ProxyPage>,
) -> impl IntoElement {
    let lang = page.lang;
    let dark = cx.theme().is_dark();
    let total = summary.total();
    let pinned = page.rail_overlay.pinned;
    let highlight_t = page.rail_overlay.pillar_highlight.value.clamp(0.0, 1.0);
    let popover_frame = page.rail_overlay.popover.frame();
    let geom = pillar_geometry(highlight_t);
    let [low_color, slow_color, failed_color, untested_color] = tier_colors(cx);
    let active_segments: Vec<(usize, Hsla)> = [
        (summary.low, low_color),
        (summary.slow, slow_color),
        (summary.failed, failed_color),
        (summary.untested, untested_color),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .collect();
    let seg_count = active_segments.len();
    let idle_border = cx.theme().border.opacity(if dark { 0.85 } else { 0.9 });
    let active_border = cx.theme().primary.opacity(if dark { 0.85 } else { 0.75 });

    let bounds_cell = page.rail_overlay.trigger_bounds.clone();
    let bounds_tracker = canvas(
        |_, _, _| (),
        move |bounds, _, _, _| {
            bounds_cell.set(Some(bounds));
        },
    )
    .absolute()
    .size_full();

    let capsule =
        v_flex()
            .debug_selector(|| "proxies-latency-capsule".into())
            .w(px(geom.capsule_width))
            .h_full()
            .p(px(1.))
            .rounded(px(geom.capsule_radius))
            .bg(cx.theme().muted)
            .border_1()
            .border_color(lerp_hsla(idle_border, active_border, highlight_t))
            .gap(px(1.5))
            .when(total > 0 && seg_count > 0, |bar| {
                bar.children(active_segments.into_iter().enumerate().map(
                    |(index, (count, color))| {
                        let radii = vertical_segment_radii(index, seg_count, geom.inner_radius);
                        div()
                            .when(index == 0, |seg| {
                                seg.debug_selector(|| "proxies-latency-segment-first".into())
                            })
                            .when(index + 1 == seg_count && index > 0, |seg| {
                                seg.debug_selector(|| "proxies-latency-segment-last".into())
                            })
                            .w_full()
                            .flex_grow(count as f32)
                            .min_h(px(radii.min_extent))
                            .rounded_t(px(radii.start))
                            .rounded_b(px(radii.end))
                            .bg(color)
                    },
                ))
            });

    let halo = div()
        .w(px(geom.halo_width))
        .h_full()
        .p(px(2.))
        .rounded(px(geom.halo_radius))
        .flex()
        .items_center()
        .justify_center()
        .when(highlight_t > 0.001, |wrap| {
            wrap.bg(cx.theme().accent.opacity(highlight_t))
                .shadow(scale_shadows(
                    appearance::elevated_pill_shadows(cx),
                    highlight_t,
                ))
        })
        .child(capsule);

    div()
        .id("proxies-latency-pillar")
        .debug_selector(|| "proxies-latency-pillar".into())
        .relative()
        .flex()
        .flex_1()
        .min_h(px(72.))
        .w_full()
        .py(px(2.))
        .items_center()
        .justify_center()
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(tr(lang, "proxies.group_latency_gradient"))
        .on_hover(cx.listener(|this, hovered, window, cx| {
            if window.is_window_active() {
                this.rail_overlay.set_trigger_hovered(*hovered, cx);
            }
        }))
        .on_click(cx.listener(|this, _, _, cx| {
            this.rail_overlay.toggle_pin(cx);
        }))
        .child(bounds_tracker)
        .child(halo)
        .when(popover_frame.mounted, |slot| {
            slot.child(
                div().absolute().top_0().left_0().size_0().child(
                    deferred(
                        anchored()
                            .anchor(Anchor::TopRight)
                            .offset(point(px(4.), px(0.)))
                            .snap_to_window_with_margin(Edges::all(px(12.)))
                            .child(render_popover(
                                group_index,
                                page,
                                summary,
                                state,
                                pinned,
                                popover_frame,
                                cx,
                            )),
                    )
                    .with_priority(gpui_kit::base::POPUP_PRIORITY),
                ),
            )
        })
}

fn render_popover(
    group_index: usize,
    page: &ProxyPage,
    summary: &NodeSummary,
    state: &GroupTestState,
    pinned: bool,
    popover_frame: PopoverFrame,
    cx: &mut Context<ProxyPage>,
) -> impl IntoElement {
    let lang = page.lang;
    let dark = cx.theme().is_dark();
    let total = summary.total();
    let group_name = page
        .snapshot
        .groups
        .get(group_index)
        .map(|g| g.name.clone())
        .unwrap_or_default();
    let [low_color, slow_color, failed_color, untested_color] = tier_colors(cx);
    let tiers = [
        ("home.nodes_low", summary.low, low_color),
        ("home.nodes_slow", summary.slow, slow_color),
        ("home.nodes_failed", summary.failed, failed_color),
        ("home.nodes_untested", summary.untested, untested_color),
    ];
    let hairline = cx.theme().border.opacity(if dark { 0.8 } else { 0.9 });

    let active_tiers: Vec<(usize, Hsla)> = tiers
        .iter()
        .filter(|(_, count, _)| *count > 0)
        .map(|(_, count, color)| (*count, *color))
        .collect();
    let active_tier_count = active_tiers.len();
    let bar_radius = GRADIENT_BAR_HEIGHT / 2.0;
    let gradient_bar = h_flex()
        .debug_selector(|| "proxies-latency-gradient-bar".into())
        .w_full()
        .h(px(GRADIENT_BAR_HEIGHT))
        .rounded(px(bar_radius))
        .bg(cx.theme().muted)
        .gap(px(1.5))
        .when(total > 0 && active_tier_count > 0, |bar| {
            bar.children(
                active_tiers
                    .into_iter()
                    .enumerate()
                    .map(|(index, (count, color))| {
                        let radii = horizontal_segment_radii(index, active_tier_count, bar_radius);
                        let fill = linear_gradient(
                            90.,
                            linear_color_stop(color, 0.),
                            linear_color_stop(color.opacity(if dark { 0.82 } else { 0.78 }), 1.),
                        );
                        div()
                            .h_full()
                            .flex_grow(count as f32)
                            .min_w(px(radii.min_extent))
                            .rounded_l(px(radii.start))
                            .rounded_r(px(radii.end))
                            .bg(fill)
                    }),
            )
        });

    let tier_rows =
        v_flex()
            .gap(px(8.))
            .children(tiers.into_iter().map(|(label_key, count, color)| {
                let pct = summary.percent(count);
                let fraction = if total == 0 {
                    0.0
                } else {
                    count as f32 / total as f32
                };
                v_flex()
                    .gap(px(4.))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .text_xs()
                            .line_height(px(16.))
                            .child(
                                h_flex()
                                    .min_w_0()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .size(px(7.))
                                            .flex_shrink_0()
                                            .rounded(px(3.5))
                                            .bg(color),
                                    )
                                    .child(
                                        div()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(tr(lang, label_key)),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap_2()
                                    .font_features(appearance::tabular_nums())
                                    .child(
                                        div()
                                            .font_semibold()
                                            .text_color(cx.theme().foreground)
                                            .child(count.to_string()),
                                    )
                                    .child(
                                        div()
                                            .w(px(32.))
                                            .text_right()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(format!("{pct}%")),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(TIER_TRACK_HEIGHT))
                            .rounded(px(TIER_TRACK_HEIGHT / 2.0))
                            .bg(cx.theme().muted)
                            .when(count > 0, |track| {
                                track.child(
                                    div()
                                        .h_full()
                                        .w(relative(fraction))
                                        .min_w(px(TIER_TRACK_HEIGHT))
                                        .rounded(px(TIER_TRACK_HEIGHT / 2.0))
                                        .bg(color),
                                )
                            }),
                    )
            }));

    let test_group_button = render_popover_test_button(group_index, page, state, cx);
    let trigger_bounds = page.rail_overlay.trigger_bounds.clone();

    div()
        .id("proxies-latency-popover-bridge")
        .pr(px(12.))
        .on_hover(cx.listener(|this, hovered, window, cx| {
            if window.is_window_active() {
                this.rail_overlay.set_popover_hovered(*hovered, cx);
            }
        }))
        .on_mouse_down_out(cx.listener(move |this, event: &MouseDownEvent, _, cx| {
            if this.rail_overlay.is_open()
                && !trigger_bounds
                    .get()
                    .is_some_and(|bounds| bounds.contains(&event.position))
                && this.rail_overlay.close_animated(cx)
            {
                cx.notify();
            }
        }))
        .child(
            v_flex()
                .id("proxies-latency-popover")
                .debug_selector(|| "proxies-latency-popover".into())
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .relative()
                .left(px(popover_frame.slide_x_px))
                .opacity(popover_frame.opacity)
                .w(px(308.))
                .p(px(14.))
                .gap(px(10.))
                .rounded(px(metrics::PANEL_RADIUS))
                .bg(cx.theme().popover)
                .border_1()
                .border_color(cx.theme().border)
                .shadow(appearance::panel_shadows(cx))
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            h_flex()
                                .min_w_0()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_sm()
                                        .font_semibold()
                                        .text_color(cx.theme().popover_foreground)
                                        .child(tr(lang, "proxies.group_latency_gradient")),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(5.))
                                        .bg(cx.theme().muted)
                                        .text_size(px(11.))
                                        .line_height(px(14.))
                                        .font_medium()
                                        .font_features(appearance::tabular_nums())
                                        .text_color(cx.theme().muted_foreground)
                                        .child(total.to_string()),
                                ),
                        )
                        .child(
                            div()
                                .max_w(px(110.))
                                .truncate()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(group_name),
                        ),
                )
                .child(gradient_bar)
                .child(tier_rows)
                .child(
                    div()
                        .id("proxies-nodes-evidence")
                        .text_size(px(11.))
                        .line_height(px(15.))
                        .whitespace_normal()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(lang, "home.nodes_evidence")),
                )
                .child(
                    h_flex()
                        .pt(px(8.))
                        .border_t_1()
                        .border_color(hairline)
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(test_group_button)
                        .when(pinned, |row| {
                            row.child(
                                Button::new("proxies-latency-close")
                                    .debug_selector(|| "proxies-latency-close".into())
                                    .small()
                                    .ghost()
                                    .label(tr(lang, "home.collapse"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.rail_overlay.close_animated(cx);
                                        cx.notify();
                                    })),
                            )
                        })
                        .when(!pinned, |row| {
                            row.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(tr(lang, "home.pillar_pin_hint")),
                            )
                        }),
                ),
        )
}

fn render_popover_test_button(
    group_index: usize,
    page: &ProxyPage,
    state: &GroupTestState,
    cx: &mut Context<ProxyPage>,
) -> impl IntoElement + use<> {
    let lang = page.lang;
    let slot = crate::kubai_icons::KubaiIconSlot::Toolbar(
        crate::kubai_icons::ToolbarIconSlot::ProxiesPopoverTestGroup,
    );
    match state {
        GroupTestState::RunningCancellable { done, total } => {
            let label = fmt(
                lang,
                "proxies.testing_progress",
                &[("done", &done.to_string()), ("total", &total.to_string())],
            );
            crate::kubai_icons::attach_kubai_button_icon(
                Button::new("proxies-popover-test-group")
                    .debug_selector(|| "proxies-popover-test-group".into())
                    .small()
                    .danger()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.cancel_group_tests(group_index, cx);
                    })),
                page.kubai_icons.clone(),
                slot,
                crate::kubai_icons::KubaiLineIcon::CircleStop,
                px(14.),
                Some(label.into()),
                false,
                false,
            )
        }
        GroupTestState::RunningFinishing { done, total } => {
            let label = fmt(
                lang,
                "home.testing_finishing",
                &[("done", &done.to_string()), ("total", &total.to_string())],
            );
            crate::kubai_icons::attach_kubai_button_icon(
                Button::new("proxies-popover-test-group")
                    .debug_selector(|| "proxies-popover-test-group".into())
                    .small()
                    .outline(),
                page.kubai_icons.clone(),
                slot,
                crate::kubai_icons::KubaiLineIcon::Zap,
                px(14.),
                Some(label.into()),
                true,
                true,
            )
        }
        GroupTestState::Disabled { reason } => crate::kubai_icons::attach_kubai_button_icon(
            Button::new("proxies-popover-test-group")
                .debug_selector(|| "proxies-popover-test-group".into())
                .small()
                .primary()
                .tooltip(tr(lang, reason)),
            page.kubai_icons.clone(),
            slot,
            crate::kubai_icons::KubaiLineIcon::Zap,
            px(14.),
            Some(tr(lang, "proxies.test_group").into()),
            true,
            false,
        ),
        GroupTestState::Idle => crate::kubai_icons::attach_kubai_button_icon(
            Button::new("proxies-popover-test-group")
                .debug_selector(|| "proxies-popover-test-group".into())
                .small()
                .primary()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.test_all(group_index, cx);
                })),
            page.kubai_icons.clone(),
            slot,
            crate::kubai_icons::KubaiLineIcon::Zap,
            px(14.),
            Some(tr(lang, "proxies.test_group").into()),
            false,
            false,
        ),
    }
}
