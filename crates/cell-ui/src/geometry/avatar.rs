// [INPUT]: 依赖 super 的 P、Outline，foundation::tokens 的 avatar（mobile 段 avatar* 的数）。
// [OUTPUT]: 提供 AvatarKind、Rect、avatar_box、porthole、badge_rect、frame、inset。
// [POS]: geometry 的头像几何。web avatar-geometry.ts 与 iOS CCAvatarGeometry 的逐函数移植。头像只有一种轮廓：舷窗。边长定盒，盒定段序列，种类只定占位。components::avatar 只管把它画出来。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 舷窗头像的轮廓与群主角标的盒。

use super::{Outline, P};
use crate::foundation::tokens::avatar as M;

/// 头像的主体：只决定占位（群落群字形，其余落首字）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AvatarKind {
    #[default]
    Person,
    Group,
    Bot,
    App,
}

/// 盒：左上角与宽高，逻辑像素。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// 头像的盒：size 是令牌里的边长档；舷窗高 = size + lift、宽 = 高 × aspect，布局一律按它摆
pub fn avatar_box(size: f32) -> (f32, f32) {
    let height = size + M::AVATAR_PORTHOLE_LIFT;
    (height * M::AVATAR_PORTHOLE_ASPECT, height)
}

/// 舷窗的窗框宽（盒宽的比例）
pub fn frame() -> f32 {
    M::AVATAR_PERSON_PORTHOLE_FRAME
}

/// 盒四边各收 d。
pub fn inset(r: Rect, d: f32) -> Rect {
    Rect {
        x: r.x + d,
        y: r.y + d,
        width: r.width - d * 2.,
        height: r.height - d * 2.,
    }
}

/// 舷窗：超椭圆 |x/a|^n + |y/b|^n = 1 按极角均分取点，闭合 Catmull-Rom 连成三次曲线
pub fn porthole(r: Rect) -> Outline {
    let mut out = Outline::new();
    let (a, b) = (r.width / 2., r.height / 2.);
    if a <= 0. || b <= 0. {
        return out;
    }
    let e = M::AVATAR_PORTHOLE_EXPONENT;
    let count = (M::AVATAR_PORTHOLE_SEGMENTS.round() as usize).max(8);
    let (cx, cy) = (r.x + a, r.y + b);
    let p: Vec<P> = (0..count)
        .map(|i| {
            let t = i as f32 / count as f32 * std::f32::consts::TAU;
            let (s, c) = t.sin_cos();
            let rr = 1. / ((c.abs() / a).powf(e) + (s.abs() / b).powf(e)).powf(1. / e);
            [cx + rr * c, cy + rr * s]
        })
        .collect();
    out.move_to(p[0]);
    for i in 0..count {
        let (p0, p1, p2, p3) = (
            p[(i + count - 1) % count],
            p[i],
            p[(i + 1) % count],
            p[(i + 2) % count],
        );
        out.cubic_to(
            [p1[0] + (p2[0] - p0[0]) / 6., p1[1] + (p2[1] - p0[1]) / 6.],
            [p2[0] - (p3[0] - p1[0]) / 6., p2[1] - (p3[1] - p1[1]) / 6.],
            p2,
        );
    }
    out.close();
    out
}

/// 群头像右下角的群主：盒 = 头像盒 × avatarBadge，贴右下角
pub fn badge_rect(w: f32, h: f32) -> Rect {
    let (width, height) = (w * M::AVATAR_BADGE, h * M::AVATAR_BADGE);
    Rect {
        x: w - width,
        y: h - height,
        width,
        height,
    }
}
