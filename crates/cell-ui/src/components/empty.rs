// [INPUT]: 依赖 gpui-kit（gpui 的 div、RenderOnce），foundation::icons 的 Icon，foundation::theme 的 ink，foundation::palette（muted、foreground、faint-foreground）与 foundation::tokens 的 style、icon、space、width、role::row::item::FACE、role::page::HERO_TILE，foundation::weight 的 regular。
// [OUTPUT]: 提供 Empty 与 EmptySize。Empty 只收 art（可选自定义插图）、icon（圆形 muted 徽章里的单色字形）、title（foreground）、description（faint-foreground，至多 width::_380）与 size（纯缺省态原语，结构上不含按钮槽）。
// [POS]: components 层全站唯一的极简缺省态范式原语，web ui/empty.tsx 的同形：大留白居中排布、无卡无边无底；三档（small 24×28 gap-12 44px徽章/20px图标 / medium 40×56 gap-20 48px徽章/24px图标 / large 48×72 gap-28），聊天空态与目录分组缺省共用同一原语。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use crate::foundation::{
    icons::Icon,
    palette as c,
    theme::ink,
    tokens::{
        icon as I,
        role::{page as P, row::item as ITEM},
        space, width,
    },
};
use crate::primitives::dsl::*;
use gpui_kit::*;

/// 空态三档（对齐 web ui/empty.tsx）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum EmptySize {
    Small,
    #[default]
    Medium,
    Large,
}

impl EmptySize {
    /// (左右内距, 上下内距, 件距)：web small px-24 py-28 gap-12 · medium px-40 py-56 gap-20 · large px-48 py-72 gap-28
    fn pad(self) -> (f32, f32, f32) {
        match self {
            Self::Small => (space::_24, space::_28, space::_12),
            Self::Medium => (space::_40, space::_48 + space::_8, space::_20),
            Self::Large => (space::_48, space::_64 + space::_8, space::_28),
        }
    }

    /// 线描插图的边长：small 96 / medium 128 / large 160
    pub fn art_size(self) -> f32 {
        match self {
            Self::Small => space::_64 + space::_32,
            Self::Medium => space::_64 * 2.,
            Self::Large => width::_160,
        }
    }
}

/// 统一缺省原语：居中无卡无边无底，支持 art / icon 徽章、标题与浅墨说明。
#[derive(IntoElement)]
pub struct Empty {
    title: SharedString,
    size: EmptySize,
    art: Option<AnyElement>,
    icon: Option<Icon>,
    description: Option<SharedString>,
}

impl Empty {
    /// 一句标题的空态（medium 档）。
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            size: EmptySize::Medium,
            art: None,
            icon: None,
            description: None,
        }
    }

    /// 档：Small / Medium / Large。
    pub fn size(mut self, s: EmptySize) -> Self {
        self.size = s;
        self
    }

    /// 线描插图槽（给了即取代圆形 icon 徽章）
    pub fn art(mut self, el: impl IntoElement) -> Self {
        self.art = Some(el.into_any_element());
        self
    }

    /// 圆形 muted 徽章里的单色字形（small 44px 徽章内 20px / medium·large 48px 徽章内 24px）。
    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = Some(i);
        self
    }

    /// 标题下的浅墨说明（FAINT_FOREGROUND，最宽 380px）。
    pub fn description(mut self, d: impl Into<SharedString>) -> Self {
        self.description = Some(d.into());
        self
    }
}

impl RenderOnce for Empty {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let is_small = self.size == EmptySize::Small;
        let (px_x, px_y, gap) = self.size.pad();
        let fg = ink(c::FOREGROUND, cx);

        let lead = if let Some(art) = self.art {
            Some(center_sq(self.size.art_size()).child(art).into_any_element())
        } else {
            self.icon.map(|i| {
                let (disc, glyph) = if is_small {
                    (ITEM::FACE, I::XL)
                } else {
                    (P::HERO_TILE, I::_2XL)
                };
                center_sq(disc)
                    .round_full()
                    .bg_muted(cx)
                    .child(i.el(glyph, fg))
                    .into_any_element()
            })
        };

        let (title_style, desc_style) = if is_small {
            (style::BASE, style::NOTE)
        } else {
            (style::HEAD, style::BODY)
        };
        let text_gap = if is_small { space::_4 } else { space::_8 };

        let words = vstack_full(text_gap)
            .items_center()
            .min_w_0()
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_center()
                    .type_style(title_style)
                    .text_color(fg)
                    .child(self.title),
            )
            .children(self.description.map(|d| {
                div()
                    .w_full()
                    .max_w_n(width::_380)
                    .min_w_0()
                    .text_center()
                    .type_style(desc_style)
                    .faint_fg(cx)
                    .child(d)
            }));

        vstack_full(gap)
            .items_center()
            .pxy(px_x, px_y)
            .text_color(fg)
            .children(lead)
            .child(words)
    }
}
