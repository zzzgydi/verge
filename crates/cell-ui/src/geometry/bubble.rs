// [INPUT]: 依赖 super 的 P、Outline、corner 的连续曲率角与三次曲线工具，foundation::tokens 的 bubble（圆角、组内接缝角 JOIN_RADIUS、平滑度、倒角、楔）。
// [OUTPUT]: 提供 BubbleSide、BubbleForm（Capsule 私聊下垂楔 · GroupCapsule 群聊 Telegram 侧撇平底尾）、bubble_outline、bubble_drop、UNIT。bubble_outline 是气泡轮廓。bubble_drop 是楔伸出下沿的量。UNIT 是单行胶囊高 H。
// [POS]: geometry 的气泡轮廓，逐式照 web 的 chat/bubble-path.ts（iOS CCBubblePath 同一套数学）：私聊走原生平滑胶囊 + 下垂楔（Capsule），群聊走 Telegram 侧撇平底尾（GroupCapsule，严格隔离私聊形态），组内相接的楔侧角收成 JOIN_RADIUS；群聊一律取 Incoming 的轮廓（楔在左）。对方的气泡以体为轴整条水平镜像。chat/bubble 只拿它的段序列与数去画。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 气泡轮廓：私聊下垂楔胶囊与群聊 Telegram 侧撇平底尾胶囊。

use super::corner::{
    Cubic, along, append_corner, corner, corner_cubics, corners, push_cubic, solve, split,
};
use super::{Outline, P};
use crate::foundation::tokens::bubble as B;

/// 谁发的：我（右侧、尾巴在右）/ 对方（左侧，整条水平镜像）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BubbleSide {
    Outgoing,
    Incoming,
}

/// 外形（CCBubbleForm）：
/// - `Capsule`：私聊原生平滑胶囊 + 组尾下垂楔（零改动）。
/// - `GroupCapsule`：群聊专用 Telegram 侧撇平底尾（`TELEGRAM_TAIL_DEFAULT`，与 web bubble-path.ts 同式）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BubbleForm {
    Capsule { tail: bool, joined: bool },
    GroupCapsule { tail: bool, joined: bool },
}

/// 单行胶囊高 H：尾巴与光斑都以它为单位
pub const UNIT: f32 = B::CORNER_RADIUS * 2.;
/// 倒角的控制柄：四分之一圆的三次近似
const KAPPA: f32 = 0.5523;

/// 逐像素拟合 Telegram 群聊实机截图的默认 14 参（同 web TELEGRAM_TAIL_DEFAULT）
const TG_WALL_START: f32 = 0.25;
const TG_OUTER_C1_Y: f32 = -0.196;
const TG_OUTER_C2_X: f32 = 0.05;
const TG_OUTER_C2_Y: f32 = -0.032;
const TG_TIP_X: f32 = 0.156;
const TG_UNDER_C1_X: f32 = 0.07;
const TG_UNDER_C2_X: f32 = -0.076;
const TG_UNDER_C2_Y: f32 = -0.02;
const TG_NOTCH_X: f32 = -0.203;
const TG_NOTCH_Y: f32 = -0.089;
const TG_JOIN_C1_X: f32 = -0.33;
const TG_JOIN_C1_Y: f32 = -0.03;
const TG_JOIN_C2_X: f32 = -0.435;
const TG_JOIN_X: f32 = -0.475;

fn tail_points(start: [f32; 2], cubics: &[[f32; 6]]) -> Vec<P> {
    let mut out = vec![start];
    for c in cubics {
        out.extend([[c[0], c[1]], [c[2], c[3]], [c[4], c[5]]]);
    }
    out
}

/// 楔伸出矩形下沿的高（px）：仅私聊组尾下垂楔有下伸量；群聊 Telegram 侧撇尾平底无下伸
pub fn bubble_drop(form: BubbleForm) -> f32 {
    match form {
        BubbleForm::Capsule { tail: true, .. } => {
            tail_points(B::tail::START, B::tail::CUBICS)
                .iter()
                .fold(0f32, |m, p| m.max(p[1]))
                * UNIT
        }
        BubbleForm::Capsule { tail: false, .. } | BubbleForm::GroupCapsule { .. } => 0.,
    }
}

// ━━━ 私聊胶囊：四只连续曲率角 + 尾巴挂在尾巴那侧「平底与圆角的交界」J，根部与体的凹角倒一只小圆角 ━━━

fn capsule(pen: &mut Outline, w: f32, h: f32, tail: f32, joined: bool) {
    let k = corner(w, h, B::CORNER_RADIUS, B::CORNER_SMOOTHING);
    // 组内接缝的楔侧角：上接同组即收上角，不挂楔即收下角
    let seam = corner(w, h, B::JOIN_RADIUS, B::CORNER_SMOOTHING);
    let c = corners(w, h);
    pen.move_to([k.p, 0.]);
    append_corner(pen, if joined { &seam } else { &k }, c[0], 1.);
    let t = tail.clamp(0., 1.);
    let cubics = B::tail::CUBICS;
    if t > 0.001 && k.r > 0. && !cubics.is_empty() {
        let jx = w - k.p;
        let f = UNIT * t;
        let at = |x: f32, y: f32| -> P { [jx + x * f, h + y * f] };
        let c0 = cubics[0];
        let start = B::tail::START;
        let first: Cubic = [
            at(start[0], start[1]),
            at(c0[0], c0[1]),
            at(c0[2], c0[3]),
            at(c0[4], c0[5]),
        ];
        let fall = corner_cubics(&k, c[1][0], c[1][1], c[1][2])[2];
        let rho = (B::TAIL_FILLET * f)
            .min((fall[0][0] - jx) / 2.)
            .min((first[3][1] - h) / 2.);
        if rho > 0.001 {
            let trim = solve(&fall, 0, jx + rho);
            append_corner(pen, &k, c[1], trim);
            let a = split(&fall, trim).0;
            let rest = split(&first, solve(&first, 1, h + rho)).1;
            pen.cubic_to(
                along(a[3], a[2], rho * KAPPA),
                along(rest[0], rest[1], rho * KAPPA),
                rest[0],
            );
            push_cubic(pen, &rest);
        } else {
            append_corner(pen, &k, c[1], 1.);
            pen.line_to(first[0]);
            push_cubic(pen, &first);
        }
        for q in &cubics[1..] {
            pen.cubic_to(at(q[0], q[1]), at(q[2], q[3]), at(q[4], q[5]));
        }
    } else {
        append_corner(pen, &seam, c[1], 1.);
    }
    append_corner(pen, &k, c[2], 1.);
    append_corner(pen, &k, c[3], 1.);
}

// ━━━ 群聊胶囊：Telegram 侧撇平底尾（逐式同 web bubble-path.ts capsuleGroup） ━━━

fn capsule_group(pen: &mut Outline, w: f32, h: f32, tail: f32, joined: bool) {
    let k = corner(w, h, B::CORNER_RADIUS, B::CORNER_SMOOTHING);
    let seam = corner(w, h, B::JOIN_RADIUS, B::CORNER_SMOOTHING);
    let c = corners(w, h);
    let top_right = if joined { &seam } else { &k };
    pen.move_to([k.p, 0.]);
    append_corner(pen, top_right, c[0], 1.);

    let t = tail.clamp(0., 1.);
    if t > 0.001 && k.r > 0. {
        let unit = UNIT * t;
        let at = |nx: f32, ny: f32| -> P { [w + nx * unit, h + ny * unit] };
        let wall_y = top_right.p.max(h - TG_WALL_START * unit);
        let scale_y = if TG_WALL_START > 1e-4 {
            (h - wall_y) / (TG_WALL_START * unit)
        } else {
            1.
        };
        let join_end_x = k.p.max(w + TG_JOIN_X * unit);
        pen.line_to([w, wall_y]);
        pen.cubic_to(
            [w, h + TG_OUTER_C1_Y * unit * scale_y],
            [w + TG_OUTER_C2_X * unit, h + TG_OUTER_C2_Y * unit * scale_y],
            at(TG_TIP_X, 0.),
        );
        pen.cubic_to(
            at(TG_UNDER_C1_X, 0.),
            at(TG_UNDER_C2_X, TG_UNDER_C2_Y),
            at(TG_NOTCH_X, TG_NOTCH_Y),
        );
        pen.cubic_to(
            at(TG_JOIN_C1_X, TG_JOIN_C1_Y),
            [join_end_x.max(w + TG_JOIN_C2_X * unit), h],
            [join_end_x, h],
        );
    } else {
        append_corner(pen, &seam, c[1], 1.);
    }

    append_corner(pen, &k, c[2], 1.);
    append_corner(pen, &k, c[3], 1.);
}

/// 气泡轮廓：w × h 是气泡体，origin 是体左上角；路径按「尾巴在右」写，对方的气泡整条水平镜像。
pub fn bubble_outline(side: BubbleSide, form: BubbleForm, w: f32, h: f32, origin: P) -> Outline {
    let mut pen = Outline::new();
    if w <= 0. || h <= 0. {
        return pen;
    }
    match form {
        BubbleForm::Capsule { tail, joined } => {
            capsule(&mut pen, w, h, if tail { 1. } else { 0. }, joined)
        }
        BubbleForm::GroupCapsule { tail, joined } => {
            capsule_group(&mut pen, w, h, if tail { 1. } else { 0. }, joined)
        }
    }
    pen.close();
    let outgoing = side == BubbleSide::Outgoing;
    pen.map(|[x, y]| [origin[0] + if outgoing { x } else { w - x }, origin[1] + y])
}
