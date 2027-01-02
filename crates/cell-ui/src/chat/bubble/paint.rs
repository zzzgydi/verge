// [INPUT]: 依赖 gpui-kit（App、Bounds、Div、Hsla、Pixels、SharedString、Window、canvas、div、linear_color_stop、linear_gradient），effects::dust（DustRegion、DustTraces、record_trace），foundation::{access::Access, motion::MotionExt, palette as c, theme::{ink_alpha, is_dark}, tokens::bubble as B}，geometry::bubble（BubbleForm、BubbleSide、bubble_outline），primitives::paint（fill、stroke），同级 bubble_dust_radii 与 BubbleColors。
// [OUTPUT]: 提供气泡底面五色皮/微玻璃画布（bubble_surface）与发送中扫光叠层（sending_shimmer）。
// [POS]: chat/bubble 的底层 GPU 矢量绘制子模块，负责气泡轮廓填充、144° 微玻璃高光、顶沿反光边、描边与粉尘轨迹记录。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use super::{BubbleColors, bubble_dust_radii};
use crate::effects::dust::{DustRegion, DustTraces, record_trace};
use crate::foundation::{
    access::Access,
    motion::MotionExt,
    palette as c,
    theme::{ink_alpha, is_dark},
    tokens::bubble as B,
};
use crate::geometry::bubble::{BubbleForm, BubbleSide, bubble_outline};
use crate::primitives::paint::{fill, stroke};

/// 绘制气泡底面：五色皮（上下线性底 · 亮线 lit · 外沿暗线 edge）+ 我方轻量微玻璃 144° 光泽与顶沿反光边
pub(super) fn bubble_surface(
    side: BubbleSide,
    dressed: BubbleSide,
    form: BubbleForm,
    colors: BubbleColors,
    trace: Option<(SharedString, DustTraces)>,
    cx: &App,
) -> AnyElement {
    let (top, bottom) = (colors.top, colors.bottom);
    let lines = [(B::SKIN_LIT, colors.lit), (B::SKIN_EDGE, colors.edge)];
    let micro_glass = dressed == BubbleSide::Outgoing && !Access::of(cx).reduce_transparency;
    let dark = is_dark(cx);
    let sheen_top = if dark {
        ink_alpha(c::FOREGROUND, 0.12, cx)
    } else {
        ink_alpha(c::INVERSE, 0.28, cx)
    };
    let sheen_end = Hsla { a: 0., ..sheen_top };
    let rim_top = if dark {
        ink_alpha(c::FOREGROUND, 0.24, cx)
    } else {
        ink_alpha(c::INVERSE, 0.72, cx)
    };
    let rim_end = Hsla { a: 0., ..rim_top };
    let dust_radii = bubble_dust_radii(side, form);

    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, _, window: &mut Window, _| {
            let outline = bubble_outline(
                side,
                form,
                bounds.size.width.into(),
                bounds.size.height.into(),
                [0., 0.],
            );
            fill(
                window,
                bounds,
                &outline,
                linear_gradient(
                    180.,
                    linear_color_stop(top, 0.),
                    linear_color_stop(bottom, 1.),
                ),
                false,
            );
            if micro_glass {
                fill(
                    window,
                    bounds,
                    &outline,
                    linear_gradient(
                        144.,
                        linear_color_stop(sheen_top, 0.),
                        linear_color_stop(sheen_end, 0.72),
                    ),
                    false,
                );
                stroke(
                    window,
                    bounds,
                    &outline,
                    1.5,
                    linear_gradient(
                        180.,
                        linear_color_stop(rim_top, 0.),
                        linear_color_stop(rim_end, 0.45),
                    ),
                );
            }
            for (w, color) in lines {
                stroke(window, bounds, &outline, w, color);
            }
            if let Some((key, traces)) = &trace {
                record_trace(
                    traces,
                    key,
                    0,
                    DustRegion {
                        bounds,
                        corner_radii: dust_radii,
                    },
                );
            }
        },
    )
    .absolute()
    .size_full()
    .into_any_element()
}

/// 发送中扫光叠层：同一轮廓内叠加 shimmer-tint 起伏（motion::throb 同屏同相位）
pub(super) fn sending_shimmer(side: BubbleSide, form: BubbleForm, cx: &App) -> impl IntoElement {
    let wash = ink_alpha(c::SHIMMER_TINT, 0.35, cx);
    div()
        .absolute()
        .size_full()
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let outline = bubble_outline(
                        side,
                        form,
                        bounds.size.width.into(),
                        bounds.size.height.into(),
                        [0., 0.],
                    );
                    fill(window, bounds, &outline, wash, false);
                },
            )
            .absolute()
            .size_full(),
        )
        .throb("sending")
}
