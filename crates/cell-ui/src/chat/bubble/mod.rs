// [INPUT]: 依赖子模块 color_math、layout、paint、theme、view，gpui-kit（App、Hsla、SharedString），foundation::{Tone, palette as c, tokens::bubble as B}，geometry::bubble（BubbleForm、BubbleSide）。
// [OUTPUT]: 提供 MessageBubble、BubbleQuote、BubbleTheme、BubbleThemePreset、BubbleColors、bubble_colors、bubble_colors_in、set_bubble_theme、bubble_theme；对 chat 提供 Skin、skin、bubble_accent 与 BUBBLE_LINE；对 crate 提供 bubble_dust_radii。
// [POS]: chat/bubble 的模块门面与基础几何/皮色映射，向 chat/mod.rs 与同级 voice/text/group_row 保持原有公开与包内接口不变。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

mod color_math;
mod layout;
mod paint;
mod theme;
mod view;

use gpui_kit::{App, Hsla, SharedString};

use crate::foundation::{Tone, palette as c, tokens::bubble as B};
use crate::geometry::bubble::{BubbleForm, BubbleSide};

pub use theme::{
    BubbleColors, BubbleTheme, BubbleThemePreset, bubble_colors, bubble_colors_in, bubble_theme,
    set_bubble_theme,
};
pub use view::MessageBubble;

/// 单行正文的行框：单行气泡高 = 2 × 圆角（恰是平滑胶囊），多行时逐行叠加，行间无额外空隙
pub(super) const BUBBLE_LINE: f32 = crate::foundation::tokens::style::CHAT.line;

const _: () = assert!(
    BUBBLE_LINE + B::PADDING_V * 2. == B::CORNER_RADIUS * 2.,
    "a one-line bubble must be exactly two corner radii high"
);

/// 引用块：被回复者的名字与原话（都已本地化）
#[derive(Clone, Debug)]
pub struct BubbleQuote {
    pub author: SharedString,
    pub text: SharedString,
}

/// 一侧气泡的皮（照 CellCode agent-bubble-*）：上下线性底 top → bottom、贴轮廓的亮线 lit、外沿暗线 edge、正文色 ink
#[derive(Clone, Copy)]
pub(super) struct Skin {
    pub top: Tone,
    pub bottom: Tone,
    pub lit: Tone,
    pub edge: Tone,
    pub ink: Tone,
}

/// 我方是素灰/微玻璃阶；对方是最浅卡面的白（big.yaml 的 bubble-incoming），同一副上下渐变、亮线与暗线的立体皮
pub(super) fn skin(side: BubbleSide) -> Skin {
    match side {
        BubbleSide::Outgoing => Skin {
            top: c::BUBBLE_OUTGOING_TOP,
            bottom: c::BUBBLE_OUTGOING_BOTTOM,
            lit: c::BUBBLE_OUTGOING_LIT,
            edge: c::BUBBLE_OUTGOING_EDGE,
            ink: c::BUBBLE_OUTGOING_INK,
        },
        BubbleSide::Incoming => Skin {
            top: c::BUBBLE_INCOMING_TOP,
            bottom: c::BUBBLE_INCOMING_BOTTOM,
            lit: c::BUBBLE_INCOMING_LIT,
            edge: c::BUBBLE_INCOMING_EDGE,
            ink: c::BUBBLE_INCOMING_INK,
        },
    }
}

/// 一侧的强调色：跟随当前全局气泡主题（Cell Default 取同侧正文色 ink，自定义主题取对比度达标的强调色）
pub(super) fn bubble_accent(side: BubbleSide, cx: &App) -> Hsla {
    bubble_colors_in(side, &bubble_theme(cx), cx).accent
}

/// 气泡的四角圆角半径 [tl, tr, br, bl]：楔侧组尾给 0（保留尾巴），接缝给 JOIN_RADIUS，其余给 CORNER_RADIUS
pub(crate) fn bubble_dust_radii(side: BubbleSide, form: BubbleForm) -> [f32; 4] {
    let (tail, joined) = match form {
        BubbleForm::Capsule { tail, joined } | BubbleForm::GroupCapsule { tail, joined } => {
            (tail, joined)
        }
    };
    let r = B::CORNER_RADIUS;
    let join = B::JOIN_RADIUS;
    match side {
        BubbleSide::Incoming => [
            if joined { join } else { r },
            r,
            r,
            if tail { 0.0 } else { join },
        ],
        BubbleSide::Outgoing => [
            r,
            if joined { join } else { r },
            if tail { 0.0 } else { join },
            r,
        ],
    }
}
