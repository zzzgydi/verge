//! Ambient hairline beam behind the Overview three-column pipeline.
//!
//! Uses only vector quads (`window.paint_quad` + linear gradients) with zero GPU image
//! allocations and a two-phase scheduler so idle gaps and inactive states consume 0% CPU.

use std::time::{Duration, Instant};

use crate::domain::RunMode;
use cell_ui::palette as c;
use cell_ui::prelude::*;
use cell_ui::theme::is_dark;
use gpui_kit::{
    App, Bounds, ContentMask, Context, Entity, Hsla, IntoElement, Pixels, Render, Styled as _,
    Task, Window, canvas, div, fill, linear_color_stop, linear_gradient, point, px, size,
};

const MIN_WAIT_MS: u64 = 2_500;
const MAX_WAIT_MS: u64 = 5_500;
const SWEEP_DURATION_MS: f64 = 1_100.0;
const MIN_Y_RATIO: f32 = 0.18;
const MAX_Y_RATIO: f32 = 0.82;
const BEAM_TAIL_PX: f32 = 96.0;
const BEAM_NOSE_PX: f32 = 28.0;
const INTERSECTION_SIGMA_PX: f32 = 22.0;
const INTERSECTION_HALF_HEIGHT_PX: f32 = 22.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PipelineBeamState {
    pub on_home: bool,
    pub window_active: bool,
    pub system_proxy_enabled: bool,
    pub core_running: bool,
    pub compact: bool,
    pub mode: Option<RunMode>,
}

impl PipelineBeamState {
    fn can_run(self, reduce_motion: bool) -> bool {
        !reduce_motion
            && self.on_home
            && self.window_active
            && self.system_proxy_enabled
            && self.core_running
            && !self.compact
    }
}

#[derive(Clone, Copy, Debug)]
struct ActiveSweep {
    started_at_ms: f64,
    duration_ms: f64,
    y_ratio: f32,
    use_secondary: bool,
}

#[derive(Clone, Copy, Debug)]
struct BeamFrame {
    progress: f32,
    y_ratio: f32,
    color: Hsla,
    dark: bool,
}

pub struct PipelineBeam {
    epoch: Instant,
    rng_state: u64,
    state: PipelineBeamState,
    sweep: Option<ActiveSweep>,
    pending_timer: Option<Task<()>>,
    #[cfg(test)]
    test_time_offset_ms: f64,
    #[cfg(test)]
    frames_requested: usize,
}

impl PipelineBeam {
    pub fn new(window_active: bool) -> Self {
        Self {
            epoch: Instant::now(),
            rng_state: 0x9e37_79b9_7f4a_7c15,
            state: PipelineBeamState {
                window_active,
                ..PipelineBeamState::default()
            },
            sweep: None,
            pending_timer: None,
            #[cfg(test)]
            test_time_offset_ms: 0.0,
            #[cfg(test)]
            frames_requested: 0,
        }
    }

    fn now_ms(&self) -> f64 {
        let base = self.epoch.elapsed().as_secs_f64() * 1000.0;
        #[cfg(test)]
        {
            base + self.test_time_offset_ms
        }
        #[cfg(not(test))]
        {
            base
        }
    }

    fn next_u64(&mut self) -> u64 {
        let mut state = self.rng_state;
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        self.rng_state = state;
        state
    }

    fn next_wait_ms(&mut self) -> u64 {
        let span = MAX_WAIT_MS - MIN_WAIT_MS + 1;
        MIN_WAIT_MS + (self.next_u64() % span)
    }

    fn next_y_ratio(&mut self) -> f32 {
        let unit = ((self.next_u64() >> 11) as f64) / ((1u64 << 53) as f64);
        MIN_Y_RATIO + (MAX_Y_RATIO - MIN_Y_RATIO) * (unit as f32)
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        self.pending_timer = None;
        if self.sweep.take().is_some() {
            cx.notify();
        }
    }

    fn stop_in_paint(&mut self) {
        self.pending_timer = None;
        self.sweep = None;
    }

    fn reconcile(&mut self, cx: &mut Context<Self>) {
        if !self.state.can_run(cx.reduce_motion()) {
            self.stop(cx);
            return;
        }
        if self.sweep.is_none() && self.pending_timer.is_none() {
            self.schedule_next_sweep(cx);
        }
    }

    pub fn sync(&mut self, next: PipelineBeamState, cx: &mut Context<Self>) {
        self.state = next;
        self.reconcile(cx);
    }

    pub fn set_window_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.state.window_active == active {
            return;
        }
        self.state.window_active = active;
        self.reconcile(cx);
    }

    pub fn set_on_home(&mut self, on_home: bool, cx: &mut Context<Self>) {
        if self.state.on_home == on_home {
            return;
        }
        self.state.on_home = on_home;
        self.reconcile(cx);
    }

    fn schedule_next_sweep(&mut self, cx: &mut Context<Self>) {
        if !self.state.can_run(cx.reduce_motion()) {
            self.pending_timer = None;
            return;
        }
        let delay = Duration::from_millis(self.next_wait_ms());
        let timer = cx.background_executor().timer(delay);
        self.pending_timer = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |beam, cx| {
                beam.pending_timer = None;
                beam.start_sweep_if_allowed(cx);
            });
        }));
    }

    fn start_sweep_if_allowed(&mut self, cx: &mut Context<Self>) {
        if !self.state.can_run(cx.reduce_motion()) {
            self.stop(cx);
            return;
        }
        let y_ratio = self.next_y_ratio();
        let use_secondary = self.next_u64().is_multiple_of(5);
        self.sweep = Some(ActiveSweep {
            started_at_ms: self.now_ms(),
            duration_ms: SWEEP_DURATION_MS,
            y_ratio,
            use_secondary,
        });
        cx.notify();
    }

    fn resolve_color(&self, use_secondary: bool, cx: &App) -> Hsla {
        match self.state.mode {
            Some(RunMode::Direct) => ink(c::INFO, cx),
            Some(RunMode::Global) | None => ink(c::PRIMARY, cx),
            Some(RunMode::Rule) => {
                if use_secondary {
                    ink(c::INFO, cx)
                } else {
                    ink(c::PRIMARY, cx)
                }
            }
        }
    }

    fn sample_frame(&mut self, window_active: bool, cx: &mut Context<Self>) -> Option<BeamFrame> {
        self.state.window_active = window_active;
        if !self.state.can_run(cx.reduce_motion()) {
            self.stop_in_paint();
            return None;
        }
        let sweep = self.sweep?;
        let elapsed = (self.now_ms() - sweep.started_at_ms).max(0.0);
        if elapsed >= sweep.duration_ms {
            self.sweep = None;
            self.schedule_next_sweep(cx);
            return None;
        }
        let progress = (elapsed / sweep.duration_ms) as f32;
        Some(BeamFrame {
            progress,
            y_ratio: sweep.y_ratio,
            color: self.resolve_color(sweep.use_secondary, cx),
            dark: is_dark(cx),
        })
    }

    #[cfg(test)]
    pub(crate) fn advance_test_clock_ms(&mut self, delta_ms: f64) {
        self.test_time_offset_ms += delta_ms;
    }

    #[cfg(test)]
    pub(crate) fn trigger_test_sweep(&mut self, cx: &mut Context<Self>) {
        self.pending_timer = None;
        self.start_sweep_if_allowed(cx);
    }

    #[cfg(test)]
    pub(crate) fn is_sweeping(&self) -> bool {
        self.sweep.is_some()
    }

    #[cfg(test)]
    pub(crate) fn has_pending_timer(&self) -> bool {
        self.pending_timer.is_some()
    }

    #[cfg(test)]
    pub(crate) fn is_enabled(&self, cx: &App) -> bool {
        self.state.can_run(cx.reduce_motion())
    }

    #[cfg(test)]
    pub(crate) fn frames_requested(&self) -> usize {
        self.frames_requested
    }
}

impl Render for PipelineBeam {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !window.is_window_active() {
            self.state.window_active = false;
        }
        if !self.state.can_run(cx.reduce_motion()) {
            self.stop_in_paint();
            return div().size_full().into_any_element();
        }
        let entity: Entity<Self> = cx.entity();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
                    return;
                }
                let window_active = window.is_window_active();
                let frame = entity.update(cx, |beam, cx| beam.sample_frame(window_active, cx));
                let Some(frame) = frame else {
                    return;
                };
                paint_beam(bounds, frame, window);
                #[cfg(test)]
                entity.update(cx, |beam, _| {
                    beam.frames_requested += 1;
                });
                window.request_animation_frame();
            },
        )
        .size_full()
        .into_any_element()
    }
}

fn paint_beam(bounds: Bounds<Pixels>, frame: BeamFrame, window: &mut Window) {
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    let left = f32::from(bounds.left());
    let top = f32::from(bounds.top());

    let progress = frame.progress.clamp(0.0, 1.0);
    let envelope = (progress * std::f32::consts::PI).sin().powf(0.55);
    let travel_start = left - BEAM_NOSE_PX;
    let travel_end = left + width + BEAM_TAIL_PX;
    let head_x = travel_start + (travel_end - travel_start) * progress;
    let center_y = top + height * frame.y_ratio;

    let (core_alpha, halo_alpha, cross_core_alpha, cross_halo_alpha) = if frame.dark {
        (0.32 * envelope, 0.09 * envelope, 0.48, 0.13)
    } else {
        (0.22 * envelope, 0.07 * envelope, 0.36, 0.09)
    };

    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        paint_horizontal_streak(
            head_x,
            center_y,
            BEAM_TAIL_PX,
            BEAM_NOSE_PX,
            5.0,
            frame.color,
            halo_alpha,
            window,
        );
        paint_horizontal_streak(
            head_x,
            center_y,
            BEAM_TAIL_PX,
            BEAM_NOSE_PX,
            1.5,
            frame.color,
            core_alpha,
            window,
        );

        let dividers = [left + width / 3.0, left + width * (2.0 / 3.0)];
        for divider_x in dividers {
            let distance = (head_x - divider_x).abs();
            let proximity = (-((distance / INTERSECTION_SIGMA_PX).powi(2))).exp() * envelope;
            if proximity <= 0.01 {
                continue;
            }
            paint_vertical_glow(
                divider_x,
                center_y,
                3.0,
                INTERSECTION_HALF_HEIGHT_PX,
                frame.color,
                cross_halo_alpha * proximity,
                window,
            );
            paint_vertical_glow(
                divider_x,
                center_y,
                1.0,
                INTERSECTION_HALF_HEIGHT_PX,
                frame.color,
                cross_core_alpha * proximity,
                window,
            );
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn paint_horizontal_streak(
    head_x: f32,
    center_y: f32,
    tail_len: f32,
    nose_len: f32,
    thickness: f32,
    color: Hsla,
    peak_alpha: f32,
    window: &mut Window,
) {
    if peak_alpha <= 0.002 {
        return;
    }
    let top_y = center_y - thickness * 0.5;
    let tail_bounds = Bounds::new(
        point(px(head_x - tail_len), px(top_y)),
        size(px(tail_len), px(thickness)),
    );
    let tail_gradient = linear_gradient(
        90.,
        linear_color_stop(color.opacity(0.0), 0.0),
        linear_color_stop(color.opacity(peak_alpha), 1.0),
    )
    .color_space(gpui_kit::ColorSpace::Oklab);
    window.paint_quad(fill(tail_bounds, tail_gradient));

    let nose_bounds = Bounds::new(
        point(px(head_x), px(top_y)),
        size(px(nose_len), px(thickness)),
    );
    let nose_gradient = linear_gradient(
        90.,
        linear_color_stop(color.opacity(peak_alpha), 0.0),
        linear_color_stop(color.opacity(0.0), 1.0),
    )
    .color_space(gpui_kit::ColorSpace::Oklab);
    window.paint_quad(fill(nose_bounds, nose_gradient));
}

fn paint_vertical_glow(
    divider_x: f32,
    center_y: f32,
    width: f32,
    half_height: f32,
    color: Hsla,
    peak_alpha: f32,
    window: &mut Window,
) {
    if peak_alpha <= 0.002 {
        return;
    }
    let left_x = divider_x - width * 0.5;
    let upper_bounds = Bounds::new(
        point(px(left_x), px(center_y - half_height)),
        size(px(width), px(half_height)),
    );
    let upper_gradient = linear_gradient(
        180.,
        linear_color_stop(color.opacity(0.0), 0.0),
        linear_color_stop(color.opacity(peak_alpha), 1.0),
    )
    .color_space(gpui_kit::ColorSpace::Oklab);
    window.paint_quad(fill(upper_bounds, upper_gradient));

    let lower_bounds = Bounds::new(
        point(px(left_x), px(center_y)),
        size(px(width), px(half_height)),
    );
    let lower_gradient = linear_gradient(
        180.,
        linear_color_stop(color.opacity(peak_alpha), 0.0),
        linear_color_stop(color.opacity(0.0), 1.0),
    )
    .color_space(gpui_kit::ColorSpace::Oklab);
    window.paint_quad(fill(lower_bounds, lower_gradient));
}
