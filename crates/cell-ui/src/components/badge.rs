// [INPUT]: 依赖 gpui-kit（SharedString、Window、App、IntoElement、ParentElement、Styled、RenderOnce），foundation::icons::Icon，foundation::palette（PRIMARY、PRIMARY_FOREGROUND、MUTED、MUTED_FOREGROUND、DESTRUCTIVE、CARD、BORDER、FOREGROUND），foundation::theme（ink、ink_alpha），foundation::tokens（icon::XS、role::line::HAIRLINE、space），primitives::{dsl::*, surface::Look}。
// [OUTPUT]: 提供 Badge 与 BadgeVariant（Primary / Secondary / Danger / Outline / Beta）。Badge 接收 label、variant 与可选 icon（尺寸 tokens::icon::XS）。
// [POS]: components 层的单色律胶囊状态徽章，web ui/badge.tsx 的桌面同形；仅用于静态状态标注，明暗双主题走语义色令牌，不用于可点控件。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::foundation::{
    icons::Icon,
    palette as c,
    theme::{ink, ink_alpha},
    tokens::{icon, role::line, space},
};
use crate::primitives::{dsl::*, surface::Look};

/// 状态徽章变体（与 web ui/badge.tsx 的 BadgeVariant 1:1 对齐）
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BadgeVariant {
    #[default]
    Primary,
    Secondary,
    Danger,
    Outline,
    Beta,
}

/// 胶囊状态徽章：web ui/badge.tsx 的桌面同形。
#[derive(IntoElement)]
pub struct Badge {
    label: SharedString,
    variant: BadgeVariant,
    icon: Option<Icon>,
}

impl Badge {
    /// 以文案造一枚默认 Primary 变体的状态徽章。
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            variant: BadgeVariant::default(),
            icon: None,
        }
    }

    /// 指定状态变体（Primary / Secondary / Danger / Outline / Beta）。
    pub fn variant(mut self, variant: BadgeVariant) -> Self {
        self.variant = variant;
        self
    }

    /// 可选前导图标（固定 tokens::icon::XS）。
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
}

impl RenderOnce for Badge {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (fg, look) = match self.variant {
            BadgeVariant::Primary => (
                ink(c::PRIMARY_FOREGROUND, cx),
                Look::new().fill(ink(c::PRIMARY, cx)),
            ),
            BadgeVariant::Secondary => (
                ink(c::MUTED_FOREGROUND, cx),
                Look::new().fill(ink(c::MUTED, cx)),
            ),
            BadgeVariant::Danger => (
                ink(c::DESTRUCTIVE, cx),
                Look::new().fill(ink_alpha(c::DESTRUCTIVE, 0.12, cx)),
            ),
            BadgeVariant::Outline => (
                ink(c::FOREGROUND, cx),
                Look::new()
                    .fill(ink(c::CARD, cx))
                    .border(line::HAIRLINE, ink(c::BORDER, cx)),
            ),
            BadgeVariant::Beta => (
                ink(c::PRIMARY, cx),
                Look::new().border(line::HAIRLINE, ink(c::PRIMARY, cx)),
            ),
        };
        let pad_l = if self.icon.is_some() {
            space::_6
        } else {
            space::_8
        };
        row()
            .fixed_box()
            .gap_n(space::_4)
            .py_n(space::_2)
            .pl_n(pad_l)
            .pr_n(space::_8)
            .whitespace_nowrap()
            .type_style(style::LABEL_MEDIUM)
            .text_color(fg)
            .children(self.icon.map(|i| i.el(icon::XS, fg)))
            .child(self.label)
            .capsule_look(look)
    }
}
