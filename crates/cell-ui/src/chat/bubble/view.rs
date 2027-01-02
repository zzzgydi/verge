// [INPUT]: 依赖 gpui-kit（App、ClickEvent、ElementId、HighlightStyle、Hsla、IntoElement、RenderOnce、SharedString、StyledText、Window、div、FluentBuilder），chat::group_row::BubbleSender，chat::markdown（doc、paint、BodySyntax、OnLink、Paint），components::button::OnClick，effects::dust::DustTraces，foundation::{tokens, weight, theme, palette}，geometry::bubble（BubbleForm、BubbleSide、bubble_drop），primitives::dsl，同级 BUBBLE_LINE、BubbleQuote、BubbleTheme、bubble_colors_in、bubble_theme、layout::{render_head, render_stamp, stamp_placeholder, stamp_text} 与 paint::{bubble_surface, sending_shimmer}。
// [OUTPUT]: 提供 MessageBubble 组件及其全部链式配置器与 RenderOnce 实现。
// [POS]: chat/bubble 的视图组装子模块，编排气泡头区、Markdown/长文折叠正文、时戳与底面画布。跳回某一条时整泡铺提及底色。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::layout::{
    render_head, render_riding_quote, render_stamp, stamp_placeholder, stamp_text,
};
use super::paint::{bubble_surface, sending_shimmer};
use super::{BUBBLE_LINE, BubbleColors, BubbleQuote, BubbleTheme, bubble_colors_in, bubble_theme};
use crate::chat::group_row::BubbleSender;
use crate::chat::markdown::{self, BodySyntax, OnLink, Paint};
use crate::components::button::OnClick;
use crate::effects::dust::DustTraces;
use crate::foundation::{palette, theme, tokens, weight};
use crate::geometry::bubble::{BubbleForm, BubbleSide, bubble_drop};
use crate::primitives::dsl::*;
use tokens::{bubble as B, chat as C};

/// 一条私聊或群聊消息的气泡：几何随 side、皮随 dress（缺省同 side），组首可含发送者行、出处、引用块、正文与贴末行时刻。
#[derive(IntoElement)]
pub struct MessageBubble {
    id: ElementId,
    side: BubbleSide,
    dress: Option<BubbleSide>,
    form: BubbleForm,
    sender: Option<BubbleSender>,
    text: Option<SharedString>,
    time: Option<SharedString>,
    read: bool,
    forwarded: Option<SharedString>,
    quote: Option<BubbleQuote>,
    sending: bool,
    lit: bool,
    dim: bool,
    marks: Vec<Range<usize>>,
    search_query: Option<SharedString>,
    fold: Option<SharedString>,
    content: Option<AnyElement>,
    on_quote: Option<OnClick>,
    syntax: BodySyntax,
    on_link: Option<OnLink>,
    trace: Option<(SharedString, DustTraces)>,
    theme: Option<BubbleTheme>,
}

impl MessageBubble {
    /// 一枚气泡：side 定轮廓、楔与泳道，form 定尾巴；皮缺省同 side，可经 dress 解耦（群聊我方左楔穿蜂蜜皮）。
    pub fn new(id: impl Into<ElementId>, side: BubbleSide, form: BubbleForm) -> Self {
        Self {
            id: id.into(),
            side,
            dress: None,
            form,
            sender: None,
            text: None,
            time: None,
            read: false,
            forwarded: None,
            quote: None,
            sending: false,
            lit: false,
            dim: false,
            marks: Vec::new(),
            search_query: None,
            fold: None,
            content: None,
            on_quote: None,
            syntax: BodySyntax::Plain,
            on_link: None,
            trace: None,
            theme: None,
        }
    }

    /// 局部气泡主题覆盖（缺省自动读取全局 bubble_theme(cx)；供外观设置页多主题并排预览使用）
    pub fn theme(mut self, theme: BubbleTheme) -> Self {
        self.theme = Some(theme);
        self
    }

    /// 皮肤侧：与几何 side 解耦（群聊 side=Incoming、我方 dress=Outgoing）
    pub fn dress(mut self, d: BubbleSide) -> Self {
        self.dress = Some(d);
        self
    }

    /// 群聊组首气泡内昵称（首行，在出处与引用块之上）
    pub fn sender(mut self, s: Option<BubbleSender>) -> Self {
        self.sender = s;
        self
    }

    /// 正文。
    pub fn text(mut self, t: impl Into<SharedString>) -> Self {
        self.text = Some(t.into());
        self
    }

    /// 正文换成一件自带排版的内容（语音、音频的行内播放器）：组尾时刻仍压在右下角，内容的末行自己给它留位
    pub fn content(mut self, el: impl IntoElement) -> Self {
        self.content = Some(el.into_any_element());
        self
    }

    /// 组尾的时刻（已本地化）：贴最后一行字的右端
    pub fn time(mut self, t: Option<SharedString>) -> Self {
        self.time = t;
        self
    }

    /// 已读：我发的私聊消息被对方读到，时间之后挂一对眼珠（只随 time 出现）
    pub fn read(mut self, r: bool) -> Self {
        self.read = r;
        self
    }

    /// 转发出处一行（「转发自 某某」，已本地化）
    pub fn forwarded(mut self, f: Option<SharedString>) -> Self {
        self.forwarded = f;
        self
    }

    /// 引用条：点它跳回原消息。
    pub fn quote(mut self, q: Option<BubbleQuote>) -> Self {
        self.quote = q;
        self
    }

    /// 点引用块：跳回原消息
    pub fn on_quote(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_quote = Some(Rc::new(f));
        self
    }

    /// 正文按 Markdown 排（对方的话）；不给就按原文，只认网址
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

    /// 正文里要着主色加一档的区间（@ 某人，原文的字节下标）
    pub fn marks(mut self, m: Vec<Range<usize>>) -> Self {
        self.marks = m;
        self
    }

    /// 会话内搜索关键词：命中正文铺黄色底高亮（零气泡外框发光）
    pub fn search_query(mut self, q: Option<SharedString>) -> Self {
        self.search_query = q.filter(|s| !s.trim().is_empty());
        self
    }

    /// 长文折叠的「展开」字样：超过 foldLines 行只留 foldKeep 行与它；不给就不折
    pub fn fold(mut self, label: Option<SharedString>) -> Self {
        self.fold = label;
        self
    }

    /// 发送中：整条扫光（不变淡）
    pub fn sending(mut self, s: bool) -> Self {
        self.sending = s;
        self
    }

    /// 粉尘的记录簿：每画一帧按 key 记下屏上的框、轮廓与底色，宿主删除时据此化成粉尘
    pub fn trace(mut self, key: impl Into<SharedString>, traces: DustTraces) -> Self {
        self.trace = Some((key.into(), traces));
        self
    }

    /// 跳回某一条的落点（置顶、引用、「@」钮）：气泡内部叠一层提及底色
    pub fn lit(mut self, yes: bool) -> Self {
        self.lit = yes;
        self
    }

    /// 正文淡一档（待读占位、不支持的类型）
    pub fn dim(mut self, d: bool) -> Self {
        self.dim = d;
        self
    }
}

fn highlight_surface(colors: BubbleColors, wash: Hsla) -> BubbleColors {
    BubbleColors {
        top: colors.top.blend(wash),
        bottom: colors.bottom.blend(wash),
        ..colors
    }
}

impl RenderOnce for MessageBubble {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // 轮廓、楔与泳道随 side；皮、字色与强调色随 dress（缺省同 side）及 BubbleTheme
        let dressed = self.dress.unwrap_or(self.side);
        let active_theme = self.theme.unwrap_or_else(|| bubble_theme(cx));
        let mut colors = bubble_colors_in(dressed, &active_theme, cx);
        if self.lit {
            colors = highlight_surface(colors, theme::ink(palette::MENTION_WASH, cx));
        }
        let text_color = colors.ink;
        let step = BUBBLE_LINE;
        let accent = colors.accent;
        let stamp_color = Hsla {
            a: colors.stamp.a * C::TIME_OPACITY,
            ..colors.stamp
        };

        let (head, gap, has_head) =
            render_head(self.sender.clone(), self.forwarded.as_ref(), accent, cx);

        // ━━━ 正文：末尾垫一段透明的时间占位，时间本身压在右下角；长文按行数折（只判一次，展开后不再折回） ━━━
        let expanded = window.use_keyed_state((self.id.clone(), "fold"), cx, |_, _| false);
        let folded = self.fold.is_some()
            && !*expanded.read(cx)
            && self
                .text
                .as_ref()
                .is_some_and(|t| t.lines().count() > C::FOLD_LINES as usize);
        let content = self.content;
        let has_content = content.is_some();
        // 单行气泡时戳同行贴右；多行/换行/Markdown/折叠气泡时戳另起底部右对齐一行
        let multiline = !has_content
            && (folded
                || self.syntax == BodySyntax::Markdown
                || self
                    .text
                    .as_ref()
                    .is_some_and(|t| t.contains('\n') || t.chars().count() > 24));
        let body = (content.is_none() && (self.text.is_some() || self.time.is_some())).then(|| {
            let mut text = self.text.clone().unwrap_or_default();
            if folded {
                let keep: Vec<&str> = text.lines().take(C::FOLD_KEEP as usize).collect();
                text = keep.join("\n").into();
            }
            let doc = markdown::doc(&text, self.syntax, cx);
            let paint = Paint {
                raw: &text,
                marks: &self.marks,
                mark_style: HighlightStyle {
                    color: Some(accent),
                    font_weight: Some(weight::MEDIUM),
                    ..Default::default()
                },
                search_query: self.search_query.as_deref(),
                stamp: self
                    .time
                    .clone()
                    .filter(|_| !folded && !multiline)
                    .map(|t| (stamp_text(t, self.read), stamp_placeholder())),
                on_link: self.on_link.clone(),
            };
            col()
                .min_w_0()
                .type_style(style::CHAT)
                .when(self.dim, |d| d.opacity(0.6))
                .children(markdown::paint(&doc, paint, step, cx))
        });
        let fold_row = self.fold.clone().filter(|_| folded).map(|fold_label| {
            div()
                .id("fold")
                .mt_n(C::FOLD_GAP)
                .cursor_pointer()
                .type_style(style::CHAT)
                .text_color(accent)
                .child(StyledText::new(fold_label))
                .on_click(move |_, _, cx| {
                    expanded.update(cx, |v, cx| {
                        *v = true;
                        cx.notify();
                    })
                })
        });
        let stamp = self
            .time
            .clone()
            .map(|t| render_stamp(t, self.read, multiline, step, stamp_color, cx));

        let surface = bubble_surface(self.side, dressed, self.form, colors, self.trace, cx);
        let shimmer = self
            .sending
            .then(|| sending_shimmer(self.side, self.form, cx));

        // ━━━ 外层是一条撑满父宽的竖向泳道：气泡是泳道的交叉轴子项，宽 = min(正文最宽一行, 泳道宽)，按侧贴左或贴右。
        //     气泡若直接做横排 flex 的主轴子项，宽取 max-content 探针；GPUI 的字会拿更早一次窄宽排出的尺寸回答这次探针，
        //     气泡就缩成逐字折行。泳道让任何父级（横排、竖排）都给出确定的宽 ━━━
        let outgoing = self.side == BubbleSide::Outgoing;
        let shell = col()
            .id(self.id)
            .relative()
            .fixed_box()
            .max_w_full()
            .child(surface)
            .children(shimmer)
            .child(
                div()
                    .relative()
                    .min_w_n(B::MIN_WIDTH)
                    .pxy(B::PADDING_H, B::PADDING_V)
                    .text_color(text_color)
                    .child(
                        col()
                            .relative()
                            .min_w_0()
                            .when(has_head, |d| {
                                d.child(head.mb_n(if body.is_some() || has_content {
                                    gap
                                } else {
                                    0.
                                }))
                            })
                            .when_some(body, |d, b| d.child(b))
                            .children(content)
                            .when_some(fold_row, |d, f| d.child(f))
                            .when_some(stamp, |d, s| d.child(s)),
                    ),
            );
        let riding_quote = self
            .quote
            .as_ref()
            .map(|q| render_riding_quote(q, self.on_quote.clone(), cx));
        col_full()
            .fixed_box()
            .map(|d| {
                if outgoing {
                    d.items_end()
                } else {
                    d.items_start()
                }
            })
            .mb_n(bubble_drop(self.form))
            .children(riding_quote)
            .child(shell)
    }
}

#[cfg(test)]
mod tests {
    use super::{BubbleColors, BubbleSide, BubbleTheme, highlight_surface, palette, rgba};
    use crate::chat::bubble::bubble_colors;

    #[test]
    fn quote_highlight_changes_only_the_fill_in_both_themes() {
        for dark in [false, true] {
            let wash = rgba(palette::MENTION_WASH.of(dark)).into();
            for side in [BubbleSide::Incoming, BubbleSide::Outgoing] {
                let base = bubble_colors(side, &BubbleTheme::default(), dark);
                let lit = highlight_surface(base, wash);
                assert_ne!(lit.top, base.top);
                assert_ne!(lit.bottom, base.bottom);
                assert_eq!(
                    BubbleColors {
                        top: base.top,
                        bottom: base.bottom,
                        ..lit
                    },
                    base
                );
            }
        }
    }
}
