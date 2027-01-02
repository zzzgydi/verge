// [INPUT]: 依赖 gpui-kit（gpui 的 Global、StyledText、InteractiveText、HighlightStyle、combine_highlights，component 的 Theme.mono_font_family），primitives::dsl，chat::striped_prose 的 512px 垂直分带与整形缓存（should_stripe、paint_striped_prose），primitives::surface 的 Look（代码块底），foundation::theme 的 ink，foundation::palette 的 BUBBLE_LINK、MUTED、MUTED_FOREGROUND，foundation::tokens 的 chat，foundation::weight 的字重，foundation::typeface 的 BRAND（占位留白钉它），foundation::rules 的 search_ranges（搜索词在排好的字里落在哪）。
// [OUTPUT]: 提供 MarkdownBlock、MarkdownSpan、MarkdownKind、MarkdownBullet、BodySyntax、install_markdown；对 chat 提供 Doc、doc、Paint、paint、Mark、Prose、OnLink、PAD 与 push_stamp（贴末行占位的唯一垫法：细空格 + 字，只计量不画；尾部的 em 空格 PAD 另成一段、钉系统界面字量，随包 Cell Sans 不含 U+2003，级联落到 Menlo 只有 0.6 em）。
// [POS]: chat/的正文排版。iOS Markdown/的 CCMarkdownShape + CCMarkdownAttributed 的同形：形状协议在这里，解析在宿主（im-sdk 的 parse_markdown 与 url_ranges），经 install_markdown 接线座装一次。气泡只调 doc 与 paint。
//        排法照 iOS：块间换一行；标题取 medium 不放大；引用画灰字并带「▎」前缀；列表按深度缩进、项首「•」或「n.」；分隔线是一道「⸻」；行内代码等宽垫 muted 底；网址是五端同一种蓝，可点。代码块例外，自成一块 radius.md 平滑角的 muted 面，等宽、折行。超长段落（> 512px）交给 striped_prose 垂直分带与视口裁剪。
//        解析结果按（正文, 语法）缓存进 Global，两代轮换，滚动不重解析；颜色在绘制时现取，换明暗不失效。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 气泡正文的 Markdown 排版：宿主装解析器，组件只照块与片段的形状画。

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use crate::foundation::weight;
use gpui_kit::component::Theme;
use gpui_kit::*;

use crate::foundation::{
    palette as c,
    rules::search_ranges,
    theme::ink,
    tokens::chat as C,
    typeface,
};
use crate::primitives::{dsl::*, surface::Look};

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 形状：块与片段都不嵌套（与 im-sdk 的 MdBlock、MdSpan 同构，宿主逐字段搬过来）
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 块的种类：段落、标题、代码块、分隔线。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkdownKind {
    /// 段落（含列表项里的字与 HTML 原文）。
    Paragraph,
    /// 标题：气泡里只取 medium，不放大。
    Heading,
    /// 围栏或缩进代码块。
    CodeBlock,
    /// 分隔线。
    Rule,
}

/// 列表项的记号：只挂在一项的第一块上。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkdownBullet {
    /// 无序项「•」。
    Unordered,
    /// 有序项「n.」。
    Ordered(u64),
}

/// 一段同样式的字：样式是几个开关，换行就是 text 里的 `\n`。
#[derive(Clone, Debug, Default)]
pub struct MarkdownSpan {
    /// 字。
    pub text: String,
    /// 粗体（画成 medium）。
    pub strong: bool,
    /// 斜体。
    pub emphasis: bool,
    /// 删除线。
    pub strike: bool,
    /// 行内代码。
    pub code: bool,
    /// 链接的去处；图片也按链接给（字是替代文字），自动认出的网址同样落在这里。
    pub link: Option<SharedString>,
}

/// 一个叶子块：种类、引用层数、列表深度与记号、片段。
#[derive(Clone, Debug)]
pub struct MarkdownBlock {
    /// 种类。
    pub kind: MarkdownKind,
    /// 引用的层数，0 是不在引用里。
    pub quote: u32,
    /// 列表的层数，0 是不在列表里。
    pub list_depth: u32,
    /// 列表项记号，只在一项的第一块上。
    pub bullet: Option<MarkdownBullet>,
    /// 片段。
    pub spans: Vec<MarkdownSpan>,
}

/// 正文按什么语法读：对方的话是 Markdown，本人的话是原文（只认网址）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum BodySyntax {
    /// 原文：一段字，只把网址认成链接。
    #[default]
    Plain,
    /// Markdown。
    Markdown,
}

/// 解析器接线座：宿主启动时装一次（解析只在宿主的内核里）。没装时一律按原文画、不认链接。
pub fn install_markdown(
    cx: &mut App,
    parse: impl Fn(&str, BodySyntax) -> Vec<MarkdownBlock> + 'static,
) {
    cx.set_global(Docs {
        parse: Some(Rc::new(parse)),
        hot: HashMap::new(),
        cold: HashMap::new(),
    });
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 缓存：两代轮换的表，热表满了整张降成冷表；命中冷表的提回热表
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 热表的容量：一屏消息的数倍
const HOT: usize = 512;

type Key = (SharedString, BodySyntax);
type Parser = Rc<dyn Fn(&str, BodySyntax) -> Vec<MarkdownBlock>>;
/// 点链接的回调：给出去处
pub(super) type OnLink = Rc<dyn Fn(&str, &mut Window, &mut App)>;

#[derive(Default)]
struct Docs {
    parse: Option<Parser>,
    hot: HashMap<Key, Rc<Doc>>,
    cold: HashMap<Key, Rc<Doc>>,
}

impl Global for Docs {}

/// 一段正文排好的样子（与明暗无关）：成段的字与代码块交替
pub(super) fn doc(text: &SharedString, syntax: BodySyntax, cx: &mut App) -> Rc<Doc> {
    let docs = cx.default_global::<Docs>();
    let key = (text.clone(), syntax);
    if let Some(d) = docs.hot.get(&key) {
        return d.clone();
    }
    let d = match docs.cold.remove(&key) {
        Some(d) => d,
        None => Rc::new(match &docs.parse {
            Some(parse) => Doc::build(&parse(text, syntax)),
            None => Doc::plain(text),
        }),
    };
    if docs.hot.len() >= HOT {
        docs.cold = std::mem::take(&mut docs.hot);
    }
    docs.hot.insert(key, d.clone());
    d
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 排好的样子：块按 iOS 的排法压平成字与样式位
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Mark {
    pub(super) strong: bool,
    pub(super) emphasis: bool,
    pub(super) strike: bool,
    pub(super) code: bool,
    pub(super) link: bool,
    pub(super) muted: bool,
}

/// 成段的字：一个 StyledText（超过 512px 时由 striped_prose 垂直分带）；runs 是样式位，links 是可点的区间与去处
#[derive(Default)]
pub(super) struct Prose {
    pub(super) text: String,
    pub(super) runs: Vec<(Range<usize>, Mark)>,
    pub(super) links: Vec<(Range<usize>, SharedString)>,
}

impl Prose {
    fn push(&mut self, s: &str, mark: Mark, link: Option<&SharedString>) {
        if s.is_empty() {
            return;
        }
        let range = self.text.len()..self.text.len() + s.len();
        self.text.push_str(s);
        if let Some(url) = link {
            self.links.push((range.clone(), url.clone()));
        }
        if mark != Mark::default() {
            self.runs.push((range, mark));
        }
    }
}

pub(super) enum Piece {
    Prose(Prose),
    Code(SharedString),
}

pub(super) struct Doc {
    pieces: Vec<Piece>,
}

impl Doc {
    fn plain(text: &str) -> Self {
        let mut p = Prose::default();
        p.push(text, Mark::default(), None);
        Self {
            pieces: vec![Piece::Prose(p)],
        }
    }

    fn build(blocks: &[MarkdownBlock]) -> Self {
        let muted = Mark {
            muted: true,
            ..Default::default()
        };
        let mut pieces = Vec::new();
        let mut prose: Option<Prose> = None;
        for b in blocks {
            if b.kind == MarkdownKind::CodeBlock {
                pieces.extend(prose.take().map(Piece::Prose));
                pieces.push(Piece::Code(
                    b.spans
                        .iter()
                        .map(|s| s.text.as_str())
                        .collect::<String>()
                        .into(),
                ));
                continue;
            }
            let p = match &mut prose {
                Some(p) => {
                    p.text.push('\n');
                    p
                }
                None => prose.insert(Prose::default()),
            };
            p.push(&prefix(b), muted, None);
            if b.kind == MarkdownKind::Rule {
                p.push("⸻", muted, None);
                continue;
            }
            for s in &b.spans {
                let mark = Mark {
                    strong: s.strong || b.kind == MarkdownKind::Heading,
                    emphasis: s.emphasis,
                    strike: s.strike,
                    code: s.code,
                    link: s.link.is_some(),
                    muted: b.quote > 0,
                };
                p.push(&s.text, mark, s.link.as_ref());
            }
        }
        pieces.extend(prose.map(Piece::Prose));
        Self { pieces }
    }
}

/// 行首前缀：每层引用一道竖线；列表按深度缩进，一项的第一块带「•」或「n.」，同项的后续块只缩进（iOS CCMarkdownBlock.prefix 同式）
fn prefix(b: &MarkdownBlock) -> String {
    let mut out = "▎".repeat(b.quote as usize);
    if !out.is_empty() {
        out.push(' ');
    }
    if b.list_depth == 0 {
        return out;
    }
    out.push_str(&"    ".repeat(b.list_depth as usize - 1));
    match b.bullet {
        Some(MarkdownBullet::Unordered) => out.push_str("• "),
        Some(MarkdownBullet::Ordered(n)) => out.push_str(&format!("{n}. ")),
        None => out.push_str("    "),
    }
    out
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 绘制：样式位现取颜色；@ 区间按原文那段字在排好的字里顺序找；时间占位垫在末段之后
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 占位的留白字：em 空格。随包的 Cell Sans 不含该字形，CoreText 级联落到 Menlo 只有 0.6 em
pub(super) const PAD: char = '\u{2003}';

/// 把贴末行的占位垫到 text 尾：一枚细空格 + t，整段只计量不画字（placeholder）。
/// t 尾的 PAD 另成一段、钉在系统界面字上量（SF 的 em 空格 CoreText 实测约 0.99 em，14 px 下 13.85；Segoe UI 未实测），换了界面字留白也不缩。
/// 交回高亮段与字族覆写段，调用方并进各自的表（都在 text 尾，表仍有序）
pub(super) fn push_stamp(
    text: &mut String,
    t: &str,
    placeholder: HighlightStyle,
) -> (
    Vec<(Range<usize>, HighlightStyle)>,
    Option<(Range<usize>, SharedString)>,
) {
    let from = text.len();
    text.push('\u{2009}');
    let lead = t.trim_end_matches(PAD);
    text.push_str(lead);
    let mid = text.len();
    text.push_str(&t[lead.len()..]);
    let mut spans = vec![(from..mid, placeholder)];
    let pad = (mid < text.len()).then(|| {
        spans.push((mid..text.len(), placeholder));
        (mid..text.len(), SharedString::new_static(typeface::BRAND))
    });
    (spans, pad)
}

/// 一次绘制的参数：@ 的高亮、搜索关键词黄底高亮、贴末行的时间占位、点链接的回调
pub(super) struct Paint<'a> {
    pub raw: &'a str,
    pub marks: &'a [Range<usize>],
    pub mark_style: HighlightStyle,
    pub search_query: Option<&'a str>,
    pub stamp: Option<(SharedString, HighlightStyle)>,
    pub on_link: Option<OnLink>,
}

/// 把排好的样子画成一列：成段的字是（可点链接的）StyledText，代码块是平滑圆角的 muted 面
pub(super) fn paint(doc: &Doc, p: Paint<'_>, line: f32, cx: &App) -> Vec<AnyElement> {
    let mono = Theme::global(cx).mono_font_family.clone();
    let (muted_fg, code_bg) = (ink(c::MUTED_FOREGROUND, cx), ink(c::MUTED, cx));
    let link = ink(c::BUBBLE_LINK, cx);
    let search_style = HighlightStyle {
        background_color: Some(ink(c::SOL_PALE, cx)),
        color: Some(ink(c::SOL_INK, cx)),
        ..Default::default()
    };
    let style = |m: &Mark| HighlightStyle {
        color: if m.link {
            Some(link)
        } else if m.muted {
            Some(muted_fg)
        } else {
            None
        },
        font_weight: m.strong.then_some(weight::MEDIUM),
        font_style: m.emphasis.then_some(FontStyle::Italic),
        background_color: m.code.then_some(code_bg),
        underline: None,
        strikethrough: m.strike.then(|| StrikethroughStyle {
            thickness: px(1.),
            color: None,
        }),
        fade_out: None,
    };

    // @ 区间：原文里的那段字，依次在各段排好的字里往后找
    let mut found: Vec<Vec<Range<usize>>> = doc.pieces.iter().map(|_| Vec::new()).collect();
    let mut cursor = (0, 0);
    for r in p.marks.iter().filter(|r| {
        r.end <= p.raw.len() && p.raw.is_char_boundary(r.start) && p.raw.is_char_boundary(r.end)
    }) {
        let needle = &p.raw[r.clone()];
        while cursor.0 < doc.pieces.len() {
            if let Piece::Prose(prose) = &doc.pieces[cursor.0]
                && let Some(i) = prose.text[cursor.1..].find(needle)
            {
                let start = cursor.1 + i;
                found[cursor.0].push(start..start + needle.len());
                cursor.1 = start + needle.len();
                break;
            }
            cursor = (cursor.0 + 1, 0);
        }
    }

    let last = doc.pieces.len().saturating_sub(1);
    let ends_in_code = !matches!(doc.pieces.last(), Some(Piece::Prose(_)));
    let mut out: Vec<AnyElement> = Vec::with_capacity(doc.pieces.len() + 1);
    let prose_el = |ix: usize,
                    prose: Option<&Prose>,
                    stamp: Option<&(SharedString, HighlightStyle)>|
     -> AnyElement {
        let mut text = prose.map(|x| x.text.clone()).unwrap_or_default();
        let mut tail: Vec<(Range<usize>, HighlightStyle)> = found
            .get(ix)
            .into_iter()
            .flatten()
            .map(|r| (r.clone(), p.mark_style))
            .collect();
        let search_spans: Vec<(Range<usize>, HighlightStyle)> = p
            .search_query
            .map(|q| {
                search_ranges(&text, q)
                    .into_iter()
                    .map(|r| (r, search_style))
                    .collect()
            })
            .unwrap_or_default();
        let selectable_len = text.len();
        let mut pad = None;
        if let Some((t, placeholder)) = stamp {
            let (spans, family) = push_stamp(&mut text, t, *placeholder);
            tail.extend(spans);
            pad = family;
        }
        let runs = prose
            .map(|x| {
                x.runs
                    .iter()
                    .map(|(r, m)| (r.clone(), style(m)))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let combined: Vec<(Range<usize>, HighlightStyle)> = if search_spans.is_empty() {
            combine_highlights(runs, tail).collect()
        } else {
            let base: Vec<(Range<usize>, HighlightStyle)> = combine_highlights(runs, tail).collect();
            combine_highlights(base, search_spans).collect()
        };
        let codes: Vec<(Range<usize>, SharedString)> = prose
            .map(|x| {
                x.runs
                    .iter()
                    .filter(|(_, m)| m.code)
                    .map(|(r, _)| (r.clone(), mono.clone()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
            .into_iter()
            .chain(pad)
            .collect::<Vec<_>>();
        let raw_shared: SharedString = text.clone().into();
        let styled = StyledText::new(text)
            .with_highlights(combined)
            .with_font_family_overrides(codes);
        let links = prose.map(|x| x.links.clone()).unwrap_or_default();
        let owner = super::selectable::owner_id(ix, &raw_shared);
        super::selectable::SelectableText::new(
            owner,
            styled,
            raw_shared,
            selectable_len,
            links,
            p.on_link.clone(),
        )
        .into_any_element()
    };
    for (ix, piece) in doc.pieces.iter().enumerate() {
        match piece {
            Piece::Prose(prose) => {
                let piece_stamp = p.stamp.as_ref().filter(|_| ix == last);
                if super::striped_prose::should_stripe(&prose.text, line) {
                    let piece_marks = found.get(ix).map(Vec::as_slice).unwrap_or(&[]);
                    out.extend(super::striped_prose::paint_striped_prose(
                        ix,
                        prose,
                        piece_marks,
                        p.mark_style,
                        piece_stamp,
                        p.on_link.clone(),
                        &mono,
                        line,
                        &style,
                    ));
                } else {
                    out.push(prose_el(ix, Some(prose), piece_stamp));
                }
            }
            Piece::Code(code) => out.push(
                div()
                    .my_n(C::QUOTE_GAP)
                    .pxy(C::REPLY_GAP, C::QUOTE_PAD_V)
                    .font_family(mono.clone())
                    .type_style(style::LABEL)
                    .squircle_look(
                        crate::foundation::tokens::radius::MD,
                        Look::new().fill(code_bg),
                    )
                    .child(code.clone())
                    .into_any_element(),
            ),
        }
    }
    // 末块是代码块（或正文空）时，时间占位自成一行（web 的「最后一块不是段落」同一结果）
    if ends_in_code && let Some(stamp) = p.stamp.as_ref() {
        out.push(prose_el(usize::MAX, None, Some(stamp)));
    }
    out
}
