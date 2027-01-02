// [INPUT]: 依赖 super 的 P、Outline；依赖 foundation::tokens 的 corner（SQUIRCLE）。
// [OUTPUT]: 提供 Corner、corner、corner_cubics、corners、Cubic 与 bezier、split、solve、along、append_corner、Radii、squircle、smooth_rect、smooth_rect_radii。corner是一角的参数。corner_cubics是一角的三段三次。corners是四角的顶点与方向。along是三次曲线的取点、分割、反解与切线接续。append_corner是把一角接进轮廓。squircle 把 CSS squircle 半径换成同轮廓的平滑角半径。smooth_rect是四角同半径的连续曲率圆角矩形。smooth_rect_radii 是四角各取半径的同一条曲线。
// [POS]: geometry的连续曲率角 Figma corner smoothing，web bubble-path.ts的 corner、cornerCubics 与 smooth-corner.ts的同一组公式。圆弧以三次近似（与气泡同式），气泡、头像的 Bot 平滑圆角、图片与卡都取它。令牌里的 rounded-* 与面板半径是 CSS squircle 的半径，primitives::surface 的 Rounding 经 squircle 换算后才进这条曲线。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 连续曲率角与平滑圆角矩形 smooth_rect，全桌面唯一一份。

use super::{Outline, P};
use crate::foundation::tokens::corner as tokens;

/// 一段三次贝塞尔：起点、两个控制点、终点
pub type Cubic = [P; 4];

/// 一角：半径 r、平滑度 s、沿边延伸 p、贝塞尔的 a / b / c / d 与圆弧张角
#[derive(Clone, Copy, Debug)]
pub struct Corner {
    pub r: f32,
    pub s: f32,
    pub p: f32,
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub theta: f32,
}

fn rad(deg: f32) -> f32 {
    deg.to_radians()
}

/// 直边 → 贝塞尔爬升 → 圆弧 → 对称回落；半径夹到短边一半，p 超出预算时保平滑度、压贝塞尔
pub fn corner(width: f32, height: f32, radius: f32, smoothing: f32) -> Corner {
    let budget = (width.min(height) / 2.).max(0.);
    let s = smoothing.clamp(0., 1.);
    let r = radius.max(0.).min(budget);
    let mut p = (1. + s) * r;
    let arc_measure = 90. * (1. - s);
    let arc = rad(arc_measure / 2.).sin() * r * std::f32::consts::SQRT_2;
    let p3_to_p4 = r * rad((90. - arc_measure) / 4.).tan();
    let c = p3_to_p4 * rad(45. * s).cos();
    let d = c * rad(45. * s).tan();
    let mut b = (p - arc - c - d) / 3.;
    let mut a = 2. * b;
    if p > budget {
        let room = budget - d - arc - c;
        b = b.min(room - room / 6.);
        a = room - b;
        p = budget;
    }
    Corner {
        r,
        s,
        p,
        a,
        b,
        c,
        d,
        theta: rad(arc_measure),
    }
}

/// 一角的三段三次（爬升 · 圆弧 · 回落），角点 v、进角方向 u、出角方向 w
pub fn corner_cubics(k: &Corner, v: P, u: P, w: P) -> [Cubic; 3] {
    let at =
        |du: f32, dv: f32| -> P { [v[0] + u[0] * du + w[0] * dv, v[1] + u[1] * du + w[1] * dv] };
    let lead = k.a + k.b + k.c;
    let p3 = at(-k.p + lead, k.d);
    let p4 = at(-k.d, k.p - lead);
    let c = at(-k.r, k.r);
    let a0 = (p3[1] - c[1]).atan2(p3[0] - c[0]);
    let a1 = a0 + k.theta;
    let h = (k.r * 4. / 3.) * (k.theta / 4.).tan();
    [
        [
            at(-k.p, 0.),
            at(-k.p + k.a, 0.),
            at(-k.p + k.a + k.b, 0.),
            p3,
        ],
        [
            p3,
            [p3[0] - h * a0.sin(), p3[1] + h * a0.cos()],
            [p4[0] + h * a1.sin(), p4[1] - h * a1.cos()],
            p4,
        ],
        [p4, at(0., k.p - k.a - k.b), at(0., k.p - k.a), at(0., k.p)],
    ]
}

/// 四角：顶点、进角方向、出角方向（右上起顺时针，y 朝下）
pub fn corners(w: f32, h: f32) -> [[P; 3]; 4] {
    [
        [[w, 0.], [1., 0.], [0., 1.]],
        [[w, h], [0., 1.], [-1., 0.]],
        [[0., h], [-1., 0.], [0., -1.]],
        [[0., 0.], [0., -1.], [1., 0.]],
    ]
}

/// 三次贝塞尔在 t 处的点。
pub fn bezier(q: &Cubic, t: f32) -> P {
    let m = 1. - t;
    let w = [m * m * m, 3. * m * m * t, 3. * m * t * t, t * t * t];
    [
        w[0] * q[0][0] + w[1] * q[1][0] + w[2] * q[2][0] + w[3] * q[3][0],
        w[0] * q[0][1] + w[1] * q[1][1] + w[2] * q[2][1] + w[3] * q[3][1],
    ]
}

/// de Casteljau 一分为二
pub fn split(q: &Cubic, t: f32) -> (Cubic, Cubic) {
    let l = |a: P, b: P| -> P { [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t] };
    let (a, b, e) = (l(q[0], q[1]), l(q[1], q[2]), l(q[2], q[3]));
    let (d, f) = (l(a, b), l(b, e));
    let m = l(d, f);
    ([q[0], a, d, m], [m, f, e, q[3]])
}

/// 单调坐标 axis 在 [0, 1] 上取到 target 的参数（二分）
pub fn solve(q: &Cubic, axis: usize, target: f32) -> f32 {
    let (mut lo, mut hi) = (0f32, 1f32);
    let rising = bezier(q, 1.)[axis] >= bezier(q, 0.)[axis];
    for _ in 0..24 {
        let mid = (lo + hi) / 2.;
        if (bezier(q, mid)[axis] < target) == rising {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) / 2.
}

/// 从 p 沿「o → p」的方向再走 d：切线接续的控制点
pub fn along(p: P, o: P, d: f32) -> P {
    let (dx, dy) = (p[0] - o[0], p[1] - o[1]);
    let n = dx.hypot(dy).max(1e-4);
    [p[0] + dx / n * d, p[1] + dy / n * d]
}

/// 把一段三次贝塞尔接进轮廓。
pub fn push_cubic(out: &mut Outline, q: &Cubic) {
    out.cubic_to(q[1], q[2], q[3]);
}

/// 把一角接进路径：直线到进角切点 → 三段；trim < 1 时回落段在参数 trim 处停（私聊在这里接尾巴的倒角）
pub fn append_corner(out: &mut Outline, k: &Corner, c: [P; 3], trim: f32) {
    let q = corner_cubics(k, c[0], c[1], c[2]);
    out.line_to(q[0][0]);
    if k.r <= 0. {
        return;
    }
    push_cubic(out, &q[0]);
    push_cubic(out, &q[1]);
    if trim < 1. {
        push_cubic(out, &split(&q[2], trim).0);
    } else {
        push_cubic(out, &q[2]);
    }
}

/// 四角半径，CSS 次序：左上、右上、右下、左下。
pub type Radii = [f32; 4];

/// CSS corner-shape: squircle 半径 → 同轮廓的平滑角半径（平滑度取 corner.smoothing）；直接当平滑角会大一圈。
pub const fn squircle(radius: f32) -> f32 {
    radius * tokens::SQUIRCLE
}

/// 连续曲率圆角矩形（CCSmoothCorner.path）：图片、卡与 AI 头像的轮廓，origin 是左上角
pub fn smooth_rect(origin: P, w: f32, h: f32, radius: f32, smoothing: f32) -> Outline {
    smooth_rect_radii(origin, w, h, [radius; 4], smoothing)
}

/// 四角各取其半径的连续曲率圆角矩形；半径为 0 的角是直角。四角同值时与 smooth_rect 逐段相同
pub fn smooth_rect_radii(origin: P, w: f32, h: f32, radii: Radii, smoothing: f32) -> Outline {
    let mut out = Outline::new();
    if w <= 0. || h <= 0. {
        return out;
    }
    let [tl, tr, br, bl] = radii.map(|r| corner(w, h, r, smoothing));
    out.move_to([tl.p, 0.]);
    for (k, c) in [tr, br, bl, tl].iter().zip(corners(w, h)) {
        append_corner(&mut out, k, c, 1.);
    }
    out.close();
    out.map(|p| [origin[0] + p[0], origin[1] + p[1]])
}
