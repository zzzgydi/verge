// [INPUT]: 依赖 super 的 Outline、P，corner 的 smooth_rect（平滑度 0 即正圆角）。
// [OUTPUT]: 提供 capsule。
// [POS]: geometry 的胶囊轮廓：会员卡徽记的星环圆点（components::membership_pass_card::path）取它。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 胶囊的轮廓。

use super::corner::smooth_rect;
use super::{Outline, P};

/// 胶囊：左上原点 origin、宽 w 高 h，圆头半径 = 高的一半
pub fn capsule(origin: P, w: f32, h: f32) -> Outline {
    smooth_rect(origin, w, h, h / 2., 0.)
}
