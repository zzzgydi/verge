//! Per-digit optical-blur count transition for tabular KPI metrics (NumberFlow + Metal blur).
//!
//! Pure state & GPUI layout/paint helper with zero timers and 0% idle CPU/GPU: callers only
//! request animation frames while `sample(...)` reports active slots or cross-fades, and
//! hardware Metal Gaussian blur passes are only emitted for digits actively in flight.

use crate::appearance;
use cell_ui::{frosted, weight};
use gpui_kit::component::h_flex;
use gpui_kit::{
    AnyElement, Corners, Font, Hsla, IntoElement as _, ParentElement as _, Pixels, SharedString,
    Styled as _, TextRun, Window, canvas, div, px,
};
use std::collections::HashMap;

pub const ROLL_DURATION_MS: f64 = 420.0;
pub const CROSSFADE_DURATION_MS: f64 = 240.0;
const ENTER_EXIT_SLIDE_RATIO: f32 = 0.48;
const BLUR_SIGMA_MIN: f32 = 2.1;
const BLUR_SIGMA_MAX: f32 = 3.8;
const BLUR_SIGMA_PRESENCE: f32 = 3.4;
const BLUR_SIGMA_CROSSFADE: f32 = 3.0;
const BLUR_EPSILON: f32 = 0.14;
const DIGITS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];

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

/// Soft vertical cylindrical aperture roll-off inside a single-line clip box (`1.0` at center -> `0.0`).
pub fn edge_fade(offset_ratio: f32) -> f32 {
    let clamped = offset_ratio.abs().clamp(0.0, 1.0);
    let smooth = clamped * clamped * (3.0 - 2.0 * clamped);
    (1.0 - smooth).clamp(0.0, 1.0).powf(1.25)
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

impl GlyphMetrics {
    fn measure(font_family: &SharedString, font_size: Pixels, window: &Window) -> Self {
        let font = Font {
            family: font_family.clone(),
            features: appearance::tabular_nums(),
            weight: weight::MEDIUM,
            ..Default::default()
        };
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

/// Renders a `NumberFlowState` using the caller's theme font, sizing, and semantic color.
pub fn render_number_flow(
    state: &NumberFlowState,
    font_family: SharedString,
    font_size: Pixels,
    line_height: Pixels,
    color: Hsla,
    window: &Window,
) -> AnyElement {
    if let Some(fade) = &state.mode_fade {
        let slide_px = f32::from(line_height) * 0.16;
        let incoming = match &state.target {
            FlowValue::Numeric(parts) => {
                let glyphs = GlyphMetrics::measure(&font_family, font_size, window);
                render_numeric_row(state, parts, glyphs, line_height)
                    .mt(px((1.0 - fade.progress) * slide_px))
                    .opacity(fade.progress)
                    .into_any_element()
            }
            FlowValue::Text(text) => div()
                .h(line_height)
                .mt(px((1.0 - fade.progress) * slide_px))
                .truncate()
                .opacity(fade.progress)
                .child(text.clone())
                .into_any_element(),
        };
        let mut container = div()
            .relative()
            .min_w_0()
            .w_full()
            .h(line_height)
            .overflow_hidden()
            .font_family(font_family)
            .text_size(font_size)
            .line_height(line_height)
            .font_weight(weight::MEDIUM)
            .font_features(appearance::tabular_nums())
            .text_color(color)
            .child(incoming)
            .child(
                div()
                    .absolute()
                    .top(px(-fade.progress * slide_px))
                    .left_0()
                    .h(line_height)
                    .whitespace_nowrap()
                    .opacity(1.0 - fade.progress)
                    .child(fade.from.clone()),
            );
        if fade.blur_sigma > BLUR_EPSILON {
            container = container.child(optical_blur_overlay(fade.blur_sigma));
        }
        return container.into_any_element();
    }

    match &state.target {
        FlowValue::Text(text) => div()
            .min_w_0()
            .w_full()
            .h(line_height)
            .font_family(font_family)
            .text_size(font_size)
            .line_height(line_height)
            .font_weight(weight::MEDIUM)
            .font_features(appearance::tabular_nums())
            .truncate()
            .text_color(color)
            .child(text.clone())
            .into_any_element(),
        FlowValue::Numeric(parts) => {
            let glyphs = GlyphMetrics::measure(&font_family, font_size, window);
            render_numeric_row(state, parts, glyphs, line_height)
                .font_family(font_family)
                .text_size(font_size)
                .line_height(line_height)
                .font_weight(weight::MEDIUM)
                .font_features(appearance::tabular_nums())
                .text_color(color)
                .into_any_element()
        }
    }
}

fn render_numeric_row(
    state: &NumberFlowState,
    parts: &NumericParts,
    glyphs: GlyphMetrics,
    line_height: Pixels,
) -> gpui_kit::Div {
    let line_h = f32::from(line_height);
    let mut row = h_flex()
        .min_w_0()
        .w_full()
        .h(line_height)
        .items_center()
        .overflow_hidden();

    for slot in &state.slots {
        let base_width = match slot.key {
            SlotKey::Int(_) | SlotKey::Frac(_) => glyphs.digit_width,
            SlotKey::Decimal => glyphs.decimal_width,
            SlotKey::Sign => glyphs.sign_width,
        };
        let width = (base_width * slot.current_presence).max(0.0);
        if width < 0.1 && slot.current_presence < 0.01 {
            continue;
        }

        let mut cell = div()
            .relative()
            .w(px(width))
            .h(line_height)
            .flex_shrink_0()
            .overflow_hidden();

        let blur_sigma = slot.current_blur_sigma;
        let travel_scale = 0.84;

        match slot.key {
            SlotKey::Sign | SlotKey::Decimal => {
                let ch = if slot.key == SlotKey::Sign { "-" } else { "." };
                let alpha = slot.current_presence * edge_fade(slot.current_slide);
                cell = cell.child(
                    div()
                        .absolute()
                        .top(px(slot.current_slide * line_h * travel_scale))
                        .left_0()
                        .w(px(base_width))
                        .h(line_height)
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(alpha)
                        .child(ch),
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
                    cell = push_digit_with_smear(
                        cell,
                        DIGITS[digit_a],
                        slot.current_slide * line_h * travel_scale,
                        base_width,
                        line_height,
                        alpha,
                        blur_sigma,
                    );
                } else if frac > 0.999 {
                    let alpha = slot.current_presence * edge_fade(slot.current_slide);
                    cell = push_digit_with_smear(
                        cell,
                        DIGITS[digit_b],
                        slot.current_slide * line_h * travel_scale,
                        base_width,
                        line_height,
                        alpha,
                        blur_sigma,
                    );
                } else {
                    let offset_a = -frac + slot.current_slide;
                    let offset_b = (1.0 - frac) + slot.current_slide;
                    let alpha_a = slot.current_presence * edge_fade(offset_a);
                    let alpha_b = slot.current_presence * edge_fade(offset_b);
                    cell = push_digit_with_smear(
                        cell,
                        DIGITS[digit_a],
                        offset_a * line_h * travel_scale,
                        base_width,
                        line_height,
                        alpha_a,
                        blur_sigma,
                    );
                    cell = push_digit_with_smear(
                        cell,
                        DIGITS[digit_b],
                        offset_b * line_h * travel_scale,
                        base_width,
                        line_height,
                        alpha_b,
                        blur_sigma,
                    );
                }
            }
        }
        if blur_sigma > BLUR_EPSILON {
            cell = cell.child(optical_blur_overlay(blur_sigma));
        }
        row = row.child(cell);
    }

    if let Some(fade) = &state.suffix_fade {
        let slide_px = line_h * 0.14;
        let mut suffix_box = div()
            .relative()
            .h(line_height)
            .flex_shrink_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .child(
                div()
                    .h(line_height)
                    .mt(px((1.0 - fade.progress) * slide_px))
                    .whitespace_nowrap()
                    .opacity(fade.progress)
                    .child(fade.to.clone()),
            )
            .child(
                div()
                    .absolute()
                    .top(px(-fade.progress * slide_px))
                    .left_0()
                    .h(line_height)
                    .whitespace_nowrap()
                    .opacity(1.0 - fade.progress)
                    .child(fade.from.clone()),
            );
        if fade.blur_sigma > BLUR_EPSILON {
            suffix_box = suffix_box.child(optical_blur_overlay(fade.blur_sigma));
        }
        row = row.child(suffix_box);
    } else if !parts.suffix.is_empty() {
        row = row.child(
            div()
                .h(line_height)
                .flex_shrink_0()
                .whitespace_nowrap()
                .child(parts.suffix.clone()),
        );
    }

    row
}

/// Emits the primary digit glyph plus a whisper-soft vertical directional motion smear
/// while in flight, so the subsequent hardware Metal Gaussian pass resolves into an
/// organic vertical optical-blur count transition rather than a flat static defocus.
fn push_digit_with_smear(
    mut cell: gpui_kit::Div,
    digit: &'static str,
    offset_y_px: f32,
    width_px: f32,
    line_height: Pixels,
    opacity: f32,
    blur_sigma: f32,
) -> gpui_kit::Div {
    if blur_sigma > 0.45 && opacity > 0.04 {
        let smear = ((blur_sigma / BLUR_SIGMA_MAX).clamp(0.0, 1.0)) * 1.75;
        let ghost_alpha = opacity * 0.20 * (blur_sigma / BLUR_SIGMA_MAX).clamp(0.0, 1.0);
        cell = cell
            .child(digit_layer(
                digit,
                offset_y_px - smear,
                width_px,
                line_height,
                ghost_alpha,
            ))
            .child(digit_layer(
                digit,
                offset_y_px + smear,
                width_px,
                line_height,
                ghost_alpha,
            ));
    }
    cell.child(digit_layer(digit, offset_y_px, width_px, line_height, opacity))
}

/// Hardware Metal 2-pass separable Gaussian backdrop blur scoped strictly to the parent
/// cell's `overflow_hidden()` content mask. Batched into one GPU pass group by `gpui-pre`.
fn optical_blur_overlay(sigma: f32) -> gpui_kit::Div {
    div().absolute().inset_0().size_full().child(
        canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                if cx.reduce_motion() || frosted::reduced(cx) {
                    return;
                }
                window.paint_smooth_backdrop_blur(
                    bounds,
                    Corners::all(px(5.)),
                    0.6,
                    px(sigma),
                    0.,
                    0.,
                );
            },
        )
        .size_full(),
    )
}

fn digit_layer(
    digit: &'static str,
    offset_y_px: f32,
    width_px: f32,
    line_height: Pixels,
    opacity: f32,
) -> gpui_kit::Div {
    div()
        .absolute()
        .top(px(offset_y_px))
        .left_0()
        .w(px(width_px))
        .h(line_height)
        .flex()
        .items_center()
        .justify_center()
        .opacity(opacity.clamp(0.0, 1.0))
        .child(digit)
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
}
