// [INPUT]: 依赖 gpui-kit（div、canvas、px、App、ElementId、HighlightStyle、Hsla、IntoElement、SharedString、StrikethroughStyle、StyledText），components::{avatar::{Avatar, AvatarKind}, button::Button, plan_coin::{PlanCoin, PlanCoinSize, PlanCoinTone}}, foundation::{control::ControlSize, palette, theme::{ink, ink_alpha}, tokens::{avatar_size, style, radius, space}}, primitives::{dsl, picture::Picture, skin, surface::Look}, 同级 path::{build_qr_modules, paint_metaball_lockup, paint_qr_matrix} 与 super::{MembershipPassCta, MembershipPassRegisterRow}。
// [OUTPUT]: 提供三联票根渲染函数 build_stub1、build_stub2、build_stub3。
// [POS]: components::membership_pass_card 的三联内容排版子模块，负责 01 身份头/QR/档名、02 成员药丸/12 格容量计量条/双徽标胶桥、03 PLAN REGISTER 细线账表与吸底主按钮。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::components::avatar::{Avatar, AvatarKind};
use crate::components::button::Button;
use crate::components::plan_coin::{PlanCoin, PlanCoinSize, PlanCoinTone};
use crate::foundation::control::ControlSize;
use crate::foundation::palette as c;
use crate::foundation::theme::{ink, ink_alpha};
use crate::foundation::tokens::{avatar_size, radius, space};
use crate::primitives::dsl::*;
use crate::primitives::picture::Picture;
use crate::primitives::skin;
use crate::primitives::surface::Look;

use super::path::{build_qr_modules, paint_metaball_lockup, paint_qr_matrix};
use super::{MembershipPassCta, MembershipPassRegisterRow};

fn struck_text(text: String) -> StyledText {
    let len = text.len();
    StyledText::new(text).with_highlights(vec![(
        0..len,
        HighlightStyle {
            strikethrough: Some(StrikethroughStyle {
                thickness: px(1.0),
                color: None,
            }),
            ..Default::default()
        },
    )])
}

/// 票根 01：身份头 · 档位方点 · CURRENT 行内标 · QR · 大字档名与价格
#[allow(clippy::too_many_arguments)]
pub(super) fn build_stub1(
    is_grid: bool,
    stub_h: f32,
    pad_x: f32,
    pad_y: f32,
    accent: Hsla,
    tone: PlanCoinTone,
    headline_main: SharedString,
    is_current: bool,
    serial: &SharedString,
    tier_name: SharedString,
    price_usd: u32,
    strike_price_usd: Option<u32>,
    billing_label: SharedString,
    cx: &App,
) -> Div {
    let fg = ink(c::FOREGROUND, cx);

    let qr_modules = build_qr_modules(&format!("cell-pass:{tier_name}:{serial}"));
    let qr_side = if is_grid { 52.0 } else { 72.0 };
    let qr = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| paint_qr_matrix(window, bounds, &qr_modules, fg),
    )
    .sq(qr_side);

    let head_row = hstack(space::_6)
        .justify_between()
        .h_n(space::_20)
        .child(
            hstack(space::_6)
                .min_w_0()
                .child(div().sq(space::_6).squircle_look(radius::XS, Look::new().fill(accent)))
                .child(
                    label(headline_main, style::CAPTION_MEDIUM, cx)
                        .min_w_0()
                        .truncate()
                        .mono(),
                ),
        )
        .child(
            hstack(space::_6)
                .fixed_box()
                .when(is_current, |d| {
                    d.child(
                        label("CURRENT", style::CAPTION, cx)
                            .pxy(space::_6, space::_2)
                            .mono()
                            .capsule_look(Look::new().fill(ink(c::MUTED, cx))),
                    )
                })
                .child(
                    faint_label(format!("NO. {serial}"), style::CAPTION.tabular(), cx)
                        .mono(),
                ),
        );

    let price_block = col()
        .items_end()
        .child(
            hstack(space::_6)
                .child(PlanCoin::new(tone).size(if is_grid {
                    PlanCoinSize::Badge
                } else {
                    PlanCoinSize::Md
                }))
                .child(
                    label(tier_name, if is_grid { style::HEAD } else { style::PAGE }, cx),
                ),
        )
        .child(
            div()
                .mt_n(space::_6)
                .flex()
                .items_baseline()
                .gap_n(space::_4)
                .mono()
                .type_style(style::CAPTION.tabular())
                .when_some(strike_price_usd.filter(|&s| s > price_usd), |d, strike| {
                    d.child(
                        div()
                            .text_color(ink_alpha(c::FAINT_FOREGROUND, 0.55, cx))
                            .child(struck_text(format!("${strike}"))),
                    )
                })
                .child(div().type_style(style::CAPTION_MEDIUM.tabular()).fg(cx).child(format!("${price_usd}/MO"))),
        )
        .child(
            faint_label(billing_label, style::CAPTION.tabular(), cx)
                .mt_n(space::_2)
                .mono(),
        );

    col()
        .h_n(stub_h)
        .justify_between()
        .pxy(pad_x, pad_y)
        .child(head_row)
        .child(
            div()
                .flex()
                .items_end()
                .justify_between()
                .gap_n(space::_10)
                .child(qr)
                .child(price_block),
        )
}

/// 票根 02：成员预览药丸 · 12 格容量块计量条 · 双徽标胶桥与能力标签
#[allow(clippy::too_many_arguments)]
pub(super) fn build_stub2(
    is_grid: bool,
    stub_h: f32,
    pad_x: f32,
    pad_y: f32,
    accent: Hsla,
    sheet_bg: Hsla,
    tone: PlanCoinTone,
    member_handle: SharedString,
    member_name: Option<SharedString>,
    member_photo: Option<Picture>,
    capacity_label: SharedString,
    capacity_filled: usize,
    capacity_total: usize,
    capacity_readout: SharedString,
    capability_tags: &[SharedString],
    cx: &App,
) -> Div {
    let fg = ink(c::FOREGROUND, cx);
    let hairline = skin::hairline(cx);

    let member_row = hstack(space::_8)
        .justify_between()
        .when_some(member_name, |d, name| {
            d.child(
                hstack(space::_6)
                    .min_w_0()
                    .pxy(space::_8, space::_4)
                    .child(
                        Avatar::new(AvatarKind::Person, avatar_size::INLINE)
                            .name(name.clone())
                            .photo(member_photo),
                    )
                    .child(label(name, style::CAPTION_MEDIUM, cx).max_w_n(80.0).truncate())
                    .child(PlanCoin::new(tone).size(PlanCoinSize::Inline))
                    .capsule_look(Look::new().fill(ink(c::MUTED, cx)).border(1.0, hairline)),
            )
        })
        .child(
            muted_label(member_handle, style::CAPTION, cx)
                .min_w_0()
                .truncate()
                .mono(),
        );

    let filled_n = capacity_filled.min(capacity_total);
    let empty_block = ink(c::MUTED, cx);
    let filled_block = ink_alpha(c::FOREGROUND, 0.85, cx);
    let meter_blocks = (0..capacity_total).map(|idx| {
        let block_fill = if filled_n > 0 && idx + 1 == filled_n {
            accent
        } else if idx < filled_n {
            filled_block
        } else {
            empty_block
        };
        div()
            .flex_1()
            .h_n(space::_10)
            .squircle_look(radius::XS, Look::new().fill(block_fill))
    });

    let meter_section = vstack(space::_6)
        .child(faint_label(capacity_label, style::CAPTION, cx).truncate().mono())
        .child(
            hstack(space::_8)
                .child(hstack(space::_2).flex_1().children(meter_blocks))
                .child(
                    label(capacity_readout, style::CAPTION_MEDIUM.tabular(), cx)
                        .fixed_box()
                        .mono(),
                ),
        );

    let (lock_w, lock_h) = if is_grid { (74.0, 32.0) } else { (104.0, 44.0) };
    let lockup = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| paint_metaball_lockup(window, bounds, fg, sheet_bg),
    )
    .fixed_box()
    .wh(lock_w, lock_h);

    let tags_line: String = capability_tags
        .iter()
        .map(|s| s.as_ref())
        .collect::<Vec<_>>()
        .join(" · ");

    let stub2_foot = hstack(space::_10)
        .min_h_n(36.0)
        .child(lockup)
        .child(faint_label(tags_line, style::CAPTION, cx).grow().mono());

    col()
        .h_n(stub_h)
        .justify_between()
        .pxy(pad_x, pad_y)
        .child(member_row)
        .child(meter_section)
        .child(stub2_foot)
}

/// 票根 03：细线 PLAN REGISTER 账表 + 吸底序号栏与主按钮
#[allow(clippy::too_many_arguments)]
pub(super) fn build_stub3(
    is_grid: bool,
    pad_x: f32,
    pad_y: f32,
    accent: Hsla,
    register_title: SharedString,
    register_note: Option<SharedString>,
    register_rows: Vec<MembershipPassRegisterRow>,
    footer_mark: SharedString,
    serial: SharedString,
    cta: Option<MembershipPassCta>,
    cx: &App,
) -> Div {
    let row_count = register_rows.len();

    let rows_el = register_rows.into_iter().map(|reg_row| {
        div()
            .flex()
            .items_baseline()
            .gap_n(space::_8)
            .py_n(space::_6)
            .hairline_t(cx)
            .child(
                muted_label(reg_row.code, style::CAPTION, cx)
                    .w_n(space::_32)
                    .fixed_box()
                    .mono(),
            )
            .child(label(reg_row.capability, style::CAPTION, cx).grow())
            .when(!is_grid, |d| {
                d.child(muted_label(reg_row.tier_tag, style::CAPTION, cx).fixed_box())
            })
    });

    let register_block = col()
        .child(
            div()
                .flex()
                .items_baseline()
                .justify_between()
                .gap_n(space::_8)
                .pb_n(space::_6)
                .hairline_b(cx)
                .child(label(register_title, style::CAPTION_MEDIUM, cx).truncate().mono())
                .child(
                    faint_label(row_count.to_string(), style::CAPTION.tabular(), cx)
                        .fixed_box()
                        .mono(),
                ),
        )
        .when_some(register_note, |d, note| {
            d.child(muted_label(note, style::CAPTION, cx).pt_n(space::_8))
        })
        .child(
            div()
                .flex()
                .items_baseline()
                .gap_n(space::_8)
                .ptb(space::_6, space::_4)
                .mono()
                .type_style(style::CAPTION)
                .faint_fg(cx)
                .child(div().w_n(space::_32).fixed_box().child("AREA"))
                .child(div().flex_1().child("BENEFIT"))
                .when(!is_grid, |d| d.child(div().fixed_box().child("TIER"))),
        )
        .child(col().pb_n(space::_12).children(rows_el));

    let footer_block = vstack(space::_10)
        .mt_auto()
        .pt_n(space::_12)
        .hairline_t(cx)
        .child(
            hstack(space::_8)
                .justify_between()
                .mono()
                .type_style(style::CAPTION.tabular())
                .faint_fg(cx)
                .child(footer_mark)
                .child(
                    hstack(space::_4)
                        .fg(cx)
                        .child(
                            div()
                                .wh(space::_4, space::_4)
                                .squircle_look(radius::XS, Look::new().fill(accent)),
                        )
                        .child(serial),
                ),
        )
        .when_some(cta, |d, cta| {
            let mut btn = Button::new(cta.id)
                .variant(cta.variant)
                .size(if is_grid {
                    ControlSize::Medium
                } else {
                    ControlSize::Small
                })
                .label(cta.label)
                .disabled(cta.disabled)
                .full_width();
            if let Some(cb) = cta.on_click {
                btn = btn.on_click(move |ev, w, cx| cb(ev, w, cx));
            }
            d.child(btn)
        });

    col()
        .flex_1()
        .pxy(pad_x, pad_y)
        .child(register_block)
        .child(footer_block)
}
