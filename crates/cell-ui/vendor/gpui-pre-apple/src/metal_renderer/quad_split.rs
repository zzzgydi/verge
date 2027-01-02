//! [bees] 大块圆角 quad 的拆分：圆角之外的部分走着色器的直角快路，只有四只角盒跑整条 SDF。
//!
//! 为什么：quad_fragment 对圆角 quad 的每个片元都走 SDF 全程（选角、镜像、超椭圆、两道边判断），
//! 只有「无圆角、无描边」才直接答底色。仪表盘的面是一枚近乎整窗的圆角 quad：5K 下每帧七百万片元走全程，
//! 2026-11-14 实测它一枚就让拖牌的 GPU 帧越过合成器的截止线、每秒掉三四拍（只画两枚大 quad 即复现，只画其余五百多枚即不掉）。
//!
//! 怎么拆：取四角半径的最大值 R（向上取整，外加一像素抗锯齿），一枚 quad 拆成中带（全宽、上下各让 R）、
//! 上带与下带（左右各让 R）三块直角件，与四只角盒。角盒是原 quad 原样（框、半径、超椭圆都不变，SDF 与原来逐像素相同），
//! 只把裁剪框收进 R × R 的角盒。七块两两不相交、并起来恰是原框，所以混合结果与不拆一致。
//! 只拆纯色、无描边、够大的：渐变按 quad 的框取色，拆了会变；小 quad 拆了只多顶点。
//! [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui::{Bounds, Corners, Quad, ScaledPixels, point, px, size};

/// 拆的门槛：面积至少这么多设备像素（约 512 见方），宽高都要放得下两只角盒再多一点
const MIN_AREA: f32 = 512.0 * 512.0;

/// 这一枚值不值得拆：纯色、无描边、有圆角、够大
pub(super) fn splittable(q: &Quad) -> bool {
    let e = &q.border_widths;
    let r = radius(&q.corner_radii);
    let (w, h) = (q.bounds.size.width.0, q.bounds.size.height.0);
    e.top.0 <= 0. && e.right.0 <= 0. && e.bottom.0 <= 0. && e.left.0 <= 0.
        && q.background.as_solid().is_some()
        && r > 0.
        && w * h >= MIN_AREA
        && w > 2. * r + 2.
        && h > 2. * r + 2.
}

/// 四角里最大的半径，向上取整再加一像素：角盒盖得住抗锯齿的那一圈
fn radius(c: &Corners<ScaledPixels>) -> f32 {
    let r = c.top_left.0.max(c.top_right.0).max(c.bottom_right.0).max(c.bottom_left.0);
    if r <= 0. { 0. } else { r.ceil() + 1. }
}

fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Bounds<ScaledPixels> {
    Bounds { origin: point(px(x0).scale(1.), px(y0).scale(1.)), size: size(px(x1 - x0).scale(1.), px(y1 - y0).scale(1.)) }
}

/// 拆成七块，追加进 out：三块直角件（无圆角，走快路）与四只角盒（原 quad，裁剪框收进角盒）。裁剪框都与原裁剪框取交
pub(super) fn split(q: &Quad, out: &mut Vec<Quad>) {
    let r = radius(&q.corner_radii);
    let (x0, y0) = (q.bounds.origin.x.0, q.bounds.origin.y.0);
    let (x1, y1) = (x0 + q.bounds.size.width.0, y0 + q.bounds.size.height.0);
    let clip = |b: Bounds<ScaledPixels>| q.content_mask.bounds.intersect(&b);
    let flat = |b: Bounds<ScaledPixels>| {
        let mut p = *q;
        p.bounds = b;
        p.corner_radii = Corners::default();
        p.content_mask.bounds = clip(b);
        p
    };
    let corner = |b: Bounds<ScaledPixels>| {
        let mut p = *q;
        p.content_mask.bounds = clip(b);
        p
    };
    out.push(flat(rect(x0, y0 + r, x1, y1 - r)));
    out.push(flat(rect(x0 + r, y0, x1 - r, y0 + r)));
    out.push(flat(rect(x0 + r, y1 - r, x1 - r, y1)));
    out.push(corner(rect(x0, y0, x0 + r, y0 + r)));
    out.push(corner(rect(x1 - r, y0, x1, y0 + r)));
    out.push(corner(rect(x0, y1 - r, x0 + r, y1)));
    out.push(corner(rect(x1 - r, y1 - r, x1, y1)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{ContentMask, Hsla};

    fn quad(w: f32, h: f32, r: f32) -> Quad {
        let b = rect(10., 20., 10. + w, 20. + h);
        Quad {
            bounds: b,
            content_mask: ContentMask { bounds: b },
            background: Hsla { h: 0.1, s: 0.4, l: 0.9, a: 1. }.into(),
            corner_radii: Corners::all(px(r).scale(1.)),
            ..Default::default()
        }
    }

    /// 七块的裁剪框两两不相交、面积之和恰是原框；直角件没有圆角
    #[test]
    fn pieces_tile_the_quad_exactly() {
        let q = quad(1200., 900., 23.5);
        assert!(splittable(&q));
        let mut out = Vec::new();
        split(&q, &mut out);
        assert_eq!(out.len(), 7);
        let area = |b: &Bounds<ScaledPixels>| b.size.width.0 * b.size.height.0;
        let total: f32 = out.iter().map(|p| area(&p.content_mask.bounds)).sum();
        assert!((total - 1200. * 900.).abs() < 0.5, "面积 {total}");
        for (i, a) in out.iter().enumerate() {
            for b in &out[i + 1..] {
                assert!(area(&a.content_mask.bounds.intersect(&b.content_mask.bounds)) < 1e-3, "裁剪框相交");
            }
        }
        assert!(out[..3].iter().all(|p| p.corner_radii.top_left.0 == 0.));
        assert!(out[3..].iter().all(|p| p.bounds == q.bounds && p.corner_radii.top_left.0 == 23.5));
    }

    /// 小的、带描边的、没有圆角的不拆
    #[test]
    fn small_bordered_or_square_stay_whole() {
        assert!(!splittable(&quad(200., 200., 12.)));
        assert!(!splittable(&quad(1200., 900., 0.)));
        let mut q = quad(1200., 900., 12.);
        q.border_widths.top = px(1.).scale(1.);
        assert!(!splittable(&q));
    }
}
