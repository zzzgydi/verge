// [INPUT]: 依赖 gpui-kit（Bounds、Hsla、Pixels、Window、fill、point、px、size），geometry::{Outline, P}，primitives::paint。
// [OUTPUT]: 提供 build_pass_sheet_outline（单条闭合连续曲率超椭圆三联打孔纸票轮廓）、QR_SIZE、build_qr_modules、paint_qr_matrix 与 paint_metaball_lockup。
// [POS]: components::membership_pass_card 的纯几何与微图形层，平滑角与 web ui/smooth-geometry.ts 同式（n = 3.2、reach = 1.45、Catmull-Rom 锁定首尾切线）。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::f32::consts::FRAC_PI_4;

use gpui_kit::{Bounds, Hsla, Pixels, Window, fill as quad_fill, point, px, size};

use crate::geometry::{Outline, P};
use crate::primitives::paint;

/// Apple / Figma smoothing = 0.6 等效超椭圆参数
const EXPONENT: f32 = 3.2;
const REACH: f32 = 1.45;
const STEPS: usize = 6;

/// 确定性 21×21 Version-1 QR 矩阵阶数
pub const QR_SIZE: usize = 21;

/// 三联打孔纸票几何参数
#[derive(Clone, Copy, Debug)]
pub struct PassSheetGeometry<'a> {
    pub width: f32,
    pub height: f32,
    /// 两条撕裂凹口中心 Y 坐标（按升序排列）
    pub seams: &'a [f32],
    pub outer_radius: f32,
    pub notch_radius: f32,
    pub notch_depth: f32,
    pub notch_gap: f32,
}

/// 锁定首尾切线的 Catmull-Rom 三次贝塞尔段写入 Outline（同 web smooth-geometry.ts）
fn push_clamped_catmull_rom(
    out: &mut Outline,
    pts: &[P],
    start_tangent: P,
    end_tangent: P,
) {
    let last = pts.len().saturating_sub(1);
    for i in 0..last {
        let p1 = pts[i];
        let p2 = pts[i + 1];
        let p0 = if i == 0 {
            [p1[0] - start_tangent[0], p1[1] - start_tangent[1]]
        } else {
            pts[i - 1]
        };
        let p3 = if i + 1 == last {
            [p2[0] + end_tangent[0], p2[1] + end_tangent[1]]
        } else {
            pts[i + 2]
        };
        let c1 = [p1[0] + (p2[0] - p0[0]) / 6.0, p1[1] + (p2[1] - p0[1]) / 6.0];
        let c2 = [p2[0] - (p3[0] - p1[0]) / 6.0, p2[1] - (p3[1] - p1[1]) / 6.0];
        out.cubic_to(c1, c2, p2);
    }
}

/// 采样单个 90° 平滑超椭圆拐角写入 Outline
#[allow(clippy::too_many_arguments)]
fn push_smooth_corner(
    out: &mut Outline,
    vx: f32,
    vy: f32,
    in_dx: f32,
    in_dy: f32,
    out_dx: f32,
    out_dy: f32,
    reach_len: f32,
) {
    let l = reach_len.max(0.5);
    let cx = vx - in_dx * l + out_dx * l;
    let cy = vy - in_dy * l + out_dy * l;
    let mut pts = Vec::with_capacity(STEPS + 1);
    for i in 0..=STEPS {
        let t = (i as f32 / STEPS as f32) * std::f32::consts::FRAC_PI_2;
        // f32::FRAC_PI_2 略大于 π/2，cos(FRAC_PI_2) 为负零附近（-4.37e-8），直接 powf 非整数幂会产 NaN 触发 lyon 排序 panic
        let a = l * t.sin().max(0.0).powf(2.0 / EXPONENT);
        let b = l * t.cos().max(0.0).powf(2.0 / EXPONENT);
        pts.push([cx + in_dx * a - out_dx * b, cy + in_dy * a - out_dy * b]);
    }
    let s_step = (pts[1][0] - pts[0][0]).hypot(pts[1][1] - pts[0][1]);
    let e_step = (pts[STEPS][0] - pts[STEPS - 1][0]).hypot(pts[STEPS][1] - pts[STEPS - 1][1]);
    push_clamped_catmull_rom(
        out,
        &pts,
        [in_dx * s_step, in_dy * s_step],
        [out_dx * e_step, out_dy * e_step],
    );
}

/// 单条闭合连续曲率超椭圆三联打孔纸票轮廓（与 web buildPassSheetPath 逐段同构）
pub fn build_pass_sheet_outline(geom: PassSheetGeometry<'_>) -> Outline {
    let mut out = Outline::new();
    let (w, h) = (geom.width, geom.height);
    if w <= 4.0 || h <= 4.0 {
        return out;
    }
    let half_gap = geom.notch_gap / 2.0;
    let max_outer_l = (w / 2.0 - 2.0).min(h / 6.0);
    let l_out = (geom.outer_radius * REACH).min(max_outer_l).max(2.0);

    let valid_seams: Vec<f32> = geom
        .seams
        .iter()
        .copied()
        .filter(|&y| y > l_out + half_gap + 4.0 && y < h - l_out - half_gap - 4.0)
        .collect();

    let mut min_span = h;
    if let (Some(&first), Some(&last)) = (valid_seams.first(), valid_seams.last()) {
        min_span = (first - l_out - half_gap).min(h - l_out - (last + half_gap));
        for pair in valid_seams.windows(2) {
            min_span = min_span.min((pair[1] - pair[0] - geom.notch_gap) / 2.0);
        }
    }
    let l_n = (geom.notch_radius * REACH)
        .min(min_span - 1.0)
        .min(w / 4.0)
        .max(2.0);
    let depth = geom.notch_depth.min(w / 3.0).max(l_n + 3.0);

    out.move_to([l_out, 0.0]);
    out.line_to([w - l_out, 0.0]);
    push_smooth_corner(&mut out, w, 0.0, 1.0, 0.0, 0.0, 1.0, l_out);

    // 右侧下行凹口
    for &sy in &valid_seams {
        let top_y = sy - half_gap;
        let bot_y = sy + half_gap;
        out.line_to([w, top_y - l_n]);
        push_smooth_corner(&mut out, w, top_y, 0.0, 1.0, -1.0, 0.0, l_n);
        out.line_to([w - depth, top_y]);
        out.line_to([w - depth, bot_y]);
        out.line_to([w - l_n, bot_y]);
        push_smooth_corner(&mut out, w, bot_y, 1.0, 0.0, 0.0, 1.0, l_n);
    }

    // 右下外角 → 底边 → 左下外角
    out.line_to([w, h - l_out]);
    push_smooth_corner(&mut out, w, h, 0.0, 1.0, -1.0, 0.0, l_out);
    out.line_to([l_out, h]);
    push_smooth_corner(&mut out, 0.0, h, -1.0, 0.0, 0.0, -1.0, l_out);

    // 左侧上行凹口
    for &sy in valid_seams.iter().rev() {
        let top_y = sy - half_gap;
        let bot_y = sy + half_gap;
        out.line_to([0.0, bot_y + l_n]);
        push_smooth_corner(&mut out, 0.0, bot_y, 0.0, -1.0, 1.0, 0.0, l_n);
        out.line_to([depth, bot_y]);
        out.line_to([depth, top_y]);
        out.line_to([l_n, top_y]);
        push_smooth_corner(&mut out, 0.0, top_y, -1.0, 0.0, 0.0, -1.0, l_n);
    }

    // 左上外角闭合
    out.line_to([0.0, l_out]);
    push_smooth_corner(&mut out, 0.0, 0.0, 0.0, -1.0, 1.0, 0.0, l_out);
    out.close();
    out
}

// 确定性矢量 QR 矩阵，FNV-1a 作种子

fn is_finder_cell(r: usize, c: usize) -> Option<bool> {
    let in_box = |tr: usize, tc: usize| -> Option<bool> {
        if r < tr || c < tc {
            return None;
        }
        let (dr, dc) = (r - tr, c - tc);
        if dr > 6 || dc > 6 {
            return None;
        }
        if dr == 0 || dr == 6 || dc == 0 || dc == 6 {
            return Some(true);
        }
        if (2..=4).contains(&dr) && (2..=4).contains(&dc) {
            return Some(true);
        }
        Some(false)
    };
    in_box(0, 0)
        .or_else(|| in_box(0, QR_SIZE - 7))
        .or_else(|| in_box(QR_SIZE - 7, 0))
}

fn is_quiet_separator(r: usize, c: usize) -> bool {
    let top_l = r <= 7 && c <= 7 && (r == 7 || c == 7);
    let top_r = r <= 7 && c >= QR_SIZE - 8 && (r == 7 || c == QR_SIZE - 8);
    let bot_l = r >= QR_SIZE - 8 && c <= 7 && (r == QR_SIZE - 8 || c == 7);
    top_l || top_r || bot_l
}

/// 生成 21×21 确定性 QR 亮块坐标列表
pub fn build_qr_modules(seed_text: &str) -> Vec<(usize, usize)> {
    let mut h: u32 = 2_166_136_261;
    for b in seed_text.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(16_777_619);
    }
    let mut modules = Vec::with_capacity(220);
    for r in 0..QR_SIZE {
        for c in 0..QR_SIZE {
            if let Some(finder) = is_finder_cell(r, c) {
                if finder {
                    modules.push((c, r));
                }
                continue;
            }
            if is_quiet_separator(r, c) {
                continue;
            }
            if r == 6 || c == 6 {
                if (r + c) % 2 == 0 {
                    modules.push((c, r));
                }
                continue;
            }
            let mix = (((r + 3) * 31 + (c + 7) * 17) as u32).wrapping_mul(h | 1);
            if ((mix ^ (mix >> 13) ^ ((r * c) as u32)) & 7) < 4 {
                modules.push((c, r));
            }
        }
    }
    modules
}

/// 在给定 bounds 内绘制 crisp 确定性 QR 矩阵
pub fn paint_qr_matrix(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    modules: &[(usize, usize)],
    color: Hsla,
) {
    let side = f32::from(bounds.size.width).min(f32::from(bounds.size.height));
    let cell = side / QR_SIZE as f32;
    for &(cx, cy) in modules {
        let x0 = f32::from(bounds.origin.x) + cx as f32 * cell;
        let y0 = f32::from(bounds.origin.y) + cy as f32 * cell;
        let x1 = f32::from(bounds.origin.x) + (cx + 1) as f32 * cell;
        let y1 = f32::from(bounds.origin.y) + (cy + 1) as f32 * cell;
        window.paint_quad(quad_fill(
            Bounds::new(point(px(x0), px(y0)), size(px(x1 - x0), px(y1 - y0))),
            color,
        ));
    }
}

/// 绘制双徽标胶桥（Metaball Dual-Emblem Bridge：左 8 点星环 + 右极简门扉几何标）
pub fn paint_metaball_lockup(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    fg: Hsla,
    bg: Hsla,
) {
    let sx = f32::from(bounds.size.width) / 116.0;
    let sy = f32::from(bounds.size.height) / 50.0;
    let p = |x: f32, y: f32| [x * sx, y * sy];

    // 双圆平滑内凹胶桥外廓
    let mut bridge = Outline::new();
    bridge.move_to(p(25.0, 2.0));
    bridge.cubic_to(p(34.2, 2.0), p(41.8, 7.5), p(45.6, 11.4));
    bridge.cubic_to(p(49.8, 15.6), p(54.4, 16.4), p(58.0, 16.4));
    bridge.cubic_to(p(61.6, 16.4), p(66.2, 15.6), p(70.4, 11.4));
    bridge.cubic_to(p(74.2, 7.5), p(81.8, 2.0), p(91.0, 2.0));
    bridge.cubic_to(p(103.7, 2.0), p(114.0, 12.3), p(114.0, 25.0));
    bridge.cubic_to(p(114.0, 37.7), p(103.7, 48.0), p(91.0, 48.0));
    bridge.cubic_to(p(81.8, 48.0), p(74.2, 42.5), p(70.4, 38.6));
    bridge.cubic_to(p(66.2, 34.4), p(61.6, 33.6), p(58.0, 33.6));
    bridge.cubic_to(p(54.4, 33.6), p(49.8, 34.4), p(45.6, 38.6));
    bridge.cubic_to(p(41.8, 42.5), p(34.2, 48.0), p(25.0, 48.0));
    bridge.cubic_to(p(12.3, 48.0), p(2.0, 37.7), p(2.0, 25.0));
    bridge.cubic_to(p(2.0, 12.3), p(12.3, 2.0), p(25.0, 2.0));
    bridge.close();
    paint::fill(window, bounds, &bridge, fg, false);

    // 左圆：8 点星环
    let dot_r = 1.85 * sx.min(sy);
    for idx in 0..8 {
        let angle = idx as f32 * FRAC_PI_4;
        let cx = (25.0 + angle.cos() * 10.5) * sx;
        let cy = (25.0 + angle.sin() * 10.5) * sy;
        let dot = crate::geometry::capsule::capsule([cx - dot_r, cy - dot_r], dot_r * 2.0, dot_r * 2.0);
        paint::fill(window, bounds, &dot, bg, false);
    }

    // 右圆：极简 Cell 门扉几何标
    let mut gate = Outline::new();
    gate.move_to(p(91.0, 14.5));
    gate.line_to(p(100.5, 21.8));
    gate.line_to(p(100.5, 34.0));
    gate.line_to(p(94.4, 34.0));
    gate.line_to(p(94.4, 27.6));
    gate.cubic_to(p(94.4, 25.8), p(92.9, 24.4), p(91.0, 24.4));
    gate.cubic_to(p(89.1, 24.4), p(87.6, 25.8), p(87.6, 27.6));
    gate.line_to(p(87.6, 34.0));
    gate.line_to(p(81.5, 34.0));
    gate.line_to(p(81.5, 21.8));
    gate.close();
    paint::fill(window, bounds, &gate, bg, false);
}
