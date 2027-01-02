// [INPUT]: 依赖 std::cell::RefCell，std::rc::Rc，std::sync::atomic::{AtomicBool, Ordering}，std::time::Instant，gpui-kit（div、canvas、Bounds、Pixels、Hsla、Rgba、AnyElement、Window、App、fill、point、px、size，macOS/Windows 另用 Fx、FxMode::GlyphField、TransformationMatrix），foundation::motion（Spring · damped_spring · request_paced_frame · still · STEP_FPS），foundation::palette（FOREGROUND · MUTED_FOREGROUND · EXCITE_STRONG · INFO），foundation::theme（ink · is_dark），foundation::tokens::{space, role::maker as MK}。
// [OUTPUT]: 提供 FxVisibility（视口可见性与柔边淡出系数）、MoundMetrics（Noisy-OR 能量输入指标）、MoundBody（字符山丘包络供 Particles 采样起飞点）、MoundFrame（单帧步进结果）、MoundDrive（字符山丘状态机与 Y 轴阻尼弹簧 ω=15.5, ζ=0.78，FULL_H=152pt，ENTER=0.30s，EXIT=0.62s）与 working_row（渲染行，macOS/Windows 走 FxMode::GlyphField，其余平台走点阵四边体退路）。
// [POS]: maker/ 的底部忙态 ASCII 字符山丘原语，照 CellCode gui_kit/glyph_mound（mod.rs · paint.rs）1:1 移植。与 maker::particles 共享波峰与包络坐标。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use gpui_kit::*;

use crate::foundation::{
    motion::{self, Spring},
    palette as c,
    theme::{ink, is_dark},
    tokens::{role::maker as MK, space},
};

/// 山丘绘图溢出顶部余量（与上游 GlyphField 着色器对齐）
pub const OVERFLOW_TOP: f32 = 34.0;
/// 山丘底部内边距
pub const BOTTOM_PAD: f32 = 6.0;
/// 山丘核心行高（不含顶部溢出）
pub const ROW_H: f32 = 118.0;
/// 着色器总画布高度（ROW_H + OVERFLOW_TOP = 152pt = FULL_H）
pub const PAINT_H: f32 = MK::MOUND_FULL_HEIGHT;

const SPRING_STOP_LAG: f32 = 0.25;
const SPRING_STOP_VEL: f32 = 1.5;

/// 视口特效可见性状态（供 GlyphMound 与 Particles 按视口裁剪与柔边淡出）
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum FxVisibility {
    #[default]
    Visible,
    EdgeFade(f32),
    Prewarm,
    Culled,
}

impl FxVisibility {
    pub fn edge_alpha(self) -> f32 {
        match self {
            Self::Visible | Self::Prewarm => 1.0,
            Self::EdgeFade(a) => a.clamp(0.0, 1.0),
            Self::Culled => 0.0,
        }
    }
}

/// 驱动山丘能量隆起的回合指标（Noisy-OR 合成）
#[derive(Clone, Copy, Debug, Default)]
pub struct MoundMetrics {
    pub chars_per_sec: f32,
    pub active_tools: usize,
    pub thinking_chars: usize,
    pub compacting: bool,
}

/// 字符山丘当前包络（供 Particles 从山丘体内采样起飞坐标）
#[derive(Clone, Copy, Debug, Default)]
pub struct MoundBody {
    pub left: f32,
    pub base_y: f32,
    pub cols: f32,
    pub horizon_rows: f32,
    pub spire_rows: f32,
}

impl MoundBody {
    pub fn is_empty(&self) -> bool {
        self.cols <= 1.0 || (self.horizon_rows + self.spire_rows) <= 0.1
    }

    /// 在山丘包络内随机采样一个粒子起飞点
    pub fn sample(&self, mut unit: impl FnMut() -> f32) -> [f32; 2] {
        let nx = unit() * unit();
        let x = self.left + nx * self.cols * 6.8;
        let col_h = (self.horizon_rows + self.spire_rows * (-nx * nx * 2.8).exp()) * 11.0;
        let y = self.base_y - (unit() * col_h).max(2.0);
        [x, y]
    }
}

/// 单帧步进输出给绘制层的快照
#[derive(Clone, Copy, Debug, Default)]
pub struct MoundFrame {
    pub energy: f32,
    pub fade: f32,
    pub flow_time: f32,
    pub tool_pulse: f32,
    pub compact_blend: f32,
    pub glide_flow: f32,
    pub lag_y: f32,
    pub vel_y: f32,
    pub exiting: bool,
}

/// Noisy-OR 能量合成：1 − ∏(1 − eᵢ)
pub fn target_energy(m: MoundMetrics) -> f32 {
    let e_speed = (m.chars_per_sec / 240.0).clamp(0.0, 1.0);
    let e_tools = (m.active_tools as f32 / 3.0).clamp(0.0, 1.0) * 0.72;
    let e_think = (m.thinking_chars as f32 / 900.0).clamp(0.0, 1.0) * 0.65;
    (1.0 - (1.0 - e_speed) * (1.0 - e_tools) * (1.0 - e_think)).clamp(0.0, 1.0)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-5)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn color_channels(color: Hsla) -> [f32; 3] {
    let rgba: Rgba = color.into();
    [rgba.r, rgba.g, rgba.b]
}

struct MoundInner {
    busy: bool,
    exiting: bool,
    energy: f32,
    target_energy: f32,
    fade: f32,
    slot_h: f32,
    flow_time: f32,
    tool_pulse: f32,
    compact_blend: f32,
    compacting: bool,
    glide_flow: f32,
    last_origin_y: Option<f32>,
    y_spring: Spring,
    last_step: Instant,
    last_slot_step: Instant,
    crest: [f32; 2],
    body: MoundBody,
    visible_fade: f32,
}

/// 底部忙态字符山丘驱动器（宿主当字段持有，clone 为轻量 Rc 共享）
#[derive(Clone)]
pub struct MoundDrive {
    inner: Rc<RefCell<MoundInner>>,
    frame_claimed: Rc<AtomicBool>,
}

impl Default for MoundDrive {
    fn default() -> Self {
        Self::new()
    }
}

impl MoundDrive {
    pub fn new() -> Self {
        let now = Instant::now();
        let spring = Spring::new(0.0, motion::damped_spring(MK::MOUND_OMEGA, MK::MOUND_ZETA));
        Self {
            inner: Rc::new(RefCell::new(MoundInner {
                busy: false,
                exiting: false,
                energy: 0.0,
                target_energy: 0.0,
                fade: 0.0,
                slot_h: 0.0,
                flow_time: 0.0,
                tool_pulse: 0.0,
                compact_blend: 0.0,
                compacting: false,
                glide_flow: 0.0,
                last_origin_y: None,
                y_spring: spring,
                last_step: now,
                last_slot_step: now,
                crest: [0.0, 0.0],
                body: MoundBody::default(),
                visible_fade: 0.0,
            })),
            frame_claimed: Rc::new(AtomicBool::new(false)),
        }
    }

    pub fn begin_frame(&self) {
        self.inner.borrow_mut().visible_fade = 0.0;
    }

    /// 更新当前回合忙态与指标
    pub fn sync(&self, busy: bool, metrics: MoundMetrics) {
        let mut s = self.inner.borrow_mut();
        if busy {
            s.busy = true;
            s.exiting = false;
            s.target_energy = target_energy(metrics);
            s.compacting = metrics.compacting;
        } else if s.busy {
            s.busy = false;
            s.exiting = true;
            s.target_energy = 0.0;
            s.compacting = false;
        }
    }

    /// 触发一次工具突发脉动（抬高波峰尖刺）
    pub fn pulse_tool(&self, strength: f32) {
        let mut s = self.inner.borrow_mut();
        s.tool_pulse = (s.tool_pulse + strength.clamp(0.0, 1.0)).min(1.0);
    }

    pub fn is_exiting(&self) -> bool {
        self.inner.borrow().exiting
    }

    pub fn slot_h(&self) -> f32 {
        self.inner.borrow().slot_h
    }

    pub fn claim_next_frame(&self) -> bool {
        !self.frame_claimed.swap(true, Ordering::AcqRel)
    }

    pub fn release_next_frame(&self) {
        self.frame_claimed.store(false, Ordering::Release);
    }

    /// 平滑步进时间线底部占位槽高（0 ↔ FULL_H = 152pt），返回 (新槽高, 是否需要标脏重测, 是否仍在动画)
    pub fn step_slot(&self, now: Instant, reduced: bool) -> (f32, bool, bool) {
        let mut s = self.inner.borrow_mut();
        let dt = now
            .saturating_duration_since(s.last_slot_step)
            .as_secs_f32()
            .clamp(0.0, 0.08);
        s.last_slot_step = now;

        let target = if s.busy { MK::MOUND_FULL_HEIGHT } else { 0.0 };
        let prev = s.slot_h;
        if reduced {
            s.slot_h = target;
            if !s.busy {
                s.exiting = false;
            }
        } else {
            let rate = if s.busy {
                MK::MOUND_FULL_HEIGHT / MK::MOUND_ENTER.max(0.05)
            } else {
                MK::MOUND_FULL_HEIGHT / MK::MOUND_EXIT.max(0.05)
            };
            if s.slot_h < target {
                s.slot_h = (s.slot_h + rate * dt).min(target);
            } else if s.slot_h > target {
                s.slot_h = (s.slot_h - rate * dt).max(target);
            }
            if !s.busy && s.slot_h <= 0.5 && s.fade <= 0.005 {
                s.slot_h = 0.0;
                s.exiting = false;
            }
        }
        let changed = (s.slot_h - prev).abs() > 0.25;
        let anim = !reduced && ((s.slot_h - target).abs() > 0.25 || s.exiting);
        (s.slot_h, changed, anim)
    }

    /// 步进山丘动力学与 Y 轴阻尼弹簧（ω=15.5, ζ=0.78）
    pub fn step_mound(&self, now: Instant, origin_y: f32, reduced: bool) -> MoundFrame {
        let mut s = self.inner.borrow_mut();
        let dt = now
            .saturating_duration_since(s.last_step)
            .as_secs_f32()
            .clamp(0.0, 0.08);
        s.last_step = now;

        if let Some(prev_y) = s.last_origin_y {
            let dy = origin_y - prev_y;
            if dy.abs() > 0.1 && dy.abs() < 240.0 && !reduced {
                s.y_spring.nudge(-dy);
                s.glide_flow = (s.glide_flow + dy * 0.015).clamp(-1.0, 1.0);
            }
        }
        s.last_origin_y = Some(origin_y);

        if reduced {
            s.y_spring.snap(0.0);
            s.energy = s.target_energy;
            s.fade = if s.busy { 1.0 } else { 0.0 };
            s.tool_pulse = 0.0;
            s.glide_flow = 0.0;
        } else {
            s.y_spring.step_at(0.0, now);
            let k_e = 1.0 - (-dt * 4.5).exp();
            s.energy += (s.target_energy - s.energy) * k_e;
            let fade_step = if s.busy {
                dt / MK::MOUND_ENTER.max(0.05)
            } else {
                -dt / MK::MOUND_EXIT.max(0.05)
            };
            s.fade = (s.fade + fade_step).clamp(0.0, 1.0);
            s.flow_time += dt * (0.85 + 0.9 * s.energy);
            s.tool_pulse = (s.tool_pulse - dt * 2.2).max(0.0);
            s.glide_flow *= (-dt * 6.0).exp();
            let comp_target = if s.compacting { 1.0 } else { 0.0 };
            s.compact_blend += (comp_target - s.compact_blend) * (1.0 - (-dt * 5.0).exp());
        }

        MoundFrame {
            energy: s.energy,
            fade: s.fade,
            flow_time: s.flow_time,
            tool_pulse: s.tool_pulse,
            compact_blend: s.compact_blend,
            glide_flow: s.glide_flow,
            lag_y: s.y_spring.value(),
            vel_y: s.y_spring.velocity(),
            exiting: s.exiting,
        }
    }

    pub fn report_mound(&self, crest_x: f32, crest_y: f32, body: MoundBody, fade: f32) {
        let mut s = self.inner.borrow_mut();
        s.crest = [crest_x, crest_y];
        s.body = body;
        s.visible_fade = fade;
    }

    /// 读取本帧供 Particles 消费的波峰坐标、包络、可见性与能量快照
    pub fn snapshot_for_particles(&self) -> ([f32; 2], MoundBody, f32, f32, f32) {
        let s = self.inner.borrow();
        (
            s.crest,
            s.body,
            s.visible_fade,
            s.energy,
            s.compact_blend,
        )
    }
}

/// 时间线底部常驻的忙态 ASCII 字符山丘行：macOS/Windows 走 GPU `FxMode::GlyphField`，其余平台走四边体点阵退路
pub fn working_row(drive: MoundDrive, slot_h: f32, fx: FxVisibility) -> AnyElement {
    if matches!(fx, FxVisibility::Culled) {
        return div()
            .relative()
            .w_full()
            .h(px(slot_h.max(0.0)))
            .into_any_element();
    }
    let prewarm = matches!(fx, FxVisibility::Prewarm);
    let edge_fade = if prewarm { 1.0 } else { fx.edge_alpha() };

    let strip = canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            if w <= 0.0 || h <= 0.0 {
                return;
            }
            let reduced = motion::still(cx) || prewarm;
            let frame = drive.step_mound(Instant::now(), f32::from(bounds.origin.y), reduced);
            if !reduced
                && (!frame.exiting
                    || frame.fade > 0.005
                    || frame.lag_y.abs() > SPRING_STOP_LAG
                    || frame.vel_y.abs() > SPRING_STOP_VEL)
            {
                #[cfg(any(target_os = "macos", target_os = "windows"))]
                window.request_animation_frame();
                #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                motion::request_paced_frame("glyph-mound-fallback", motion::STEP_FPS, window, cx);
            }

            let spire_collapse = smoothstep(0.18, 1.0, frame.fade);
            let base_dissolve = smoothstep(0.0, 0.52, frame.fade);
            let horizon_base = (1.45 + 0.65 * frame.energy) * (0.20 + 0.80 * base_dissolve);
            let spire_base = (0.65
                + 4.55 * frame.energy.max(0.0).powf(0.85)
                + 0.65 * frame.tool_pulse)
                * spire_collapse;
            let peak_rows = horizon_base + spire_base;
            let base_w = (20.0 + 14.0 * frame.energy) * 6.8;
            let crest_x = f32::from(bounds.origin.x) + (base_w * 0.20).min(w * 0.24);
            let crest_h = (peak_rows * 11.0).min(h + OVERFLOW_TOP - 8.0);
            let crest_y =
                f32::from(bounds.origin.y) + h - (crest_h - 6.0).max(4.0) + frame.lag_y;
            let cols = ((20.0 + 14.0 * frame.energy) * (1.0 - 0.26 * frame.compact_blend))
                .min((w * 0.72 / 6.8).max(12.0));
            let body = MoundBody {
                left: f32::from(bounds.origin.x),
                base_y: f32::from(bounds.origin.y) + h + frame.lag_y,
                cols,
                horizon_rows: horizon_base,
                spire_rows: spire_base,
            };
            let fade = frame.fade * edge_fade;
            if !prewarm {
                drive.report_mound(crest_x, crest_y, body, fade);
            }
            if fade <= 0.004 {
                return;
            }

            let dark = is_dark(cx);
            let fg_col = ink(c::FOREGROUND, cx);
            let muted_col = ink(c::MUTED_FOREGROUND, cx);
            let warm_col = ink(c::EXCITE_STRONG, cx);
            let info_col = ink(c::INFO, cx);

            #[cfg(any(target_os = "macos", target_os = "windows"))]
            {
                let fg = color_channels(fg_col);
                let muted = color_channels(muted_col);
                let warm = color_channels(warm_col);
                let info = color_channels(info_col);
                let t = frame.compact_blend.clamp(0.0, 1.0);
                let accent = [
                    warm[0] + (info[0] - warm[0]) * t,
                    warm[1] + (info[1] - warm[1]) * t,
                    warm[2] + (info[2] - warm[2]) * t,
                ];
                let colors = [
                    [fg[0], fg[1], fg[2], frame.energy],
                    [muted[0], muted[1], muted[2], frame.compact_blend],
                    [accent[0], accent[1], accent[2], if dark { 1.0 } else { 0.0 }],
                ];
                let fx_bounds = Bounds {
                    origin: point(
                        bounds.origin.x,
                        bounds.origin.y - px(OVERFLOW_TOP) + px(frame.lag_y),
                    ),
                    size: size(bounds.size.width, px(PAINT_H)),
                };
                window.paint_fx(
                    fx_bounds,
                    TransformationMatrix::unit(),
                    px(0.0),
                    Fx {
                        mode: FxMode::GlyphField,
                        phase: frame.tool_pulse.max(0.0),
                        time: frame.flow_time,
                        seed: frame.glide_flow,
                        amount: fade,
                        colors,
                    },
                    1.0,
                );
            }

            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            {
                let _ = (dark, muted_col);
                let accent = if frame.compact_blend > 0.45 {
                    info_col
                } else {
                    warm_col
                };
                let cell_w = 6.8_f32;
                let cell_h = 11.0_f32;
                let max_cols = ((20.0 + 14.0 * frame.energy) as i32)
                    .min(((w * 0.72) / cell_w) as i32)
                    .max(8);
                let tick = if reduced {
                    0u32
                } else {
                    (frame.flow_time * 4.0) as u32
                };
                let left_x = f32::from(bounds.origin.x);
                let bottom_y = f32::from(bounds.origin.y) + h + frame.lag_y;
                for c_ix in 0..=max_cols {
                    let nx = c_ix as f32 / max_cols as f32;
                    let stretch = 1.0 + 0.12 * frame.glide_flow.abs() * (-nx * nx * 2.2).exp();
                    let col_h = peak_rows * (-nx * nx * 2.8).exp() * stretch;
                    let rows = col_h.floor() as i32;
                    for r_ix in 0..rows {
                        let bottom_fade =
                            smoothstep(0.0, (col_h * 0.52).max(1.35), r_ix as f32 + 0.5);
                        let d = ((col_h - r_ix as f32) / peak_rows.max(1.0)).clamp(0.15, 1.0);
                        let h_val = (c_ix.unsigned_abs() * 73)
                            .wrapping_add((r_ix as u32) * 131 + tick * 19);
                        let side = 1.6 + ((h_val & 3) as f32) * 0.55 * d;
                        let px_x = left_x + c_ix as f32 * cell_w;
                        let px_y = bottom_y - (r_ix as f32 + 0.7) * cell_h;
                        let dot_color = fg_col
                            .blend(accent.opacity(0.25 * d + 0.4 * frame.compact_blend))
                            .opacity(d * bottom_fade * fade * 0.41);
                        window.paint_quad(fill(
                            Bounds::new(point(px(px_x), px(px_y)), size(px(side), px(side))),
                            dot_color,
                        ));
                    }
                }
            }
        },
    )
    .absolute()
    .left(px(space::_12))
    .right(px(space::_12))
    .bottom(px(BOTTOM_PAD))
    .h(px(ROW_H));

    div()
        .relative()
        .w_full()
        .h(px(slot_h.max(0.0)))
        .child(strip)
        .into_any_element()
}
