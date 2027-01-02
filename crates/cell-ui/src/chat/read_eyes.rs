// [INPUT]: 依赖 gpui-kit（gpui 的 div、linear_gradient），primitives::dsl，primitives::surface 的 Look，primitives::skin 的 read_eyes（落影：chat 段 readEyesShadow* 的 y、模糊与亮暗浓度），foundation::palette（INVERSE、SCRIM），foundation::theme（ink、ink_alpha、is_dark、mix），foundation::tokens 的 chat（readEyes 直径）。
// [OUTPUT]: 对 chat 提供 read_eyes 与 READ_EYES_WIDTH。read_eyes 是一对立体圆眼珠。READ_EYES_WIDTH 是整副的宽。
// [POS]: chat/ 的已读字形，web chat/read-eyes.tsx 与 iOS CCReadEyes 的同形（同一套几何）。眼白偏左上受光、一圈细灰边、向下一道淡投影，经 surface 原语按胶囊路径画；GPUI 没有径向渐变，受光以左上 → 右下的线性渐变近似。瞳孔深色、朝上方的气泡看，左上一粒高光；瞳孔与高光是无影纯色正圆，圆弧即其几何。右眼压住左眼一点。bubble 的时间之后挂它：我发的私聊消息被对方读到。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::foundation::{
    palette as c,
    theme::{ink, ink_alpha, is_dark, mix},
    tokens::chat as C,
};
use crate::primitives::{dsl::*, skin, surface::Look};

const D: f32 = C::READ_EYES;
/// 右眼压左眼的量
const OVERLAP: f32 = D * 0.18;
/// 整副的宽（时间之后让出这么多）
pub(crate) const READ_EYES_WIDTH: f32 = D * 2. - OVERLAP + 1.;

/// 一对已读眼珠：右眼在前。
pub(crate) fn read_eyes(cx: &App) -> Div {
    let dark = is_dark(cx);
    let inverse = ink(c::INVERSE, cx);
    let scrim = ink(c::SCRIM, cx);
    let (lo_mix, rim_mix) = if dark { (0.28, 0.62) } else { (0.16, 0.36) };
    let sclera_lo = mix(inverse, scrim, lo_mix);
    let rim = mix(inverse, scrim, rim_mix);
    let glint = ink_alpha(c::INVERSE, 0.95, cx);
    let white = linear_gradient(
        150.,
        linear_color_stop(inverse, 0.2),
        linear_color_stop(sclera_lo, 1.),
    );
    let eye = |i: usize| {
        let r = D - 1.;
        let p = D * 0.48;
        let g = p * 0.34;
        // 瞳孔朝上看：圆心左移 0.04、上移 0.12 倍直径（相对眼框左上）
        let (px_, py_) = (r / 2. - p / 2. - D * 0.04, r / 2. - p / 2. - D * 0.12);
        div()
            .absolute()
            .left(px(i as f32 * (D - OVERLAP) + 0.5))
            .top(px(0.5))
            .size(px(r))
            .child(
                div()
                    .absolute()
                    .left(px(px_))
                    .top(px(py_))
                    .size(px(p))
                    .round_full()
                    .bg(scrim),
            )
            .child(
                div()
                    .absolute()
                    .left(px(px_ + p * 0.16))
                    .top(px(py_ + p * 0.14))
                    .size(px(g))
                    .round_full()
                    .bg(glint),
            )
            .capsule_look(
                Look::new()
                    .fill(white)
                    .border((D * 0.035).max(0.5), rim)
                    .shadows([skin::read_eyes(cx)]),
            )
    };
    div()
        .relative()
        .fixed_box()
        .wh(READ_EYES_WIDTH, D)
        .child(eye(0))
        .child(eye(1))
}
