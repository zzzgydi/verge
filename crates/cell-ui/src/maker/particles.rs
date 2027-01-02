// [INPUT]: 依赖 std::cell::RefCell，std::rc::Rc，std::sync::Arc，std::time::Instant，gpui-kit（Bounds、Pixels、ScaledPixels、Hsla、Rgba、Particle、ParticleBlend、ParticleBurst、TransformationMatrix、Window、App、fall、travel、size），foundation::motion::still，foundation::palette（FOREGROUND · MUTED_FOREGROUND · EXCITE · EXCITE_STRONG · INFO · SENDER3 · SENDER4 · SENDER5 · SENDER7），foundation::theme::{ink, is_dark}，foundation::tokens::role::maker as MK，maker::glyph_mound::MoundDrive，maker::reveal::{Anchor, SeedGlyph}。
// [OUTPUT]: 提供 TargetSpan（工具行靶框）、ThinkingSpan（梦泡外框）、solve_ballistic（阻尼恒力精确弹道反解）、ParticleDrive（GPU 弹道粒子播种引擎：正文 Particle::SEED_PIXEL 精准落墨、工具行 0.13s 突发滴注、梦泡向山丘 0.20s 反向 Particle::THINK_PIXEL 泼洒）与 fx_overlay（在时间线叠层同帧绘出全部活跃粒子批次）。
// [POS]: maker/ 的 GPU 弹道粒子引擎，照 CellCode gui_kit/particles（mod.rs · overlay.rs）1:1 移植，直接消费 vendor-shaders 导出的 Particle::SEED_PIXEL 与 Particle::THINK_PIXEL。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::*;

use crate::foundation::{
    motion, palette as c,
    theme::{ink, is_dark},
    tokens::role::maker as MK,
};
use crate::maker::glyph_mound::MoundDrive;
use crate::maker::reveal::{Anchor, SeedGlyph};

const MAX_VOLLEYS: usize = 32;
const EMIT_CAP: usize = 64;
const EMITTED_RING: usize = 256;
const TEXT_DRAG: f32 = 1.5;
const PIXEL_SIZE: [f32; 2] = [2.0, 2.6];
const TRAIL_SECS: [f32; 2] = [0.003, 0.014];
const TRAIL_SIZES: f32 = 3.0;
const SOURCE_SPREAD_X: f32 = 16.0;
const SOURCE_DEPTH: f32 = 8.0;

/// 工具调用行的屏幕横框（y 为竖向中心，粒子从山丘抛射至此）
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TargetSpan {
    pub x0: f32,
    pub x1: f32,
    pub y: f32,
    pub line_h: f32,
}

/// 思考梦泡的屏幕外框（反向粒子由此向底部山丘泼洒）
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThinkingSpan {
    pub x0: f32,
    pub x1: f32,
    pub y0: f32,
    pub y1: f32,
}

/// 阻尼运动下已知起点、终点、初速、飞行时间与阻尼系数，精确反解所需恒力加速度 [ax, ay]
pub fn solve_ballistic(src: [f32; 2], dst: [f32; 2], v0: [f32; 2], life: f32, drag: f32) -> [f32; 2] {
    let k = travel(life, drag);
    let f = fall(life, drag).max(1e-4);
    [
        (dst[0] - src[0] - v0[0] * k) / f,
        (dst[1] - src[1] - v0[1] * k) / f,
    ]
}

fn color_channels(color: Hsla) -> [f32; 3] {
    let rgba: Rgba = color.into();
    [rgba.r, rgba.g, rgba.b]
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp_channels(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [lerp(a[0], b[0], t), lerp(a[1], b[1], t), lerp(a[2], b[2], t)]
}

#[derive(Clone, Copy, Debug)]
enum Track {
    Mound { emit_y: f32 },
    Word { key: u64, anchor: [f32; 2], shift: [f32; 2] },
}

struct LiveVolley {
    burst: Arc<ParticleBurst>,
    born: Instant,
    track: Track,
}

struct ParticleInner {
    rng: u64,
    volleys: Vec<LiveVolley>,
    emitted: [u64; EMITTED_RING],
    emitted_cursor: usize,
    seeds: Vec<SeedGlyph>,
    anchors: Vec<Anchor>,
    tool_span: Option<TargetSpan>,
    tool_active: bool,
    think_span: Option<ThinkingSpan>,
    last_tool_emit: Option<Instant>,
    last_think_emit: Option<Instant>,
    think_kick: f32,
    think_kick_x: f32,
}

impl ParticleInner {
    fn unit(&mut self) -> f32 {
        self.rng = self
            .rng
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.rng >> 40) as f32) / ((1u32 << 24) as f32)
    }

    fn already_emitted(&self, key: u64) -> bool {
        key != 0 && self.emitted.contains(&key)
    }

    fn remember(&mut self, key: u64) {
        if key == 0 {
            return;
        }
        self.emitted[self.emitted_cursor % EMITTED_RING] = key;
        self.emitted_cursor = self.emitted_cursor.wrapping_add(1);
    }

    fn push_volley(&mut self, burst: ParticleBurst, now: Instant, track: Track) {
        if self.volleys.len() >= MAX_VOLLEYS {
            self.volleys.remove(0);
        }
        self.volleys.push(LiveVolley {
            burst: Arc::new(burst),
            born: now,
            track,
        });
    }
}

/// GPU 弹道粒子总驱动器（宿主当字段持有，clone 为轻量 Rc 共享）
#[derive(Clone)]
pub struct ParticleDrive {
    inner: Rc<RefCell<ParticleInner>>,
}

impl Default for ParticleDrive {
    fn default() -> Self {
        Self::new()
    }
}

impl ParticleDrive {
    pub fn new() -> Self {
        Self {
            inner: Rc::new(RefCell::new(ParticleInner {
                rng: 0xC0DE_5EED_CAFE_BABEu64,
                volleys: Vec::with_capacity(MAX_VOLLEYS),
                emitted: [0; EMITTED_RING],
                emitted_cursor: 0,
                seeds: Vec::new(),
                anchors: Vec::new(),
                tool_span: None,
                tool_active: false,
                think_span: None,
                last_tool_emit: None,
                last_think_emit: None,
                think_kick: 0.0,
                think_kick_x: 0.0,
            })),
        }
    }

    /// 每帧开始清空本帧收集的靶点（已发射在途的粒子批次继续保留）
    pub fn begin_frame(&self) {
        let mut s = self.inner.borrow_mut();
        s.seeds.clear();
        s.anchors.clear();
        s.tool_span = None;
        s.tool_active = false;
        s.think_span = None;
        s.think_kick *= 0.88;
    }

    /// 写入本帧由 Reveal::Seed 上报的在途字形与词锚
    pub fn push_seeds(&self, seeds: &[SeedGlyph], anchors: &[Anchor]) {
        let mut s = self.inner.borrow_mut();
        s.seeds.extend_from_slice(seeds);
        s.anchors.extend_from_slice(anchors);
    }

    /// 由 WorkTicket 汇报活跃工具行靶框
    pub fn report_tool_row(&self, x0: f32, x1: f32, cy: f32, line_h: f32, active: bool) {
        let mut s = self.inner.borrow_mut();
        if active || s.tool_span.is_none() {
            s.tool_span = Some(TargetSpan {
                x0,
                x1,
                y: cy,
                line_h,
            });
            s.tool_active |= active;
        }
    }

    /// 由 DreamBubble 汇报活跃梦泡外框（供反向粒子泼洒）
    pub fn report_thinking_span(&self, bounds: Bounds<Pixels>) {
        let mut s = self.inner.borrow_mut();
        s.think_span = Some(ThinkingSpan {
            x0: f32::from(bounds.left()),
            x1: f32::from(bounds.right()),
            y0: f32::from(bounds.top()),
            y1: f32::from(bounds.bottom()),
        });
    }

    /// 读取供 DreamBubble 消费的反冲微抖 (kick, kick_x)
    pub fn thinking_recoil(&self) -> (f32, f32) {
        let s = self.inner.borrow();
        (s.think_kick, s.think_kick_x)
    }

    /// 清空全部在途批次（切换对话或滚动跳跃时调）
    pub fn clear(&self) {
        let mut s = self.inner.borrow_mut();
        s.volleys.clear();
        s.seeds.clear();
        s.anchors.clear();
    }
}

/// 在时间线叠加层中步进并绘制全部 GPU 粒子批次（正文播种 + 工具突发 + 思考逆喷）
pub fn fx_overlay(
    drive: &ParticleDrive,
    mound: &MoundDrive,
    viewport: Bounds<Pixels>,
    window: &mut Window,
    cx: &App,
) {
    if motion::still(cx) {
        return;
    }
    let now = Instant::now();
    let dark = is_dark(cx);
    let (crest, mound_body, mound_fade, energy, compact_blend) = mound.snapshot_for_particles();
    let mound_visible = mound_fade > 0.02;

    let fg_rgb = color_channels(ink(c::FOREGROUND, cx));
    let muted_rgb = color_channels(ink(c::MUTED_FOREGROUND, cx));
    let excite_rgb = color_channels(ink(c::EXCITE_STRONG, cx));
    let info_rgb = color_channels(ink(c::INFO, cx));
    let rainbow: [[f32; 3]; 5] = [
        color_channels(ink(c::EXCITE, cx)),
        color_channels(ink(c::SENDER7, cx)),
        color_channels(ink(c::SENDER5, cx)),
        color_channels(ink(c::SENDER3, cx)),
        color_channels(ink(c::SENDER4, cx)),
    ];

    let mut s = drive.inner.borrow_mut();

    // 1. 正文播种批次（Particle::SEED_PIXEL 精准落进字形墨迹框）
    if mound_visible && !s.seeds.is_empty() {
        let seeds = std::mem::take(&mut s.seeds);
        let mut particles = Vec::with_capacity(EMIT_CAP);
        let mut track_key: Option<u64> = None;
        for g in &seeds {
            if particles.len() >= EMIT_CAP || s.already_emitted(g.key) {
                continue;
            }
            let box_ink = g.ink();
            let count = if g.wide { 3 } else { 2 };
            for _ in 0..count {
                if particles.len() >= EMIT_CAP {
                    break;
                }
                let src = if mound_body.is_empty() {
                    [
                        crest[0] + (s.unit() - 0.5) * SOURCE_SPREAD_X,
                        crest[1] + s.unit() * SOURCE_DEPTH,
                    ]
                } else {
                    mound_body.sample(|| s.unit())
                };
                let dst = [
                    lerp(box_ink[0], box_ink[2], s.unit()),
                    lerp(box_ink[1], box_ink[3], s.unit()),
                ];
                let life = g.land_in.clamp(0.14, 0.36);
                let (dx, dy) = (dst[0] - src[0], dst[1] - src[1]);
                let v0 = [
                    (dx / life) * lerp(1.25, 1.38, s.unit()),
                    (dy.min(-24.0) / life) * lerp(1.80, 1.95, s.unit()),
                ];
                let [ax, ay] = solve_ballistic(src, dst, v0, life, TEXT_DRAG);
                let sz = lerp(PIXEL_SIZE[0], PIXEL_SIZE[1], s.unit());
                let speed = dx.hypot(dy) / life;
                let trail = (sz * TRAIL_SIZES / speed.max(1.0)).clamp(TRAIL_SECS[0], TRAIL_SECS[1]);
                let alpha = if dark {
                    lerp(0.38, 0.52, s.unit())
                } else {
                    lerp(0.34, 0.46, s.unit())
                };
                let (gr, gi) = if dark {
                    (lerp(0.8, 1.2, s.unit()), lerp(0.08, 0.14, s.unit()))
                } else {
                    (0.6, 0.03)
                };
                let rgb = lerp_channels(muted_rgb, fg_rgb, 0.85);
                particles.push(Particle {
                    motion: [src[0], src[1], v0[0], v0[1]],
                    timing: [0.0, life, trail, sz],
                    color: [rgb[0] * alpha, rgb[1] * alpha, rgb[2] * alpha, alpha],
                    shape: [TEXT_DRAG, gr, gi, 0.97],
                    force: [ax, ay, Particle::SEED_PIXEL, 1.0],
                });
            }
            s.remember(g.key);
            if track_key.is_none() {
                track_key = Some(g.key);
            }
        }
        if !particles.is_empty() {
            let track = match track_key.and_then(|k| s.anchors.iter().find(|a| a.key == k).copied()) {
                Some(a) => Track::Word {
                    key: a.key,
                    anchor: [a.x, a.y],
                    shift: [0.0, 0.0],
                },
                None => Track::Mound { emit_y: crest[1] },
            };
            s.push_volley(ParticleBurst::new(particles), now, track);
        }
    }

    // 2. 静默工具行定时滴注（间隔 PARTICLE_TOOL_SECS = 0.13s）
    let tool_due = s.last_tool_emit.is_none_or(|t| {
        now.saturating_duration_since(t).as_secs_f32() >= MK::PARTICLE_TOOL_SECS
    });
    if mound_visible && tool_due && let Some(span) = s.tool_span {
        s.last_tool_emit = Some(now);
        let count = if s.tool_active { 10 } else { 6 };
        let accent = lerp_channels(excite_rgb, info_rgb, compact_blend);
        let soft = lerp_channels(muted_rgb, fg_rgb, if dark { 0.48 } else { 0.36 });
        let span_w = (span.x1 - span.x0).max(4.0);
        let mut particles = Vec::with_capacity(count);
        for _ in 0..count {
            let src = if mound_body.is_empty() {
                [
                    crest[0] + (s.unit() - 0.5) * 32.0,
                    crest[1] + (s.unit() - 0.5) * 10.0,
                ]
            } else {
                mound_body.sample(|| s.unit())
            };
            let dst = [
                span.x0 + s.unit() * span_w,
                span.y + (s.unit() * 2.0 - 1.0) * span.line_h * 0.4,
            ];
            let (dx, dy) = (dst[0] - src[0], dst[1] - src[1]);
            let life = (0.34 + dx.hypot(dy) / 660.0).clamp(0.32, 0.62);
            let drag = lerp(1.15, 2.05, s.unit());
            let v0 = [
                (dx / life) * lerp(0.10, 0.35, s.unit()) + lerp(-40.0, 40.0, s.unit()),
                (dy.min(-24.0) / life) * lerp(1.24, 1.80, s.unit()) - lerp(40.0, 110.0, s.unit()),
            ];
            let [ax, ay] = solve_ballistic(src, dst, v0, life, drag);
            let rgb = if s.unit() < 0.30 {
                lerp_channels(soft, accent, 0.5)
            } else {
                soft
            };
            let is_ascii = s.unit() < 0.46;
            let mode = if is_ascii {
                2.0 + (s.unit() * 7.0).floor().min(6.0)
            } else {
                1.0
            };
            let alpha = lerp(0.38, 0.64, s.unit());
            let width = if is_ascii {
                lerp(5.2, 6.8, s.unit())
            } else {
                lerp(2.6, 4.2, s.unit())
            };
            particles.push(Particle {
                motion: [src[0], src[1], v0[0], v0[1]],
                timing: [s.unit() * 0.08, life, lerp(0.02, 0.036, s.unit()), width],
                color: [rgb[0] * alpha, rgb[1] * alpha, rgb[2] * alpha, alpha],
                shape: [drag, if dark { 3.0 } else { 1.5 }, if dark { 0.32 } else { 0.14 }, 0.90],
                force: [ax, ay, mode, 0.68],
            });
        }
        s.push_volley(ParticleBurst::new(particles), now, Track::Mound { emit_y: crest[1] });
    }

    // 3. 思考梦泡向底部山丘反向泼洒（Particle::THINK_PIXEL，间隔 PARTICLE_THINK_SECS = 0.20s）
    let think_due = s.last_think_emit.is_none_or(|t| {
        now.saturating_duration_since(t).as_secs_f32() >= MK::PARTICLE_THINK_SECS
    });
    if mound_visible && think_due && let Some(span) = s.think_span {
        s.last_think_emit = Some(now);
        let count = (4.0 + energy.clamp(0.0, 1.0) * 4.0).round() as usize;
        let span_w = (span.x1 - span.x0).max(4.0);
        let span_mid = (span.x0 + span.x1) * 0.5;
        let vp_top = f32::from(viewport.top());
        let max_src_y = (crest[1] - 10.0).max(vp_top);
        let mut particles = Vec::with_capacity(count);
        let mut sum_x = 0.0_f32;
        for i in 0..count {
            let u = ((i as f32 + s.unit()) / count.max(1) as f32).clamp(0.0, 1.0);
            let src = [
                span.x0 + u * span_w,
                (span.y1 - s.unit() * 18.0).clamp(vp_top, max_src_y),
            ];
            sum_x += src[0];
            let dst = if mound_body.is_empty() {
                [
                    crest[0] + (s.unit() - 0.5) * SOURCE_SPREAD_X,
                    crest[1] + s.unit() * SOURCE_DEPTH,
                ]
            } else {
                mound_body.sample(|| s.unit())
            };
            let (dx, dy) = (dst[0] - src[0], dst[1] - src[1]);
            let life = (0.38 + dx.hypot(dy) / 680.0).clamp(0.38, 0.62);
            let drag = lerp(1.30, 1.80, s.unit());
            let v0 = [
                (dx / life) * lerp(0.18, 0.42, s.unit()) + lerp(-18.0, 18.0, s.unit()),
                (dy.max(24.0) / life) * lerp(1.18, 1.52, s.unit()) + lerp(24.0, 64.0, s.unit()),
            ];
            let [ax, ay] = solve_ballistic(src, dst, v0, life, drag);
            let rgb = rainbow[i % rainbow.len()];
            let sz = lerp(PIXEL_SIZE[0], PIXEL_SIZE[1] + 0.45, s.unit());
            let speed = dx.hypot(dy) / life;
            let trail = (sz * TRAIL_SIZES / speed.max(1.0)).clamp(TRAIL_SECS[0], TRAIL_SECS[1]);
            let alpha = lerp(0.58, 0.84, s.unit());
            particles.push(Particle {
                motion: [src[0], src[1], v0[0], v0[1]],
                timing: [s.unit() * 0.09, life, trail, sz],
                color: [rgb[0] * alpha, rgb[1] * alpha, rgb[2] * alpha, alpha],
                shape: [drag, if dark { 1.4 } else { 0.9 }, if dark { 0.22 } else { 0.08 }, 0.94],
                force: [ax, ay, Particle::THINK_PIXEL, 1.0],
            });
        }
        if count > 0 {
            let avg_x = sum_x / count as f32;
            s.think_kick = (s.think_kick + 0.55).min(1.0);
            s.think_kick_x = ((avg_x - span_mid) / (span_w * 0.5).max(1.0)).clamp(-1.0, 1.0);
            s.push_volley(ParticleBurst::new(particles), now, Track::Mound { emit_y: crest[1] });
        }
    }

    // 4. 绘制并裁剪已熄灭的批次
    let anchors = s.anchors.clone();
    s.volleys.retain_mut(|v| {
        let t = now.saturating_duration_since(v.born).as_secs_f32();
        if t > v.burst.end() {
            return false;
        }
        let shift = match &mut v.track {
            Track::Mound { emit_y } => [0.0, crest[1] - *emit_y],
            Track::Word { key, anchor, shift } => {
                if let Some(a) = anchors.iter().find(|a| a.key == *key) {
                    *shift = [a.x - anchor[0], a.y - anchor[1]];
                }
                *shift
            }
        };
        let xform = TransformationMatrix::unit()
            .translate(point(ScaledPixels(shift[0]), ScaledPixels(shift[1])));
        window.paint_particles(&v.burst, xform, t, 1.0, ParticleBlend::Over);
        true
    });

    if !s.volleys.is_empty() {
        window.request_animation_frame();
    }
}
