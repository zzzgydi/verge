// [INPUT]: 依赖 gpui-kit（gpui 的 div、AnimationExt 与 RenderOnce），foundation::motion 的 cycle（全应用同相位的循环）、still（减弱动效持续效果通道）与 bezier，foundation::palette 与 theme 的 ink（缺省色 muted-foreground），foundation::tokens 的 ripple（点、涟漪、圈数、不透明度、静止圈、一趟秒数与曲线）。
// [OUTPUT]: 提供 Ripple。它是一颗涟漪光点：正中一颗实心点，身后几圈涟漪胀开并淡出，循环。
// [POS]: components 层的等待原语，iOS CellUI CCRippleView 的同形。地图加载期间铺在可视区正中（灰，不用兴奋色）。盒是 SPREAD 见方，宿主只管把它摆正。
//        RINGS 圈涟漪从点的边长胀到 SPREAD，起始不透明度 OPACITY 淡尽；各圈错开 1 / RINGS 个周期；一趟 PERIOD 秒，曲线 EASE（Core Animation 的 easeOut）。
//        减弱动态效果时不胀：只留一圈静止在 REST 见方。时长与曲线只经 foundation::motion，不写裸数。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::foundation::motion::{self, bezier, cycle};
use crate::foundation::{palette as c, theme::ink, tokens::ripple as R};

/// 一颗涟漪光点；色缺省 muted-foreground
#[derive(IntoElement)]
pub struct Ripple {
    id: ElementId,
    color: Option<Hsla>,
}

impl Ripple {
    /// 以 id 造一颗（id 定动画的态）。
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            color: None,
        }
    }
    /// 换色（缺省 muted-foreground）。
    pub fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }
}

/// 盒心上的一枚正圆：边长 side
fn disc(side: f32, color: Hsla, opacity: f32) -> Div {
    let at = (R::SPREAD - side) / 2.;
    div()
        .absolute()
        .left(px(at))
        .top(px(at))
        .size(px(side))
        .rounded_full()
        .bg(color)
        .opacity(opacity)
}

impl RenderOnce for Ripple {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = self.color.unwrap_or_else(|| ink(c::MUTED_FOREGROUND, cx));
        let frame = div().relative().flex_none().size(px(R::SPREAD));
        let dot = disc(R::DOT, color, 1.);
        if motion::still(cx) {
            return frame
                .child(disc(R::REST, color, R::OPACITY))
                .child(dot)
                .into_any_element();
        }
        let rings = (R::RINGS as usize).max(1);
        let waves =
            div()
                .absolute()
                .inset_0()
                .with_animation(self.id, cycle(R::PERIOD), move |d, t| {
                    d.children((0..rings).map(|i| {
                        let e = bezier(R::EASE, (t + i as f32 / rings as f32).fract());
                        disc(
                            R::DOT + (R::SPREAD - R::DOT) * e,
                            color,
                            R::OPACITY * (1. - e),
                        )
                    }))
                });
        frame.child(waves).child(dot).into_any_element()
    }
}
