// [INPUT]: 依赖 gpui-kit 的 Element、Styled、ParentElement、InteractiveElement、Edges；依赖 foundation::tokens 的 depth::Depth（留边按配方算）；依赖子模块 look（GPU 画法）、element、clip。
// [OUTPUT]: 提供 Rounding、Look、Shadow、ClipBox、Surface、留边算法 shadow_reach，与扩展 SurfaceExt（surface、clip_bleed、clip_bleed_edges，照 CellCode 的 shadow_pad）、透孔门户 paint_portal（五指山：原生网页按面的同一条角从场景里露出）；对 crate 提供 Border、paint_look（不经元素、画进给定盒的一副 Look）、paint_fill（不要 App 的实色面，给字形面纱的笔画）与 paint_quad_smooth（给 pass_band 色带与 dream_bubble 软胶囊退路）。
// [POS]: primitives 层一切「面」的唯一绘制原语，照 CellCode 的 GPU 路：面体、发丝边、内影与外影交 GPUI 的 Quad 与 Shadow 图元，角是 vendor 的超椭圆 corner-shape（CSS squircle），裁切的面经圆角内容遮罩把子元素裁进同一条角。GPUI 的 rounded_*、shadow、corner_shape 只在这里写（desktop-surface-only 放行本目录）。primitives::skin 出各副 Look，组件以 `.surface(rounding, look)` 穿上，裁切祖先以 `.clip_bleed(bleed)` 给阴影留余量；滚动面与裁切容器按配方留边（shadow_pad 只内缩），余量由 shadow_reach 算，不猜裸数。票的轮廓发丝线（components::ticket 的 rim）在 canvas 里经 paint_look 画，同一条角与影。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 平滑圆角的面与留余量的裁切盒。

use gpui_kit::*;

use crate::foundation::tokens::depth::Depth;

// ━━━ 两个包装都把 inner 的样式、子元素与交互原样转出，包住之后仍可接着链式写 ━━━
macro_rules! forward {
    ($wrapper:ident) => {
        impl<E: Styled> Styled for $wrapper<E> {
            fn style(&mut self) -> &mut StyleRefinement {
                self.inner.style()
            }
        }

        impl<E: ParentElement> ParentElement for $wrapper<E> {
            fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
                self.inner.extend(elements)
            }
        }

        impl<E: InteractiveElement> InteractiveElement for $wrapper<E> {
            fn interactivity(&mut self) -> &mut Interactivity {
                self.inner.interactivity()
            }
        }

        impl<E: StatefulInteractiveElement> StatefulInteractiveElement for $wrapper<E> {}
    };
}

mod clip;
mod element;
mod look;

pub use clip::ClipBox;
pub use element::Surface;
pub use look::Shadow;
pub use look::{Look, Rounding};

/// 不经元素把一副 Look 按超椭圆角画进 bounds（画序同 Surface）；描线在 canvas 的 paint 里调它，其余面一律穿 .surface。
pub(crate) fn paint_look(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    rounding: Rounding,
    look: &Look,
    cx: &mut App,
) {
    let _ = cx;
    look::paint_back(window, bounds, rounding, look, look.fill.as_ref(), 1., true)
}

/// 不经元素、不要 App 把一块实色面按超椭圆角画进 bounds：只给 paint 里拿不到 App 的回调（隐私面纱的圆头钉笔画，components::privacy）。
pub(crate) fn paint_fill(window: &mut Window, bounds: Bounds<Pixels>, rounding: Rounding, color: Hsla) {
    let look = Look::new().fill(color);
    look::paint_back(window, bounds, rounding, &look, look.fill.as_ref(), 1., true)
}

/// 不经元素按超椭圆角画一块面（支持实色/渐变与描边）：供 pass_band 哑光色带与 dream_bubble 软胶囊在 canvas 里复用同一条超椭圆角
pub(crate) fn paint_quad_smooth(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    rounding: Rounding,
    fill: impl Into<Background>,
    border_width: f32,
    border_color: Hsla,
) {
    let mut look = Look::new().fill(fill);
    if border_width > 0.0 && border_color.a > 0.0 {
        look = look.border(border_width, border_color);
    }
    look::paint_back(window, bounds, rounding, &look, look.fill.as_ref(), 1., true);
}

/// 五指山的透孔（CellCode squircle::paint_portal_underlay）：在当前画序、矩形裁切与祖先圆角遮罩下，按 rounding 的同一条超椭圆角
/// 以 destination-out 擦穿已画的一切，露出压在场景之下的原生网页（网页标签与 Apps 机身），并把孔登记进本帧的命中表。
/// 之后画的浮层（菜单、tip、拖排浮签、模态）照常压在孔上，指针按命中表归浮层；hitbox 是宿主在 prepaint 插的 BlockMouse 命中盒。
pub fn paint_portal(
    window: &mut Window,
    portal_id: u64,
    hitbox: &Hitbox,
    bounds: Bounds<Pixels>,
    rounding: Rounding,
) -> Result<()> {
    let (radii, k) = rounding.quad(bounds.size);
    window.paint_portal_underlay(portal_id, hitbox, bounds, radii, k.unwrap_or(0.))
}

// ━━━ 影的留边（CellCode surface::room · pad）：裁切容器给带影子元素让地方的唯一算法 ━━━

/// 一副厚度配方的远影向四边伸出多远（点，向上取整）。亮暗两张层表取大，换明暗不挪版面
pub fn shadow_reach(d: Depth) -> Edges<f32> {
    d.light
        .iter()
        .chain(d.dark)
        .filter(|l| !l.inset)
        .fold(Edges::default(), |e: Edges<f32>, l| {
            // blur 是 CSS 的 2σ，伸出 = blur + spread（同 Shadow::reach）
            let r = l.blur + l.spread;
            Edges {
                top: e.top.max(r - l.y),
                right: e.right.max(r + l.x),
                bottom: e.bottom.max(r + l.y),
                left: e.left.max(r - l.x),
            }
        })
        .map(|v| v.max(0.).ceil())
}

/// 任一可布局元素都能穿上一块面、或成为留余量的裁切盒
pub trait SurfaceExt: Element + Sized {
    /// 裁切容器的四边内边距取设计值 base 与 shadow_reach(d) 逐边取大（CellCode shadow_pad）：盒不外扩，内容内缩到够影落下；父层也裁、盒没处外扩时用它
    fn shadow_pad(self, d: Depth, base: f32) -> Self
    where
        Self: Styled,
    {
        let e = shadow_reach(d).map(|v| v.max(base));
        self.pt(px(e.top))
            .pr(px(e.right))
            .pb(px(e.bottom))
            .pl(px(e.left))
    }

    /// 穿上一块面：look 按 rounding 的超椭圆角在 GPU 上画
    fn surface(self, rounding: Rounding, look: Look) -> Surface<Self>
    where
        Self: Styled,
    {
        Surface::new(self, rounding, look)
    }

    /// 裁切子树，裁切框比自身盒四边各宽 bleed（给子面的阴影留出余量）
    fn clip_bleed(self, bleed: f32) -> ClipBox<Self> {
        self.clip_bleed_edges(Edges::all(bleed))
    }

    /// 同 clip_bleed，四边各给（某边要照常齐边裁时给 0，如横向长出的钮位只给阴影伸出的那几边）
    fn clip_bleed_edges(self, bleed: Edges<f32>) -> ClipBox<Self> {
        ClipBox::new(self, bleed)
    }
}

impl<E: Element> SurfaceExt for E {}
