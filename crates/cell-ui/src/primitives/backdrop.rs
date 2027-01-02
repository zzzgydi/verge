// [INPUT]: 依赖 gpui-kit（gpui 的 canvas、relative 与 Window::paint_shaped_faded_backdrop_blur、paint_smooth_backdrop_blur——vendor/ 里补进 GPUI 的 backdrop 模糊原语：超椭圆角与 Quad 的 corner-shape 同形，胶囊走圆弧），surface 的 Rounding（quad 交出 CSS 半径与超椭圆指数），soft_edge 的 FrostSide（四向浓端朝向），foundation::access 的 Access（减少透明度）。
// [OUTPUT]: 对 crate 提供 Backdrop（σ、竖向或横向淡出、Rounding），铺满父元素的一层 backdrop 模糊；ProgressiveBlur（四向 Top | Bottom | Left | Right、固定层表），按层表叠 N 层 Backdrop 的渐进模糊。角与 surface 同一个 Rounding，经 Rounding::quad 换成同一组 CSS 半径与超椭圆指数：模糊、色层的底、边与影同一条角。
// [POS]: primitives 层的 CSS `backdrop-filter: blur()` 同形：把画在它之下的内容糊开，只画不挡点。skin::media_glass 取 Backdrop；ProgressiveBlur 只由 primitives::soft_edge::FrostEdge 内部调用，构成全局唯一的渐进模糊内核。
//        每层 Backdrop 开一个材质纪元，后画的层取样已糊过的帧，方差相加，半径沿边的法向连续变化；横向淡出通过 fade_from/fade_to + 2.0 编码传给 Metal 与 DirectX 合成着色器。Metal（macOS）与 DirectX（Windows）画，Linux 为空层。系统开了「减少透明度」时它不画，宿主的色层自己退成实底。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::foundation::access::Access;
use crate::primitives::{soft_edge::FrostSide, surface::Rounding};

/// 横向淡出编码偏移：Metal 与 DirectX 合成着色器认 ≥ 1.5 为沿 X 轴淡出，减 2.0 还原 0..1
const HORIZ_FADE_OFFSET: f32 = 2.0;

/// 背景模糊：CSS backdrop-filter: blur() 的同形，铺满父元素。
#[derive(IntoElement)]
pub(crate) struct Backdrop {
    sigma: f32,
    fade: (f32, f32),
    rounding: Rounding,
}

impl Backdrop {
    /// sigma：CSS blur() 的半径（高斯 σ，逻辑像素）
    pub fn new(sigma: f32) -> Self {
        Self {
            sigma,
            fade: (0., 0.),
            rounding: Rounding::SQUARE,
        }
    }

    /// 竖向或横向淡出：遮罩在 from 处为 1、to 处为 0（smoothstep）；横向停点加 HORIZ_FADE_OFFSET
    pub fn fade(mut self, from: f32, to: f32) -> Self {
        self.fade = (from, to);
        self
    }

    /// 角：与压在上面的色层同一个 Rounding（圆弧、平滑角或胶囊）
    pub fn rounding(mut self, rounding: Rounding) -> Self {
        self.rounding = rounding;
        self
    }
}

impl RenderOnce for Backdrop {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let Self {
            sigma,
            fade,
            rounding,
        } = self;
        canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                // 减少透明度：不糊，压在上面的色层由穿它的皮退成实底
                if Access::of(cx).reduce_transparency {
                    return;
                }
                // 模糊与面同一条角：Rounding::quad 交出面体用的 CSS 半径与超椭圆指数（胶囊已收到短边一半）；
                // 超椭圆走 vendor 的 shaped 入口，与 Quad 的 corner-shape 逐像素同形，角上不漏没糊的缝
                let (corners, shape) = rounding.quad(bounds.size);
                match shape {
                    Some(k) => window.paint_shaped_faded_backdrop_blur(
                        bounds,
                        corners,
                        k,
                        px(sigma),
                        fade.0,
                        fade.1,
                    ),
                    None => window.paint_smooth_backdrop_blur(
                        bounds,
                        corners,
                        0.,
                        px(sigma),
                        fade.0,
                        fade.1,
                    ),
                }
            },
        )
        .absolute()
        .inset_0()
        .size_full()
    }
}

/// 渐进背景模糊：按层表叠 N 层 Backdrop，半径沿边的法向连续变化，浓端贴四向之一。铺满父元素。
/// 层表一行 [σ, from, to]：from、to 是从浓端量起占父元素跨度的比例，遮罩在 from 以内为 1、to 处为 0。
#[derive(IntoElement)]
pub(crate) struct ProgressiveBlur {
    side: FrostSide,
    layers: &'static [[f32; 3]],
}

impl ProgressiveBlur {
    pub fn new(side: FrostSide, layers: &'static [[f32; 3]]) -> Self {
        Self { side, layers }
    }
}

impl RenderOnce for ProgressiveBlur {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let Self { side, layers } = self;
        // 层序即画序：小半径、宽盒的先画，大半径、贴边的窄盒后画；层盒只铺到它的遮罩归零处，大半径只糊贴边的一小截
        let layer = move |&[sigma, from, to]: &[f32; 3]| {
            let hold = from / to;
            let (slot, fade) = match side {
                FrostSide::Top => (
                    div().absolute().top_0().left_0().right_0().h(relative(to)),
                    (hold, 1.),
                ),
                FrostSide::Bottom => (
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .h(relative(to)),
                    (1. - hold, 0.),
                ),
                FrostSide::Left => (
                    div().absolute().left_0().top_0().bottom_0().w(relative(to)),
                    (HORIZ_FADE_OFFSET + hold, HORIZ_FADE_OFFSET + 1.),
                ),
                FrostSide::Right => (
                    div()
                        .absolute()
                        .right_0()
                        .top_0()
                        .bottom_0()
                        .w(relative(to)),
                    (HORIZ_FADE_OFFSET + (1. - hold), HORIZ_FADE_OFFSET),
                ),
            };
            slot.child(Backdrop::new(sigma).fade(fade.0, fade.1))
        };
        div()
            .absolute()
            .inset_0()
            .children(layers.iter().map(layer))
    }
}
