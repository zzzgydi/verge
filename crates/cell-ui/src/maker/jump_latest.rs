// [INPUT]: 依赖 std::rc::Rc，gpui-kit（div、ClickEvent、ElementId、SharedString、Window、App），components::button::OnClick，components::tip::tip，foundation::icons::Icon，foundation::motion::{self, transition}，foundation::palette（POPOVER · FOREGROUND · ACCENT · ACCENT_PRESSED），foundation::theme::ink，foundation::tokens::{self, role::line as L, role::maker as MK}，primitives::{dsl, skin::{hairline_strong, popover}, surface::Look}。
// [OUTPUT]: 提供 JumpToLatest（28×28 圆形浮钮，Icon::ArrowDown + popover 影 + 淡入淡出，浮于渐进模糊底栏之上，点按回到底部最新）。
// [POS]: maker/ 的回底浮动圆钮原语，照 CellCode agent/view.rs::latest 1:1 移植。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::*;

use crate::components::button::OnClick;
use crate::components::tip::tip;
use crate::foundation::{
    icons::Icon,
    motion::{self, transition},
    palette as c,
    theme::ink,
    tokens::{self, role::line as L, role::maker as MK},
};
use crate::primitives::{dsl::*, skin, surface::Look};

/// 28×28 圆形「回到最新」浮钮（悬于底栏渐进模糊之上，离开尾部时淡入）
#[derive(IntoElement)]
pub struct JumpToLatest {
    id: ElementId,
    visible: bool,
    tooltip_label: Option<SharedString>,
    on_click: Option<OnClick>,
}

impl JumpToLatest {
    pub fn new(id: impl Into<ElementId>, visible: bool) -> Self {
        Self {
            id: id.into(),
            visible,
            tooltip_label: None,
            on_click: None,
        }
    }

    pub fn tooltip_label(mut self, label: impl Into<SharedString>) -> Self {
        self.tooltip_label = Some(label.into());
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for JumpToLatest {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (opacity, _) = motion::reveal(
            ElementId::from((self.id.clone(), "jump-latest-fade")),
            self.visible,
            transition::TIP,
            window,
            cx,
        );
        if opacity <= 0.01 {
            return div().into_any_element();
        }
        let on_click = self.on_click;
        let mut btn = div()
            .id(self.id)
            .occlude()
            .centered()
            .wh(MK::JUMP_LATEST, MK::JUMP_LATEST)
            .opacity(opacity)
            .cursor_pointer()
            .child(Icon::ArrowDown.el(tokens::icon::SM, ink(c::FOREGROUND, cx)));
        if let Some(lbl) = self.tooltip_label {
            btn = btn.tooltip(tip(lbl));
        }
        if let Some(f) = on_click {
            btn = btn.on_click(move |ev, window, cx| f(ev, window, cx));
        }
        btn.capsule_look(
            Look::new()
                .fill(ink(c::POPOVER, cx))
                .border(L::HAIRLINE, skin::hairline_strong(cx))
                .shadows(skin::popover(cx))
                .hover(ink(c::ACCENT, cx))
                .press(ink(c::ACCENT_PRESSED, cx)),
        )
        .into_any_element()
    }
}
