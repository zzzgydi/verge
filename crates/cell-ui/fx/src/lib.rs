// [INPUT]: 无外部 crate 依赖，仅使用 Rust 标准库浮点数学与 Vec<u8> 像素缓冲；依赖同目录子模块 heatwave 与 particle_rays。
// [OUTPUT]: 导出 BakedFrame、bake_aura（全屏光场 1/8 分辨率逐像素烘焙）、bake_lucy_shimmer（Lucy 输入栏下方 1/4 分辨率流光与 45° 菱格微符烘焙）、bake_heatwave（暗卡热浪逐像素烘焙）与 bake_particle_rays（暗卡光束与微尘双通道逐像素烘焙）及参数类型。
// [POS]: cell-ui/desktop/fx 的唯一叶 crate，由 cell-ui/desktop 的 effects/{aura,lucy_shimmer,heatwave,particle_rays}.rs 在后台线程调用，隔离纯 CPU 像素核以在 dev 档独立保持 O3。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 纯 CPU 逐像素特效烘焙数学核：全屏光场（aura）、Lucy 输入栏流光（lucy_shimmer）、暗卡热浪（heatwave）与暗卡光束微尘（particle_rays）。

mod heatwave;
mod particle_rays;

pub use heatwave::{
    HEATWAVE_MAX_COLORS, HEATWAVE_MAX_WAVES, HeatwaveParams, HeatwaveSource, bake_heatwave,
    heatwave_source_placement,
};
pub use particle_rays::{
    PARTICLE_RAYS_DEFAULT_COUNT, PARTICLE_RAYS_MAX_WAVES, ParticleRaysParams, bake_particle_rays,
};

/// 烘焙出的离屏位图原始缓冲：宽高与直通 alpha 的 BGRA 字节序列（与 GPUI RenderImage 字节序同构）
pub struct BakedFrame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

// ── 公共数学原语 ──

#[inline]
pub(crate) fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    if (e1 - e0).abs() < f32::EPSILON {
        return if x < e0 { 0.0 } else { 1.0 };
    }
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
pub(crate) fn fract(x: f32) -> f32 {
    x - x.floor()
}

#[inline]
pub(crate) fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
pub(crate) fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

#[inline]
pub(crate) fn to_byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 全屏光场（aura.frag / iOS CCAura 同配方）
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

const AURA_ALPHA: f32 = 0.5;
const AURA_DOWNSCALE: f32 = 8.0;
const AURA_SCALE: f32 = 1.2;
const AURA_MARGIN: f32 = 1.8;
const AURA_SPIN: [f32; 4] = [0.7, 0.9, 0.6, -0.7];
const AURA_SHAKE: [f32; 4] = [1.5, 1.3, 1.8, -1.5];
const AURA_DRIFT: (f32, f32) = (0.03, 0.02);

#[inline]
fn blob(uv: (f32, f32), center: (f32, f32), sigma: (f32, f32)) -> f32 {
    let d = ((uv.0 - center.0) / sigma.0, (uv.1 - center.1) / sigma.1);
    (-0.5 * (d.0 * d.0 + d.1 * d.1)).exp()
}

/// 绕抖动的中心转：与 aura.frag 的 mat2(c, -s, s, c) 同式
#[inline]
fn turn(uv: (f32, f32), speed: f32, shake: f32, phase: f32, time: f32) -> (f32, f32) {
    let wobble = (shake * time).sin();
    let center = (0.5 + AURA_DRIFT.0 * wobble, 0.5 + AURA_DRIFT.1 * wobble);
    let a = phase + speed * time;
    let (s, c) = a.sin_cos();
    let (dx, dy) = (uv.0 - center.0, uv.1 - center.1);
    (c * dx + s * dy + center.0, -s * dx + c * dy + center.1)
}

/// 按（宽高、时刻、进度、四色）逐像素算一帧全屏光场，返回自顶向下、直通 alpha 的 BGRA 缓冲
pub fn bake_aura(size: (f32, f32), time: f32, progress: f32, colors: [[f32; 3]; 4]) -> BakedFrame {
    let (w, h) = size;
    let bw = ((w / AURA_DOWNSCALE).round() as u32).max(1);
    let bh = ((h / AURA_DOWNSCALE).round() as u32).max(1);
    let side = w.max(h) * AURA_SCALE;
    let mut raw = Vec::with_capacity((bw * bh * 4) as usize);
    for row in 0..bh {
        // 自底向上的 y（GL 的 gl_FragCoord.y）
        let y = 1.0 - (row as f32 + 0.5) / bh as f32;
        for col in 0..bw {
            let x = (col as f32 + 0.5) / bw as f32;
            let uv = ((x - 0.5) * w / side + 0.5, (y - 0.5) * h / side + 0.5);
            let mut ink = colors[0];
            let green = blob(
                turn(uv, AURA_SPIN[1], AURA_SHAKE[1], 0.0, time),
                (0.70, 0.38),
                (0.13, 0.20),
            );
            ink = mix3(ink, colors[1], green);
            let blue = blob(
                turn(uv, AURA_SPIN[2], AURA_SHAKE[2], 0.0, time),
                (0.30, 0.62),
                (0.18, 0.16),
            );
            ink = mix3(ink, colors[2], blue);
            let red = blob(
                turn(uv, AURA_SPIN[3], AURA_SHAKE[3], 3.14, time),
                (0.30, 0.22),
                (0.16, 0.22),
            );
            ink = mix3(ink, colors[3], red);
            let rise = 1.0 - smoothstep(progress, progress * AURA_MARGIN, y);
            let a = (AURA_ALPHA * rise * progress).clamp(0.0, 1.0);
            raw.extend([to_byte(ink[2]), to_byte(ink[1]), to_byte(ink[0]), to_byte(a)]);
        }
    }
    BakedFrame {
        width: bw,
        height: bh,
        bgra: raw,
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// Lucy 输入栏流光（1:1 对译 iOS Shaders/CCLucyAura.metal / web INPUT_SHIMMER_FRAG）
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

const SHIMMER_DOWNSCALE: f32 = 4.0;
const INV_SQRT2: f32 = 0.707_106_78;
const ANCHOR_V: f32 = 0.30;

#[inline]
fn lc_permute(x: [f32; 3]) -> [f32; 3] {
    let f = |v: f32| {
        let y = (v * 34.0 + 1.0) * v;
        y - 289.0 * (y / 289.0).floor()
    };
    [f(x[0]), f(x[1]), f(x[2])]
}

fn lc_noise(vx: f32, vy: f32) -> f32 {
    const CX: f32 = 0.211_324_87;
    const CY: f32 = 0.366_025_4;
    const CZ: f32 = -0.577_350_26;
    const CW: f32 = 0.024_390_243;

    let s = (vx + vy) * CY;
    let ix = (vx + s).floor();
    let iy = (vy + s).floor();
    let t = (ix + iy) * CX;
    let x0x = vx - ix + t;
    let x0y = vy - iy + t;

    let (i1x, i1y) = if x0x > x0y { (1.0, 0.0) } else { (0.0, 1.0) };
    let x1x = x0x + CX - i1x;
    let x1y = x0y + CX - i1y;
    let x2x = x0x + CZ;
    let x2y = x0y + CZ;

    let ix = ix - 289.0 * (ix / 289.0).floor();
    let iy = iy - 289.0 * (iy / 289.0).floor();

    let p1 = lc_permute([iy, iy + i1y, iy + 1.0]);
    let p = lc_permute([p1[0] + ix, p1[1] + ix + i1x, p1[2] + ix + 1.0]);

    let mut m = [
        (0.5 - (x0x * x0x + x0y * x0y)).max(0.0),
        (0.5 - (x1x * x1x + x1y * x1y)).max(0.0),
        (0.5 - (x2x * x2x + x2y * x2y)).max(0.0),
    ];
    for v in &mut m {
        let sq = *v * *v;
        *v = sq * sq;
    }

    let x = [
        2.0 * fract(p[0] * CW) - 1.0,
        2.0 * fract(p[1] * CW) - 1.0,
        2.0 * fract(p[2] * CW) - 1.0,
    ];
    let h = [x[0].abs() - 0.5, x[1].abs() - 0.5, x[2].abs() - 0.5];
    let a0 = [
        x[0] - (x[0] + 0.5).floor(),
        x[1] - (x[1] + 0.5).floor(),
        x[2] - (x[2] + 0.5).floor(),
    ];

    for k in 0..3 {
        m[k] *= 1.792_842_9 - 0.853_734_73 * (a0[k] * a0[k] + h[k] * h[k]);
    }
    let g0 = a0[0] * x0x + h[0] * x0y;
    let g1 = a0[1] * x1x + h[1] * x1y;
    let g2 = a0[2] * x2x + h[2] * x2y;
    130.0 * (m[0] * g0 + m[1] * g1 + m[2] * g2)
}

#[inline]
fn lc_hash(px: f32, py: f32) -> f32 {
    let mut qx = fract(px * 0.1031);
    let mut qy = fract(py * 0.1030);
    let mut qz = fract(px * 0.0973);
    let d = qx * (qy + 33.33) + qy * (qz + 33.33) + qz * (qx + 33.33);
    qx += d;
    qy += d;
    qz += d;
    fract((qx + qy) * qz)
}

fn lc_pink_ramp(k: f32, pale: [f32; 3], neon: [f32; 3], light: [f32; 3], mist: [f32; 3]) -> [f32; 3] {
    let t = k.clamp(0.0, 1.0);
    let warm_start = mix3(pale, neon, 0.42);
    let orchid_settle = mix3(light, pale, 0.46);
    if t < 0.42 {
        mix3(warm_start, neon, smoothstep(0.0, 0.42, t))
    } else if t < 0.78 {
        mix3(neon, light, smoothstep(0.42, 0.78, t))
    } else {
        mix3(light, mix3(orchid_settle, mist, 0.25), smoothstep(0.78, 1.0, t))
    }
}

fn lc_micro_glyph(px: f32, py: f32, shape_hash: f32, radius: f32, feather: f32) -> f32 {
    let ax = px.abs();
    let ay = py.abs();
    let len = (px * px + py * py).sqrt();
    let d = if shape_hash < 0.44 {
        (ax.powf(0.68) + ay.powf(0.68)).powf(1.0 / 0.68) * 0.96
    } else if shape_hash < 0.70 {
        mix(ax.max(ay), len, 0.32) * 1.15
    } else if shape_hash < 0.88 {
        (ax * 2.85).max(ay).min((ay * 2.85).max(ax)) * 1.02
    } else {
        len * 1.18
    };
    let core = 1.0 - smoothstep((radius - feather).max(0.0), radius + feather, d);
    let halo = (-d * d / (radius * radius * 2.2).max(0.004)).exp() * 0.28;
    (core + halo * smoothstep(0.03, 0.14, radius)).clamp(0.0, 1.0)
}

fn lc_sparkle_matrix(ptx: f32, pty: f32, t: f32, field_weight: f32, still: bool) -> (f32, f32) {
    if field_weight <= 0.015 {
        return (0.0, 0.0);
    }
    let flow_y = 9.5;
    let (dx, dy) = if still {
        (0.0, 0.0)
    } else {
        ((t * 0.42).sin() * 3.5, flow_y * t)
    };
    let qx = ptx + dx;
    let qy = pty + dy;
    let rotx = (qx + qy) * INV_SQRT2 / 9.2;
    let roty = (qy - qx) * INV_SQRT2 / 9.2;
    let cx = rotx.floor();
    let cy = roty.floor();
    let fx = fract(rotx) - 0.5;
    let fy = fract(roty) - 0.5;

    let h1 = lc_hash(cx, cy);
    let h2 = lc_hash(cx + 17.3, cy + 41.9);
    let h3 = lc_hash(cx + 53.1, cy + 11.7);

    let cyc = (if still { 0.35 } else { t * (0.42 + 0.52 * h2) }) + h1 * 7.0;
    let ph = cyc - cyc.floor();
    let life = smoothstep(0.0, 0.24, ph) * (1.0 - smoothstep(0.70, 1.0, ph));
    let life_wave = mix(0.28, 1.0, life);

    let scramble_beat = if still {
        0.0
    } else {
        (t * (1.4 + 1.6 * h3) + h1 * 9.0).floor()
    };
    let shape_hash = lc_hash(
        cx * 1.31 + scramble_beat * 17.17,
        cy * 1.31 + scramble_beat * 17.17,
    );

    let flick_beat = if still {
        0.0
    } else {
        (t * 3.5 + h1 * 3.0).floor()
    };
    let pop = if still {
        0.0
    } else if lc_hash(cx * 0.73 + flick_beat * 9.13, cy * 0.73 + flick_beat * 9.13) >= 0.85 {
        1.0
    } else {
        0.0
    };

    let size_factor = field_weight.clamp(0.0, 1.0).powf(0.78);
    let radius = mix(0.04, 0.27, size_factor) * (0.65 + 0.35 * h3 + 0.22 * pop);
    let main_mask = lc_micro_glyph(fx, fy, shape_hash, radius, 0.125)
        * life_wave
        * smoothstep(0.02, 0.28, field_weight);

    let (d2x, d2y) = if still {
        (0.0, 0.0)
    } else {
        (-(t * 0.35).cos() * 5.0, flow_y * 1.55 * t)
    };
    let g2x = (ptx + d2x) / 17.5;
    let g2y = (pty + d2y) / 17.5;
    let c2x = g2x.floor();
    let c2y = g2y.floor();
    let f2x = fract(g2x) - 0.5;
    let f2y = fract(g2y) - 0.5;
    let s1 = lc_hash(c2x + 91.7, c2y + 23.4);
    let s2 = lc_hash(c2x + 14.9, c2y + 77.2);
    let mut dust_mask = 0.0;
    let mut dust_pop = 0.0;
    if s1 < 0.28 {
        let (bx, by) = if still {
            (0.0, 0.0)
        } else {
            (
                0.16 * (t * (0.9 + s2) + s1 * 6.28).sin(),
                0.16 * (t * (1.1 + s1) + s2 * 6.28).cos(),
            )
        };
        let cyc2 = (if still { 0.5 } else { t * (0.55 + 0.45 * s2) }) + s1 * 11.0;
        let ph2 = fract(cyc2);
        let env2 = smoothstep(0.0, 0.25, ph2) * (1.0 - smoothstep(0.68, 1.0, ph2));
        let r2 = mix(0.035, 0.15, size_factor) * (0.7 + 0.5 * s2);
        dust_mask = lc_micro_glyph(f2x - bx, f2y - by, s2, r2, 0.10)
            * env2
            * smoothstep(0.08, 0.42, field_weight);
        let pop2 = if lc_hash(c2x + (t * 3.2).floor() * 5.7, c2y + (t * 3.2).floor() * 5.7) >= 0.80
        {
            1.0
        } else {
            0.0
        };
        dust_pop = dust_mask * (0.65 + 0.35 * pop2);
    }

    let combined = (main_mask + dust_mask * 0.85).clamp(0.0, 1.0);
    let flash = (main_mask * (0.28 + 0.72 * pop) + dust_pop * 0.85).clamp(0.0, 1.0);
    (combined, flash)
}

/// 按（宽高、已播秒数、暗色标记、减弱动效标记、四色）逐像素烘焙 Lucy 输入栏流光帧，返回直通 alpha 的 BGRA 缓冲
pub fn bake_lucy_shimmer(
    size: (f32, f32),
    elapsed: f32,
    dark: bool,
    still: bool,
    tones: [[f32; 3]; 4],
) -> BakedFrame {
    let (w, h) = size;
    let bw = ((w / SHIMMER_DOWNSCALE).round() as u32).max(1);
    let bh = ((h / SHIMMER_DOWNSCALE).round() as u32).max(1);
    let mut raw = Vec::with_capacity((bw * bh * 4) as usize);

    let rise = if still { 1.0 } else { smoothstep(0.0, 0.52, elapsed) };
    let settle = if still { 1.0 } else { smoothstep(1.45, 2.75, elapsed) };
    let surge = if still { 0.0 } else { rise * (1.0 - settle) };
    let ambient = if still { 1.0 } else { smoothstep(0.18, 0.85, elapsed) };
    let energy = mix(0.24 * ambient, 1.0, surge);

    let reach = mix((ANCHOR_V * 1.55).max(0.30), 0.86, surge);
    let t = if still { 1.8 } else { elapsed };
    let sweep = if still { 0.85 } else { ((t - 0.22) / 1.40).clamp(0.0, 1.0) };
    let dot_gate = (0.10 * ambient + 0.90 * surge).clamp(0.0, 1.0);
    let max_alpha = if dark { 0.64 } else { 0.74 };
    let cap_alpha = if dark { 0.78 } else { 0.84 };

    let [c_pale, c_neon, c_light, c_mist] = tones;
    let cx0 = 0.50 + 0.14 * (t * 0.76).sin();
    let cx_l = 0.22 + 0.15 * (t * 0.45 + 0.4).sin();
    let cx_r = 0.78 + 0.15 * (t * 0.41 + 1.3).cos();
    let lobe_l_amp = 0.82 + 0.18 * (t * 0.62).sin();
    let lobe_r_amp = 0.82 + 0.18 * (t * 0.58).cos();
    let hero_amp = 0.28 + 0.72 * surge;

    for row in 0..bh {
        let uv_y = (row as f32 + 0.5) / bh as f32;
        let v = 1.0 - uv_y;
        let pty = uv_y * h;
        let under_band = (-((v - ANCHOR_V * 0.55) / (ANCHOR_V * 1.10).max(0.18)).powi(2)).exp();
        let top_feather = smoothstep(1.0, 0.55, v);
        let core_lift = (-(v / (ANCHOR_V * 1.15).max(0.18)).powf(1.8)).exp();
        let warp_y_fade = smoothstep(0.0, 0.50, v);

        for col in 0..bw {
            let x = (col as f32 + 0.5) / bw as f32;
            let ptx = x * w;

            let warp_x = lc_noise(x * 0.92 + t * 0.22, v * 0.85 - t * 0.16) * 0.12;
            let warp_y = lc_noise(x * 1.10 - t * 0.18 + 3.7, v * 0.95 + t * 0.14) * 0.055;
            let dv = ((v + warp_y * warp_y_fade) / reach.max(0.01)).max(0.0);
            let dv2 = dv * dv;

            let cushion = (-dv2 * 2.65).exp();
            let dx0 = (x - cx0 + warp_x * 0.55) / 0.74;
            let hero_dome = (-(dx0 * dx0 + dv2 * 2.05)).exp() * hero_amp;

            let dx_l = (x - cx_l + warp_x * 0.45) / 0.68;
            let dx_r = (x - cx_r - warp_x * 0.45) / 0.68;
            let lobe_l = (-(dx_l * dx_l + dv2 * 2.85)).exp() * lobe_l_amp;
            let lobe_r = (-(dx_r * dx_r + dv2 * 2.85)).exp() * lobe_r_amp;
            let lobes = (lobe_l + lobe_r) * 0.46;

            let sheen = 0.5 + 0.5 * (x * 2.8 - t * 1.85 + warp_x * 3.2).sin();
            let shimmer = 1.0 + (sheen - 0.45) * (0.20 + 0.18 * surge) * under_band;
            let density = ((cushion * 0.58 + hero_dome * 0.56 + lobes * 0.36) * shimmer)
                .clamp(0.0, 1.20)
                * top_feather;

            let spatial = (1.0 - x) * 0.32 + v * 0.14 + warp_x * 0.55;
            let idle_drift = 0.14 * (t * 0.42 + x * 1.6).sin();
            let mut rgb = lc_pink_ramp(
                sweep * 0.82 + spatial * 0.30 + idle_drift,
                c_pale,
                c_neon,
                c_light,
                c_mist,
            );
            rgb = if !dark {
                mix3(
                    rgb,
                    mix3(c_pale, [1.0, 1.0, 1.0], 0.16),
                    core_lift * (0.24 + 0.14 * sheen),
                )
            } else {
                mix3(rgb, mix3(c_neon, c_light, 0.45), core_lift * 0.30)
            };

            let (sp_x, sp_y) = lc_sparkle_matrix(ptx, pty, t, density * dot_gate, still);
            let dot_tint = if !dark {
                mix3(
                    mix3(c_pale, [1.0, 1.0, 1.0], 0.55),
                    mix3(c_light, [1.0, 1.0, 1.0], 0.38),
                    sp_y,
                )
            } else {
                mix3(mix3(c_pale, c_light, 0.45), [1.0, 0.90, 0.96], sp_y)
            };
            let dot_boost = sp_x * dot_gate * if dark { 0.78 } else { 0.62 };
            rgb = mix3(rgb, dot_tint, dot_boost.clamp(0.0, 0.85));

            let alpha =
                ((density * energy + sp_x * dot_gate * 0.24) * max_alpha).clamp(0.0, cap_alpha);
            // GPUI RenderImage 使用直通 alpha 的 BGRA 字节序
            raw.extend([
                to_byte(rgb[2]),
                to_byte(rgb[1]),
                to_byte(rgb[0]),
                to_byte(alpha),
            ]);
        }
    }

    BakedFrame {
        width: bw,
        height: bh,
        bgra: raw,
    }
}
