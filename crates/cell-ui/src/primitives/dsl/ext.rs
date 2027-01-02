// [INPUT]: 依赖 gpui-kit（Styled、FontWeight、SharedString、App、px、relative），foundation::{Tone, palette, theme::{ink, ink_alpha}, tokens::{role::line, style}, typeface}，primitives::{skin, surface::{Look, Rounding, Surface, SurfaceExt}}。
// [OUTPUT]: 提供 Tailwind-for-GPUI 零开销链式扩展 trait：TwExt（数值间距、尺寸弹性、文字样式 type_style、图形里的字 drawn_type、语义文字色/背景底、发丝边）与 TwSurfaceExt（GPU 超椭圆/胶囊面快捷修饰）；给 TypeStyle 添 in_line（行框随宿主）。
// [POS]: primitives/dsl 的链式原子修饰切片，被 dsl/mod.rs 原样转出，与 builders.rs 严格按「扩展 trait / 构造器」正交切分，零运行时开销。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::foundation::{
    Tone, palette as c,
    theme::{ink, ink_alpha},
    tokens::{
        role::line,
        style::{self, TypeStyle},
    },
    typeface,
};
use crate::primitives::{
    skin,
    surface::{Look, Rounding, Surface, SurfaceExt},
};

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 1. TwExt：Tailwind 原子风格链式扩展（覆盖 Div、Stateful<Div>、Surface<E> 等一切 Styled）
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// Tailwind-for-GPUI 原子修饰扩展：免除 `px(...)` 嵌套样板，直连 Cell 令牌与语义色。
pub trait TwExt: Styled + Sized {
    // ── 内边距（Padding）──

    /// 四边等距内边距（等价 `.p(px(v))`）
    #[inline]
    fn p_n(self, v: f32) -> Self {
        self.p(px(v))
    }

    /// 水平内边距（等价 `.px(px(x))`）
    #[inline]
    fn px_n(self, x: f32) -> Self {
        self.px(px(x))
    }

    /// 垂直内边距（等价 `.py(px(y))`）
    #[inline]
    fn py_n(self, y: f32) -> Self {
        self.py(px(y))
    }

    /// 水平与垂直内边距一次写齐（等价 `.px(px(x)).py(px(y))`）
    #[inline]
    fn pxy(self, x: f32, y: f32) -> Self {
        self.px(px(x)).py(px(y))
    }

    /// 上内边距（等价 `.pt(px(v))`）
    #[inline]
    fn pt_n(self, v: f32) -> Self {
        self.pt(px(v))
    }

    /// 下内边距（等价 `.pb(px(v))`）
    #[inline]
    fn pb_n(self, v: f32) -> Self {
        self.pb(px(v))
    }

    /// 左内边距（等价 `.pl(px(v))`）
    #[inline]
    fn pl_n(self, v: f32) -> Self {
        self.pl(px(v))
    }

    /// 右内边距（等价 `.pr(px(v))`）
    #[inline]
    fn pr_n(self, v: f32) -> Self {
        self.pr(px(v))
    }

    /// 上下独立内边距（等价 `.pt(px(top)).pb(px(bottom))`）
    #[inline]
    fn ptb(self, top: f32, bottom: f32) -> Self {
        self.pt(px(top)).pb(px(bottom))
    }

    // ── 外边距（Margin）──

    /// 四边等距外边距（等价 `.m(px(v))`）
    #[inline]
    fn m_n(self, v: f32) -> Self {
        self.m(px(v))
    }

    /// 水平外边距（等价 `.mx(px(x))`）
    #[inline]
    fn mx_n(self, x: f32) -> Self {
        self.mx(px(x))
    }

    /// 垂直外边距（等价 `.my(px(y))`）
    #[inline]
    fn my_n(self, y: f32) -> Self {
        self.my(px(y))
    }

    /// 上外边距（等价 `.mt(px(v))`）
    #[inline]
    fn mt_n(self, v: f32) -> Self {
        self.mt(px(v))
    }

    /// 下外边距（等价 `.mb(px(v))`）
    #[inline]
    fn mb_n(self, v: f32) -> Self {
        self.mb(px(v))
    }

    /// 左外边距（等价 `.ml(px(v))`）
    #[inline]
    fn ml_n(self, v: f32) -> Self {
        self.ml(px(v))
    }

    /// 右外边距（等价 `.mr(px(v))`）
    #[inline]
    fn mr_n(self, v: f32) -> Self {
        self.mr(px(v))
    }

    // ── 间隔（Gap）──

    /// 弹性间隔（等价 `.gap(px(v))`）
    #[inline]
    fn gap_n(self, v: f32) -> Self {
        self.gap(px(v))
    }

    /// 水平间隔（等价 `.gap_x(px(v))`）
    #[inline]
    fn gap_x_n(self, v: f32) -> Self {
        self.gap_x(px(v))
    }

    /// 垂直间隔（等价 `.gap_y(px(v))`）
    #[inline]
    fn gap_y_n(self, v: f32) -> Self {
        self.gap_y(px(v))
    }

    // ── 尺寸、弹性与单行裁切（Sizing · Flex · Clip）──

    /// 固定宽（等价 `.w(px(w))`）
    #[inline]
    fn w_n(self, w: f32) -> Self {
        self.w(px(w))
    }

    /// 固定高（等价 `.h(px(h))`）
    #[inline]
    fn h_n(self, h: f32) -> Self {
        self.h(px(h))
    }

    /// 固定不可收缩正方形（等价 `.flex_none().size(px(s))`）
    #[inline]
    fn sq(self, s: f32) -> Self {
        self.flex_none().size(px(s))
    }

    /// 固定宽高（等价 `.w(px(w)).h(px(h))`）
    #[inline]
    fn wh(self, w: f32, h: f32) -> Self {
        self.w(px(w)).h(px(h))
    }

    /// 最小宽（等价 `.min_w(px(w))`）
    #[inline]
    fn min_w_n(self, w: f32) -> Self {
        self.min_w(px(w))
    }

    /// 最大宽（等价 `.max_w(px(w))`）
    #[inline]
    fn max_w_n(self, w: f32) -> Self {
        self.max_w(px(w))
    }

    /// 最小高（等价 `.min_h(px(h))`）
    #[inline]
    fn min_h_n(self, h: f32) -> Self {
        self.min_h(px(h))
    }

    /// 最大高（等价 `.max_h(px(h))`）
    #[inline]
    fn max_h_n(self, h: f32) -> Self {
        self.max_h(px(h))
    }

    /// 弹性占满且允许内部截断（等价 `.flex_1().min_w_0()`）
    #[inline]
    fn grow(self) -> Self {
        self.flex_1().min_w_0()
    }

    /// 禁止压缩（等价 `.flex_shrink_0()`）
    #[inline]
    fn shrink0(self) -> Self {
        self.flex_shrink_0()
    }

    /// 固定尺寸不可伸不可缩（等价 `.flex_none()`）
    #[inline]
    fn fixed_box(self) -> Self {
        self.flex_none()
    }

    /// 水平与垂直双居中（等价 `.flex().items_center().justify_center()`）
    #[inline]
    fn centered(self) -> Self {
        self.flex().items_center().justify_center()
    }

    /// 弹性容器内的单行省略裁切（等价 `.min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap()`）
    #[inline]
    fn truncate_line(self) -> Self {
        self.min_w_0()
            .overflow_hidden()
            .text_ellipsis()
            .whitespace_nowrap()
    }

    /// 纯色正圆/胶囊圆角（仅限无影无裁切纯色块；带裁切或描边/阴影的面走 `TwSurfaceExt`）
    #[inline]
    fn round_full(self) -> Self {
        self.rounded_full()
    }

    // ── 文字样式（tokens::style：一个名字定下字号、行高、字重、小字字形与等宽数字）──

    /// 穿一种文字样式。全端的字只经这里定号，调用处不单写字号、行高或字重
    #[inline]
    fn type_style(self, style: TypeStyle) -> Self {
        self.text_size(px(style.size))
            .line_height(px(style.line))
            .font_weight(FontWeight(style.weight))
            .font_features(typeface::features(style.small, style.digits))
    }

    /// 图形里的字（头像首字母、文件纸角标）：字号随图形边长算出，不属文字样式；medium，行框由图形给
    #[inline]
    fn drawn_type(self, size: f32, line: f32) -> Self {
        self.type_style(TypeStyle {
            size,
            line,
            ..style::CAPTION_MEDIUM
        })
    }

    /// 等宽字族（随包 `Google Sans Code`，零堆分配）
    #[inline]
    fn mono(self) -> Self {
        self.font_family(SharedString::new_static(typeface::MONO))
    }

    // ── Cell 语义文字色（严格经 theme::ink 取明暗）──

    /// 主前景色（`palette::FOREGROUND`）
    #[inline]
    fn fg(self, cx: &App) -> Self {
        self.text_color(ink(c::FOREGROUND, cx))
    }

    /// 次级文字色（`palette::MUTED_FOREGROUND`）
    #[inline]
    fn muted_fg(self, cx: &App) -> Self {
        self.text_color(ink(c::MUTED_FOREGROUND, cx))
    }

    /// 轻声文字色（`palette::FAINT_FOREGROUND`）
    #[inline]
    fn faint_fg(self, cx: &App) -> Self {
        self.text_color(ink(c::FAINT_FOREGROUND, cx))
    }

    /// 极弱提示文字色（`palette::WHISPER_FOREGROUND`）
    #[inline]
    fn whisper_fg(self, cx: &App) -> Self {
        self.text_color(ink(c::WHISPER_FOREGROUND, cx))
    }

    /// 主按钮反相前景（`palette::PRIMARY_FOREGROUND`）
    #[inline]
    fn primary_fg(self, cx: &App) -> Self {
        self.text_color(ink(c::PRIMARY_FOREGROUND, cx))
    }

    /// 危险语义文字色（`palette::DESTRUCTIVE`）
    #[inline]
    fn destructive_fg(self, cx: &App) -> Self {
        self.text_color(ink(c::DESTRUCTIVE, cx))
    }

    /// 任意语义色文字（等价 `.text_color(ink(tone, cx))`）
    #[inline]
    fn tone_fg(self, tone: Tone, cx: &App) -> Self {
        self.text_color(ink(tone, cx))
    }

    // ── Cell 语义背景底（严格经 theme::ink 取明暗）──

    /// 画布底（`palette::BACKGROUND`）
    #[inline]
    fn bg_canvas(self, cx: &App) -> Self {
        self.bg(ink(c::BACKGROUND, cx))
    }

    /// 面板底（`palette::PANEL`）
    #[inline]
    fn bg_panel(self, cx: &App) -> Self {
        self.bg(ink(c::PANEL, cx))
    }

    /// 次级栏底（`palette::PANE`）
    #[inline]
    fn bg_pane(self, cx: &App) -> Self {
        self.bg(ink(c::PANE, cx))
    }

    /// 卡片底（`palette::CARD`）
    #[inline]
    fn bg_card(self, cx: &App) -> Self {
        self.bg(ink(c::CARD, cx))
    }

    /// 柔和色阶底（`palette::MUTED`）
    #[inline]
    fn bg_muted(self, cx: &App) -> Self {
        self.bg(ink(c::MUTED, cx))
    }

    /// 任意语义色底（等价 `.bg(ink(tone, cx))`）
    #[inline]
    fn bg_tone(self, tone: Tone, cx: &App) -> Self {
        self.bg(ink(tone, cx))
    }

    /// 任意语义色带透明度底（等价 `.bg(ink_alpha(tone, alpha, cx))`）
    #[inline]
    fn bg_tone_alpha(self, tone: Tone, alpha: f32, cx: &App) -> Self {
        self.bg(ink_alpha(tone, alpha, cx))
    }

    // ── 发丝边（1px 语义发丝线，等价 `.border_*_1().border_color(skin::hairline(cx))`）──

    /// 四周 1px 发丝边
    #[inline]
    fn hairline_border(self, cx: &App) -> Self {
        self.border_1().border_color(skin::hairline(cx))
    }

    /// 底沿 1px 发丝边
    #[inline]
    fn hairline_b(self, cx: &App) -> Self {
        self.border_b_1().border_color(skin::hairline(cx))
    }

    /// 顶沿 1px 发丝边
    #[inline]
    fn hairline_t(self, cx: &App) -> Self {
        self.border_t_1().border_color(skin::hairline(cx))
    }

    /// 左沿 1px 发丝边
    #[inline]
    fn hairline_l(self, cx: &App) -> Self {
        self.border_l_1().border_color(skin::hairline(cx))
    }

    /// 右沿 1px 发丝边
    #[inline]
    fn hairline_r(self, cx: &App) -> Self {
        self.border_r_1().border_color(skin::hairline(cx))
    }
}

impl<T: Styled + Sized> TwExt for T {}

impl TypeStyle {
    /// 同一样式，行框改随宿主：小字与大字同坐一行，或字坐在定高的面里
    pub const fn in_line(self, line: f32) -> Self {
        Self { line, ..self }
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 2. TwSurfaceExt：GPU 超椭圆面快捷扩展（严格走 Surface / Rounding::squircle）
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 超椭圆与胶囊面的高频快捷修饰：统一经 GPU `Surface` 原语画角与圆角裁切。
pub trait TwSurfaceExt: SurfaceExt + Styled + Sized {
    /// 卡片底超椭圆面（`CARD` 实底 + 裁切）
    #[inline]
    fn card_surface(self, radius: f32, cx: &App) -> Surface<Self> {
        self.tone_surface(radius, c::CARD, cx)
    }

    /// 柔和色阶超椭圆面（`MUTED` 实底 + 裁切）
    #[inline]
    fn tonal_surface(self, radius: f32, cx: &App) -> Surface<Self> {
        self.tone_surface(radius, c::MUTED, cx)
    }

    /// 任意语义色超椭圆面（实底 + 圆角裁切）
    #[inline]
    fn tone_surface(self, radius: f32, tone: Tone, cx: &App) -> Surface<Self> {
        self.surface(
            Rounding::squircle(radius),
            Look::new().fill(ink(tone, cx)).clip(),
        )
    }

    /// 带描边的语义色超椭圆面（实底 + 指定宽与色描边 + 圆角裁切）
    #[inline]
    fn bordered_surface(
        self,
        radius: f32,
        fill: Tone,
        border: Tone,
        width: f32,
        cx: &App,
    ) -> Surface<Self> {
        self.surface(
            Rounding::squircle(radius),
            Look::new()
                .fill(ink(fill, cx))
                .border(width, ink(border, cx))
                .clip(),
        )
    }

    /// 1px 弱发丝描边超椭圆面（`HAIRLINE` 边 + 裁切）
    #[inline]
    fn hairline_card(self, radius: f32, fill: Tone, cx: &App) -> Surface<Self> {
        self.bordered_surface(radius, fill, c::HAIRLINE, line::HAIRLINE, cx)
    }

    /// 1px 强发丝描边超椭圆面（`HAIRLINE_STRONG` 边 + 裁切）
    #[inline]
    fn strong_card(self, radius: f32, fill: Tone, cx: &App) -> Surface<Self> {
        self.bordered_surface(radius, fill, c::HAIRLINE_STRONG, line::HAIRLINE, cx)
    }

    /// 语义色胶囊面（`Rounding::capsule()` + 实底 + 裁切）
    #[inline]
    fn pill_surface(self, tone: Tone, cx: &App) -> Surface<Self> {
        self.surface(Rounding::capsule(), Look::new().fill(ink(tone, cx)).clip())
    }

    /// 语义色正圆面（配合 `.sq(s)` 使用，`Rounding::capsule()` + 实底 + 裁切）
    #[inline]
    fn circle_surface(self, tone: Tone, cx: &App) -> Surface<Self> {
        self.pill_surface(tone, cx)
    }

    /// 自定义 `Look` 的超椭圆面（等价 `.surface(Rounding::squircle(radius), look)`）
    #[inline]
    fn squircle_look(self, radius: f32, look: Look) -> Surface<Self> {
        self.surface(Rounding::squircle(radius), look)
    }

    /// 自定义 `Look` 的胶囊面（等价 `.surface(Rounding::capsule(), look)`）
    #[inline]
    fn capsule_look(self, look: Look) -> Surface<Self> {
        self.surface(Rounding::capsule(), look)
    }
}

impl<E: SurfaceExt + Styled> TwSurfaceExt for E {}
