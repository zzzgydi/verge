//! Faithful Kubai Line SVG frame synthesis, path geometry helpers, and bounded GPU raster cache.

#![cfg_attr(all(target_os = "linux", not(test)), allow(dead_code))]
use std::collections::{HashMap, VecDeque};
use std::f64::consts::{PI, TAU};
use std::fmt::Write as _;
use std::sync::Arc;

use gpui_kit::{DevicePixels, Hsla, RenderImage, Rgba, Size, SvgRenderer, SvgSize};

use super::data::KubaiLineIcon;
use super::motion::{LineMotion, LinePose, clamp01};
use super::schema::{
    ClipKind, KubaiLineVariant, LayerKind, LineClip, LineIconDef, LineLayer,
    normalize_stroke_width, round3,
};

pub const DEFAULT_CACHE_CAPACITY: usize = 160;
const FRAME_STEP_MS: f64 = 1000.0 / 60.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RgbColor {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: u8,
}

impl RgbColor {
    pub fn from_hsla(color: Hsla) -> Self {
        let rgba: Rgba = color.into();
        let to_u8 = |channel: f32| (channel.clamp(0.0, 1.0) * 255.0).round() as u8;
        Self {
            red: to_u8(rgba.r),
            green: to_u8(rgba.g),
            blue: to_u8(rgba.b),
            alpha: to_u8(rgba.a),
        }
    }

    pub fn to_rgba8(self) -> [u8; 4] {
        [self.red, self.green, self.blue, self.alpha]
    }

    pub fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.red, self.green, self.blue)
    }

    pub fn alpha_f64(self) -> f64 {
        f64::from(self.alpha) / 255.0
    }

    pub fn mix_over(self, background: Self, weight: f64) -> Self {
        let inv = 1.0 - weight;
        let blend = |fg: u8, bg: u8| -> u8 {
            (f64::from(fg) * weight + f64::from(bg) * inv)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        Self {
            red: blend(self.red, background.red),
            green: blend(self.green, background.green),
            blue: blend(self.blue, background.blue),
            alpha: self.alpha,
        }
    }
}

/// Colors used to paint one Kubai Line icon frame.
#[derive(Clone, Copy, Debug)]
pub struct LinePalette {
    pub dark: RgbColor,
    pub light: RgbColor,
    pub area: RgbColor,
}

impl LinePalette {
    pub fn derived(foreground: Hsla, background: Hsla) -> Self {
        let dark = RgbColor::from_hsla(foreground);
        let bg = RgbColor::from_hsla(background);
        Self {
            dark,
            light: dark.mix_over(bg, 0.42),
            area: dark.mix_over(bg, 0.20),
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum PathToken<'a> {
    Cmd(char),
    Num(&'a str),
}

fn tokenize_path(path_data: &str) -> Vec<PathToken<'_>> {
    let bytes = path_data.as_bytes();
    let mut tokens = Vec::new();
    let mut cursor = 0;
    while cursor < bytes.len() {
        let byte = bytes[cursor];
        if byte.is_ascii_whitespace() || byte == b',' {
            cursor += 1;
            continue;
        }
        if byte.is_ascii_alphabetic() {
            tokens.push(PathToken::Cmd(byte as char));
            cursor += 1;
            continue;
        }
        let start = cursor;
        if bytes[cursor] == b'+' || bytes[cursor] == b'-' {
            cursor += 1;
        }
        let mut seen_dot = false;
        while cursor < bytes.len() {
            let current = bytes[cursor];
            if current.is_ascii_digit() {
                cursor += 1;
            } else if current == b'.' && !seen_dot {
                seen_dot = true;
                cursor += 1;
            } else {
                break;
            }
        }
        if cursor < bytes.len() && (bytes[cursor] == b'e' || bytes[cursor] == b'E') {
            cursor += 1;
            if cursor < bytes.len() && (bytes[cursor] == b'+' || bytes[cursor] == b'-') {
                cursor += 1;
            }
            while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
                cursor += 1;
            }
        }
        if cursor > start {
            tokens.push(PathToken::Num(&path_data[start..cursor]));
        } else {
            cursor += 1;
        }
    }
    tokens
}

fn command_arg_count(cmd: char) -> usize {
    match cmd.to_ascii_lowercase() {
        'm' | 'l' | 't' => 2,
        'h' | 'v' => 1,
        'c' => 6,
        's' | 'q' => 4,
        'a' => 7,
        _ => 0,
    }
}

fn push_num(out: &mut String, value: f64) {
    let rounded = round3(value);
    if rounded == 0.0 {
        out.push('0');
    } else if (rounded - rounded.round()).abs() < 1e-6 {
        let _ = write!(out, "{}", rounded.round() as i64);
    } else {
        let _ = write!(out, "{rounded}");
    }
}

/// Scales SVG path coordinates by `(scale_x, scale_y)` about `(origin_x, origin_y)`
/// while keeping stroke width constant and flipping arc sweep flags on reflection.
pub fn scale_path(
    path_data: &str,
    scale_x: f64,
    scale_y: f64,
    origin_x: f64,
    origin_y: f64,
) -> String {
    let tokens = tokenize_path(path_data);
    let mut out = String::with_capacity(path_data.len() + 16);
    let mut active_cmd = ' ';
    let mut index = 0;

    let map_x = |value: f64, relative: bool| -> f64 {
        if relative {
            value * scale_x
        } else {
            origin_x + (value - origin_x) * scale_x
        }
    };
    let map_y = |value: f64, relative: bool| -> f64 {
        if relative {
            value * scale_y
        } else {
            origin_y + (value - origin_y) * scale_y
        }
    };

    while index < tokens.len() {
        if let PathToken::Cmd(cmd) = tokens[index] {
            active_cmd = cmd;
            out.push(cmd);
            index += 1;
            if command_arg_count(cmd) == 0 {
                continue;
            }
            if index < tokens.len() && matches!(tokens[index], PathToken::Cmd(_)) {
                continue;
            }
        }
        let arg_count = command_arg_count(active_cmd);
        if arg_count == 0 || index + arg_count > tokens.len() {
            break;
        }
        let mut args = [0.0_f64; 7];
        let mut valid = true;
        for slot in args.iter_mut().take(arg_count) {
            if let PathToken::Num(raw) = tokens[index]
                && let Ok(parsed) = raw.parse::<f64>()
            {
                *slot = parsed;
                index += 1;
            } else {
                valid = false;
                break;
            }
        }
        if !valid {
            break;
        }
        let lower = active_cmd.to_ascii_lowercase();
        let relative = active_cmd == lower;
        if !out.ends_with(|ch: char| ch.is_ascii_alphabetic()) {
            out.push(' ');
        }
        match lower {
            'h' => push_num(&mut out, map_x(args[0], relative)),
            'v' => push_num(&mut out, map_y(args[0], relative)),
            'a' => {
                let sweep = if scale_x * scale_y < 0.0 {
                    1.0 - args[4]
                } else {
                    args[4]
                };
                let transformed = [
                    (args[0] * scale_x).abs(),
                    (args[1] * scale_y).abs(),
                    args[2],
                    args[3],
                    sweep,
                    map_x(args[5], relative),
                    map_y(args[6], relative),
                ];
                for (pos, value) in transformed.into_iter().enumerate() {
                    if pos > 0 {
                        out.push(' ');
                    }
                    push_num(&mut out, value);
                }
            }
            _ => {
                for (pos, &value) in args.iter().enumerate().take(arg_count) {
                    if pos > 0 {
                        out.push(' ');
                    }
                    let mapped = if pos % 2 == 0 {
                        map_x(value, relative)
                    } else {
                        map_y(value, relative)
                    };
                    push_num(&mut out, mapped);
                }
            }
        }
    }
    out
}

fn cubic_bezier_length(
    start: (f64, f64),
    ctrl1: (f64, f64),
    ctrl2: (f64, f64),
    end: (f64, f64),
) -> f64 {
    const STEPS: usize = 16;
    let mut total = 0.0;
    let mut prev = start;
    for step in 1..=STEPS {
        let param = step as f64 / STEPS as f64;
        let inv = 1.0 - param;
        let inv2 = inv * inv;
        let param2 = param * param;
        let px = inv2 * inv * start.0
            + 3.0 * inv2 * param * ctrl1.0
            + 3.0 * inv * param2 * ctrl2.0
            + param2 * param * end.0;
        let py = inv2 * inv * start.1
            + 3.0 * inv2 * param * ctrl1.1
            + 3.0 * inv * param2 * ctrl2.1
            + param2 * param * end.1;
        total += (px - prev.0).hypot(py - prev.1);
        prev = (px, py);
    }
    total
}

fn quad_bezier_length(start: (f64, f64), ctrl: (f64, f64), end: (f64, f64)) -> f64 {
    let ctrl1 = (
        start.0 + (2.0 / 3.0) * (ctrl.0 - start.0),
        start.1 + (2.0 / 3.0) * (ctrl.1 - start.1),
    );
    let ctrl2 = (
        end.0 + (2.0 / 3.0) * (ctrl.0 - end.0),
        end.1 + (2.0 / 3.0) * (ctrl.1 - end.1),
    );
    cubic_bezier_length(start, ctrl1, ctrl2, end)
}

fn elliptical_arc_length(
    start: (f64, f64),
    rx_in: f64,
    ry_in: f64,
    x_axis_rot_deg: f64,
    large_arc: bool,
    sweep: bool,
    end: (f64, f64),
) -> f64 {
    let mut rx = rx_in.abs();
    let mut ry = ry_in.abs();
    if rx <= 1e-6 || ry <= 1e-6 {
        return (end.0 - start.0).hypot(end.1 - start.1);
    }
    let phi = x_axis_rot_deg.to_radians();
    let cos_phi = phi.cos();
    let sin_phi = phi.sin();
    let mid_x = (start.0 - end.0) * 0.5;
    let mid_y = (start.1 - end.1) * 0.5;
    let x1_prime = cos_phi * mid_x + sin_phi * mid_y;
    let y1_prime = -sin_phi * mid_x + cos_phi * mid_y;

    let lambda = (x1_prime * x1_prime) / (rx * rx) + (y1_prime * y1_prime) / (ry * ry);
    if lambda > 1.0 {
        let factor = lambda.sqrt();
        rx *= factor;
        ry *= factor;
    }

    let rx2 = rx * rx;
    let ry2 = ry * ry;
    let x1p2 = x1_prime * x1_prime;
    let y1p2 = y1_prime * y1_prime;
    let numer = (rx2 * ry2 - rx2 * y1p2 - ry2 * x1p2).max(0.0);
    let denom = (rx2 * y1p2 + ry2 * x1p2).max(1e-12);
    let sign = if large_arc == sweep { -1.0 } else { 1.0 };
    let coef = sign * (numer / denom).sqrt();
    let cx_prime = coef * (rx * y1_prime / ry);
    let cy_prime = coef * (-ry * x1_prime / rx);

    let angle_between = |ux: f64, uy: f64, vx: f64, vy: f64| -> f64 {
        let mag = (ux.hypot(uy) * vx.hypot(vy)).max(1e-12);
        let cosine = ((ux * vx + uy * vy) / mag).clamp(-1.0, 1.0);
        let base = cosine.acos();
        if ux * vy - uy * vx < 0.0 { -base } else { base }
    };

    let vec1_x = (x1_prime - cx_prime) / rx;
    let vec1_y = (y1_prime - cy_prime) / ry;
    let vec2_x = (-x1_prime - cx_prime) / rx;
    let vec2_y = (-y1_prime - cy_prime) / ry;

    let theta1 = angle_between(1.0, 0.0, vec1_x, vec1_y);
    let mut delta_theta = angle_between(vec1_x, vec1_y, vec2_x, vec2_y);
    if !sweep && delta_theta > 0.0 {
        delta_theta -= TAU;
    } else if sweep && delta_theta < 0.0 {
        delta_theta += TAU;
    }

    const STEPS: usize = 24;
    let mut total = 0.0;
    let sample = |angle: f64| -> (f64, f64) {
        let ex = rx * angle.cos();
        let ey = ry * angle.sin();
        (cos_phi * ex - sin_phi * ey, sin_phi * ex + cos_phi * ey)
    };
    let mut prev = sample(theta1);
    for step in 1..=STEPS {
        let angle = theta1 + delta_theta * (step as f64 / STEPS as f64);
        let point = sample(angle);
        total += (point.0 - prev.0).hypot(point.1 - prev.1);
        prev = point;
    }
    if delta_theta.abs() > PI * 4.0 || !total.is_finite() {
        (end.0 - start.0).hypot(end.1 - start.1)
    } else {
        total
    }
}

/// Computes Euclidean arc length of an SVG path in user units (used for `draw` dashes in `usvg`).
pub fn path_length(path_data: &str) -> f64 {
    let tokens = tokenize_path(path_data);
    let mut total = 0.0;
    let mut current = (0.0_f64, 0.0_f64);
    let mut subpath_start = (0.0_f64, 0.0_f64);
    let mut last_cubic_ctrl: Option<(f64, f64)> = None;
    let mut last_quad_ctrl: Option<(f64, f64)> = None;
    let mut active_cmd = ' ';
    let mut index = 0;

    while index < tokens.len() {
        if let PathToken::Cmd(cmd) = tokens[index] {
            active_cmd = cmd;
            index += 1;
            if cmd.eq_ignore_ascii_case(&'z') {
                total += (subpath_start.0 - current.0).hypot(subpath_start.1 - current.1);
                current = subpath_start;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
                continue;
            }
            if index < tokens.len() && matches!(tokens[index], PathToken::Cmd(_)) {
                continue;
            }
        }
        let arg_count = command_arg_count(active_cmd);
        if arg_count == 0 || index + arg_count > tokens.len() {
            break;
        }
        let mut args = [0.0_f64; 7];
        let mut valid = true;
        for slot in args.iter_mut().take(arg_count) {
            if let PathToken::Num(raw) = tokens[index]
                && let Ok(parsed) = raw.parse::<f64>()
            {
                *slot = parsed;
                index += 1;
            } else {
                valid = false;
                break;
            }
        }
        if !valid {
            break;
        }
        let lower = active_cmd.to_ascii_lowercase();
        let relative = active_cmd == lower;
        let abs_x = |value: f64| if relative { current.0 + value } else { value };
        let abs_y = |value: f64| if relative { current.1 + value } else { value };

        match lower {
            'm' => {
                let target = (abs_x(args[0]), abs_y(args[1]));
                current = target;
                subpath_start = target;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
                active_cmd = if relative { 'l' } else { 'L' };
            }
            'l' => {
                let target = (abs_x(args[0]), abs_y(args[1]));
                total += (target.0 - current.0).hypot(target.1 - current.1);
                current = target;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            'h' => {
                let target = (abs_x(args[0]), current.1);
                total += (target.0 - current.0).abs();
                current = target;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            'v' => {
                let target = (current.0, abs_y(args[0]));
                total += (target.1 - current.1).abs();
                current = target;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            'c' => {
                let ctrl1 = (abs_x(args[0]), abs_y(args[1]));
                let ctrl2 = (abs_x(args[2]), abs_y(args[3]));
                let target = (abs_x(args[4]), abs_y(args[5]));
                total += cubic_bezier_length(current, ctrl1, ctrl2, target);
                current = target;
                last_cubic_ctrl = Some(ctrl2);
                last_quad_ctrl = None;
            }
            's' => {
                let ctrl1 = last_cubic_ctrl
                    .map(|prev| (2.0 * current.0 - prev.0, 2.0 * current.1 - prev.1))
                    .unwrap_or(current);
                let ctrl2 = (abs_x(args[0]), abs_y(args[1]));
                let target = (abs_x(args[2]), abs_y(args[3]));
                total += cubic_bezier_length(current, ctrl1, ctrl2, target);
                current = target;
                last_cubic_ctrl = Some(ctrl2);
                last_quad_ctrl = None;
            }
            'q' => {
                let ctrl = (abs_x(args[0]), abs_y(args[1]));
                let target = (abs_x(args[2]), abs_y(args[3]));
                total += quad_bezier_length(current, ctrl, target);
                current = target;
                last_quad_ctrl = Some(ctrl);
                last_cubic_ctrl = None;
            }
            't' => {
                let ctrl = last_quad_ctrl
                    .map(|prev| (2.0 * current.0 - prev.0, 2.0 * current.1 - prev.1))
                    .unwrap_or(current);
                let target = (abs_x(args[0]), abs_y(args[1]));
                total += quad_bezier_length(current, ctrl, target);
                current = target;
                last_quad_ctrl = Some(ctrl);
                last_cubic_ctrl = None;
            }
            'a' => {
                let target = (abs_x(args[5]), abs_y(args[6]));
                total += elliptical_arc_length(
                    current,
                    args[0],
                    args[1],
                    args[2],
                    args[3] != 0.0,
                    args[4] != 0.0,
                    target,
                );
                current = target;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            _ => {}
        }
    }
    total
}

fn find_pose<'a>(poses: &'a [(&'static str, LinePose)], key: &str) -> Option<&'a LinePose> {
    poses
        .iter()
        .find(|(pose_key, _)| *pose_key == key)
        .map(|(_, pose)| pose)
}

fn format_pose_transform(pose: &LinePose) -> Option<String> {
    let tx = pose.translate_x.unwrap_or(0.0);
    let ty = pose.translate_y.unwrap_or(0.0);
    let rot = pose.rotate_deg.unwrap_or(0.0);
    let uniform = pose.scale.unwrap_or(1.0);
    let sx = uniform * pose.scale_x.unwrap_or(1.0);
    let sy = uniform * pose.scale_y.unwrap_or(1.0);
    if tx.abs() < 1e-6
        && ty.abs() < 1e-6
        && rot.abs() < 1e-6
        && (sx - 1.0).abs() < 1e-6
        && (sy - 1.0).abs() < 1e-6
    {
        return None;
    }
    let [ox, oy] = pose.origin.unwrap_or([12.0, 12.0]);
    Some(format!(
        "translate({} {}) rotate({}) scale({} {}) translate({} {})",
        round3(tx + ox),
        round3(ty + oy),
        round3(rot),
        round3(sx),
        round3(sy),
        round3(-ox),
        round3(-oy)
    ))
}

fn effective_opacity(pose: Option<&LinePose>, ghost: bool) -> f64 {
    match pose {
        Some(active) if active.opacity.is_some() || ghost => clamp01(active.opacity.unwrap_or(0.0)),
        _ if ghost => 0.0,
        _ => 1.0,
    }
}

fn maybe_bend_path(
    path_data: &str,
    pose: Option<&LinePose>,
    all_pose: Option<&LinePose>,
    in_mask: bool,
) -> String {
    let pick = |candidate: Option<&LinePose>| -> Option<(f64, f64, [f64; 2])> {
        let active = candidate?;
        let gx = active.geom_scale_x.unwrap_or(1.0);
        let gy = active.geom_scale_y.unwrap_or(1.0);
        if (gx - 1.0).abs() > 1e-6 || (gy - 1.0).abs() > 1e-6 {
            Some((gx, gy, active.origin.unwrap_or([12.0, 12.0])))
        } else {
            None
        }
    };
    let chosen = pick(pose).or_else(|| if in_mask { None } else { pick(all_pose) });
    match chosen {
        Some((gx, gy, [ox, oy])) => scale_path(path_data, gx, gy, ox, oy),
        None => path_data.to_string(),
    }
}

struct SvgInk<'a> {
    dark: &'a str,
    light: &'a str,
    area: &'a str,
    root_alpha: f64,
    tint_opacity: Option<f64>,
    light_opacity: Option<f64>,
}

/// Builds a standalone `currentColor` SVG document for static `gpui::svg()` rendering.
///
/// Preserves Kubai Line stroke weights, `<mask>` knockouts, and 8-bit alpha shading
/// (`0.42` light tone, `0.20` tint fill) when rasterized by GPUI's alpha-mask pipeline.
pub fn build_static_svg(def: &LineIconDef, variant: KubaiLineVariant, stroke_width: f64) -> String {
    build_svg_with_ink(
        def,
        variant,
        stroke_width,
        SvgInk {
            dark: "currentColor",
            light: "currentColor",
            area: "currentColor",
            root_alpha: 1.0,
            tint_opacity: Some(0.20),
            light_opacity: Some(0.42),
        },
        &[],
    )
}

/// Builds a standalone SVG document representing one frame of a Kubai Line icon.
pub fn build_frame_svg(
    def: &LineIconDef,
    variant: KubaiLineVariant,
    stroke_width: f64,
    palette: LinePalette,
    poses: &[(&'static str, LinePose)],
) -> String {
    let dark_hex = palette.dark.hex();
    let light_hex = palette.light.hex();
    let area_hex = palette.area.hex();
    build_svg_with_ink(
        def,
        variant,
        stroke_width,
        SvgInk {
            dark: &dark_hex,
            light: &light_hex,
            area: &area_hex,
            root_alpha: palette.dark.alpha_f64(),
            tint_opacity: None,
            light_opacity: None,
        },
        poses,
    )
}

fn build_svg_with_ink(
    def: &LineIconDef,
    variant: KubaiLineVariant,
    stroke_width: f64,
    ink: SvgInk<'_>,
    poses: &[(&'static str, LinePose)],
) -> String {
    let stroke = normalize_stroke_width(stroke_width);
    let snap = def.snapshot_for(stroke);
    let is_fill = variant == KubaiLineVariant::Fill;
    let is_solid_tint = variant == KubaiLineVariant::SolidTint;
    let is_line_duo = variant == KubaiLineVariant::LineDuo;
    let layers = if is_fill { snap.fill } else { snap.outline };
    let gap = round3(0.5 * stroke + 0.75);

    let dark_hex = ink.dark;
    let light_hex = ink.light;
    let area_hex = ink.area;
    let all_pose = find_pose(poses, "all");

    let mut by_name: HashMap<&'static str, usize> = HashMap::new();
    let mut by_key: HashMap<&'static str, usize> = HashMap::new();
    for (idx, layer) in layers.iter().enumerate() {
        if !layer.key.bytes().all(|byte| byte.is_ascii_digit()) {
            by_name.insert(layer.key, idx);
        }
        by_key.insert(layer.key, idx);
    }

    let host_depth = |child_idx: usize, ancestor_idx: usize| -> Option<usize> {
        if !is_fill {
            return None;
        }
        let mut depth = 0;
        let mut cursor = Some(child_idx);
        while let Some(current_idx) = cursor
            && let Some(host_name) = layers[current_idx].host
            && depth < 8
        {
            depth += 1;
            cursor = by_name.get(host_name).copied();
            if cursor == Some(ancestor_idx) {
                return Some(depth);
            }
        }
        None
    };

    let solid_form = |layer: &LineLayer| -> bool {
        layer.kind == LayerKind::Solid || (layer.kind == LayerKind::Shell && is_fill)
    };

    let mut defs = String::new();
    let mut next_clip_id = 0usize;

    fn alloc_clip_attr(
        defs: &mut String,
        next_clip_id: &mut usize,
        pose: Option<&LinePose>,
    ) -> String {
        let Some(active) = pose else {
            return String::new();
        };
        if active.clip_x.is_none() && active.clip_y.is_none() {
            return String::new();
        }
        let clip_id = format!("kc{}", *next_clip_id);
        *next_clip_id += 1;
        let width = active
            .clip_x
            .map(|value| round3((value + 6.0).max(0.0)))
            .unwrap_or(36.0);
        let height = active
            .clip_y
            .map(|value| round3((value + 6.0).max(0.0)))
            .unwrap_or(36.0);
        let _ = write!(
            defs,
            r#"<clipPath id="{clip_id}" clipPathUnits="userSpaceOnUse"><rect x="-6" y="-6" width="{width}" height="{height}"/></clipPath>"#
        );
        format!(r#" clip-path="url(#{clip_id})""#)
    }

    let emit_wrapped_shape = |layer: &LineLayer,
                              color: &str,
                              path_override: Option<&str>,
                              tf_override: Option<Option<&str>>,
                              extra_stroke: f64,
                              filled_override: Option<bool>,
                              miter_join: bool,
                              in_mask: bool,
                              allow_draw: bool,
                              clip_attr: &str|
     -> String {
        let pose = find_pose(poses, layer.key);
        let alpha = effective_opacity(pose, layer.ghost);
        if alpha <= 0.0 {
            return String::new();
        }

        let draw_ratio = if !allow_draw || is_fill {
            None
        } else {
            pose.and_then(|active| active.draw_ratio).or_else(|| {
                if in_mask {
                    None
                } else {
                    all_pose.and_then(|active| active.draw_ratio)
                }
            })
        };
        let hide_stroke = draw_ratio.is_some_and(|ratio| ratio < 0.01);

        let raw_path = path_override.unwrap_or(layer.path_data);
        let final_path = maybe_bend_path(raw_path, pose, all_pose, in_mask);
        let layer_tf = tf_override.unwrap_or(layer.transform);
        let tf_attr = layer_tf
            .map(|value| format!(r#" transform="{value}""#))
            .unwrap_or_default();

        let filled = filled_override.unwrap_or_else(|| solid_form(layer));
        let stroke_scale = layer.stroke_scale.unwrap_or(1.0);
        let sw = round3((stroke + extra_stroke) / stroke_scale);
        let cap = if layer.butt_cap && extra_stroke == 0.0 {
            "butt"
        } else {
            "round"
        };
        let join = if miter_join { "miter" } else { "round" };

        let dash_attr = if let Some(ratio) = draw_ratio {
            if hide_stroke {
                r#" stroke-opacity="0""#.to_string()
            } else {
                let len = path_length(&final_path).max(1e-3);
                let on_len = round3(clamp01(ratio) * len);
                let off_len = round3(2.0 * len);
                format!(r#" stroke-dasharray="{on_len} {off_len}""#)
            }
        } else {
            String::new()
        };

        let shape_svg = if !filled {
            if hide_stroke {
                return String::new();
            }
            format!(
                r#"<path d="{final_path}" fill="none" stroke="{color}" stroke-width="{sw}" stroke-linecap="{cap}" stroke-linejoin="{join}"{dash_attr}{tf_attr}/>"#
            )
        } else if (layer.kind == LayerKind::Solid && extra_stroke == 0.0) || hide_stroke {
            format!(r#"<path d="{final_path}" fill="{color}"{tf_attr}/>"#)
        } else {
            let stroke_w = if layer.kind == LayerKind::Solid {
                round3(extra_stroke / stroke_scale)
            } else {
                sw
            };
            format!(
                r#"<path d="{final_path}" fill="{color}" stroke="{color}" stroke-width="{stroke_w}" stroke-linejoin="{join}"{dash_attr}{tf_attr}/>"#
            )
        };

        let group_tf = pose
            .and_then(format_pose_transform)
            .map(|value| format!(r#" transform="{value}""#))
            .unwrap_or_default();
        let opacity_attr = if (alpha - 1.0).abs() > 1e-4 {
            format!(r#" opacity="{}""#, round3(alpha))
        } else {
            String::new()
        };
        if group_tf.is_empty() && opacity_attr.is_empty() && clip_attr.is_empty() {
            shape_svg
        } else {
            format!(r#"<g{group_tf}{opacity_attr}{clip_attr}>{shape_svg}</g>"#)
        }
    };

    let emit_bands = |layer_idx: usize,
                      ink: &str,
                      defs_buf: &mut String,
                      clip_seq: &mut usize|
     -> String {
        let base_layer = &layers[layer_idx];
        let mut out = String::new();
        for (other_idx, front) in layers.iter().enumerate() {
            if other_idx <= layer_idx
                || (front.part.is_some() && front.part == base_layer.part)
                || host_depth(other_idx, layer_idx).is_some()
            {
                continue;
            }
            let clip_attr = alloc_clip_attr(defs_buf, clip_seq, find_pose(poses, front.key));
            if let Some(cut_path) = front.cut_path {
                let pose = find_pose(poses, front.key);
                let alpha = effective_opacity(pose, front.ghost);
                if alpha <= 0.0 {
                    continue;
                }
                let bent = maybe_bend_path(cut_path, pose, all_pose, true);
                let tf_attr = front
                    .transform
                    .map(|value| format!(r#" transform="{value}""#))
                    .unwrap_or_default();
                let group_tf = pose
                    .and_then(format_pose_transform)
                    .map(|value| format!(r#" transform="{value}""#))
                    .unwrap_or_default();
                let opacity_attr = if (alpha - 1.0).abs() > 1e-4 {
                    format!(r#" opacity="{}""#, round3(alpha))
                } else {
                    String::new()
                };
                let _ = write!(
                    out,
                    r#"<g{group_tf}{opacity_attr}{clip_attr}><path d="{bent}" fill="{ink}"{tf_attr}/></g>"#
                );
            } else if let Some(cut_stroke) = front.cut_stroke {
                let _ = write!(
                    out,
                    "{}",
                    emit_wrapped_shape(
                        front,
                        ink,
                        Some(cut_stroke.path_data),
                        Some(None),
                        cut_stroke.width - stroke,
                        Some(false),
                        true,
                        true,
                        true,
                        &clip_attr,
                    )
                );
            } else if front.gap || front.occ {
                let filled = if front.occ { true } else { solid_form(front) };
                let _ = write!(
                    out,
                    "{}",
                    emit_wrapped_shape(
                        front,
                        ink,
                        None,
                        None,
                        2.0 * gap,
                        Some(filled),
                        false,
                        true,
                        true,
                        &clip_attr,
                    )
                );
            }
        }
        out
    };

    let mut under = String::new();
    let mut back = String::new();
    let mut front_items = String::new();

    for (layer_idx, layer) in layers.iter().enumerate() {
        let color = if is_line_duo && layer.lit {
            light_hex
        } else {
            dark_hex
        };

        let skip = is_fill
            && layer
                .host
                .and_then(|host_name| by_name.get(host_name).copied())
                .is_some_and(|host_idx| {
                    let host_color = if is_line_duo && layers[host_idx].lit {
                        light_hex
                    } else {
                        dark_hex
                    };
                    host_color == color
                });
        if skip {
            continue;
        }

        let mut cuts = String::new();
        for (other_idx, other) in layers.iter().enumerate() {
            if other_idx <= layer_idx {
                continue;
            }
            if let Some(depth) = host_depth(other_idx, layer_idx) {
                let cut_ink = if depth % 2 == 1 { "#000" } else { "#fff" };
                let clip_attr =
                    alloc_clip_attr(&mut defs, &mut next_clip_id, find_pose(poses, other.key));
                cuts.push_str(&emit_wrapped_shape(
                    other, cut_ink, None, None, 0.0, None, false, true, true, &clip_attr,
                ));
            }
        }
        cuts.push_str(&emit_bands(layer_idx, "#000", &mut defs, &mut next_clip_id));

        if is_solid_tint && layer.tint {
            let mut holes = String::new();
            for (other_idx, other) in layers.iter().enumerate() {
                if other_idx > layer_idx
                    && other.host == Some(layer.key)
                    && other.kind != LayerKind::Line
                {
                    let clip_attr =
                        alloc_clip_attr(&mut defs, &mut next_clip_id, find_pose(poses, other.key));
                    holes.push_str(&emit_wrapped_shape(
                        other,
                        "#000",
                        None,
                        None,
                        0.0,
                        Some(true),
                        false,
                        true,
                        false,
                        &clip_attr,
                    ));
                }
            }
            let pose = find_pose(poses, layer.key);
            let alpha = effective_opacity(pose, layer.ghost) * ink.tint_opacity.unwrap_or(1.0);
            if alpha > 0.0 {
                let bent = maybe_bend_path(layer.path_data, pose, all_pose, false);
                let tf_attr = layer
                    .transform
                    .map(|value| format!(r#" transform="{value}""#))
                    .unwrap_or_default();
                let group_tf = pose
                    .and_then(format_pose_transform)
                    .map(|value| format!(r#" transform="{value}""#))
                    .unwrap_or_default();
                let opacity_attr = if (alpha - 1.0).abs() > 1e-4 {
                    format!(r#" opacity="{}""#, round3(alpha))
                } else {
                    String::new()
                };
                let clip_attr = alloc_clip_attr(&mut defs, &mut next_clip_id, pose);
                let mut tint_svg = format!(
                    r#"<g{group_tf}{opacity_attr}{clip_attr}><path d="{bent}" fill="{area_hex}"{tf_attr}/></g>"#
                );
                if !cuts.is_empty() || !holes.is_empty() {
                    let mask_id = format!("kt{layer_idx}");
                    let _ = write!(
                        defs,
                        r##"<mask id="{mask_id}" maskUnits="userSpaceOnUse" x="-6" y="-6" width="36" height="36"><rect x="-6" y="-6" width="36" height="36" fill="#fff"/>{cuts}{holes}</mask>"##
                    );
                    tint_svg = format!(r#"<g mask="url(#{mask_id})">{tint_svg}</g>"#);
                }
                under.push_str(&tint_svg);
            }
        }

        let clip_attr = alloc_clip_attr(&mut defs, &mut next_clip_id, find_pose(poses, layer.key));
        let mut piece = emit_wrapped_shape(
            layer, color, None, None, 0.0, None, false, false, true, &clip_attr,
        );
        if piece.is_empty() {
            continue;
        }
        if !cuts.is_empty() {
            let mask_id = format!("km{layer_idx}");
            let _ = write!(
                defs,
                r##"<mask id="{mask_id}" maskUnits="userSpaceOnUse" x="-6" y="-6" width="36" height="36"><rect x="-6" y="-6" width="36" height="36" fill="#fff"/>{cuts}</mask>"##
            );
            piece = format!(r#"<g mask="url(#{mask_id})">{piece}</g>"#);
        }
        if is_line_duo && layer.lit {
            for (clip_idx, clip) in layer.clips.iter().enumerate() {
                if let Some(&mask_idx) = by_key.get(clip.key) {
                    let mask_layer = &layers[mask_idx];
                    let clip_mask_body = build_clip_mask(
                        clip,
                        mask_layer,
                        mask_idx,
                        stroke,
                        poses,
                        all_pose,
                        &mut |idx, ink| emit_bands(idx, ink, &mut defs, &mut next_clip_id),
                    );
                    if !clip_mask_body.is_empty() {
                        let mask_id = format!("kcl{layer_idx}-{clip_idx}");
                        let _ = write!(
                            defs,
                            r##"<mask id="{mask_id}" maskUnits="userSpaceOnUse" x="-6" y="-6" width="36" height="36"><rect x="-6" y="-6" width="36" height="36" fill="#fff"/>{clip_mask_body}</mask>"##
                        );
                        piece = format!(r#"<g mask="url(#{mask_id})">{piece}</g>"#);
                    }
                }
            }
        }
        if is_line_duo && layer.lit {
            if let Some(light_alpha) = ink.light_opacity {
                piece = format!(r#"<g opacity="{}">{piece}</g>"#, round3(light_alpha));
            }
            back.push_str(&piece);
        } else {
            front_items.push_str(&piece);
        }
    }

    if is_solid_tint {
        for area in snap.extra_areas.iter().chain(snap.accent_areas.iter()) {
            let pose = find_pose(poses, area.key);
            let alpha = effective_opacity(pose, false) * ink.tint_opacity.unwrap_or(1.0);
            if alpha <= 0.0 {
                continue;
            }
            let bent = maybe_bend_path(area.path_data, pose, all_pose, false);
            let tf_attr = area
                .transform
                .map(|value| format!(r#" transform="{value}""#))
                .unwrap_or_default();
            let group_tf = pose
                .and_then(format_pose_transform)
                .map(|value| format!(r#" transform="{value}""#))
                .unwrap_or_default();
            let opacity_attr = if (alpha - 1.0).abs() > 1e-4 {
                format!(r#" opacity="{}""#, round3(alpha))
            } else {
                String::new()
            };
            let _ = write!(
                under,
                r#"<g{group_tf}{opacity_attr}><path d="{bent}" fill="{area_hex}"{tf_attr}/></g>"#
            );
        }
    }

    let root_tf = all_pose
        .and_then(format_pose_transform)
        .map(|value| format!(r#" transform="{value}""#))
        .unwrap_or_default();
    let combined_alpha =
        clamp01(ink.root_alpha * all_pose.and_then(|pose| pose.opacity).unwrap_or(1.0));
    let root_opacity = if (combined_alpha - 1.0).abs() > 1e-4 {
        format!(r#" opacity="{}""#, round3(combined_alpha))
    } else {
        String::new()
    };
    let root_clip = alloc_clip_attr(&mut defs, &mut next_clip_id, all_pose);
    let defs_block = if defs.is_empty() {
        String::new()
    } else {
        format!("<defs>{defs}</defs>")
    };

    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none">{defs_block}<g{root_tf}{root_opacity}{root_clip}>{under}{back}{front_items}</g></svg>"#
    )
}

fn build_clip_mask(
    clip: &LineClip,
    mask_layer: &LineLayer,
    mask_idx: usize,
    stroke: f64,
    poses: &[(&'static str, LinePose)],
    all_pose: Option<&LinePose>,
    emit_bands: &mut dyn FnMut(usize, &str) -> String,
) -> String {
    let pose = find_pose(poses, mask_layer.key);
    let alpha = effective_opacity(pose, mask_layer.ghost);
    if alpha <= 0.0 {
        return String::new();
    }
    let group_tf = pose
        .and_then(format_pose_transform)
        .map(|value| format!(r#" transform="{value}""#))
        .unwrap_or_default();
    let tf_attr = mask_layer
        .transform
        .map(|value| format!(r#" transform="{value}""#))
        .unwrap_or_default();
    let white_bands = emit_bands(mask_idx, "#fff");

    if clip.kind == ClipKind::Strip
        && let Some(area) = clip.area
    {
        let bent = maybe_bend_path(area, pose, all_pose, true);
        return format!(
            r##"<g{group_tf}><path d="{bent}" fill="#000"{tf_attr}/></g>{white_bands}"##
        );
    }

    let bent_stroke = maybe_bend_path(mask_layer.path_data, pose, all_pose, true);
    let keep_path = match clip.kind {
        ClipKind::In => bent_stroke.clone(),
        ClipKind::Out => format!("M-12 -12H36V36H-12Z{bent_stroke}"),
        ClipKind::Side | ClipKind::Strip => clip
            .area
            .map(|area| maybe_bend_path(area, pose, all_pose, true))
            .unwrap_or_default(),
    };
    let width = round3((2.0 * stroke + 0.5) / mask_layer.stroke_scale.unwrap_or(1.0));
    format!(
        r##"<g{group_tf}><path d="{bent_stroke}" fill="none" stroke="#000" stroke-width="{width}" stroke-linecap="round" stroke-linejoin="round"{tf_attr}/></g><g{group_tf}><path d="{keep_path}" fill="#fff" fill-rule="evenodd"{tf_attr}/></g>{white_bands}"##
    )
}

/// Rasterizes one Kubai Line SVG frame to exact device pixels via GPUI's built-in `SvgRenderer`.
pub fn rasterize_frame_svg(
    renderer: &SvgRenderer,
    svg_markup: &str,
    device_px: u16,
) -> Option<Arc<RenderImage>> {
    let pixel_extent = i32::from(device_px.max(1));
    let parsed = renderer.parse_svg(svg_markup.as_bytes()).ok()?;
    renderer
        .render_parsed(
            &parsed,
            SvgSize::ExactSize(Size::new(
                DevicePixels(pixel_extent),
                DevicePixels(pixel_extent),
            )),
        )
        .ok()
}

/// Quantizes continuous animation elapsed time into bounded 60fps frame slots.
pub fn quantize_frame_time(motion: &LineMotion, time_ms: Option<f64>) -> (u16, Option<f64>) {
    let Some(elapsed_ms) = time_ms.filter(|value| value.is_finite() && *value >= 0.0) else {
        return (0, None);
    };
    let span_ms = motion.span_ms();
    if span_ms <= 0.0 {
        return (0, None);
    }
    let total_slots = ((span_ms / FRAME_STEP_MS).round().clamp(1.0, 240.0)) as u16;
    if motion.loops() {
        let phase = elapsed_ms % span_ms;
        let slot_idx = (((phase / span_ms) * f64::from(total_slots)).floor() as u16) % total_slots;
        let sampled_ms = (f64::from(slot_idx) / f64::from(total_slots)) * span_ms;
        (slot_idx + 1, Some(sampled_ms))
    } else {
        let norm = (elapsed_ms / span_ms).clamp(0.0, 1.0);
        let slot_idx = (norm * f64::from(total_slots)).floor() as u16;
        if slot_idx >= total_slots {
            (0, None)
        } else {
            let sampled_ms = (f64::from(slot_idx) / f64::from(total_slots)) * span_ms;
            (slot_idx + 1, Some(sampled_ms))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FrameCacheKey {
    pub icon: KubaiLineIcon,
    pub variant: KubaiLineVariant,
    pub stroke_milli: u16,
    pub device_px: u16,
    pub color_rgba8: [u8; 4],
    pub bg_rgba8: [u8; 4],
    pub frame_slot: u16,
}

impl FrameCacheKey {
    pub fn new(
        icon: KubaiLineIcon,
        variant: KubaiLineVariant,
        stroke_width: f64,
        device_px: u16,
        palette: LinePalette,
        frame_slot: u16,
    ) -> Self {
        let stroke_milli = (normalize_stroke_width(stroke_width) * 1000.0)
            .round()
            .clamp(1.0, f64::from(u16::MAX)) as u16;
        let bg_rgba8 = match variant {
            KubaiLineVariant::Outline | KubaiLineVariant::Fill => [0, 0, 0, 0],
            KubaiLineVariant::LineDuo | KubaiLineVariant::SolidTint => palette.area.to_rgba8(),
        };
        Self {
            icon,
            variant,
            stroke_milli,
            device_px: device_px.max(1),
            color_rgba8: palette.dark.to_rgba8(),
            bg_rgba8,
            frame_slot,
        }
    }
}

struct CachedFrame {
    image: Arc<RenderImage>,
    last_used_tick: u64,
}

/// Strictly bounded LRU cache of rasterized Kubai icon frames with 1-frame deferred GPU eviction.
///
/// Deferring `drop_image` by one paint cycle guarantees that no GPU tile referenced by an
/// in-flight Metal command buffer is freed mid-frame, while still reclaiming every evicted
/// tile promptly so GPU atlas usage stays strictly bounded.
pub struct KubaiRasterCache {
    capacity: usize,
    entries: HashMap<FrameCacheKey, CachedFrame>,
    lru_order: VecDeque<FrameCacheKey>,
    newly_evicted: Vec<Arc<RenderImage>>,
    ready_to_drop: Vec<Arc<RenderImage>>,
    paint_tick: u64,
}

impl KubaiRasterCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: HashMap::new(),
            lru_order: VecDeque::new(),
            newly_evicted: Vec::new(),
            ready_to_drop: Vec::new(),
            paint_tick: 1,
        }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[cfg(test)]
    pub fn cached_images(&self) -> Vec<Arc<RenderImage>> {
        self.entries
            .values()
            .map(|entry| entry.image.clone())
            .collect()
    }

    pub fn has_pending_drops(&self) -> bool {
        !self.newly_evicted.is_empty() || !self.ready_to_drop.is_empty()
    }

    /// Advances the deferred-drop pipeline by one frame and returns images safe to pass
    /// to `window.drop_image(...)`.
    pub fn take_ready_drops(&mut self) -> Vec<Arc<RenderImage>> {
        self.paint_tick = self.paint_tick.saturating_add(1);
        let ready = std::mem::take(&mut self.ready_to_drop);
        self.ready_to_drop.append(&mut self.newly_evicted);
        ready
    }

    /// Looks up a cached frame and refreshes its LRU position.
    pub fn get(&mut self, key: &FrameCacheKey) -> Option<Arc<RenderImage>> {
        let tick = self.paint_tick;
        let entry = self.entries.get_mut(key)?;
        entry.last_used_tick = tick;
        let image = entry.image.clone();
        self.touch_lru(*key);
        Some(image)
    }

    /// Inserts a newly rasterized frame, evicting least-recently-used entries beyond capacity.
    pub fn insert(&mut self, key: FrameCacheKey, image: Arc<RenderImage>) {
        if let Some(previous) = self.entries.insert(
            key,
            CachedFrame {
                image,
                last_used_tick: self.paint_tick,
            },
        ) {
            self.newly_evicted.push(previous.image);
        }
        self.touch_lru(key);
        self.evict_excess();
    }

    /// Queues all cached entries for deferred GPU eviction (e.g. on theme or DPI change).
    pub fn invalidate_all(&mut self) {
        self.lru_order.clear();
        for (_, cached) in self.entries.drain() {
            self.newly_evicted.push(cached.image);
        }
    }

    /// Drains every retained image (both live and pending eviction) for entity teardown.
    pub fn drain_all(&mut self) -> Vec<Arc<RenderImage>> {
        self.lru_order.clear();
        let mut all = Vec::with_capacity(
            self.entries.len() + self.newly_evicted.len() + self.ready_to_drop.len(),
        );
        for (_, cached) in self.entries.drain() {
            all.push(cached.image);
        }
        all.append(&mut self.newly_evicted);
        all.append(&mut self.ready_to_drop);
        all
    }

    fn touch_lru(&mut self, key: FrameCacheKey) {
        if let Some(pos) = self.lru_order.iter().position(|existing| *existing == key) {
            self.lru_order.remove(pos);
        }
        self.lru_order.push_back(key);
    }

    fn evict_excess(&mut self) {
        let mut scanned = 0;
        while self.entries.len() > self.capacity && scanned < self.lru_order.len() {
            let Some(candidate) = self.lru_order.pop_front() else {
                break;
            };
            scanned += 1;
            let used_this_tick = self
                .entries
                .get(&candidate)
                .is_some_and(|entry| entry.last_used_tick == self.paint_tick);
            if used_this_tick {
                self.lru_order.push_back(candidate);
                continue;
            }
            if let Some(evicted) = self.entries.remove(&candidate) {
                self.newly_evicted.push(evicted.image);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::rgb;

    fn test_renderer() -> SvgRenderer {
        SvgRenderer::new(Arc::new(()))
    }

    fn test_palette() -> LinePalette {
        LinePalette::derived(rgb(0xc490ff).into(), rgb(0x0c0d12).into())
    }

    fn alpha_non_zero_count(image: &RenderImage) -> usize {
        image
            .as_bytes(0)
            .expect("frame 0 bytes")
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] > 0)
            .count()
    }

    #[test]
    fn all_icons_rasterize_and_mid_motion_differs_from_rest() {
        let renderer = test_renderer();
        let palette = test_palette();
        for &icon in KubaiLineIcon::ALL {
            let def = icon.def();
            let motion = LineMotion::new(def, KubaiLineVariant::Outline);

            let rest_svg = build_frame_svg(
                def,
                KubaiLineVariant::Outline,
                2.0,
                palette,
                &motion.poses_at(None),
            );
            let rest_image = rasterize_frame_svg(&renderer, &rest_svg, 34)
                .unwrap_or_else(|| panic!("{} rest SVG failed to rasterize", def.name));
            assert_eq!(
                rest_image.size(0),
                Size::new(DevicePixels(34), DevicePixels(34))
            );
            assert!(
                alpha_non_zero_count(&rest_image) > 40,
                "{} rest frame should have visible pixels",
                def.name
            );

            let mut saw_pixel_diff = false;
            for fraction in [0.15, 0.25, 0.45, 0.65] {
                let sample_ms = motion.span_ms() * fraction;
                let mid_svg = build_frame_svg(
                    def,
                    KubaiLineVariant::Outline,
                    2.0,
                    palette,
                    &motion.poses_at(Some(sample_ms)),
                );
                let mid_image = rasterize_frame_svg(&renderer, &mid_svg, 34)
                    .unwrap_or_else(|| panic!("{} mid-motion SVG failed to rasterize", def.name));
                assert!(
                    alpha_non_zero_count(&mid_image) > 10,
                    "{} mid-motion frame ({fraction}) should have visible pixels",
                    def.name
                );
                if rest_image.as_bytes(0).unwrap() != mid_image.as_bytes(0).unwrap() {
                    saw_pixel_diff = true;
                    break;
                }
            }
            assert!(
                saw_pixel_diff,
                "{} mid-motion pixels must measurably differ from rest frame",
                def.name
            );
        }
    }

    #[test]
    fn all_icons_build_valid_static_current_color_svg() {
        let renderer = test_renderer();
        for &icon in KubaiLineIcon::ALL {
            let def = icon.def();
            let svg = build_static_svg(def, KubaiLineVariant::Outline, 2.0);
            assert!(
                svg.contains("currentColor"),
                "{} static SVG must use currentColor",
                def.name
            );
            let image = rasterize_frame_svg(&renderer, &svg, 32)
                .unwrap_or_else(|| panic!("{} static SVG failed to rasterize", def.name));
            assert!(
                alpha_non_zero_count(&image) > 10,
                "{} static SVG should have visible pixels",
                def.name
            );
        }
    }

    #[test]
    fn mask_tint_draw_and_clip_features_emit_and_rasterize_correctly() {
        let renderer = test_renderer();
        let palette = test_palette();

        let book_motion = LineMotion::new(KubaiLineIcon::BookOpen.def(), KubaiLineVariant::Outline);
        let book_mid = build_frame_svg(
            KubaiLineIcon::BookOpen.def(),
            KubaiLineVariant::Outline,
            2.0,
            palette,
            &book_motion.poses_at(Some(180.0)),
        );
        assert!(
            book_mid.contains("<mask "),
            "book-open flip must emit cutD mask"
        );
        assert!(rasterize_frame_svg(&renderer, &book_mid, 34).is_some());

        let file_motion = LineMotion::new(KubaiLineIcon::FileText.def(), KubaiLineVariant::Outline);
        let file_mid = build_frame_svg(
            KubaiLineIcon::FileText.def(),
            KubaiLineVariant::Outline,
            2.0,
            palette,
            &file_motion.poses_at(Some(240.0)),
        );
        assert!(
            file_mid.contains("stroke-dasharray="),
            "file-text draw effect must emit stroke-dasharray"
        );
        assert!(rasterize_frame_svg(&renderer, &file_mid, 34).is_some());

        let settings_fill = build_frame_svg(
            KubaiLineIcon::Settings.def(),
            KubaiLineVariant::Fill,
            2.0,
            palette,
            &[],
        );
        assert!(
            settings_fill.contains("<mask "),
            "fill variant with nested host layer must emit hole mask"
        );
        assert!(rasterize_frame_svg(&renderer, &settings_fill, 34).is_some());

        let dash_tint = build_frame_svg(
            KubaiLineIcon::LayoutDashboard.def(),
            KubaiLineVariant::SolidTint,
            2.0,
            palette,
            &[],
        );
        assert!(
            dash_tint.contains(&palette.area.hex()),
            "solid-tint variant must emit tinted fill color"
        );
        assert!(rasterize_frame_svg(&renderer, &dash_tint, 34).is_some());

        let network_duo = build_frame_svg(
            KubaiLineIcon::Network.def(),
            KubaiLineVariant::LineDuo,
            2.0,
            palette,
            &[],
        );
        assert!(
            network_duo.contains(&palette.light.hex()) && network_duo.contains("<mask "),
            "line-duo variant must emit light tone and clip mask"
        );
        assert!(rasterize_frame_svg(&renderer, &network_duo, 34).is_some());
    }

    #[test]
    fn path_length_and_scale_path_are_accurate() {
        assert!((path_length("M8 8L16 8") - 8.0).abs() < 1e-6);
        assert!((path_length("M12 5L12 19") - 14.0).abs() < 1e-6);
        let circle_len = path_length("M2 12A10 10 0 1 1 22 12A10 10 0 1 1 2 12Z");
        assert!((circle_len - TAU * 10.0).abs() < 0.25);

        let mirrored = scale_path("M12 2A4.95 10 0 0 1 12 22", -1.0, 1.0, 12.0, 12.0);
        assert!(
            mirrored.contains("0 0 0 12 22"),
            "horizontal mirror must flip arc sweep flag: {mirrored}"
        );
    }

    #[test]
    fn raster_cache_enforces_bound_and_returns_evicted_images_for_drop() {
        let renderer = test_renderer();
        let palette = test_palette();
        let svg = build_frame_svg(
            KubaiLineIcon::File.def(),
            KubaiLineVariant::Outline,
            2.0,
            palette,
            &[],
        );
        let mut cache = KubaiRasterCache::new(3);
        let mut dropped = Vec::new();

        for slot in 0..6u16 {
            dropped.extend(cache.take_ready_drops());
            let image = rasterize_frame_svg(&renderer, &svg, 34).unwrap();
            let key = FrameCacheKey::new(
                KubaiLineIcon::File,
                KubaiLineVariant::Outline,
                2.0,
                34,
                palette,
                slot,
            );
            cache.insert(key, image);
            assert!(cache.len() <= 3, "cache length exceeded capacity");
        }

        dropped.extend(cache.take_ready_drops());
        dropped.extend(cache.take_ready_drops());
        assert_eq!(
            dropped.len(),
            3,
            "evicted entries must be returned for drop_image"
        );
        assert!(!cache.has_pending_drops());

        let remaining = cache.drain_all();
        assert_eq!(remaining.len(), 3);
        assert!(cache.is_empty());
    }
}
