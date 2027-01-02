// [INPUT]: 依赖 gpui-kit（div、canvas、paint_quad、Bounds、Corners、Pixels、point、size、px、white）、foundation::motion（elapsed_secs、still）、foundation::palette、foundation::theme（ink、ink_alpha、is_dark、mix）与 foundation::tokens::icon。
// [OUTPUT]: 提供 Lamp 与 LampState（Running / Waiting / Error / Done）：1:1 对译 CrommaCode surface::lamp 的 5×5 LED 晶粒矩阵红绿灯状态指示器，支持平滑呼吸与静态低功耗态。
// [POS]: components 层的微硬件状态灯原语（跨 macOS / Windows / Linux 纯 GPUI 图元绘制，零自定义着色器依赖）。运行态与等待态随单调时钟柔和呼吸，错误与完成态静止零耗电；减弱动效时一律定帧。
// [PROTOCOL]: 变更时更新此头部，然后检查 GEMINI.md

use std::f32::consts::TAU;

use gpui_kit::*;

use crate::foundation::{
    motion,
    palette as c,
    theme::{ink, ink_alpha, is_dark, mix},
};

/// 四态红绿灯状态（1:1 对齐 CrommaCode `surface::lamp::Lamp`）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LampState {
    Running,
    Waiting,
    Error,
    Done,
}

impl LampState {
    fn period(self) -> Option<f32> {
        match self {
            Self::Running => Some(1.6),
            Self::Waiting => Some(2.6),
            Self::Error | Self::Done => None,
        }
    }
}

/// CrommaCode 1:1 硬件微矩阵状态灯：深色凹孔 + 圆环孔沿 + 5×5 彩色 LED 晶粒 + 玻璃高光点。
#[derive(IntoElement)]
pub struct Lamp {
    state: LampState,
    size: f32,
}

impl Lamp {
    pub fn new(state: LampState) -> Self {
        Self { state, size: 14.0 }
    }

    pub fn size(mut self, px_size: f32) -> Self {
        self.size = px_size.max(10.0);
        self
    }
}

impl RenderOnce for Lamp {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = self.state;
        let side = self.size;
        let dark = is_dark(cx);
        let live = state.period().is_some() && !motion::still(cx);
        if live {
            window.request_animation_frame();
        }
        let phase = match state.period() {
            Some(period) if !motion::still(cx) => (motion::elapsed_secs() / period).fract(),
            _ => 0.0,
        };
        let breath = match state {
            LampState::Running => 0.55 + 0.45 * (phase * TAU).sin().mul_add(0.5, 0.5),
            LampState::Waiting => 0.45 + 0.55 * (phase * TAU).sin().mul_add(0.5, 0.5),
            LampState::Error => 1.0,
            LampState::Done => 0.72,
        };

        let scrim = ink(c::SCRIM, cx);
        let inverse = ink(c::INVERSE, cx);
        let (signal, well_base, glow_base) = match state {
            LampState::Running => {
                let s = ink(c::SUCCESS, cx);
                (s, mix(s, scrim, if dark { 0.62 } else { 0.52 }), mix(s, inverse, 0.45))
            }
            LampState::Waiting => {
                let s = ink(c::WARNING, cx);
                (s, mix(s, scrim, if dark { 0.60 } else { 0.50 }), mix(s, inverse, 0.42))
            }
            LampState::Error => {
                let s = ink(c::DESTRUCTIVE, cx);
                (s, mix(s, scrim, if dark { 0.62 } else { 0.52 }), mix(s, inverse, 0.40))
            }
            LampState::Done => {
                let s = ink(c::MUTED_FOREGROUND, cx);
                let well = if dark {
                    mix(ink(c::CARD, cx), scrim, 0.45)
                } else {
                    mix(ink(c::BORDER, cx), ink(c::FOREGROUND, cx), 0.14)
                };
                (s, well, mix(s, inverse, 0.25))
            }
        };
        let collar_bg = if dark {
            ink_alpha(c::FOREGROUND, 0.10, cx)
        } else {
            ink_alpha(c::SCRIM, 0.08, cx)
        };
        let collar_edge = if dark {
            ink_alpha(c::INVERSE, 0.10, cx)
        } else {
            ink_alpha(c::INVERSE, 0.65, cx)
        };

        let paint = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let center = bounds.center();
                let outer_r = (side * 0.5).max(5.0);
                let well_r = (outer_r - 1.5).max(3.5);
                let lens_r = (well_r - 0.6).max(2.5);

                // 1. Subtle active ambient halo around recessed bezel.
                if state != LampState::Done {
                    let halo_r = outer_r;
                    let halo_bounds = Bounds::new(
                        center - point(px(halo_r), px(halo_r)),
                        size(px(halo_r * 2.0), px(halo_r * 2.0)),
                    );
                    window.paint_drop_shadows(
                        halo_bounds,
                        Corners::all(px(halo_r)),
                        &[BoxShadow {
                            color: signal.opacity(
                                (if dark { 0.34 } else { 0.22 }) * breath,
                            ),
                            offset: point(px(0.), px(0.)),
                            blur_radius: px(2.6 + 1.8 * breath),
                            spread_radius: px(0.2 + 0.35 * breath),
                            inset: false,
                        }],
                    );
                }

                // 2. Machined recessed collar bezel.
                let collar_b = Bounds::new(
                    center - point(px(outer_r), px(outer_r)),
                    size(px(outer_r * 2.0), px(outer_r * 2.0)),
                );
                window.paint_quad(
                    fill(collar_b, collar_bg)
                        .corner_radii(px(outer_r))
                        .border_widths(px(0.5))
                        .border_color(collar_edge),
                );

                // 3. Dark inner lamp cavity well.
                let well_b = Bounds::new(
                    center - point(px(well_r), px(well_r)),
                    size(px(well_r * 2.0), px(well_r * 2.0)),
                );
                window.paint_quad(fill(well_b, well_base).corner_radii(px(well_r)));

                // 4. Inner optical lens tint.
                let lens_b = Bounds::new(
                    center - point(px(lens_r), px(lens_r)),
                    size(px(lens_r * 2.0), px(lens_r * 2.0)),
                );
                let lens_alpha = if state == LampState::Done {
                    0.18
                } else {
                    0.20 + 0.16 * breath
                };
                window.paint_quad(fill(lens_b, signal.opacity(lens_alpha)).corner_radii(px(lens_r)));

                // 5. CrommaCode 5×5 circular-clipped LED crystal bead matrix.
                let pitch = (lens_r * 2.0) / 5.2;
                let bead_d = (pitch * 0.56).max(0.95);
                let max_dist_sq = (lens_r - bead_d * 0.28).powi(2);
                for gy in -2i32..=2 {
                    for gx in -2i32..=2 {
                        let dx = gx as f32 * pitch;
                        let dy = gy as f32 * pitch;
                        let dist_sq = dx * dx + dy * dy;
                        if dist_sq > max_dist_sq {
                            continue;
                        }
                        let falloff = (1.0 - (dist_sq / max_dist_sq) * 0.42).clamp(0.35, 1.0);
                        let bead_color = if state == LampState::Done {
                            signal.opacity(0.36 * falloff)
                        } else {
                            let core_mix = ((1.0 - (dist_sq / max_dist_sq)) * breath).clamp(0.0, 1.0);
                            mix(signal, glow_base, core_mix * 0.65)
                                .opacity((0.68 + 0.32 * breath) * falloff)
                        };
                        let bead_b = Bounds::new(
                            center + point(px(dx - bead_d * 0.5), px(dy - bead_d * 0.5)),
                            size(px(bead_d), px(bead_d)),
                        );
                        window.paint_quad(
                            fill(bead_b, bead_color).corner_radii(px(bead_d * 0.5)),
                        );
                    }
                }

                // 6. Subtle top-left glass specular glint reflection.
                let glint_r = (lens_r * 0.32).max(1.1);
                let glint_offset = point(px(-lens_r * 0.30), px(-lens_r * 0.32));
                let glint_b = Bounds::new(
                    center + glint_offset - point(px(glint_r), px(glint_r)),
                    size(px(glint_r * 2.0), px(glint_r * 2.0)),
                );
                window.paint_quad(
                    fill(
                        glint_b,
                        white().opacity(if state == LampState::Done { 0.14 } else { 0.32 }),
                    )
                    .corner_radii(px(glint_r)),
                );
            },
        )
        .size_full();

        div()
            .flex_none()
            .size(px(side))
            .flex()
            .items_center()
            .justify_center()
            .child(paint)
    }
}
