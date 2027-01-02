// [INPUT]: 依赖 gpui-kit（div、AnyElement、SharedString、IntoElement、ParentElement、Styled），components::button::{Button, ButtonVariant, OnClick}，foundation::icons::Icon，foundation::motion（MotionExt · shimmer · shine），foundation::palette（FOREGROUND · MUTED_FOREGROUND · FAINT_FOREGROUND · GLYPH · EXCITE），foundation::theme::{ink, ink_alpha}，foundation::tokens::{self, role::maker as MK}，primitives::dsl。
// [OUTPUT]: 提供 WelcomeHero（112pt 品牌标 + 26pt 标题 + 副标题 + .rise 原地拔起，连接中自动切 shimmer/shine 扫光，慢握手支持重启/关闭回调）与 CraftingPlaceholder（右侧预览未就绪时的居中打造占位屏）。
// [POS]: maker/ 的欢迎与打造占位原语，照 CellCode agent/chrome.rs 的 welcome_hero 1:1 移植。纯数据与回调，文案全由调用方传本地化字符串。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::button::{Button, ButtonVariant, OnClick};
use crate::foundation::{
    icons::Icon,
    motion::{self, MotionExt},
    palette as c,
    theme::{ink, ink_alpha},
    tokens::{self, role::maker as MK},
};
use crate::primitives::dsl::*;

/// Maker 主对话列空态欢迎区（112pt 品牌标 + 26pt 标题 + 副标题 + .rise 原地拔起；连接中启用 shimmer/shine）
#[derive(IntoElement)]
pub struct WelcomeHero {
    id: ElementId,
    title: SharedString,
    subtitle: Option<SharedString>,
    mark: Icon,
    connecting: bool,
    slow_hint: Option<SharedString>,
    restart_label: Option<SharedString>,
    close_label: Option<SharedString>,
    on_restart: Option<OnClick>,
    on_close: Option<OnClick>,
}

impl WelcomeHero {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            subtitle: None,
            mark: Icon::BrandMark,
            connecting: false,
            slow_hint: None,
            restart_label: None,
            close_label: None,
            on_restart: None,
            on_close: None,
        }
    }

    /// 副标题说明（如引导首句）
    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    /// 替换顶部 112pt 品牌标字形（默认 Icon::BrandMark）
    pub fn mark(mut self, mark: Icon) -> Self {
        self.mark = mark;
        self
    }

    /// 正在连接/握手：品牌标启用 motion::shimmer，标题启用 motion::shine
    pub fn connecting(mut self, connecting: bool) -> Self {
        self.connecting = connecting;
        self
    }

    /// 握手过慢时的提示文案
    pub fn slow_hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.slow_hint = Some(hint.into());
        self
    }

    /// 慢握手时的主操作按钮（如「重新连接」）
    pub fn on_restart(
        mut self,
        label: impl Into<SharedString>,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.restart_label = Some(label.into());
        self.on_restart = Some(Rc::new(f));
        self
    }

    /// 慢握手时的次操作按钮（如「关闭」）
    pub fn on_close(
        mut self,
        label: impl Into<SharedString>,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.close_label = Some(label.into());
        self.on_close = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for WelcomeHero {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let mark_base = ink_alpha(c::GLYPH, 0.72, cx);
        let mark_lit = ink(c::EXCITE, cx);
        let mark_el = if self.connecting {
            motion::shimmer(
                self.mark.el(MK::HERO_MARK, mark_base),
                mark_base,
                mark_lit,
                ElementId::from((self.id.clone(), "hero-mark-shimmer")),
                cx,
            )
        } else {
            self.mark.el(MK::HERO_MARK, mark_base).into_any_element()
        };

        let title_base = ink(c::FOREGROUND, cx);
        let title_lit = ink(c::EXCITE, cx);
        let title_el = if self.connecting {
            motion::shine(
                self.title,
                title_base,
                title_lit,
                ElementId::from((self.id.clone(), "hero-title-shine")),
                cx,
            )
        } else {
            div().text_color(title_base).child(self.title).into_any_element()
        };

        let actions = (self.on_restart.is_some() || self.on_close.is_some()).then(|| {
            let mut bar = center().gap_n(tokens::space::_8).pt_n(tokens::space::_4);
            if let (Some(text), Some(f)) = (self.restart_label, self.on_restart) {
                bar = bar.child(
                    Button::new(ElementId::from((self.id.clone(), "hero-restart")))
                        .variant(ButtonVariant::Primary)
                        .label(text)
                        .on_click(move |ev, window, cx| f(ev, window, cx)),
                );
            }
            if let (Some(text), Some(f)) = (self.close_label, self.on_close) {
                bar = bar.child(
                    Button::new(ElementId::from((self.id.clone(), "hero-close")))
                        .variant(ButtonVariant::Secondary)
                        .label(text)
                        .on_click(move |ev, window, cx| f(ev, window, cx)),
                );
            }
            bar
        });

        center_col()
            .w_full()
            .flex_1()
            .pxy(tokens::space::_24, tokens::space::_32)
            .gap_n(tokens::space::_12)
            .child(mark_el)
            .child(
                div()
                    .type_style(style::HEAD)
                    .text_center()
                    .child(title_el),
            )
            .when_some(self.subtitle, |d, sub| {
                d.child(
                    div()
                        .max_w_n(tokens::width::_420)
                        .type_style(style::BODY)
                        .muted_fg(cx)
                        .text_center()
                        .child(sub),
                )
            })
            .when_some(self.slow_hint, |d, hint| {
                d.child(
                    div()
                        .max_w_n(tokens::width::_420)
                        .type_style(style::NOTE)
                        .faint_fg(cx)
                        .text_center()
                        .child(hint),
                )
            })
            .children(actions)
            .rise(ElementId::from((self.id, "welcome-rise")))
    }
}

/// 应用预览未就绪时的右栏打造占位屏（图标 shimmer + 文案 shine）
#[derive(IntoElement)]
pub struct CraftingPlaceholder {
    id: ElementId,
    title: SharedString,
    detail: Option<SharedString>,
    busy: bool,
}

impl CraftingPlaceholder {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            detail: None,
            busy: true,
        }
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }
}

impl RenderOnce for CraftingPlaceholder {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let base = ink(c::MUTED_FOREGROUND, cx);
        let lit = ink(c::EXCITE, cx);
        let glyph = if self.busy {
            motion::shimmer(
                Icon::Apps.el(tokens::logo_size::HERO, base),
                base,
                lit,
                ElementId::from((self.id.clone(), "craft-shimmer")),
                cx,
            )
        } else {
            Icon::Apps.el(tokens::logo_size::HERO, base).into_any_element()
        };
        let title_el = if self.busy {
            motion::shine(
                self.title,
                ink(c::FOREGROUND, cx),
                lit,
                ElementId::from((self.id.clone(), "craft-shine")),
                cx,
            )
        } else {
            div().fg(cx).child(self.title).into_any_element()
        };
        center_col()
            .size_full()
            .gap_n(tokens::space::_12)
            .px_n(tokens::space::_24)
            .child(glyph)
            .child(div().type_style(style::TITLE).child(title_el))
            .when_some(self.detail, |d, det| {
                d.child(
                    div()
                        .max_w_n(tokens::width::_360)
                        .type_style(style::NOTE)
                        .faint_fg(cx)
                        .text_center()
                        .child(det),
                )
            })
            .rise(ElementId::from((self.id, "craft-rise")))
    }
}
