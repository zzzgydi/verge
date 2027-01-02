// [INPUT]: 依赖 gpui-kit（div、canvas、MeshData、TransformationMatrix、Bounds、Pixels、Hsla、Rgba、Window、App、px），std::sync::Arc，std::time::Instant，foundation::motion（Spring · bouncy · still），foundation::palette（BUBBLE_OUTGOING_* · AVATAR_LUCY_RAINBOW1..4 · EXCITE），foundation::theme::ink，foundation::tokens::{bubble as B, role::maker as MK}，geometry::bubble::BubbleForm，maker::bubble::paint_outgoing_skin，primitives::dsl。
// [OUTPUT]: 提供 LaunchJet（气泡弹道发射控制器：fire · set_target · is_flying · target_key · layer）与 paint_lightning_ribbon（基于 GPU MeshData 的三次贝塞尔虹彩闪电光带绘制）。
// [POS]: maker/ 的气泡发射与尾焰特效原语，照 CellCode gui_kit/chat_bubble/launch.rs 与 effects/ray.rs 1:1 移植。发送瞬间从输入区起飞，经 bouncy(0.62s, 0.28) 弹簧落进时间线落位槽，伴随 0.42s GPU 三角网闪电尾焰。减弱动效时零飞行直接落定。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::sync::Arc;
use std::time::Instant;

use gpui_kit::*;

use crate::foundation::{
    motion::{self, Spring},
    palette as c,
    theme::ink,
    tokens::{bubble as B, role::maker as MK},
};
use crate::geometry::bubble::BubbleForm;
use crate::maker::bubble::paint_outgoing_skin;
use crate::primitives::dsl::*;

struct Flight {
    key: SharedString,
    text: SharedString,
    from: Bounds<Pixels>,
    to: Option<Bounds<Pixels>>,
    born: Instant,
    progress: Spring,
}

/// 气泡弹道发射状态机：宿主当字段持有，发送时调用 fire，目标行 prepaint 时经 set_target 回传落位，渲染叠加层调 layer
#[derive(Default)]
pub struct LaunchJet {
    flight: Option<Flight>,
}

impl LaunchJet {
    pub fn new() -> Self {
        Self { flight: None }
    }

    /// 发射一枚气泡：from 是输入区屏幕框，key 是目标消息的唯一标识
    pub fn fire(
        &mut self,
        key: impl Into<SharedString>,
        text: impl Into<SharedString>,
        from: Bounds<Pixels>,
        cx: &App,
    ) {
        if motion::still(cx) {
            self.flight = None;
            return;
        }
        let spring = Spring::new(0.0, motion::bouncy(MK::LAUNCH_SECS, MK::LAUNCH_BOUNCE));
        self.flight = Some(Flight {
            key: key.into(),
            text: text.into(),
            from,
            to: None,
            born: Instant::now(),
            progress: spring,
        });
    }

    /// 由目标 MakerBubble::on_bounds 回传它在时间线上的最终落位框
    pub fn set_target(&mut self, key: &str, bounds: Bounds<Pixels>) {
        if let Some(f) = &mut self.flight
            && f.key.as_ref() == key
        {
            f.to = Some(bounds);
        }
    }

    /// 指定消息此刻是否正在飞行中（时间线原位气泡据此隐身等待落地）
    pub fn is_flying(&self, key: &str) -> bool {
        self.flight.as_ref().is_some_and(|f| f.key.as_ref() == key)
    }

    /// 当前是否有任意飞行在进行
    pub fn active(&self) -> bool {
        self.flight.is_some()
    }

    /// 渲染飞行叠加层（放于时间线与输入区之上、模态之下）：同时推进弹道弹簧并预约下一帧
    pub fn layer(&mut self, window: &mut Window, cx: &App) -> Option<AnyElement> {
        let now = Instant::now();
        let flight = self.flight.as_mut()?;
        let elapsed = now.saturating_duration_since(flight.born).as_secs_f32();
        let still_moving = flight.progress.step_at(1.0, now);
        let t = flight.progress.value();
        let jet_t = (elapsed / MK::LAUNCH_JET_SECS.max(0.05)).clamp(0.0, 1.0);

        // 等待目标槽位报回超时或弹簧+光带均已收尾即落地交接
        let timed_out = flight.to.is_none() && elapsed > MK::LAUNCH_SECS;
        if timed_out || (!still_moving && jet_t >= 1.0) {
            self.flight = None;
            return None;
        }
        window.request_animation_frame();

        let to = flight.to?;
        let from = flight.from;
        let text = flight.text.clone();

        // 计算气泡插值外框（允许 bouncy 轻微过冲）
        let lerp = |a: f32, b: f32, u: f32| a + (b - a) * u;
        let cur_w = lerp(
            f32::from(from.size.width),
            f32::from(to.size.width),
            t.clamp(0.0, 1.05),
        )
        .max(B::MIN_WIDTH);
        let cur_h = lerp(
            f32::from(from.size.height),
            f32::from(to.size.height),
            t.clamp(0.0, 1.05),
        )
        .max(B::CORNER_RADIUS * 2.0);
        let cur_x = lerp(f32::from(from.right()) - cur_w, f32::from(to.left()), t);
        let cur_y = lerp(f32::from(from.top()), f32::from(to.top()), t);

        let top = ink(c::BUBBLE_OUTGOING_TOP, cx);
        let bottom = ink(c::BUBBLE_OUTGOING_BOTTOM, cx);
        let lit = ink(c::BUBBLE_OUTGOING_LIT, cx);
        let edge = ink(c::BUBBLE_OUTGOING_EDGE, cx);
        let text_color = ink(c::BUBBLE_OUTGOING_INK, cx);

        let ribbon_colors = [
            ink(c::AVATAR_LUCY_RAINBOW1, cx),
            ink(c::EXCITE, cx),
            ink(c::AVATAR_LUCY_RAINBOW3, cx),
            ink(c::AVATAR_LUCY_RAINBOW4, cx),
        ];

        let p0 = [
            f32::from(from.left()) + f32::from(from.size.width) * 0.5,
            f32::from(from.top()) + f32::from(from.size.height) * 0.5,
        ];
        let p3 = [cur_x + cur_w * 0.5, cur_y + cur_h * 0.5];

        let jet_canvas = canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                if jet_t < 1.0 {
                    paint_lightning_ribbon(p0, p3, jet_t, &ribbon_colors, window);
                }
            },
        )
        .absolute()
        .inset_0();

        let bubble_bounds_canvas = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                paint_outgoing_skin(
                    bounds,
                    BubbleForm::Capsule {
                        tail: true,
                        joined: false,
                    },
                    top,
                    bottom,
                    lit,
                    edge,
                    window,
                )
            },
        )
        .absolute()
        .size_full();

        let flying_bubble = div()
            .absolute()
            .left(px(cur_x))
            .top(px(cur_y))
            .wh(cur_w, cur_h)
            .overflow_hidden()
            .child(bubble_bounds_canvas)
            .child(
                div()
                    .relative()
                    .pxy(B::PADDING_H, B::PADDING_V)
                    .type_style(style::CHAT)
                    .text_color(text_color)
                    .child(text),
            );

        Some(
            div()
                .absolute()
                .inset_0()
                .child(jet_canvas)
                .child(flying_bubble)
                .into_any_element(),
        )
    }
}

/// 基于 GPU `MeshData` 绘制三次贝塞尔虹彩闪电光带（LaunchJet 0.42s 尾焰）
pub fn paint_lightning_ribbon(
    start: [f32; 2],
    end: [f32; 2],
    progress: f32,
    stops: &[Hsla; 4],
    window: &mut Window,
) {
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    if dx.hypot(dy) < 4.0 || progress >= 1.0 {
        return;
    }
    let fade = (1.0 - progress).max(0.0).powf(1.4);
    if fade <= 0.01 {
        return;
    }

    // 轻微弧形控制点，让起飞轨迹呈上挑弹道
    let ctrl1 = [start[0] + dx * 0.25 + 18.0, start[1] + dy * 0.15];
    let ctrl2 = [start[0] + dx * 0.78 - 10.0, start[1] + dy * 0.85];

    const SEGMENTS: usize = 20;
    let head = (progress * 1.35).min(1.0);
    let tail = (progress * 1.35 - 0.55).max(0.0);
    if head <= tail + 0.01 {
        return;
    }

    let mut positions: Vec<[f32; 2]> = Vec::with_capacity((SEGMENTS + 1) * 2);
    let mut colors: Vec<[f32; 4]> = Vec::with_capacity((SEGMENTS + 1) * 2);
    let mut indices: Vec<u32> = Vec::with_capacity(SEGMENTS * 6);

    let cubic = |u: f32| -> [f32; 2] {
        let inv = 1.0 - u;
        let b0 = inv * inv * inv;
        let b1 = 3.0 * inv * inv * u;
        let b2 = 3.0 * inv * u * u;
        let b3 = u * u * u;
        [
            b0 * start[0] + b1 * ctrl1[0] + b2 * ctrl2[0] + b3 * end[0],
            b0 * start[1] + b1 * ctrl1[1] + b2 * ctrl2[1] + b3 * end[1],
        ]
    };

    let sample_stop = |u: f32, alpha: f32| -> [f32; 4] {
        let scaled = u.clamp(0.0, 1.0) * (stops.len() - 1) as f32;
        let idx = (scaled.floor() as usize).min(stops.len() - 2);
        let frac = scaled - idx as f32;
        let a: Rgba = stops[idx].into();
        let b: Rgba = stops[idx + 1].into();
        let r = a.r + (b.r - a.r) * frac;
        let g = a.g + (b.g - a.g) * frac;
        let bl = a.b + (b.b - a.b) * frac;
        [r * alpha, g * alpha, bl * alpha, alpha]
    };

    for i in 0..=SEGMENTS {
        let s = i as f32 / SEGMENTS as f32;
        let u = tail + (head - tail) * s;
        let p = cubic(u);
        let p_next = cubic((u + 0.01).min(1.0));
        let tx = p_next[0] - p[0];
        let ty = p_next[1] - p[1];
        let len = tx.hypot(ty).max(1e-3);
        let nx = -ty / len;
        let ny = tx / len;
        // 头部圆润、尾部渐细
        let half_w = (1.5 + 7.5 * (s * std::f32::consts::PI).sin().max(0.0)) * fade;
        let alpha = (s * (1.0 - s * 0.25) * 0.65 * fade).clamp(0.0, 1.0);
        let vertex_color = sample_stop(s, alpha);
        positions.push([p[0] + nx * half_w, p[1] + ny * half_w]);
        positions.push([p[0] - nx * half_w, p[1] - ny * half_w]);
        colors.push(vertex_color);
        colors.push(vertex_color);
    }

    for i in 0..SEGMENTS {
        let base = (i * 2) as u32;
        indices.extend_from_slice(&[base, base + 1, base + 2, base + 1, base + 3, base + 2]);
    }

    let mesh = Arc::new(MeshData::new(positions, colors, indices));
    window.paint_mesh(&mesh, TransformationMatrix::unit(), 1.0);
}
