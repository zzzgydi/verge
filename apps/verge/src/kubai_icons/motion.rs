//! Kubai Line damped-spring and keyframe motion solver.
//!
//! Ported from Kubai Icons (`packages/core/src/line-motion.js` and
//! `packages/swift/Sources/KubaiIcons/LineMotion.swift`), MIT License.

#![cfg_attr(all(target_os = "linux", not(test)), allow(dead_code))]
use std::f64::consts::{PI, TAU};

use super::schema::{FromSpec, FxKind, FxSpec, FxTarget, KeysSpec, KubaiLineVariant, LineIconDef};

const KEYFRAME_STEP_MS: f64 = 150.0;
const SPRING_HOME_SEC: f64 = 0.42;
const LOOP_EXIT_TOLERANCE_MS: f64 = 16.0;
const VARIABLE_DIM_ALPHA: f64 = 0.25;
const ALL_GROUP: &[&[&str]] = &[&["all"]];

pub fn clamp01(value: f64) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    value.clamp(0.0, 1.0)
}

/// Damped-spring impulse peaking at 1.0 and dying away with one small overshoot.
pub fn impulse(time_sec: f64, freq_hz: f64, damping: f64) -> f64 {
    if !time_sec.is_finite()
        || time_sec <= 0.0
        || !freq_hz.is_finite()
        || freq_hz <= 0.0
        || !damping.is_finite()
        || damping <= 0.0
        || damping >= 1.0
    {
        return 0.0;
    }
    let omega = TAU * freq_hz;
    let damped_omega = omega * (1.0 - damping * damping).sqrt();
    let peak_time = (damped_omega / (damping * omega)).atan() / damped_omega;
    let peak = (-damping * omega * peak_time).exp() * (damped_omega * peak_time).sin();
    if peak.abs() <= f64::EPSILON || !peak.is_finite() {
        return 0.0;
    }
    let result = (-damping * omega * time_sec).exp() * (damped_omega * time_sec).sin() / peak;
    if result.is_finite() { result } else { 0.0 }
}

/// Damped-spring settle from 1.0 down to 0.0 with controlled overshoot.
pub fn settle(time_sec: f64, freq_hz: f64, damping: f64) -> f64 {
    if !time_sec.is_finite() || time_sec <= 0.0 {
        return 1.0;
    }
    if !freq_hz.is_finite()
        || freq_hz <= 0.0
        || !damping.is_finite()
        || damping <= 0.0
        || damping >= 1.0
    {
        return 0.0;
    }
    let omega = TAU * freq_hz;
    let damped_omega = omega * (1.0 - damping * damping).sqrt();
    let decay = (-damping * omega * time_sec).exp();
    let angle = damped_omega * time_sec;
    let result = decay * (angle.cos() + (damping * omega / damped_omega) * angle.sin());
    if result.is_finite() { result } else { 0.0 }
}

fn ease_out(progress: f64) -> f64 {
    1.0 - (1.0 - clamp01(progress)).powi(3)
}

fn line_in_out(progress: f64) -> f64 {
    let clamped = clamp01(progress);
    if clamped < 0.5 {
        4.0 * clamped * clamped * clamped
    } else {
        1.0 - (-2.0 * clamped + 2.0).powi(3) / 2.0
    }
}

/// Per-layer motion pose at a given instant. `None` fields stay untouched.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LinePose {
    pub translate_x: Option<f64>,
    pub translate_y: Option<f64>,
    pub rotate_deg: Option<f64>,
    pub scale: Option<f64>,
    pub scale_x: Option<f64>,
    pub scale_y: Option<f64>,
    pub opacity: Option<f64>,
    pub draw_ratio: Option<f64>,
    pub geom_scale_x: Option<f64>,
    pub geom_scale_y: Option<f64>,
    pub clip_x: Option<f64>,
    pub clip_y: Option<f64>,
    pub origin: Option<[f64; 2]>,
}

impl LinePose {
    pub fn merged(&self, other: &Self) -> Self {
        fn mul(first: Option<f64>, second: Option<f64>) -> Option<f64> {
            match (first, second) {
                (None, value) | (value, None) => value,
                (Some(left), Some(right)) => Some(left * right),
            }
        }
        fn least(first: Option<f64>, second: Option<f64>) -> Option<f64> {
            match (first, second) {
                (None, value) | (value, None) => value,
                (Some(left), Some(right)) => Some(left.min(right)),
            }
        }
        Self {
            translate_x: Some(self.translate_x.unwrap_or(0.0) + other.translate_x.unwrap_or(0.0)),
            translate_y: Some(self.translate_y.unwrap_or(0.0) + other.translate_y.unwrap_or(0.0)),
            rotate_deg: Some(self.rotate_deg.unwrap_or(0.0) + other.rotate_deg.unwrap_or(0.0)),
            scale: Some(self.scale.unwrap_or(1.0) * other.scale.unwrap_or(1.0)),
            scale_x: Some(self.scale_x.unwrap_or(1.0) * other.scale_x.unwrap_or(1.0)),
            scale_y: Some(self.scale_y.unwrap_or(1.0) * other.scale_y.unwrap_or(1.0)),
            opacity: mul(self.opacity, other.opacity),
            draw_ratio: least(self.draw_ratio, other.draw_ratio),
            geom_scale_x: mul(self.geom_scale_x, other.geom_scale_x),
            geom_scale_y: mul(self.geom_scale_y, other.geom_scale_y),
            clip_x: least(self.clip_x, other.clip_x),
            clip_y: least(self.clip_y, other.clip_y),
            origin: other.origin.or(self.origin),
        }
    }

    #[cfg(test)]
    pub fn is_identity(&self) -> bool {
        self.translate_x.unwrap_or(0.0).abs() < 1e-6
            && self.translate_y.unwrap_or(0.0).abs() < 1e-6
            && self.rotate_deg.unwrap_or(0.0).abs() < 1e-6
            && (self.scale.unwrap_or(1.0) - 1.0).abs() < 1e-6
            && (self.scale_x.unwrap_or(1.0) - 1.0).abs() < 1e-6
            && (self.scale_y.unwrap_or(1.0) - 1.0).abs() < 1e-6
            && self.opacity.is_none_or(|alpha| (alpha - 1.0).abs() < 1e-6)
            && self
                .draw_ratio
                .is_none_or(|ratio| (ratio - 1.0).abs() < 1e-6)
            && (self.geom_scale_x.unwrap_or(1.0) - 1.0).abs() < 1e-6
            && (self.geom_scale_y.unwrap_or(1.0) - 1.0).abs() < 1e-6
            && self.clip_x.is_none()
            && self.clip_y.is_none()
    }
}

#[derive(Clone, Debug)]
struct MotionPart {
    spec: FxSpec,
    groups: &'static [&'static [&'static str]],
    duration_ms: f64,
    loops: bool,
    origin: Option<[f64; 2]>,
}

/// Prepared motion description for one Kubai Line icon and variant.
#[derive(Clone, Debug)]
pub struct LineMotion {
    parts: Vec<MotionPart>,
    target_names: Vec<&'static str>,
    loops: bool,
    span_ms: f64,
    fill_variant: bool,
}

impl LineMotion {
    pub fn new(def: &'static LineIconDef, variant: KubaiLineVariant) -> Self {
        let fill_variant = variant == KubaiLineVariant::Fill;
        let mut parts = Vec::with_capacity(def.effects.len());
        let mut target_names = Vec::new();
        for &spec in def.effects {
            let groups = match spec.target {
                FxTarget::All => ALL_GROUP,
                FxTarget::Groups(list) => list,
            };
            let group_count = groups.len().max(1);
            let (loops, duration_ms) = effect_timing(&spec.kind, group_count);
            for group in groups {
                for &name in *group {
                    if !target_names.contains(&name) {
                        target_names.push(name);
                    }
                }
            }
            parts.push(MotionPart {
                spec,
                groups,
                duration_ms,
                loops,
                origin: spec.origin,
            });
        }
        let loops = parts.iter().any(|part| part.loops);
        let span_ms = parts
            .iter()
            .map(|part| part.duration_ms)
            .fold(0.0_f64, f64::max);
        Self {
            parts,
            target_names,
            loops,
            span_ms,
            fill_variant,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    pub fn loops(&self) -> bool {
        self.loops
    }

    pub fn span_ms(&self) -> f64 {
        self.span_ms
    }

    /// Evaluates every animated layer key at `time_ms` (`None` yields rest poses).
    pub fn poses_at(&self, time_ms: Option<f64>) -> Vec<(&'static str, LinePose)> {
        let mut poses: Vec<(&'static str, LinePose)> = self
            .target_names
            .iter()
            .map(|&name| (name, LinePose::default()))
            .collect();
        let Some(elapsed_ms) = time_ms.filter(|value| value.is_finite()) else {
            return poses;
        };
        let elapsed_ms = elapsed_ms.max(0.0);
        for part in &self.parts {
            let group_count = part.groups.len().max(1);
            for (group_index, group) in part.groups.iter().enumerate() {
                let mut pose = evaluate_effect(
                    &part.spec.kind,
                    elapsed_ms,
                    group_index,
                    group_count,
                    self.fill_variant,
                );
                if let Some(draw_ratio) = pose.draw_ratio
                    && self.fill_variant
                {
                    pose = LinePose {
                        scale: Some(0.7 + 0.3 * draw_ratio),
                        opacity: Some(draw_ratio),
                        ..LinePose::default()
                    };
                }
                pose.origin = part.origin;
                for &name in *group {
                    if let Some((_, existing)) =
                        poses.iter_mut().find(|(entry_name, _)| *entry_name == name)
                    {
                        *existing = existing.merged(&pose);
                    }
                }
            }
        }
        poses
    }
}

fn effect_timing(kind: &FxKind, group_count: usize) -> (bool, f64) {
    let extra_groups = group_count.saturating_sub(1) as f64;
    match *kind {
        FxKind::Bounce {
            by_group,
            stagger_ms,
            ..
        } => (
            false,
            720.0
                + if by_group {
                    extra_groups * stagger_ms
                } else {
                    0.0
                },
        ),
        FxKind::Beat { .. } => (false, 760.0),
        FxKind::Wiggle { delay_ms, .. } => (false, 1000.0 + delay_ms),
        FxKind::Shake { duration_ms, .. } => (false, duration_ms),
        FxKind::Rotate { deg, .. } => (false, if deg.abs() >= 180.0 { 1050.0 } else { 820.0 }),
        FxKind::Flip { turns } => (false, 820.0 * turns),
        FxKind::Orbit { turns, .. } => (false, 700.0 * turns),
        FxKind::Draw { stagger_ms } => (false, 380.0 + extra_groups * stagger_ms + 40.0),
        FxKind::Variable { step_ms, .. } => (true, 120.0 + group_count as f64 * step_ms + 460.0),
        FxKind::From(spec) => (
            false,
            760.0
                + spec.delay_ms
                + if spec.by_group {
                    extra_groups * spec.stagger_ms
                } else {
                    0.0
                },
        ),
        FxKind::Keys(spec) => {
            let by_extra = if spec.by_group {
                extra_groups * spec.stagger_ms
            } else {
                0.0
            };
            if let Some(duration_ms) = spec.duration_ms
                && duration_ms > 0.0
            {
                return (false, duration_ms + SPRING_HOME_SEC * 1000.0 + by_extra);
            }
            let max_keys = keys_max_len(&spec);
            (
                false,
                190.0
                    + (max_keys.saturating_sub(1) as f64) * KEYFRAME_STEP_MS
                    + SPRING_HOME_SEC * 1000.0
                    + by_extra,
            )
        }
        FxKind::Turn { duration_ms, .. } => (true, duration_ms),
        FxKind::Leaf {
            duration_ms,
            stagger_ms,
            ..
        } => (false, duration_ms + extra_groups * stagger_ms),
        FxKind::Scan {
            duration_ms,
            hold_ms,
            ..
        } => (false, 2.0 * duration_ms + hold_ms + 120.0),
    }
}

fn keys_max_len(spec: &KeysSpec) -> usize {
    [
        spec.translate_x.len(),
        spec.translate_y.len(),
        spec.rotate_deg.len(),
        spec.scale.len(),
        spec.scale_x.len(),
        spec.scale_y.len(),
        spec.geom_scale_x.len(),
        spec.geom_scale_y.len(),
        spec.opacity.len(),
    ]
    .into_iter()
    .max()
    .unwrap_or(1)
    .max(1)
}

fn evaluate_effect(
    kind: &FxKind,
    elapsed_ms: f64,
    group_index: usize,
    group_count: usize,
    fill_variant: bool,
) -> LinePose {
    match *kind {
        FxKind::Bounce {
            amp,
            dir_down,
            by_group,
            stagger_ms,
        } => {
            let offset_ms = if by_group {
                group_index as f64 * stagger_ms
            } else {
                0.0
            };
            let time_sec = (elapsed_ms - offset_ms) / 1000.0;
            let lift = impulse(time_sec - 0.07, 1.9, 0.45);
            let pre_squash = if time_sec > 0.0 && time_sec < 0.07 {
                (PI * time_sec / 0.07).sin()
            } else {
                0.0
            };
            let land = impulse(time_sec - 0.07, 3.8, 0.5);
            LinePose {
                translate_y: Some(if dir_down {
                    amp * lift
                } else {
                    -amp * lift.max(-0.35)
                }),
                scale_x: Some(1.0 + 0.04 * pre_squash),
                scale_y: Some(1.0 - 0.07 * pre_squash + 0.03 * land.max(-0.6)),
                ..LinePose::default()
            }
        }
        FxKind::Beat { amp } => {
            let pulse = |center_ms: f64| -> f64 {
                let norm = (elapsed_ms - center_ms) / 200.0;
                if norm > 0.0 && norm < 1.0 {
                    (PI * norm).sin().powi(2)
                } else {
                    0.0
                }
            };
            let tail = impulse((elapsed_ms - 420.0) / 1000.0, 3.0, 0.5);
            LinePose {
                scale: Some(
                    1.0 + amp * pulse(0.0) + amp * 0.7 * pulse(240.0) + 0.015 * tail.max(0.0),
                ),
                ..LinePose::default()
            }
        }
        FxKind::Wiggle { deg, hz, delay_ms } => {
            let time_sec = (elapsed_ms - delay_ms) / 1000.0;
            if time_sec <= 0.0 {
                return LinePose::default();
            }
            let envelope = (-time_sec * 3.6).exp() * clamp01(time_sec / 0.05);
            LinePose {
                rotate_deg: Some(deg * envelope * (TAU * hz * time_sec).sin()),
                ..LinePose::default()
            }
        }
        FxKind::Shake { amp_x, duration_ms } => {
            if duration_ms <= 0.0 {
                return LinePose::default();
            }
            let progress = elapsed_ms / duration_ms;
            LinePose {
                translate_x: Some(
                    amp_x * (TAU * 7.0 * progress).sin() * (PI * clamp01(progress)).sin(),
                ),
                ..LinePose::default()
            }
        }
        FxKind::Rotate { deg, dip } => {
            let time_sec = elapsed_ms / 1000.0;
            let large_turn = deg.abs() >= 180.0;
            let total_ms = if large_turn { 1050.0 } else { 820.0 };
            let freq_hz = if large_turn { 1.25 } else { 1.9 };
            let damping = if large_turn { 0.62 } else { 0.5 };
            let mut pose = LinePose {
                rotate_deg: Some(deg * (1.0 - settle(time_sec, freq_hz, damping))),
                ..LinePose::default()
            };
            if dip != 0.0 {
                pose.scale = Some(
                    1.0 - dip
                        * clamp01(elapsed_ms / 50.0)
                        * clamp01((total_ms - elapsed_ms) / 260.0),
                );
            }
            pose
        }
        FxKind::Flip { turns } => {
            let total_ms = 820.0 * turns;
            if total_ms <= 0.0 {
                return LinePose::default();
            }
            LinePose {
                scale_x: Some((TAU * turns * line_in_out(elapsed_ms / total_ms)).cos()),
                ..LinePose::default()
            }
        }
        FxKind::Orbit { turns, radius } => {
            let total_ms = 700.0 * turns;
            if total_ms <= 0.0 {
                return LinePose::default();
            }
            let angle = TAU * turns * line_in_out(elapsed_ms / total_ms);
            LinePose {
                translate_x: Some(radius * angle.sin()),
                translate_y: Some(radius * (angle.cos() - 1.0) * 0.9),
                ..LinePose::default()
            }
        }
        FxKind::Draw { stagger_ms } => {
            let progress = (elapsed_ms - group_index as f64 * stagger_ms) / 380.0;
            LinePose {
                draw_ratio: Some(ease_out(progress)),
                ..LinePose::default()
            }
        }
        FxKind::Variable { iterative, step_ms } => {
            let period_ms = 120.0 + group_count as f64 * step_ms + 460.0;
            if period_ms <= 0.0 {
                return LinePose::default();
            }
            let phase_ms = elapsed_ms % period_ms;
            let fade = |delta_ms: f64| clamp01(delta_ms / 120.0);
            if phase_ms < 120.0 {
                return LinePose {
                    opacity: Some(1.0 - (1.0 - VARIABLE_DIM_ALPHA) * fade(phase_ms)),
                    ..LinePose::default()
                };
            }
            let active_ms = phase_ms - 120.0 - group_index as f64 * step_ms;
            let alpha = if !iterative {
                if active_ms < 0.0 {
                    VARIABLE_DIM_ALPHA
                } else {
                    VARIABLE_DIM_ALPHA + (1.0 - VARIABLE_DIM_ALPHA) * fade(active_ms)
                }
            } else {
                let lit = if active_ms < 0.0 {
                    0.0
                } else if active_ms < step_ms * 1.5 {
                    fade(active_ms)
                } else {
                    1.0 - fade(active_ms - step_ms * 1.5)
                };
                let restore_start = period_ms - 140.0;
                let restore = if phase_ms > restore_start {
                    fade(phase_ms - restore_start)
                } else {
                    0.0
                };
                VARIABLE_DIM_ALPHA + (1.0 - VARIABLE_DIM_ALPHA) * lit.max(restore)
            };
            LinePose {
                opacity: Some(alpha),
                ..LinePose::default()
            }
        }
        FxKind::From(spec) => evaluate_from(&spec, elapsed_ms, group_index),
        FxKind::Keys(spec) => evaluate_keys(&spec, elapsed_ms, group_index),
        FxKind::Turn {
            longitudes,
            step_deg,
            duration_ms,
            edge_deg,
            fill_edge_deg,
        } => {
            if duration_ms <= 0.0 || group_index >= longitudes.len() {
                return LinePose::default();
            }
            let base_lon = longitudes[group_index];
            let base_sin = base_lon.to_radians().sin();
            if base_sin.abs() <= f64::EPSILON {
                return LinePose::default();
            }
            let current_lon = base_lon + step_deg * ((elapsed_ms % duration_ms) / duration_ms);
            let active_edge = if fill_variant {
                fill_edge_deg.unwrap_or(edge_deg)
            } else {
                edge_deg
            };
            let wrapped = ((current_lon + 540.0).rem_euclid(360.0) - 180.0).abs();
            let edge_span = (active_edge[1] - active_edge[0]).max(1e-6);
            LinePose {
                opacity: Some(1.0 - clamp01((wrapped - active_edge[0]) / edge_span)),
                geom_scale_x: Some(current_lon.to_radians().sin() / base_sin),
                ..LinePose::default()
            }
        }
        FxKind::Leaf {
            duration_ms,
            stagger_ms,
            axis_y,
        } => {
            if duration_ms <= 0.0 {
                return LinePose {
                    opacity: Some(0.0),
                    ..LinePose::default()
                };
            }
            let progress = (elapsed_ms - group_index as f64 * stagger_ms) / duration_ms;
            if progress <= 0.0 || progress >= 1.0 {
                return LinePose {
                    opacity: Some(0.0),
                    ..LinePose::default()
                };
            }
            let cosine = (PI * line_in_out(progress)).cos();
            let mut pose = LinePose {
                opacity: Some(1.0),
                ..LinePose::default()
            };
            if axis_y {
                pose.geom_scale_y = Some(cosine);
            } else {
                pose.geom_scale_x = Some(cosine);
            }
            pose
        }
        FxKind::Scan {
            duration_ms,
            hold_ms,
            axis_y,
            start_pos,
            end_pos,
        } => {
            if duration_ms <= 0.0 {
                return LinePose::default();
            }
            let fade_ms = 90.0;
            let returning = elapsed_ms >= duration_ms + hold_ms;
            let progress = if returning {
                (elapsed_ms - duration_ms - hold_ms) / duration_ms
            } else {
                elapsed_ms / duration_ms
            };
            let position = if elapsed_ms < duration_ms {
                end_pos + (start_pos - end_pos) * line_in_out(progress)
            } else if returning {
                start_pos + (end_pos - start_pos) * line_in_out(progress)
            } else {
                start_pos
            };
            if group_index > 0 {
                return if axis_y {
                    LinePose {
                        clip_y: Some(position),
                        ..LinePose::default()
                    }
                } else {
                    LinePose {
                        clip_x: Some(position),
                        ..LinePose::default()
                    }
                };
            }
            let alpha = if returning {
                clamp01((elapsed_ms - duration_ms - hold_ms) / fade_ms)
                    * (1.0 - clamp01((elapsed_ms - 2.0 * duration_ms - hold_ms) / 120.0))
            } else {
                clamp01(elapsed_ms / 60.0)
                    * (1.0 - clamp01((elapsed_ms - duration_ms + fade_ms) / fade_ms))
            };
            if axis_y {
                LinePose {
                    translate_y: Some(position - 12.0),
                    opacity: Some(alpha),
                    ..LinePose::default()
                }
            } else {
                LinePose {
                    translate_x: Some(position - 12.0),
                    opacity: Some(alpha),
                    ..LinePose::default()
                }
            }
        }
    }
}

fn evaluate_from(spec: &FromSpec, elapsed_ms: f64, group_index: usize) -> LinePose {
    let offset_ms = spec.delay_ms
        + if spec.by_group {
            group_index as f64 * spec.stagger_ms
        } else {
            0.0
        };
    let time_sec = (elapsed_ms - offset_ms) / 1000.0;
    let spring = settle(time_sec.max(0.0), spec.freq_hz, spec.damping);
    let blend = |target: Option<f64>, rest: f64| target.map(|value| rest + (value - rest) * spring);
    LinePose {
        translate_x: blend(spec.translate_x, 0.0),
        translate_y: blend(spec.translate_y, 0.0),
        rotate_deg: blend(spec.rotate_deg, 0.0),
        scale: blend(spec.scale, 1.0),
        scale_x: blend(spec.scale_x, 1.0),
        scale_y: blend(spec.scale_y, 1.0),
        geom_scale_x: blend(spec.geom_scale_x, 1.0),
        geom_scale_y: blend(spec.geom_scale_y, 1.0),
        opacity: spec
            .opacity
            .map(|alpha| alpha + (1.0 - alpha) * ease_out(time_sec / 0.18)),
        ..LinePose::default()
    }
}

fn evaluate_keys(spec: &KeysSpec, elapsed_ms: f64, group_index: usize) -> LinePose {
    let local_ms = elapsed_ms
        - if spec.by_group {
            group_index as f64 * spec.stagger_ms
        } else {
            0.0
        };
    let travel_ms = spec
        .duration_ms
        .filter(|value| *value > 0.0)
        .unwrap_or_else(|| {
            190.0 + (keys_max_len(spec).saturating_sub(1) as f64) * KEYFRAME_STEP_MS
        });

    let eval_channel = |values: &[f64], rest: f64, is_alpha: bool| -> Option<f64> {
        if values.is_empty() {
            return None;
        }
        let home = if is_alpha && spec.ghost { 0.0 } else { rest };
        if local_ms <= 0.0 {
            return Some(home);
        }
        let last = *values.last().unwrap_or(&rest);
        if local_ms < travel_ms {
            let mut points = Vec::with_capacity(values.len() + 1);
            points.push(home);
            points.extend_from_slice(values);
            let segment_ms = travel_ms / values.len() as f64;
            let direction = |seg_idx: usize| -> i8 {
                let delta = points[seg_idx + 1] - points[seg_idx];
                if delta > 0.0 {
                    1
                } else if delta < 0.0 {
                    -1
                } else {
                    0
                }
            };
            let mut start_idx = ((local_ms / segment_ms).floor() as usize).min(values.len() - 1);
            let mut end_idx = start_idx + 1;
            let dir = direction(start_idx);
            if dir != 0 {
                while start_idx > 0 && direction(start_idx - 1) == dir {
                    start_idx -= 1;
                }
                while end_idx < values.len() && direction(end_idx) == dir {
                    end_idx += 1;
                }
            }
            let stretch_progress = (local_ms - start_idx as f64 * segment_ms)
                / ((end_idx - start_idx) as f64 * segment_ms);
            let eased = if start_idx == 0 {
                ease_out(stretch_progress)
            } else {
                line_in_out(stretch_progress)
            };
            Some(points[start_idx] + (points[end_idx] - points[start_idx]) * eased)
        } else if is_alpha {
            Some(
                last + (home - last) * ease_out((local_ms - travel_ms) / (SPRING_HOME_SEC * 600.0)),
            )
        } else {
            Some(rest + (last - rest) * settle((local_ms - travel_ms) / 1000.0, 2.2, 0.55))
        }
    };

    LinePose {
        translate_x: eval_channel(spec.translate_x, 0.0, false),
        translate_y: eval_channel(spec.translate_y, 0.0, false),
        rotate_deg: eval_channel(spec.rotate_deg, 0.0, false),
        scale: eval_channel(spec.scale, 1.0, false),
        scale_x: eval_channel(spec.scale_x, 1.0, false),
        scale_y: eval_channel(spec.scale_y, 1.0, false),
        geom_scale_x: eval_channel(spec.geom_scale_x, 1.0, false),
        geom_scale_y: eval_channel(spec.geom_scale_y, 1.0, false),
        opacity: eval_channel(spec.opacity, 1.0, true),
        ..LinePose::default()
    }
}

/// Pure time-indexed playback controller for one Kubai Line icon slot.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LinePlayback {
    start_ms: Option<f64>,
    hovered: bool,
    left_ms: Option<f64>,
}

impl LinePlayback {
    pub fn is_hovered(&self) -> bool {
        self.hovered
    }

    /// Returns elapsed animation time in milliseconds, or `None` when settled at rest.
    pub fn time_ms(&self, motion: &LineMotion, now_ms: f64) -> Option<f64> {
        let start_ms = self.start_ms?;
        if motion.is_empty() || !now_ms.is_finite() || !start_ms.is_finite() {
            return None;
        }
        let elapsed_ms = (now_ms - start_ms).max(0.0);
        if motion.loops() {
            if !self.hovered
                && let Some(left_ms) = self.left_ms
                && now_ms >= self.loop_stop_ms(motion, left_ms - start_ms) + start_ms
            {
                return None;
            }
            return Some(elapsed_ms);
        }
        if elapsed_ms >= motion.span_ms() {
            None
        } else {
            Some(elapsed_ms)
        }
    }

    fn loop_stop_ms(&self, motion: &LineMotion, left_elapsed_ms: f64) -> f64 {
        let period_ms = motion.span_ms();
        if period_ms <= 0.0 || !left_elapsed_ms.is_finite() {
            return left_elapsed_ms.max(0.0);
        }
        let cycles = (left_elapsed_ms.max(1.0) / period_ms).ceil();
        let edge_ms = cycles * period_ms - LOOP_EXIT_TOLERANCE_MS;
        if left_elapsed_ms >= edge_ms {
            left_elapsed_ms
        } else {
            edge_ms
        }
    }

    pub fn is_running(&self, motion: &LineMotion, now_ms: f64) -> bool {
        self.time_ms(motion, now_ms).is_some()
    }

    /// Evaluates current time and resets internal timestamps to idle once converged.
    pub fn settle_if_done(&mut self, motion: &LineMotion, now_ms: f64) -> Option<f64> {
        let time = self.time_ms(motion, now_ms);
        if time.is_none() {
            self.start_ms = None;
            self.left_ms = None;
        }
        time
    }

    /// Handles pointer enter/leave on the parent row. Repeated identical states are no-ops.
    /// Suppresses starting hover playback when the host window is inactive.
    /// Returns `true` when hover or playback state changed.
    pub fn hover(
        &mut self,
        hovered: bool,
        motion: &LineMotion,
        now_ms: f64,
        reduce_motion: bool,
        window_active: bool,
    ) -> bool {
        if !window_active {
            if !self.hovered {
                return false;
            }
            self.hovered = false;
            if self.start_ms.is_some() && self.left_ms.is_none() && now_ms.is_finite() {
                self.left_ms = Some(now_ms);
            }
            return true;
        }
        if self.hovered == hovered {
            return false;
        }
        self.hovered = hovered;
        if hovered {
            self.left_ms = None;
            if reduce_motion || motion.is_empty() || !now_ms.is_finite() {
                return true;
            }
            if self.is_running(motion, now_ms) && motion.loops() {
                return true;
            }
            self.start_ms = Some(now_ms);
        } else {
            self.left_ms = Some(now_ms);
        }
        true
    }

    /// Converges active hover/looping playback cleanly when the window loses focus.
    pub fn on_window_deactivated(&mut self, motion: &LineMotion, now_ms: f64) -> bool {
        let mut changed = false;
        if self.hovered {
            self.hovered = false;
            changed = true;
        }
        if self.start_ms.is_some() && self.left_ms.is_none() && now_ms.is_finite() {
            self.left_ms = Some(now_ms);
            if motion.loops() {
                changed = true;
            }
        }
        changed
    }

    /// Resets playback origin when a slot switches to a different icon identity, while
    /// preserving the current pointer hover state.
    pub fn reset_motion_preserve_hover(&mut self) {
        self.start_ms = None;
        self.left_ms = None;
    }

    /// Plays the motion once from the start if not already running.
    /// Returns `true` if a new playback was started.
    pub fn play(&mut self, motion: &LineMotion, now_ms: f64, reduce_motion: bool) -> bool {
        if reduce_motion || motion.is_empty() || !now_ms.is_finite() {
            return false;
        }
        if self.is_running(motion, now_ms) {
            return false;
        }
        self.start_ms = Some(now_ms);
        if !self.hovered {
            self.left_ms = Some(now_ms);
        }
        true
    }

    pub fn cancel_for_reduced_motion(&mut self) {
        self.start_ms = None;
        self.left_ms = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kubai_icons::KubaiLineIcon;

    #[test]
    fn spring_math_handles_edge_inputs_without_nan_or_inf() {
        for bad_time in [-10.0, 0.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e6] {
            let imp = impulse(bad_time, 1.8, 0.42);
            let set = settle(bad_time, 2.2, 0.55);
            assert!(imp.is_finite(), "impulse non-finite for {bad_time}: {imp}");
            assert!(set.is_finite(), "settle non-finite for {bad_time}: {set}");
        }
        assert_eq!(impulse(0.0, 1.8, 0.42), 0.0);
        assert_eq!(settle(0.0, 2.2, 0.55), 1.0);
        assert!(impulse(0.15, 1.8, 0.42) > 0.5);
        assert!(settle(2.0, 2.2, 0.55).abs() < 1e-4);
        assert_eq!(impulse(0.2, 0.0, 0.5), 0.0);
        assert_eq!(impulse(0.2, 2.0, 1.0), 0.0);
        assert_eq!(settle(0.2, 2.0, 1.0), 0.0);
    }

    #[test]
    fn all_icons_rest_at_identity_animate_and_converge_to_zero_cpu() {
        for &icon in KubaiLineIcon::ALL {
            let motion = LineMotion::new(icon.def(), KubaiLineVariant::Outline);
            assert!(
                motion.span_ms() > 0.0,
                "{} should have positive span",
                icon.def().name
            );

            let rest_poses = motion.poses_at(None);
            assert!(
                rest_poses.iter().all(|(_, pose)| pose.is_identity()),
                "{} rest pose must be identity",
                icon.def().name
            );

            let has_motion = [0.15, 0.35, 0.55].into_iter().any(|fraction| {
                motion
                    .poses_at(Some(motion.span_ms() * fraction))
                    .iter()
                    .any(|(_, pose)| !pose.is_identity())
            });
            assert!(
                has_motion,
                "{} should animate across its motion span ({}ms)",
                icon.def().name,
                motion.span_ms()
            );
            let mid_ms = motion.span_ms() * 0.35;

            let mut playback = LinePlayback::default();
            assert!(playback.hover(true, &motion, 100.0, false, true));
            assert!(playback.is_running(&motion, 100.0 + mid_ms));

            assert!(
                !playback.hover(true, &motion, 100.0 + mid_ms, false, true),
                "repeated hover(true) must be a no-op"
            );

            if motion.loops() {
                assert!(playback.is_running(&motion, 100.0 + motion.span_ms() * 3.0));
                assert!(playback.hover(
                    false,
                    &motion,
                    100.0 + motion.span_ms() * 1.2,
                    false,
                    true
                ));
                let after_cycle = 100.0 + motion.span_ms() * 2.0 + 5.0;
                assert!(
                    playback.settle_if_done(&motion, after_cycle).is_none(),
                    "{} looping icon must stop cleanly after pointer leaves",
                    icon.def().name
                );
                assert!(!playback.is_running(&motion, after_cycle));
            } else {
                let after_span = 100.0 + motion.span_ms() + 1.0;
                assert!(
                    playback.settle_if_done(&motion, after_span).is_none(),
                    "{} one-shot icon must converge after span",
                    icon.def().name
                );
                assert!(!playback.is_running(&motion, after_span));
            }
        }
    }

    #[test]
    fn reduce_motion_never_starts_animation() {
        let motion = LineMotion::new(KubaiLineIcon::Settings.def(), KubaiLineVariant::Outline);
        let mut playback = LinePlayback::default();
        assert!(playback.hover(true, &motion, 50.0, true, true));
        assert!(playback.is_hovered());
        assert!(!playback.is_running(&motion, 100.0));
        assert!(!playback.play(&motion, 120.0, true));
    }

    #[test]
    fn inactive_window_suppresses_hover_and_converges_running_loop() {
        let globe = LineMotion::new(KubaiLineIcon::Globe.def(), KubaiLineVariant::Outline);
        let mut playback = LinePlayback::default();

        assert!(!playback.hover(true, &globe, 100.0, false, false));
        assert!(!playback.is_hovered());
        assert!(!playback.is_running(&globe, 150.0));

        assert!(playback.hover(true, &globe, 200.0, false, true));
        assert!(playback.is_running(&globe, 200.0 + globe.span_ms() * 2.0));

        assert!(playback.on_window_deactivated(&globe, 200.0 + globe.span_ms() * 2.2));
        assert!(!playback.is_hovered());
        let after_cycle = 200.0 + globe.span_ms() * 3.0 + 10.0;
        assert!(playback.settle_if_done(&globe, after_cycle).is_none());
        assert!(!playback.is_running(&globe, after_cycle));
    }

    #[test]
    fn icon_switch_reset_preserves_hover_and_restarts_from_zero() {
        let close_motion = LineMotion::new(
            KubaiLineIcon::PanelLeftClose.def(),
            KubaiLineVariant::Outline,
        );
        let open_motion = LineMotion::new(
            KubaiLineIcon::PanelLeftOpen.def(),
            KubaiLineVariant::Outline,
        );
        let mut playback = LinePlayback::default();

        assert!(playback.hover(true, &close_motion, 0.0, false, true));
        assert_eq!(playback.time_ms(&close_motion, 250.0), Some(250.0));

        playback.reset_motion_preserve_hover();
        assert!(playback.is_hovered());
        assert!(playback.play(&open_motion, 250.0, false));
        assert_eq!(playback.time_ms(&open_motion, 250.0), Some(0.0));
        assert_eq!(playback.time_ms(&open_motion, 350.0), Some(100.0));
    }
}
