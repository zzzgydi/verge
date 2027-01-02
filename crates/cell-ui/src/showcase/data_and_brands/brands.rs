// [INPUT]: 依赖 gpui-kit（App、ClipboardItem、Div、IntoElement、ParentElement、Styled），components::{badge::{Badge, BadgeVariant}, brand_tile::{BrandTile, SocialBrand}, cell_logo::{CellLogo, CellLogoKind, CellLogoSize, UpcomingCellLogoKind}, cell_unit::{CellUnit, CellUnitTone}, listing_row::{ListingCard, ListingHeader, ListingRow}, plan_coin::{PlanCoin, PlanCoinSize, PlanCoinTone}, toast::ToastKind}, foundation::{icons::{Icon, app_mark}, palette, theme::ink, tokens::{avatar_size, icon, logo_size, radius, space, width}}, primitives::dsl，父模块 super::{capsule_card_look, specimen} 与祖父模块 super::super::{ShowcaseCallbacks, section_header}。
// [OUTPUT]: 提供 render_brands（16 社媒 BrandTile 与紧凑/大号尺寸、app_mark 与单色 BrandMark、官方与预告 CellLogo、五色与多档 CellUnit 及官方细胞 ListingCard 上架行）。
// [POS]: showcase/data_and_brands 的品牌与官方细胞陈列切片，由 data_and_brands.rs 转出。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::components::badge::{Badge, BadgeVariant};
use crate::components::brand_tile::{BrandTile, SocialBrand};
use crate::components::cell_logo::{CellLogo, CellLogoKind, CellLogoSize, UpcomingCellLogoKind};
use crate::components::cell_unit::{CellUnit, CellUnitTone};
use crate::components::listing_row::{ListingCard, ListingHeader, ListingRow};
use crate::components::plan_coin::{PlanCoin, PlanCoinSize, PlanCoinTone};
use crate::components::toast::ToastKind;
use crate::foundation::icons::{Icon, app_mark};
use crate::foundation::palette as c;
use crate::foundation::theme::ink;
use crate::foundation::tokens::{avatar_size, icon, logo_size, radius, space, width};
use crate::primitives::dsl::*;

use super::super::{ShowcaseCallbacks, section_header};
use super::{capsule_card_look, specimen};

pub(crate) fn render_brands(cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let all_brands = [
        SocialBrand::Xiaohongshu,
        SocialBrand::Douyin,
        SocialBrand::X,
        SocialBrand::Youtube,
        SocialBrand::Instagram,
        SocialBrand::Tiktok,
        SocialBrand::WechatMp,
        SocialBrand::Bilibili,
        SocialBrand::WechatChannels,
        SocialBrand::Weibo,
        SocialBrand::Kuaishou,
        SocialBrand::Zhihu,
        SocialBrand::Threads,
        SocialBrand::Linkedin,
        SocialBrand::Facebook,
        SocialBrand::Reddit,
    ];
    let brand_scales = [
        (SocialBrand::Xiaohongshu, space::_32, "Compact · 32"),
        (
            SocialBrand::Youtube,
            CellUnit::DEFAULT_SIZE,
            "Standard · 44",
        ),
        (SocialBrand::WechatMp, avatar_size::STAGE, "Large · 56"),
    ];
    let mark_sizes = [
        (logo_size::HEADER, "Header · 26"),
        (logo_size::BADGE, "Badge · 40"),
        (logo_size::HERO, "Hero · 48"),
        (logo_size::POSTER, "Poster · 72"),
    ];
    let official_cells = [
        (CellLogoKind::Dating, "约会"),
        (CellLogoKind::Services, "找服务"),
        (CellLogoKind::Channels, "提供服务"),
        (CellLogoKind::Business, "商业寻人"),
        (CellLogoKind::Activities, "活动"),
    ];
    let upcoming_cells = [
        (UpcomingCellLogoKind::Travel, "旅行"),
        (UpcomingCellLogoKind::Jobs, "求职"),
        (UpcomingCellLogoKind::Rentals, "租房"),
    ];
    let cell_logo_sizes = [
        (CellLogoSize::Inline, "Inline · 18"),
        (CellLogoSize::Compact, "Compact · 28"),
        (CellLogoSize::Row, "Row · 40"),
        (CellLogoSize::Hero, "Hero · 72"),
    ];
    let unit_tones = [
        (CellUnitTone::Neon, Icon::Sparkle, "Neon"),
        (CellUnitTone::Azure, Icon::Apps, "Azure"),
        (CellUnitTone::Sol, Icon::Party, "Sol"),
        (CellUnitTone::Deep, Icon::Shield, "Deep"),
        (CellUnitTone::Neutral, Icon::Code, "Neutral"),
    ];
    let unit_sizes = [
        (CellUnitTone::Azure, space::_32, "Compact · 32"),
        (CellUnitTone::Neon, CellUnit::DEFAULT_SIZE, "Standard · 44"),
        (CellUnitTone::Sol, space::_64, "Large · 64"),
    ];
    let (on_list_all, on_dating_open, on_dating_row, on_travel_act, on_travel_row) = (
        cb.on_toast.clone(),
        cb.on_toast.clone(),
        cb.on_toast.clone(),
        cb.on_toast.clone(),
        cb.on_toast.clone(),
    );

    let tiles_block = vstack_full(space::_16)
        .p_n(space::_20)
        .child(
            wrap_row(space::_12).children(all_brands.into_iter().enumerate().map(|(i, brand)| {
                let (id, name, on_toast) = (brand.id(), brand.name(), cb.on_toast.clone());
                hstack(space::_10)
                    .w_n(width::_200)
                    .pxy(space::_8, space::_6)
                    .child(
                        BrandTile::new(("ds-brand", i), brand).on_click(move |_, w, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(id.to_string()));
                            on_toast(ToastKind::Info, format!("{name} ({id})").into(), w, cx);
                        }),
                    )
                    .child(
                        grow_col_gap(space::_2)
                            .child(trunc_label(name, style::LABEL_MEDIUM, c::FOREGROUND, cx))
                            .child(trunc_label(id, style::CAPTION, c::FAINT_FOREGROUND, cx).mono()),
                    )
            })),
        )
        .child(hrule_subtle(cx))
        .child(muted_label(
            "紧凑 · 标准 · 大号尺寸对照",
            style::CAPTION_MEDIUM,
            cx,
        ))
        .child(
            wrap_row(space::_20)
                .items_end()
                .children(
                    brand_scales
                        .into_iter()
                        .enumerate()
                        .map(|(i, (brand, sz, lbl))| {
                            let (name, on_toast) = (brand.name(), cb.on_toast.clone());
                            specimen(
                                BrandTile::new(("ds-brand-sz", i), brand)
                                    .size(sz)
                                    .on_click(move |_, w, cx| {
                                        on_toast(
                                            ToastKind::Info,
                                            format!("{name} · {lbl}").into(),
                                            w,
                                            cx,
                                        )
                                    })
                                    .into_any_element(),
                                name,
                                Some(lbl),
                                cx,
                            )
                        }),
                ),
        )
        .hairline_card(radius::SURFACE, c::CARD, cx);

    let avatars_block = vstack_full(space::_16)
        .p_n(space::_20)
        .child(muted_label(
            "Cell 品牌头像（app_mark 紧凑至海报档）与单色矢标（Icon::BrandMark）",
            style::CAPTION_MEDIUM,
            cx,
        ))
        .child(
            wrap_row(space::_20)
                .items_end()
                .children(mark_sizes.into_iter().map(|(sz, lbl)| {
                    specimen(app_mark(sz).into_any_element(), "AppMark", Some(lbl), cx)
                }))
                .child(
                    hstack(space::_8)
                        .pxy(space::_14, space::_8)
                        .child(Icon::BrandMark.el(icon::XL, ink(c::FOREGROUND, cx)))
                        .child(label("BrandMark · 单色", style::LABEL_MEDIUM, cx))
                        .capsule_look(capsule_card_look(cx)),
                )
                .child(
                    hstack(space::_8)
                        .pxy(space::_14, space::_8)
                        .child(Icon::BrandMark.el(icon::XL, ink(c::PRIMARY_FOREGROUND, cx)))
                        .child(tone_label(
                            "BrandMark · 反相",
                            style::LABEL_MEDIUM,
                            c::PRIMARY_FOREGROUND,
                            cx,
                        ))
                        .pill_surface(c::PRIMARY, cx),
                )
                .child(
                    hstack(space::_8)
                        .pxy(space::_14, space::_8)
                        .child(Icon::BrandMark.el(icon::XL, ink(c::NEON_TYPE, cx)))
                        .child(tone_label(
                            "BrandMark · Neon",
                            style::LABEL_MEDIUM,
                            c::NEON_TYPE,
                            cx,
                        ))
                        .capsule_look(capsule_card_look(cx)),
                ),
        )
        .child(hrule_subtle(cx))
        .child(muted_label(
            "官方细胞（已启用）与即将推出状态（CellLogoKind / UpcomingCellLogoKind）",
            style::CAPTION_MEDIUM,
            cx,
        ))
        .child(
            wrap_row(space::_14)
                .children(official_cells.into_iter().map(|(kind, name)| {
                    hstack(space::_10)
                        .pxy(space::_12, space::_8)
                        .child(CellLogo::new(kind).size(CellLogoSize::Row))
                        .child(
                            vstack(space::_2)
                                .child(
                                    hstack(space::_4)
                                        .child(label(name, style::LABEL_MEDIUM, cx))
                                        .child(
                                            PlanCoin::new(PlanCoinTone::OFFICIAL)
                                                .size(PlanCoinSize::Inline),
                                        ),
                                )
                                .child(Badge::new("官方").variant(BadgeVariant::Secondary)),
                        )
                        .hairline_card(radius::CARD, c::CARD, cx)
                }))
                .children(upcoming_cells.into_iter().map(|(kind, name)| {
                    hstack(space::_10)
                        .pxy(space::_12, space::_8)
                        .child(CellLogo::upcoming(kind).size(CellLogoSize::Row))
                        .child(
                            vstack(space::_2)
                                .child(label(name, style::LABEL_MEDIUM, cx))
                                .child(Badge::new("即将推出").variant(BadgeVariant::Outline)),
                        )
                        .hairline_card(radius::CARD, c::CARD, cx)
                })),
        )
        .child(hrule_subtle(cx))
        .child(muted_label(
            "CellLogo 四档尺寸（Inline 18 → Hero 72）",
            style::CAPTION_MEDIUM,
            cx,
        ))
        .child(
            wrap_row(space::_20)
                .items_end()
                .children(cell_logo_sizes.into_iter().map(|(sz, lbl)| {
                    specimen(
                        CellLogo::new(CellLogoKind::Dating)
                            .size(sz)
                            .into_any_element(),
                        "CellLogo",
                        Some(lbl),
                        cx,
                    )
                })),
        )
        .tonal_surface(radius::SURFACE, cx);

    let unit_block = vstack_full(space::_16)
        .p_n(space::_20)
        .child(
            wrap_row(space::_16).children(unit_tones.into_iter().enumerate().map(
                |(i, (tone, ic, name))| {
                    let on_toast = cb.on_toast.clone();
                    specimen(
                        CellUnit::new(("ds-cu-tone", i))
                            .tone(tone)
                            .icon(ic)
                            .on_click(move |_, w, cx| {
                                on_toast(
                                    ToastKind::Info,
                                    format!("CellUnitTone::{name}").into(),
                                    w,
                                    cx,
                                )
                            })
                            .into_any_element(),
                        name,
                        None,
                        cx,
                    )
                },
            )),
        )
        .child(hrule_subtle(cx))
        .child(
            wrap_row(space::_20)
                .items_end()
                .children(
                    unit_sizes
                        .into_iter()
                        .enumerate()
                        .map(|(i, (tone, sz, lbl))| {
                            let on_toast = cb.on_toast.clone();
                            specimen(
                                CellUnit::new(("ds-cu-sz", i))
                                    .tone(tone)
                                    .size(sz)
                                    .icon(Icon::Sparkle)
                                    .on_click(move |_, w, cx| {
                                        on_toast(
                                            ToastKind::Info,
                                            format!("CellUnit · {lbl}").into(),
                                            w,
                                            cx,
                                        )
                                    })
                                    .into_any_element(),
                                "CellUnit",
                                Some(lbl),
                                cx,
                            )
                        }),
                ),
        )
        .hairline_card(radius::SURFACE, c::CARD, cx);

    let listing_block = vstack_full(space::_8)
        .p_n(space::_16)
        .child(ListingHeader::new("官方细胞").action(
            "ds-list-all",
            "查看全部",
            move |_, w, cx| {
                on_list_all(ToastKind::Info, "打开官方细胞目录".into(), w, cx);
            },
        ))
        .child(
            ListingCard::new()
                .child(
                    ListingRow::new(
                        "ds-list-dating",
                        CellLogo::new(CellLogoKind::Dating),
                        "约会",
                        "Cell 官方 · 已启用",
                        "打开",
                    )
                    .coin(PlanCoinTone::OFFICIAL)
                    .badge("官方")
                    .description("在 Lucy 协助下安全认识合拍的新朋友")
                    .on_action(move |_, w, cx| {
                        on_dating_open(ToastKind::Success, "已打开官方细胞：约会".into(), w, cx)
                    })
                    .on_click(move |_, w, cx| {
                        on_dating_row(ToastKind::Info, "查看「约会」主页".into(), w, cx)
                    }),
                )
                .child(
                    ListingRow::new(
                        "ds-list-travel",
                        CellLogo::upcoming(UpcomingCellLogoKind::Travel),
                        "旅行规划",
                        "Cell 官方 · 即将推出",
                        "已预约",
                    )
                    .badge("预告")
                    .description("按行程预算自动整理路线、机酒与清单")
                    .action_quiet(true)
                    .divider(false)
                    .on_action(move |_, w, cx| {
                        on_travel_act(ToastKind::Info, "已预约「旅行规划」上线通知".into(), w, cx)
                    })
                    .on_click(move |_, w, cx| {
                        on_travel_row(ToastKind::Info, "预览即将推出的「旅行规划」".into(), w, cx)
                    }),
                ),
        )
        .tonal_surface(radius::SURFACE, cx);

    vstack_full(space::_24)
        .child(section_header(
            "brand-16",
            "16 社媒品牌瓦（BrandTile · 含紧凑与大号）",
            "BrandTile",
            cb.on_toast.clone(),
            cx,
        ))
        .child(tiles_block)
        .child(section_header(
            "brand-avatars",
            "Cell 品牌头像 · 单色矢标与官方细胞标",
            "CellLogo",
            cb.on_toast.clone(),
            cx,
        ))
        .child(avatars_block)
        .child(section_header(
            "brand-cell-unit",
            "细胞发光单元（CellUnit · 五色与紧凑/大号）",
            "CellUnit",
            cb.on_toast.clone(),
            cx,
        ))
        .child(unit_block)
        .child(section_header(
            "brand-listing",
            "官方细胞上架行（ListingCard · ListingRow）",
            "ListingRow",
            cb.on_toast.clone(),
            cx,
        ))
        .child(listing_block)
}
