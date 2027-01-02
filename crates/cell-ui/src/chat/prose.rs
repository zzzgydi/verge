// [INPUT]: 依赖 gpui-kit（gpui 的 div、HighlightStyle），primitives::dsl，chat::markdown 的 doc、paint、Paint、OnLink、BodySyntax（正文排版与缓存），primitives::dsl 的文字样式 style::BODY。
// [OUTPUT]: 提供 Prose。入参是 text、on_link。
// [POS]: chat/ 的无气泡正文，web modules/apps/task/Prose 的同形：AI 说的话铺在面板底上（style::BODY、foreground）。排法与气泡正文同一套 markdown（解析在宿主，缓存在 Global），只是不穿皮、不挂时间。应用页右侧 AI 面板里 Maker 的叙述用它。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::*;

use super::markdown::{self, BodySyntax, OnLink, Paint};
use crate::primitives::dsl::*;

/// AI 说的一段话：Markdown 正文，没有气泡。
#[derive(IntoElement)]
pub struct Prose {
    text: SharedString,
    on_link: Option<OnLink>,
}

impl Prose {
    /// 以一段 Markdown 正文造一段话。
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            on_link: None,
        }
    }
    /// 点正文里的链接：给出去处（宿主交系统浏览器）
    pub fn on_link(mut self, f: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_link = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for Prose {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let line = style::BODY.line;
        let doc = markdown::doc(&self.text, BodySyntax::Markdown, cx);
        let paint = Paint {
            raw: &self.text,
            marks: &[],
            mark_style: HighlightStyle::default(),
            search_query: None,
            stamp: None,
            on_link: self.on_link.clone(),
        };
        col()
            .min_w_0()
            .type_style(style::BODY)
            .fg(cx)
            .children(markdown::paint(&doc, paint, line, cx))
    }
}
