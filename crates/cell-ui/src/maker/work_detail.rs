// [INPUT]: 依赖 std::ops::Range，gpui-kit（div、StyledText、HighlightStyle、Hsla、Rgba、SharedString、AnyElement），components::paper::{inset_well, ledger_row}，components::scroll::ScrollBody，foundation::palette（ANSI_* · FOREGROUND · MUTED_FOREGROUND · FAINT_FOREGROUND · SUCCESS · DESTRUCTIVE · SIDEBAR_CARD），foundation::theme::{ink, ink_alpha}，foundation::tokens::{self, role::maker as MK}，foundation::weight，primitives::dsl。
// [OUTPUT]: 提供 parse_ansi（SGR 16 色与 24-bit 真彩高亮、加粗、复位、\r 进度条覆写与 CSI/OSC 剥离）、render_output_well（带命令/工作目录/嵌套滚动与行数的输出凹面）与 DiffKind / DiffLine / render_diff（双栏 32pt 行号槽 + 0.10 绿红洗底的代码差异视图）。
// [POS]: maker/ 的工作票详情渲染原语，照 CellCode agent/shell.rs 与 agent/diff.rs 1:1 移植。纯数据与回调，文案由调用方传入。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::ops::Range;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::paper;
use crate::components::scroll::ScrollBody;
use crate::foundation::{
    Tone, palette as c,
    theme::{ink, ink_alpha},
    tokens::{self, role::maker as MK},
    weight,
};
use crate::primitives::dsl::*;

const ANSI_TABLE: [Tone; 16] = [
    c::ANSI_BLACK,
    c::ANSI_RED,
    c::ANSI_GREEN,
    c::ANSI_YELLOW,
    c::ANSI_BLUE,
    c::ANSI_MAGENTA,
    c::ANSI_CYAN,
    c::ANSI_WHITE,
    c::ANSI_BRIGHT_BLACK,
    c::ANSI_BRIGHT_RED,
    c::ANSI_BRIGHT_GREEN,
    c::ANSI_BRIGHT_YELLOW,
    c::ANSI_BRIGHT_BLUE,
    c::ANSI_BRIGHT_MAGENTA,
    c::ANSI_BRIGHT_CYAN,
    c::ANSI_BRIGHT_WHITE,
];

#[derive(Clone, Copy, Default, PartialEq)]
struct AnsiPen {
    fg: Option<Hsla>,
    bold: bool,
}

impl AnsiPen {
    fn style(self) -> Option<HighlightStyle> {
        (self != AnsiPen::default()).then(|| HighlightStyle {
            color: self.fg,
            font_weight: self.bold.then(|| weight::MEDIUM),
            ..Default::default()
        })
    }

    fn apply(&mut self, params: &str, cx: &App) {
        let mut it = params.split(';').map(|s| s.parse::<u32>().unwrap_or(0));
        while let Some(n) = it.next() {
            match n {
                0 => *self = AnsiPen::default(),
                1 => self.bold = true,
                22 => self.bold = false,
                30..=37 => self.fg = Some(ink(ANSI_TABLE[(n - 30) as usize], cx)),
                90..=97 => self.fg = Some(ink(ANSI_TABLE[(n - 90 + 8) as usize], cx)),
                39 => self.fg = None,
                38 => match it.next() {
                    Some(5) => {
                        self.fg = it
                            .next()
                            .filter(|&k| k < 16)
                            .map(|k| ink(ANSI_TABLE[k as usize], cx));
                    }
                    Some(2) => {
                        let r = it.next().unwrap_or(0).min(255) as f32 / 255.0;
                        let g = it.next().unwrap_or(0).min(255) as f32 / 255.0;
                        let b = it.next().unwrap_or(0).min(255) as f32 / 255.0;
                        self.fg = Some(Rgba { r, g, b, a: 1.0 }.into());
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }
}

/// ANSI SGR 解析（照 CellCode agent/shell.rs::ansi）：
/// 前景 16 色与真彩、加粗与复位生成 HighlightStyle，其余 CSI/OSC 剥离，行内 `\r` 仅保留末段进度条。
pub fn parse_ansi(raw: &str, cx: &App) -> (String, Vec<(Range<usize>, HighlightStyle)>) {
    let mut out = String::with_capacity(raw.len());
    let mut runs = Vec::new();
    let mut pen = AnsiPen::default();
    let mut from = 0usize;

    let close = |out: &str,
                 from: &mut usize,
                 pen: AnsiPen,
                 runs: &mut Vec<(Range<usize>, HighlightStyle)>| {
        if let Some(style) = pen.style()
            && out.len() > *from
        {
            runs.push((*from..out.len(), style));
        }
        *from = out.len();
    };

    for (k, line) in raw.split('\n').enumerate() {
        if k > 0 {
            out.push('\n');
        }
        let line = line.strip_suffix('\r').unwrap_or(line);
        let line = line.rsplit_once('\r').map_or(line, |(_, last)| last);
        let mut chars = line.chars().peekable();
        while let Some(ch) = chars.next() {
            match ch {
                '\x1b' => match chars.next() {
                    Some('[') => {
                        let mut params = String::new();
                        let mut last = None;
                        for ch_in in chars.by_ref() {
                            if ('\x40'..='\x7e').contains(&ch_in) {
                                last = Some(ch_in);
                                break;
                            }
                            params.push(ch_in);
                        }
                        if last == Some('m') {
                            close(&out, &mut from, pen, &mut runs);
                            pen.apply(&params, cx);
                        }
                    }
                    Some(']') => {
                        while let Some(ch_in) = chars.next() {
                            if ch_in == '\x07'
                                || (ch_in == '\x1b' && chars.next_if_eq(&'\\').is_some())
                            {
                                break;
                            }
                        }
                    }
                    _ => {}
                },
                '\t' => out.push_str("    "),
                ch_in if ch_in.is_control() => {}
                ch_in => out.push(ch_in),
            }
        }
    }
    close(&out, &mut from, pen, &mut runs);
    (out, runs)
}

/// 命令与工具输出凹面（带可选工作目录、命令行、ANSI 高亮输出、最大高 TOOL_DETAIL_MAX 嵌套软边滚动）
pub fn render_output_well(
    id: impl Into<ElementId>,
    cwd: Option<SharedString>,
    command: Option<SharedString>,
    output: &str,
    empty_hint: Option<SharedString>,
    failed: bool,
    cx: &App,
) -> AnyElement {
    let id = id.into();
    let well_bg = ink(c::SIDEBAR_CARD, cx);
    let body_el = if output.is_empty() {
        div()
            .type_style(style::CHAT)
            .faint_fg(cx)
            .when_some(empty_hint, |d, hint| d.child(hint))
            .into_any_element()
    } else {
        let (clean, runs) = parse_ansi(output, cx);
        let styled = StyledText::new(SharedString::from(clean)).with_highlights(runs);
        ScrollBody::new(ElementId::from((id, "well-scroll")))
            .bar()
            .rims(well_bg)
            .w_full()
            .max_h_n(MK::TOOL_DETAIL_MAX)
            .child(
                div()
                    .w_full()
                    .mono()
                    .type_style(style::NOTE)
                    .muted_fg(cx)
                    .child(styled),
            )
            .into_any_element()
    };

    paper::inset_well(failed, cx)
        .when_some(cwd, |d, dir| d.child(paper::ledger_row("cwd", dir, cx)))
        .when_some(command, |d, cmd| {
            d.child(div().w_full().mono().type_style(style::NOTE).fg(cx).child(cmd))
        })
        .child(body_el)
        .into_any_element()
}

/// 代码差异行类型
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffKind {
    Context,
    Added,
    Removed,
}

/// 一行代码差异数据（旧行号、新行号、文本与增删类型）
#[derive(Clone, Debug)]
pub struct DiffLine {
    pub old_no: Option<u32>,
    pub new_no: Option<u32>,
    pub kind: DiffKind,
    pub text: SharedString,
}

/// 双栏行号槽差异视图（照 CellCode agent/diff.rs：32pt 行号槽 + 0.10 绿/红洗底）
pub fn render_diff(id: impl Into<ElementId>, lines: &[DiffLine], cx: &App) -> AnyElement {
    let add_wash = ink_alpha(c::SUCCESS, MK::DIFF_WASH, cx);
    let del_wash = ink_alpha(c::DESTRUCTIVE, MK::DIFF_WASH, cx);
    let add_ink = ink(c::SUCCESS, cx);
    let del_ink = ink(c::DESTRUCTIVE, cx);
    let ctx_ink = ink(c::MUTED_FOREGROUND, cx);
    let gutter_ink = ink(c::FAINT_FOREGROUND, cx);

    let rows = lines.iter().map(|line| {
        let (bg, marker, text_col) = match line.kind {
            DiffKind::Added => (Some(add_wash), "+", add_ink),
            DiffKind::Removed => (Some(del_wash), "−", del_ink),
            DiffKind::Context => (None, " ", ctx_ink),
        };
        let old_s = line.old_no.map_or_else(String::new, |n| n.to_string());
        let new_s = line.new_no.map_or_else(String::new, |n| n.to_string());
        div()
            .w_full()
            .flex()
            .items_start()
            .when_some(bg, |d, fill| d.bg(fill))
            .mono()
            .type_style(style::NOTE.tabular())
            .child(
                div()
                    .fixed_box()
                    .w_n(MK::DIFF_GUTTER)
                    .pr_n(tokens::space::_4)
                    .text_right()
                    .text_color(gutter_ink)
                    .child(old_s),
            )
            .child(
                div()
                    .fixed_box()
                    .w_n(MK::DIFF_GUTTER)
                    .pr_n(tokens::space::_6)
                    .text_right()
                    .text_color(gutter_ink)
                    .child(new_s),
            )
            .child(div().fixed_box().w_n(tokens::space::_12).text_color(text_col).child(marker))
            .child(div().grow().text_color(text_col).child(line.text.clone()))
    });

    let well_bg = ink(c::SIDEBAR_CARD, cx);
    let list = ScrollBody::new(ElementId::from((id.into(), "diff-scroll")))
        .bar()
        .rims(well_bg)
        .w_full()
        .max_h_n(MK::TOOL_DETAIL_MAX)
        .child(col_full().children(rows));

    paper::inset_well(false, cx).child(list).into_any_element()
}
