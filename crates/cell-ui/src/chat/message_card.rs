// [INPUT]: 依赖 gpui-kit（gpui 的 div、AnyElement、ClickEvent、FluentBuilder），components::button 的 Button、ButtonVariant 与 OnClick，foundation 的 icons、palette、theme::ink 与 tokens（bubble、chat、icon、radius、space、width），primitives 的 dsl、skin（inset_ring、well）与 surface。
// [OUTPUT]: 提供 MessageCard、CardLead、CardLine、CardPoll、CardChoice 与 Sticker；对 chat 提供 card_look（卡、文件卡与任务卡同一张皮）。
// [POS]: chat/ 里气泡之外的内容卡，iOS CCCardGrid 一族的桌面同形：位置、名片、细胞、合并转发与投票共用一副内格。
//        自上而下是头（槽 · 标题 · 副行）、几句话或投票的各格、页脚与时刻、一颗白键。能投时每格是一颗白键，揭晓后每格是票数与占比。
//        字都由宿主给（已本地化）。选中、票数与能不能投由宿主按内核规则填，这里只画。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::button::{Button, ButtonVariant, OnClick};
use crate::foundation::{
    icons::Icon,
    palette as c,
    theme::ink,
    tokens::{bubble as B, chat as C, icon as I, radius, space, width},
};
use crate::primitives::{
    dsl::*,
    skin,
    surface::{Look, Rounding, SurfaceExt},
};

/// 合并转发的卡上至多摆几句
const DIGEST_LINES: usize = 4;
/// 占比条的高
const SHARE_BAR: f32 = space::_6;
/// 贴纸不垫气泡，字号就是它的个头
const STICKER: f32 = space::_64;

/// 对侧气泡同一张皮：上下线性底、亮线 lit 与外沿暗线 edge
pub(super) fn card_look(cx: &App) -> Look {
    Look::new()
        .fill(linear_gradient(
            180.,
            linear_color_stop(ink(c::BUBBLE_INCOMING_TOP, cx), 0.),
            linear_color_stop(ink(c::BUBBLE_INCOMING_BOTTOM, cx), 1.),
        ))
        .border(B::SKIN_EDGE, ink(c::BUBBLE_INCOMING_EDGE, cx))
        .shadows([skin::inset_ring(
            B::SKIN_LIT,
            ink(c::BUBBLE_INCOMING_LIT, cx),
        )])
}

/// 标题前的方槽：凹槽里一枚字形，或宿主给的一张脸
pub enum CardLead {
    Glyph(Icon),
    Face(AnyElement),
}

/// 合并转发里的一句：谁（名字没到为 None）与说了什么
#[derive(Clone, Debug)]
pub struct CardLine {
    pub author: Option<SharedString>,
    pub text: SharedString,
}

/// 投票的一格。correct 只在揭晓的测验里为真，on_pick 只在能投时给
pub struct CardChoice {
    label: SharedString,
    count: u32,
    picked: bool,
    correct: bool,
    on_pick: Option<OnClick>,
}

impl CardChoice {
    pub fn new(label: impl Into<SharedString>, count: u32) -> Self {
        Self {
            label: label.into(),
            count,
            picked: false,
            correct: false,
            on_pick: None,
        }
    }
    /// 能投时是选了还没投出，揭晓后是我投的
    pub fn picked(mut self, yes: bool) -> Self {
        self.picked = yes;
        self
    }
    pub fn correct(mut self, yes: bool) -> Self {
        self.correct = yes;
        self
    }
    pub fn on_pick(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_pick = Some(Rc::new(f));
        self
    }
}

/// 一次投票：open 时各格是白键，否则是结果；voters 是占比的分母
pub struct CardPoll {
    pub choices: Vec<CardChoice>,
    pub open: bool,
    pub multiple: bool,
    pub quiz: bool,
    pub voters: u32,
}

/// 内容卡：头 · 几句话或投票 · 页脚 · 白键
#[derive(IntoElement)]
pub struct MessageCard {
    id: SharedString,
    title: SharedString,
    lead: Option<CardLead>,
    detail: Option<SharedString>,
    lines: Vec<CardLine>,
    poll: Option<CardPoll>,
    note: Option<SharedString>,
    time: Option<SharedString>,
    action: Option<(SharedString, Option<OnClick>)>,
    on_open: Option<OnClick>,
}

impl MessageCard {
    pub fn new(id: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            lead: None,
            detail: None,
            lines: Vec::new(),
            poll: None,
            note: None,
            time: None,
            action: None,
            on_open: None,
        }
    }
    pub fn lead(mut self, lead: CardLead) -> Self {
        self.lead = Some(lead);
        self
    }
    /// 标题下的一行说明，至多两行
    pub fn detail(mut self, text: impl Into<SharedString>) -> Self {
        self.detail = Some(text.into()).filter(|t: &SharedString| !t.is_empty());
        self
    }
    pub fn lines(mut self, lines: Vec<CardLine>) -> Self {
        self.lines = lines;
        self
    }
    pub fn poll(mut self, poll: CardPoll) -> Self {
        self.poll = Some(poll);
        self
    }
    /// 页脚左侧的一句（总条数、参与人数）
    pub fn note(mut self, text: impl Into<SharedString>) -> Self {
        self.note = Some(text.into());
        self
    }
    /// 组尾时刻：卡内右下
    pub fn time(mut self, t: Option<SharedString>) -> Self {
        self.time = t;
        self
    }
    /// 底下的白键。只说「可以点」时由整张卡应答
    pub fn action(mut self, label: impl Into<SharedString>) -> Self {
        self.action = Some((label.into(), None));
        self
    }
    /// 底下的白键，点中只归它自己
    pub fn on_action(
        mut self,
        label: impl Into<SharedString>,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some((label.into(), Some(Rc::new(f))));
        self
    }
    /// 整张卡可点
    pub fn on_open(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(Rc::new(f));
        self
    }
}

/// 能投的一格：左边一只空凹槽，单选是圆，多选是方；选了还没投出的凹槽里一枚勾
fn ballot(id: SharedString, choice: CardChoice, multiple: bool, cx: &App) -> AnyElement {
    let mark = center_sq(I::MD)
        .when(choice.picked, |d| {
            d.child(Icon::Check.el(I::XS, ink(c::FOREGROUND, cx)))
        })
        .surface(
            if multiple {
                Rounding::squircle(radius::SM)
            } else {
                Rounding::capsule()
            },
            skin::well(cx),
        );
    let live = choice.on_pick.is_some();
    row_full(space::_8)
        .id(id)
        .min_w_0()
        .pxy(space::_12, space::_8)
        .child(mark)
        .child(
            label(choice.label, style::LABEL, cx)
                .flex_1()
                .min_w_0(),
        )
        .when_some(choice.on_pick, |d, f| {
            d.cursor_pointer().on_click(move |e, w, cx| {
                cx.stop_propagation();
                f(e, w, cx);
            })
        })
        .surface(Rounding::squircle(radius::CONTROL), {
            let look = skin::secondary(cx);
            if live {
                look
            } else {
                Look {
                    hover: None,
                    press: None,
                    ..look
                }
            }
        })
        .into_any_element()
}

/// 揭晓的一格：记号（我投的、测验的对错）· 选项 · 票数，下面一条占比。strong 是领先或正确的那格
fn tally(choice: CardChoice, quiz: bool, strong: bool, marked: bool, voters: u32, cx: &App) -> Div {
    let mark = if choice.correct {
        Some((Icon::CheckOk, c::FOREGROUND))
    } else if choice.picked && quiz {
        Some((Icon::CrossCircle, c::DESTRUCTIVE))
    } else if choice.picked {
        Some((Icon::Check, c::FOREGROUND))
    } else {
        None
    };
    let share = if voters == 0 {
        0.
    } else {
        (choice.count as f32 / voters as f32).min(1.)
    };
    let tone = if strong {
        c::FOREGROUND
    } else {
        c::MUTED_FOREGROUND
    };
    let bar = div()
        .w_full()
        .h_n(SHARE_BAR)
        .round_full()
        .bg_muted(cx)
        .when(share > 0., |d| {
            d.child(
                div()
                    .h_full()
                    .w(relative(share))
                    .min_w_n(SHARE_BAR)
                    .round_full()
                    .bg_tone(if strong { c::FOREGROUND } else { c::WHISPER_FOREGROUND }, cx),
            )
        });
    hstack(space::_8)
        .w_full()
        .items_start()
        .when(marked, |d| {
            d.child(
                center()
                    .flex_shrink_0()
                    .w_n(C::LINE_ICON)
                    .h_n(style::LABEL.line)
                    .children(mark.map(|(icon, tone)| icon.el(C::LINE_ICON, ink(tone, cx)))),
            )
        })
        .child(
            vstack(space::_6)
                .flex_1()
                .min_w_0()
                .child(
                    hstack(space::_8)
                        .w_full()
                        .items_start()
                        .child(
                            label(
                                choice.label,
                                if strong {
                                    style::LABEL_MEDIUM
                                } else {
                                    style::LABEL
                                },
                                cx,
                            )
                            .flex_1()
                            .min_w_0(),
                        )
                        .child(
                            tone_label(
                                choice.count.to_string(),
                                style::LABEL.tabular(),
                                tone,
                                cx,
                            )
                            .flex_shrink_0(),
                        ),
                )
                .child(bar),
        )
}

fn poll_rows(id: &SharedString, poll: CardPoll, cx: &App) -> Div {
    let most = poll.choices.iter().map(|x| x.count).max().unwrap_or(0);
    let marked = poll.choices.iter().any(|x| x.picked || x.correct);
    let CardPoll {
        choices,
        open,
        multiple,
        quiz,
        voters,
    } = poll;
    vstack_full(if open { space::_6 } else { space::_10 }).children(
        choices.into_iter().enumerate().map(|(i, choice)| {
            if open {
                return ballot(format!("{id}-{i}").into(), choice, multiple, cx);
            }
            let strong = if quiz {
                choice.correct
            } else {
                most > 0 && choice.count == most
            };
            tally(choice, quiz, strong, marked, voters, cx).into_any_element()
        }),
    )
}

impl RenderOnce for MessageCard {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let whole = self.poll.is_none();
        let head = hstack(space::_12)
            .w_full()
            .min_w_0()
            .children(self.lead.map(|lead| match lead {
                CardLead::Glyph(icon) => center_sq(space::_40)
                    .flex_shrink_0()
                    .child(icon.el(I::LG, ink(c::FOREGROUND, cx)))
                    .squircle_look(radius::LG, skin::well(cx))
                    .into_any_element(),
                CardLead::Face(face) => div().flex_shrink_0().child(face).into_any_element(),
            }))
            .child(
                vstack(space::_2)
                    .flex_1()
                    .min_w_0()
                    // 投票的题面整段给出，别的标题至多两行
                    .child(
                        label(self.title, style::CHAT_MEDIUM, cx)
                            .min_w_0()
                            .when(whole, |d| d.line_clamp(2)),
                    )
                    .children(self.detail.map(|t| {
                        muted_label(t, style::NOTE, cx).min_w_0().line_clamp(2)
                    })),
            );
        let lines = (!self.lines.is_empty()).then(|| {
            vstack_full(space::_4).children(self.lines.into_iter().take(DIGEST_LINES).map(|l| {
                hstack(space::_6)
                    .w_full()
                    .min_w_0()
                    .children(l.author.filter(|a| !a.is_empty()).map(|a| {
                        label(a, style::NOTE, cx)
                            .max_w(relative(0.5))
                            .flex_shrink_0()
                            .truncate_line()
                    }))
                    .child(muted_label(l.text, style::NOTE, cx).flex_1().truncate_line())
            }))
        });
        let poll = self.poll.map(|p| poll_rows(&id, p, cx));
        let foot = (self.note.is_some() || self.time.is_some()).then(|| {
            hstack(space::_8)
                .w_full()
                .child(
                    muted_label(self.note.unwrap_or_default(), style::NOTE, cx)
                        .flex_1()
                        .truncate_line(),
                )
                .children(self.time.map(|t| {
                    muted_label(t, style::CAPTION.tabular(), cx).flex_shrink_0()
                }))
        });
        let key = self.action.map(|(text, on_click)| {
            let key = Button::new(ElementId::Name(format!("{id}-action").into()))
                .variant(ButtonVariant::Secondary)
                .full_width()
                .label(text);
            match on_click {
                Some(f) => key.on_click(move |e, w, cx| f(e, w, cx)),
                None => key,
            }
        });
        let look = card_look(cx);
        let look = if self.on_open.is_some() {
            look.hover(ink(c::HOVER, cx))
        } else {
            look
        };
        vstack(space::_12)
            .id(ElementId::Name(id))
            .w_n(width::_280)
            .max_w_full()
            .min_w_0()
            .pxy(C::CARD_PADDING_H, C::CARD_PADDING_V)
            .child(head)
            .children(lines)
            .children(poll)
            .children(foot)
            .children(key)
            .when_some(self.on_open, |d, f| {
                d.cursor_pointer().on_click(move |e, w, cx| f(e, w, cx))
            })
            .surface(
                Rounding::new(B::CORNER_RADIUS, B::CORNER_SMOOTHING),
                look,
            )
    }
}

/// 贴纸：单个表情放大画，不垫气泡；时刻落在它的右下
#[derive(IntoElement)]
pub struct Sticker {
    emoji: SharedString,
    time: Option<SharedString>,
}

impl Sticker {
    pub fn new(emoji: impl Into<SharedString>) -> Self {
        Self {
            emoji: emoji.into(),
            time: None,
        }
    }
    pub fn time(mut self, t: Option<SharedString>) -> Self {
        self.time = t;
        self
    }
}

impl RenderOnce for Sticker {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        vstack(space::_2)
            .fixed_box()
            .child(
                div()
                    .drawn_type(STICKER, STICKER * 1.2)
                    .whitespace_nowrap()
                    .child(self.emoji),
            )
            .children(self.time.map(|t| {
                muted_label(t, style::CAPTION.tabular(), cx).self_end()
            }))
    }
}
