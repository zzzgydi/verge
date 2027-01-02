// [INPUT]: 依赖 gpui-kit（Div、Stateful、Styled、ParentElement、InteractiveElement、ElementId、IntoElement、SharedString、App、div、px），foundation::{Tone, name_color（rgb_hsla、sample_gradient_3）, palette, theme::ink, tokens::{role::line, style::TypeStyle}}，primitives::skin 与同级 ext::TwExt。
// [OUTPUT]: 提供可组合布局构造器（row/col/hstack/vstack/col_full/row_full/vstack_full/grow_col/grow_col_gap/grow_row/row_between/row_between_gap/wrap_row/center/center_col/center_sq/spacer）、交互构造器（click_row/click_col/click_center_sq）、发丝线与自动分割列表（hrule/hrule_subtle/hrule_subtle_inset/divided_col）与一行字行构造器（label/muted_label/faint_label/tone_label/trunc_label），以及逐字渐变的名字行 render_gradient_name。
// [POS]: primitives/dsl 的元素构造器切片，被 dsl/mod.rs 原样转出，提供统一布局、交互、发丝分割列表与语义字行构造器。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::foundation::{
    Tone,
    name_color::{rgb_hsla, sample_gradient_3},
    palette as c,
    theme::ink,
    tokens::{role::line, style::TypeStyle},
};
use crate::primitives::skin;

use super::ext::TwExt;

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 3. 布局与交互构造器（Composable Layout & Interactive Constructors）
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 水平居中对齐容器（`div().flex().items_center()`）
#[inline]
pub fn row() -> Div {
    div().flex().items_center()
}

/// 垂直堆叠容器（`div().flex().flex_col()`）
#[inline]
pub fn col() -> Div {
    div().flex().flex_col()
}

/// 带间隔的水平行（`div().flex().items_center().gap(px(gap))`）
#[inline]
pub fn hstack(gap: f32) -> Div {
    div().flex().items_center().gap(px(gap))
}

/// 带间隔的垂直列（`div().flex().flex_col().gap(px(gap))`）
#[inline]
pub fn vstack(gap: f32) -> Div {
    div().flex().flex_col().gap(px(gap))
}

/// 满宽垂直列（`div().flex().flex_col().w_full()`）
#[inline]
pub fn col_full() -> Div {
    div().flex().flex_col().w_full()
}

/// 满宽带间隔水平行（`div().flex().w_full().items_center().gap(px(gap))`）
#[inline]
pub fn row_full(gap: f32) -> Div {
    div().flex().w_full().items_center().gap(px(gap))
}

/// 满宽带间隔垂直列（`div().flex().flex_col().w_full().gap(px(gap))`）
#[inline]
pub fn vstack_full(gap: f32) -> Div {
    div().flex().flex_col().w_full().gap(px(gap))
}

/// 占满剩余空间且可截断的垂直列（`div().flex().flex_col().flex_1().min_w_0()`）
#[inline]
pub fn grow_col() -> Div {
    div().flex().flex_col().flex_1().min_w_0()
}

/// 占满剩余空间且带间隔的垂直列（`div().flex().flex_col().flex_1().min_w_0().gap(px(gap))`）
#[inline]
pub fn grow_col_gap(gap: f32) -> Div {
    div().flex().flex_col().flex_1().min_w_0().gap(px(gap))
}

/// 占满剩余空间且带间隔的水平行（`div().flex().flex_1().min_w_0().items_center().gap(px(gap))`）
#[inline]
pub fn grow_row(gap: f32) -> Div {
    div().flex().flex_1().min_w_0().items_center().gap(px(gap))
}

/// 满宽两端对齐行（`div().flex().w_full().items_center().justify_between()`）
#[inline]
pub fn row_between() -> Div {
    div().flex().w_full().items_center().justify_between()
}

/// 满宽带间隔两端对齐行（`div().flex().w_full().items_center().justify_between().gap(px(gap))`）
#[inline]
pub fn row_between_gap(gap: f32) -> Div {
    div()
        .flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap(px(gap))
}

/// 自动换行水平行（`div().flex().flex_wrap().items_center().gap(px(gap))`）
#[inline]
pub fn wrap_row(gap: f32) -> Div {
    div().flex().flex_wrap().items_center().gap(px(gap))
}

/// 双向居中容器（`div().flex().items_center().justify_center()`）
#[inline]
pub fn center() -> Div {
    div().flex().items_center().justify_center()
}

/// 垂直双向居中容器（`div().flex().flex_col().items_center().justify_center()`）
#[inline]
pub fn center_col() -> Div {
    div().flex().flex_col().items_center().justify_center()
}

/// 固定尺寸不可收缩的双居中正方形（`div().flex().flex_none().items_center().justify_center().size(px(size))`）
#[inline]
pub fn center_sq(size: f32) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
}

/// 弹性占位伸缩器（`div().flex_1()`）
#[inline]
pub fn spacer() -> Div {
    div().flex_1()
}

// ── 交互构造器（Stateful<Div>）──

/// 可点击水平行（带 `ElementId` + 水平居中 + 间隔 + 手型指针）
#[inline]
pub fn click_row(id: impl Into<ElementId>, gap: f32) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(gap))
        .cursor_pointer()
}

/// 可点击垂直列（带 `ElementId` + 垂直堆叠 + 间隔 + 手型指针）
#[inline]
pub fn click_col(id: impl Into<ElementId>, gap: f32) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .gap(px(gap))
        .cursor_pointer()
}

/// 可点击双居中正方形（图标按钮、头像点、圆点指示器）
#[inline]
pub fn click_center_sq(id: impl Into<ElementId>, size: f32) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .cursor_pointer()
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 4. 发丝分割线与自动分割列表（Hairlines & Divided Lists）
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 满宽 1px 极淡水平发丝分割线（hairline-subtle 令牌，设置分组与通知列表分隔用）
#[inline]
pub fn hrule_subtle(cx: &App) -> Div {
    div().h(px(line::HAIRLINE)).w_full().bg(skin::hairline_subtle(cx))
}

/// 带左右缩进的 1px 极淡水平发丝分割线（hairline-subtle 令牌）
#[inline]
pub fn hrule_subtle_inset(inset: f32, cx: &App) -> Div {
    div()
        .mx(px(inset))
        .h(px(line::HAIRLINE))
        .bg(skin::hairline_subtle(cx))
}

/// 满宽 1px 水平发丝分割线
#[inline]
pub fn hrule(cx: &App) -> Div {
    div().h(px(line::HAIRLINE)).w_full().bg(skin::hairline(cx))
}

/// 自动以极淡水平发丝线（hairline-subtle）串联元素的满宽列。
/// `inset == 0.0` 时画满宽 `hrule_subtle`，大于 0 时画左右缩进 `hrule_subtle_inset`。
#[inline]
pub fn divided_col<E: IntoElement>(
    items: impl IntoIterator<Item = E>,
    inset: f32,
    cx: &App,
) -> Div {
    let mut out = col_full();
    for (idx, item) in items.into_iter().enumerate() {
        if idx > 0 {
            out = out.child(if inset == 0. {
                hrule_subtle(cx)
            } else {
                hrule_subtle_inset(inset, cx)
            });
        }
        out = out.child(item);
    }
    out
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 5. 字行构造器（1-Line Typography Constructors）
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 任意语义色文字（一种文字样式 + `Tone`）
#[inline]
pub fn tone_label(text: impl Into<SharedString>, style: TypeStyle, tone: Tone, cx: &App) -> Div {
    div()
        .type_style(style)
        .text_color(ink(tone, cx))
        .child(text.into())
}

/// 主前景文字（`FOREGROUND`）
#[inline]
pub fn label(text: impl Into<SharedString>, style: TypeStyle, cx: &App) -> Div {
    tone_label(text, style, c::FOREGROUND, cx)
}

/// 次级说明文字（`MUTED_FOREGROUND`）
#[inline]
pub fn muted_label(text: impl Into<SharedString>, style: TypeStyle, cx: &App) -> Div {
    tone_label(text, style, c::MUTED_FOREGROUND, cx)
}

/// 轻声元信息文字（`FAINT_FOREGROUND`）
#[inline]
pub fn faint_label(text: impl Into<SharedString>, style: TypeStyle, cx: &App) -> Div {
    tone_label(text, style, c::FAINT_FOREGROUND, cx)
}

/// 单行截断省略语义文字（自动附带 `.min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap()`）
#[inline]
pub fn trunc_label(text: impl Into<SharedString>, style: TypeStyle, tone: Tone, cx: &App) -> Div {
    tone_label(text, style, tone, cx).truncate_line()
}

/// 以 GPUI 原生文字逐字符沿三色渐变平滑渲染 Ultra 名字（无需外部着色器，空格保留等宽不断行）
pub fn render_gradient_name(
    name: &str,
    stops: [[u8; 3]; 3],
    style: TypeStyle,
) -> AnyElement {
    let chars: Vec<char> = name.chars().collect();
    let last = chars.len().saturating_sub(1);
    let spans = chars.into_iter().enumerate().map(|(idx, ch)| {
        let t = if last == 0 {
            0.5
        } else {
            idx as f32 / last as f32
        };
        let color = rgb_hsla(sample_gradient_3(stops, t), 1.0);
        let text = if ch == ' ' {
            "\u{00A0}".to_owned()
        } else {
            ch.to_string()
        };
        div()
            .flex_none()
            .type_style(style)
            .text_color(color)
            .child(text)
    });
    div()
        .flex()
        .items_center()
        .max_w_full()
        .overflow_hidden()
        .children(spans)
        .into_any_element()
}
