// [INPUT]: 依赖 gpui-kit（gpui 的 PathBuilder、FillOptions、FillRule、Background、Window、Bounds），geometry 的 Outline、Seg。
// [OUTPUT]: 提供 outline_is_finite、fill、stroke、polygon。全部入口在进入 lyon PathBuilder::build 前强制校验有限坐标，彻底杜绝 NaN/Inf 引发 sort_edges_below panic。
// [POS]: primitives 层里几何到 GPUI 路径的唯一出口。bounds 只给坐标原点，不裁轮廓。居中描边的盒外半宽由 Scene、Metal 保留。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 把几何轮廓交给 GPUI 的唯一出口：填、描与多边形。

use gpui_kit::{
    Background, Bounds, FillOptions, FillRule, PathBuilder, PathStyle, Pixels, Point, Window,
    point, px,
};

use crate::geometry::{Outline, Seg};

#[inline]
fn point_is_finite(p: [f32; 2]) -> bool {
    p[0].is_finite() && p[1].is_finite()
}

#[inline]
fn origin_is_finite(origin: Point<Pixels>) -> bool {
    f32::from(origin.x).is_finite() && f32::from(origin.y).is_finite()
}

/// 校验整条几何轮廓不含任何 NaN / Inf 坐标（保护 lyon_tessellation 免于排序比较器违背严格弱序触发 SIGABRT）
pub fn outline_is_finite(outline: &Outline) -> bool {
    !outline.segs.is_empty()
        && outline.segs.iter().all(|seg| match *seg {
            Seg::Move(p) | Seg::Line(p) => point_is_finite(p),
            Seg::Cubic(a, b, c) => point_is_finite(a) && point_is_finite(b) && point_is_finite(c),
            Seg::Close => true,
        })
}

fn build(mut pb: PathBuilder, outline: &Outline, origin: gpui_kit::Point<Pixels>) -> PathBuilder {
    let at = |p: [f32; 2]| point(origin.x + px(p[0]), origin.y + px(p[1]));
    for seg in &outline.segs {
        match *seg {
            Seg::Move(p) => pb.move_to(at(p)),
            Seg::Line(p) => pb.line_to(at(p)),
            Seg::Cubic(a, b, c) => pb.cubic_bezier_to(at(c), at(a), at(b)),
            Seg::Close => pb.close(),
        }
    }
    pb
}

/// 填一条轮廓（坐标相对 bounds 的左上角）；even_odd = 子路径互相挖空（头像窗框）
pub fn fill(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    outline: &Outline,
    color: impl Into<Background>,
    even_odd: bool,
) {
    if !origin_is_finite(bounds.origin) || !outline_is_finite(outline) {
        return;
    }
    let rule = if even_odd {
        FillRule::EvenOdd
    } else {
        FillRule::NonZero
    };
    let pb = PathBuilder::fill()
        .with_style(PathStyle::Fill(FillOptions::default().with_fill_rule(rule)));
    if let Ok(path) = build(pb, outline, bounds.origin).build() {
        window.paint_path(path, color);
    }
}

/// 沿轮廓居中描一道线（坐标相对 bounds 的左上角）
pub fn stroke(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    outline: &Outline,
    width: f32,
    color: impl Into<Background>,
) {
    if !width.is_finite()
        || width <= 0.0
        || !origin_is_finite(bounds.origin)
        || !outline_is_finite(outline)
    {
        return;
    }
    if let Ok(path) = build(PathBuilder::stroke(px(width)), outline, bounds.origin).build() {
        window.paint_path(path, color);
    }
}

/// 填一个闭合多边形（窗口坐标）：光标动画的四角
pub fn polygon(window: &mut Window, points: &[Point<Pixels>], color: impl Into<Background>) {
    if points.len() < 3
        || !points
            .iter()
            .all(|p| f32::from(p.x).is_finite() && f32::from(p.y).is_finite())
    {
        return;
    }
    let mut pb = PathBuilder::fill();
    pb.add_polygon(points, true);
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}
