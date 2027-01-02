// [INPUT]: 依赖 gpui-kit（gpui 的 div、Styled、ParentElement、FluentBuilder），effects::frosted 的 GlassSpec、dress_with 与 look（52×52 正圆液态玻璃球），foundation 的 Icon、motion::control、palette（foreground、muted-foreground、faint-foreground）、theme（ink、ink_alpha）、tokens（style::CAPTION、space、role::line::HAIRLINE、role::profile::CARD_ACTION_ICON、role::state::DISABLED），primitives::skin::over 与 primitives::surface::Rounding，components::button::OnClick。
// [OUTPUT]: 提供 GlassTile、GlassTileRow 与 glass_tile_row。GlassTile 为 52×52 正圆液态玻璃操作球（居中 22px 单色图标）+ 下方居中 text-xs 细体标签（与可选次行计数）；GlassTileRow / glass_tile_row 为居中换行的 24px 间距操作排。
// [POS]: components 层的资料页大号圆形液态玻璃动作钮原语，web ui/glass-tile.tsx 的桌面同形（对齐 Telegram 桌面端圆形液态玻璃操作钮范式）。个人主页、他人主页与群资料页名字区之下的居中操作排统一经此渲染。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::button::OnClick;
use crate::effects::frosted::{self, GlassSpec};
use crate::foundation::{
    icons::Icon,
    motion, palette as c,
    theme::{ink, ink_alpha},
    tokens::{
        role::{line, profile as P, state::DISABLED},
        space,
    },
};
use crate::primitives::{dsl::*, skin::over, surface::Rounding};

/// 圆形液态玻璃按钮直径（对齐 Web size-52）
const ORB_SIZE: f32 = 52.0;
/// 底部短标签最大宽度（对齐 Web max-w-76）
const LABEL_MAX_WIDTH: f32 = 76.0;

/// 52×52 正圆液态玻璃动作按钮 + 下方居中短标签（及可选次行计数）；禁用不透明度 state.disabled、不接点按
#[derive(IntoElement)]
pub struct GlassTile {
    id: ElementId,
    icon: Icon,
    title: SharedString,
    subtitle: Option<SharedString>,
    selected: bool,
    disabled: bool,
    on_click: Option<OnClick>,
}

impl GlassTile {
    /// 以 id、字形与标题造一枚圆形液态玻璃动作按钮。
    pub fn new(id: impl Into<ElementId>, icon: Icon, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            icon,
            title: title.into(),
            subtitle: None,
            selected: false,
            disabled: false,
            on_click: None,
        }
    }

    /// 替换居中图标字形（22px）
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = icon;
        self
    }

    /// 替换底部居中短标签
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = title.into();
        self
    }

    /// 标题下方的可选次行灰字（经验值、计数，等宽数字）
    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    /// 选中或开启态：玻璃球提亮并叠加细环强调
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// 禁用：整块不透明度 role::state::DISABLED、不接点按。
    pub fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }

    /// 点按。
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for GlassTile {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let live = !self.disabled;
        let k = motion::control(
            ElementId::from((self.id.clone(), "glass-tile")),
            self.selected,
            window,
            cx,
        );

        let mut spec = GlassSpec::button();
        spec.bend = 14.0;
        spec.bevel = 8.0;
        spec = spec
            .interactive(live)
            .active(self.selected)
            .id((self.id.clone(), "orb"));

        let mut orb_look = frosted::look(cx);
        if self.selected {
            orb_look = orb_look.border(line::HAIRLINE, ink_alpha(c::FOREGROUND, 0.15, cx));
        }

        // 先穿液态玻璃再挂 22px 居中图标，确保字形始终绘于玻璃层之上
        let orb = frosted::dress_with(div(), Rounding::capsule(), orb_look, spec, cx)
            .centered()
            .sq(ORB_SIZE)
            .child(self.icon.el(P::CARD_ACTION_ICON, ink(c::FOREGROUND, cx)));

        let label_lit = if live {
            k.hover.max(k.on).clamp(0., 1.)
        } else {
            0.
        };
        let label_color = over(
            ink(c::MUTED_FOREGROUND, cx),
            ink_alpha(c::FOREGROUND, label_lit, cx),
        );

        let body = vstack(space::_6)
            .id(self.id)
            .fixed_box()
            .items_center()
            .map(|d| {
                if live {
                    d.cursor_pointer()
                } else {
                    d.cursor_not_allowed().opacity(DISABLED)
                }
            })
            .child(orb)
            .child(
                div()
                    .max_w_n(LABEL_MAX_WIDTH)
                    .truncate()
                    .text_center()
                    .type_style(style::CAPTION)
                    .text_color(label_color)
                    .child(self.title),
            )
            .when_some(self.subtitle, |d, sub| {
                d.child(
                    div()
                        .max_w_n(LABEL_MAX_WIDTH)
                        .truncate()
                        .text_center()
                        .type_style(style::CAPTION.tabular())
                        .faint_fg(cx)
                        .child(sub),
                )
            })
            .when_some(self.on_click.filter(|_| live), |d, f| {
                d.on_click(move |e, w, cx| f(e, w, cx))
            });

        if live {
            k.track(body).into_any_element()
        } else {
            body.into_any_element()
        }
    }
}

/// 居中排列的一排圆形液态玻璃动作按钮（间距 24px，自动换行，与 Web GlassTileRow 同形）
#[derive(IntoElement)]
pub struct GlassTileRow {
    base: Div,
}

impl GlassTileRow {
    pub fn new() -> Self {
        Self {
            base: glass_tile_row(),
        }
    }
}

impl Default for GlassTileRow {
    fn default() -> Self {
        Self::new()
    }
}

impl Styled for GlassTileRow {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl ParentElement for GlassTileRow {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.base.extend(elements);
    }
}

impl RenderOnce for GlassTileRow {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.base
    }
}

/// 居中排列的一排圆形液态玻璃动作按钮（间距 24px，对齐 Web GlassTileRow）
pub fn glass_tile_row() -> Div {
    div()
        .flex()
        .flex_wrap()
        .w_full()
        .items_start()
        .justify_center()
        .gap_n(space::_24)
}
