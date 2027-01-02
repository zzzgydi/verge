// [INPUT]: 依赖 gpui-kit（gpui 的 div、StyledText），primitives::dsl，chat::markdown 的 PAD（说明与时刻间的 em 空格），foundation::typeface 的 BRAND（PAD 钉系统界面字量，与 push_stamp 同一条路），foundation::theme 的 ink，foundation::palette 的 muted-foreground，foundation::tokens 的 chat（时间档、上下留白与媒体签的内距 mediaPillPad*）。
// [OUTPUT]: 提供 ChatDivider、ChatNote。ChatDivider 是日期与未读分隔（纯居中灰字，无左右横线）。ChatNote 是居中的系统行：建群、拉人、撤回的墓碑、加载中；time 给了即在说明后隔一枚 PAD 跟时刻。
// [POS]: chat/的配件，web chat/message-meta.tsx 的同形，私聊与群聊同一副。日期分隔与系统行统一为纯居中 muted 灰字，不画左右横线、不铺底。字样（今天只写时刻、一周内带星期……）由宿主按语言排好再交进来，排位由 im-sdk 的 flow 规则决定。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use super::markdown::PAD;
use crate::foundation::{
    palette as c,
    theme::ink,
    tokens::chat as C,
    typeface,
};
use crate::primitives::dsl::*;

/// 居中的一行：不铺底，只有灰字，内距同媒体签（系统行）
fn pill(text: impl IntoElement, color: Hsla, pad_v: f32) -> Div {
    div().w_full().flex().justify_center().py_n(pad_v).child(
        div()
            .max_w_full()
            .pxy(C::MEDIA_PILL_PAD_H, C::MEDIA_PILL_PAD_V)
            .text_center()
            .type_style(style::LABEL)
            .text_color(color)
            .child(text),
    )
}

/// 时间线上的日期分隔：纯居中 muted 灰字，无左右横线。
#[derive(IntoElement)]
pub struct ChatDivider {
    label: SharedString,
}

impl ChatDivider {
    /// 以日期字样造一条分隔。
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
        }
    }
}

impl RenderOnce for ChatDivider {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        center().w_full().py_n(C::DIVIDER_PADDING_V).child(
            div()
                .fixed_box()
                .whitespace_nowrap()
                .px_n(C::MEDIA_PILL_PAD_H)
                .type_style(style::LABEL)
                .muted_fg(cx)
                .child(self.label),
        )
    }
}

/// 时间线上的系统行：居中的一行灰字。
#[derive(IntoElement)]
pub struct ChatNote {
    text: SharedString,
    time: Option<SharedString>,
}

impl ChatNote {
    /// 以正文造一条系统行。
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            time: None,
        }
    }
    /// 说明之后的时刻，隔一枚 em 空格。
    pub fn time(mut self, t: Option<SharedString>) -> Self {
        self.time = t;
        self
    }
}

impl RenderOnce for ChatNote {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = ink(c::MUTED_FOREGROUND, cx);
        let Some(t) = self.time else {
            return pill(self.text, color, C::NOTE_PADDING_V);
        };
        // 说明与时刻拼成一串居中折行；间隔的 PAD 钉系统界面字量（同 markdown::push_stamp），Cell Sans 下也是约 1 em，不缩成级联 Menlo 的 0.6 em
        let mut line = self.text.to_string();
        let from = line.len();
        line.push(PAD);
        let pad = from..line.len();
        line.push_str(&t);
        let styled = StyledText::new(line)
            .with_font_family_overrides(vec![(pad, SharedString::new_static(typeface::BRAND))]);
        pill(styled, color, C::NOTE_PADDING_V)
    }
}
