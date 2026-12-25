use super::ProxyPage;
use crate::{
    appearance::{self, metrics},
    domain::{AppError, ProxySnapshot, TailscaleSettings},
    i18n::{fmt, tr},
    pages::home::nodes::{
        NodeSummary, horizontal_segment_radii, lerp_hsla, scale_shadows, tier_colors,
    },
};
use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex, tooltip::Tooltip, v_flex};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;
#[cfg(not(test))]
use std::time::Instant;

const HOVER_OPEN_DELAY: Duration = Duration::from_millis(300);
const HOVER_CLOSE_DELAY: Duration = Duration::from_millis(180);
const POPOVER_ENTER_DURATION_MS: f64 = 180.0;
const POPOVER_EXIT_DURATION_MS: f64 = 130.0;
const POPOVER_ENTER_OFFSET_PX: f32 = -8.0;
const POPOVER_EXIT_OFFSET_PX: f32 = -6.0;
const SPECTRUM_HIGHLIGHT_ENTER_MS: f64 = 160.0;
const SPECTRUM_HIGHLIGHT_EXIT_MS: f64 = 130.0;
const SPECTRUM_HALO_HEIGHT: f32 = 16.0;
const SPECTRUM_IDLE_HEIGHT: f32 = 10.0;
const SPECTRUM_ACTIVE_HEIGHT: f32 = 12.0;
const SPECTRUM_OUTER_INSET: f32 = 2.0;
const INLINE_SPECTRUM_WIDTH: f32 = 84.0;
const TIER_TRACK_HEIGHT: f32 = 5.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct GroupSpectrumSummary {
    pub(super) low: usize,
    pub(super) slow: usize,
    pub(super) failed: usize,
    pub(super) untested: usize,
    pub(super) subgroups: usize,
}

impl GroupSpectrumSummary {
    pub(super) fn from_group(
        snapshot: &ProxySnapshot,
        group_index: usize,
        delays: &HashMap<String, u32>,
        errors: &HashMap<String, AppError>,
        tailscale: Option<&TailscaleSettings>,
    ) -> Self {
        let Some(entry) = snapshot.groups.get(group_index) else {
            return Self::default();
        };
        let leaf = NodeSummary::from_group(snapshot, group_index, delays, errors, tailscale);
        let unique_members = entry
            .members
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>()
            .len();
        Self {
            low: leaf.low,
            slow: leaf.slow,
            failed: leaf.failed,
            untested: leaf.untested,
            subgroups: unique_members.saturating_sub(leaf.total()),
        }
    }

    pub(super) fn total(&self) -> usize {
        self.low + self.slow + self.failed + self.untested + self.subgroups
    }

    pub(super) fn percent(&self, count: usize) -> usize {
        let total = self.total();
        (count * 100 + total / 2).checked_div(total).unwrap_or(0)
    }
}

fn subgroup_tier_color(cx: &App) -> Hsla {
    cx.theme()
        .primary
        .opacity(if cx.theme().is_dark() { 0.65 } else { 0.55 })
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SpectrumGeometry {
    halo_height: f32,
    halo_radius: f32,
    capsule_height: f32,
    capsule_radius: f32,
    inner_radius: f32,
}

fn spectrum_geometry(highlight_t: f32) -> SpectrumGeometry {
    let t = highlight_t.clamp(0.0, 1.0);
    let capsule_height = SPECTRUM_IDLE_HEIGHT + (SPECTRUM_ACTIVE_HEIGHT - SPECTRUM_IDLE_HEIGHT) * t;
    let inner_height = capsule_height - SPECTRUM_OUTER_INSET * 2.0;
    SpectrumGeometry {
        halo_height: SPECTRUM_HALO_HEIGHT,
        halo_radius: SPECTRUM_HALO_HEIGHT / 2.0,
        capsule_height,
        capsule_radius: capsule_height / 2.0,
        inner_radius: inner_height / 2.0,
    }
}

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
    slide_y_px: f32,
}

#[derive(Clone, Copy, Debug)]
struct PopoverTransition {
    opacity: f32,
    slide_y_px: f32,
    from_opacity: f32,
    from_slide_y_px: f32,
    target_open: bool,
    started_at_ms: f64,
    duration_ms: f64,
    animating: bool,
}

impl Default for PopoverTransition {
    fn default() -> Self {
        Self {
            opacity: 0.0,
            slide_y_px: POPOVER_ENTER_OFFSET_PX,
            from_opacity: 0.0,
            from_slide_y_px: POPOVER_ENTER_OFFSET_PX,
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
            slide_y_px: self.slide_y_px,
        }
    }

    fn set_target(&mut self, open: bool, now_ms: f64, reduce_motion: bool) -> bool {
        self.sample(now_ms, reduce_motion);
        if reduce_motion {
            let next_opacity = if open { 1.0 } else { 0.0 };
            let next_slide = if open { 0.0 } else { POPOVER_ENTER_OFFSET_PX };
            let changed = self.target_open != open
                || (self.opacity - next_opacity).abs() > 0.0001
                || (self.slide_y_px - next_slide).abs() > 0.0001
                || self.animating;
            self.target_open = open;
            self.opacity = next_opacity;
            self.slide_y_px = next_slide;
            self.from_opacity = next_opacity;
            self.from_slide_y_px = next_slide;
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
                self.slide_y_px = POPOVER_ENTER_OFFSET_PX;
                self.from_opacity = 0.0;
                self.from_slide_y_px = POPOVER_ENTER_OFFSET_PX;
                self.duration_ms = POPOVER_ENTER_DURATION_MS;
            } else {
                self.from_opacity = self.opacity;
                self.from_slide_y_px = self.slide_y_px;
                let remaining = (1.0 - self.opacity).clamp(0.0, 1.0) as f64;
                self.duration_ms = (POPOVER_ENTER_DURATION_MS * remaining).max(16.0);
            }
            self.started_at_ms = now_ms;
            self.animating = true;
        } else if self.opacity <= 0.001 {
            self.opacity = 0.0;
            self.slide_y_px = POPOVER_ENTER_OFFSET_PX;
            self.from_opacity = 0.0;
            self.from_slide_y_px = POPOVER_ENTER_OFFSET_PX;
            self.duration_ms = 0.0;
            self.animating = false;
        } else {
            self.from_opacity = self.opacity;
            self.from_slide_y_px = self.slide_y_px;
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
            self.slide_y_px = if self.target_open {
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
            self.slide_y_px = if self.target_open {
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
        let target_slide_y = if self.target_open {
            0.0
        } else {
            POPOVER_EXIT_OFFSET_PX
        };
        self.opacity = self.from_opacity + (target_opacity - self.from_opacity) * eased;
        self.slide_y_px = self.from_slide_y_px + (target_slide_y - self.from_slide_y_px) * eased;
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
            SPECTRUM_HIGHLIGHT_ENTER_MS
        } else {
            SPECTRUM_HIGHLIGHT_EXIT_MS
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
    trigger_hovered: bool,
    popover_hovered: bool,
    pending_open_since: Option<f64>,
    open_task: Option<Task<()>>,
    close_task: Option<Task<()>>,
    trigger_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    popover: PopoverTransition,
    spectrum_highlight: ScalarTransition,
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
            trigger_hovered: false,
            popover_hovered: false,
            pending_open_since: None,
            open_task: None,
            close_task: None,
            trigger_bounds: Rc::new(Cell::new(None)),
            popover: PopoverTransition::default(),
            spectrum_highlight: ScalarTransition::default(),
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
            || self.trigger_hovered
            || self.popover_hovered
            || self.pending_open_since.is_some()
            || self.open_task.is_some()
            || self.close_task.is_some()
            || self.popover.is_mounted()
            || self.popover.animating
            || self.spectrum_highlight.value > 0.001
            || self.spectrum_highlight.animating
    }

    fn is_open(&self) -> bool {
        self.open
    }

    fn cancel_pending_open(&mut self) -> bool {
        let had_pending = self.pending_open_since.is_some() || self.open_task.is_some();
        self.pending_open_since = None;
        self.open_task = None;
        had_pending
    }

    fn sync_targets_at(&mut self, now_ms: f64, reduce_motion: bool) -> bool {
        let open = self.is_open();
        let spectrum_active = open || self.popover_hovered;
        let c1 = self.popover.set_target(open, now_ms, reduce_motion);
        let c2 = self
            .spectrum_highlight
            .set_target(spectrum_active, now_ms, reduce_motion);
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
        let a2 = self.spectrum_highlight.sample(now_ms, reduce_motion);
        if a1 || a2 {
            #[cfg(test)]
            {
                self.frames_requested += 1;
            }
            window.request_animation_frame();
        }
    }

    pub fn dismiss(&mut self) -> bool {
        let had_state =
            self.open || self.trigger_hovered || self.popover_hovered || self.close_task.is_some();
        let had_pending = self.cancel_pending_open();
        self.open = false;
        self.trigger_hovered = false;
        self.popover_hovered = false;
        self.close_task = None;
        let m1 = self.popover.snap_closed();
        let m2 = self.spectrum_highlight.snap_closed();
        had_state || had_pending || m1 || m2
    }

    fn close_animated(&mut self, cx: &mut Context<ProxyPage>) -> bool {
        let had_state =
            self.open || self.trigger_hovered || self.popover_hovered || self.close_task.is_some();
        let had_pending = self.cancel_pending_open();
        self.open = false;
        self.trigger_hovered = false;
        self.popover_hovered = false;
        self.close_task = None;
        let motion_changed = self.sync_targets(cx.reduce_motion());
        had_state || had_pending || motion_changed
    }

    fn set_trigger_hovered(&mut self, hovered: bool, cx: &mut Context<ProxyPage>) {
        if hovered {
            self.trigger_hovered = true;
            self.close_task = None;
            if self.open || self.popover.is_mounted() {
                let changed = !self.open;
                self.cancel_pending_open();
                self.open = true;
                let motion_changed = self.sync_targets(cx.reduce_motion());
                if changed || motion_changed {
                    cx.notify();
                }
            } else if self.open_task.is_none() {
                self.pending_open_since = Some(self.now_ms());
                self.schedule_open(cx);
            }
        } else {
            self.trigger_hovered = false;
            self.cancel_pending_open();
            if self.open && !self.popover_hovered {
                self.schedule_close(cx);
            }
            if self.sync_targets(cx.reduce_motion()) {
                cx.notify();
            }
        }
    }

    fn set_popover_hovered(&mut self, hovered: bool, cx: &mut Context<ProxyPage>) {
        if hovered {
            let changed = !self.popover_hovered || !self.open;
            self.popover_hovered = true;
            self.open = true;
            self.cancel_pending_open();
            self.close_task = None;
            let motion_changed = self.sync_targets(cx.reduce_motion());
            if changed || motion_changed {
                cx.notify();
            }
        } else {
            self.popover_hovered = false;
            if self.open && !self.trigger_hovered {
                self.schedule_close(cx);
            }
            self.sync_targets(cx.reduce_motion());
            cx.notify();
        }
    }

    fn schedule_open(&mut self, cx: &mut Context<ProxyPage>) {
        self.open_task = Some(cx.spawn(async move |page, cx| {
            cx.background_executor().timer(HOVER_OPEN_DELAY).await;
            let _ = page.update(cx, |this, cx| {
                this.rail_overlay.open_task = None;
                let still_pending = this.rail_overlay.pending_open_since.take().is_some();
                if still_pending && this.rail_overlay.trigger_hovered && !this.rail_overlay.open {
                    this.rail_overlay.open = true;
                    this.rail_overlay.sync_targets(cx.reduce_motion());
                    cx.notify();
                }
            });
        }));
    }

    fn schedule_close(&mut self, cx: &mut Context<ProxyPage>) {
        self.close_task = Some(cx.spawn(async move |page, cx| {
            cx.background_executor().timer(HOVER_CLOSE_DELAY).await;
            let _ = page.update(cx, |this, cx| {
                this.rail_overlay.close_task = None;
                if !this.rail_overlay.trigger_hovered
                    && !this.rail_overlay.popover_hovered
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
        self.popover.animating || self.spectrum_highlight.animating
    }

    #[cfg(test)]
    pub(crate) fn frames_requested(&self) -> usize {
        self.frames_requested
    }

    #[cfg(test)]
    pub(crate) fn popover_progress(&self) -> (f32, f32) {
        let frame = self.popover.frame();
        (frame.opacity, frame.slide_y_px)
    }

    #[cfg(test)]
    pub(crate) fn spectrum_highlight_progress(&self) -> f32 {
        self.spectrum_highlight.value.clamp(0.0, 1.0)
    }
}

pub(super) fn render_inline(
    group_index: usize,
    page: &ProxyPage,
    cx: &mut Context<ProxyPage>,
) -> AnyElement {
    let summary = GroupSpectrumSummary::from_group(
        &page.snapshot,
        group_index,
        &page.delays,
        &page.delay_errors,
        page.tailscale_settings.as_ref(),
    );
    let total = summary.total();
    let total_tooltip = fmt(
        page.lang,
        "proxies.group_items_total",
        &[("count", &total.to_string())],
    );

    h_flex()
        .debug_selector(|| "proxies-latency-strip".into())
        .flex_shrink_0()
        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
        .pl(px(4.))
        .gap(px(6.))
        .items_center()
        .child(render_spectrum(group_index, page, &summary, cx))
        .child(
            div()
                .id("proxies-rail-total")
                .debug_selector(|| "proxies-rail-total".into())
                .flex_shrink_0()
                .text_size(px(11.))
                .font_medium()
                .font_features(appearance::tabular_nums())
                .text_color(cx.theme().muted_foreground)
                .tooltip(move |window, cx| Tooltip::new(total_tooltip.clone()).build(window, cx))
                .child(total.to_string()),
        )
        .into_any_element()
}

fn render_spectrum(
    group_index: usize,
    page: &ProxyPage,
    summary: &GroupSpectrumSummary,
    cx: &mut Context<ProxyPage>,
) -> impl IntoElement {
    let lang = page.lang;
    let dark = cx.theme().is_dark();
    let total = summary.total();
    let highlight_t = page.rail_overlay.spectrum_highlight.value.clamp(0.0, 1.0);
    let popover_frame = page.rail_overlay.popover.frame();
    let geom = spectrum_geometry(highlight_t);
    let [low_color, slow_color, failed_color, untested_color] = tier_colors(cx);
    let subgroup_color = subgroup_tier_color(cx);
    let active_segments: Vec<(usize, Hsla)> = [
        (summary.low, low_color),
        (summary.slow, slow_color),
        (summary.failed, failed_color),
        (summary.untested, untested_color),
        (summary.subgroups, subgroup_color),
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
        h_flex()
            .debug_selector(|| "proxies-latency-capsule".into())
            .w_full()
            .h(px(geom.capsule_height))
            .p(px(1.))
            .rounded(px(geom.capsule_radius))
            .bg(cx.theme().muted)
            .border_1()
            .border_color(lerp_hsla(idle_border, active_border, highlight_t))
            .gap(px(1.5))
            .when(total > 0 && seg_count > 0, |bar| {
                bar.children(active_segments.into_iter().enumerate().map(
                    |(index, (count, color))| {
                        let radii = horizontal_segment_radii(index, seg_count, geom.inner_radius);
                        div()
                            .when(index == 0, |seg| {
                                seg.debug_selector(|| "proxies-latency-segment-first".into())
                            })
                            .when(index + 1 == seg_count && index > 0, |seg| {
                                seg.debug_selector(|| "proxies-latency-segment-last".into())
                            })
                            .h_full()
                            .flex_grow(count as f32)
                            .min_w(px(radii.min_extent))
                            .rounded_l(px(radii.start))
                            .rounded_r(px(radii.end))
                            .bg(color)
                    },
                ))
            });

    let halo = div()
        .w_full()
        .h(px(geom.halo_height))
        .px(px(2.))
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
        .id("proxies-latency-spectrum")
        .debug_selector(|| "proxies-latency-spectrum".into())
        .relative()
        .flex()
        .flex_shrink_0()
        .w(px(INLINE_SPECTRUM_WIDTH))
        .h(px(geom.halo_height))
        .items_center()
        .justify_center()
        .aria_label(tr(lang, "proxies.group_latency_gradient"))
        .on_hover(cx.listener(|this, hovered, window, cx| {
            if window.is_window_active() {
                this.rail_overlay.set_trigger_hovered(*hovered, cx);
            }
        }))
        .child(bounds_tracker)
        .child(halo)
        .when(popover_frame.mounted, |slot| {
            slot.child(
                div().absolute().bottom_0().right_0().size_0().child(
                    deferred(
                        anchored()
                            .anchor(Anchor::TopRight)
                            .offset(point(px(0.), px(-2.)))
                            .snap_to_window_with_margin(Edges::all(px(12.)))
                            .child(render_popover(
                                group_index,
                                page,
                                summary,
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
    summary: &GroupSpectrumSummary,
    popover_frame: PopoverFrame,
    cx: &mut Context<ProxyPage>,
) -> impl IntoElement {
    let lang = page.lang;
    let total = summary.total();
    let group_name = page
        .snapshot
        .groups
        .get(group_index)
        .map(|g| g.name.clone())
        .unwrap_or_default();
    let [low_color, slow_color, failed_color, untested_color] = tier_colors(cx);
    let mut tiers: Vec<(&'static str, usize, Hsla, Option<&'static str>)> = vec![
        ("home.nodes_low", summary.low, low_color, None),
        ("home.nodes_slow", summary.slow, slow_color, None),
        ("home.nodes_failed", summary.failed, failed_color, None),
        (
            "home.nodes_untested",
            summary.untested,
            untested_color,
            None,
        ),
    ];
    if summary.subgroups > 0 {
        tiers.push((
            "proxies.spectrum_subgroups",
            summary.subgroups,
            subgroup_tier_color(cx),
            Some("proxies-latency-tier-subgroups"),
        ));
    }

    let tier_rows = v_flex().gap(px(8.)).children(tiers.into_iter().map(
        |(label_key, count, color, selector)| {
            let pct = summary.percent(count);
            let fraction = if total == 0 {
                0.0
            } else {
                count as f32 / total as f32
            };
            v_flex()
                .when_some(selector, |row, sel| row.debug_selector(move || sel.into()))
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
        },
    ));

    let trigger_bounds = page.rail_overlay.trigger_bounds.clone();

    div()
        .id("proxies-latency-popover-bridge")
        .pt(px(10.))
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
                .top(px(popover_frame.slide_y_px))
                .opacity(popover_frame.opacity)
                .w(px(320.))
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
                .child(tier_rows),
        )
}
