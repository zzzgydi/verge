// [INPUT]: 依赖 gpui-kit（ActiveTheme、SharedString、Window、App、IntoElement、ParentElement、Styled、RenderOnce），foundation::icons::Icon，foundation::palette（PRIMARY、PRIMARY_FOREGROUND、MUTED、MUTED_FOREGROUND、DESTRUCTIVE、DESTRUCTIVE_TEXT、SUCCESS、WARNING、INFO、CARD、HAIRLINE、FOREGROUND），foundation::theme（ink、ink_alpha、is_dark），foundation::tokens（icon::XS、role::line::HAIRLINE、space），primitives::{dsl::*, surface::Look}。
// [OUTPUT]: 提供 Badge 与 BadgeVariant（Primary / Tinted / Secondary / Outline / Success / Warning / Danger / Info / Beta）。Badge 接收 label、variant、可选 icon（tokens::icon::XS）与可选 dot（6px 语义状态点）。
// [POS]: components 层全局唯一统一胶囊徽章与状态标签原语，web ui/badge.tsx 的桌面同形；所有状态胶囊、协议签、规则类型签与计数签统一收口至此，主色跟随 Verge 品牌色，严禁散落自绘彩色外发光标签。
// [PROTOCOL]: 变更时更新此头部，然后检查 GEMINI.md

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

use crate::foundation::{
    icons::Icon,
    palette as c,
    theme::{ink, ink_alpha, is_dark},
    tokens::{icon, role::line, space},
};
use crate::primitives::{dsl::*, surface::Look};

/// 全局统一状态徽章与标签变体（所有页面只认此套克制色阶）
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BadgeVariant {
    #[default]
    Primary,
    /// 品牌主色轻洗底（用于选中/强调标签，零硬框线）
    Tinted,
    /// 静音中性灰底（默认信息标签：协议、来源、规则类型、计数）
    Secondary,
    /// 卡面实底 + 1px 发丝边
    Outline,
    /// 运行/低延迟/直连语义态
    Success,
    /// 警示/中延迟/暂停语义态
    Warning,
    /// 错误/失败/拦截语义态
    Danger,
    /// 信息/远端/辅蓝语义态
    Info,
    Beta,
}

/// 全局唯一胶囊状态徽章：克制色阶、统一内距与字阶、支持可选前导图标或 6px 状态点。
#[derive(IntoElement)]
pub struct Badge {
    label: SharedString,
    variant: BadgeVariant,
    icon: Option<Icon>,
    dot: bool,
}

impl Badge {
    /// 以文案造一枚默认 Primary 变体的状态徽章。
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            variant: BadgeVariant::default(),
            icon: None,
            dot: false,
        }
    }

    /// 指定状态变体。
    pub fn variant(mut self, variant: BadgeVariant) -> Self {
        self.variant = variant;
        self
    }

    /// 可选前导图标（固定 tokens::icon::XS）。
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// 可选 6px 实心语义状态点（用于 Running / Offline / Capturing 等在线态，无外发光杂讯）。
    pub fn dot(mut self, on: bool) -> Self {
        self.dot = on;
        self
    }
}

impl RenderOnce for Badge {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let dark = is_dark(cx);
        let wash = if dark { 0.16 } else { 0.11 };
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let (fg, look) = match self.variant {
            BadgeVariant::Primary => (primary_fg, Look::new().fill(primary)),
            BadgeVariant::Tinted => (
                primary,
                Look::new().fill(primary.opacity(wash)),
            ),
            BadgeVariant::Secondary => (
                ink(c::MUTED_FOREGROUND, cx),
                Look::new().fill(ink(c::MUTED, cx)),
            ),
            BadgeVariant::Outline => (
                ink(c::FOREGROUND, cx),
                Look::new()
                    .fill(ink(c::CARD, cx))
                    .border(line::HAIRLINE, ink(c::HAIRLINE_STRONG, cx)),
            ),
            BadgeVariant::Success => (
                ink(c::SUCCESS, cx),
                Look::new().fill(ink_alpha(c::SUCCESS, wash, cx)),
            ),
            BadgeVariant::Warning => (
                ink(c::WARNING, cx),
                Look::new().fill(ink_alpha(c::WARNING, wash, cx)),
            ),
            BadgeVariant::Danger => (
                ink(c::DESTRUCTIVE_TEXT, cx),
                Look::new().fill(ink_alpha(c::DESTRUCTIVE, wash, cx)),
            ),
            BadgeVariant::Info => (
                ink(c::INFO, cx),
                Look::new().fill(ink_alpha(c::INFO, wash, cx)),
            ),
            BadgeVariant::Beta => (
                primary,
                Look::new().border(line::HAIRLINE, primary.opacity(0.6)),
            ),
        };
        let has_leading = self.icon.is_some() || self.dot;
        let pad_l = if has_leading { space::_6 } else { space::_8 };
        let dot_el = self
            .dot
            .then(|| div().size(px(6.)).flex_none().rounded_full().bg(fg));
        row()
            .fixed_box()
            .gap_n(space::_4)
            .py_n(space::_2)
            .pl_n(pad_l)
            .pr_n(space::_8)
            .whitespace_nowrap()
            .type_style(style::CAPTION_MEDIUM)
            .text_color(fg)
            .children(dot_el)
            .children(self.icon.map(|i| i.el(icon::XS, fg)))
            .child(self.label)
            .capsule_look(look)
    }
}
