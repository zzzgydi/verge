// [INPUT]: 依赖 gpui-kit（gpui 的 div），primitives::dsl，primitives::soft_edge 的 FrostEdge 与 FrostSide（全局唯一渐进模糊内核），foundation::tokens 的 edge::SUBPAGE_EDGE_FADE 与 space::_32（底部向上延展 25.6px = 32 × 0.8 羽化带）。
// [OUTPUT]: 提供 ChatEdge 与 EdgeSide。ChatEdge 收 side（EdgeSide 的 Top | Bottom）、height、tone 与可选 scale。
// [POS]: chat/ 对话页的两道软边，web ui/chat-edge.tsx 的同形：严格委托全局唯一原语 primitives::soft_edge::FrostEdge（仅定方向、高度与承托色，零重复模糊实现）。bottom 铺在悬浮输入卡背后并向上延展 25.6px（32 × 0.8）柔和羽化，与顶部悬浮页头形成对称光学画框。只画不挡点。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::foundation::tokens::{edge as E, space};
use crate::primitives::{
    dsl::*,
    soft_edge::{FrostEdge, FrostSide},
};

/// 软边在对话页的哪一端。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeSide {
    Top,
    Bottom,
}

/// 底部输入卡上方羽化延展高（对齐 web chat-edge.css: var(--space-32) * 0.8 = 25.6px）
const BOTTOM_FEATHER: f32 = space::_32 * 0.8;

/// 对话页上下两道软边：严格委托全局唯一 FrostEdge 渐进模糊幕，内容从它下面滑过。
#[derive(IntoElement)]
pub struct ChatEdge {
    side: EdgeSide,
    height: f32,
    tone: Hsla,
    scale: f32,
}

impl ChatEdge {
    /// height：top 是页头盖住的高（软边从它的下沿起，页头不浮给 0），bottom 是悬浮输入栏实测高（向上另延展 25.6px 柔和羽化）
    pub fn new(side: EdgeSide, height: f32, tone: Hsla) -> Self {
        Self {
            side,
            height,
            tone,
            scale: 1.,
        }
    }

    /// 露在外面的那一截按比例收矮（scale <= 0 时不画；top 按 scale 缩放淡出带，bottom 保持输入卡背后垫满并按 80% 羽化上延）
    pub fn scale(mut self, k: f32) -> Self {
        self.scale = k;
        self
    }
}

impl RenderOnce for ChatEdge {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        if self.scale <= 0. {
            return div();
        }
        match self.side {
            EdgeSide::Top => {
                let h = (E::SUBPAGE_EDGE_FADE * self.scale).max(0.);
                div()
                    .absolute()
                    .top(px(self.height))
                    .left_0()
                    .right_0()
                    .h_n(h)
                    .child(FrostEdge::new(FrostSide::Top, self.tone).height(h))
            }
            EdgeSide::Bottom => {
                let h = (self.height + BOTTOM_FEATHER).max(0.);
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h_n(h)
                    .child(FrostEdge::new(FrostSide::Bottom, self.tone).height(h))
            }
        }
    }
}
