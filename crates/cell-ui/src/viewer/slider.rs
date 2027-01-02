// [INPUT]: 依赖 gpui-kit 的 base::Slider 一族与 SliderState（无皮的行为）；依赖 primitives::dsl；依赖 foundation 的 palette 的 MEDIA_* 色、theme::ink、foundation::tokens 的 chat、media_viewer；依赖 chrome.rs 的 tip_chip。
// [OUTPUT]: 提供 SliderLook 与 ViewerSlider。SliderLook 有 glass、volume、bubble、panel 四色版。
// [POS]: viewer 的三层轨。交互交 gpui-kit 的无皮 slider，皮与几何全取令牌。悬停位置只在变了时 notify：没有签可跟时只记进出。查看器的进度与音量、行内播放器 chat/voice 的进度、媒体编辑器的调节滑杆都用它。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::base::slider::SliderState;
use gpui_kit::base::{Slider, SliderIndicator, SliderThumb, SliderTrack};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::foundation::{
    palette as c,
    theme::ink,
    tokens::{chat as C, media_viewer as V},
};
use crate::primitives::dsl::*;

use super::chrome::tip_chip;

/// 一枚在 x 处水平居中的浮件（零宽的锚 + 居中，溢出两侧），离下方 bottom
fn float_at(x: DefiniteLength, bottom: f32, child: impl IntoElement) -> Div {
    div()
        .absolute()
        .left(x)
        .bottom(px(bottom))
        .w_n(0.)
        .flex()
        .justify_center()
        .child(child)
}

/// 一种长相的轨：行高、轨粗（静止 / 悬停）、圆点（静止 / 悬停 / 拖动）与三层色（未播 · 已缓冲 · 已播）
#[derive(Clone, Copy)]
pub struct SliderLook {
    row: f32,
    track: f32,
    track_hover: f32,
    thumb: [f32; 3],
    unplayed: Hsla,
    buffered: Option<Hsla>,
    played: Hsla,
}

impl SliderLook {
    /// 查看器的进度条：3 → 5 的轨、0 → 12 → 14 的圆点、独立的缓冲段
    pub fn glass(cx: &App) -> Self {
        Self {
            row: V::SCRUB_ROW,
            track: V::TRACK,
            track_hover: V::TRACK_HOVER,
            thumb: [0., V::THUMB, V::THUMB_DRAG],
            unplayed: ink(c::MEDIA_TRACK, cx),
            buffered: Some(ink(c::MEDIA_TRACK_BUFFERED, cx)),
            played: ink(c::INVERSE, cx),
        }
    }
    /// 音量条：轨不变粗、圆点常显
    pub fn volume(cx: &App) -> Self {
        Self {
            row: V::BAR_BUTTON,
            track: V::TRACK,
            track_hover: V::TRACK,
            thumb: [V::THUMB, V::THUMB, V::THUMB_DRAG],
            unplayed: ink(c::MEDIA_TRACK, cx),
            buffered: None,
            played: ink(c::INVERSE, cx),
        }
    }
    /// 气泡色版（行内播放器）：未播 = 正文色 × inlineTrackWash，已播 = 正文色，圆点只在悬停 / 拖动时出现，不画缓冲段
    pub fn bubble(text: Hsla) -> Self {
        let mut unplayed = text;
        unplayed.a *= C::INLINE_TRACK_WASH;
        Self {
            row: C::INLINE_SCRUB_ROW,
            track: C::INLINE_TRACK,
            track_hover: C::INLINE_TRACK,
            thumb: [0., C::INLINE_THUMB, C::INLINE_THUMB],
            unplayed,
            buffered: None,
            played: text,
        }
    }
    /// 面板里的调节滑杆：轨不变粗、圆点常显，色随明暗
    pub fn panel(cx: &App) -> Self {
        Self {
            row: V::SCRUB_ROW,
            track: V::TRACK,
            track_hover: V::TRACK,
            thumb: [V::THUMB, V::THUMB, V::THUMB_DRAG],
            unplayed: ink(c::HAIRLINE_STRONG, cx),
            buffered: None,
            played: ink(c::FOREGROUND, cx),
        }
    }
}

type TipText = Rc<dyn Fn(f32) -> SharedString>;

/// 三层轨 + 圆点 + 悬停时间签：交互交 gpui-base（按下即跳、拖动、松手 Release），皮与几何全取令牌。
/// content 给了就换掉画轨（语音的波形整片可拖），圆点与签不变。
#[derive(IntoElement)]
pub struct ViewerSlider {
    id: ElementId,
    state: Entity<SliderState>,
    look: SliderLook,
    buffered: f32,
    dragging: bool,
    disabled: bool,
    tip: Option<TipText>,
    content: Option<AnyElement>,
}

impl ViewerSlider {
    /// 以 id、宿主的 slider 状态与长相造一条轨。
    pub fn new(id: impl Into<ElementId>, state: &Entity<SliderState>, look: SliderLook) -> Self {
        Self {
            id: id.into(),
            state: state.clone(),
            look,
            buffered: 0.,
            dragging: false,
            disabled: false,
            tip: None,
            content: None,
        }
    }
    /// 已缓冲到哪（0–1）
    pub fn buffered(mut self, b: f32) -> Self {
        self.buffered = b;
        self
    }
    /// 宿主正在拖（圆点长到拖动档，签跟着圆点）
    pub fn dragging(mut self, d: bool) -> Self {
        self.dragging = d;
        self
    }
    /// 禁用：不接拖动、不出签。
    pub fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }
    /// 行高另给（语音的波形整片可拖：行高 = 波形高）
    pub fn row(mut self, h: f32) -> Self {
        self.look.row = h;
        self
    }
    /// 悬停 / 拖动时轨上方的时间签：给比例出字
    pub fn tip(mut self, f: impl Fn(f32) -> SharedString + 'static) -> Self {
        self.tip = Some(Rc::new(f));
        self
    }
    /// 换掉画轨的内容（语音的波形），圆点与签不变。
    pub fn content(mut self, el: impl IntoElement) -> Self {
        self.content = Some(el.into_any_element());
        self
    }
}

impl RenderOnce for ViewerSlider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            state,
            look,
            buffered,
            dragging,
            disabled,
            tip,
            content,
        } = self;
        let value = state.read(cx).percentage().end;
        let hover = window.use_keyed_state((id.clone(), "hover"), cx, |_, _| None::<f32>);
        let hovered = !disabled && hover.read(cx).is_some();
        let track = if hovered || dragging {
            look.track_hover
        } else {
            look.track
        };
        let thumb = if dragging {
            look.thumb[2]
        } else if hovered {
            look.thumb[1]
        } else {
            look.thumb[0]
        };
        let row_h = look.row;
        let painted = content.is_none();
        let bar = match content {
            Some(el) => div()
                .absolute()
                .inset_0()
                .child(SliderIndicator::new(&state).size_full().child(el)),
            // SliderIndicator 记录整条映射区间，已缓冲与已播都是它的子层。
            None => div()
                .absolute()
                .left_0()
                .right_0()
                .top(px((row_h - track) / 2.))
                .h_n(track)
                .round_full()
                .bg(look.unplayed)
                .child(
                    SliderIndicator::new(&state)
                        .absolute()
                        .left_0()
                        .size_full()
                        .when_some(look.buffered.filter(|_| buffered > value), |d, color| {
                            d.child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .h_full()
                                    .w(relative(buffered.clamp(0., 1.)))
                                    .round_full()
                                    .bg(color),
                            )
                        })
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .h_full()
                                .w(relative(value))
                                .round_full()
                                .bg(look.played),
                        ),
                ),
        };
        // 波形自己就是进度，不另画圆点。
        let knob = painted.then(|| {
            center()
                .absolute()
                .left(relative(value))
                .top_0()
                .wh(0., row_h)
                .child(
                    SliderThumb::new(&state)
                        .disabled(disabled)
                        .sq(thumb)
                        .round_full()
                        .bg(look.played),
                )
        });
        let at = if dragging {
            Some(value)
        } else {
            *hover.read(cx)
        };
        // 签跟着指针才需要逐像素的位置；没有签时悬停只分进出
        let follows = tip.is_some();
        let tip_el = tip.zip(at).filter(|_| !disabled).map(|(f, at)| {
            float_at(
                relative(at),
                row_h / 2. + track / 2. + V::TIP_GAP,
                tip_chip(f(at), cx),
            )
        });
        let (h_move, h_out) = (hover.clone(), hover);
        let measure = state.clone();
        div()
            .id(id)
            .relative()
            .w_full()
            .h_n(row_h)
            .on_mouse_move(move |e: &MouseMoveEvent, _, cx| {
                let b = measure.read(cx).bounds();
                if b.size.width > px(0.) {
                    let at = if follows {
                        ((e.position.x - b.left()) / b.size.width).clamp(0., 1.)
                    } else {
                        0.
                    };
                    h_move.update(cx, |h, cx| {
                        if *h != Some(at) {
                            *h = Some(at);
                            cx.notify();
                        }
                    });
                }
            })
            .on_hover(move |on, _, cx| {
                if !*on {
                    h_out.update(cx, |h, cx| {
                        if h.take().is_some() {
                            cx.notify();
                        }
                    });
                }
            })
            .child(
                Slider::new(&state)
                    .horizontal()
                    .disabled(disabled)
                    .size_full()
                    .child(
                        SliderTrack::new(&state)
                            .disabled(disabled)
                            .relative()
                            .size_full()
                            .occlude()
                            .child(bar)
                            .children(knob),
                    ),
            )
            .children(tip_el)
    }
}
