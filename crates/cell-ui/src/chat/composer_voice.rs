// [INPUT]: 依赖 std::rc::Rc，gpui-kit（div、canvas、MouseButton、MouseMoveEvent、MouseUpEvent、DispatchPhase、SharedString、ElementId、AnyElement、Window、App），components::button（Button、ButtonVariant），components::tip::tip，foundation::access::Access，foundation::icons::Icon，foundation::motion::spinner，foundation::palette，foundation::theme::{ink, ink_alpha}，foundation::tokens::{chat as C, icon, radius, space}，primitives::dsl，primitives::skin::hairline_strong，primitives::surface::Look，以及同级 composer 的 DICTATION_DOTS。
// [OUTPUT]: 提供 HoldVoicePhase、HoldVoiceLabels、HoldVoiceState，并对同级 composer 提供 OnHoldVoice、OnHoldVoiceZone、HoldMic、meter_dots、hold_mic_button 与 hold_voice_panel。
// [POS]: chat/composer 的纯文字按住说话子模块。承载 Lucy 与飘带快捷提问共用的单全宽取消区覆盖层、零转写钮布局、无音频回退麦克风按住钮与整窗指针松手/滑区追踪。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::*;

use crate::components::{
    button::{Button, ButtonVariant},
    tip::tip,
};
use crate::foundation::{
    access::Access,
    icons::Icon,
    motion,
    palette as c,
    theme::{ink, ink_alpha},
    tokens::{chat as C, icon, radius, space},
};
use crate::primitives::{dsl::*, skin::hairline_strong, surface::Look};

use super::composer::DICTATION_DOTS;

/// 纯文字按住说话态的当前阶段：仅保留单全宽取消区，不提供转写按钮与语音回退。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldVoicePhase {
    /// 正在按住说话：松手后仅交付转写正文
    Holding,
    /// 指针位于全宽取消区或上方：松手取消、不发送
    CancelArmed,
    /// 已有效松手：等待终稿转写，不接受重复松手
    Transcribing,
}

/// 纯文字按住说话态的本地化文案，由宿主经 CCi18N 传入。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoldVoiceLabels {
    pub hold_to_talk: SharedString,
    pub release_send: SharedString,
    pub release_cancel: SharedString,
    pub cancel: SharedString,
    pub transcribing: SharedString,
}

/// 纯文字按住说话态的渲染快照：阶段、走秒、电平与局部文案。
#[derive(Clone, Debug)]
pub struct HoldVoiceState {
    pub phase: HoldVoicePhase,
    pub time: SharedString,
    pub levels: Vec<f32>,
    pub labels: HoldVoiceLabels,
}

pub(super) type OnHoldVoice = Rc<dyn Fn(&mut Window, &mut App)>;
pub(super) type OnHoldVoiceZone = Rc<dyn Fn(bool, &mut Window, &mut App)>;
pub(super) type HoldMic = (SharedString, OnHoldVoice, OnHoldVoice);

fn key(id: &ElementId, name: &'static str) -> ElementId {
    (id.clone(), name).into()
}

/// 五根竖条音量电平（听写药丸、录音药丸与纯文字按住说话条共用）
pub(super) fn meter_dots(levels: &[f32], cx: &App) -> Div {
    let bar = ink_alpha(c::FOREGROUND, C::METER_BAR_ALPHA, cx);
    let mut dots = hstack(C::METER_DOT_GAP).h_n(C::METER_DOTS);
    for k in 0..DICTATION_DOTS {
        let level = levels
            .len()
            .checked_sub(DICTATION_DOTS - k)
            .and_then(|i| levels.get(i))
            .copied()
            .unwrap_or(0.)
            .clamp(0., 1.);
        dots = dots.child(
            div()
                .wh(C::METER_BAR, C::METER_BAR + level * C::METER_RISE)
                .round_full()
                .bg(bar),
        );
    }
    dots
}

/// 指针纵坐标落入全宽取消区或其上方即判定为取消区（与 iOS 上滑取消同向）
fn pointer_in_cancel_area(pointer_y: f32, cancel_bottom_y: f32) -> bool {
    pointer_y <= cancel_bottom_y
}

/// 纯文字按住说话麦克风钮：捕获左键按下开录，快松在当前帧即回 release；键盘激活走无障碍 click
pub(super) fn hold_mic_button(id: ElementId, hold: HoldMic, disabled: bool) -> AnyElement {
    let (label, on_press, on_release) = hold;
    let key_press = on_press.clone();
    let mut button = Button::new((id.clone(), "button"))
        .variant(ButtonVariant::Icon)
        .icon(Icon::Mic)
        .disabled(disabled);
    if !disabled {
        button = button.on_click(move |ev, window, cx| {
            if ev.is_keyboard() {
                key_press(window, cx);
            }
        });
    }
    let mut wrap = div()
        .id(id)
        .fixed_box()
        .aria_label(label.clone())
        .tooltip(tip(label))
        .child(button);
    if !disabled {
        let up_in = on_release.clone();
        let up_out = on_release;
        wrap = wrap
            .capture_any_mouse_down(move |ev, window, cx| {
                if ev.button == MouseButton::Left {
                    window.prevent_default();
                    cx.stop_propagation();
                    on_press(window, cx);
                }
            })
            .capture_any_mouse_up(move |ev, window, cx| {
                if ev.button == MouseButton::Left {
                    up_in(window, cx);
                }
            })
            .on_mouse_up_out(MouseButton::Left, move |_, window, cx| up_out(window, cx));
    }
    wrap.into_any_element()
}

/// 纯文字按住说话覆盖区：唯一全宽取消区（无转写钮）+ 底行实时电平与松手提示。
pub(super) fn hold_voice_panel(
    id: &ElementId,
    hv: &HoldVoiceState,
    disabled: bool,
    on_zone: Option<OnHoldVoiceZone>,
    on_release: Option<OnHoldVoice>,
    on_cancel: Option<OnHoldVoice>,
    cx: &App,
) -> AnyElement {
    let access = Access::of(cx);
    let armed = hv.phase == HoldVoicePhase::CancelArmed;
    let transcribing = hv.phase == HoldVoicePhase::Transcribing;

    let (cancel_fill, cancel_fg, cancel_border_w, cancel_border_col) = if armed {
        (
            ink(c::DESTRUCTIVE, cx),
            ink(c::DESTRUCTIVE_FOREGROUND, cx),
            if access.increase_contrast { 2. } else { 1. },
            if access.increase_contrast {
                ink(c::DESTRUCTIVE_FOREGROUND, cx)
            } else {
                ink(c::DESTRUCTIVE, cx)
            },
        )
    } else {
        (
            ink(c::MUTED, cx),
            ink(c::FOREGROUND, cx),
            if access.increase_contrast { 2. } else { 1. },
            if access.increase_contrast {
                ink(c::BORDER_STRONG, cx)
            } else {
                hairline_strong(cx)
            },
        )
    };
    let cancel_look = Look::new()
        .fill(cancel_fill)
        .border(cancel_border_w, cancel_border_col);
    let cancel_text = if armed {
        hv.labels.release_cancel.clone()
    } else {
        hv.labels.cancel.clone()
    };

    // 指针离开输入栏或上拖越界时仍由整窗捕获移动与左键松手，按全宽取消区底沿判区
    let tracker = (!disabled && !transcribing).then(|| {
        let on_zone = on_zone.clone();
        let on_cancel_up = on_cancel.clone();
        let on_release_up = on_release.clone();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let bottom = f32::from(bounds.bottom());
                if let Some(on_zone) = on_zone.clone() {
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                        if phase == DispatchPhase::Capture {
                            on_zone(
                                pointer_in_cancel_area(f32::from(ev.position.y), bottom),
                                window,
                                cx,
                            );
                        }
                    });
                }
                let on_cancel = on_cancel_up.clone();
                let on_release = on_release_up.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && ev.button == MouseButton::Left {
                        if pointer_in_cancel_area(f32::from(ev.position.y), bottom) {
                            if let Some(f) = &on_cancel {
                                f(window, cx);
                            }
                        } else if let Some(f) = &on_release {
                            f(window, cx);
                        }
                    }
                });
            },
        )
        .absolute()
        .size_full()
    });

    let mut cancel_bar = click_row(key(id, "hold-voice-cancel"), space::_8)
        .relative()
        .w_full()
        .min_w_0()
        .min_h_n(C::BAR_HEIGHT)
        .justify_center()
        .pxy(space::_12, space::_8)
        .aria_label(cancel_text.clone())
        .children(tracker)
        .child(Icon::Close.el(icon::MD, cancel_fg))
        .child(
            div()
                .min_w_0()
                .truncate()
                .type_style(style::BASE_MEDIUM)
                .text_color(cancel_fg)
                .child(cancel_text),
        );
    if !disabled
        && let Some(cancel) = on_cancel
    {
        cancel_bar = cancel_bar.on_click(move |_, window, cx| cancel(window, cx));
    }
    let cancel_wrap = div()
        .w_full()
        .min_w_0()
        .px_n(space::_12)
        .pt_n(space::_12)
        .child(cancel_bar.squircle_look(radius::XL, cancel_look));

    let (hint_text, hint_color) = match hv.phase {
        HoldVoicePhase::Holding => (hv.labels.release_send.clone(), ink(c::FOREGROUND, cx)),
        HoldVoicePhase::CancelArmed => {
            (hv.labels.release_cancel.clone(), ink(c::DESTRUCTIVE_TEXT, cx))
        }
        HoldVoicePhase::Transcribing => {
            (hv.labels.transcribing.clone(), ink(c::MUTED_FOREGROUND, cx))
        }
    };

    let status_left: AnyElement = if transcribing {
        hstack(space::_8)
            .fixed_box()
            .child(motion::spinner(
                key(id, "hold-voice-spinner"),
                icon::SM,
                ink(c::FOREGROUND, cx),
            ))
            .into_any_element()
    } else {
        let dot_tone = if armed { c::DESTRUCTIVE } else { c::NEON };
        hstack(space::_8)
            .fixed_box()
            .child(div().size(px(C::METER_REC_DOT)).round_full().bg_tone(dot_tone, cx))
            .child(
                div()
                    .type_style(style::LABEL.tabular())
                    .muted_fg(cx)
                    .child(hv.time.clone()),
            )
            .child(meter_dots(&hv.levels, cx))
            .into_any_element()
    };

    let status_row = row_between_gap(space::_8)
        .id(key(id, "hold-voice-status"))
        .min_w_0()
        .min_h_n(C::BAR_HEIGHT)
        .pxy(space::_16, space::_10)
        .aria_label(hint_text.clone())
        .child(status_left)
        .child(
            div()
                .min_w_0()
                .truncate()
                .type_style(style::LABEL_MEDIUM)
                .text_color(hint_color)
                .child(hint_text),
        );

    col_full()
        .min_w_0()
        .child(cancel_wrap)
        .child(status_row)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::pointer_in_cancel_area;

    #[test]
    fn full_width_cancel_zone_triggers_inside_or_above_strip_only() {
        assert!(pointer_in_cancel_area(100.0, 120.0));
        assert!(pointer_in_cancel_area(120.0, 120.0));
        assert!(pointer_in_cancel_area(0.0, 120.0));
        assert!(!pointer_in_cancel_area(120.5, 120.0));
        assert!(!pointer_in_cancel_area(168.0, 120.0));
    }
}
