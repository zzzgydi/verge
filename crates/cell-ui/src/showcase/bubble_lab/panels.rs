// [INPUT]: 依赖生产气泡几何、画笔、消息行和实验室状态。
// [OUTPUT]: 提供轮廓放大视图与布局压力矩阵。
// [POS]: 气泡实验室的几何对照与极端样本。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use super::super::{ShowcaseCallbacks, ShowcaseState};
use super::{
    F_BOT, F_MID, F_ONE, F_TOP, FORMS, G_BOT, G_TOP, LabLocal, marks, resolve_theme, switch_chip,
};
use crate::chat::{
    BubbleQuote, BubbleSender, ChatRow, GroupChatRow, MessageBubble, bubble_colors_in,
};
use crate::components::avatar::{Avatar, AvatarKind};
use crate::components::badge::{Badge, BadgeVariant};
use crate::components::segmented::{SegmentItem, Segmented};
use crate::foundation::palette as c;
use crate::foundation::theme::{ink, ink_alpha};
use crate::foundation::tokens::{avatar_size, bubble as B, radius, space, width};
use crate::geometry::bubble::{BubbleForm, BubbleSide, UNIT, bubble_drop, bubble_outline};
use crate::geometry::{KAPPA, Outline};
use crate::primitives::dsl::*;
use crate::primitives::paint::{fill, stroke};
use crate::primitives::skin;
use crate::primitives::surface::Look;
use gpui_kit::*;

fn line_path(a: [f32; 2], b: [f32; 2]) -> Outline {
    let mut o = Outline::new();
    o.move_to(a);
    o.line_to(b);
    o
}

fn circle_path(cx: f32, cy: f32, r: f32) -> Outline {
    let k = r * KAPPA;
    let mut o = Outline::new();
    o.move_to([cx, cy - r]);
    o.cubic_to([cx + k, cy - r], [cx + r, cy - k], [cx + r, cy]);
    o.cubic_to([cx + r, cy + k], [cx + k, cy + r], [cx, cy + r]);
    o.cubic_to([cx - k, cy + r], [cx - r, cy + k], [cx - r, cy]);
    o.cubic_to([cx - r, cy - k], [cx - k, cy - r], [cx, cy - r]);
    o.close();
    o
}

pub(super) fn render_microscope(
    state: &ShowcaseState,
    local: &LabLocal,
    cb: &ShowcaseCallbacks,
    cx: &App,
) -> impl IntoElement {
    let (form, form_name, is_grp) = FORMS[local.form_idx % FORMS.len()];
    let side = if is_grp || !state.bubble_outgoing {
        BubbleSide::Incoming
    } else {
        BubbleSide::Outgoing
    };
    let dress = if state.bubble_outgoing {
        BubbleSide::Outgoing
    } else {
        BubbleSide::Incoming
    };
    let colors = bubble_colors_in(dress, &resolve_theme(local.theme_idx).0, cx);
    let scale = if local.zoom_5x { 5.0_f32 } else { 3.5_f32 };
    let drop_px = bubble_drop(form);
    let (grid, guides) = (local.show_grid, local.show_guides);
    let (g_fine, g_maj, g_axis, av_bg, av_bd, fg) = (
        ink_alpha(c::HAIRLINE, 0.9, cx),
        ink(c::HAIRLINE_STRONG, cx),
        ink_alpha(c::INFO, 0.72, cx),
        ink_alpha(c::AURA_MINT, 0.48, cx),
        ink(c::BORDER_STRONG, cx),
        ink(c::FOREGROUND, cx),
    );

    let scope = canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, _, window: &mut Window, _| {
            let (cw, ch): (f32, f32) = (bounds.size.width.into(), bounds.size.height.into());
            if cw <= 8.0 || ch <= 8.0 {
                return;
            }
            let (bw, bh) = (72.0_f32, UNIT);
            let eff = scale
                .min(((cw - space::_48) / (bw + 24.0)).max(1.5))
                .min(((ch - space::_32) / (bh + drop_px + 8.0)).max(1.5));
            if grid {
                let (step, maj) = (eff * 2.0, eff * 10.0);
                let (mut x, mut y) = (0.0, 0.0);
                while x <= cw {
                    let m = (x % maj).abs() < 0.5;
                    stroke(
                        window,
                        bounds,
                        &line_path([x, 0.0], [x, ch]),
                        if m { 0.8 } else { 0.4 },
                        if m { g_maj } else { g_fine },
                    );
                    x += step;
                }
                while y <= ch {
                    let m = (y % maj).abs() < 0.5;
                    stroke(
                        window,
                        bounds,
                        &line_path([0.0, y], [cw, y]),
                        if m { 0.8 } else { 0.4 },
                        if m { g_maj } else { g_fine },
                    );
                    y += step;
                }
            }
            let (sw, sh) = (bw * eff, bh * eff);
            let ox = ((cw - sw) * 0.5).max(space::_20);
            let oy = ((ch - sh - drop_px * eff) * 0.5).max(space::_16);
            let scaled = bubble_outline(side, form, bw, bh, [0.0, 0.0])
                .map(|[x, y]| [ox + x * eff, oy + y * eff]);
            if is_grp {
                let r = 16.0 * eff * 0.42;
                let cx_a = ox - 10.0 * eff * 0.45 - r;
                if cx_a - r > 2.0 {
                    let c0 = circle_path(cx_a, oy + sh - r, r);
                    fill(window, bounds, &c0, av_bg, false);
                    stroke(window, bounds, &c0, 1.0, av_bd);
                }
            }
            if guides {
                let wx = if side == BubbleSide::Outgoing {
                    ox + sw
                } else {
                    ox
                };
                let by = oy + sh;
                stroke(window, bounds, &line_path([wx, 0.0], [wx, ch]), 1.0, g_axis);
                stroke(window, bounds, &line_path([0.0, by], [cw, by]), 1.0, g_axis);
                if drop_px > 0.05 {
                    let dy = by + drop_px * eff;
                    stroke(window, bounds, &line_path([0.0, dy], [cw, dy]), 0.8, g_axis);
                }
            }
            fill(window, bounds, &scaled, colors.top, false);
            stroke(window, bounds, &scaled, 1.6, fg);
        },
    )
    .w_full()
    .h_n(220.0);

    let (u_z, u_g, u_a) = (
        cb.on_update_state.clone(),
        cb.on_update_state.clone(),
        cb.on_update_state.clone(),
    );
    let tags = [
        format!("形态：{form_name}"),
        format!("CORNER_RADIUS {}px", B::CORNER_RADIUS as i32),
        format!("JOIN_RADIUS {}px", B::JOIN_RADIUS as i32),
        format!("UNIT {}px", UNIT as i32),
        format!("bubble_drop {drop_px:.1}px"),
        format!("MIN_WIDTH {}px", B::MIN_WIDTH as i32),
    ];

    vstack_full(space::_12)
        .min_w_0()
        .p_n(space::_20)
        .squircle_look(
            radius::SURFACE,
            Look::new().fill(ink(c::MUTED, cx)).border(1.0, skin::hairline(cx)),
        )
        .child(
            wrap_row(space::_12)
                .justify_between()
                .child(
                    vstack(space::_2)
                        .min_w_0()
                        .child(label("矢量轮廓显微镜（geometry::bubble::bubble_outline）", style::BASE_MEDIUM, cx))
                        .child(muted_label(
                            "直接绘制生产 bubble_outline：验证连续曲率角、接缝角 JOIN_RADIUS 与下垂量 bubble_drop",
                            style::CAPTION,
                            cx,
                        )),
                )
                .child(
                    wrap_row(space::_8)
                        .child(
                            Segmented::new(
                                "ds-blab-zoom",
                                vec![SegmentItem::new("3.5", "3.5×"), SegmentItem::new("5.0", "5×")],
                                if local.zoom_5x { "5.0" } else { "3.5" },
                            )
                            .on_change(move |v, w, cx| {
                                cx.default_global::<LabLocal>().zoom_5x = v.as_ref() == "5.0";
                                u_z(Box::new(|_| {}), w, cx);
                            }),
                        )
                        .child(switch_chip(
                            "ds-blab-grid",
                            "网格",
                            local.show_grid,
                            move |v, w, cx| {
                                cx.default_global::<LabLocal>().show_grid = v;
                                u_g(Box::new(|_| {}), w, cx);
                            },
                            cx,
                        ))
                        .child(switch_chip(
                            "ds-blab-guides",
                            "基线",
                            local.show_guides,
                            move |v, w, cx| {
                                cx.default_global::<LabLocal>().show_guides = v;
                                u_a(Box::new(|_| {}), w, cx);
                            },
                            cx,
                        )),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .squircle_look(
                    radius::CARD,
                    Look::new().fill(ink(c::PANEL, cx)).border(1.0, skin::hairline(cx)).clip(),
                )
                .child(scope),
        )
        .child(wrap_row(space::_8).children(tags.into_iter().enumerate().map(|(i, s)| {
            Badge::new(s).variant(if i == 0 { BadgeVariant::Outline } else { BadgeVariant::Secondary })
        })))
}

pub(super) fn render_stress_matrix(state: &ShowcaseState, local: &LabLocal, cx: &App) -> Div {
    let (theme, _) = resolve_theme(local.theme_idx);
    type DmSpec = (
        &'static str,
        &'static str,
        BubbleSide,
        bool,
        BubbleForm,
        &'static str,
        Option<&'static str>,
        bool,
    );
    let dm = |(rid, bid, side, first, form, txt, tm, read): DmSpec| {
        ChatRow::new(rid, side)
            .first(first)
            .max_width(width::_240)
            .child(
                MessageBubble::new(bid, side, form)
                    .theme(theme)
                    .text(txt)
                    .time(tm.map(Into::into))
                    .read(read),
            )
    };
    let box_card = |title: &'static str, note: &'static str, body: Div| {
        vstack(space::_8)
            .flex_1()
            .min_w_n(width::_280)
            .max_w_full()
            .p_n(space::_14)
            .squircle_look(
                radius::CARD,
                Look::new()
                    .fill(ink(c::WINDOW, cx))
                    .border(1.0, skin::hairline(cx)),
            )
            .child(
                vstack(space::_2)
                    .min_w_0()
                    .child(label(title, style::LABEL_MEDIUM, cx))
                    .child(muted_label(note, style::CAPTION, cx)),
            )
            .child(body.w_full().min_w_0())
    };

    let shorts: [DmSpec; 3] = [
        (
            "ds-st-s1",
            "ds-bs1",
            BubbleSide::Incoming,
            true,
            F_ONE,
            "好",
            Some("09:00"),
            false,
        ),
        (
            "ds-st-s2",
            "ds-bs2",
            BubbleSide::Outgoing,
            true,
            F_ONE,
            "OK",
            Some("09:01"),
            true,
        ),
        (
            "ds-st-s3",
            "ds-bs3",
            BubbleSide::Incoming,
            true,
            F_ONE,
            "二十四字临界长度测试：刚好跨过多行时戳自动换行对齐。",
            Some("09:02"),
            false,
        ),
    ];
    let urls: [DmSpec; 2] = [
        (
            "ds-st-u1",
            "ds-bu1",
            BubbleSide::Incoming,
            true,
            F_ONE,
            "https://mycell.me/i/0123456789abcdef0123456789abcdef0123456789abcdef",
            Some("09:03"),
            false,
        ),
        (
            "ds-st-u2",
            "ds-bu2",
            BubbleSide::Outgoing,
            true,
            F_ONE,
            "SHA256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
            Some("09:04"),
            true,
        ),
    ];
    let seams: [DmSpec; 3] = [
        (
            "ds-st-m1",
            "ds-bm1",
            BubbleSide::Outgoing,
            true,
            F_TOP,
            "组首：右上大圆角，右下收 JOIN_RADIUS",
            None,
            false,
        ),
        (
            "ds-st-m2",
            "ds-bm2",
            BubbleSide::Outgoing,
            false,
            F_MID,
            "组中：上下楔侧角双收 6px",
            None,
            false,
        ),
        (
            "ds-st-m3",
            "ds-bm3",
            BubbleSide::Outgoing,
            false,
            F_BOT,
            "组尾：上收 6px + 下垂楔",
            Some("09:06"),
            true,
        ),
    ];
    let g_txt = "@林远 极窄宽度下长昵称 + AI 签 + 2 行骑跨引用 + 转发头复合排版不溢出。";
    let grp_box = vstack_full(space::_4)
        .child(
            GroupChatRow::new("ds-st-g1").first(true).max_width(width::_240).child(
                MessageBubble::new("ds-bg-s1", BubbleSide::Incoming, G_TOP)
                    .theme(theme)
                    .sender(Some(BubbleSender {
                        name: "超长群成员昵称测试_CellArchitect".into(),
                        tone: 5,
                        badge: Some("AI".into()),
                    }))
                    .text("组首收下角，不渲染头像。"),
            ),
        )
        .child(
            GroupChatRow::new("ds-st-g2")
                .first(false)
                .max_width(width::_240)
                .avatar(Some(
                    Avatar::new(AvatarKind::Bot, avatar_size::SMALL).name("Lucy").into_any_element(),
                ))
                .child(
                    MessageBubble::new("ds-bg-s2", BubbleSide::Incoming, G_BOT)
                        .theme(theme)
                        .forwarded(Some("转发自 架构评审委员会".into()))
                        .quote(Some(BubbleQuote {
                            author: "陈默".into(),
                            text: "这里是一段超长引用文本，验证在极窄 280px 卡片里依然稳定裁成 2 行且绝不撑破群聊气泡列。".into(),
                        }))
                        .marks(marks(g_txt, &["@林远"]))
                        .text(g_txt)
                        .time(Some("09:05".into()))
                        .lit(state.lit_demo),
                ),
        );

    vstack_full(space::_12)
        .min_w_0()
        .child(
            vstack(space::_2)
                .min_w_0()
                .child(label("布局压力矩阵（Layout Stress Matrix）", style::BASE_MEDIUM, cx))
                .child(muted_label(
                    "极短单字 · 临界折行 · 无空格长链/哈希 · 极窄群聊复合头 · 三连发接缝收角（随宽自动折行排布）",
                    style::CAPTION,
                    cx,
                )),
        )
        .child(
            wrap_row(space::_14)
                .items_start()
                .child(box_card("极短单字与 24 字临界换行", "验证 MIN_WIDTH 与单/多行时戳切换", vstack_full(space::_4).children(shorts.into_iter().map(dm))))
                .child(box_card("无空格超长 URL / SHA256", "验证窄列不撑破行宽与选区稳定", vstack_full(space::_4).children(urls.into_iter().map(dm))))
                .child(box_card("极窄群聊复合压力", "长昵称 + AI 签 + 2 行引用 + 转发", grp_box))
                .child(box_card("我方三连发接缝收角", "TOP → MID → BOTTOM 连贯几何", vstack_full(space::_4).children(seams.into_iter().map(dm)))),
        )
}
