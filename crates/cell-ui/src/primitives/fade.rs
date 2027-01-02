// [INPUT]: 依赖 gpui-kit 的 linear_gradient、linear_color_stop、ColorSpace（Oklab）与 div。
// [OUTPUT]: 提供 GradientFade（贴边的渐隐层）与 FadeEdge；GradientFade::background、along 给路径与非贴边的渐隐底；crate 内提供 stops 按非等距停点 (位置, 不透明度) 精确分段淡出（渐进模糊 5 停点承托仅需 4 枚 Oklab Quad）。
// [POS]: primitives 层唯一的渐隐画法，Zed ui 的 GradientFade 的同形。一色从实到透，同色收尾，Oklab 插值（着色器另加抖动，不出色带）。色由调用方经 theme::ink 取令牌。皮的受光渐变不归它，归 skin。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 渐隐：一色从实到透，贴着一条边。

use gpui_kit::*;

/// 渐隐的实色贴着哪一边，往对边淡尽。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FadeEdge {
    Top,
    Bottom,
    Left,
    Right,
}

impl FadeEdge {
    /// CSS 渐变角：起点（停点 0）落在这一边
    fn angle(self) -> f32 {
        match self {
            FadeEdge::Top => 180.,
            FadeEdge::Bottom => 0.,
            FadeEdge::Left => 90.,
            FadeEdge::Right => 270.,
        }
    }
}

/// 贴边的渐隐层：绝对定位，铺满宿主。
#[derive(IntoElement)]
pub struct GradientFade {
    edge: FadeEdge,
    color: Hsla,
}

impl GradientFade {
    /// 实色贴着 edge、往对边淡尽的一层，铺满宿主。
    pub fn new(edge: FadeEdge, color: Hsla) -> Self {
        Self { edge, color }
    }

    /// 实色贴着 edge、到 solid 之后淡尽的底：路径里的端头（fill 收 Background）与流式布局里的一截都用它
    pub fn background(edge: FadeEdge, color: Hsla, solid: f32) -> Background {
        Self::along(edge.angle(), color, solid)
    }

    /// 任意角的同一副渐隐（CSS 角：停点 0 在 angle 的起点一侧）
    pub fn along(angle: f32, color: Hsla, solid: f32) -> Background {
        linear_gradient(
            angle,
            linear_color_stop(color, solid),
            linear_color_stop(color.opacity(0.), 1.),
        )
        .color_space(ColorSpace::Oklab)
    }

    /// 按非等距停点 `(位置 0..1, 不透明度 0..1)` 分段淡出（停点须单调递增覆盖 0..1）：
    /// 每两相邻停点只出一枚 Oklab 渐变 Quad，精确对齐 Web 任意多停点 linear-gradient。
    pub(crate) fn stops(edge: FadeEdge, color: Hsla, stops: &'static [(f32, f32)]) -> Div {
        let angle = edge.angle();
        let vertical = matches!(edge, FadeEdge::Top | FadeEdge::Bottom);
        let segment = move |w: &[(f32, f32)]| {
            let span = (w[1].0 - w[0].0).max(0.);
            let cell = if vertical {
                div().w_full().h(relative(span))
            } else {
                div().h_full().w(relative(span))
            };
            cell.bg(linear_gradient(
                angle,
                linear_color_stop(color.opacity(w[0].1), 0.),
                linear_color_stop(color.opacity(w[1].1), 1.),
            )
            .color_space(ColorSpace::Oklab))
        };
        let strip = div().absolute().inset_0().flex();
        let strip = match edge {
            FadeEdge::Top => strip.flex_col(),
            FadeEdge::Bottom => strip.flex_col_reverse(),
            FadeEdge::Left => strip.flex_row(),
            FadeEdge::Right => strip.flex_row_reverse(),
        };
        strip.children(stops.windows(2).map(segment))
    }
}

impl RenderOnce for GradientFade {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let Self { edge, color } = self;
        div()
            .absolute()
            .inset_0()
            .bg(Self::background(edge, color, 0.))
    }
}
