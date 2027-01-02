// [INPUT]: 依赖 super 的 Outline，corner 的 Radii 与 smooth_rect_radii。
// [OUTPUT]: 提供 RoundRect：平滑圆角矩形（盒 + 四角半径 + 平滑度），outline 交出它的轮廓。
// [POS]: geometry 的平滑圆角矩形。surface 的 Rounding::rect 交出它，气泡媒体与图片管线的预裁据它取同一条轮廓。阴影由 GPU 图元画，这里不算影。不碰 GPUI。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 平滑圆角矩形与它的轮廓。

use super::Outline;
use super::corner::{Radii, smooth_rect_radii};

/// 平滑圆角矩形：左上 (x, y)、宽高、四角半径与平滑度（半径可为 ∞，即短边一半的胶囊）
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub radii: Radii,
    pub smoothing: f32,
}

impl RoundRect {
    /// 轮廓：一条顺时针的平滑圆角曲线（geometry::corner::smooth_rect）
    pub fn outline(&self) -> Outline {
        smooth_rect_radii([self.x, self.y], self.w, self.h, self.radii, self.smoothing)
    }
}
