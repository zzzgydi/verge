// [INPUT]: 依赖 gpui-kit（gpui 的 Render、AnyView、tooltip 构造回调，deferred 与 anchored），foundation::layer 的 OVERLAY（墨色胶囊的浮层次序），foundation::motion 的 MotionExt 与转场登记表 transition::TIP（Tip 浮出的淡入），primitives::skin 的 popover 影（墨色胶囊的浮影），primitives::surface 的 Look、Rounding、SurfaceExt（平滑圆角面与胶囊），foundation::theme 的 ink，foundation::palette（primary 墨与 primary-foreground），foundation::tokens 的 style、radius、space 与 rail（navTip*），foundation::weight 的字重。
// [OUTPUT]: 提供 tip；对 crate 提供 ink_tip_layer 与 floating_card_layer。tip 是给 .tooltip() 的构造回调：一行字的墨色提示。ink_tip_layer 是导航轨的墨色胶囊；floating_card_layer 给 TurnNavRail 等悬停预览浮卡，统一延后到 layer::OVERLAY 画。
// [POS]: components 层的提示原子，web ui/tooltip.tsx 的 Tip 同形。缺省一副照 CellCode ui/tip.rs：primary 墨底、primary-foreground 小字、radius.sm、内距 8 × 4，不垫玻璃，位置与延迟交 GPUI 的 tooltip（跟着指针）。
//        ink 一副是 web Tip tone="ink"：primary 墨底、primary-foreground 反相中字、全圆、popover 影、无箭头；几何取 rail.navTip*。GPUI 的 tooltip 只会跟指针，墨色胶囊要贴键帽右侧竖直居中，所以锚点、节拍与进退进度归 nav_rail，浮层归这里。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::foundation::{
    layer,
    motion::{MotionExt, transition},
    palette as c,
    theme::ink,
    tokens,
    tokens::rail as R,
};
use crate::primitives::{dsl::*, skin, surface::Look};

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // ─── 照 CellCode ui/tip.rs：一句小字压在墨底上 ─────────────────
        // primary 实底、primary-foreground 字、radius.sm、左右 8 上下 4；不垫玻璃、不投影
        let body = div()
            .pxy(tokens::space::_8, tokens::space::_4)
            .type_style(style::LABEL)
            .primary_fg(cx)
            .child(self.0.clone())
            .squircle_look(tokens::radius::SM, Look::new().fill(ink(c::PRIMARY, cx)));
        // 浮出即淡入（登记表 tip 那一档）：web 提示动效另叠 0.9 → 1 的缩放，GPUI 没有元素级缩放，只留淡
        div().child(body).fade_in("tip-in", transition::TIP)
    }
}

/// `.tooltip(tip(label))`：悬停一会儿浮出一行字
pub fn tip(label: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let label = label.into();
    move |_, cx| cx.new(|_| Tip(label.clone())).into()
}

/// 墨色胶囊的浮层：左缘中点对着父元素的原点，按调用方经 motion::reveal 算出的 opacity 进退，延后到 layer::OVERLAY 才画（压过页面、不受滚动裁切）；锚点由调用方摆
pub(crate) fn ink_tip_layer(label: SharedString, opacity: f32, cx: &App) -> impl IntoElement {
    deferred(
        anchored()
            .anchor(Anchor::LeftCenter)
            .child(ink_tip(label, opacity, cx)),
    )
    .with_priority(layer::OVERLAY)
}

/// 悬停预览浮卡层：延后到 layer::OVERLAY 按锚点贴边浮出（供 TurnNavRail 轮次预览卡等使用，保持 deferred 入口唯一）
pub(crate) fn floating_card_layer(anchor: Anchor, card: impl IntoElement) -> impl IntoElement {
    deferred(anchored().anchor(anchor).child(card)).with_priority(layer::OVERLAY)
}

/// 墨色胶囊（web Tip tone="ink"）：primary 墨底、反相中字、全圆、popover 影；进退对称走 transition::TIP，不透明度由调用方交进来
fn ink_tip(text: SharedString, opacity: f32, cx: &App) -> impl IntoElement {
    let capsule = row()
        .whitespace_nowrap()
        .pxy(R::NAV_TIP_PAD_H, R::NAV_TIP_PAD_V)
        .type_style(style::BASE)
        .primary_fg(cx)
        .child(text)
        .capsule_look(
            Look::new()
                .fill(ink(c::PRIMARY, cx))
                .shadows(skin::popover(cx)),
        );
    div().opacity(opacity).child(capsule)
}
