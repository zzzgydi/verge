// [INPUT]: 依赖同 crate 根模块的 BakedFrame 与公共浮点原语（smoothstep · fract · mix · mix3 · to_byte）；数学方程逐行对译 cell-ui/shaders/glsl/ccheatwave/heatwave.frag 与 iOS CCHeatwave.swift / CCHeatwave.metal。
// [OUTPUT]: 导出 HEATWAVE_MAX_COLORS、HEATWAVE_MAX_WAVES、HeatwaveSource、HeatwaveParams、heatwave_source_placement 与 bake_heatwave（暗卡粉色热浪逐像素 BGRA 烘焙核）。
// [POS]: cell-ui/desktop/fx 的热浪纯 CPU 像素核，供 cell-ui/desktop 的 effects/heatwave.rs 在后台线程按卡片像素预算调用。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 暗卡热浪逐像素烘焙核（1:1 对译 `cell-ui/shaders/glsl/ccheatwave/heatwave.frag` 与 iOS `CCHeatwave`）。

use std::f32::consts::{FRAC_PI_2, PI};

use crate::{BakedFrame, fract, mix, mix3, smoothstep, to_byte};

/// 色带最大档数（与 `heatwave.frag` 的 `kHeatwaveMaxColors` 同值）
pub const HEATWAVE_MAX_COLORS: usize = 8;
/// 同时在场的最大点击波数（与 `heatwave.frag` 的 `kHeatwaveMaxWaves` 同值）
pub const HEATWAVE_MAX_WAVES: usize = 3;

// 与 iOS CCHeatwave.swift 对齐的固定形参
const TILT_RADIANS: f32 = 0.0;
const STRETCH: f32 = 0.68;
const SHARPNESS: f32 = 1.0;
const FILL: f32 = 0.3;
const HAZE: f32 = 0.025;
const GRAIN: f32 = 0.25;

/// 热源在画布中的出发方位（与 iOS `CCHeatwave.Source` 同构）
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HeatwaveSource {
    #[default]
    Bottom,
    Top,
    Left,
    Right,
    Center,
}

/// 单帧热浪烘焙输入参数（调用方按设计系统色板与交互物理填充）
#[derive(Clone, Debug, PartialEq)]
pub struct HeatwaveParams {
    pub width: u32,
    pub height: u32,
    pub time: f32,
    pub seed: u32,
    pub colors: [[f32; 3]; HEATWAVE_MAX_COLORS],
    pub color_count: usize,
    /// `Some(bg)` 时按 iOS 预乘合成压在暗底上输出不透明帧；`None` 时输出直通 alpha 透明帧
    pub background: Option<[f32; 3]>,
    pub source: HeatwaveSource,
    pub spacing: f32,
    pub spread: f32,
    pub heat: f32,
    pub shimmer: f32,
    pub flow: f32,
    pub fade: f32,
    pub opacity: f32,
    /// `(cx, cy, warmth, lens)`
    pub cursor: [f32; 4],
    /// `(drag_x, drag_y)`
    pub drag: [f32; 2],
    /// `(intro_x, intro_y)`；已落定时为 `[1000.0, 0.0]`
    pub intro: [f32; 2],
    /// 最多 3 道点击波，每道为 `[wave_x, wave_y]`
    pub waves: [[f32; 2]; HEATWAVE_MAX_WAVES],
}

impl Default for HeatwaveParams {
    fn default() -> Self {
        Self {
            width: 1,
            height: 1,
            time: 0.0,
            seed: 0,
            colors: [[0.0; 3]; HEATWAVE_MAX_COLORS],
            color_count: 0,
            background: None,
            source: HeatwaveSource::Bottom,
            spacing: 1.0,
            spread: 1.0,
            heat: 1.0,
            shimmer: 0.0,
            flow: 0.0,
            fade: 0.0,
            opacity: 1.0,
            cursor: [0.0; 4],
            drag: [0.0; 2],
            intro: [1000.0, 0.0],
            waves: [[0.0; 2]; HEATWAVE_MAX_WAVES],
        }
    }
}

/// 按热源方位与宽高比求 `(origin_x, origin_y, angle, scale)`，与 iOS `HeatwaveRenderer.placeSource` 同式
#[inline]
pub fn heatwave_source_placement(source: HeatwaveSource, aspect: f32) -> (f32, f32, f32, f32) {
    let safe_aspect = aspect.max(1e-4);
    match source {
        HeatwaveSource::Top => (0.5, 0.92, PI, 1.0),
        HeatwaveSource::Left => (0.08, 0.5, FRAC_PI_2, 1.0 / safe_aspect),
        HeatwaveSource::Right => (0.92, 0.5, -FRAC_PI_2, 1.0 / safe_aspect),
        HeatwaveSource::Center => (0.5, 0.5, 0.0, 1.84),
        HeatwaveSource::Bottom => (0.5, 0.08, 0.0, 1.0),
    }
}

#[inline]
fn hw_hashu(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

#[inline]
fn hw_hash12(px: f32, py: f32) -> f32 {
    let cx = px.floor() as i32 as u32;
    let cy = py.floor() as i32 as u32;
    let h = hw_hashu(cx.wrapping_mul(0x9e37_79b9) ^ hw_hashu(cy.wrapping_add(0x7f4a_7c15)));
    h as f32 / 4_294_967_295.0
}

#[inline]
fn hw_speckle(px: f32, py: f32, seed: u32) -> f32 {
    let cx = px.floor() as i32 as u32;
    let cy = py.floor() as i32 as u32;
    let h = hw_hashu(
        cx.wrapping_mul(0x9e37_79b9)
            ^ hw_hashu(
                cy.wrapping_add(0x7f4a_7c15)
                    .wrapping_add(seed.wrapping_mul(0x632b_e5ab)),
            ),
    );
    h as f32 / 4_294_967_295.0
}

fn hw_noise(px: f32, py: f32) -> f32 {
    let ix = px.floor();
    let iy = py.floor();
    let fx = fract(px);
    let fy = fract(py);
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let a = hw_hash12(ix, iy);
    let b = hw_hash12(ix + 1.0, iy);
    let c = hw_hash12(ix, iy + 1.0);
    let d = hw_hash12(ix + 1.0, iy + 1.0);
    mix(mix(a, b, ux), mix(c, d, ux), uy)
}

#[inline]
fn hw_ramp(v: f32, colors: &[[f32; 3]; HEATWAVE_MAX_COLORS], color_count: usize) -> [f32; 4] {
    let count = color_count.min(HEATWAVE_MAX_COLORS);
    if count == 0 {
        return [0.0; 4];
    }
    let x = v.clamp(0.0, 1.0) * count as f32;
    let mut rgb = [0.0f32; 3];
    let mut keep = 1.0f32;
    for (i, color) in colors.iter().take(count).enumerate() {
        let fi = i as f32;
        let w = smoothstep(fi, fi + 1.0, x);
        rgb = mix3(rgb, *color, w);
        keep *= 1.0 - w;
    }
    [rgb[0], rgb[1], rgb[2], 1.0 - keep]
}

#[inline]
fn hw_feather(x: f32, w: f32) -> f32 {
    if w <= 0.0 {
        return 1.0;
    }
    let t = (x.min(1.0 - x) / w).clamp(0.0, 1.0);
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// 逐像素烘焙一帧暗卡热浪，返回自顶向下、直通 alpha 的 BGRA 缓冲
pub fn bake_heatwave(params: &HeatwaveParams) -> BakedFrame {
    let bw = params.width.max(1);
    let bh = params.height.max(1);
    let rw = bw as f32;
    let rh = bh as f32;
    let aspect = rw / rh;

    let (origin_x, origin_y, base_angle, scale) = heatwave_source_placement(params.source, aspect);
    let angle = base_angle + TILT_RADIANS;
    let (sa, ca) = angle.sin_cos();

    let spacing = params.spacing.clamp(0.2, 4.0);
    let inv_spacing = 1.0 / spacing;
    let spread = params.spread.clamp(0.1, 6.0);
    let inv_spread = 1.0 / spread;
    let inv_ang_denom = 1.0 / (0.68 * spread);
    let heat = params.heat.clamp(0.0, 4.0);
    let shimmer = params.shimmer.max(0.0);
    let fade = params.fade.max(0.0);
    let opacity = params.opacity.clamp(0.0, 1.0);
    let t = params.time;
    let has_warp = params.cursor[3].abs() > 1e-6
        || params.drag[0].abs() > 1e-6
        || params.drag[1].abs() > 1e-6;
    let has_warmth = params.cursor[2].abs() > 1e-6;
    let has_waves = params.waves.iter().any(|w| w[1] > 0.0);
    let has_intro = params.intro[0] < 900.0 || params.intro[1].abs() > 1e-6;

    let mut raw = Vec::with_capacity((bw as usize) * (bh as usize) * 4);

    for row in 0..bh {
        // 对齐 GLSL gl_FragCoord（左下原点、y 朝上）
        let frag_y = (bh - 1 - row) as f32 + 0.5;
        let uv_y = frag_y / rh;
        let feather_y = hw_feather(uv_y, fade * 0.44);
        let base_py = (uv_y - origin_y) * scale;

        for col in 0..bw {
            let frag_x = col as f32 + 0.5;
            let uv_x = frag_x / rw;

            let mut px = (uv_x - origin_x) * aspect * scale;
            let mut py = base_py;

            let near = if has_warp || has_warmth {
                let tcx = px - params.cursor[0];
                let tcy = py - params.cursor[1];
                let spot = tcx * tcx + tcy * tcy;
                let n = (-spot / 0.035).exp();
                if has_warp {
                    let drag_falloff = (-spot / 0.07).exp();
                    px -= tcx * params.cursor[3] * n + params.drag[0] * drag_falloff;
                    py -= tcy * params.cursor[3] * n + params.drag[1] * drag_falloff;
                }
                n
            } else {
                0.0
            };

            if shimmer > 0.0 {
                let dy = -params.flow;
                let n1 = hw_noise(px * 6.0, py * 4.0 + dy)
                    + 0.5 * hw_noise(px * 13.0 + 17.0, py * 9.0 + dy * 1.7 + 17.0);
                let n2 = hw_noise(px * 5.0 + 31.0, py * 7.0 + dy * 1.3 + 31.0);
                px += shimmer * 0.02 * (n1 - 0.75);
                py += shimmer * 0.01 * (n2 - 0.5);
            }

            let rx = ca * px - sa * py;
            let ry = sa * px + ca * py;
            let qx = rx * STRETCH;
            let qy = ry;
            let r = (qx * qx + qy * qy).sqrt();
            let th = qx.atan2(qy);

            let rise = r.max(1e-4).powf(0.65) * 6.5;
            let f = fract(rise * inv_spacing - t * 0.15);
            let sp = if f < 0.6 {
                0.5 * f / 0.6
            } else {
                0.5 + 0.5 * (f - 0.6) / 0.4
            };

            let ang = (-(th.abs() * inv_ang_denom).max(1e-6).powf(2.4)).exp();
            let s = (PI * sp).sin().max(0.0);
            let wave = if s > 0.0 {
                s.powf((1.6 + 2.6 * (1.0 - ang)) * SHARPNESS)
            } else {
                0.0
            };

            let core = smoothstep(0.02, 0.12, r);
            let amp = (0.55
                + 0.10 * smoothstep(0.14, 0.28, r)
                + 0.10 * smoothstep(0.28, 0.43, r)
                + 0.13 * smoothstep(0.43, 0.63, r)
                + 0.12 * smoothstep(0.63, 0.85, r))
                * core;

            let floorv = FILL * smoothstep(0.45, 0.85, r);
            let mut v = amp * ang * mix(wave, 1.0, floorv);
            let th_spread = th * inv_spread;
            v += HAZE * (-(th_spread * th_spread)).exp() * smoothstep(0.03, 0.3, r);
            v *= heat;

            if has_waves {
                for pulse in params.waves {
                    if pulse[1] <= 0.0 {
                        continue;
                    }
                    let band = rise - pulse[0];
                    v += pulse[1] * (-(band * band) / 0.2).exp() * ang * core * mix(0.35, 1.0, wave);
                }
            }
            if has_warmth {
                v *= 1.0 + params.cursor[2] * near;
                v += params.cursor[2] * near * 0.05 * ang;
            }
            if has_intro {
                v *= 1.0 - smoothstep(params.intro[0] - 1.1, params.intro[0], rise);
                let front = (rise - params.intro[0] + 0.45) / 0.4;
                v += params.intro[1]
                    * (-(front * front)).exp()
                    * ang
                    * core
                    * mix(0.3, 1.0, wave)
                    * 0.5;
            }

            let mut ink = hw_ramp(v, &params.colors, params.color_count);
            let feather = hw_feather(uv_x, fade * 0.34) * feather_y;
            for ch in &mut ink {
                *ch *= feather;
            }
            let speck = (hw_speckle(frag_x, frag_y, params.seed) - 0.5) * GRAIN
                + (hw_hash12(frag_x, frag_y) - 0.5) / 255.0;

            let ink_a = ink[3].clamp(0.0, 1.0);
            let fg_r = (ink[0] + speck * ink_a).clamp(0.0, ink_a) * opacity;
            let fg_g = (ink[1] + speck * ink_a).clamp(0.0, ink_a) * opacity;
            let fg_b = (ink[2] + speck * ink_a).clamp(0.0, ink_a) * opacity;
            let fg_a = (ink_a * opacity).clamp(0.0, 1.0);

            if let Some(bg) = params.background {
                let inv_a = 1.0 - fg_a;
                let r_out = (fg_r + bg[0] * inv_a).clamp(0.0, 1.0);
                let g_out = (fg_g + bg[1] * inv_a).clamp(0.0, 1.0);
                let b_out = (fg_b + bg[2] * inv_a).clamp(0.0, 1.0);
                raw.extend([to_byte(b_out), to_byte(g_out), to_byte(r_out), 255]);
            } else if fg_a > 1e-4 {
                raw.extend([
                    to_byte(fg_b / fg_a),
                    to_byte(fg_g / fg_a),
                    to_byte(fg_r / fg_a),
                    to_byte(fg_a),
                ]);
            } else {
                raw.extend([0, 0, 0, 0]);
            }
        }
    }

    BakedFrame {
        width: bw,
        height: bh,
        bgra: raw,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_pink_params(w: u32, h: u32) -> HeatwaveParams {
        let mut colors = [[0.0; 3]; HEATWAVE_MAX_COLORS];
        colors[0] = [0.478, 0.0, 0.149];
        colors[1] = [0.827, 0.141, 0.380];
        colors[2] = [1.0, 0.216, 0.510];
        colors[3] = [1.0, 0.373, 0.812];
        colors[4] = [1.0, 0.686, 0.765];
        HeatwaveParams {
            width: w,
            height: h,
            colors,
            color_count: 5,
            background: Some([0.055, 0.055, 0.055]),
            ..HeatwaveParams::default()
        }
    }

    #[test]
    fn heatwave_dimensions_and_dark_pink_energy() {
        let frame = bake_heatwave(&sample_pink_params(32, 32));
        assert_eq!(frame.width, 32);
        assert_eq!(frame.height, 32);
        assert_eq!(frame.bgra.len(), 32 * 32 * 4);
        assert!(frame.bgra.chunks_exact(4).all(|px| px[3] == 255));
        // 中心波峰区域应明显亮于纯暗底且偏粉红（R > G）
        let bright_pink = frame
            .bgra
            .chunks_exact(4)
            .any(|px| px[2] > 140 && px[2] > px[1] + 40);
        assert!(bright_pink);
    }

    #[test]
    fn heatwave_time_progresses_and_handles_zero_size() {
        let mut p = sample_pink_params(0, 0);
        let tiny = bake_heatwave(&p);
        assert_eq!((tiny.width, tiny.height), (1, 1));

        p.width = 24;
        p.height = 24;
        let a = bake_heatwave(&p);
        p.time = 2.0;
        let b = bake_heatwave(&p);
        assert_ne!(a.bgra, b.bgra);
    }
}
