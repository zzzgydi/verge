// [INPUT]: 依赖主题、色样表、头像、按钮与徽标。
// [OUTPUT]: 提供主题状态条、表面与语义色对照。
// [POS]: 使用真实组件展示配色与交互。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use super::specs::{
    BORDER_SPECS, BRAND_SWATCHES, POLARITY_TOKENS, SEMANTIC_SWATCHES, SURFACE_SWATCHES, Swatch,
};
use super::{
    ShowcaseCallbacks, copy_token, interactive_look, section_header, token_chip, window_look,
};
use crate::components::avatar::{Avatar, AvatarKind};
use crate::components::badge::{Badge, BadgeVariant};
use crate::components::button::{Button, ButtonVariant};
use crate::components::toast::ToastKind;
use crate::effects::frosted;
use crate::foundation::theme::{ink, ink_alpha, is_dark};
use crate::foundation::tokens::{avatar_size, icon, radius, role, space, width};
use crate::foundation::{Tone, control::ControlSize, icons::Icon, palette as c, typeface};
use crate::primitives::{
    dsl::*,
    skin,
    surface::{Look, Surface},
};
use gpui_kit::*;

fn tone_at(tone: Tone, dark: bool) -> Hsla {
    let raw = tone.of(dark);
    rgba(raw).into()
}

fn hex_label(tone: Tone, dark: bool) -> String {
    let raw = tone.of(dark);
    let (rgb, alpha) = (raw >> 8, raw & 0xFF);
    if alpha == 0xFF {
        format!("#{:06X}", rgb)
    } else {
        format!("#{:06X} · {}%", rgb, (alpha * 100 + 127) / 255)
    }
}

fn swatch_grid(
    prefix: &'static str,
    items: &[Swatch],
    min_w: f32,
    cb: &ShowcaseCallbacks,
    cx: &App,
) -> Surface<Div> {
    let (dark, line) = (is_dark(cx), skin::hairline(cx));
    wrap_row(space::_12)
        .w_full()
        .items_stretch()
        .p_n(space::_20)
        .squircle_look(radius::SURFACE, Look::new().fill(ink(c::MUTED, cx)))
        .children(
            items
                .iter()
                .enumerate()
                .map(|(i, &(name, symbol, hint, fill, sample_ink))| {
                    let on_toast = cb.on_toast.clone();
                    click_col((prefix, i), space::_8)
                        .flex_1()
                        .min_w_n(min_w)
                        .p_n(space::_10)
                        .on_click(move |_, w, cx| copy_token(symbol, &on_toast, w, cx))
                        .child(
                            vstack(space::_8)
                                .w_full()
                                .h_n(space::_64)
                                .justify_between()
                                .p_n(space::_10)
                                .squircle_look(
                                    radius::LG,
                                    Look::new()
                                        .fill(ink(fill, cx))
                                        .border(role::line::HAIRLINE, line),
                                )
                                .child(
                                    row_between()
                                        .child(
                                            div()
                                                .mono()
                                                .type_style(style::CAPTION.tabular())
                                                .text_color(ink_alpha(sample_ink, 0.82, cx))
                                                .truncate_line()
                                                .child(hex_label(fill, dark)),
                                        )
                                        .child(
                                            Icon::Copy
                                                .el(icon::XS, ink_alpha(sample_ink, 0.55, cx)),
                                        ),
                                )
                                .child(tone_label("Aa", style::LABEL_MEDIUM, sample_ink, cx)),
                        )
                        .child(
                            vstack(space::_2)
                                .w_full()
                                .min_w_0()
                                .px_n(space::_2)
                                .child(
                                    row_between_gap(space::_6)
                                        .child(trunc_label(
                                            name,
                                            style::LABEL_MEDIUM,
                                            c::FOREGROUND,
                                            cx,
                                        ))
                                        .child(faint_label(hint, style::CAPTION, cx).shrink0()),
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
                        .squircle_look(radius::XL, interactive_look(c::CARD, line, cx))
                }),
        )
}

pub(super) fn render_status_bar(cx: &App) -> Surface<Div> {
    let (dark, reduced, family) = (is_dark(cx), frosted::reduced(cx), typeface::family(cx));
    wrap_row(space::_8)
        .w_full()
        .justify_between()
        .pxy(space::_16, space::_12)
        .child(
            wrap_row(space::_8)
                .child(
                    Badge::new(if dark {
                        "Dark · 暗色主题"
                    } else {
                        "Light · 亮色主题"
                    })
                    .variant(BadgeVariant::Outline)
                    .icon(if dark { Icon::Moon } else { Icon::Sun }),
                )
                .child(
                    Badge::new(format!("{family} + {}", typeface::MONO))
                        .variant(BadgeVariant::Secondary),
                )
                .child(
                    Badge::new(if reduced {
                        "降低透明度 · 实底退路"
                    } else {
                        "GPU 液态玻璃就绪"
                    })
                    .variant(BadgeVariant::Secondary),
                ),
        )
        .child(faint_label(
            "点击任意色卡、行或芯片复制精确令牌符号",
            style::CAPTION,
            cx,
        ))
        .squircle_look(
            radius::XL,
            Look::new()
                .fill(ink(c::CARD, cx))
                .border(role::line::HAIRLINE, skin::hairline(cx)),
        )
}

pub(super) fn render_surfaces_and_borders(cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let dark = is_dark(cx);
    let polarity_card = |title: &'static str, panel_dark: bool, active: bool| {
        let (fg, muted_fg, border) = (
            tone_at(c::FOREGROUND, panel_dark),
            tone_at(c::MUTED_FOREGROUND, panel_dark),
            tone_at(c::HAIRLINE_STRONG, panel_dark),
        );
        vstack(space::_10)
            .flex_1()
            .min_w_n(width::_240)
            .p_n(space::_16)
            .squircle_look(
                radius::SURFACE,
                Look::new()
                    .fill(tone_at(c::WINDOW, panel_dark))
                    .border(role::line::HAIRLINE, border),
            )
            .child(
                row_between_gap(space::_8)
                    .child(
                        div()
                            .type_style(style::LABEL_MEDIUM)
                            .text_color(fg)
                            .child(title),
                    )
                    .child(
                        div()
                            .mono()
                            .type_style(style::CAPTION)
                            .text_color(muted_fg)
                            .child(if active {
                                "当前主题"
                            } else {
                                "对照极性"
                            }),
                    ),
            )
            .child(
                vstack(space::_6)
                    .w_full()
                    .p_n(space::_12)
                    .squircle_look(
                        radius::CARD,
                        Look::new()
                            .fill(tone_at(c::CARD, panel_dark))
                            .border(role::line::HAIRLINE, border),
                    )
                    .children(POLARITY_TOKENS.into_iter().map(|(name, tone)| {
                        row_between_gap(space::_8)
                            .child(
                                hstack(space::_8)
                                    .min_w_0()
                                    .child(
                                        div().sq(space::_14).squircle_look(
                                            radius::SM,
                                            Look::new()
                                                .fill(tone_at(tone, panel_dark))
                                                .border(role::line::HAIRLINE, border),
                                        ),
                                    )
                                    .child(
                                        div()
                                            .mono()
                                            .type_style(style::CAPTION)
                                            .text_color(fg)
                                            .truncate_line()
                                            .child(name),
                                    ),
                            )
                            .child(
                                div()
                                    .mono()
                                    .type_style(style::CAPTION.tabular())
                                    .text_color(muted_fg)
                                    .shrink0()
                                    .child(hex_label(tone, panel_dark)),
                            )
                    })),
            )
    };

    vstack_full(space::_16)
        .child(section_header(
            "pal-surface",
            "语义表面、墨色阶与发丝线",
            "palette::*",
            cb.on_toast.clone(),
            cx,
        ))
        .child(swatch_grid(
            "ds-fnd-surf",
            &SURFACE_SWATCHES,
            width::_160,
            cb,
            cx,
        ))
        .child(
            vstack_full(space::_14)
                .p_n(space::_20)
                .squircle_look(radius::SURFACE, window_look(cx))
                .child(wrap_row(space::_12).w_full().items_stretch().children(
                    BORDER_SPECS.into_iter().enumerate().map(
                        |(i, (symbol, title, desc, tone, stroke_w))| {
                            let on_toast = cb.on_toast.clone();
                            click_col(("ds-fnd-line", i), space::_6)
                                .flex_1()
                                .min_w_n(width::_240)
                                .p_n(space::_14)
                                .on_click(move |_, w, cx| copy_token(symbol, &on_toast, w, cx))
                                .child(
                                    row_between_gap(space::_8)
                                        .child(label(title, style::LABEL_MEDIUM, cx))
                                        .child(
                                            div()
                                                .mono()
                                                .type_style(style::CAPTION.tabular())
                                                .muted_fg(cx)
                                                .child(hex_label(tone, dark)),
                                        ),
                                )
                                .child(div().w_full().h_n(stroke_w).bg_tone(tone, cx))
                                .child(faint_label(desc, style::CAPTION, cx))
                                .child(
                                    div()
                                        .mono()
                                        .type_style(style::CAPTION)
                                        .muted_fg(cx)
                                        .truncate_line()
                                        .child(symbol),
                                )
                                .squircle_look(
                                    radius::CARD,
                                    interactive_look(c::CARD, ink(tone, cx), cx),
                                )
                        },
                    ),
                ))
                .child(
                    row_between_gap(space::_12)
                        .flex_wrap()
                        .p_n(space::_14)
                        .squircle_look(
                            radius::CARD,
                            Look::new()
                                .fill(ink(c::CARD, cx))
                                .border(role::line::HAIRLINE, skin::hairline_strong(cx))
                                .shadows([skin::focus_ring(cx)]),
                        )
                        .child(
                            vstack(space::_2)
                                .min_w_0()
                                .child(label(
                                    "键盘焦点外环 · skin::focus_ring(cx)",
                                    style::LABEL_MEDIUM,
                                    cx,
                                ))
                                .child(muted_label(
                                    "盒外 2px palette::RING 实环，由 control::key_focus 统一挂载",
                                    style::CAPTION,
                                    cx,
                                )),
                        )
                        .child(token_chip(
                            "ds-fnd-ring-chip",
                            "palette::RING",
                            cb.on_toast.clone(),
                            cx,
                        )),
                ),
        )
        .child(
            wrap_row(space::_12)
                .w_full()
                .items_stretch()
                .child(polarity_card("Light · 亮色极性原值", false, !dark))
                .child(polarity_card("Dark · 暗色极性原值", true, dark)),
        )
}

pub(super) fn render_brand_and_semantic(cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let line = skin::hairline(cx);
    let photon_toast = cb.on_toast.clone();
    let semantic_rows: [(&'static str, &'static str, Tone, Icon, ToastKind); 4] = [
        (
            "palette::SUCCESS",
            "连接正常 · 端到端加密已就绪",
            c::SUCCESS,
            Icon::CheckOk,
            ToastKind::Success,
        ),
        (
            "palette::WARNING",
            "本月额度已使用 85%",
            c::WARNING,
            Icon::Alert,
            ToastKind::Warning,
        ),
        (
            "palette::DESTRUCTIVE",
            "消息发送失败 · 点击重试",
            c::DESTRUCTIVE,
            Icon::CrossCircle,
            ToastKind::Error,
        ),
        (
            "palette::INFO",
            "已同步最新桌面令牌版本",
            c::INFO,
            Icon::Info,
            ToastKind::Info,
        ),
    ];

    vstack_full(space::_16)
        .child(section_header(
            "pal-brand",
            "品牌主题粉与语义状态",
            "palette::NEON",
            cb.on_toast.clone(),
            cx,
        ))
        .child(swatch_grid(
            "ds-fnd-brand",
            &BRAND_SWATCHES,
            width::_160,
            cb,
            cx,
        ))
        .child(
            vstack_full(space::_10)
                .p_n(space::_16)
                .squircle_look(radius::SURFACE, window_look(cx))
                .child(muted_label(
                    "克制点睛 · 仅用于 Lucy 头像、品牌光学钮与粉字高光",
                    style::CAPTION_MEDIUM,
                    cx,
                ))
                .child(
                    wrap_row(space::_14)
                        .w_full()
                        .child(Avatar::new(AvatarKind::Bot, avatar_size::CARD).name("Lucy"))
                        .child(
                            Button::new("ds-fnd-photon-btn")
                                .variant(ButtonVariant::Photon)
                                .size(ControlSize::Small)
                                .leading(Icon::Sparkle)
                                .label("Photon 光钮")
                                .on_click(move |_, w, cx| {
                                    copy_token("ButtonVariant::Photon", &photon_toast, w, cx)
                                }),
                        )
                        .child(tone_label(
                            "Cell Signature Pink · palette::NEON_TYPE",
                            style::LABEL_MEDIUM,
                            c::NEON_TYPE,
                            cx,
                        )),
                ),
        )
        .child(swatch_grid(
            "ds-fnd-sem",
            &SEMANTIC_SWATCHES,
            width::_200,
            cb,
            cx,
        ))
        .child(
            vstack_full(space::_14)
                .p_n(space::_20)
                .squircle_look(
                    radius::SURFACE,
                    Look::new()
                        .fill(ink(c::CARD, cx))
                        .border(role::line::HAIRLINE, line),
                )
                .child(
                    row_between_gap(space::_12)
                        .flex_wrap()
                        .child(label("语义徽章、禁用态与状态反馈", style::LABEL_MEDIUM, cx))
                        .child(token_chip(
                            "ds-fnd-dis-chip",
                            "role::state::DISABLED",
                            cb.on_toast.clone(),
                            cx,
                        )),
                )
                .child(
                    wrap_row(space::_10)
                        .w_full()
                        .child(Badge::new("Primary").variant(BadgeVariant::Primary))
                        .child(Badge::new("Secondary").variant(BadgeVariant::Secondary))
                        .child(
                            Badge::new("Danger")
                                .variant(BadgeVariant::Danger)
                                .icon(Icon::Alert),
                        )
                        .child(
                            Badge::new("Outline")
                                .variant(BadgeVariant::Outline)
                                .icon(Icon::Info),
                        )
                        .child(
                            Badge::new("Beta")
                                .variant(BadgeVariant::Beta)
                                .icon(Icon::Sparkle),
                        )
                        .child(
                            Button::new("ds-fnd-btn-dis")
                                .variant(ButtonVariant::Primary)
                                .size(ControlSize::Small)
                                .label(format!("Disabled · {:.1}", role::state::DISABLED))
                                .disabled(true),
                        ),
                )
                .child(wrap_row(space::_10).w_full().items_stretch().children(
                    semantic_rows.into_iter().enumerate().map(
                        |(i, (symbol, msg, tone, glyph, kind))| {
                            let on_toast = cb.on_toast.clone();
                            click_row(("ds-fnd-state", i), space::_10)
                                .flex_1()
                                .min_w_n(width::_240)
                                .pxy(space::_12, space::_10)
                                .on_click(move |_, w, cx| {
                                    on_toast(kind, format!("{symbol} · {msg}").into(), w, cx)
                                })
                                .child(
                                    center_sq(space::_28)
                                        .child(glyph.el(icon::MD, ink(tone, cx)))
                                        .squircle_look(
                                            radius::MD,
                                            Look::new().fill(ink_alpha(tone, 0.14, cx)),
                                        ),
                                )
                                .child(
                                    grow_col_gap(space::_2)
                                        .child(trunc_label(
                                            msg,
                                            style::LABEL_MEDIUM,
                                            c::FOREGROUND,
                                            cx,
                                        ))
                                        .child(
                                            div()
                                                .mono()
                                                .type_style(style::CAPTION)
                                                .muted_fg(cx)
                                                .truncate_line()
                                                .child(symbol),
                                        ),
                                )
                                .squircle_look(radius::LG, interactive_look(c::MUTED, line, cx))
                        },
                    ),
                )),
        )
}
