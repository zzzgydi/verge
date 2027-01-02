// [INPUT]: 依赖 std::rc::Rc，gpui-kit（div、App、ClickEvent、IntoElement、MouseDownEvent、RenderOnce、Window），components::{avatar::{Avatar, AvatarKind}, button::{Button, ButtonVariant}, cell_logo::{CellLogo, CellLogoKind}, chat_header_card::ChatHeaderCard, group_card::{GroupCard, GroupInfoRow, GroupPersonRow, GroupRow}, listing_row::{ListingCard, ListingHeader, ListingRow}, menu::{Menu, MenuItem, MenuSub, SubItem, popup}, modal::Shown, pane::PaneSection, panel::{FloatHeader, Panel, PanelHeader}, plan_coin::PlanCoinTone, popover::{Align, Placement, Side}, sidebar_button::SidebarButton, toast::ToastKind}，effects::frosted::{self, GlassSpec}，foundation::{control::ControlSize, icons::Icon, motion, palette, theme::ink, tokens::{avatar_size, icon, radius, role::shell, space, width}}，primitives::{dsl, surface::{Look, Rounding}}，父模块 super::{copy_click, glass_stage, info_click} 与祖父模块 super::super::{ShowcaseCallbacks, section_header}。
// [OUTPUT]: 提供 render_surfaces（Panel 四形与页头、ChatHeaderCard 与液态玻璃表面、GroupCard 三种行与 ListingCard、可折叠 PaneSection / SidebarButton 与活体 Menu / MenuSub 浮层）。
// [POS]: showcase/controls 的表面、菜单与导航陈列切片（第 3 分区），由 controls.rs 转出。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::rc::Rc;

use gpui_kit::*;

use crate::components::avatar::{Avatar, AvatarKind};
use crate::components::button::{Button, ButtonVariant};
use crate::components::cell_logo::{CellLogo, CellLogoKind};
use crate::components::chat_header_card::ChatHeaderCard;
use crate::components::group_card::{GroupCard, GroupInfoRow, GroupPersonRow, GroupRow};
use crate::components::listing_row::{ListingCard, ListingHeader, ListingRow};
use crate::components::menu::{Menu, MenuItem, MenuSub, SubItem, popup};
use crate::components::modal::Shown;
use crate::components::pane::PaneSection;
use crate::components::panel::{FloatHeader, Panel, PanelHeader};
use crate::components::plan_coin::PlanCoinTone;
use crate::components::popover::{Align, Placement, Side};
use crate::components::sidebar_button::SidebarButton;
use crate::components::toast::ToastKind;
use crate::effects::frosted::{self, GlassSpec};
use crate::foundation::control::ControlSize;
use crate::foundation::icons::Icon;
use crate::foundation::motion;
use crate::foundation::palette as c;
use crate::foundation::theme::ink;
use crate::foundation::tokens::{avatar_size, icon, radius, role::shell, space, width};
use crate::primitives::dsl::*;
use crate::primitives::surface::{Look, Rounding};

use super::super::{ShowcaseCallbacks, section_header};
use super::{copy_click, glass_stage, info_click};

const NAV_ROWS: [(Option<Icon>, &str, usize, bool); 5] = [
    (Some(Icon::Pen), "发起新对话", 0, false),
    (Some(Icon::Apps), "细胞", 4, false),
    (Some(Icon::Sparkle), "自定义", 0, false),
    (None, "缩进子项", 0, true),
    (None, "纯文字行", 0, false),
];

const SUB_THEMES: [(&str, Icon, &str, bool); 3] = [
    ("ds-menu-sub-sys", Icon::Monitor, "跟随系统", true),
    ("ds-menu-sub-light", Icon::Sun, "浅色", false),
    ("ds-menu-sub-dark", Icon::Moon, "深色", false),
];

#[derive(Clone, Copy)]
enum PanelForm {
    Card,
    Sheet,
    SheetLit,
    Window,
}

const PANEL_SPECS: [(PanelForm, &str, &str); 4] = [
    (PanelForm::Card, "Panel::new", "CARD · SURFACE"),
    (PanelForm::Sheet, "Panel::sheet", "MUTED · SURFACE"),
    (PanelForm::SheetLit, "sheet · lit", "ACCENT · SURFACE"),
    (PanelForm::Window, "Panel::window", "CARD · clip"),
];

#[derive(IntoElement)]
struct LiveNavAndMenu {
    cb: ShowcaseCallbacks,
}

impl RenderOnce for LiveNavAndMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let nav_idx = window.use_keyed_state("ds-surf-sb-idx", cx, |_, _| 2usize);
        let folded = window.use_keyed_state("ds-surf-pane-open", cx, |_, _| true);
        let menu_open = window.use_keyed_state("ds-surf-menu-open", cx, |_, _| false);

        let (active_nav, is_fold_open, is_menu_open) =
            (*nav_idx.read(cx), *folded.read(cx), *menu_open.read(cx));
        let shown = Shown::reveal(
            "ds-surf-menu-shown",
            is_menu_open,
            motion::transition::MENU,
            window,
            cx,
        );
        let has_popup = shown.is_some();

        let fold_toggle = folded.clone();
        let mut section = PaneSection::new().label("工作区").first(true).collapsible(
            "ds-surf-pane-fold",
            is_fold_open,
            move |_, _, cx| {
                fold_toggle.update(cx, |v, cx| {
                    *v = !*v;
                    cx.notify();
                });
            },
        );

        for (i, (glyph, text, count, indent)) in NAV_ROWS.into_iter().enumerate() {
            let (nav_state, on_toast) = (nav_idx.clone(), self.cb.on_toast.clone());
            let mut item = SidebarButton::new(("ds-sb-row", i))
                .label(text)
                .active(active_nav == i)
                .indent(indent)
                .count(count)
                .on_click(move |_, w, cx| {
                    nav_state.update(cx, |v, cx| {
                        *v = i;
                        cx.notify();
                    });
                    on_toast(
                        ToastKind::Info,
                        format!("SidebarButton · {text}").into(),
                        w,
                        cx,
                    );
                });
            if let Some(g) = glyph {
                item = item.icon(g);
            }
            section = section.child(item);
        }
        section = section
            .child(
                SidebarButton::new("ds-sb-dis")
                    .icon(Icon::Lock)
                    .label("禁用项")
                    .disabled(true),
            )
            .child(
                SidebarButton::new("ds-sb-out")
                    .icon(Icon::SignOut)
                    .label("退出登录")
                    .destructive(true)
                    .on_click(info_click(&self.cb, "触发危险退出确认")),
            );

        let build_menu = |id: &'static str, close_state: Option<Entity<bool>>| {
            let close_for = |msg: &'static str| {
                let (st, on_toast) = (close_state.clone(), self.cb.on_toast.clone());
                move |_: &ClickEvent, w: &mut Window, cx: &mut App| {
                    if let Some(s) = &st {
                        s.update(cx, |o, cx| {
                            *o = false;
                            cx.notify();
                        });
                    }
                    on_toast(ToastKind::Info, msg.into(), w, cx);
                }
            };
            let mut menu = Menu::new(id)
                .width(width::_240)
                .label("偏好设置")
                .item(
                    MenuItem::new((id, 1usize), "外观与语言")
                        .icon(Icon::Settings)
                        .hint("⌘,")
                        .active(true)
                        .on_click(close_for("打开外观与语言")),
                )
                .item(
                    MenuItem::new((id, 2usize), "算力余额")
                        .icon(Icon::Bolt)
                        .trailing_text("700")
                        .on_click(close_for("查看算力余额")),
                );
            if close_state.is_some() {
                let mut sub = MenuSub::new("ds-menu-sub", Icon::Monitor, "主题模式");
                for (sub_id, glyph, text, active) in SUB_THEMES {
                    let (st, on_toast) = (close_state.clone(), self.cb.on_toast.clone());
                    let on_pick: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |w, cx| {
                        if let Some(s) = &st {
                            s.update(cx, |o, cx| {
                                *o = false;
                                cx.notify();
                            });
                        }
                        on_toast(ToastKind::Info, format!("主题 · {text}").into(), w, cx);
                    });
                    sub = sub.item(SubItem {
                        id: sub_id.into(),
                        icon: Some(glyph),
                        label: text.into(),
                        active,
                        on_pick,
                    });
                }
                menu = menu.submenu(sub);
            }
            menu.label("操作")
                .item(
                    MenuItem::new((id, 3usize), "帮助与反馈")
                        .icon(Icon::Help)
                        .disabled(true),
                )
                .item(
                    MenuItem::new((id, 4usize), "清空会话记录")
                        .icon(Icon::Trash)
                        .destructive(true)
                        .on_click(close_for("触发清空确认")),
                )
        };

        let toggle_menu = menu_open.clone();
        let popup_el = shown.map(|s| {
            let dismiss_state = menu_open.clone();
            let dismiss = move |_: &MouseDownEvent, _: &mut Window, cx: &mut App| {
                dismiss_state.update(cx, |o, cx| {
                    *o = false;
                    cx.notify();
                });
            };
            popup(
                Placement::new(Side::Below, Align::Start).gap(space::_6),
                None,
                s,
                build_menu("ds-menu-popup", Some(menu_open.clone())),
                dismiss,
                window,
                cx,
            )
        });

        let trigger_box = div()
            .relative()
            .fixed_box()
            .child(
                Button::new("ds-menu-trigger")
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Medium)
                    .leading(Icon::Settings)
                    .label("展开浮层菜单")
                    .pressed(is_menu_open)
                    .on_click(move |_, _, cx| {
                        toggle_menu.update(cx, |o, cx| {
                            *o = !*o;
                            cx.notify();
                        });
                    }),
            )
            .children(popup_el);

        // 浮层展开时隐藏内联菜单，避开 Menu 内部固定 ElementId("menu-scroll") 冲突
        let preview = if !has_popup {
            build_menu("ds-menu-inline", None).into_any_element()
        } else {
            muted_label(
                "浮层已展开 · 悬停「主题模式」查看子菜单，Esc 关闭",
                style::NOTE,
                cx,
            )
            .into_any_element()
        };

        let menu_panel = vstack(space::_12)
            .flex_1()
            .min_w_n(width::_240)
            .p_n(space::_20)
            .squircle_look(radius::SURFACE, Look::new().fill(ink(c::MUTED, cx)))
            .child(trigger_box)
            .child(preview);

        div()
            .flex()
            .flex_wrap()
            .w_full()
            .min_w_0()
            .gap_n(space::_16)
            .child(
                Panel::new()
                    .flex_1()
                    .min_w_n(width::_240)
                    .p_n(space::_10)
                    .child(section),
            )
            .child(menu_panel)
    }
}

pub(crate) fn render_surfaces(cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let panel_grid = div()
        .flex()
        .flex_wrap()
        .w_full()
        .min_w_0()
        .gap_n(space::_12)
        .children(PANEL_SPECS.into_iter().map(|(form, title, meta)| {
            let panel = match form {
                PanelForm::Card => Panel::new(),
                PanelForm::Sheet => Panel::new().sheet(),
                PanelForm::SheetLit => Panel::new().sheet().lit(true),
                PanelForm::Window => Panel::new().window(),
            };
            panel
                .flex_1()
                .min_w_n(width::_160)
                .p_n(space::_16)
                .child(label(title, style::BASE_MEDIUM, cx))
                .child(muted_label(meta, style::CAPTION, cx).mt_n(space::_4))
        }));

    let flat_cell = |text: &'static str| {
        Panel::new()
            .flat()
            .grow()
            .justify_center()
            .px_n(space::_16)
            .child(muted_label(text, style::CAPTION, cx).truncate_line())
    };

    let header_split = Panel::new()
        .window()
        .w_full()
        .child(
            PanelHeader::new("PanelHeader")
                .subtitle("HeaderFrost")
                .action(
                    PanelHeader::button("ds-ph-plus", Icon::Plus)
                        .on_click(copy_click(cb, "PanelHeader")),
                ),
        )
        .child(hrule_subtle(cx))
        .child(FloatHeader::new("FloatHeader · compact").action(
            FloatHeader::button("ds-fh-close", Icon::Close).on_click(copy_click(cb, "FloatHeader")),
        ))
        .child(hrule_subtle(cx))
        .child(
            row_full(0.0)
                .h_n(space::_40)
                .child(flat_cell("Panel::flat · 左栏"))
                .child(Panel::rule(cx))
                .child(flat_cell("Panel::flat · 右栏")),
        );

    let glass_block = glass_stage(cx).child(
        vstack_full(space::_16)
            .relative()
            .child(
                wrap_row(space::_20)
                    .child(
                        ChatHeaderCard::new(
                            "ds-chc-group",
                            Avatar::new(AvatarKind::Group, avatar_size::ACCOUNT).name("Cell"),
                            "Cell 架构",
                        )
                        .verified(true)
                        .subtitle("113 成员 · 26 在线")
                        .on_click(copy_click(cb, "ChatHeaderCard")),
                    )
                    .child(
                        ChatHeaderCard::new(
                            "ds-chc-lucy",
                            Avatar::new(AvatarKind::Bot, avatar_size::ACCOUNT).name("Lucy"),
                            "Lucy",
                        )
                        .lucy(true)
                        .subtitle("随时待命")
                        .on_click(info_click(cb, "打开 Lucy 资料")),
                    ),
            )
            .child(
                wrap_row(space::_12)
                    .child(
                        frosted::surface(
                            row().id("ds-glass-cap").gap_n(space::_8),
                            Rounding::capsule(),
                            GlassSpec::capsule().id("ds-glass-cap-fx"),
                            cx,
                        )
                        .h_n(shell::TABBAR_CONTROL)
                        .px_n(space::_14)
                        .child(Icon::Search.el(icon::MD, ink(c::MUTED_FOREGROUND, cx)))
                        .child(muted_label(
                            "GlassSpec::capsule",
                            style::LABEL,
                            cx,
                        )),
                    )
                    .child(
                        frosted::surface(
                            row_between_gap(space::_16).id("ds-glass-card"),
                            Rounding::squircle(radius::CARD),
                            GlassSpec::card().interactive(true).id("ds-glass-card-fx"),
                            cx,
                        )
                        .grow()
                        .min_w_n(width::_200)
                        .pxy(space::_16, space::_12)
                        .cursor_pointer()
                        .child(label("frosted::surface", style::LABEL_MEDIUM, cx))
                        .child(muted_label("Hover 追光", style::CAPTION, cx))
                        .on_click(copy_click(cb, "frosted::surface")),
                    ),
            ),
    );

    let group_card = GroupCard::new()
        .title("通用偏好")
        .row(
            GroupRow::new("ds-gr-1", "通知提醒")
                .icon(Icon::Bell)
                .value("已开启")
                .on_click(info_click(cb, "打开通知提醒")),
        )
        .row(
            GroupRow::new("ds-gr-2", "授权管理")
                .icon(Icon::Shield)
                .subtitle("连接器与范围")
                .trailing(
                    Button::new("ds-gr-manage")
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Small)
                        .label("管理")
                        .on_click(info_click(cb, "进入授权管理")),
                ),
        )
        .row(
            GroupRow::new("ds-gr-accent", "添加联系人")
                .icon(Icon::PersonAdd)
                .accent(true)
                .on_click(info_click(cb, "添加联系人")),
        )
        .row(
            GroupRow::new("ds-gr-del", "清空历史")
                .icon(Icon::Trash)
                .destructive(true)
                .on_click(info_click(cb, "触发清理确认")),
        )
        .row(
            GroupInfoRow::new("ds-gr-info", "Cell ID", "@cell")
                .icon(Icon::User)
                .one_line()
                .on_click(copy_click(cb, "@cell"))
                .action(Icon::Copy, copy_click(cb, "@cell")),
        )
        .row(
            GroupPersonRow::new(
                "ds-gr-person",
                "助手",
                "Lucy",
                Avatar::new(AvatarKind::Bot, avatar_size::MEDIUM).name("Lucy"),
            )
            .on_click(copy_click(cb, "GroupPersonRow")),
        )
        .footer("无边框色阶卡片 · 内缩 20px 发丝线");

    let listing_block = vstack(space::_8)
        .flex_1()
        .min_w_n(width::_240)
        .child(ListingHeader::new("官方细胞").action(
            "ds-list-all",
            "全部",
            copy_click(cb, "ListingHeader"),
        ))
        .child(
            ListingCard::new()
                .child(
                    ListingRow::new(
                        "ds-list-1",
                        CellLogo::new(CellLogoKind::Channels),
                        "提供服务",
                        "官方 · 16 平台",
                        "打开",
                    )
                    .coin(PlanCoinTone::Azure)
                    .badge("官方")
                    .description("选题、跨平台分发与数据复盘")
                    .on_action(info_click(cb, "打开提供服务"))
                    .on_click(copy_click(cb, "ListingRow")),
                )
                .child(
                    ListingRow::new(
                        "ds-list-2",
                        CellLogo::new(CellLogoKind::Activities),
                        "活动与聚会",
                        "官方 · 票务",
                        "已启用",
                    )
                    .description("发起聚会、签到核销与相册共享")
                    .action_quiet(true)
                    .divider(false)
                    .on_action(info_click(cb, "查看活动细胞"))
                    .on_click(info_click(cb, "进入活动主页")),
                ),
        );

    let group_and_listing = div()
        .flex()
        .flex_wrap()
        .w_full()
        .min_w_0()
        .gap_n(space::_16)
        .child(div().flex_1().min_w_n(width::_240).child(group_card))
        .child(listing_block);

    vstack_full(space::_24)
        .child(section_header(
            "surf-panel",
            "无边框色阶面板与页头",
            "Panel",
            cb.on_toast.clone(),
            cx,
        ))
        .child(panel_grid)
        .child(header_split)
        .child(section_header(
            "surf-glass",
            "液态玻璃表面",
            "ChatHeaderCard",
            cb.on_toast.clone(),
            cx,
        ))
        .child(glass_block)
        .child(section_header(
            "surf-group",
            "分组卡与上架列表",
            "GroupCard",
            cb.on_toast.clone(),
            cx,
        ))
        .child(group_and_listing)
        .child(section_header(
            "surf-nav-menu",
            "侧栏行与悬浮菜单",
            "SidebarButton",
            cb.on_toast.clone(),
            cx,
        ))
        .child(LiveNavAndMenu { cb: cb.clone() })
}
