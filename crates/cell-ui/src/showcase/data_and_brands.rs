// [INPUT]: 依赖头像、角标、会员卡、品牌与反馈分区。
// [OUTPUT]: 提供数据、品牌、反馈和会员卡组视图。
// [POS]: 以真实组件展示数据状态与身份标识。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

mod brands;
mod feedback;

pub(super) use brands::render_brands;
pub(super) use feedback::render_feedback;

use std::rc::Rc;

use gpui_kit::*;

use crate::components::avatar::{Avatar, AvatarKind};
use crate::components::badge::{Badge, BadgeVariant};
use crate::components::button::{Button, ButtonVariant};
use crate::components::chat_header_card::ChatHeaderCard;
use crate::components::count_badge::CountBadge;
use crate::components::membership_pass_card::{
    MembershipPassBackdrop, MembershipPassCard, MembershipPassCta, MembershipPassDeck,
    MembershipPassDensity, MembershipPassRegisterRow,
};
use crate::components::plan_coin::{PlanCoin, PlanCoinSize, PlanCoinTone};
use crate::components::segmented::{SegmentItem, Segmented};
use crate::components::settings::{SettingsMetricCard, SettingsMetricSegment, SettingsMetricStack};
use crate::components::tag::tag;
use crate::components::tip::tip;
use crate::components::toast::ToastKind;
use crate::foundation::Tone;
use crate::foundation::control::ControlSize;
use crate::foundation::icons::{Icon, app_mark};
use crate::foundation::motion;
use crate::foundation::palette as c;
use crate::foundation::theme::{ink, ink_alpha};
use crate::foundation::tokens::{avatar_size, icon, logo_size, radius, role::line, space};
use crate::primitives::dsl::*;
use crate::primitives::surface::Look;

use super::{ShowcaseCallbacks, ShowcaseState, section_header};

fn copy_toast(
    copy_text: &'static str,
    toast_text: String,
    cb: &ShowcaseCallbacks,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let on_toast = cb.on_toast.clone();
    move |_, w, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(copy_text.to_string()));
        on_toast(ToastKind::Success, toast_text.clone().into(), w, cx);
    }
}

fn interactive_look(fill: Tone, cx: &App) -> Look {
    Look::new()
        .fill(ink(fill, cx))
        .border(line::HAIRLINE, ink(c::HAIRLINE, cx))
        .hover(ink_alpha(c::FOREGROUND, 0.05, cx))
        .press(ink_alpha(c::FOREGROUND, 0.10, cx))
        .clip()
}

fn capsule_card_look(cx: &App) -> Look {
    Look::new()
        .fill(ink(c::CARD, cx))
        .border(line::HAIRLINE, ink(c::HAIRLINE, cx))
        .clip()
}

fn specimen(el: AnyElement, title: &'static str, note: Option<&'static str>, cx: &App) -> Div {
    let col =
        vstack(space::_6)
            .items_center()
            .child(el)
            .child(label(title, style::CAPTION_MEDIUM, cx));
    match note {
        Some(n) => col.child(faint_label(n, style::CAPTION, cx).mono()),
        None => col,
    }
}

fn status_chip(tone: Tone, text: &'static str, cx: &App) -> impl IntoElement {
    hstack(space::_6)
        .fixed_box()
        .pxy(space::_10, space::_4)
        .child(div().sq(space::_8).circle_surface(tone, cx))
        .child(label(text, style::LABEL, cx))
        .capsule_look(capsule_card_look(cx))
}

fn toast_button(
    id: impl Into<ElementId>,
    variant: ButtonVariant,
    ic: Option<Icon>,
    text: &'static str,
    kind: ToastKind,
    msg: &'static str,
    cb: &ShowcaseCallbacks,
) -> Button {
    let on_toast = cb.on_toast.clone();
    let mut btn = Button::new(id)
        .variant(variant)
        .size(ControlSize::Small)
        .label(text)
        .on_click(move |_, w, cx| on_toast(kind, msg.into(), w, cx));
    if let Some(i) = ic {
        btn = btn.leading(i);
    }
    btn
}

fn avatar_with_ring(size: f32, count: u64, ring_tone: Tone) -> AnyElement {
    div()
        .relative()
        .fixed_box()
        .child(Avatar::new(AvatarKind::Person, size).name("林栖"))
        .child(
            div()
                .absolute()
                .top(px(-space::_4))
                .right(px(-space::_4))
                .child(CountBadge::new(Some(count)).ring(ring_tone)),
        )
        .into_any_element()
}

pub(super) fn render_data(cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let avatar_scale = [
        ("COMPACT · 24", "avatar_size::COMPACT", avatar_size::COMPACT),
        ("CARD · 28", "avatar_size::CARD", avatar_size::CARD),
        ("SMALL · 32", "avatar_size::SMALL", avatar_size::SMALL),
        ("MEDIUM · 42", "avatar_size::MEDIUM", avatar_size::MEDIUM),
        ("PANEL · 48", "avatar_size::PANEL", avatar_size::PANEL),
        ("LARGE · 72", "avatar_size::LARGE", avatar_size::LARGE),
    ];
    let coin_tiers = [
        (
            PlanCoinTone::Azure,
            "Azure · 蓝",
            "Plus $5 / Pro $20",
            "PlanCoin::new(PlanCoinTone::Azure)",
        ),
        (
            PlanCoinTone::Sol,
            "Sol · 黄",
            "Super $45",
            "PlanCoin::new(PlanCoinTone::Sol)",
        ),
        (
            PlanCoinTone::Neon,
            "Neon · 粉",
            "Ultra $100 · Official",
            "PlanCoin::new(PlanCoinTone::Neon)",
        ),
    ];
    let coin_sizes = [
        (PlanCoinSize::Inline, "Inline · 16", "PlanCoinSize::Inline"),
        (PlanCoinSize::Badge, "Badge · 18", "PlanCoinSize::Badge"),
        (PlanCoinSize::Md, "Md · 24", "PlanCoinSize::Md"),
        (PlanCoinSize::Lg, "Lg · 32", "PlanCoinSize::Lg"),
        (PlanCoinSize::Hero, "Hero · 44", "PlanCoinSize::Hero"),
    ];
    let coin_pairings = [
        (PlanCoinTone::Azure, "林栖 · Pro"),
        (PlanCoinTone::Sol, "林栖 · Super"),
        (PlanCoinTone::Neon, "林栖 · Ultra"),
    ];
    let (on_lucy_hdr, on_group_hdr) = (cb.on_toast.clone(), cb.on_toast.clone());

    let legend_dot = |tone: Tone, text: &'static str| {
        hstack(space::_6)
            .child(div().sq(space::_8).circle_surface(tone, cx))
            .child(faint_label(text, style::CAPTION, cx))
    };
    let storage_legend = wrap_row(space::_14)
        .child(legend_dot(c::AZURE, "消息媒体 42%"))
        .child(legend_dot(c::NEON, "细胞数据 24%"))
        .child(legend_dot(c::SOL, "本地缓存 14%"));

    let avatar_block =
        vstack_full(space::_16)
            .p_n(space::_20)
            .child(muted_label(
                "主体种类与显式状态（首字占位 · 群标 · 叠群主 · Loading 骨架 · 角标挖孔）",
                style::CAPTION_MEDIUM,
                cx,
            ))
            .child(
                wrap_row(space::_20)
                    .items_end()
                    .child(specimen(
                        Avatar::new(AvatarKind::Person, avatar_size::PANEL)
                            .name("林栖")
                            .into_any_element(),
                        "Person",
                        Some("首字占位"),
                        cx,
                    ))
                    .child(specimen(
                        Avatar::new(AvatarKind::Bot, avatar_size::PANEL)
                            .name("Lucy")
                            .into_any_element(),
                        "Bot",
                        Some("Lucy AI"),
                        cx,
                    ))
                    .child(specimen(
                        Avatar::new(AvatarKind::Group, avatar_size::PANEL)
                            .name("Team")
                            .into_any_element(),
                        "Group",
                        Some("默认群标"),
                        cx,
                    ))
                    .child(specimen(
                        Avatar::new(AvatarKind::Group, avatar_size::PANEL)
                            .name("Cell")
                            .owner(Some("林栖".into()))
                            .into_any_element(),
                        "Group + Owner",
                        Some("叠群主"),
                        cx,
                    ))
                    .child(specimen(
                        Avatar::new(AvatarKind::App, avatar_size::PANEL)
                            .name("Maker")
                            .into_any_element(),
                        "App",
                        Some("应用"),
                        cx,
                    ))
                    .child(specimen(
                        Avatar::new(AvatarKind::Person, avatar_size::PANEL)
                            .name("林栖")
                            .loading(true)
                            .into_any_element(),
                        "Loading",
                        Some("loading(true)"),
                        cx,
                    ))
                    .child(specimen(
                        avatar_with_ring(avatar_size::PANEL, 3, c::MUTED),
                        "Unread Ring",
                        Some("CountBadge::ring"),
                        cx,
                    )),
            )
            .child(hrule_subtle(cx))
            .child(muted_label(
                "紧凑到大号尺寸标尺（点击复制令牌）",
                style::CAPTION_MEDIUM,
                cx,
            ))
            .child(
                wrap_row(space::_14).items_end().children(
                    avatar_scale
                        .into_iter()
                        .enumerate()
                        .map(|(i, (lbl, sym, sz))| {
                            click_col(("ds-av-sz", i), space::_6)
                                .items_center()
                                .pxy(space::_10, space::_8)
                                .child(Avatar::new(AvatarKind::Bot, sz).name("Lucy"))
                                .child(faint_label(lbl, style::CAPTION.tabular(), cx).mono())
                                .on_click(copy_toast(sym, format!("已复制 {sym}"), cb))
                                .squircle_look(radius::CARD, interactive_look(c::CARD, cx))
                        }),
                ),
            )
            .child(hrule_subtle(cx))
            .child(muted_label(
                "对话顶栏液态玻璃名片（ChatHeaderCard）",
                style::CAPTION_MEDIUM,
                cx,
            ))
            .child(
                wrap_row(space::_20)
                    .items_end()
                    .child(
                        ChatHeaderCard::new(
                            "ds-hdr-lucy",
                            Avatar::new(AvatarKind::Bot, avatar_size::ACCOUNT).name("Lucy"),
                            "Lucy",
                        )
                        .verified(true)
                        .lucy(true)
                        .subtitle("@lucy.cell · AI 助手")
                        .on_click(move |_, w, cx| {
                            on_lucy_hdr(ToastKind::Info, "打开 Lucy 资料名片".into(), w, cx)
                        }),
                    )
                    .child(
                        ChatHeaderCard::new(
                            "ds-hdr-group",
                            Avatar::new(AvatarKind::Group, avatar_size::ACCOUNT)
                                .name("设计组")
                                .owner(Some("林栖".into())),
                            "Cell 设计对齐",
                        )
                        .subtitle("12 位成员 · 3 人在线")
                        .on_click(move |_, w, cx| {
                            on_group_hdr(ToastKind::Info, "打开群聊资料名片".into(), w, cx)
                        }),
                    ),
            )
            .tonal_surface(radius::SURFACE, cx);

    let coin_block = vstack_full(space::_16)
        .p_n(space::_20)
        .child(
            wrap_row(space::_14).children(coin_tiers.into_iter().enumerate().map(
                |(i, (tone, title, tier, sym))| {
                    click_row(("ds-coin-tier", i), space::_10)
                        .pxy(space::_12, space::_10)
                        .child(PlanCoin::new(tone).size(PlanCoinSize::Hero))
                        .child(
                            vstack(space::_2)
                                .child(label(title, style::LABEL_MEDIUM, cx))
                                .child(faint_label(tier, style::CAPTION.tabular(), cx).mono()),
                        )
                        .on_click(copy_toast(sym, format!("已复制 {title}"), cb))
                        .squircle_look(radius::CARD, interactive_look(c::MUTED, cx))
                },
            )),
        )
        .child(hrule_subtle(cx))
        .child(muted_label(
            "五档实测尺度（Inline 16 → Hero 44，点击复制）",
            style::CAPTION_MEDIUM,
            cx,
        ))
        .child(
            wrap_row(space::_12)
                .items_end()
                .children(
                    coin_sizes
                        .into_iter()
                        .enumerate()
                        .map(|(i, (sz, lbl, sym))| {
                            click_col(("ds-coin-sz", i), space::_6)
                                .items_center()
                                .pxy(space::_10, space::_8)
                                .child(PlanCoin::new(PlanCoinTone::Neon).size(sz))
                                .child(faint_label(lbl, style::CAPTION.tabular(), cx).mono())
                                .on_click(copy_toast(sym, format!("已复制 {sym}"), cb))
                                .squircle_look(radius::CARD, interactive_look(c::MUTED, cx))
                        }),
                ),
        )
        .child(
            wrap_row(space::_16)
                .pxy(space::_14, space::_10)
                .children(coin_pairings.into_iter().map(|(tone, name)| {
                    hstack(space::_6)
                        .fixed_box()
                        .child(Avatar::new(AvatarKind::Person, avatar_size::CARD).name("林"))
                        .child(label(name, style::LABEL_MEDIUM, cx))
                        .child(PlanCoin::new(tone).size(PlanCoinSize::Badge))
                }))
                .tonal_surface(radius::CARD, cx),
        )
        .hairline_card(radius::SURFACE, c::CARD, cx);

    let badges_block = vstack_full(space::_16)
        .p_n(space::_20)
        .child(muted_label(
            "单色律胶囊状态徽章（BadgeVariant 全五变体）",
            style::CAPTION_MEDIUM,
            cx,
        ))
        .child(
            wrap_row(space::_10)
                .child(Badge::new("默认").variant(BadgeVariant::Primary))
                .child(Badge::new("次要").variant(BadgeVariant::Secondary))
                .child(
                    Badge::new("描边")
                        .variant(BadgeVariant::Outline)
                        .icon(Icon::Check),
                )
                .child(
                    Badge::new("Beta")
                        .variant(BadgeVariant::Beta)
                        .icon(Icon::Sparkle),
                )
                .child(
                    Badge::new("异常")
                        .variant(BadgeVariant::Danger)
                        .icon(Icon::Alert),
                ),
        )
        .child(hrule_subtle(cx))
        .child(muted_label(
            "计数角标全尺度（点 · 无字未读 · 个位 · 两位 · k 格式 · 静音 · 告警 · 挖孔环）",
            style::CAPTION_MEDIUM,
            cx,
        ))
        .child(
            wrap_row(space::_16)
                .items_end()
                .child(specimen(
                    CountBadge::dot().into_any_element(),
                    "dot",
                    Some("8px"),
                    cx,
                ))
                .child(specimen(
                    CountBadge::new(None).into_any_element(),
                    "未读",
                    Some("None"),
                    cx,
                ))
                .child(specimen(
                    CountBadge::new(Some(3)).into_any_element(),
                    "3",
                    Some("个位"),
                    cx,
                ))
                .child(specimen(
                    CountBadge::new(Some(99)).into_any_element(),
                    "99",
                    Some("两位"),
                    cx,
                ))
                .child(specimen(
                    CountBadge::new(Some(1_420)).into_any_element(),
                    "1.4k",
                    Some("千位"),
                    cx,
                ))
                .child(specimen(
                    CountBadge::new(Some(24)).muted(true).into_any_element(),
                    "静音",
                    Some("muted"),
                    cx,
                ))
                .child(specimen(
                    CountBadge::alert().into_any_element(),
                    "失败",
                    Some("alert"),
                    cx,
                ))
                .child(specimen(
                    avatar_with_ring(avatar_size::SMALL, 8, c::MUTED),
                    "挖孔",
                    Some("ring"),
                    cx,
                )),
        )
        .child(hrule_subtle(cx))
        .child(muted_label(
            "语义状态与静音小签（Status · tag）",
            style::CAPTION_MEDIUM,
            cx,
        ))
        .child(
            wrap_row(space::_10)
                .child(status_chip(c::SUCCESS, "在线", cx))
                .child(status_chip(c::AZURE, "同步中", cx))
                .child(status_chip(c::NEON, "Lucy 运行", cx))
                .child(status_chip(c::WARNING, "弱网缓存", cx))
                .child(status_chip(c::DESTRUCTIVE, "连接断开", cx))
                .child(tag("MCP", cx))
                .child(tag("Cell ID", cx))
                .child(tag("EdDSA", cx)),
        )
        .tonal_surface(radius::SURFACE, cx);

    let metrics_stack = SettingsMetricStack::new()
        .card(
            SettingsMetricCard::new("标准消息额度")
                .subtitle("每日 09:00 自动重置")
                .value("18% 已用")
                .info(
                    div()
                        .id("ds-metric-std-info")
                        .tooltip(tip("包含全部私聊、群聊与基础助手对话配额"))
                        .child(Icon::Info.el(icon::SM, ink(c::MUTED_FOREGROUND, cx))),
                )
                .progress(18.0),
        )
        .card(
            SettingsMetricCard::new("深度推理配额")
                .subtitle("每周一重置")
                .value("64% 已用")
                .progress(64.0)
                .footer_text("处于 Pro 档位健康区间"),
        )
        .card(
            SettingsMetricCard::new("云端加密存储")
                .subtitle("跨端同步介质分布")
                .value("80.0 / 100 GB")
                .segments(vec![
                    SettingsMetricSegment::new(0.42, ink(c::AZURE, cx)),
                    SettingsMetricSegment::new(0.24, ink(c::NEON, cx)),
                    SettingsMetricSegment::new(0.14, ink(c::SOL, cx)),
                ])
                .footer(storage_legend),
        );

    let shine_strip = wrap_row(space::_20)
        .p_n(space::_20)
        .child(
            hstack(space::_10)
                .fixed_box()
                .child(app_mark(logo_size::HEADER))
                .child(Icon::BrandMark.el(logo_size::HEADER, ink(c::FOREGROUND, cx))),
        )
        .child(div().type_style(style::BASE_MEDIUM).child(motion::shine(
            "细胞正在后台运行…",
            ink(c::FAINT_FOREGROUND, cx),
            ink(c::FOREGROUND, cx),
            "ds-data-shine",
            cx,
        )))
        .hairline_card(radius::SURFACE, c::CARD, cx);

    vstack_full(space::_24)
        .child(section_header(
            "data-avatar",
            "舷窗头像 · 主体种类、显式状态与尺寸标尺",
            "Avatar",
            cb.on_toast.clone(),
            cx,
        ))
        .child(avatar_block)
        .child(section_header(
            "data-coin",
            "会员认证徽标（PlanCoin · 三色与五档尺寸）",
            "PlanCoin",
            cb.on_toast.clone(),
            cx,
        ))
        .child(coin_block)
        .child(section_header(
            "data-badges",
            "状态徽章 · 计数角标 · 状态指示与标签",
            "Badge",
            cb.on_toast.clone(),
            cx,
        ))
        .child(badges_block)
        .child(section_header(
            "data-metrics",
            "用量配额 · 扫光字与品牌标识",
            "SettingsMetricStack",
            cb.on_toast.clone(),
            cx,
        ))
        .child(metrics_stack)
        .child(shine_strip)
}

pub(super) fn render_pass_deck(state: &ShowcaseState, cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let upd = cb.on_update_state.clone();
    let annual = state.pass_annual;

    struct Tier(
        &'static str,
        &'static str,
        PlanCoinTone,
        MembershipPassBackdrop,
        u32,
        u32,
        usize,
        &'static str,
        [&'static str; 3],
        bool,
    );
    let tiers = [
        Tier(
            "0001",
            "Plus",
            PlanCoinTone::Azure,
            MembershipPassBackdrop::Plus,
            5,
            4,
            3,
            "3/12",
            ["10 GB", "2 细胞", "3 自动化"],
            false,
        ),
        Tier(
            "0002",
            "Pro",
            PlanCoinTone::Azure,
            MembershipPassBackdrop::Pro,
            20,
            16,
            6,
            "6/12",
            ["4x 算力", "100 GB", "20 自动化"],
            true,
        ),
        Tier(
            "0003",
            "Super",
            PlanCoinTone::Sol,
            MembershipPassBackdrop::Super,
            45,
            36,
            9,
            "9/12",
            ["20x 算力", "500 GB", "100 自动化"],
            false,
        ),
        Tier(
            "0004",
            "Ultra",
            PlanCoinTone::Neon,
            MembershipPassBackdrop::Ultra,
            100,
            80,
            12,
            "12/12",
            ["50x 算力", "2 TB", "前沿模型"],
            false,
        ),
    ];

    let cards = tiers.into_iter().map(|t| {
        let price = if annual { t.5 } else { t.4 };
        let strike = annual.then_some(t.4);
        let billing = if annual {
            format!("年付 US${}", t.5 * 12)
        } else {
            "按月计费".to_string()
        };
        let (on_toast, name) = (cb.on_toast.clone(), t.1);
        MembershipPassCard::new(t.0, t.1, t.2, format!("CELL {}", t.1.to_uppercase()))
            .embedded(true)
            .density(MembershipPassDensity::Grid)
            .backdrop(t.3)
            .is_current(t.9)
            .pricing(price, strike, billing)
            .member("@cell", Some("Cell".into()), None)
            .capacity(format!("{} 档位额度", t.1), t.6, 12, t.7)
            .capability_tags(t.8)
            .register(
                format!("PLAN REGISTER · {}", t.1.to_uppercase()),
                None,
                vec![
                    MembershipPassRegisterRow {
                        code: "AI".into(),
                        capability: format!("{} 算力与细胞工作台", t.8[0]).into(),
                        tier_tag: t.1.into(),
                    },
                    MembershipPassRegisterRow {
                        code: "IM".into(),
                        capability: format!("{} 加密云端存储", t.8[1]).into(),
                        tier_tag: t.1.into(),
                    },
                    MembershipPassRegisterRow {
                        code: "社交".into(),
                        capability: format!("{} 与社媒分发", t.8[2]).into(),
                        tier_tag: t.1.into(),
                    },
                ],
            )
            .cta(MembershipPassCta {
                id: ElementId::Name(format!("ds-pass-cta-{}", t.0).into()),
                label: if t.9 {
                    "你当前的计划".into()
                } else {
                    format!("选择 {}", t.1).into()
                },
                variant: if t.9 {
                    ButtonVariant::Muted
                } else {
                    ButtonVariant::Primary
                },
                disabled: t.9,
                on_click: Some(Rc::new(move |_, w, cx| {
                    on_toast(ToastKind::Info, format!("预览 {name} 通行证").into(), w, cx)
                })),
            })
    });

    vstack_full(space::_16)
        .child(section_header(
            "pass-deck",
            "全景三联打孔通行证（MembershipPassDeck）",
            "MembershipPassDeck",
            cb.on_toast.clone(),
            cx,
        ))
        .child(
            wrap_row(space::_12)
                .justify_between()
                .child(
                    Badge::new(if annual {
                        "年付立省 20%"
                    } else {
                        "按月灵活计费"
                    })
                    .variant(if annual {
                        BadgeVariant::Beta
                    } else {
                        BadgeVariant::Secondary
                    }),
                )
                .child(
                    Segmented::new(
                        "ds-pass-billing",
                        vec![
                            SegmentItem::new("monthly", "每月"),
                            SegmentItem::new("annual", "年度"),
                        ],
                        if annual { "annual" } else { "monthly" },
                    )
                    .on_change(move |v, w, cx| {
                        let is_annual = v.as_ref() == "annual";
                        upd(Box::new(move |s| s.pass_annual = is_annual), w, cx)
                    }),
                ),
        )
        .child(MembershipPassDeck::new().children(cards))
}
