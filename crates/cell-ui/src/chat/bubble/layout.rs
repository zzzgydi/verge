// [INPUT]: 依赖 gpui-kit（App、Div、HighlightStyle、Hsla、SharedString、div、FluentBuilder），chat::group_row（BubbleSender、sender_label），chat::markdown::PAD，chat::read_eyes（READ_EYES_WIDTH、read_eyes），components::button::OnClick，foundation::{palette, theme, tokens}，primitives::{dsl, surface::{Look, Shadow}}，同级 BUBBLE_LINE 与 BubbleQuote。
// [OUTPUT]: 提供气泡头区排布（render_head）、骑在主气泡上方的 2 行轻引用胶囊（render_riding_quote）、时戳与已读眼珠排布（render_stamp）及单行时戳占位构造（stamp_placeholder、stamp_text）。
// [POS]: chat/bubble 的内部内容排布子模块，将群聊昵称/转发、骑跨引用胶囊与时戳占位逻辑从 view.rs 解耦。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::BubbleQuote;
use crate::chat::group_row::{BubbleSender, sender_label};
use crate::chat::markdown::PAD;
use crate::chat::read_eyes::{READ_EYES_WIDTH, read_eyes};
use crate::components::button::OnClick;
use crate::foundation::{
    palette as c,
    theme::{ink, ink_alpha},
    tokens,
};
use crate::primitives::{dsl::*, surface::Look};
use tokens::chat as C;



// 前提：PAD 约 1 em。markdown::push_stamp 把它钉在系统界面字上量，界面字是 Cell Sans 时也成立；断言按 1 em 算，SF 实测 0.989 em（14 px 下两枚 27.70 ≥ 眼珠 24.02），占位仍有余量
const _: () = assert!(
    2. * style::CHAT.size >= READ_EYES_WIDTH + C::READ_EYES_GAP,
    "two em spaces must cover the read-eyes glyph"
);

// GPUI 的 color 高亮是叠色，透明色不会抹掉正文；fade_out 才让占位只参与计量、不画字。
pub(super) fn stamp_placeholder() -> HighlightStyle {
    HighlightStyle {
        fade_out: Some(1.),
        ..Default::default()
    }
}

/// 时间占位的字：数字一律换成 0（占位随正文用比例数字，0 最宽，正文字号的 0 宽过时戳的任一等宽数字）；
/// 已读时再垫两枚 PAD（2 × 正文字号 ≥ 一对眼珠宽 + 间距），末行为眼珠留位
pub(super) fn stamp_text(t: SharedString, read: bool) -> SharedString {
    let mut held: String = t
        .chars()
        .map(|c| if c.is_ascii_digit() { '0' } else { c })
        .collect();
    if read {
        held.extend([PAD, PAD]);
    }
    held.into()
}

/// 气泡头区：群聊发送者昵称 · 转发出处（引用已外置为骑在主气泡上方的副胶囊）
pub(super) fn render_head(
    sender: Option<BubbleSender>,
    forwarded: Option<&SharedString>,
    accent: Hsla,
    cx: &App,
) -> (Div, f32, bool) {
    let has_head = sender.is_some() || forwarded.is_some();
    let mut head = col().min_w_0();
    let mut gap = 0.;
    if let Some(s) = sender {
        head = head.child(sender_label(s, false, cx));
        gap = C::GROUP_NAME_GAP;
    }
    if let Some(f) = forwarded {
        head = head.child(
            div()
                .mt_n(gap)
                .truncate()
                .type_style(style::CHAT)
                .text_color(accent)
                .child(f.clone()),
        );
        gap = C::QUOTE_GAP;
    }
    (head, gap, has_head)
}

/// 骑在主气泡上方的引用副胶囊（无左竖线）：小号作者名 + 最多 2 行原话，轻贴主气泡顶沿
pub(super) fn render_riding_quote(
    q: &BubbleQuote,
    on_quote: Option<OnClick>,
    cx: &App,
) -> impl IntoElement {
    let fill = ink_alpha(c::MUTED, 0.82, cx);
    let border = ink(c::HAIRLINE, cx);
    let author_fg = ink(c::MUTED_FOREGROUND, cx);
    let body_fg = ink_alpha(c::FOREGROUND, 0.78, cx);
    div()
        .id("riding-quote")
        .max_w_full()
        .min_w_0()
        .mb_n(-8.)
        .px_n(tokens::space::_12)
        .ptb(tokens::space::_6, tokens::space::_12)
        .child(
            col()
                .min_w_0()
                .gap_n(tokens::space::_2)
                .child(
                    div()
                        .truncate()
                        .type_style(style::CAPTION_MEDIUM)
                        .text_color(author_fg)
                        .child(q.author.clone()),
                )
                .child(
                    div()
                        .overflow_hidden()
                        .max_h(px(style::CAPTION.line * 2.))
                        .type_style(style::CAPTION)
                        .text_color(body_fg)
                        .child(q.text.clone()),
                ),
        )
        .when_some(on_quote, |d, f| {
            d.cursor_pointer().on_click(move |e, w, cx| f(e, w, cx))
        })
        .squircle_look(tokens::radius::LG, Look::new().fill(fill).border(1., border))
}

/// 气泡时戳行：单行贴末行右端，多行/Markdown/折叠另起底部右对齐一行；已读时挂一对眼珠
pub(super) fn render_stamp(
    time: SharedString,
    read: bool,
    multiline: bool,
    step: f32,
    stamp_color: Hsla,
    cx: &App,
) -> Div {
    let line = hstack(C::READ_EYES_GAP)
        .type_style(if multiline {
            style::CAPTION.tabular()
        } else {
            // 与末行正文同一行框，字才落在同一条线上
            style::CAPTION.tabular().in_line(step)
        })
        .whitespace_nowrap()
        .text_color(stamp_color)
        .child(time)
        .when(read, |d| d.child(read_eyes(cx)));
    if multiline {
        line.self_end().mt_n(tokens::space::_4)
    } else {
        line.absolute().right_0().bottom_0()
    }
}
