// [INPUT]: 依赖 super 的 Outline、KAPPA 与 foundation::tokens::avatar（AVATAR_PORTHOLE_EXPONENT 超椭圆指数）。
// [OUTPUT]: 提供 FluidBannerAlign 与 fluid_avatar_banner_outline（真实超椭圆轮廓 + 左右双侧 C¹ 切圆液态弯月面过渡闭合 Outline）。
// [POS]: geometry 的面板避让几何，与 web ui/cutout.ts 的 fluidAvatarBannerClip 逐式同构：个人、他人与群主页的封面横幅让开叠压的头像。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 液态表面张力超椭圆避让轮廓。

use std::f32::consts::PI;

use super::{KAPPA, Outline};
use crate::foundation::tokens::avatar as M;

/// 真实超椭圆 |x/A|^e + |y/B|^e = 1 采样点与单位外法线（与 Avatar 舷窗同一指数 e = 4.5）
fn superellipse_sample(ax: f32, ay: f32, a: f32, b: f32, e: f32, theta: f32) -> (f32, f32, f32, f32) {
    let (s, c) = theta.sin_cos();
    let r = 1.0 / ((c.abs() / a).powf(e) + (s.abs() / b).powf(e)).powf(1.0 / e);
    let rx = r * c;
    let ry = r * s;
    let gx = rx.signum() * (rx.abs() / a).powf(e - 1.0) / a;
    let gy = ry.signum() * (ry.abs() / b).powf(e - 1.0) / b;
    let gl = gx.hypot(gy).max(1e-6);
    (ax + rx, ay + ry, gx / gl, gy / gl)
}

fn bisect_tangent(mut lo: f32, mut hi: f32, f: impl Fn(f32) -> f32, target: f32) -> f32 {
    let fa = f(lo) - target;
    for _ in 0..24 {
        let mid = (lo + hi) * 0.5;
        let fm = f(mid) - target;
        if (fa <= 0.0 && fm <= 0.0) || (fa >= 0.0 && fm >= 0.0) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) * 0.5
}

/// 沿圆心 (cx, cy)、半径 r，按递增角度（屏幕顺时针）采样圆弧段
fn push_cw_arc(out: &mut Outline, cx: f32, cy: f32, r: f32, start_ang: f32, end_ang: f32) {
    let mut end = end_ang;
    while end < start_ang {
        end += 2.0 * PI;
    }
    let steps = ((end - start_ang).abs() * r / 2.5).ceil().clamp(8.0, 28.0) as usize;
    for i in 1..=steps {
        let ang = start_ang + (end - start_ang) * (i as f32 / steps as f32);
        let (s, c) = ang.sin_cos();
        out.line_to([cx + r * c, cy + r * s]);
    }
}

/// 液态封面避让对齐方式：个人/他人走居左齐轨，群走居中双弯月面对称避让
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FluidBannerAlign {
    #[default]
    Left,
    Center,
}

/// 液态表面张力封面避让闭合轮廓（1:1 逐式同构于 Web fluidAvatarBannerClip）：
/// 支持居左（个人/他人）与居中（群）双模式
#[allow(clippy::too_many_arguments)]
pub fn fluid_avatar_banner_outline(
    width: f32,
    height: f32,
    outer_r: f32,
    avatar_w: f32,
    avatar_h: f32,
    overlap: f32,
    gap: f32,
    align: FluidBannerAlign,
) -> Outline {
    let mut out = Outline::new();
    let r = outer_r.min(width * 0.5).min(height * 0.5).max(0.0);
    let k = r * KAPPA;
    let e = M::AVATAR_PORTHOLE_EXPONENT;
    let ax = match align {
        FluidBannerAlign::Left => avatar_w * 0.5,
        FluidBannerAlign::Center => width * 0.5,
    };
    let ay = height - overlap + avatar_h * 0.5;
    let a = avatar_w * 0.5 + gap;
    let b = avatar_h * 0.5 + gap;

    let r_right = (overlap * 0.52).clamp(16.0, 30.0);
    let theta_r = bisect_tangent(
        -PI * 0.5,
        -0.02,
        |t| {
            let (_, py, _, ny) = superellipse_sample(ax, ay, a, b, e, t);
            py + r_right * ny
        },
        height - r_right,
    );
    let (pr_x, pr_y, pr_nx, _) = superellipse_sample(ax, ay, a, b, e, theta_r);
    let cx_r = (pr_x + r_right * pr_nx).min(width - r);
    let cy_r = height - r_right;

    // 顶左圆角 → 顶边 → 顶右圆角 → 右边 → 右下圆角 → 底边至右弯月面起点
    out.move_to([0.0, r]);
    out.cubic_to([0.0, r - k], [r - k, 0.0], [r, 0.0]);
    out.line_to([width - r, 0.0]);
    out.cubic_to([width - r + k, 0.0], [width, r - k], [width, r]);
    out.line_to([width, height - r]);
    out.cubic_to([width, height - r + k], [width - r + k, height], [width - r, height]);
    out.line_to([cx_r, height]);

    // 右侧弯月面切圆：从 (cx_r, height) 顺时针扫至 (pr_x, pr_y)
    let end_ang_r = (pr_y - cy_r).atan2(pr_x - cx_r);
    push_cw_arc(&mut out, cx_r, cy_r, r_right, PI * 0.5, end_ang_r);

    match align {
        FluidBannerAlign::Center => {
            let theta_l = bisect_tangent(
                -PI + 0.02,
                -PI * 0.5,
                |t| {
                    let (_, py, _, ny) = superellipse_sample(ax, ay, a, b, e, t);
                    py + r_right * ny
                },
                height - r_right,
            );
            let (pl_x, pl_y, pl_nx, _) = superellipse_sample(ax, ay, a, b, e, theta_l);
            let cx_l = (pl_x + r_right * pl_nx).max(r);

            let steps = 44usize;
            for i in 1..=steps {
                let t = theta_r + (theta_l - theta_r) * (i as f32 / steps as f32);
                let (x, y, _, _) = superellipse_sample(ax, ay, a, b, e, t);
                out.line_to([x, y]);
            }

            let start_ang_l = (pl_y - cy_r).atan2(pl_x - cx_l);
            push_cw_arc(&mut out, cx_l, cy_r, r_right, start_ang_l, PI * 0.5);
            out.line_to([r, height]);
            out.cubic_to([r - k, height], [0.0, height - r + k], [0.0, height - r]);
        }
        FluidBannerAlign::Left => {
            let r_left = ((height - overlap - gap) * 0.34).clamp(12.0, 24.0);
            let theta_l = bisect_tangent(
                -PI * 0.82,
                -PI * 0.5,
                |t| {
                    let (px, _, nx, _) = superellipse_sample(ax, ay, a, b, e, t);
                    px + r_left * nx
                },
                r_left,
            );
            let (pl_x, pl_y, _, pl_ny) = superellipse_sample(ax, ay, a, b, e, theta_l);
            let cy_l = (pl_y + r_left * pl_ny).max(r);

            let steps = 40usize;
            for i in 1..=steps {
                let t = theta_r + (theta_l - theta_r) * (i as f32 / steps as f32);
                let (x, y, _, _) = superellipse_sample(ax, ay, a, b, e, t);
                out.line_to([x, y]);
            }

            let start_ang_l = (pl_y - cy_l).atan2(pl_x - r_left);
            push_cw_arc(&mut out, r_left, cy_l, r_left, start_ang_l, PI);
        }
    }

    out.close();
    out
}
