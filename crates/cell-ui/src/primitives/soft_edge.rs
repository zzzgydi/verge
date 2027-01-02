// [INPUT]: 依赖 gpui-kit（gpui 的 div、Styled、ParentElement），foundation::access 的 Access（减少透明度），foundation::tokens 的 edge（滚动软边高度常量 SUBPAGE_EDGE_FADE、EDGE_BLUR_BAR_EXTRA、EDGE_BLUR_LIST、EDGE_BLUR_TEXT）与 space（三档羽化深度），primitives::backdrop 的 ProgressiveBlur，primitives::fade 的 GradientFade 与 FadeEdge。
// [OUTPUT]: 提供全局唯一的渐进模糊范式：FrostSide（Top / Bottom / Left / Right）、FrostEdgeSize（Compact / Default / Tall）、FrostStage、FrostEdge（唯一渐进模糊内核，外部仅选方向 side、高度 size/height 与承托色 tone）、HeaderFrost、FooterFrost，以及严格委托 FrostEdge 的滚动软边薄包装 top_scrolled、bottom_with、rims、rims_x；对 crate 内提供纯色渐隐 fade_end。
// [POS]: primitives 层全端唯一的渐进模糊幕范式（与 web ui/progressive-blur.tsx 同构）：固定 4 层方差累加光学散景（σ = 4 · 11 · 22 · 40pt，配合 GPU 降采样 ≤ 32× 保持 pass σ ≤ 4）与精确 5 停点实感缓出承托（0% 99% → 38% 94% → 62% 68% → 82% 24% → 100% 0%，仅 4 枚 Oklab Quad）。外部调用方只能选方向与高度，不能自定模糊层表。系统开启「减少透明度」时模糊不画、承托浓端提至不透明。只画不挡点。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 渐进模糊软边：全局唯一渐进模糊范式（方向 + 高度 + 承托色，内核固定）。

use gpui_kit::*;

use crate::foundation::{access::Access, tokens::edge as E, tokens::space};
use crate::primitives::{
    backdrop::ProgressiveBlur,
    fade::{FadeEdge, GradientFade},
};

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 全局唯一渐进模糊内核（web progressive-blur.tsx 同级光学观感 + 120fps GPU 友好）：
//   4 层方差累加光学散景落到 σ = 4 · 11 · 22 · 40pt（Retina 2x 下 8 · 22 · 44 · 80px，
//   每层经 Metal/DX 降采样 d = 2/8/16/32 后 pass->sigma ≤ 4.0，彻底消除高 tap 掉帧）
//   精确 5 停点实感缓出承托：0% 99% → 38% 94% → 62% 68% → 82% 24% → 100% 0%（4 枚 Oklab Quad）
//   三档预设羽化深度：Compact（12.8 浮尾 / 22.4 底缘）· Default（25.6）· Tall（44.8）
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 固定 4 层增量 σ 层表（[Δσ, from, to]，方差累加后逐阶落到 σ = 4 · 11 · 22 · 40pt）
const FROST_LAYERS: &[[f32; 3]] = &[
    [4.0, 0.68, 0.96],
    [10.247, 0.44, 0.74],
    [19.053, 0.22, 0.52],
    [33.407, 0.0, 0.34],
];

/// 与 web progressive-blur.css 逐值同构的 5 停点缓出承托（4 枚 Oklab 渐变 Quad）
const FROST_WASH_STOPS: &[(f32, f32)] = &[
    (0.00, 0.99),
    (0.38, 0.94),
    (0.62, 0.68),
    (0.82, 0.24),
    (1.00, 0.00),
];

/// 渐进模糊浓端朝向（全局四向统一）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrostSide {
    /// 贴顶向下羽化（悬浮页头）
    Top,
    /// 贴底向上羽化（与 Top 严格反向同构）
    Bottom,
    /// 贴左向右羽化（横滚左缘）
    Left,
    /// 贴右向左羽化（横滚右缘）
    Right,
}

impl FrostSide {
    fn fade_edge(self) -> FadeEdge {
        match self {
            Self::Top => FadeEdge::Top,
            Self::Bottom => FadeEdge::Bottom,
            Self::Left => FadeEdge::Left,
            Self::Right => FadeEdge::Right,
        }
    }
}

/// 羽化深度三档预设（同 web FrostEdgeSize）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FrostEdgeSize {
    /// 侧栏 / 弹窗紧凑档：12.8px 浮尾 / 22.4px 底缘
    Compact,
    /// 标准面板档：25.6px 浮尾 / 25.6px 底缘
    #[default]
    Default,
    /// 大卡深羽化档：44.8px
    Tall,
}

impl FrostEdgeSize {
    /// floating 模式下向外延展的羽化尾深
    pub fn tail(self) -> f32 {
        match self {
            Self::Compact => space::_16 * 0.8,
            Self::Default => space::_32 * 0.8,
            Self::Tall => (space::_32 + space::_24) * 0.8,
        }
    }

    /// edge 模式下定高/定宽贴附容器边缘的深度
    pub fn edge_height(self) -> f32 {
        match self {
            Self::Compact => (space::_24 + space::_4) * 0.8,
            Self::Default => space::_32 * 0.8,
            Self::Tall => (space::_32 + space::_24) * 0.8,
        }
    }
}

/// 超椭圆安全取样舞台（web FrostStage 的桌面同形）：包住滚动内容与悬浮 HeaderFrost / FooterFrost / FrostEdge
#[derive(IntoElement)]
pub struct FrostStage {
    base: Div,
}

impl FrostStage {
    pub fn new() -> Self {
        Self {
            base: div()
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .size_full(),
        }
    }
}

impl Default for FrostStage {
    fn default() -> Self {
        Self::new()
    }
}

impl Styled for FrostStage {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl ParentElement for FrostStage {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.base.extend(elements);
    }
}

impl RenderOnce for FrostStage {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.base
    }
}

/// 全局唯一渐进模糊幕原语（web FrostEdge 的桌面同形）：
/// 外部调用者只定方向（side）、高度/深度（size 或 height）与承托色（tone），内部模糊与缓出写法全局固定。只画不挡点。
#[derive(IntoElement)]
pub struct FrostEdge {
    side: FrostSide,
    size: FrostEdgeSize,
    extent: Option<f32>,
    floating: bool,
    tone: Hsla,
}

impl FrostEdge {
    /// 以方向与承托色造一道渐进模糊幕（缺省 Default 档、edge 贴边模式）
    pub fn new(side: FrostSide, tone: Hsla) -> Self {
        Self {
            side,
            size: FrostEdgeSize::Default,
            extent: None,
            floating: false,
            tone,
        }
    }

    /// 选用预设羽化深度档位（Compact / Default / Tall）
    pub fn size(mut self, size: FrostEdgeSize) -> Self {
        self.size = size;
        self.extent = None;
        self
    }

    /// 显式指定高度（Top/Bottom）或宽度（Left/Right），单位逻辑像素
    pub fn height(mut self, extent: f32) -> Self {
        self.extent = Some(extent.max(0.));
        self
    }

    /// floating = true：铺满父悬浮栏并向外延展；false：定深贴附容器边缘
    pub fn floating(mut self, on: bool) -> Self {
        self.floating = on;
        self
    }
}

impl RenderOnce for FrostEdge {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let solid = Access::of(cx).reduce_transparency;
        let wash_tone = if solid {
            Hsla { a: 1., ..self.tone }
        } else {
            self.tone
        };
        let extent = self.extent.unwrap_or_else(|| {
            if self.floating {
                self.size.tail()
            } else {
                self.size.edge_height()
            }
        });
        let slot = match (self.side, self.floating) {
            (FrostSide::Top, true) => div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .bottom(px(-extent)),
            (FrostSide::Bottom, true) => div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .top(px(-extent)),
            (FrostSide::Left, true) => div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .right(px(-extent)),
            (FrostSide::Right, true) => div()
                .absolute()
                .right_0()
                .top_0()
                .bottom_0()
                .left(px(-extent)),
            (FrostSide::Top, false) => div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(extent)),
            (FrostSide::Bottom, false) => div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h(px(extent)),
            (FrostSide::Left, false) => div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(extent)),
            (FrostSide::Right, false) => div()
                .absolute()
                .right_0()
                .top_0()
                .bottom_0()
                .w(px(extent)),
        };
        slot.child(ProgressiveBlur::new(self.side, FROST_LAYERS))
            .child(GradientFade::stops(
                self.side.fade_edge(),
                wash_tone,
                FROST_WASH_STOPS,
            ))
    }
}

/// 悬浮页头渐进模糊幕（HeaderFrost：FrostEdge Top + floating 薄封装）
#[derive(IntoElement)]
pub struct HeaderFrost {
    size: FrostEdgeSize,
    tone: Hsla,
}

impl HeaderFrost {
    pub fn new(tone: Hsla) -> Self {
        Self {
            size: FrostEdgeSize::Default,
            tone,
        }
    }

    pub fn size(mut self, size: FrostEdgeSize) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for HeaderFrost {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        FrostEdge::new(FrostSide::Top, self.tone)
            .size(self.size)
            .floating(true)
    }
}

/// 底部渐进模糊幕（FooterFrost：FrostEdge Bottom + edge 薄封装，与 HeaderFrost 严格反向同构）
#[derive(IntoElement)]
pub struct FooterFrost {
    size: FrostEdgeSize,
    tone: Hsla,
}

impl FooterFrost {
    pub fn new(tone: Hsla) -> Self {
        Self {
            size: FrostEdgeSize::Default,
            tone,
        }
    }

    pub fn size(mut self, size: FrostEdgeSize) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for FooterFrost {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        FrostEdge::new(FrostSide::Bottom, self.tone)
            .size(self.size)
            .floating(false)
    }
}

/// 底部定高渐进模糊（严格委托 FrostEdge Bottom，总高 extra + EDGE_BLUR_BAR_EXTRA）
pub fn bottom_with(tone: Hsla, extra: f32, _cx: &App) -> Div {
    let h = (extra + E::EDGE_BLUR_BAR_EXTRA).max(0.0);
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(px(h))
        .child(FrostEdge::new(FrostSide::Bottom, tone).height(h))
}

/// 右端实底渐隐（非模糊：宽 EDGE_BLUR_TEXT 的纯色缓出带，盖在实底色带单行标题右端代替省略号）
pub(crate) fn fade_end(tone: Hsla) -> Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .right_0()
        .w(px(E::EDGE_BLUR_TEXT))
        .child(GradientFade::stops(FadeEdge::Right, tone, FROST_WASH_STOPS))
}

/// 滚动页的页顶软边（严格委托 FrostEdge Top）：高随已滚过的距离长到 SUBPAGE_EDGE_FADE；没滚时不画。
pub fn top_scrolled(tone: Hsla, scrolled: f32, _cx: &App) -> Div {
    let band = (scrolled > 0.5)
        .then(|| FrostEdge::new(FrostSide::Top, tone).height(scrolled.min(E::SUBPAGE_EDGE_FADE)));
    div().absolute().inset_0().children(band)
}

/// 滚动列表的上下软边（严格委托 FrostEdge Top / Bottom）：两侧高随藏着的内容长到 EDGE_BLUR_LIST，贴边静止时不画。
pub fn rims(tone: Hsla, scrolled: f32, rest: f32, _cx: &App) -> Div {
    let up = (scrolled > 0.5)
        .then(|| FrostEdge::new(FrostSide::Top, tone).height(scrolled.min(E::EDGE_BLUR_LIST)));
    let down = (rest > 0.5)
        .then(|| FrostEdge::new(FrostSide::Bottom, tone).height(rest.min(E::EDGE_BLUR_LIST)));
    div().absolute().inset_0().children(up).children(down)
}

/// 横滚一排的左右软边（严格委托 FrostEdge Left / Right）：两侧宽随藏着的内容长到 EDGE_BLUR_LIST，贴边静止时不画。
pub fn rims_x(tone: Hsla, scrolled: f32, rest: f32, _cx: &App) -> Div {
    let left = (scrolled > 0.5)
        .then(|| FrostEdge::new(FrostSide::Left, tone).height(scrolled.min(E::EDGE_BLUR_LIST)));
    let right = (rest > 0.5)
        .then(|| FrostEdge::new(FrostSide::Right, tone).height(rest.min(E::EDGE_BLUR_LIST)));
    div().absolute().inset_0().children(left).children(right)
}
