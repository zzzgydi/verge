// [INPUT]: 依赖 appearance::tabular_nums、cell_ui::{TwExt, TypeStyle, style, weight} 与 gpui_kit 的 ShapedLine::paint / Window::with_element_opacity / canvas 文本与绘制原语。
// [OUTPUT]: 导出 NumberFlowState、FlowValue、NumericParts、RollDirection、SlotKey、render_number_flow 及缓动/包络纯函数 ease_out_quint、blur_envelope、edge_fade。
// [POS]: pages/home 的 120Hz 等宽 KPI 计数滚动引擎与零硬边孤立高斯字形绘制器，仅由 pages/home/telemetry.rs 调用。
// [PROTOCOL]: 变更时更新此头部，然后检查 GEMINI.md

//! Per-digit isolated optical-blur count transition for tabular KPI metrics (NumberFlow).
//!
//! Pure state & GPUI layout/paint helper with zero timers and 0% idle CPU/GPU: callers only
//! request animation frames while `sample(...)` reports active slots or cross-fades. Moving
//! glyphs are shaped once and painted in isolation through a normalized anisotropic multi-ring
//! Gaussian kernel (`ShapedLine::paint` + `Window::with_element_opacity`) inside a single
//! unclipped row-level `canvas`, eliminating framebuffer backdrop blur and all rectangular
//! hard-edge clipping artifacts.

use crate::appearance;
use cell_ui::{TwExt as _, TypeStyle, style, weight};
use gpui_kit::{
    AnyElement, App, Font, Hsla, IntoElement as _, ParentElement as _, Pixels, Point, ShapedLine,
    SharedString, Styled as _, TextAlign, TextRun, Window, canvas, div, point, px,
};
use std::collections::HashMap;
use std::sync::OnceLock;

pub const ROLL_DURATION_MS: f64 = 420.0;
pub const CROSSFADE_DURATION_MS: f64 = 240.0;
const ENTER_EXIT_SLIDE_RATIO: f32 = 0.48;
const TRAVEL_SCALE: f32 = 0.78;
const APERTURE_CUTOFF: f32 = 0.72;
const BLEED_X_PX: f32 = 12.0;
const BLEED_Y_PX: f32 = 16.0;
const BLUR_SIGMA_MIN: f32 = 2.1;
const BLUR_SIGMA_MAX: f32 = 3.8;
const BLUR_SIGMA_PRESENCE: f32 = 3.4;
const BLUR_SIGMA_CROSSFADE: f32 = 3.0;
const BLUR_REST_EPSILON: f32 = 0.05;
const BLUR_RAMP_SPAN: f32 = 0.45;
const KERNEL_SIGMA_X_SCALE: f32 = 0.42;
const KERNEL_SIGMA_Y_SCALE: f32 = 1.35;
const KERNEL_OPACITY_BOOST: f32 = 0.34;
const OPACITY_EPSILON: f32 = 0.002;
const TAP_ALPHA_MIN: f32 = 0.003;
const DIGITS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];

/// 17-tap concentric Gaussian sample coordinates `(ux, uy)` in unit sigma space:
/// center (1) + inner hex ring at `r = 0.55` (6) + outer octagonal ring at `r = 1.10` (8)
/// + vertical motion-feather caps at `r = 1.55` (2).
const KERNEL_TAPS: [(f32, f32); 17] = [
    (0.0, 0.0),
    // Inner hexagonal ring (r = 0.55, aligned to vertical motion spine).
    (0.0, 0.55),
    (0.0, -0.55),
    (0.476_313_97, 0.275),
    (-0.476_313_97, 0.275),
    (0.476_313_97, -0.275),
    (-0.476_313_97, -0.275),
    // Outer octagonal ring (r = 1.10).
    (1.10, 0.0),
    (-1.10, 0.0),
    (0.0, 1.10),
    (0.0, -1.10),
    (0.777_817_46, 0.777_817_46),
    (-0.777_817_46, 0.777_817_46),
    (0.777_817_46, -0.777_817_46),
    (-0.777_817_46, -0.777_817_46),
    // Vertical motion-blur feather caps (r = 1.55).
    (0.0, 1.55),
    (0.0, -1.55),
];

fn gaussian_kernel() -> &'static [(f32, f32, f32); 17] {
    static KERNEL: OnceLock<[(f32, f32, f32); 17]> = OnceLock::new();
    KERNEL.get_or_init(|| {
        let mut raw = [(0.0f32, 0.0f32, 0.0f32); 17];
        let mut weight_sum = 0.0f32;
        for (slot, &(ux, uy)) in raw.iter_mut().zip(KERNEL_TAPS.iter()) {
            let r2 = ux * ux + uy * uy;
            let w = (-0.5 * r2).exp();
            *slot = (ux, uy, w);
            weight_sum += w;
        }
        for slot in &mut raw {
            slot.2 /= weight_sum;
        }
        raw
    })
}

/// Smooth deceleration curve matching NumberFlow's brisk launch and gentle landing.
pub fn ease_out_quint(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv * inv * inv
}

fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

/// Asymmetric optical focus-pull bell (`0.0 -> 1.0 -> 0.0`): surges rapidly with launch
/// velocity, peaks near `t ~= 0.28`, and resolves cleanly to `0.0` by `t = 0.92` so each
/// arriving digit snaps into razor-sharp focus right as it lands.
pub fn blur_envelope(t: f32) -> f32 {
    let x = (t / 0.92).clamp(0.0, 1.0);
    if x <= 0.0 || x >= 1.0 {
        return 0.0;
    }
    let warped = x.powf(0.68);
    (std::f32::consts::PI * warped)
        .sin()
        .max(0.0)
        .powf(1.25)
        .clamp(0.0, 1.0)
}

/// Soft vertical cylindrical aperture roll-off (`1.0` at center -> exact `0.0` at `|offset_ratio| >= 0.72`).
/// Reaches zero strictly inside the unclipped vertical bleed zone so neither glyph ink nor
/// Gaussian blur tails ever touch a clip boundary.
pub fn edge_fade(offset_ratio: f32) -> f32 {
    let normalized = (offset_ratio.abs() / APERTURE_CUTOFF).clamp(0.0, 1.0);
    if normalized >= 1.0 {
        return 0.0;
    }
    let smooth = normalized * normalized * (3.0 - 2.0 * normalized);
    (1.0 - smooth).clamp(0.0, 1.0).powf(1.15)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RollDirection {
    /// Numeric value increased: old digits exit upward, new digits enter from below.
    Up,
    /// Numeric value decreased: old digits exit downward, new digits enter from above.
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SlotKey {
    Sign,
    /// Integer digit at `10^place` (`0` = ones, `1` = tens, `2` = hundreds, ...).
    Int(u16),
    Decimal,
    /// Fractional digit at `10^-(index + 1)` (`0` = tenths, `1` = hundredths, ...).
    Frac(u16),
}

fn visual_order(key: SlotKey) -> (u8, i32) {
    match key {
        SlotKey::Sign => (0, 0),
        SlotKey::Int(place) => (1, -(place as i32)),
        SlotKey::Decimal => (2, 0),
        SlotKey::Frac(index) => (3, index as i32),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NumericParts {
    pub negative: bool,
    pub int_digits: Vec<u8>,
    pub frac_digits: Vec<u8>,
    pub suffix: String,
    pub magnitude: f64,
}

impl NumericParts {
    fn slots(&self) -> Vec<(SlotKey, u8)> {
        let mut result = Vec::with_capacity(
            usize::from(self.negative)
                + self.int_digits.len()
                + usize::from(!self.frac_digits.is_empty())
                + self.frac_digits.len(),
        );
        if self.negative {
            result.push((SlotKey::Sign, 0));
        }
        let int_len = self.int_digits.len();
        for (index, &digit) in self.int_digits.iter().enumerate() {
            let place = (int_len - 1 - index) as u16;
            result.push((SlotKey::Int(place), digit));
        }
        if !self.frac_digits.is_empty() {
            result.push((SlotKey::Decimal, 0));
            for (index, &digit) in self.frac_digits.iter().enumerate() {
                result.push((SlotKey::Frac(index as u16), digit));
            }
        }
        result
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum FlowValue {
    Numeric(NumericParts),
    Text(String),
}

impl FlowValue {
    #[cfg(test)]
    pub fn parse(display: &str) -> Self {
        Self::parse_with_magnitude(display, None)
    }

    pub fn parse_with_magnitude(display: &str, magnitude_override: Option<f64>) -> Self {
        let bytes = display.as_bytes();
        if bytes.is_empty() {
            return Self::Text(String::new());
        }
        let mut cursor = 0usize;
        let negative = if bytes[0] == b'-' && bytes.get(1).is_some_and(u8::is_ascii_digit) {
            cursor = 1;
            true
        } else {
            false
        };
        let int_start = cursor;
        while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
            cursor += 1;
        }
        if cursor == int_start {
            return Self::Text(display.to_owned());
        }
        let int_digits: Vec<u8> = bytes[int_start..cursor]
            .iter()
            .map(|byte| byte - b'0')
            .collect();

        let mut frac_digits = Vec::new();
        if bytes.get(cursor) == Some(&b'.') && bytes.get(cursor + 1).is_some_and(u8::is_ascii_digit)
        {
            cursor += 1;
            let frac_start = cursor;
            while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
                cursor += 1;
            }
            frac_digits = bytes[frac_start..cursor]
                .iter()
                .map(|byte| byte - b'0')
                .collect();
        }

        let numeric_str = &display[..cursor];
        let suffix = display[cursor..].to_owned();
        let magnitude = match magnitude_override.filter(|value| value.is_finite()) {
            Some(value) => value,
            None => numeric_str.parse::<f64>().unwrap_or(0.0) * unit_scale(&suffix),
        };

        Self::Numeric(NumericParts {
            negative,
            int_digits,
            frac_digits,
            suffix,
            magnitude,
        })
    }
}

fn unit_scale(suffix: &str) -> f64 {
    match suffix.trim() {
        "KB/s" | "KB" => 1024.0,
        "MB/s" | "MB" => 1024.0 * 1024.0,
        "GB/s" | "GB" => 1024.0 * 1024.0 * 1024.0,
        "TB/s" | "TB" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => 1.0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlotPresence {
    Present,
    Entering,
    Exiting,
}

#[derive(Clone, Debug)]
struct SlotAnim {
    key: SlotKey,
    from_pos: f32,
    to_pos: f32,
    current_pos: f32,
    from_presence: f32,
    to_presence: f32,
    current_presence: f32,
    from_slide: f32,
    to_slide: f32,
    current_slide: f32,
    peak_blur_sigma: f32,
    current_blur_sigma: f32,
    presence: SlotPresence,
    started_at_ms: f64,
    duration_ms: f64,
    animating: bool,
}

impl SlotAnim {
    fn settled(key: SlotKey, digit: u8) -> Self {
        let pos = f32::from(digit);
        Self {
            key,
            from_pos: pos,
            to_pos: pos,
            current_pos: pos,
            from_presence: 1.0,
            to_presence: 1.0,
            current_presence: 1.0,
            from_slide: 0.0,
            to_slide: 0.0,
            current_slide: 0.0,
            peak_blur_sigma: 0.0,
            current_blur_sigma: 0.0,
            presence: SlotPresence::Present,
            started_at_ms: 0.0,
            duration_ms: 0.0,
            animating: false,
        }
    }

    fn entering(key: SlotKey, digit: u8, direction: RollDirection, now_ms: f64) -> Self {
        let pos = f32::from(digit);
        let enter_slide = match direction {
            RollDirection::Up => ENTER_EXIT_SLIDE_RATIO,
            RollDirection::Down => -ENTER_EXIT_SLIDE_RATIO,
        };
        Self {
            key,
            from_pos: pos,
            to_pos: pos,
            current_pos: pos,
            from_presence: 0.0,
            to_presence: 1.0,
            current_presence: 0.0,
            from_slide: enter_slide,
            to_slide: 0.0,
            current_slide: enter_slide,
            peak_blur_sigma: BLUR_SIGMA_PRESENCE,
            current_blur_sigma: 0.0,
            presence: SlotPresence::Entering,
            started_at_ms: now_ms,
            duration_ms: ROLL_DURATION_MS,
            animating: true,
        }
    }

    fn is_digit(&self) -> bool {
        matches!(self.key, SlotKey::Int(_) | SlotKey::Frac(_))
    }
}

#[derive(Clone, Debug)]
struct TextCrossFade {
    from: String,
    to: String,
    started_at_ms: f64,
    duration_ms: f64,
    progress: f32,
    blur_sigma: f32,
}

impl TextCrossFade {
    fn new(from: String, to: String, now_ms: f64) -> Self {
        Self {
            from,
            to,
            started_at_ms: now_ms,
            duration_ms: CROSSFADE_DURATION_MS,
            progress: 0.0,
            blur_sigma: 0.0,
        }
    }

    fn sample(&mut self, now_ms: f64) -> bool {
        let elapsed = (now_ms - self.started_at_ms).max(0.0);
        let t = if self.duration_ms <= 0.0 {
            1.0
        } else {
            (elapsed / self.duration_ms).clamp(0.0, 1.0) as f32
        };
        if t >= 1.0 {
            self.progress = 1.0;
            self.blur_sigma = 0.0;
            return false;
        }
        self.progress = ease_out_cubic(t);
        self.blur_sigma = BLUR_SIGMA_CROSSFADE * blur_envelope(t);
        true
    }
}

/// Retained transition state for one numeric/status KPI display.
#[derive(Clone, Debug)]
pub struct NumberFlowState {
    initialized: bool,
    target_display: String,
    target: FlowValue,
    slots: Vec<SlotAnim>,
    suffix_fade: Option<TextCrossFade>,
    mode_fade: Option<TextCrossFade>,
    #[cfg(test)]
    last_direction: Option<RollDirection>,
}

impl Default for NumberFlowState {
    fn default() -> Self {
        Self::new()
    }
}

impl NumberFlowState {
    pub fn new() -> Self {
        Self {
            initialized: false,
            target_display: String::new(),
            target: FlowValue::Text(String::new()),
            slots: Vec::new(),
            suffix_fade: None,
            mode_fade: None,
            #[cfg(test)]
            last_direction: None,
        }
    }

    pub fn is_animating(&self) -> bool {
        self.slots.iter().any(|slot| slot.animating)
            || self.suffix_fade.is_some()
            || self.mode_fade.is_some()
    }

    /// Immediately settles all slots and cross-fades to the target value.
    /// Returns `true` if any active transition was cleared.
    pub fn snap_to_target(&mut self) -> bool {
        let was_animating = self.is_animating();
        self.suffix_fade = None;
        self.mode_fade = None;
        match &self.target {
            FlowValue::Numeric(parts) => {
                self.slots = parts
                    .slots()
                    .into_iter()
                    .map(|(key, digit)| SlotAnim::settled(key, digit))
                    .collect();
            }
            FlowValue::Text(_) => {
                self.slots.clear();
            }
        }
        was_animating
    }

    /// Updates the target display string and physical magnitude.
    ///
    /// - First call initializes statically with zero animation.
    /// - Identical display text updates stored magnitude silently without re-triggering.
    /// - When `animate == false` (e.g., `reduce_motion`, inactive window, off-Home), snaps immediately.
    pub fn set_target(
        &mut self,
        display: &str,
        magnitude_override: Option<f64>,
        now_ms: f64,
        animate: bool,
    ) {
        let next = FlowValue::parse_with_magnitude(display, magnitude_override);
        if !self.initialized {
            self.initialized = true;
            self.target_display = display.to_owned();
            self.target = next;
            self.snap_to_target();
            return;
        }
        if self.target_display == display {
            if let (FlowValue::Numeric(current), FlowValue::Numeric(updated)) =
                (&mut self.target, &next)
            {
                current.magnitude = updated.magnitude;
            }
            if !animate {
                self.snap_to_target();
            }
            return;
        }

        if !animate {
            self.target_display = display.to_owned();
            self.target = next;
            self.snap_to_target();
            return;
        }

        // Sample current in-flight visual state before retargeting so interruptions stay continuous.
        self.sample(now_ms, false);

        let old_display = std::mem::replace(&mut self.target_display, display.to_owned());
        let old_value = std::mem::replace(&mut self.target, next.clone());

        match (old_value, next) {
            (FlowValue::Numeric(old_parts), FlowValue::Numeric(new_parts)) => {
                let direction = if new_parts.magnitude < old_parts.magnitude {
                    RollDirection::Down
                } else {
                    RollDirection::Up
                };
                #[cfg(test)]
                {
                    self.last_direction = Some(direction);
                }
                self.mode_fade = None;
                self.retarget_numeric_slots(&new_parts, direction, now_ms);
                if old_parts.suffix != new_parts.suffix {
                    self.suffix_fade = Some(TextCrossFade::new(
                        old_parts.suffix,
                        new_parts.suffix,
                        now_ms,
                    ));
                }
            }
            (_, FlowValue::Numeric(new_parts)) => {
                self.suffix_fade = None;
                self.slots = new_parts
                    .slots()
                    .into_iter()
                    .map(|(key, digit)| SlotAnim::settled(key, digit))
                    .collect();
                self.mode_fade = Some(TextCrossFade::new(
                    old_display,
                    self.target_display.clone(),
                    now_ms,
                ));
            }
            (_, FlowValue::Text(_)) => {
                self.suffix_fade = None;
                self.slots.clear();
                self.mode_fade = Some(TextCrossFade::new(
                    old_display,
                    self.target_display.clone(),
                    now_ms,
                ));
            }
        }
    }

    fn retarget_numeric_slots(
        &mut self,
        new_parts: &NumericParts,
        direction: RollDirection,
        now_ms: f64,
    ) {
        let mut existing: HashMap<SlotKey, SlotAnim> =
            self.slots.drain(..).map(|slot| (slot.key, slot)).collect();
        let mut next_slots = Vec::with_capacity(existing.len().max(new_parts.slots().len()));

        for (key, digit) in new_parts.slots() {
            if let Some(mut slot) = existing.remove(&key) {
                let target_digit = f32::from(digit);
                let mut changed = false;
                if slot.is_digit() {
                    let start = slot.current_pos.rem_euclid(10.0);
                    let circular_dist = {
                        let diff = (start - target_digit).abs();
                        diff.min(10.0 - diff)
                    };
                    if circular_dist < 0.001 && slot.presence == SlotPresence::Present {
                        slot.from_pos = target_digit;
                        slot.to_pos = target_digit;
                        slot.current_pos = target_digit;
                    } else {
                        let delta = match direction {
                            RollDirection::Up => (target_digit - start).rem_euclid(10.0),
                            RollDirection::Down => (start - target_digit).rem_euclid(10.0),
                        };
                        let to_pos = if delta < 0.001 {
                            start
                        } else {
                            match direction {
                                RollDirection::Up => start + delta,
                                RollDirection::Down => start - delta,
                            }
                        };
                        slot.from_pos = start;
                        slot.current_pos = start;
                        slot.to_pos = to_pos;
                        changed |= (to_pos - start).abs() >= 0.001;
                    }
                }
                if slot.current_presence < 0.999 || slot.current_slide.abs() > 0.001 {
                    slot.from_presence = slot.current_presence;
                    slot.to_presence = 1.0;
                    slot.from_slide = slot.current_slide;
                    slot.to_slide = 0.0;
                    slot.presence = SlotPresence::Present;
                    changed = true;
                } else {
                    slot.from_presence = 1.0;
                    slot.to_presence = 1.0;
                    slot.current_presence = 1.0;
                    slot.from_slide = 0.0;
                    slot.to_slide = 0.0;
                    slot.current_slide = 0.0;
                    slot.presence = SlotPresence::Present;
                }
                if changed {
                    let travel = (slot.to_pos - slot.from_pos).abs();
                    let presence_delta = (slot.to_presence - slot.from_presence).abs();
                    let travel_sigma = if travel >= 0.001 {
                        (BLUR_SIGMA_MIN + (travel.min(6.0) - 1.0).max(0.0) * 0.34)
                            .clamp(BLUR_SIGMA_MIN, BLUR_SIGMA_MAX)
                    } else {
                        0.0
                    };
                    let presence_sigma = if presence_delta > 0.01 {
                        BLUR_SIGMA_PRESENCE
                    } else {
                        0.0
                    };
                    slot.peak_blur_sigma = travel_sigma.max(presence_sigma);
                    slot.started_at_ms = now_ms;
                    slot.duration_ms = ROLL_DURATION_MS;
                    slot.animating = true;
                } else {
                    slot.peak_blur_sigma = 0.0;
                    slot.current_blur_sigma = 0.0;
                    slot.animating = false;
                }
                next_slots.push(slot);
            } else {
                next_slots.push(SlotAnim::entering(key, digit, direction, now_ms));
            }
        }

        let exit_slide = match direction {
            RollDirection::Up => -ENTER_EXIT_SLIDE_RATIO,
            RollDirection::Down => ENTER_EXIT_SLIDE_RATIO,
        };
        for (_, mut slot) in existing {
            if slot.current_presence <= 0.001 {
                continue;
            }
            let frozen_pos = slot.current_pos.rem_euclid(10.0);
            slot.from_pos = frozen_pos;
            slot.to_pos = frozen_pos;
            slot.current_pos = frozen_pos;
            slot.from_presence = slot.current_presence;
            slot.to_presence = 0.0;
            slot.from_slide = slot.current_slide;
            slot.to_slide = exit_slide;
            slot.peak_blur_sigma = BLUR_SIGMA_PRESENCE;
            slot.presence = SlotPresence::Exiting;
            slot.started_at_ms = now_ms;
            slot.duration_ms = ROLL_DURATION_MS;
            slot.animating = true;
            next_slots.push(slot);
        }

        next_slots.sort_by_key(|slot| visual_order(slot.key));
        self.slots = next_slots;
    }

    /// Advances animations to `now_ms`. Returns `true` iff more frames are required.
    pub fn sample(&mut self, now_ms: f64, reduce_motion: bool) -> bool {
        if reduce_motion {
            self.snap_to_target();
            return false;
        }

        let mut active = false;
        for slot in &mut self.slots {
            if !slot.animating {
                continue;
            }
            let elapsed = (now_ms - slot.started_at_ms).max(0.0);
            let t = if slot.duration_ms <= 0.0 {
                1.0
            } else {
                (elapsed / slot.duration_ms).clamp(0.0, 1.0) as f32
            };
            if t >= 1.0 {
                let settled_pos = slot.to_pos.rem_euclid(10.0);
                slot.current_pos = settled_pos;
                slot.from_pos = settled_pos;
                slot.to_pos = settled_pos;
                slot.current_presence = slot.to_presence;
                slot.from_presence = slot.to_presence;
                slot.current_slide = slot.to_slide;
                slot.from_slide = slot.to_slide;
                slot.peak_blur_sigma = 0.0;
                slot.current_blur_sigma = 0.0;
                slot.animating = false;
                if slot.presence == SlotPresence::Entering {
                    slot.presence = SlotPresence::Present;
                }
            } else {
                let eased = ease_out_quint(t);
                slot.current_pos = slot.from_pos + (slot.to_pos - slot.from_pos) * eased;
                slot.current_presence =
                    slot.from_presence + (slot.to_presence - slot.from_presence) * eased;
                slot.current_slide = slot.from_slide + (slot.to_slide - slot.from_slide) * eased;
                slot.current_blur_sigma = slot.peak_blur_sigma * blur_envelope(t);
                active = true;
            }
        }
        self.slots
            .retain(|slot| !(slot.presence == SlotPresence::Exiting && !slot.animating));

        if let Some(fade) = self.suffix_fade.as_mut() {
            if fade.sample(now_ms) {
                active = true;
            } else {
                self.suffix_fade = None;
            }
        }

        if let Some(fade) = self.mode_fade.as_mut() {
            if fade.sample(now_ms) {
                active = true;
            } else {
                self.mode_fade = None;
            }
        }

        active
    }

    #[cfg(test)]
    pub(crate) fn target_display(&self) -> &str {
        &self.target_display
    }

    #[cfg(test)]
    pub(crate) fn slot_keys(&self) -> Vec<SlotKey> {
        self.slots.iter().map(|slot| slot.key).collect()
    }

    #[cfg(test)]
    pub(crate) fn slot_pos(&self, key: SlotKey) -> Option<f32> {
        self.slots
            .iter()
            .find(|slot| slot.key == key)
            .map(|slot| slot.current_pos)
    }

    #[cfg(test)]
    pub(crate) fn slot_animating(&self, key: SlotKey) -> Option<bool> {
        self.slots
            .iter()
            .find(|slot| slot.key == key)
            .map(|slot| slot.animating)
    }

    #[cfg(test)]
    pub(crate) fn is_suffix_fading(&self) -> bool {
        self.suffix_fade.is_some()
    }

    #[cfg(test)]
    pub(crate) fn is_mode_fading(&self) -> bool {
        self.mode_fade.is_some()
    }

    #[cfg(test)]
    pub(crate) fn slot_blur_sigma(&self, key: SlotKey) -> Option<f32> {
        self.slots
            .iter()
            .find(|slot| slot.key == key)
            .map(|slot| slot.current_blur_sigma)
    }

    #[cfg(test)]
    pub(crate) fn last_direction(&self) -> Option<RollDirection> {
        self.last_direction
    }
}

#[derive(Clone, Copy)]
struct GlyphMetrics {
    digit_width: f32,
    decimal_width: f32,
    sign_width: f32,
}

fn flow_type_style(font_size: Pixels, line_height: Pixels) -> TypeStyle {
    TypeStyle {
        size: f32::from(font_size),
        line: f32::from(line_height),
        ..style::PAGE.tabular()
    }
}

fn flow_font(font_family: SharedString, window: &Window) -> Font {
    Font {
        family: font_family,
        features: appearance::tabular_nums(),
        fallbacks: window.text_style().font_fallbacks,
        weight: weight::REGULAR,
        ..Default::default()
    }
}

impl GlyphMetrics {
    fn measure(font: &Font, font_size: Pixels, window: &Window) -> Self {
        let measure_char = |text: &'static str, fallback_ratio: f32| -> f32 {
            let run = TextRun {
                len: text.len(),
                font: font.clone(),
                ..Default::default()
            };
            let measured = f32::from(
                window
                    .text_system()
                    .shape_line(text.into(), font_size, &[run], None)
                    .width(),
            );
            if measured > 0.5 {
                measured
            } else {
                f32::from(font_size) * fallback_ratio
            }
        };
        let digit_width = measure_char("0", 0.60).max(measure_char("8", 0.60));
        let decimal_width = measure_char(".", 0.34);
        let sign_width = measure_char("-", 0.55);
        Self {
            digit_width,
            decimal_width,
            sign_width,
        }
    }
}

struct GlyphOp {
    text: SharedString,
    slot_x: f32,
    center_in_width: Option<f32>,
    offset_y: f32,
    opacity: f32,
    blur_sigma: f32,
}

struct PreparedGlyph {
    shaped: ShapedLine,
    origin_offset: Point<Pixels>,
    opacity: f32,
    blur_sigma: f32,
}

/// Renders a `NumberFlowState` using the caller's theme font, sizing, and semantic color.
pub fn render_number_flow(
    state: &NumberFlowState,
    font_family: SharedString,
    font_size: Pixels,
    line_height: Pixels,
    color: Hsla,
    window: &Window,
) -> AnyElement {
    let line_h = f32::from(line_height);

    if let Some(fade) = &state.mode_fade {
        let font = flow_font(font_family, window);
        let slide_px = line_h * 0.16;
        let mut ops = Vec::with_capacity(state.slots.len() + 3);
        push_glyph_op(
            &mut ops,
            SharedString::from(fade.from.clone()),
            0.0,
            None,
            -fade.progress * slide_px,
            1.0 - fade.progress,
            fade.blur_sigma,
        );
        match &state.target {
            FlowValue::Numeric(parts) => {
                let glyphs = GlyphMetrics::measure(&font, font_size, window);
                for mut op in collect_numeric_ops(state, parts, glyphs, line_h) {
                    op.offset_y += (1.0 - fade.progress) * slide_px;
                    op.opacity = (op.opacity * fade.progress).clamp(0.0, 1.0);
                    op.blur_sigma = op.blur_sigma.max(fade.blur_sigma);
                    if op.opacity > OPACITY_EPSILON {
                        ops.push(op);
                    }
                }
            }
            FlowValue::Text(text) => {
                push_glyph_op(
                    &mut ops,
                    SharedString::from(text.clone()),
                    0.0,
                    None,
                    (1.0 - fade.progress) * slide_px,
                    fade.progress,
                    fade.blur_sigma,
                );
            }
        }
        return render_glyph_canvas(ops, font, font_size, line_height, color);
    }

    match &state.target {
        FlowValue::Text(text) => div()
            .min_w_0()
            .w_full()
            .h(line_height)
            .font_family(font_family)
            .type_style(flow_type_style(font_size, line_height))
            .truncate()
            .text_color(color)
            .child(text.clone())
            .into_any_element(),
        FlowValue::Numeric(parts) => {
            let font = flow_font(font_family, window);
            let glyphs = GlyphMetrics::measure(&font, font_size, window);
            let ops = collect_numeric_ops(state, parts, glyphs, line_h);
            render_glyph_canvas(ops, font, font_size, line_height, color)
        }
    }
}

fn push_glyph_op(
    ops: &mut Vec<GlyphOp>,
    text: SharedString,
    slot_x: f32,
    center_in_width: Option<f32>,
    offset_y: f32,
    opacity: f32,
    blur_sigma: f32,
) {
    let opacity = opacity.clamp(0.0, 1.0);
    if text.is_empty() || opacity <= OPACITY_EPSILON {
        return;
    }
    ops.push(GlyphOp {
        text,
        slot_x,
        center_in_width,
        offset_y,
        opacity,
        blur_sigma: blur_sigma.max(0.0),
    });
}

fn collect_numeric_ops(
    state: &NumberFlowState,
    parts: &NumericParts,
    glyphs: GlyphMetrics,
    line_h: f32,
) -> Vec<GlyphOp> {
    let mut ops = Vec::with_capacity(state.slots.len() * 2 + 2);
    let mut cursor_x = 0.0f32;

    for slot in &state.slots {
        let base_width = match slot.key {
            SlotKey::Int(_) | SlotKey::Frac(_) => glyphs.digit_width,
            SlotKey::Decimal => glyphs.decimal_width,
            SlotKey::Sign => glyphs.sign_width,
        };
        let slot_width = (base_width * slot.current_presence).max(0.0);
        if slot_width < 0.1 && slot.current_presence < 0.01 {
            continue;
        }

        let blur_sigma = slot.current_blur_sigma;

        match slot.key {
            SlotKey::Sign | SlotKey::Decimal => {
                let ch = if slot.key == SlotKey::Sign { "-" } else { "." };
                let alpha = slot.current_presence * edge_fade(slot.current_slide);
                push_glyph_op(
                    &mut ops,
                    SharedString::new_static(ch),
                    cursor_x,
                    Some(slot_width),
                    slot.current_slide * line_h * TRAVEL_SCALE,
                    alpha,
                    blur_sigma,
                );
            }
            SlotKey::Int(_) | SlotKey::Frac(_) => {
                let pos = slot.current_pos;
                let lower = pos.floor();
                let frac = pos - lower;
                let digit_a = (lower.rem_euclid(10.0) as usize).min(9);
                let digit_b = (digit_a + 1) % 10;

                if frac < 0.001 {
                    let alpha = slot.current_presence * edge_fade(slot.current_slide);
                    push_glyph_op(
                        &mut ops,
                        SharedString::new_static(DIGITS[digit_a]),
                        cursor_x,
                        Some(slot_width),
                        slot.current_slide * line_h * TRAVEL_SCALE,
                        alpha,
                        blur_sigma,
                    );
                } else if frac > 0.999 {
                    let alpha = slot.current_presence * edge_fade(slot.current_slide);
                    push_glyph_op(
                        &mut ops,
                        SharedString::new_static(DIGITS[digit_b]),
                        cursor_x,
                        Some(slot_width),
                        slot.current_slide * line_h * TRAVEL_SCALE,
                        alpha,
                        blur_sigma,
                    );
                } else {
                    let offset_a = -frac + slot.current_slide;
                    let offset_b = (1.0 - frac) + slot.current_slide;
                    let alpha_a = slot.current_presence * edge_fade(offset_a);
                    let alpha_b = slot.current_presence * edge_fade(offset_b);
                    push_glyph_op(
                        &mut ops,
                        SharedString::new_static(DIGITS[digit_a]),
                        cursor_x,
                        Some(slot_width),
                        offset_a * line_h * TRAVEL_SCALE,
                        alpha_a,
                        blur_sigma,
                    );
                    push_glyph_op(
                        &mut ops,
                        SharedString::new_static(DIGITS[digit_b]),
                        cursor_x,
                        Some(slot_width),
                        offset_b * line_h * TRAVEL_SCALE,
                        alpha_b,
                        blur_sigma,
                    );
                }
            }
        }
        cursor_x += slot_width;
    }

    if let Some(fade) = &state.suffix_fade {
        let slide_px = line_h * 0.14;
        push_glyph_op(
            &mut ops,
            SharedString::from(fade.to.clone()),
            cursor_x,
            None,
            (1.0 - fade.progress) * slide_px,
            fade.progress,
            fade.blur_sigma,
        );
        push_glyph_op(
            &mut ops,
            SharedString::from(fade.from.clone()),
            cursor_x,
            None,
            -fade.progress * slide_px,
            1.0 - fade.progress,
            fade.blur_sigma,
        );
    } else if !parts.suffix.is_empty() {
        push_glyph_op(
            &mut ops,
            SharedString::from(parts.suffix.clone()),
            cursor_x,
            None,
            0.0,
            1.0,
            0.0,
        );
    }

    ops
}

/// Paints all glyphs for one KPI row inside a single unclipped `canvas` with generous
/// horizontal (`±12px`) and vertical (`±16px`) bleed while preserving strict `line_height`
/// layout geometry. Each moving glyph is blurred in isolation through the 17-tap analytical
/// anisotropic Gaussian kernel with zero framebuffer blur and zero neighbor bleed.
fn render_glyph_canvas(
    ops: Vec<GlyphOp>,
    font: Font,
    font_size: Pixels,
    line_height: Pixels,
    color: Hsla,
) -> AnyElement {
    div()
        .relative()
        .min_w_0()
        .w_full()
        .h(line_height)
        .child(
            canvas(
                move |_bounds, window, _cx| {
                    let mut prepared = Vec::with_capacity(ops.len());
                    for op in ops {
                        let run = TextRun {
                            len: op.text.len(),
                            font: font.clone(),
                            color,
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let shaped = window
                            .text_system()
                            .shape_line(op.text, font_size, &[run], None);
                        let x = match op.center_in_width {
                            Some(width) => op.slot_x + (width - f32::from(shaped.width())) * 0.5,
                            None => op.slot_x,
                        };
                        prepared.push(PreparedGlyph {
                            shaped,
                            origin_offset: point(px(x), px(op.offset_y)),
                            opacity: op.opacity,
                            blur_sigma: op.blur_sigma,
                        });
                    }
                    prepared
                },
                move |bounds, prepared, window, cx| {
                    let reduce_motion = cx.reduce_motion();
                    let row_origin = point(
                        bounds.origin.x + px(BLEED_X_PX),
                        bounds.origin.y + px(BLEED_Y_PX),
                    );
                    for glyph in &prepared {
                        paint_isolated_gaussian_glyph(
                            glyph,
                            row_origin,
                            line_height,
                            reduce_motion,
                            window,
                            cx,
                        );
                    }
                },
            )
            .absolute()
            .top(px(-BLEED_Y_PX))
            .bottom(px(-BLEED_Y_PX))
            .left(px(-BLEED_X_PX))
            .right(px(-BLEED_X_PX)),
        )
        .into_any_element()
}

fn paint_isolated_gaussian_glyph(
    glyph: &PreparedGlyph,
    row_origin: Point<Pixels>,
    line_height: Pixels,
    reduce_motion: bool,
    window: &mut Window,
    cx: &mut App,
) {
    if glyph.opacity <= OPACITY_EPSILON {
        return;
    }
    let base_origin = point(
        row_origin.x + glyph.origin_offset.x,
        row_origin.y + glyph.origin_offset.y,
    );
    let effective_sigma = if reduce_motion { 0.0 } else { glyph.blur_sigma };

    if effective_sigma <= BLUR_REST_EPSILON {
        let opacity_arg = (glyph.opacity < 0.999).then_some(glyph.opacity);
        window.with_element_opacity(opacity_arg, |window| {
            let _ = glyph.shaped.paint(
                base_origin,
                line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        });
        return;
    }

    let ramp = ((effective_sigma - BLUR_REST_EPSILON) / BLUR_RAMP_SPAN).clamp(0.0, 1.0);
    let blend = ramp * ramp * (3.0 - 2.0 * ramp);
    let sigma_x = effective_sigma * KERNEL_SIGMA_X_SCALE;
    let sigma_y = effective_sigma * KERNEL_SIGMA_Y_SCALE;
    let boost = 1.0 + KERNEL_OPACITY_BOOST * blend;
    let kernel = gaussian_kernel();

    for (index, &(ux, uy, base_weight)) in kernel.iter().enumerate() {
        let weight = if index == 0 {
            (1.0 - blend) + blend * base_weight
        } else {
            blend * base_weight
        };
        let tap_alpha = (glyph.opacity * weight * boost).min(1.0);
        if tap_alpha < TAP_ALPHA_MIN {
            continue;
        }
        let tap_origin = point(
            base_origin.x + px(ux * sigma_x),
            base_origin.y + px(uy * sigma_y),
        );
        window.with_element_opacity(Some(tap_alpha), |window| {
            let _ = glyph.shaped.paint(
                tap_origin,
                line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rates_latency_connections_and_non_numeric_states() {
        assert_eq!(
            FlowValue::parse("58.8 KB/s"),
            FlowValue::Numeric(NumericParts {
                negative: false,
                int_digits: vec![5, 8],
                frac_digits: vec![8],
                suffix: " KB/s".into(),
                magnitude: 58.8 * 1024.0,
            })
        );
        assert_eq!(
            FlowValue::parse("0 B/s"),
            FlowValue::Numeric(NumericParts {
                negative: false,
                int_digits: vec![0],
                frac_digits: Vec::new(),
                suffix: " B/s".into(),
                magnitude: 0.0,
            })
        );
        assert_eq!(
            FlowValue::parse("345 ms"),
            FlowValue::Numeric(NumericParts {
                negative: false,
                int_digits: vec![3, 4, 5],
                frac_digits: Vec::new(),
                suffix: " ms".into(),
                magnitude: 345.0,
            })
        );
        assert_eq!(
            FlowValue::parse("56"),
            FlowValue::Numeric(NumericParts {
                negative: false,
                int_digits: vec![5, 6],
                frac_digits: Vec::new(),
                suffix: String::new(),
                magnitude: 56.0,
            })
        );
        for text in ["—", "超时", "直连", "Timeout", "Direct"] {
            assert_eq!(FlowValue::parse(text), FlowValue::Text(text.into()));
        }
    }

    #[test]
    fn first_mount_and_identical_updates_do_not_animate() {
        let mut flow = NumberFlowState::new();
        flow.set_target("58.8 KB/s", Some(60_211.0), 0.0, true);
        assert!(!flow.is_animating());
        assert!(!flow.sample(16.0, false));

        // Minor raw byte delta that formats identically must not re-trigger rolling.
        flow.set_target("58.8 KB/s", Some(60_220.0), 1000.0, true);
        assert!(!flow.is_animating());
        assert!(!flow.sample(1016.0, false));
    }

    #[test]
    fn rolls_only_changed_digits_and_respects_numeric_direction() {
        let mut flow = NumberFlowState::new();
        flow.set_target("56", Some(56.0), 0.0, true);

        // 56 -> 57: tens digit 5 stays stationary, ones digit 6 rolls upward toward 7.
        flow.set_target("57", Some(57.0), 100.0, true);
        assert_eq!(flow.last_direction(), Some(RollDirection::Up));
        assert_eq!(flow.slot_animating(SlotKey::Int(1)), Some(false));
        assert_eq!(flow.slot_animating(SlotKey::Int(0)), Some(true));
        assert!(flow.sample(200.0, false));
        let mid_up = flow.slot_pos(SlotKey::Int(0)).unwrap();
        assert!(
            mid_up > 6.0 && mid_up < 7.0,
            "upward roll must advance from 6 toward 7, got {mid_up}"
        );
        assert!(!flow.sample(100.0 + ROLL_DURATION_MS + 1.0, false));
        assert_eq!(flow.slot_pos(SlotKey::Int(0)), Some(7.0));
        assert!(!flow.is_animating());

        // 57 -> 56: tens digit 5 stays stationary, ones digit 7 rolls downward toward 6.
        flow.set_target("56", Some(56.0), 600.0, true);
        assert_eq!(flow.last_direction(), Some(RollDirection::Down));
        assert_eq!(flow.slot_animating(SlotKey::Int(1)), Some(false));
        assert!(flow.sample(700.0, false));
        let mid_down = flow.slot_pos(SlotKey::Int(0)).unwrap();
        assert!(
            mid_down > 6.0 && mid_down < 7.0,
            "downward roll must descend from 7 toward 6, got {mid_down}"
        );
        assert!(!flow.sample(600.0 + ROLL_DURATION_MS + 1.0, false));
        assert_eq!(flow.slot_pos(SlotKey::Int(0)), Some(6.0));
    }

    #[test]
    fn aligns_by_place_value_on_digit_count_growth_and_shrink() {
        let mut flow = NumberFlowState::new();
        flow.set_target("8.3 KB/s", None, 0.0, true);

        // 8.3 -> 58.8: Int(1) enters, Int(0) stays on 8, Frac(0) rolls 3 -> 8.
        flow.set_target("58.8 KB/s", None, 100.0, true);
        assert_eq!(flow.last_direction(), Some(RollDirection::Up));
        assert_eq!(
            flow.slot_keys(),
            vec![
                SlotKey::Int(1),
                SlotKey::Int(0),
                SlotKey::Decimal,
                SlotKey::Frac(0),
            ]
        );
        assert_eq!(flow.slot_animating(SlotKey::Int(1)), Some(true));
        assert_eq!(flow.slot_animating(SlotKey::Int(0)), Some(false));
        assert_eq!(flow.slot_animating(SlotKey::Decimal), Some(false));
        assert_eq!(flow.slot_animating(SlotKey::Frac(0)), Some(true));
        assert!(!flow.sample(100.0 + ROLL_DURATION_MS + 1.0, false));
        assert!(!flow.is_animating());

        // 100 -> 99: Int(2) exits smoothly and is pruned once settled.
        let mut count = NumberFlowState::new();
        count.set_target("100", Some(100.0), 0.0, true);
        count.set_target("99", Some(99.0), 50.0, true);
        assert_eq!(count.last_direction(), Some(RollDirection::Down));
        assert!(count.slot_keys().contains(&SlotKey::Int(2)));
        assert!(count.sample(150.0, false));
        assert!(count.slot_keys().contains(&SlotKey::Int(2)));
        assert!(!count.sample(50.0 + ROLL_DURATION_MS + 1.0, false));
        assert_eq!(count.slot_keys(), vec![SlotKey::Int(1), SlotKey::Int(0)]);
        assert_eq!(count.slot_pos(SlotKey::Int(1)), Some(9.0));
        assert_eq!(count.slot_pos(SlotKey::Int(0)), Some(9.0));
    }

    #[test]
    fn unit_and_non_numeric_transitions_crossfade_cleanly() {
        let mut flow = NumberFlowState::new();
        flow.set_target("950 B/s", Some(950.0), 0.0, true);
        flow.set_target("1.2 KB/s", Some(1228.0), 100.0, true);
        assert_eq!(flow.last_direction(), Some(RollDirection::Up));
        assert!(flow.is_suffix_fading());
        assert!(!flow.is_mode_fading());
        assert!(flow.sample(200.0, false));
        assert!(flow.is_suffix_fading());
        assert!(flow.sample(320.0, false));
        assert!(!flow.is_suffix_fading());
        assert!(!flow.sample(100.0 + ROLL_DURATION_MS + 1.0, false));

        // Non-numeric <-> numeric uses mode crossfade without rolling text.
        let mut latency = NumberFlowState::new();
        latency.set_target("—", None, 0.0, true);
        latency.set_target("76 ms", Some(76.0), 100.0, true);
        assert!(latency.is_mode_fading());
        assert!(!latency.sample(100.0 + CROSSFADE_DURATION_MS + 1.0, false));
        assert!(!latency.is_mode_fading());

        latency.set_target("超时", None, 500.0, true);
        assert!(latency.is_mode_fading());
        assert!(latency.slot_keys().is_empty());
        assert!(!latency.sample(500.0 + CROSSFADE_DURATION_MS + 1.0, false));
        assert!(!latency.is_animating());
    }

    #[test]
    fn interruption_continues_from_current_visual_position_and_reduce_motion_snaps() {
        let mut flow = NumberFlowState::new();
        flow.set_target("10", Some(10.0), 0.0, true);
        flow.set_target("19", Some(19.0), 100.0, true);
        assert!(flow.sample(180.0, false));
        let mid_pos = flow.slot_pos(SlotKey::Int(0)).unwrap();
        assert!(mid_pos > 0.0 && mid_pos < 9.0);

        // Interrupt mid-flight downward toward 12: starts seamlessly from `mid_pos`.
        flow.set_target("12", Some(12.0), 180.0, true);
        let restart_pos = flow.slot_pos(SlotKey::Int(0)).unwrap();
        assert!((restart_pos - mid_pos.rem_euclid(10.0)).abs() < 1e-4);
        assert!(flow.is_animating());

        // reduce_motion snaps instantaneously and stops animating.
        assert!(!flow.sample(200.0, true));
        assert!(!flow.is_animating());
        assert_eq!(flow.slot_pos(SlotKey::Int(0)), Some(2.0));

        // Updating with animate=false snaps immediately without scheduling frames.
        flow.set_target("88", Some(88.0), 300.0, false);
        assert!(!flow.is_animating());
        assert_eq!(flow.slot_pos(SlotKey::Int(1)), Some(8.0));
        assert_eq!(flow.slot_pos(SlotKey::Int(0)), Some(8.0));
        assert_eq!(flow.slot_blur_sigma(SlotKey::Int(0)), Some(0.0));
    }

    #[test]
    fn optical_blur_peaks_in_flight_and_clears_on_arrival() {
        assert_eq!(blur_envelope(0.0), 0.0);
        assert!(blur_envelope(0.28) > 0.95);
        assert_eq!(blur_envelope(0.92), 0.0);
        assert_eq!(blur_envelope(1.0), 0.0);

        let mut flow = NumberFlowState::new();
        flow.set_target("12", Some(12.0), 0.0, true);
        assert_eq!(flow.slot_blur_sigma(SlotKey::Int(0)), Some(0.0));
        flow.set_target("19", Some(19.0), 100.0, true);
        assert!(flow.sample(100.0 + ROLL_DURATION_MS * 0.28, false));
        // Stationary tens digit stays razor sharp (0.0 blur), moving ones digit blurs optically.
        assert_eq!(flow.slot_blur_sigma(SlotKey::Int(1)), Some(0.0));
        let mid_sigma = flow.slot_blur_sigma(SlotKey::Int(0)).unwrap();
        assert!(
            mid_sigma >= BLUR_SIGMA_MIN && mid_sigma <= BLUR_SIGMA_MAX + 0.01,
            "expected peak optical blur in flight, got {mid_sigma}"
        );
        assert!(!flow.sample(100.0 + ROLL_DURATION_MS + 1.0, false));
        assert_eq!(flow.slot_blur_sigma(SlotKey::Int(0)), Some(0.0));
    }

    #[test]
    fn edge_fade_reaches_exact_zero_inside_aperture() {
        assert_eq!(edge_fade(0.0), 1.0);
        assert!((edge_fade(0.35) - edge_fade(-0.35)).abs() < 1e-6);
        assert!(edge_fade(0.25) > edge_fade(0.50));
        assert!(edge_fade(0.50) > edge_fade(0.65));
        assert!(edge_fade(0.65) > 0.0);
        assert_eq!(edge_fade(APERTURE_CUTOFF), 0.0);
        assert_eq!(edge_fade(-APERTURE_CUTOFF), 0.0);
        assert_eq!(edge_fade(0.85), 0.0);
        assert_eq!(edge_fade(1.0), 0.0);
    }

    #[test]
    fn anisotropic_gaussian_kernel_is_normalized_symmetric_and_regular_weight() {
        let kernel = gaussian_kernel();
        assert_eq!(kernel.len(), 17);
        let weight_sum: f32 = kernel.iter().map(|(_, _, w)| *w).sum();
        assert!((weight_sum - 1.0).abs() < 1e-5, "kernel sum = {weight_sum}");
        let mean_x: f32 = kernel.iter().map(|(ux, _, w)| ux * w).sum();
        let mean_y: f32 = kernel.iter().map(|(_, uy, w)| uy * w).sum();
        assert!(mean_x.abs() < 1e-5, "non-zero x centroid drift: {mean_x}");
        assert!(mean_y.abs() < 1e-5, "non-zero y centroid drift: {mean_y}");
        assert!(KERNEL_SIGMA_Y_SCALE > KERNEL_SIGMA_X_SCALE);
        assert_eq!(flow_type_style(px(28.), px(36.)), style::PAGE.tabular());
        assert_eq!(flow_type_style(px(28.), px(36.)).weight, weight::REGULAR.0);
    }
}
