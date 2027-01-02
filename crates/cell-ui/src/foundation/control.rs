// [INPUT]: 依赖 gpui-kit（gpui 的 Window 视口宽、FocusHandle、use_keyed_state 与 last_input_was_keyboard），foundation::tokens 的 role::control（三档外沿与宽屏断点）。
// [OUTPUT]: 提供 ControlSize；对 crate 提供 xl 与 key_focus。ControlSize 是 small、medium、large，height 是看得见的外沿。xl 判窗宽是否到了 role::control::WIDE_FROM。Button 与 Input 的档都是 ControlSize。key_focus 让一件可点的控件 Tab 可达、Enter 与空格即点按，并答出此刻画不画焦点环（Button、SidebarButton 同取，环的长相是 primitives::skin 的 focus_ring）。
// [POS]: foundation 层的控件几何唯一真相源，web ui/control.ts 的同形：Button、Input、TextField 同档同高；控件角取自令牌 radius::CONTROL，并排时外沿齐平；带盒外描边的控件自行向内收回边界。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::{
    App, Div, ElementId, FocusHandle, InteractiveElement, MouseButton, Stateful, Window,
};

use crate::foundation::tokens::role::control as K;

/// 三档外沿（web CONTROL_HEIGHT，role.big.control）：small · medium · large（窗宽到 wideFrom 起取 largeWide）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ControlSize {
    #[default]
    Small,
    Medium,
    Large,
}

impl ControlSize {
    /// 看得见的外沿高（large 随窗宽在 LARGE / LARGE_WIDE 两档）
    pub fn height(self, window: &Window) -> f32 {
        match self {
            ControlSize::Small => K::SMALL,
            ControlSize::Medium => K::MEDIUM,
            ControlSize::Large if xl(window) => K::LARGE_WIDE,
            ControlSize::Large => K::LARGE,
        }
    }
}

/// 窗宽到了 web 的 xl 断点（role::control::WIDE_FROM）
pub(crate) fn xl(window: &Window) -> bool {
    f32::from(window.viewport_size().width) >= K::WIDE_FROM
}

/// 键盘焦点（web :focus-visible 的同形）：进 Tab 序，Enter 与空格即点按；返回元素与此刻画不画焦点环。
pub(crate) fn key_focus(
    el: Stateful<Div>,
    key: ElementId,
    window: &mut Window,
    cx: &mut App,
) -> (Stateful<Div>, bool) {
    let handle: FocusHandle = window
        .use_keyed_state(key, cx, |_, cx| cx.focus_handle().tab_stop(true))
        .read(cx)
        .clone();
    let ring = handle.is_focused(window) && window.last_input_was_keyboard();
    (
        el.track_focus(&handle)
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default()),
        ring,
    )
}
