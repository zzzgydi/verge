// [INPUT]: 依赖 gpui-kit（gpui 的 div、Entity，component 的 TextareaState），primitives::dsl，primitives::skin 的 float 与 hairline_strong，components::input 的 area（裸的多行编辑器），components::button 的 Button（36×36 正圆 Icon / Muted 钮）/ OnClick，components::tip 的 tip（图标钮悬停出的名字），同级 send_key 的 SendKey 与 composer_voice 的 HoldVoiceState / HoldVoicePhase / hold_mic_button / hold_voice_panel / meter_dots，foundation::access 的 Access（高对比度描边），foundation::theme 的 ink，primitives::surface 的 Look、Surface，foundation::palette，foundation::tokens 的 chat、style、radius、role::shell（TABBAR_CONTROL 36 · TABBAR_PAD_X 6）、role::state::DISABLED、space，foundation::icons 的 Icon。
// [OUTPUT]: 提供 ComposerBar、ComposerTag、Dictation、FLOATING_INPUT_ROWS、DICTATION_DOTS。ComposerBar 支持 leading_tag（句首原子细胞标签，开头退格整块删除）、attachments、has_attachments、quote、disabled、dictation、voice、hold_voice（纯文字按住说话态：唯一全宽取消区、无转写钮、无语音回退）、tool，图标钮（on_plus / on_capture / on_mic / on_voice / on_hold_mic）及其余动作回调（on_stop_dictation / on_cancel_voice / on_hold_voice_cancel_zone / on_hold_voice_cancel / on_send / on_send_options / on_remove_leading_tag）。
// [POS]: chat/ 的对话输入栏，web ui/composer-bar.tsx 的同形：悬浮大圆角输入卡（radius::SURFACE 24px 超椭圆 + bg-card + 1px hairline-strong + shadow-float，聚焦零发光环保持克制描边）；顶槽可选横向可滚动待发附件胶囊条（px-12 pt-12，与输入区/底栏共处同一输入卡）与引用条；上区宽松文本区（px-16 pt-14 pb-8 text-base，有附件且无引用时收紧顶距为 pt-10）；底行 6px 同心边距（24 - 18 = 6px）：左 36×36 正圆幽灵「+」+ 36px 幽灵截图钮，右 tools + 听写/录音药丸 + 听写与发语音两枚 36px 幽灵钮/36×36 正圆主色发送钮。纯文字按住说话态（Lucy / 飘带快捷提问）激活时委托 composer_voice 以单全宽取消区 + 底行电平/提示接管输入卡，零转写钮且屏蔽语音录制钮。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use crate::foundation::tokens::role::state::DISABLED;
use gpui_kit::component::input::TextareaState;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::{
    button::{Button, ButtonVariant, OnClick},
    input::area,
    tip::tip,
};
use crate::foundation::{
    access::Access,
    icons::Icon,
    palette as c,
    theme::ink,
    tokens::{chat as C, radius, role::shell as S, space},
};
use crate::primitives::{
    dsl::*,
    skin::{float, hairline_strong},
    surface::{Look, Surface},
};

use super::composer_voice::{
    HoldMic, HoldVoicePhase, HoldVoiceState, OnHoldVoice, OnHoldVoiceZone, hold_mic_button,
    hold_voice_panel, meter_dots,
};
use super::send_key::SendKey;

/// 悬浮输入栏的行框
const FLOATING_LINE: f32 = style::BASE.line;
/// 悬浮输入栏文本区封顶：editMaxHeight 减去底行 36px 与底内距 6px
const FLOATING_TEXT_MAX: f32 = C::EDIT_MAX_HEIGHT - S::TABBAR_CONTROL - S::TABBAR_PAD_X;
/// 编辑器的（最少，最多）行数：1 行紧凑起步，至多填满 FLOATING_TEXT_MAX
pub const FLOATING_INPUT_ROWS: (usize, usize) = (1, (FLOATING_TEXT_MAX / FLOATING_LINE) as usize);
/// 药丸里的音量点数（听写与录语音同一副）
pub const DICTATION_DOTS: usize = 5;

/// 听写中或录语音中：走秒字样（m:ss，录音最后几秒宿主换成倒计时）与最近几帧的电平（0…1，旧在前）
#[derive(Clone, Debug, Default)]
pub struct Dictation {
    pub time: SharedString,
    pub levels: Vec<f32>,
}

/// 输入框句首的原子标签（官方细胞标签：图标 + 名字，光标在开头按 Backspace 整块删去）
pub struct ComposerTag {
    pub id: SharedString,
    pub name: SharedString,
    pub icon: Option<AnyElement>,
    pub ink: Option<Hsla>,
}

type OnRemoveTag = Rc<dyn Fn(&mut Window, &mut App)>;
/// 一枚图标钮：悬停出的名字，与点它做什么
type Named = (SharedString, OnClick);
type OnSendOptions = Rc<dyn Fn(&mut Window, &mut App)>;

/// 悬浮大圆角对话输入栏（radius::SURFACE · bg-card · hairline-strong · shadow-float）。
#[derive(IntoElement)]
pub struct ComposerBar {
    state: Entity<TextareaState>,
    id: ElementId,
    leading_tag: Option<ComposerTag>,
    on_remove_leading_tag: Option<OnRemoveTag>,
    attachments: Option<AnyElement>,
    has_attachments: bool,
    quote: Option<AnyElement>,
    disabled: bool,
    dictation: Option<Dictation>,
    voice: Option<Dictation>,
    hold_voice: Option<HoldVoiceState>,
    tools: Vec<AnyElement>,
    on_plus: Option<Named>,
    on_capture: Option<Named>,
    on_mic: Option<Named>,
    on_stop_dictation: Option<OnClick>,
    on_voice: Option<Named>,
    on_cancel_voice: Option<OnClick>,
    on_hold_mic: Option<HoldMic>,
    on_hold_voice_cancel_zone: Option<OnHoldVoiceZone>,
    on_hold_voice_cancel: Option<OnHoldVoice>,
    on_send: Option<OnClick>,
    on_send_options: Option<OnSendOptions>,
}

impl ComposerBar {
    /// 以宿主的多行编辑器状态与输入栏的身份造一条悬浮输入栏。
    pub fn new(id: impl Into<ElementId>, state: &Entity<TextareaState>) -> Self {
        Self {
            state: state.clone(),
            id: id.into(),
            leading_tag: None,
            on_remove_leading_tag: None,
            attachments: None,
            has_attachments: false,
            quote: None,
            disabled: false,
            dictation: None,
            voice: None,
            hold_voice: None,
            tools: Vec::new(),
            on_plus: None,
            on_capture: None,
            on_mic: None,
            on_stop_dictation: None,
            on_voice: None,
            on_cancel_voice: None,
            on_hold_mic: None,
            on_hold_voice_cancel_zone: None,
            on_hold_voice_cancel: None,
            on_send: None,
            on_send_options: None,
        }
    }
    /// 句首原子标签（官方细胞标签）：与文本区同框展示，光标在开头按 Backspace 整块移除
    pub fn leading_tag(mut self, tag: Option<ComposerTag>) -> Self {
        self.leading_tag = tag;
        self
    }
    /// 光标在起点按 Backspace 删去句首标签时的回调
    pub fn on_remove_leading_tag(
        mut self,
        f: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_remove_leading_tag = Some(Rc::new(f));
        self
    }
    /// 文本区最顶部的待发附件缩略图条（图片芯片、文件芯片）
    pub fn attachments(mut self, el: Option<AnyElement>) -> Self {
        self.attachments = el;
        self
    }
    /// 是否有待发附件：为真时即使没打字也点亮最右发送圆钮
    pub fn has_attachments(mut self, on: bool) -> Self {
        self.has_attachments = on;
        self
    }
    /// 文本区上方的引用条（回复、编辑）
    pub fn quote(mut self, el: Option<AnyElement>) -> Self {
        self.quote = el;
        self
    }
    /// 退了群：整条停手，长相不变
    pub fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }
    /// 听写中：显示「■ 计时 · 音量点」药丸，最右是发送
    pub fn dictation(mut self, d: Option<Dictation>) -> Self {
        self.dictation = d;
        self
    }
    /// 录语音中：显示「✕ ● 计时 · 音量点」药丸，最右是发送（没字也亮）
    pub fn voice(mut self, v: Option<Dictation>) -> Self {
        self.voice = v;
        self
    }
    /// 纯文字按住说话中（Lucy / 飘带快捷提问）：显示单全宽取消区与实时电平/松手提示，无转写按钮与语音回退。
    pub fn hold_voice(mut self, state: Option<HoldVoiceState>) -> Self {
        self.hold_voice = state;
        self
    }
    /// 纯文字按住说话麦克风钮：按住开听、松手交付转写正文，屏蔽语音录制钮。
    pub fn on_hold_mic(
        mut self,
        label: impl Into<SharedString>,
        on_press: impl Fn(&mut Window, &mut App) + 'static,
        on_release: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_hold_mic = Some((label.into(), Rc::new(on_press), Rc::new(on_release)));
        self
    }
    /// 指针进出全宽取消区时通知宿主切换取消态。
    pub fn on_hold_voice_cancel_zone(
        mut self,
        f: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_hold_voice_cancel_zone = Some(Rc::new(f));
        self
    }
    /// 在全宽取消区松手或点按取消区时放弃本次纯文字按住说话。
    pub fn on_hold_voice_cancel(
        mut self,
        f: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_hold_voice_cancel = Some(Rc::new(f));
        self
    }
    /// 底行右端、最右一格之前的宿主工具（如 Lucy 轻标或「消息 / 问 AI」选择器胶囊）
    pub fn tool(mut self, el: impl IntoElement) -> Self {
        self.tools.push(el.into_any_element());
        self
    }
    /// 「+」：名字与点它做什么
    pub fn on_plus(
        mut self,
        label: impl Into<SharedString>,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_plus = Some((label.into(), Rc::new(f)));
        self
    }
    /// 剪刀：截图
    pub fn on_capture(
        mut self,
        label: impl Into<SharedString>,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_capture = Some((label.into(), Rc::new(f)));
        self
    }
    /// 麦克风：开始听写
    pub fn on_mic(
        mut self,
        label: impl Into<SharedString>,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_mic = Some((label.into(), Rc::new(f)));
        self
    }
    /// 点听写药丸停止听写。
    pub fn on_stop_dictation(
        mut self,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_stop_dictation = Some(Rc::new(f));
        self
    }
    /// 声波：录一条语音，排在麦克风之后
    pub fn on_voice(
        mut self,
        label: impl Into<SharedString>,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_voice = Some((label.into(), Rc::new(f)));
        self
    }
    /// 点录音药丸的 ✕ 放弃这段录音。
    pub fn on_cancel_voice(
        mut self,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_cancel_voice = Some(Rc::new(f));
        self
    }
    /// 点发送圆钮。
    pub fn on_send(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_send = Some(Rc::new(f));
        self
    }
    /// 右键或按住发送圆钮：出发送选项。
    pub fn on_send_options(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_send_options = Some(Rc::new(f));
        self
    }
}

/// 元素态与钮的键：挂在输入栏的 id 下（NamedChild）
fn key(id: &ElementId, name: &'static str) -> ElementId {
    (id.clone(), name).into()
}

fn wire(b: Button, f: Option<OnClick>) -> Button {
    match f {
        Some(f) => b.on_click(move |e, w, cx| f(e, w, cx)),
        None => b,
    }
}

/// 底行一枚 36×36 幽灵图标钮：宿主给了才画，悬停出名字
fn ghost(id: ElementId, icon: Icon, named: Option<Named>, disabled: bool) -> Option<AnyElement> {
    named.map(|(label, f)| {
        let button = Button::new((id.clone(), "button"))
            .variant(ButtonVariant::Icon)
            .icon(icon)
            .disabled(disabled);
        div()
            .id(id)
            .fixed_box()
            .aria_label(label.clone())
            .tooltip(tip(label))
            .child(wire(button, Some(f)))
            .into_any_element()
    })
}

/// 药丸：浅胶囊（高 meterPill 36、前缘内距 meterPillPadL、右内距 12、件距 8、muted 底），前缘一组钮 · 走秒 · 五根竖条
fn meter_pill(lead: impl IntoElement, d: &Dictation, cx: &App) -> Surface<Div> {
    hstack(space::_8)
        .h_n(C::METER_PILL)
        .pl_n(C::METER_PILL_PAD_L)
        .pr_n(space::_12)
        .child(lead)
        .child(div().type_style(style::LABEL).muted_fg(cx).child(d.time.clone()))
        .child(meter_dots(&d.levels, cx))
        .capsule_look(Look::new().fill(ink(c::MUTED, cx)))
}

/// 听写药丸：icon 皮的方钮停止（■）在前
fn dictation_pill(
    id: ElementId,
    d: &Dictation,
    disabled: bool,
    on_stop: Option<OnClick>,
    cx: &App,
) -> Surface<Div> {
    let stop = wire(
        Button::new(id)
            .variant(ButtonVariant::Icon)
            .disabled(disabled),
        on_stop,
    )
    .icon_slot(
        div()
            .size(px(C::METER_STOP))
            .squircle_look(radius::XS, Look::new().fill(ink(c::FOREGROUND, cx))),
    );
    meter_pill(stop, d, cx)
}

/// 录音药丸：icon 皮的方钮放弃（✕）、一颗 destructive 色的录音点在前
fn voice_pill(
    id: ElementId,
    d: &Dictation,
    disabled: bool,
    on_cancel: Option<OnClick>,
    cx: &App,
) -> Surface<Div> {
    let cancel = wire(
        Button::new(id)
            .variant(ButtonVariant::Icon)
            .icon(Icon::Close)
            .disabled(disabled),
        on_cancel,
    );
    let dot = div()
        .size(px(C::METER_REC_DOT))
        .round_full()
        .bg_tone(c::DESTRUCTIVE, cx);
    meter_pill(hstack(space::_4).child(cancel).child(dot), d, cx)
}

/*
 *  悬浮大圆角输入卡（web ui/composer-bar.tsx 同形）：
 *  ╭── rounded-3xl (24px) · bg-card · 1px hairline-strong · shadow-float ──╮
 *  │ 待发附件缩略图条（可选，px-12 pt-12）                                 │
 *  │ 引用条（可选，px-16 pt-10）                                            │
 *  │ 紧凑多行文本区（px-16 pt-14 pb-8，text-base，min-h 1.5lh）             │
 *  │ (+) (✂) ……………………………… tools · [pill] · (🎙)(〰) / (↑)                 │  ← px-6 pb-6 同心几何 (24 - 18 = 6)
 *  ╰───────────────────────────────────────────────────────────────────────╯
 */
impl RenderOnce for ComposerBar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let empty = self.state.read(cx).value().trim().is_empty();
        let has_tag = self.leading_tag.is_some();
        let id = &self.id;
        let disabled = self.disabled;
        let access = Access::of(cx);
        let has_strip = self.attachments.is_some();
        let has_quote = self.quote.is_some();
        let attachments = self.attachments.map(|a| {
            div()
                .w_full()
                .min_w_0()
                .px_n(space::_12)
                .pt_n(space::_12)
                .child(a)
        });
        let quote = self.quote.map(|q| {
            row()
                .fixed_box()
                .h_n(C::REPLY_HEIGHT)
                .min_w_0()
                .px_n(space::_16)
                .pt_n(space::_10)
                .child(q)
        });

        if let Some(hv) = self.hold_voice {
            let armed = hv.phase == HoldVoicePhase::CancelArmed;
            let (border_w, border_col) = if armed {
                (if access.increase_contrast { 2. } else { 1. }, ink(c::DESTRUCTIVE, cx))
            } else if access.increase_contrast {
                (2., ink(c::BORDER_STRONG, cx))
            } else {
                (1., hairline_strong(cx))
            };
            let look = Look::new()
                .fill(ink(c::CARD, cx))
                .border(border_w, border_col)
                .shadows(float(cx));
            let on_release = self.on_hold_mic.map(|(_, _, release)| release);
            let panel = hold_voice_panel(
                id,
                &hv,
                disabled,
                self.on_hold_voice_cancel_zone,
                on_release,
                self.on_hold_voice_cancel,
                cx,
            );
            return col_full()
                .min_w_0()
                .fg(cx)
                .when(disabled, |d| d.opacity(DISABLED))
                .children(attachments)
                .children(quote)
                .child(panel)
                .squircle_look(radius::SURFACE, look);
        }

        let (dictating, voicing) = (self.dictation.is_some(), self.voice.is_some());
        let hold_mode = self.on_hold_mic.is_some();
        let active_pill = match (&self.voice, &self.dictation) {
            (Some(v), _) if !hold_mode => Some(
                voice_pill(
                    key(id, "voice-cancel"),
                    v,
                    disabled,
                    self.on_cancel_voice.clone(),
                    cx,
                )
                .into_any_element(),
            ),
            (None, Some(d)) => Some(
                dictation_pill(
                    key(id, "dictation-stop"),
                    d,
                    disabled,
                    self.on_stop_dictation.clone(),
                    cx,
                )
                .into_any_element(),
            ),
            _ => None,
        };

        let plus = ghost(key(id, "composer-plus"), Icon::Plus, self.on_plus, disabled);
        let capture = ghost(key(id, "composer-capture"), Icon::Scissors, self.on_capture, disabled);
        let hold_mic = self
            .on_hold_mic
            .map(|h| hold_mic_button(key(id, "composer-hold-mic"), h, disabled));
        let mic = (!hold_mode)
            .then(|| ghost(key(id, "composer-mic"), Icon::Mic, self.on_mic, disabled))
            .flatten();
        // 纯文字按住说话模式恒不渲染语音录制钮（零音频回退）
        let voice = (!hold_mode)
            .then(|| ghost(key(id, "composer-voice"), Icon::Voice, self.on_voice, disabled))
            .flatten();

        // 最右一段：有字、有句首标签、有待发附件、录音中或听写中是主色发送圆钮（纯文字按住说话态仍在左侧保留按住说话麦克风钮）；
        // 空且静息时是麦克风与声波两枚幽灵钮，给了哪枚画哪枚；两枚都没有是禁用的灰圆
        let right_action: AnyElement = if !empty || has_tag || self.has_attachments || voicing || dictating {
            let mut send = SendKey::new(key(id, "composer-send")).disabled(disabled);
            if let Some(f) = self.on_send.clone() {
                send = send.on_send(move |e, w, cx| f(e, w, cx));
            }
            if let Some(f) = self.on_send_options.clone() {
                send = send.on_options(move |w, cx| f(w, cx));
            }
            if let Some(hold_mic) = hold_mic {
                hstack(space::_4).child(hold_mic).child(send).into_any_element()
            } else {
                send.into_any_element()
            }
        } else if let Some(hold_mic) = hold_mic {
            hold_mic
        } else if mic.is_some() || voice.is_some() {
            hstack(space::_4).children(mic).children(voice).into_any_element()
        } else {
            Button::new(key(id, "composer-send"))
                .variant(ButtonVariant::Muted)
                .square()
                .round()
                .icon(Icon::ArrowUp)
                .disabled(true)
                .into_any_element()
        };

        let text_pt = if has_strip && !has_quote {
            space::_10
        } else {
            space::_14
        };
        let text: AnyElement = if let Some(tag) = self.leading_tag {
            let tag_fg = tag.ink.unwrap_or_else(|| ink(c::FOREGROUND, cx));
            let _tag_id = tag.id;
            let chip = hstack(space::_6)
                .id(key(id, "leading-tag"))
                .fixed_box()
                .h_n(space::_28)
                .px_n(space::_8)
                .type_style(style::BASE_MEDIUM)
                .text_color(tag_fg)
                .children(tag.icon)
                .child(tag.name)
                .capsule_look(Look::new().fill(ink(c::MUTED, cx)));
            let focus_state = self.state.clone();
            let bs_state = self.state.clone();
            let on_remove = self.on_remove_leading_tag.clone();
            div()
                .id(key(id, "leading-tag-body"))
                .flex()
                .w_full()
                .min_w_0()
                .min_h_n((FLOATING_LINE * 3.5).round())
                .max_h_n(FLOATING_TEXT_MAX)
                .overflow_hidden()
                .items_start()
                .gap_x_n(space::_8)
                .px_n(space::_16)
                .ptb(text_pt, space::_8)
                .cursor_text()
                .on_click(move |_, window, cx| {
                    focus_state.update(cx, |s, cx| s.focus(window, cx));
                })
                .capture_key_down(move |ev: &KeyDownEvent, window, cx| {
                    if disabled {
                        return;
                    }
                    let mods = &ev.keystroke.modifiers;
                    let plain_bs = ev.keystroke.key == "backspace"
                        && !mods.platform
                        && !mods.control
                        && !mods.alt
                        && !mods.shift;
                    if !plain_bs {
                        return;
                    }
                    let s = bs_state.read(cx);
                    if s.focus_handle(cx).is_focused(window)
                        && s.cursor() == 0
                        && let Some(ref f) = on_remove
                    {
                        cx.stop_propagation();
                        f(window, cx);
                    }
                })
                .child(chip)
                .child(
                    div()
                        .grow()
                        .pt_n(space::_2)
                        .child(area(&self.state, style::BASE, disabled)),
                )
                .into_any_element()
        } else {
            div()
                .w_full()
                .min_w_0()
                .min_h_n((FLOATING_LINE * 3.5).round())
                .max_h_n(FLOATING_TEXT_MAX)
                .overflow_hidden()
                .px_n(space::_16)
                .ptb(text_pt, space::_8)
                .child(area(&self.state, style::BASE, disabled))
                .into_any_element()
        };

        let left = hstack(space::_4)
            .min_w_0()
            .children(plus)
            .children(capture);
        let right = hstack(space::_6)
            .fixed_box()
            .children(self.tools)
            .children(active_pill)
            .child(right_action);
        let toolbar = hstack(space::_8)
            .fixed_box()
            .min_w_0()
            .justify_between()
            .px_n(S::TABBAR_PAD_X)
            .pb_n(S::TABBAR_PAD_X)
            .child(left)
            .child(right);

        // 克制设计系统范式：聚焦不叠加发光环，恒持 hairline-strong + shadow-float（高对比度增厚边框）
        let (border_w, border_col) = if access.increase_contrast {
            (2., ink(c::BORDER_STRONG, cx))
        } else {
            (1., hairline_strong(cx))
        };
        let look = Look::new()
            .fill(ink(c::CARD, cx))
            .border(border_w, border_col)
            .shadows(float(cx));

        col_full()
            .min_w_0()
            .fg(cx)
            .when(disabled, |d| d.opacity(DISABLED))
            .children(attachments)
            .children(quote)
            .child(text)
            .child(toolbar)
            .squircle_look(radius::SURFACE, look)
    }
}
