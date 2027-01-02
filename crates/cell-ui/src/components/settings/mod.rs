// [INPUT]: 依赖子模块 page（SettingsPage · SettingsPageHeader · SettingsSection · SettingsTone）、card（SettingsCard · SettingsRow · SettingsDivider）、metrics（SettingsMetricStack · SettingsMetricCard · SettingsMetricSegment）与 radio（SettingsRadioGroup · SettingsRadioOption · SettingsRadioVariant），以及 gpui-kit、foundation::{control::key_focus, palette, theme::ink_alpha, tokens::space} 与 primitives::{dsl::*, skin, surface::Look}。
// [OUTPUT]: 聚合转出 Figma 5-Frame 编辑式设置页全部公开原语，并向子模块提供去空文本、右侧操作槽、交互压暗与键盘焦点环四个内部助手。
// [POS]: components/settings 的模块入口与共享助手枢纽，统一导出设置页全部公开原语。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

mod card;
mod metrics;
mod page;
mod radio;

pub use card::{SettingsCard, SettingsDivider, SettingsRow};
pub use metrics::{SettingsMetricCard, SettingsMetricSegment, SettingsMetricStack};
pub use page::{SettingsPage, SettingsPageHeader, SettingsSection, SettingsTone};
pub use radio::{SettingsRadioGroup, SettingsRadioOption, SettingsRadioVariant};

use gpui_kit::*;

use crate::foundation::{control::key_focus, palette as c, theme::ink_alpha, tokens::space};
use crate::primitives::{dsl::*, skin, surface::Look};

pub(super) fn non_empty(text: Option<SharedString>) -> Option<SharedString> {
    text.filter(|s| !s.is_empty())
}

pub(super) fn actions_slot(actions: Vec<AnyElement>) -> Option<Div> {
    (!actions.is_empty()).then(|| hstack(space::_8).fixed_box().children(actions))
}

pub(super) fn subtle_press_look(cx: &App) -> Look {
    Look::new()
        .hover(ink_alpha(c::FOREGROUND, 0.05, cx))
        .press(ink_alpha(c::FOREGROUND, 0.10, cx))
}

pub(super) fn apply_focus_ring(
    el: Stateful<Div>,
    id: ElementId,
    look: &mut Look,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let (focused, has_ring) = key_focus(el, ElementId::from((id, "focus")), window, cx);
    if has_ring {
        look.shadows.insert(0, skin::focus_ring(cx));
    }
    focused
}
