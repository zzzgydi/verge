// [INPUT]: 依赖 super 的 P、Outline、Seg，corner 的 bezier。
// [OUTPUT]: 提供 flatten：把一条闭合轮廓的第一条子路径压成折线。
// [POS]: geometry 的折线化。头像的群主角标经它把平滑圆角轮廓压成折线，再交 paint 画。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 轮廓压成折线。

use super::corner::bezier;
use super::{Outline, P, Seg};

/// 每段三次压成的折线段数：平滑圆角的一段三次最长约 0.6 r，8 段的弦高误差在 r = 24 时小于 0.02px
const CUBIC_STEPS: usize = 8;

/// 把一条闭合轮廓（第一条子路径）压成折线，首尾不重复
pub fn flatten(outline: &Outline) -> Vec<P> {
    let mut out: Vec<P> = Vec::new();
    let mut pen = [0., 0.];
    for seg in &outline.segs {
        match *seg {
            Seg::Move(p) => {
                if !out.is_empty() {
                    break;
                }
                out.push(p);
                pen = p;
            }
            Seg::Line(p) => {
                out.push(p);
                pen = p;
            }
            Seg::Cubic(a, b, c) => {
                let q = [pen, a, b, c];
                out.extend((1..=CUBIC_STEPS).map(|i| bezier(&q, i as f32 / CUBIC_STEPS as f32)));
                pen = c;
            }
            Seg::Close => break,
        }
    }
    out.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4);
    if out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    out
}
