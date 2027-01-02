// [INPUT]: 依赖桌面令牌表、字阶、玻璃材质和剪贴板。
// [OUTPUT]: 提供基础分区、尺寸标尺、材质与令牌复制。
// [POS]: 展台用真实主题绘制基础设计要素。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

mod specs;
mod swatches;
use specs::{HEIGHT_SPECS, RADII, Ruler, SPACE_SPECS, TYPE_SPECIMENS};
use std::rc::Rc;
use swatches::{render_brand_and_semantic, render_status_bar, render_surfaces_and_borders};

use gpui_kit::*;

use crate::components::button::{Button, ButtonVariant};
use crate::components::toast::ToastKind;
use crate::effects::frosted::{self, GlassSpec};
use crate::foundation::Tone;
use crate::foundation::control::ControlSize;
use crate::foundation::icons::Icon;
use crate::foundation::palette as c;
use crate::foundation::theme::{ink, ink_alpha};
use crate::foundation::tokens::{icon, radius, role, space, width};
use crate::primitives::dsl::*;
use crate::primitives::skin;
use crate::primitives::surface::{Look, Rounding, Surface};

use super::{ShowcaseCallbacks, section_header};

type OnToast = Rc<dyn Fn(ToastKind, SharedString, &mut Window, &mut App)>;
fn copy_token(symbol: &'static str, on_toast: &OnToast, window: &mut Window, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(symbol.to_string()));
    on_toast(
        ToastKind::Success,
        format!("已复制 {symbol}").into(),
        window,
        cx,
    );
}

fn interactive_look(fill: Tone, border: Hsla, cx: &App) -> Look {
    Look::new()
        .fill(ink(fill, cx))
        .border(role::line::HAIRLINE, border)
        .hover(ink(c::ACCENT, cx))
        .press(ink(c::ACCENT_PRESSED, cx))
}

fn window_look(cx: &App) -> Look {
    Look::new()
        .fill(ink(c::WINDOW, cx))
        .border(role::line::HAIRLINE, skin::hairline(cx))
}

fn token_chip(
    id: impl Into<ElementId>,
    symbol: &'static str,
    on_toast: OnToast,
    cx: &App,
) -> Surface<Stateful<Div>> {
    click_row(id, space::_4)
        .fixed_box()
        .pxy(space::_8, space::_2)
        .on_click(move |_, w, cx| copy_token(symbol, &on_toast, w, cx))
        .child(
            div()
                .mono()
                .type_style(style::CAPTION)
                .fg(cx)
                .whitespace_nowrap()
                .child(symbol),
        )
        .child(Icon::Copy.el(icon::XS, ink(c::MUTED_FOREGROUND, cx)))
        .capsule_look(interactive_look(c::CARD, skin::hairline(cx), cx))
}

fn render_typography_scale(cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let rows =
        TYPE_SPECIMENS
            .iter()
            .enumerate()
            .map(|(i, &(symbol, weight_tag, text, step, mono))| {
                let feat = if step.small { " · ss20" } else { "" };
                let metric = format!(
                    "{} / {} · {weight_tag}{feat}",
                    step.size as i32, step.line as i32
                );
                let mut sample = div().w_full().min_w_0().type_style(step).fg(cx).child(text);
                if mono {
                    sample = sample.mono();
                }
                vstack_full(space::_6)
                    .pxy(space::_20, space::_14)
                    .child(
                        wrap_row(space::_8)
                            .w_full()
                            .justify_between()
                            .child(token_chip(
                                ("ds-fnd-type", i),
                                symbol,
                                cb.on_toast.clone(),
                                cx,
                            ))
                            .child(
                                div()
                                    .mono()
                                    .type_style(style::CAPTION.tabular())
                                    .faint_fg(cx)
                                    .child(metric),
                            ),
                    )
                    .child(sample)
            });

    vstack_full(space::_16)
        .child(section_header(
            "type-scale",
            "文字样式与两档字重标尺",
            "tokens::style::*",
            cb.on_toast.clone(),
            cx,
        ))
        .child(divided_col(rows, space::_20, cx).tonal_surface(radius::SURFACE, cx))
}

fn render_spacing_and_heights(cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let line = skin::hairline(cx);
    let ruler_card =
        |prefix: &'static str, title: &'static str, specs: &[Ruler], bar_tone: Tone| {
            vstack(space::_10)
                .flex_1()
                .min_w_n(width::_280)
                .p_n(space::_20)
                .squircle_look(
                    radius::SURFACE,
                    Look::new()
                        .fill(ink(c::CARD, cx))
                        .border(role::line::HAIRLINE, line),
                )
                .child(
                    row_between_gap(space::_8)
                        .child(label(title, style::LABEL_MEDIUM, cx))
                        .child(faint_label("1:1 真实像素标尺", style::CAPTION, cx)),
                )
                .child(
                    vstack_full(space::_4).children(specs.iter().enumerate().map(
                        |(i, &(symbol, hint, px_val))| {
                            let on_toast = cb.on_toast.clone();
                            click_row((prefix, i), space::_8)
                                .w_full()
                                .pxy(space::_8, space::_4)
                                .on_click(move |_, w, cx| copy_token(symbol, &on_toast, w, cx))
                                .child(
                                    grow_col()
                                        .child(
                                            div()
                                                .mono()
                                                .type_style(style::CAPTION)
                                                .fg(cx)
                                                .truncate_line()
                                                .child(symbol),
                                        )
                                        .child(trunc_label(
                                            hint,
                                            style::CAPTION,
                                            c::FAINT_FOREGROUND,
                                            cx,
                                        )),
                                )
                                .child(row().fixed_box().w_n(space::_64).h_n(space::_12).child(
                                    div().wh(px_val, space::_8).squircle_look(
                                        radius::XS,
                                        Look::new().fill(ink(bar_tone, cx)),
                                    ),
                                ))
                                .child(
                                    div()
                                        .fixed_box()
                                        .mono()
                                        .type_style(style::CAPTION.tabular())
                                        .muted_fg(cx)
                                        .child(format!("{}px", px_val as i32)),
                                )
                                .squircle_look(
                                    radius::MD,
                                    Look::new()
                                        .hover(ink(c::ACCENT, cx))
                                        .press(ink(c::ACCENT_PRESSED, cx)),
                                )
                        },
                    )),
                )
        };

    vstack_full(space::_16)
        .child(section_header(
            "space-scale",
            "间距阶与控件高度标尺",
            "tokens::space::*",
            cb.on_toast.clone(),
            cx,
        ))
        .child(
            wrap_row(space::_16)
                .w_full()
                .items_stretch()
                .child(ruler_card(
                    "ds-fnd-sp",
                    "间距阶 · tokens::space",
                    &SPACE_SPECS,
                    c::PRIMARY,
                ))
                .child(ruler_card(
                    "ds-fnd-rh",
                    "角色高度 · tokens::role",
                    &HEIGHT_SPECS,
                    c::NEON,
                )),
        )
}

fn render_radii(cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let strong = skin::hairline_strong(cx);
    vstack_full(space::_16)
        .child(section_header(
            "radii",
            "连续曲率超椭圆圆角阶",
            "tokens::radius::*",
            cb.on_toast.clone(),
            cx,
        ))
        .child(
            wrap_row(space::_12)
                .w_full()
                .items_stretch()
                .p_n(space::_20)
                .squircle_look(radius::SURFACE, window_look(cx))
                .children(
                    RADII
                        .iter()
                        .enumerate()
                        .map(|(i, &(name, symbol, hint, px_val))| {
                            let on_toast = cb.on_toast.clone();
                            let val = px_val.map_or_else(
                                || "capsule".to_string(),
                                |v| format!("{}px", v as i32),
                            );
                            let look = Look::new()
                                .fill(ink(c::CARD, cx))
                                .border(role::line::HAIRLINE, strong);
                            let box_el = center().w_full().h_n(space::_64).child(
                                div()
                                    .mono()
                                    .type_style(style::LABEL_MEDIUM.tabular())
                                    .fg(cx)
                                    .child(val),
                            );
                            let shaped = match px_val {
                                Some(r) => box_el.squircle_look(r, look).into_any_element(),
                                None => box_el.capsule_look(look).into_any_element(),
                            };
                            click_col(("ds-fnd-rad", i), space::_8)
                                .flex_1()
                                .min_w_n(width::_160)
                                .p_n(space::_10)
                                .on_click(move |_, w, cx| copy_token(symbol, &on_toast, w, cx))
                                .child(shaped)
                                .child(
                                    vstack(space::_2)
                                        .w_full()
                                        .min_w_0()
                                        .px_n(space::_2)
                                        .child(
                                            row_between_gap(space::_4)
                                                .child(
                                                    trunc_label(
                                                        name,
                                                        style::CAPTION_MEDIUM,
                                                        c::FOREGROUND,
                                                        cx,
                                                    )
                                                    .mono(),
                                                )
                                                .child(
                                                    faint_label(hint, style::CAPTION, cx).shrink0(),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .mono()
                                                .type_style(style::CAPTION)
                                                .muted_fg(cx)
                                                .truncate_line()
                                                .child(symbol),
                                        ),
                                )
                                .squircle_look(
                                    radius::XL,
                                    Look::new()
                                        .hover(ink(c::ACCENT, cx))
                                        .press(ink(c::ACCENT_PRESSED, cx)),
                                )
                        }),
                ),
        )
}

fn render_materials_and_shadows(cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let (line, strong, reduced) = (
        skin::hairline(cx),
        skin::hairline_strong(cx),
        frosted::reduced(cx),
    );
    let skins: [(&'static str, &'static str, &'static str, f32, Look); 9] = [
        (
            "skin::well(cx)",
            "凹槽井面",
            "代码与只读信息块 · radius::MD",
            radius::MD,
            skin::well(cx),
        ),
        (
            "skin::field(cx)",
            "输入面",
            "表单输入框标准底 · radius::LG",
            radius::LG,
            skin::field(cx),
        ),
        (
            "skin::group_card(cx)",
            "内发丝组卡",
            "无外影纯内发丝框 · radius::SURFACE",
            radius::SURFACE,
            skin::group_card(cx),
        ),
        (
            "skin::card(cx)",
            "静态卡片影",
            "亮色贴身短影 · 暗色顶光晕",
            radius::CARD,
            Look::new()
                .fill(ink(c::CARD, cx))
                .border(role::line::HAIRLINE, line)
                .shadows(skin::card(cx)),
        ),
        (
            "skin::stat(cx)",
            "凸起读数签",
            "分段选中格与指标签 · raised 影",
            radius::MD,
            skin::stat(cx),
        ),
        (
            "skin::popover(cx)",
            "弹出层影",
            "菜单、下拉与提示卡 · popover 影",
            radius::LG,
            Look::new()
                .fill(ink(c::POPOVER, cx))
                .border(role::line::HAIRLINE, strong)
                .shadows(skin::popover(cx)),
        ),
        (
            "skin::floating(cx)",
            "浮卡全影",
            "浮起卡片与实底玻璃退路 · float 影",
            radius::CARD,
            skin::floating(cx),
        ),
        (
            "skin::modal(cx)",
            "模态深影",
            "压在遮罩上的顶层弹窗 · modal 影",
            radius::SURFACE,
            Look::new()
                .fill(ink(c::CARD, cx))
                .border(role::line::HAIRLINE, strong)
                .shadows(skin::modal(cx)),
        ),
        (
            "skin::focus(cx)",
            "聚焦柔光",
            "3px 实环 + 柔光外晕 · focus 影",
            radius::LG,
            Look::new()
                .fill(ink(c::CARD, cx))
                .border(role::line::HAIRLINE, strong)
                .shadows(skin::focus(cx)),
        ),
    ];
    let (glass_toast, tint_toast, glass_btn_toast) = (
        cb.on_toast.clone(),
        cb.on_toast.clone(),
        cb.on_toast.clone(),
    );
    let tint_face = if reduced {
        Look::new()
            .fill(ink(c::AZURE, cx))
            .border(role::line::HAIRLINE, strong)
    } else {
        frosted::look(cx)
    };

    vstack_full(space::_16)
        .child(section_header("materials", "材质、深度影与液态玻璃", "primitives::skin::*", cb.on_toast.clone(), cx))
        .child(
            // 阴影展台不加 clip，留足内距与间距让 float / modal 远影自然展开
            wrap_row(space::_20)
                .w_full()
                .items_stretch()
                .pxy(space::_24, space::_28)
                .squircle_look(radius::SURFACE, window_look(cx))
                .children(skins.into_iter().enumerate().map(|(i, (symbol, title, desc, r, look))| {
                    let on_toast = cb.on_toast.clone();
                    click_col(("ds-fnd-mat", i), space::_8)
                        .flex_1()
                        .min_w_n(width::_240)
                        .p_n(space::_16)
                        .on_click(move |_, w, cx| copy_token(symbol, &on_toast, w, cx))
                        .child(row_between_gap(space::_8).child(label(title, style::LABEL_MEDIUM, cx)).child(Icon::Copy.el(icon::XS, ink(c::FAINT_FOREGROUND, cx))))
                        .child(muted_label(desc, style::CAPTION, cx))
                        .child(div().mono().type_style(style::CAPTION).faint_fg(cx).truncate_line().child(symbol))
                        .squircle_look(r, look)
                })),
        )
        .child(
            vstack(space::_12)
                .w_full()
                .p_n(space::_20)
                .squircle_look(radius::SURFACE, window_look(cx))
                .child(
                    row_between_gap(space::_8)
                        .child(label("液态玻璃折射材质（effects::frosted）", style::LABEL_MEDIUM, cx))
                        .child(token_chip("ds-fnd-frosted-chip", "frosted::card", cb.on_toast.clone(), cx)),
                )
                .child(
                    div()
                        .relative()
                        .w_full()
                        .min_h_n(width::_160)
                        .p_n(space::_16)
                        .squircle_look(radius::CARD, Look::new().fill(ink(c::MUTED, cx)).border(role::line::HAIRLINE, line).clip())
                        .child(
                            hstack(space::_8)
                                .absolute()
                                .inset_0()
                                .items_stretch()
                                .p_n(space::_14)
                                .child(div().flex_1().h_full().squircle_look(radius::LG, Look::new().fill(ink_alpha(c::NEON, 0.32, cx))))
                                .child(div().flex_1().h_full().squircle_look(radius::LG, Look::new().fill(ink_alpha(c::AZURE, 0.32, cx))))
                                .child(div().flex_1().h_full().squircle_look(radius::LG, Look::new().fill(ink_alpha(c::SOL, 0.34, cx)))),
                        )
                        .child(
                            vstack_full(space::_10)
                                .relative()
                                .child(
                                    frosted::card(
                                        click_col("ds-fnd-glass-card", space::_4)
                                            .w_full()
                                            .on_click(move |_, w, cx| copy_token("frosted::card", &glass_toast, w, cx)),
                                        Rounding::squircle(radius::CARD),
                                        cx,
                                    )
                                    .p_n(space::_14)
                                    .child(label("frosted::card · GPU 折射液态玻璃", style::LABEL_MEDIUM, cx))
                                    .child(muted_label(
                                        if reduced { "当前已退回实底浮卡 skin::floating(cx)" } else { "blur(8px) · saturate(150%) · 鼠标追光高光" },
                                        style::CAPTION,
                                        cx,
                                    )),
                                )
                                .child(
                                    wrap_row(space::_10)
                                        .child(
                                            frosted::dress_with(
                                                click_row("ds-fnd-glass-tint", space::_6).on_click(move |_, w, cx| {
                                                    copy_token("GlassSpec::capsule().tint(palette::AZURE)", &tint_toast, w, cx)
                                                }),
                                                Rounding::capsule(),
                                                tint_face,
                                                GlassSpec::capsule().tint(c::AZURE).interactive(true).id("ds-fnd-glass-tint-layer"),
                                                cx,
                                            )
                                            .pxy(space::_14, space::_8)
                                            .child(tone_label("蓝色染色玻璃胶囊", style::LABEL_MEDIUM, c::AZURE_INK, cx)),
                                        )
                                        .child(
                                            Button::new("ds-fnd-glass-btn")
                                                .variant(ButtonVariant::Glass)
                                                .size(ControlSize::Small)
                                                .leading(Icon::Sparkle)
                                                .label("Glass 按钮")
                                                .on_click(move |_, w, cx| copy_token("ButtonVariant::Glass", &glass_btn_toast, w, cx)),
                                        ),
                                ),
                        ),
                ),
        )
}

pub(super) fn render(cb: &ShowcaseCallbacks, cx: &App) -> Div {
    vstack_full(space::_28)
        .child(render_status_bar(cx))
        .child(render_surfaces_and_borders(cb, cx))
        .child(render_brand_and_semantic(cb, cx))
        .child(render_typography_scale(cb, cx))
        .child(render_spacing_and_heights(cb, cx))
        .child(render_radii(cb, cx))
        .child(render_materials_and_shadows(cb, cx))
}
