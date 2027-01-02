// [INPUT]: 依赖 gpui-kit（gpui 的 canvas、paint_quad、with_content_mask，gpui-base 的 SliderState），primitives::dsl，bubble.rs 的 MessageBubble、bubble_accent、skin（同侧皮的 ink 与 top）、BUBBLE_LINE，viewer 的 ViewerSlider 气泡色版，foundation::motion 的 spinner（加载圈），components::tip 的 tip，foundation::tokens 的 chat（chatVoice 段）与 bubble，foundation::palette 的 destructive，foundation::icons 的填充播放、暂停，foundation::rules 的 duration_clock、rate_text、voice_bars 与 voice_width（宿主内核的规则）。
// [OUTPUT]: 提供 VoiceBubble（含 lit 落点高亮）、AudioBubble（含 lit 落点高亮）、InlinePlayback、InlineLabels。VoiceBubble 是语音：播停钮、上波形下时间。AudioBubble 是音频文件：播停钮、文件名、「总长、大小」或活动态进度。两者恒坐气泡皮，几何随 side、皮随 dress（缺省同 side，群聊我方左楔穿蜂蜜皮）。InlinePlayback 是一条的活动态。InlineLabels 是宿主按语言排好的字样。
// [POS]: chat/的行内播放器，web chat/voice-bubble.tsx + audio-bubble.tsx + inline-player.tsx的同形：坐在气泡皮上。颜色取那一侧的正文色与强调色，日夜随皮走。这里只画长相与转交点击——唯一的 Player、解析地址、倍速记忆与拖动的 SliderState 都归宿主。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use crate::foundation::rules::{
    ClockRounding, VoiceBar, duration_clock, rate_text, voice_bars, voice_width,
};

use crate::foundation::tokens::role::state::DISABLED;
use gpui_kit::base::slider::SliderState;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::bubble::{MessageBubble, bubble_accent, skin};
use crate::components::button::OnClick;
use crate::components::tip::tip;
use crate::foundation::{Tone, icons::Icon, motion, palette as c, theme::ink, tokens};
use crate::geometry::bubble::{BubbleForm, BubbleSide};
use crate::primitives::dsl::*;
use crate::viewer::{SliderLook, ViewerSlider};
use tokens::{bubble as B, chat as C};

/// 一条行内播放的活动态（在播或暂停在中途）；没有它即静止态
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InlinePlayback {
    pub playing: bool,
    /// 点了还没出声（解析地址、首帧前）：播停钮换成转圈
    pub loading: bool,
    pub position: f32,
    pub duration: f32,
    pub rate: f32,
    /// 宿主正在拖（圆点长到拖动档）
    pub scrubbing: bool,
}

/// 行内播放器的文案（原语不带字面量）
#[derive(Clone, Debug)]
pub struct InlineLabels {
    pub play: SharedString,
    pub pause: SharedString,
    pub speed: SharedString,
}

/// 两种气泡共用的活动态与回调
struct Inline {
    playback: Option<InlinePlayback>,
    scrub: Option<Entity<SliderState>>,
    labels: InlineLabels,
    on_toggle: Option<OnClick>,
    on_rate: Option<OnClick>,
}

impl Inline {
    fn new(labels: InlineLabels) -> Self {
        Self {
            playback: None,
            scrub: None,
            labels,
            on_toggle: None,
            on_rate: None,
        }
    }
}

/// 时长字样：总长四舍五入、至少 0:01；走秒向下取整
fn voice_label(seconds: f32, elapsed: bool) -> String {
    let rounding = if elapsed {
        ClockRounding::Floor
    } else {
        ClockRounding::AtLeastOne
    };
    duration_clock((f64::from(seconds) * 1000.) as i64, rounding)
}

/// 「0:07 / 0:23」：已播走秒、总长四舍五入
fn inline_clock(position: f32, duration: f32) -> String {
    format!(
        "{} / {}",
        voice_label(position, true),
        voice_label(duration, false)
    )
}

/// 正文色：同侧气泡皮的 ink
fn side_text(side: BubbleSide) -> Tone {
    skin(side).ink
}

/// 播停钮字形：钮底是同侧 ink，字形取同侧皮的 top，两种明暗都对得开
fn control_fg(side: BubbleSide) -> Tone {
    skin(side).top
}

/// 播停圆钮：直径 inlinePlay，底是这一侧的强调色（同侧 ink），字形取同侧皮的 top（与查看器同一副填充字形）；加载中换同色转圈；还没发出去时淡一档、不可点
fn play_button(id: SharedString, side: BubbleSide, inline: &Inline, cx: &App) -> Stateful<Div> {
    let playing = inline.playback.is_some_and(|p| p.playing || p.loading);
    let loading = inline.playback.is_some_and(|p| p.loading);
    let fg = ink(control_fg(side), cx);
    let glyph: AnyElement = if loading {
        motion::spinner(
            SharedString::from(format!("{id}-spin")),
            C::INLINE_GLYPH,
            fg,
        )
    } else {
        (if playing {
            Icon::PauseFill
        } else {
            Icon::PlayFill
        })
        .el(C::INLINE_GLYPH, fg)
        .into_any_element()
    };
    let tip_text = if playing {
        inline.labels.pause.clone()
    } else {
        inline.labels.play.clone()
    };
    center_sq(C::INLINE_PLAY)
        .id(id)
        .round_full()
        .bg(bubble_accent(side, cx))
        .child(glyph)
        .tooltip(tip(tip_text))
        .map(|d| match inline.on_toggle.clone() {
            Some(f) => d.cursor_pointer().on_click(move |e, w, cx| {
                cx.stop_propagation();
                f(e, w, cx)
            }),
            None => d.opacity(DISABLED),
        })
}

/// 倍速签的身形：高 speedChipHeight 的胶囊。字重不另写，承窗口根的界面正文字重（随界面字选择）
fn chip_shape(rate: f32) -> Div {
    row()
        .fixed_box()
        .h_n(C::SPEED_CHIP_HEIGHT)
        .px_n(C::SPEED_CHIP_PAD_H)
        .round_full()
        .child(rate_text(rate))
}

/// 倍速签：底 = 正文色 × speedChipWash，正文色；点按在 voiceRates 里循环
fn speed_chip(id: SharedString, text: Hsla, rate: f32, inline: &Inline) -> Stateful<Div> {
    let mut wash = text;
    wash.a *= C::SPEED_CHIP_WASH;
    chip_shape(rate)
        .id(id)
        .bg(wash)
        .text_color(text)
        .tooltip(tip(inline.labels.speed.clone()))
        .when_some(inline.on_rate.clone(), |d, f| {
            d.cursor_pointer().on_click(move |e, w, cx| {
                cx.stop_propagation();
                f(e, w, cx)
            })
        })
}

/// 波形：未播的柱先满画（未听过满亮、听过 × 0.35），已播那一截在裁切里再画一遍正文色——跨分界的那根柱按比例切开着色
fn wave(samples: Rc<[u8]>, progress: f32, played: Hsla, unread: bool) -> impl IntoElement {
    let mut rest = played;
    if !unread {
        rest.a *= HEARD;
    }
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let bar = VoiceBar {
                width: C::VOICE_WAVE_BAR,
                height: C::VOICE_WAVE_HEIGHT,
                trim: C::VOICE_WAVE_TRIM,
            };
            let step = bar.width + C::VOICE_WAVE_GAP;
            let room: f32 = bounds.size.width.into();
            let heights = voice_bars(&samples, ((room + C::VOICE_WAVE_GAP) / step) as u32, bar);
            let quads = |color: Hsla| {
                heights.iter().enumerate().map(move |(i, &height)| {
                    let at = point(px(i as f32 * step), px((bar.height - height) / 2.));
                    gpui_kit::fill(
                        Bounds {
                            origin: bounds.origin + at,
                            size: size(px(bar.width), px(height)),
                        },
                        color,
                    )
                    .corner_radii(px(bar.width / 2.))
                })
            };
            for quad in quads(rest) {
                window.paint_quad(quad);
            }
            let cut = bounds.size.width * progress.clamp(0., 1.);
            if cut > px(0.) {
                let mask = ContentMask {
                    bounds: Bounds {
                        origin: bounds.origin,
                        size: size(cut, bounds.size.height),
                    },
                };
                window.with_content_mask(Some(mask), |window| {
                    for quad in quads(played) {
                        window.paint_quad(quad);
                    }
                });
            }
        },
    )
    .w_full()
    .h_n(C::VOICE_WAVE_HEIGHT)
}

/// 听过的语音，未播那段的不透明度（web 同值）
const HEARD: f32 = 0.35;

/// 活动态里可拖的一段：气泡色版的 ViewerSlider，吞掉 click（拖完松手不冒泡成整只气泡的播停）
fn scrubber(
    id: SharedString,
    state: &Entity<SliderState>,
    text: Hsla,
    playback: InlinePlayback,
    row_h: f32,
    content: Option<AnyElement>,
) -> Stateful<Div> {
    let mut slider = ViewerSlider::new(id.clone(), state, SliderLook::bubble(text))
        .row(row_h)
        .dragging(playback.scrubbing);
    if let Some(el) = content {
        slider = slider.content(el);
    }
    div()
        .id(SharedString::from(format!("{id}-guard")))
        .grow()
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(slider)
}

fn time_text(text: impl Into<SharedString>, color: Hsla) -> Div {
    let mut dim = color;
    dim.a *= C::TIME_OPACITY;
    div()
        .fixed_box()
        .whitespace_nowrap()
        .text_color(dim)
        .child(text.into())
}

/// 只撑宽、不占高也不画：静止与活动两种下行都摆在这里，列宽取大的一行，播停之间气泡与波形都不变宽
fn lower_room(duration: f32, time: Option<SharedString>, text: Hsla) -> Div {
    col()
        .h_0()
        .items_start()
        .overflow_hidden()
        .invisible()
        .type_style(style::LABEL.tabular())
        .child(
            hstack(C::TIME_GAP)
                .child(time_text(inline_clock(duration, duration), text))
                .child(col().children(C::VOICE_RATES.map(chip_shape))),
        )
        .child(
            hstack(C::TIME_GAP)
                .child(time_text(voice_label(duration, false), text))
                .when_some(time, |d, t| {
                    d.child(time_text(t, text).pl_n(C::TIME_GAP))
                }),
        )
}

/// 语音消息：左播停钮，右列上波形下时间；静止写总长、组尾时刻在下行右端，活动态写「已播 / 总长」并跟倍速签，时刻让位；
/// 整只气泡可点（播停），活动态点在波形上是定位；未读红点在气泡外侧
#[derive(IntoElement)]
pub struct VoiceBubble {
    id: SharedString,
    side: BubbleSide,
    dress: Option<BubbleSide>,
    form: BubbleForm,
    duration: f32,
    samples: Rc<[u8]>,
    unread: bool,
    time: Option<SharedString>,
    sending: bool,
    lit: bool,
    inline: Inline,
}

impl VoiceBubble {
    /// 以 id、左右、尾巴与字样造一枚语音气泡。
    pub fn new(
        id: impl Into<SharedString>,
        side: BubbleSide,
        form: BubbleForm,
        labels: InlineLabels,
    ) -> Self {
        Self {
            id: id.into(),
            side,
            dress: None,
            form,
            duration: 0.,
            samples: Rc::from([]),
            unread: false,
            time: None,
            sending: false,
            lit: false,
            inline: Inline::new(labels),
        }
    }
    /// 皮肤侧：与几何 side 解耦（群聊 side=Incoming、我方 dress=Outgoing）
    pub fn dress(mut self, d: BubbleSide) -> Self {
        self.dress = Some(d);
        self
    }
    /// 总时长（秒）
    pub fn duration(mut self, s: f32) -> Self {
        self.duration = s;
        self
    }
    /// 波形样本（0…31）；没有就画一排圆点
    pub fn samples(mut self, s: impl Into<Rc<[u8]>>) -> Self {
        self.samples = s.into();
        self
    }
    /// 未听过：时长旁挂一枚红点。
    pub fn unread(mut self, u: bool) -> Self {
        self.unread = u;
        self
    }
    /// 贴末行的时刻。
    pub fn time(mut self, t: Option<SharedString>) -> Self {
        self.time = t;
        self
    }
    /// 发送中：气泡带发送中的动效。
    pub fn sending(mut self, s: bool) -> Self {
        self.sending = s;
        self
    }
    /// 跳回某一条的落点：转发给内层气泡叠一层提及底色
    pub fn lit(mut self, yes: bool) -> Self {
        self.lit = yes;
        self
    }
    /// 活动态与它的拖动态（只有活动的那一条可拖）
    pub fn playback(
        mut self,
        p: Option<InlinePlayback>,
        scrub: Option<Entity<SliderState>>,
    ) -> Self {
        self.inline.playback = p;
        self.inline.scrub = scrub;
        self
    }
    /// 点播停钮。
    pub fn on_toggle(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.inline.on_toggle = Some(Rc::new(f));
        self
    }
    /// 点倍速签。
    pub fn on_rate(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.inline.on_rate = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for VoiceBubble {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            side,
            dress,
            form,
            duration,
            samples,
            unread,
            time,
            sending,
            lit,
            inline,
        } = self;
        let dressed = dress.unwrap_or(side);
        let text = ink(side_text(dressed), cx);
        let active = inline.playback;
        let total = active.map_or(duration, |p| {
            if p.duration > 0. {
                p.duration
            } else {
                duration
            }
        });
        let progress = active.map_or(0., |p| if total > 0. { p.position / total } else { 0. });
        // 波形段多宽由时长定，至少放得下下行的任何一种写法
        let narrowest =
            voice_width(duration, C::VOICE_MIN_WIDTH, C::VOICE_MAX_WIDTH) - B::PADDING_H * 2.;
        let room = lower_room(duration, time.clone(), text);
        let waveform = wave(samples, progress, text, unread);
        let upper: AnyElement = match (active, inline.scrub.as_ref()) {
            (Some(p), Some(state)) => scrubber(
                format!("{id}-scrub").into(),
                state,
                text,
                p,
                C::VOICE_WAVE_HEIGHT,
                Some(waveform.into_any_element()),
            )
            .into_any_element(),
            _ => waveform.into_any_element(),
        };
        // 高恒为倍速签的高：签来去，波形不上下挪
        let lower = hstack(C::TIME_GAP)
            .min_h_n(C::SPEED_CHIP_HEIGHT)
            .type_style(style::LABEL.tabular())
            .child(time_text(
                match active {
                    Some(p) => inline_clock(p.position, total),
                    None => voice_label(duration, false),
                },
                text,
            ))
            .when_some(active, |d, p| {
                d.child(speed_chip(
                    format!("{id}-rate").into(),
                    text,
                    p.rate,
                    &inline,
                ))
            })
            .when_some(time.filter(|_| active.is_none()), |d, t| {
                d.child(time_text(t, text).ml_auto().pl_n(C::TIME_GAP))
            });
        let body = hstack(C::INLINE_GAP)
            .child(play_button(format!("{id}-play").into(), dressed, &inline, cx))
            .child(
                col()
                    .min_w_n(narrowest)
                    .child(upper)
                    .child(lower)
                    .child(room),
            );
        let dot = unread.then(|| {
            div()
                .sq(C::VOICE_DOT)
                .round_full()
                .bg_tone(c::DESTRUCTIVE, cx)
        });
        let bubble = MessageBubble::new(SharedString::from(format!("{id}-bubble")), side, form)
            .dress(dressed)
            .sending(sending)
            .lit(lit)
            .content(body);
        hstack(C::VOICE_DOT_GAP)
            .id(id)
            .when(side == BubbleSide::Outgoing, |d| d.flex_row_reverse())
            .child(bubble)
            .children(dot)
            .when_some(inline.on_toggle, |d, f| {
                d.cursor_pointer().on_click(move |e, w, cx| f(e, w, cx))
            })
    }
}

/// 音频文件：左播停钮，右列上文件名（14 号中等、一行省略），下行静止「总长 · 大小」、活动态换成进度 · 「已播 / 总长」· 倍速签；宽在 audioMinWidth 与 audioMaxWidth 之间随内容
#[derive(IntoElement)]
pub struct AudioBubble {
    id: SharedString,
    side: BubbleSide,
    dress: Option<BubbleSide>,
    form: BubbleForm,
    name: SharedString,
    size: SharedString,
    duration: f32,
    time: Option<SharedString>,
    sending: bool,
    lit: bool,
    inline: Inline,
}

impl AudioBubble {
    /// 以 id、左右、尾巴与字样造一枚音频文件气泡。
    pub fn new(
        id: impl Into<SharedString>,
        side: BubbleSide,
        form: BubbleForm,
        labels: InlineLabels,
    ) -> Self {
        Self {
            id: id.into(),
            side,
            dress: None,
            form,
            name: SharedString::default(),
            size: SharedString::default(),
            duration: 0.,
            time: None,
            sending: false,
            lit: false,
            inline: Inline::new(labels),
        }
    }
    /// 皮肤侧：与几何 side 解耦（群聊 side=Incoming、我方 dress=Outgoing）
    pub fn dress(mut self, d: BubbleSide) -> Self {
        self.dress = Some(d);
        self
    }
    /// 文件名。
    pub fn name(mut self, n: impl Into<SharedString>) -> Self {
        self.name = n.into();
        self
    }
    /// 大小字样（已本地化，如「4.2 MB」）
    pub fn size(mut self, s: impl Into<SharedString>) -> Self {
        self.size = s.into();
        self
    }
    /// 总长，秒。
    pub fn duration(mut self, s: f32) -> Self {
        self.duration = s;
        self
    }
    /// 贴末行的时刻。
    pub fn time(mut self, t: Option<SharedString>) -> Self {
        self.time = t;
        self
    }
    /// 发送中：气泡带发送中的动效。
    pub fn sending(mut self, s: bool) -> Self {
        self.sending = s;
        self
    }
    /// 跳回某一条的落点：转发给内层气泡叠一层提及底色
    pub fn lit(mut self, yes: bool) -> Self {
        self.lit = yes;
        self
    }
    /// 此刻的播放态与进度条状态；不在播放即 None。
    pub fn playback(
        mut self,
        p: Option<InlinePlayback>,
        scrub: Option<Entity<SliderState>>,
    ) -> Self {
        self.inline.playback = p;
        self.inline.scrub = scrub;
        self
    }
    /// 点播停钮。
    pub fn on_toggle(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.inline.on_toggle = Some(Rc::new(f));
        self
    }
    /// 点倍速签。
    pub fn on_rate(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.inline.on_rate = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for AudioBubble {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            side,
            dress,
            form,
            name,
            size,
            duration,
            time,
            sending,
            lit,
            inline,
        } = self;
        let dressed = dress.unwrap_or(side);
        let text = ink(side_text(dressed), cx);
        let active = inline.playback;
        let total = active.map_or(duration, |p| {
            if p.duration > 0. {
                p.duration
            } else {
                duration
            }
        });
        let meta = if duration > 0. {
            format!("{} · {size}", voice_label(duration, false))
        } else {
            size.to_string()
        };
        let lower = hstack(C::TIME_GAP)
            .min_h_n(C::INLINE_SCRUB_ROW)
            .type_style(style::LABEL.tabular())
            .map(|d| match (active, inline.scrub.as_ref()) {
                (Some(p), Some(state)) => d
                    .child(scrubber(
                        format!("{id}-scrub").into(),
                        state,
                        text,
                        p,
                        C::INLINE_SCRUB_ROW,
                        None,
                    ))
                    .child(time_text(inline_clock(p.position, total), text))
                    .child(speed_chip(
                        format!("{id}-rate").into(),
                        text,
                        p.rate,
                        &inline,
                    )),
                _ => d.child(time_text(meta, text).grow().truncate()),
            })
            .when_some(time, |d, t| d.child(time_text(t, text)));
        let inner = B::PADDING_H * 2.;
        let body = hstack(C::INLINE_GAP)
            .min_w_n(C::AUDIO_MIN_WIDTH - inner)
            .max_w_n(C::AUDIO_MAX_WIDTH - inner)
            .child(play_button(format!("{id}-play").into(), dressed, &inline, cx))
            .child(
                grow_col()
                    .child(
                        div()
                            .truncate()
                            .type_style(style::CHAT)
                            .child(name),
                    )
                    .child(lower),
            );
        MessageBubble::new(id, side, form)
            .dress(dressed)
            .sending(sending)
            .lit(lit)
            .content(body)
            .into_any_element()
    }
}
