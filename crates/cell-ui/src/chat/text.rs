// [INPUT]: 依赖 gpui-kit（gpui 的 canvas、StyledText、HighlightStyle、use_keyed_state），primitives::dsl，chat::bubble 的 BUBBLE_LINE（正文行框，与气泡正文同一条），chat::markdown 的 doc、paint、Paint、OnLink、BodySyntax（与气泡同一套排法与缓存），effects::dust 的 DustRegion、DustTraces、record_trace，foundation::theme 的 ink，foundation::palette 的 foreground、muted-foreground、primary（「展开」）与 mention-wash（@ 片的洗底），foundation::tokens 的 chat（foldLines、foldKeep、foldGap、quoteGap、disabledOpacity）与 foundation::weight 的字重。
// [OUTPUT]: 提供 MessageText。MessageText 的入参是 text、markdown、on_link、marks、fold、edited、forwarded、sending、dim、trace。
// [POS]: chat/ 的无气泡消息正文，照 Discord：群聊里一条消息的字直接铺在面板底上，墨色、文字样式 style::CHAT（与气泡正文同一种，照 web ImRows 的 GroupText），与组首行的名字同档。排法与气泡正文同一套 markdown；@ 片垫 mention-wash 洗底、加 medium；已编辑是贴末行的灰字「(已编辑)」（markdown 的 stamp，与字同号）；转发出处是正文上一行灰字；发送中整段转灰（Discord 的待发），dim 是兜底行的淡一档。超过 foldLines 行折成 foldKeep 行与「展开」。
//        带 trace 时把屏上字框记进宿主的 DustTraces（直角矩形），删除/撤回时由 GPU 直接截取真实文字像素化成粉尘。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::bubble::BUBBLE_LINE;
use super::markdown::{self, BodySyntax, OnLink, Paint};
use crate::effects::dust::{DustRegion, DustTraces, record_trace};
use crate::foundation::{palette as c, theme::ink, tokens, weight};
use crate::primitives::dsl::*;
use tokens::chat as C;



/// 群聊一条消息的正文：没有气泡，字直接铺在面板底上
#[derive(IntoElement)]
pub struct MessageText {
    id: ElementId,
    text: SharedString,
    syntax: BodySyntax,
    on_link: Option<OnLink>,
    marks: Vec<Range<usize>>,
    fold: Option<SharedString>,
    edited: Option<SharedString>,
    forwarded: Option<SharedString>,
    sending: bool,
    dim: bool,
    trace: Option<(SharedString, DustTraces)>,
}

impl MessageText {
    /// 以 id 与正文造一段（id 同时是折叠状态的键）。
    pub fn new(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            syntax: BodySyntax::Plain,
            on_link: None,
            marks: Vec::new(),
            fold: None,
            edited: None,
            forwarded: None,
            sending: false,
            dim: false,
            trace: None,
        }
    }
    /// 正文按 Markdown 排（他的话）；不给就按原文，只认网址
    pub fn markdown(mut self, on: bool) -> Self {
        self.syntax = if on {
            BodySyntax::Markdown
        } else {
            BodySyntax::Plain
        };
        self
    }
    /// 点正文里的链接：给出去处（宿主交系统浏览器）
    pub fn on_link(mut self, f: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_link = Some(Rc::new(f));
        self
    }
    /// 正文里的 @ 片（原文的字节下标）：垫 mention-wash 洗底、加 medium
    pub fn marks(mut self, m: Vec<Range<usize>>) -> Self {
        self.marks = m;
        self
    }
    /// 长文折叠的「展开」字样：超过 foldLines 行只留 foldKeep 行与它；不给就不折
    pub fn fold(mut self, label: Option<SharedString>) -> Self {
        self.fold = label;
        self
    }
    /// 已编辑的字样（已本地化）：贴末行的灰字
    pub fn edited(mut self, e: Option<SharedString>) -> Self {
        self.edited = e;
        self
    }
    /// 转发出处一行（「转发自 某某」，已本地化）
    pub fn forwarded(mut self, f: Option<SharedString>) -> Self {
        self.forwarded = f;
        self
    }
    /// 发送中：整段转灰（Discord 的待发）
    pub fn sending(mut self, s: bool) -> Self {
        self.sending = s;
        self
    }
    /// 正文淡一档（待读占位、不支持的类型）
    pub fn dim(mut self, d: bool) -> Self {
        self.dim = d;
        self
    }
    /// 粉尘的记录簿：每画一帧按 key 记下屏上的字框，宿主删除时据此化成粉尘
    pub fn trace(mut self, key: impl Into<SharedString>, traces: DustTraces) -> Self {
        self.trace = Some((key.into(), traces));
        self
    }
}

impl RenderOnce for MessageText {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // 文字样式照 web ImRows 的 GroupText，与气泡正文同一种
        let line = BUBBLE_LINE;
        let muted = ink(c::MUTED_FOREGROUND, cx);
        let color = if self.sending {
            muted
        } else {
            ink(c::FOREGROUND, cx)
        };

        // ━━━ 长文按行数折（只判一次，展开后不再折回） ━━━
        let expanded = window.use_keyed_state((self.id.clone(), "fold"), cx, |_, _| false);
        let folded = self.fold.is_some()
            && !*expanded.read(cx)
            && self.text.lines().count() > C::FOLD_LINES as usize;
        let text: SharedString = if folded {
            self.text
                .lines()
                .take(C::FOLD_KEEP as usize)
                .collect::<Vec<_>>()
                .join("\n")
                .into()
        } else {
            self.text.clone()
        };

        // ━━━ 正文：@ 片洗底加粗，已编辑灰字贴末行 ━━━
        let doc = markdown::doc(&text, self.syntax, cx);
        let paint = Paint {
            raw: &text,
            marks: &self.marks,
            mark_style: HighlightStyle {
                font_weight: Some(weight::MEDIUM),
                background_color: Some(ink(c::MENTION_WASH, cx)),
                ..Default::default()
            },
            search_query: None,
            stamp: self.edited.clone().filter(|_| !folded).map(|e| {
                (
                    e,
                    HighlightStyle {
                        color: Some(muted),
                        ..Default::default()
                    },
                )
            }),
            on_link: self.on_link.clone(),
        };
        let body = col()
            .relative()
            .min_w_0()
            .text_color(color)
            .when(self.dim, |d| d.opacity(C::DISABLED_OPACITY))
            .children(markdown::paint(&doc, paint, line, cx));

        // ━━━ 粉尘：记下屏上字框（直角矩形），删除/撤回时由 GPU 直接截取真实文字像素 ━━━
        let body = match self.trace {
            Some((key, traces)) => body.child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, _, _| {
                        record_trace(&traces, &key, 0, DustRegion::uniform(bounds, 0.));
                    },
                )
                .absolute()
                .size_full(),
            ),
            None => body,
        };

        let fold_row = self.fold.clone().filter(|_| folded).map(|fold_label| {
            div()
                .id("fold")
                .mt_n(C::FOLD_GAP)
                .cursor_pointer()
                .type_style(style::CHAT)
                .text_color(ink(c::PRIMARY, cx))
                .child(fold_label)
                .on_click(move |_, _, cx| {
                    expanded.update(cx, |v, cx| {
                        *v = true;
                        cx.notify();
                    })
                })
        });
        let forwarded = self.forwarded.map(|f| {
            div()
                .mb_n(C::QUOTE_GAP)
                .truncate()
                .type_style(style::LABEL)
                .text_color(muted)
                .child(f)
        });

        col_full()
            .id(self.id)
            .min_w_0()
            .type_style(style::CHAT)
            .children(forwarded)
            .child(body)
            .children(fold_row)
    }
}
