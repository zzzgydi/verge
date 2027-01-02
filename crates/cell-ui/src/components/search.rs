// [INPUT]: 依赖 gpui-kit（gpui 的 div、Entity，component 的 InputState），components::input 的 editor（裸编辑器），primitives::skin 的 hairline_strong（发丝框），foundation::tokens 的 role::control（SMALL 36）与 role::field（清空钮 CLEAR 20 · CLEAR_ICON 12），components::button 的 OnClick，foundation::theme 的 ink，primitives::surface 的 Look、Rounding、SurfaceExt，foundation::palette 与 foundation::tokens 的 home、style、icon、space，foundation::icons 的 Icon，foundation::weight 的字重。
// [OUTPUT]: 提供 SearchField、SearchRecents。SearchField 是极简发丝搜索胶囊（Figma 3034:2006）：h=36 Rounding::capsule()、border hairline_strong、透明底、聚焦不变框色且零阴影；有字时尾部 20px 圆形幽灵清空钮，支持可选 hint 与 on_clear。SearchRecents 是「最近搜索」节。
// [POS]: components 层的搜索件，web ui/search-field.tsx 的同形：高 role.control.small 36、左 10 右 8、件距 8、Rounding::capsule()、透明底 + 1px hairline-strong 发丝框；前置 16px（icon::MD）单色放大镜落在左半圆圆心，尾部 20px 圆形幽灵清空钮与右半圆同心（悬停铺 accent），聚焦严格保持克制不变描边色、零外发光与阴影。编辑器取 components::input 的裸编辑器，态归宿主。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::{button::OnClick, input::editor};
use crate::foundation::{
    icons::Icon,
    palette as c,
    theme::ink,
    tokens::{
        self, home as H, icon as I,
        role::{control as K, field as F},
    },
};
use crate::primitives::{dsl::*, skin::hairline_strong, surface::Look};

/// 极简发丝搜索胶囊（对齐 Figma 3034:2006）：h=36 全胶囊、透明底 + 1px hairline-strong 边，
/// 聚焦保持克制绝不变框色、零阴影；左 16px 放大镜，有字时右出 20px 圆形幽灵清空钮
#[derive(IntoElement)]
pub struct SearchField {
    state: Entity<InputState>,
    hint: Option<SharedString>,
    on_clear: Option<OnClick>,
}

impl SearchField {
    /// 以宿主的编辑器状态造一条搜索胶囊。
    pub fn new(state: &Entity<InputState>) -> Self {
        Self {
            state: state.clone(),
            hint: None,
            on_clear: None,
        }
    }

    /// 右端的快捷键提示：查询空且没聚焦时才露，SM faint
    pub fn hint(mut self, keys: impl Into<SharedString>) -> Self {
        self.hint = Some(keys.into());
        self
    }

    /// 点清空钮时的附加回调（SearchField 已先清空 InputState）
    pub fn on_clear(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_clear = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for SearchField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = self.state.clone();
        let has_text = !state.read(cx).value().is_empty();
        let focused = state.read(cx).focus_handle(cx).is_focused(window);
        // 克制聚焦：透明底 + 1px hairline_strong，聚焦保持原框色、零阴影
        let look = Look::new().border(1., hairline_strong(cx));
        let hint = self
            .hint
            .filter(|_| !has_text && !focused)
            .map(|keys| div().fixed_box().type_style(style::LABEL).faint_fg(cx).child(keys));
        let on_clear = self.on_clear;
        grow_row(tokens::space::_8)
            .h_n(K::SMALL)
            .pl_n(tokens::space::_10)
            .pr_n(tokens::space::_8)
            .fg(cx)
            .child(Icon::Search.el(I::MD, ink(c::MUTED_FOREGROUND, cx)))
            .child(
                row()
                    .grow()
                    .h_full()
                    .child(editor(&self.state, style::BASE, false)),
            )
            .children(hint)
            .when(has_text, |d| {
                d.child(
                    click_center_sq("search-clear", F::CLEAR)
                        .child(Icon::Close.el(F::CLEAR_ICON, ink(c::MUTED_FOREGROUND, cx)))
                        .on_click(move |ev, window, cx| {
                            cx.stop_propagation();
                            state.update(cx, |s, cx| s.set_value("", window, cx));
                            if let Some(f) = &on_clear {
                                f(ev, window, cx);
                            }
                        })
                        .capsule_look(Look::new().hover(ink(c::ACCENT, cx))),
                )
            })
            .capsule_look(look)
    }
}

type OnWord = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

/// 「最近搜索」节：节头左字右「清空」，下面一词一行（时钟字形 + 词），点词即填回；没有记录整节不出
#[derive(IntoElement)]
pub struct SearchRecents {
    title: SharedString,
    clear_label: SharedString,
    words: Vec<SharedString>,
    on_pick: Option<OnWord>,
    on_clear: Option<OnClick>,
}

impl SearchRecents {
    /// 以节头、清空字样与词表造一节。
    pub fn new(
        title: impl Into<SharedString>,
        clear_label: impl Into<SharedString>,
        words: Vec<SharedString>,
    ) -> Self {
        Self {
            title: title.into(),
            clear_label: clear_label.into(),
            words,
            on_pick: None,
            on_clear: None,
        }
    }
    /// 点一个词。
    pub fn on_pick(mut self, f: impl Fn(&SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_pick = Some(Rc::new(f));
        self
    }
    /// 点清空。
    pub fn on_clear(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_clear = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for SearchRecents {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.words.is_empty() {
            return div();
        }
        let wash = ink(c::HOVER, cx);
        let muted = ink(c::MUTED_FOREGROUND, cx);
        let head = row()
            .fixed_box()
            .h_n(H::SEARCH_RECENT_TITLE)
            .justify_between()
            .px_n(H::EDGE_INSET)
            .type_style(style::BASE)
            .child(div().type_style(style::BASE_MEDIUM).text_color(muted).child(self.title))
            .child(
                div()
                    .id("recents-clear")
                    .cursor_pointer()
                    .tone_fg(c::PRIMARY, cx)
                    .hover(|s| s.opacity(0.8))
                    .child(self.clear_label)
                    .when_some(self.on_clear, |d, f| {
                        d.on_click(move |e, w, cx| f(e, w, cx))
                    }),
            );
        let mut list = col().child(head);
        for (i, w) in self.words.into_iter().enumerate() {
            let pick = self.on_pick.clone();
            list = list.child(
                click_row(("recent", i), H::SEARCH_RECENT_ICON_GAP)
                    .fixed_box()
                    .h_n(H::SEARCH_RECENT_ROW)
                    .w_full()
                    .px_n(H::EDGE_INSET)
                    .hover(move |s| s.bg(wash))
                    .child(Icon::Clock.el(H::SEARCH_RECENT_ICON, muted))
                    .child(div().grow().truncate().type_style(style::BASE).fg(cx).child(w.clone()))
                    .when_some(pick, move |d, f| {
                        d.on_click(move |_, win, cx| f(&w, win, cx))
                    }),
            );
        }
        list
    }
}
