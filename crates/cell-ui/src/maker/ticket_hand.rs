// [INPUT]: 依赖 std::rc::Rc，std::time::Instant，gpui-kit（div、AnyElement、ClickEvent、Hsla、SharedString、Window、App、px），components::button::{Button, ButtonVariant, OnClick}，components::paper::{dashes, double_rule, rim, tear_over}，foundation::icons::Icon，foundation::motion::{self, tier}，foundation::palette（CARD · PANEL · FOREGROUND · MUTED_FOREGROUND · FAINT_FOREGROUND · EXCITE_WASH · EXCITE_INK），foundation::theme::ink，foundation::tokens::{self, role::line as L, role::maker as MK, role::pass_card as PC}，primitives::{dsl, skin::{floating, hairline, hairline_strong}, surface::Look}。
// [OUTPUT]: 提供 HandOption（手牌选项钮数据）、HandCard（一张纸面手牌票据：需要用户输入 / 审批 / 提问）、TicketHand（手牌扇与起立展开原语：CARD_PAD=6, HEADER_H=38, PERF=14, 300ms 停顿→165ms 升起露出 96%→展开至 310/440pt + 邻卡 34pt 避让、外底匹配半圆票孔、虚线撕线、双发丝票脚）。
// [POS]: maker/ 的手牌交互票据原语，照 CellCode gui_kit/ticket_hand（mod.rs · standing.rs · fan_paint.rs）1:1 移植。挂在输入区后沿与顶层之间，专门承接 needs_input / 提问 / 批准。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;
use std::time::Instant;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::button::{Button, ButtonVariant, OnClick};
use crate::components::paper;
use crate::foundation::{
    icons::Icon,
    motion::{self, tier},
    palette as c,
    theme::ink,
    tokens::{self, role::line as L, role::maker as MK, role::pass_card as PC},
};
use crate::primitives::{dsl::*, skin, surface::Look};

/// 手牌收起态露在输入区后沿的票根高
pub const REST_PEEK_H: f32 = MK::HAND_HEADER;
/// 悬停停顿后起立的延迟（秒，300ms）
pub const DWELL_SECS: f32 = 0.30;

/// 手牌票据上的一个交互选项钮
pub struct HandOption {
    pub id: SharedString,
    pub label: SharedString,
    pub primary: bool,
    pub on_click: OnClick,
}

impl HandOption {
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        primary: bool,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            primary,
            on_click: Rc::new(on_click),
        }
    }
}

/// 一张纸面手牌票据（needs_input / 审批 / 提问）
pub struct HandCard {
    pub id: SharedString,
    pub badge: SharedString,
    pub title: SharedString,
    pub body: SharedString,
    pub footer: Option<SharedString>,
    pub wide: bool,
    pub options: Vec<HandOption>,
}

impl HandCard {
    pub fn new(
        id: impl Into<SharedString>,
        badge: impl Into<SharedString>,
        title: impl Into<SharedString>,
        body: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            badge: badge.into(),
            title: title.into(),
            body: body.into(),
            footer: None,
            wide: false,
            options: Vec::new(),
        }
    }

    pub fn footer(mut self, footer: impl Into<SharedString>) -> Self {
        self.footer = Some(footer.into());
        self
    }

    /// 宽版手牌（440pt，否则标准 310pt）
    pub fn wide(mut self, wide: bool) -> Self {
        self.wide = wide;
        self
    }

    pub fn option(mut self, option: HandOption) -> Self {
        self.options.push(option);
        self
    }
}

#[derive(Clone, Default)]
struct HandFocusState {
    active: Option<usize>,
    hover_since: Option<(usize, Instant)>,
}

/// 纸面手牌扇（照 CellCode TicketHand：300ms dwell → 165ms 升起露出 96% → 展宽 310/440pt + 邻卡 34pt 避让）
#[derive(IntoElement)]
pub struct TicketHand {
    id: ElementId,
    cards: Vec<HandCard>,
    outer_face: Option<Hsla>,
}

impl TicketHand {
    pub fn new(id: impl Into<ElementId>, cards: Vec<HandCard>) -> Self {
        Self {
            id: id.into(),
            cards,
            outer_face: None,
        }
    }

    /// 外层宿主底色（用于票孔填充，缺省取 PANEL）
    pub fn outer_face(mut self, face: Hsla) -> Self {
        self.outer_face = Some(face);
        self
    }
}

impl RenderOnce for TicketHand {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.cards.is_empty() {
            return div().into_any_element();
        }

        let state = window.use_keyed_state((self.id.clone(), "ticket-hand"), cx, |_, _| {
            HandFocusState {
                active: Some(0),
                hover_since: None,
            }
        });
        let snap = state.read(cx).clone();
        // 悬停停顿满 300ms 自动起立对应卡
        if let Some((hi, since)) = snap.hover_since {
            if since.elapsed().as_secs_f32() >= DWELL_SECS && snap.active != Some(hi) {
                state.update(cx, |s, cx| {
                    s.active = Some(hi);
                    cx.notify();
                });
            } else if snap.active != Some(hi) && !motion::still(cx) {
                window.request_animation_frame();
            }
        }
        let active_idx = state.read(cx).active;
        let outer = self.outer_face.unwrap_or_else(|| ink(c::PANEL, cx));
        let paper_face = ink(c::CARD, cx);
        let rule_col = skin::hairline(cx);
        let dash_col = skin::hairline_strong(cx);

        let rendered: Vec<AnyElement> = self
            .cards
            .into_iter()
            .enumerate()
            .map(|(i, card)| {
                let is_standing = active_idx == Some(i);
                let stand = motion::spring_value(
                    ElementId::from((self.id.clone(), format!("hand-stand-{i}"))),
                    if is_standing { 1.0 } else { 0.0 },
                    tier::MODAL,
                    window,
                    cx,
                )
                .clamp(0.0, 1.0);

                // 邻卡水平 34pt 避让与退缩
                let dodge_dir = match active_idx {
                    Some(a) if i < a => -1.0,
                    Some(a) if i > a => 1.0,
                    _ => 0.0,
                };
                let dodge = motion::spring_value(
                    ElementId::from((self.id.clone(), format!("hand-dodge-{i}"))),
                    dodge_dir * MK::HAND_DODGE,
                    tier::PAGE,
                    window,
                    cx,
                );

                let target_w = if card.wide { MK::HAND_WIDE } else { MK::HAND_WIDTH };
                let card_w = (MK::HAND_WIDTH * 0.72) + (target_w - MK::HAND_WIDTH * 0.72) * stand;
                // 起立露出 96%，收起露票头
                let lift = stand * 12.0;

                let st_hover = state.clone();
                let st_click = state.clone();
                let reach = px(MK::HAND_PAD + L::FRAME);

                let header = row_between_gap(tokens::space::_8)
                    .h_n(MK::HAND_HEADER)
                    .px_n(tokens::space::_8)
                    .child(
                        hstack(tokens::space::_6)
                            .min_w_0()
                            .child(
                                div()
                                    .fixed_box()
                                    .pxy(tokens::space::_6, tokens::space::_2)
                                    .type_style(style::CAPTION_MEDIUM.tabular())
                                    .tone_fg(c::EXCITE_INK, cx)
                                    .child(card.badge)
                                    .squircle_look(
                                        tokens::radius::SM,
                                        Look::new().fill(ink(c::EXCITE_WASH, cx)),
                                    ),
                            )
                            .child(
                                label(card.title, style::BASE_MEDIUM, cx)
                                    .grow()
                                    .truncate(),
                            ),
                    )
                    .child(Icon::Help.el(tokens::icon::SM, ink(c::FAINT_FOREGROUND, cx)));

                let body_block = (stand > 0.05).then(|| {
                    let opts = card.options.into_iter().map(|opt| {
                        let on_click = opt.on_click;
                        Button::new(ElementId::from((
                            self.id.clone(),
                            format!("hand-opt-{}-{}", card.id, opt.id),
                        )))
                        .variant(if opt.primary {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Secondary
                        })
                        .label(opt.label)
                        .on_click(move |ev, window, cx| on_click(ev, window, cx))
                    });
                    vstack_full(tokens::space::_8)
                        .opacity(stand)
                        .child(div().mx(-reach).child(paper::tear_over(
                            outer,
                            paper_face,
                            PC::NOTCH,
                            PC::DASH,
                            PC::DASH_GAP,
                            MK::HAND_PERF,
                            cx,
                        )))
                        .child(
                            div()
                                .px_n(tokens::space::_8)
                                .type_style(style::NOTE)
                                .muted_fg(cx)
                                .child(card.body),
                        )
                        .child(div().px_n(tokens::space::_8).child(paper::dashes(
                            dash_col,
                            PC::DASH,
                            PC::DASH_GAP,
                        )))
                        .child(
                            wrap_row(tokens::space::_6)
                                .px_n(tokens::space::_8)
                                .justify_end()
                                .children(opts),
                        )
                        .when_some(card.footer, |d, foot| {
                            d.child(
                                vstack(tokens::space::_4)
                                    .px_n(tokens::space::_8)
                                    .pt_n(tokens::space::_4)
                                    .child(paper::double_rule(rule_col))
                                    .child(div().type_style(style::CAPTION.tabular()).faint_fg(cx).child(foot)),
                            )
                        })
                });

                col()
                    .id(ElementId::from((self.id.clone(), format!("hand-card-{i}"))))
                    .relative()
                    .w_n(card_w)
                    .ml_n(dodge.max(0.0))
                    .mr_n((-dodge).max(0.0))
                    .mb_n(lift)
                    .p_n(MK::HAND_PAD + L::FRAME)
                    .cursor_pointer()
                    .on_hover(move |hovered, _, cx| {
                        st_hover.update(cx, |s, cx| {
                            if *hovered {
                                s.hover_since = Some((i, Instant::now()));
                            } else if s.hover_since.is_some_and(|(idx, _)| idx == i) {
                                s.hover_since = None;
                            }
                            cx.notify();
                        });
                    })
                    .on_click(move |_, _, cx| {
                        st_click.update(cx, |s, cx| {
                            s.active = Some(i);
                            s.hover_since = None;
                            cx.notify();
                        });
                    })
                    .child(paper::rim(tokens::radius::CARD, skin::hairline_strong(cx)))
                    .child(header)
                    .children(body_block)
                    .squircle_look(tokens::radius::CARD, skin::floating(cx))
                    .into_any_element()
            })
            .collect();

        div()
            .w_full()
            .flex()
            .items_end()
            .justify_center()
            .gap_n(tokens::space::_8)
            .children(rendered)
            .into_any_element()
    }
}
