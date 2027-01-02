// [INPUT]: 依赖同 crate 根模块的 BakedFrame 与公共浮点原语（smoothstep · fract · mix · mix3 · to_byte）；数学方程逐行对译 cell-ui/shaders/glsl/ccparticlerays/（field_common.glsl · beam.frag · dust.vert · dust.frag）与 iOS CCParticleRays.swift / CCParticleRays.metal。
// [OUTPUT]: 导出 PARTICLE_RAYS_MAX_WAVES、PARTICLE_RAYS_DEFAULT_COUNT、ParticleRaysParams 与 bake_particle_rays（暗卡粉色光束 + 加法混合微尘双通道逐像素 BGRA 烘焙核）。
// [POS]: cell-ui/desktop/fx 的光束微尘纯 CPU 像素核，供 cell-ui/desktop 的 effects/particle_rays.rs 在后台线程按卡片像素与粒子预算调用。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 暗卡光束微尘逐像素烘焙核（1:1 对译 `cell-ui/shaders/glsl/ccparticlerays/` 与 iOS `CCParticleRays`）。

use crate::{BakedFrame, fract, mix, mix3, smoothstep, to_byte};

/// 同时在场的最大交互涟漪数（与 `field_common.glsl` 的 `kParticleRaysMaxWaves` 同值）
pub const PARTICLE_RAYS_MAX_WAVES: usize = 6;
/// 桌面卡片分辨率下按 CPU 预算折算的默认微尘粒数（支持外部在 0..=16_500 内覆写）
pub const PARTICLE_RAYS_DEFAULT_COUNT: usize = 720;

const MAX_PARTICLES: usize = 16_500;
const ORIGIN_X: f32 = 0.5;
const PARTICLE_SIZE: f32 = 1.0;

/// 单帧光束微尘烘焙输入参数（调用方按设计系统色板、设备功耗档位与交互态填充）
#[derive(Clone, Debug, PartialEq)]
pub struct ParticleRaysParams {
    pub width: u32,
    pub height: u32,
    pub time: f32,
    pub clock: f32,
    pub reveal: f32,
    pub tint: [f32; 3],
    pub dust_color: [f32; 3],
    /// `Some(bg)` 时按 iOS 预乘合成压在暗底上输出不透明帧；`None` 时输出直通 alpha 透明帧
    pub background: Option<[f32; 3]>,
    pub intensity: f32,
    pub spread: f32,
    pub length: f32,
    pub ray_count: f32,
    pub particle_count: usize,
    pub light: bool,
    /// `(px * aspect, py, radius, strength)`
    pub pointer: [f32; 4],
    /// 最多 6 道交互涟漪，每道为 `[x, y, age, strength]`
    pub waves: [[f32; 4]; PARTICLE_RAYS_MAX_WAVES],
    pub wave_count: usize,
}

impl Default for ParticleRaysParams {
    fn default() -> Self {
        Self {
            width: 1,
            height: 1,
            time: 0.0,
            clock: 0.0,
            reveal: 1.0,
            tint: [1.0, 0.216, 0.510],
            dust_color: [1.0, 0.686, 0.765],
            background: None,
            intensity: 1.0,
            spread: 1.0,
            length: 1.0,
            ray_count: 12.0,
            particle_count: PARTICLE_RAYS_DEFAULT_COUNT,
            light: false,
            pointer: [0.0; 4],
            waves: [[0.0; 4]; PARTICLE_RAYS_MAX_WAVES],
            wave_count: 0,
        }
    }
}

#[inline]
fn pr_bell(x: f32) -> f32 {
    (-(x * x)).exp()
}

#[inline]
fn pr_hash(n: f32) -> f32 {
    let mut vx = fract(n * 0.1031);
    let mut vy = fract(n * 0.11369);
    let mut vz = fract(n * 0.13787);
    let d = vx * (vy + 19.19) + vy * (vz + 19.19) + vz * (vx + 19.19);
    vx += d;
    vy += d;
    vz += d;
    fract((vx + vy) * vz)
}

#[inline]
fn pr_aperture(px: f32, py: f32, rays: f32, time: f32) -> f32 {
    let mut x = px * rays / (0.52 * (1.0 + 2.15 * py).max(0.45));
    x += 0.19 * (1.72 * x + 3.8).sin() + 0.08 * (3.1 * x + 0.24 * time).sin() - 0.16;
    let slit = (x + 0.5).floor();
    let seed = pr_hash(slit + 24.0);
    let shift = 0.09 * (slit * 4.1 + time * 0.24).sin() + 0.065 * (time * 0.51 + seed * 31.0).sin();
    let d = x - slit - shift;
    let shaft = pr_bell(d / (0.14 + 0.2 * seed)) + 0.29 * pr_bell((d - 0.14) * 7.0);
    let flutter = 0.7 + 0.30 * (time * 0.46 + seed * 47.0).sin();
    let edge = 1.0 - smoothstep(0.3, 0.50, x.abs() / rays);
    let fringes = 1.0 - smoothstep(0.31, 0.49, (x - slit).abs());
    shaft * flutter * (0.58 + seed) * edge * fringes
}

#[inline]
fn pr_illumination(px: f32, py: f32, shafts: f32) -> f32 {
    let y = py.max(0.0);
    let a = pr_bell(px / (0.127 + 0.035 * y));
    let b = pr_bell(px / (0.249 + 0.105 * y));
    let c = pr_bell(px / (0.65 + 0.06 * y));
    let column =
        0.71 * a * pr_bell(y * 3.88) + 0.30 * b * pr_bell(y * 1.83) + 0.088 * c * pr_bell(y * 1.79);
    let mut plume = 0.24 * pr_bell(px / (0.056 + 0.108 * y)) * pr_bell((y - 0.36) * 3.47);
    plume += 0.066 * pr_bell(px / 0.19) * pr_bell((y - 0.69) * 6.2);
    plume += 0.043 * pr_bell(px / 0.08) * pr_bell((y - 0.46) * 12.0);
    let fan = pr_bell(px / (0.208 + 0.34 * y));
    let contrast = 0.33 - 0.17 * pr_bell(px / (0.060 + 0.14 * y));
    let streaks = (shafts - 0.19) * contrast * pr_bell(y * 4.65) * fan;
    (column + plume + streaks).max(0.0)
        * smoothstep(-0.2, 0.0, py)
        * (1.0 - smoothstep(0.83, 1.1, y))
}

#[inline]
fn pr_opening(py: f32, reveal: f32) -> f32 {
    let delay = py.max(0.0) * 0.395;
    let elapsed = reveal * 1.6;
    let front = smoothstep(-0.065, 0.57, elapsed - delay);
    let ignition = 0.21 * pr_bell((elapsed - 0.12) / 0.12) * pr_bell(py / 0.067);
    mix(front + ignition, 1.0, smoothstep(0.4, 0.625, elapsed)) * smoothstep(0.0, 0.075, reveal)
}

/// 逐像素烘焙一帧暗卡光束微尘（Pass 1 光束场 + Pass 2 加法混合微尘光斑），返回自顶向下、直通 alpha 的 BGRA 缓冲
pub fn bake_particle_rays(params: &ParticleRaysParams) -> BakedFrame {
    let bw = params.width.max(1);
    let bh = params.height.max(1);
    let rw = bw as f32;
    let rh = bh as f32;
    let aspect = rw / rh;

    let spread = params.spread.max(0.01);
    let length = params.length.max(0.01);
    let rays = params.ray_count.max(1.0);
    let intensity = params.intensity.max(0.0);
    let reveal = params.reveal.clamp(0.0, 1.0);
    let time = params.time;
    let clock = params.clock;
    let tint = params.tint;
    let dust_color = params.dust_color;
    let light = params.light;
    let wave_count = params.wave_count.min(PARTICLE_RAYS_MAX_WAVES);
    let waves = &params.waves[..wave_count];
    let particle_count = params.particle_count.min(MAX_PARTICLES);

    let source_x = ORIGIN_X * aspect;
    let source_y = 0.0f32;
    let scale_x = spread * aspect.clamp(0.46, 1.0);
    let scale_y = length;
    let inv_scale_x = 1.0 / scale_x;
    let inv_scale_y = 1.0 / scale_y;
    let inv_rh = 1.0 / rh;

    let total_px = (bw as usize) * (bh as usize);
    let mut accum = vec![[0.0f32; 4]; total_px];

    // ── Pass 1：全屏光束通道（对齐 ccParticleRaysBeamFragment） ──
    for row in 0..bh {
        let point_y = (row as f32 + 0.5) * inv_rh;
        let frag_y = (bh - 1 - row) as f32 + 0.5;
        let row_offset = (row as usize) * (bw as usize);

        for col in 0..bw {
            let point_x = (col as f32 + 0.5) * inv_rh;
            let mut bend_x = 0.0f32;
            let mut bend_y = 0.0f32;
            let mut pulse = 0.0f32;

            for w in waves {
                let dx = point_x - w[0];
                let dy = point_y - w[1];
                let r = (dx * dx + dy * dy).sqrt();
                let t = w[2] - r / 1.38;
                if !(-0.25..=0.45).contains(&t) {
                    continue;
                }
                let attenuation = (-1.75 * r).exp();
                let strength = w[3] * attenuation;
                let phase = (t - 0.032) * 11.8;
                let bow = (1.0 - 1.18 * phase) * pr_bell(phase) * smoothstep(0.0, 0.045, w[2]);
                let scale_b = 0.0188 * strength * bow / r.max(0.03);
                bend_x += dx * scale_b;
                bend_y += dy * scale_b;
                pulse += strength * attenuation * pr_bell((t - 0.08) * 8.0) * smoothstep(-0.06, 0.04, t);
            }

            let px = (point_x - source_x - bend_x) * inv_scale_x;
            let py = (point_y - source_y - bend_y) * inv_scale_y;
            let beam = pr_illumination(px, py, pr_aperture(px, py, rays, time));
            let energy = beam * pr_opening(py, reveal) * intensity * (1.0 + 0.39 * pulse);

            let frag_x = col as f32 + 0.5;
            let grain = fract(52.982 * fract(frag_x * 0.067_110_56 + frag_y * 0.005_837_15)) - 0.5;
            let y = py.max(0.0);
            let hot =
                pr_bell(px / (0.079 + 0.08 * y)) * (0.147 + 0.30 * smoothstep(0.79, 1.58, energy));
            let scatter = 0.056 * smoothstep(0.025, 0.48, y) * pr_bell(px / (0.18 + 0.09 * y));

            let lift = 0.40 + 0.5 * smoothstep(0.0, 0.75, energy);
            let chroma = [
                tint[0] * mix(tint[0], 1.0, lift),
                tint[1] * mix(tint[1], 1.0, lift),
                tint[2] * mix(tint[2], 1.0, lift),
            ];
            let white_mix = 0.78 * hot + scatter;
            let mixed = mix3(chroma, [1.0, 1.0, 1.0], white_mix);
            let mut r_c = energy * mixed[0];
            let mut g_c = energy * mixed[1];
            let mut b_c = energy * mixed[2]
                + energy * 0.025 * (1.0 - tint[2]) * (1.0 - smoothstep(0.2, 1.0, energy));
            let dither = grain * energy.min(0.004);
            r_c = (r_c + dither).max(0.0);
            g_c = (g_c + dither).max(0.0);
            b_c = (b_c + dither).max(0.0);

            let (out_r, out_g, out_b, out_a) = if light {
                let a = (energy * 0.83).min(0.94);
                let l = mix3(tint, [1.0, 1.0, 1.0], hot * 0.68);
                (l[0] * a, l[1] * a, l[2] * a, a)
            } else {
                let a = r_c.max(g_c).max(b_c);
                (r_c, g_c, b_c, a)
            };

            accum[row_offset + col as usize] = [
                out_r.clamp(0.0, 1.0),
                out_g.clamp(0.0, 1.0),
                out_b.clamp(0.0, 1.0),
                out_a.clamp(0.0, 1.0),
            ];
        }
    }

    // ── Pass 2：微尘粒子光斑（对齐 ccParticleRaysDustVertex + Fragment，暗底加法混合 ONE, ONE） ──
    let ptr = params.pointer;
    let bw_i = bw as i32;
    let bh_i = bh as i32;

    for iid in 0..particle_count {
        let id = (iid as f32) + 1.0;
        let phase = pr_hash(id + 50_231.0) * std::f32::consts::TAU;
        let depth = pr_hash(id + 981.0) * 2.0 - 1.0;
        let z = depth * depth;
        let y = fract(pr_hash(id * 1.21) + time * (0.0019 + 0.0013 * depth)) * 1.24 - 0.12;
        let radius = (-2.0 * pr_hash(id + 7_777.0).clamp(0.000_01, 1.0).ln())
            .max(0.0)
            .sqrt();
        let mut x = radius * phase.cos() * (0.155 + 0.01 * y + 0.11 * z);
        x *= 1.0 - 0.37 * pr_bell((y - 0.40) * 5.0) * (1.0 - z);

        let mut px = x + 0.018 * (16.0 * y + 6.0 * depth + 0.4 * time).sin() * (39.0 * x + depth).cos();
        let mut py = y + 0.011 * (24.0 * x + 0.31 * time).cos() * (43.0 * y + 7.0 * depth).sin();
        let drift_x = (time * 0.39 + y * 18.0 + phase).sin();
        let drift_y = (time * 0.26 + x * 25.0 + phase).cos();
        let drift_scale = 0.01 + 0.018 * z;
        px += drift_scale * drift_x;
        py += drift_scale * drift_y;

        let mut point_x = source_x + px * scale_x;
        let mut point_y = source_y + py * scale_y;

        let seed = pr_hash(id + 2_488.0);
        let twinkle = 0.5 + 0.5 * (time * (1.2 + 2.1 * seed) + phase * 7.0).sin();

        let (hover, flicker) = if ptr[3] > 0.0 && ptr[2] > 0.0 {
            let off_x = point_x - ptr[0];
            let off_y = point_y - ptr[1];
            let off_len = (off_x * off_x + off_y * off_y).sqrt();
            let h = 0.68 * ptr[3] * (1.0 - smoothstep(0.0, ptr[2], off_len));
            let fl = 0.5 + 0.5 * (clock * (14.0 + seed * 22.0) + phase).sin();
            if h > 0.0 {
                point_x += h * (0.038 * off_x + 0.003 * (clock * 10.0 + phase).sin());
                point_y += h * (0.038 * off_y + 0.003 * (clock * 7.0 + phase).cos());
            }
            (h, fl)
        } else {
            (0.0, 0.5)
        };

        let mut trail_x = 0.000_48 * drift_x;
        let mut trail_y = 0.000_41 * (phase * 11.0).sin();
        let mut vel_x = 0.0f32;
        let mut vel_y = 0.0f32;
        let mut flash = 0.0f32;
        let mut disp_x = 0.0f32;
        let mut disp_y = 0.0f32;

        for w in waves {
            let dx = point_x - w[0];
            let dy = point_y - w[1];
            let r = (dx * dx + dy * dy).sqrt().max(0.000_01);
            let t = (w[2] - r / (1.38 + 0.26 * depth)) / 0.24;
            if t <= 0.0 || t > 4.5 {
                continue;
            }
            let dir_x = dx / r;
            let dir_y = dy / r;
            let strength = w[3] * (-3.1 * r).exp() * (0.94 + 0.38 * depth + 0.2 * drift_y);
            let envelope = strength * (1.0 - t).exp() * (1.0 - smoothstep(2.2, 4.5, t));
            disp_x += dir_x * (0.101 * t * envelope);
            disp_y += dir_y * (0.101 * t * envelope);
            let vel_k = 0.0046 * (1.0 - t) * envelope * smoothstep(0.0, 0.08, t);
            vel_x += dir_x * vel_k;
            vel_y += dir_y * vel_k;
            flash += (envelope * (1.0 - t)).max(0.0) * smoothstep(0.0, 0.08, t);
        }
        point_x += disp_x;
        point_y += disp_y;
        trail_x += vel_x;
        trail_y += vel_y;

        let shafts = pr_aperture(px, py, rays, time);
        let beam = pr_illumination(px, py, shafts);
        let lit = (0.34 + 0.66 * pr_bell(px / (0.17 + 0.25 * py.max(0.0))))
            * (1.0 - smoothstep(0.53, 1.03, py));
        let mut power = (0.16 + 1.05 * beam + 0.64 * lit + shafts * 0.58)
            * smoothstep(-0.095, 0.03, py)
            * (1.0 - smoothstep(0.78, 1.03, py))
            * pr_bell((py - 0.36) * 1.6);
        power *= smoothstep(0.0, 0.13, reveal * 1.6 - 0.43 * py.max(0.0) - 0.15 * seed);
        if power <= 0.0001 {
            continue;
        }
        let s2 = seed * seed;
        let s4 = s2 * s2;
        let s8 = s4 * s4;
        let s16 = s8 * s8;
        power *= (0.09 + 0.41 * s2 + 0.52 * s16) * (0.54 + 0.46 * twinkle);
        power *= 0.22 + 0.44 * smoothstep(0.02, 0.24, py) + 0.49 * smoothstep(0.5, 0.8, py);
        power *= 0.855 + 0.82 * shafts
            - 0.40 * pr_bell(px / (0.035 + 0.07 * py)) * pr_bell(py * 3.0);
        power *= 1.0 + 0.43 * pr_bell((py - 0.21) * 6.0) * pr_bell((px.abs() - 0.13) * 12.0);
        let f3 = flicker * flicker * flicker;
        power *= intensity * (1.0 + 3.2 * hover * f3 + 0.12 * flash);

        let motion = smoothstep(0.0008, 0.005, (vel_x * vel_x + vel_y * vel_y).sqrt());
        if motion > 0.0 {
            let spx = px + disp_x * inv_scale_x;
            let spy = py + disp_y * inv_scale_y;
            let glint = pr_illumination(spx, spy, pr_aperture(spx, spy, rays, time));
            power *= mix(1.0, 0.16 + 0.80 * smoothstep(0.025, 0.73, glint), motion);
        }

        let z2 = z * z;
        let blur = z2 * z2 * z;
        let sharp = 0.000_43 + 0.000_79 * pr_hash(id + 521.0) + 0.0001 * seed;
        let width_u = PARTICLE_SIZE * (sharp + 0.0064 * blur);
        let sigma = (0.60 * inv_rh).max(width_u);
        let streak = (trail_x * trail_x + trail_y * trail_y).sqrt();
        let major = sigma + streak;
        let focus = 1.0 - blur;
        power *= (0.88 / (1.0 + 6.0 * blur))
            * (width_u / sigma).min(1.0)
            * (sigma / major).max(1e-6).powf(0.91);

        let mut color = mix3(tint, dust_color, 0.60 + 0.40 * seed);
        color = mix3(
            color,
            [1.0, 1.0, 1.0],
            0.49 * pr_bell(px / 0.067) * smoothstep(0.09, 0.32, py),
        );
        color = mix3(
            color,
            [1.0, 1.0, 1.0],
            (0.32 * power + 0.35 * hover * flicker).min(0.86),
        );
        if light {
            color = mix3(
                dust_color,
                [1.0, 1.0, 1.0],
                (smoothstep(0.26, 0.63, beam) + 0.35 * flicker * hover).min(1.0),
            );
            power *= 1.38;
        }
        if power <= 0.0001 {
            continue;
        }

        let (along_x, along_y) = if streak > 0.000_000_1 {
            (trail_x / streak, trail_y / streak)
        } else {
            (1.0, 0.0)
        };
        let across_x = -along_y;
        let across_y = along_x;
        let extent = (3.4 + 6.0 * power).min(5.0);

        let ext_major = extent * major;
        let ext_sigma = extent * sigma;
        let half_x_px = (along_x.abs() * ext_major + across_x.abs() * ext_sigma) * rh;
        let half_y_px = (along_y.abs() * ext_major + across_y.abs() * ext_sigma) * rh;
        let center_x_px = point_x * rh;
        let center_y_px = point_y * rh;

        let min_x = (center_x_px - half_x_px).floor() as i32;
        let max_x = (center_x_px + half_x_px).ceil() as i32;
        let min_y = (center_y_px - half_y_px).floor() as i32;
        let max_y = (center_y_px + half_y_px).ceil() as i32;
        if max_x < 0 || max_y < 0 || min_x >= bw_i || min_y >= bh_i {
            continue;
        }
        let x0 = min_x.max(0) as usize;
        let x1 = max_x.min(bw_i - 1) as usize;
        let y0 = min_y.max(0) as usize;
        let y1 = max_y.min(bh_i - 1) as usize;

        let inv_major = 1.0 / major;
        let inv_sigma = 1.0 / sigma;
        let color_sq = [
            color[0] * color[0],
            color[1] * color[1],
            color[2] * color[2],
        ];

        for py_idx in y0..=y1 {
            let sample_y = (py_idx as f32 + 0.5) * inv_rh;
            let dy = sample_y - point_y;
            let row_offset = py_idx * (bw as usize);

            for px_idx in x0..=x1 {
                let sample_x = (px_idx as f32 + 0.5) * inv_rh;
                let dx = sample_x - point_x;
                let u = (dx * along_x + dy * along_y) * inv_major;
                let v = (dx * across_x + dy * across_y) * inv_sigma;
                if u.abs() > extent || v.abs() > extent {
                    continue;
                }
                let d = u * u + v * v;
                let soft = 0.54 * (1.0 - smoothstep(0.36, 1.7, d));
                let spot = mix(soft, (-0.72 * d).exp(), focus);
                let energy = power * (spot + 0.155 * (-0.14 * d).exp());
                let a = energy.min(1.0);
                if a <= 1e-4 {
                    continue;
                }
                let slot = &mut accum[row_offset + px_idx];
                if light {
                    slot[0] = (slot[0] + color[0] * a).min(1.0);
                    slot[1] = (slot[1] + color[1] * a).min(1.0);
                    slot[2] = (slot[2] + color[2] * a).min(1.0);
                } else {
                    slot[0] = (slot[0] + mix(color_sq[0], color[0], spot) * a).min(1.0);
                    slot[1] = (slot[1] + mix(color_sq[1], color[1], spot) * a).min(1.0);
                    slot[2] = (slot[2] + mix(color_sq[2], color[2], spot) * a).min(1.0);
                }
                slot[3] = (slot[3] + a).min(1.0);
            }
        }
    }

    // ── Pass 3：压在暗底（或直通 alpha）转 BGRA ──
    let mut raw = Vec::with_capacity(total_px * 4);
    if let Some(bg) = params.background {
        for px in accum {
            let inv_a = 1.0 - px[3];
            let r_out = (px[0] + bg[0] * inv_a).clamp(0.0, 1.0);
            let g_out = (px[1] + bg[1] * inv_a).clamp(0.0, 1.0);
            let b_out = (px[2] + bg[2] * inv_a).clamp(0.0, 1.0);
            raw.extend([to_byte(b_out), to_byte(g_out), to_byte(r_out), 255]);
        }
    } else {
        for px in accum {
            let a = px[3];
            if a > 1e-4 {
                raw.extend([
                    to_byte(px[2] / a),
                    to_byte(px[1] / a),
                    to_byte(px[0] / a),
                    to_byte(a),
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

    fn sample_pink_rays(w: u32, h: u32) -> ParticleRaysParams {
        ParticleRaysParams {
            width: w,
            height: h,
            tint: [1.0, 0.216, 0.510],
            dust_color: [1.0, 0.686, 0.765],
            background: Some([0.055, 0.055, 0.055]),
            particle_count: 240,
            ..ParticleRaysParams::default()
        }
    }

    #[test]
    fn particle_rays_produces_pink_beam_on_dark_ground() {
        let frame = bake_particle_rays(&sample_pink_rays(32, 32));
        assert_eq!(frame.width, 32);
        assert_eq!(frame.height, 32);
        assert_eq!(frame.bgra.len(), 32 * 32 * 4);
        assert!(frame.bgra.chunks_exact(4).all(|px| px[3] == 255));
        // 顶部中心光柱应呈亮粉色
        let has_beam = frame
            .bgra
            .chunks_exact(4)
            .any(|px| px[2] > 140 && px[2] > px[1] + 30);
        assert!(has_beam);
    }

    #[test]
    fn particle_rays_respects_zero_reveal_and_time_motion() {
        let mut hidden = sample_pink_rays(24, 24);
        hidden.reveal = 0.0;
        let dark = bake_particle_rays(&hidden);
        // reveal = 0 时整帧回落纯暗底（0.055 * 255 ≈ 14）
        assert!(dark.bgra.chunks_exact(4).all(|px| px[2] <= 16));

        let mut p = sample_pink_rays(24, 24);
        let a = bake_particle_rays(&p);
        p.time = 3.5;
        let b = bake_particle_rays(&p);
        assert_ne!(a.bgra, b.bgra);
    }
}
