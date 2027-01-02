// [INPUT]: 依赖 gpui-kit（GPUI 与它的行为件）、resvg（粉尘的离屏光栅）、image（全屏光场的位图交 GPUI）；依赖六层子模块 foundation、geometry、primitives、effects、components、领域组合件 chat、maker、viewer 与内置设计系统展台 showcase。
// [OUTPUT]: 提供 crate 的唯一公开面：命名空间 palette、tokens、weight、typeface、layer、covers、timing、limits、theme、motion、name_color（五档会员名字颜色 NameColorTier / NameColorPaint / NameColorSpec / NAME_COLORS / render_gradient_name / swatch_fill / aura_background）、geometry、paint、skin、soft_edge（全局唯一渐进模糊范式 FrostEdge / FrostSide / FrostEdgeSize / FrostStage / HeaderFrost / FooterFrost）、paper、prefs、privacy、picture、dust、aura、lucy_shimmer、heatwave、particle_rays、frosted、kinetic_scroll、chat（含 BubbleTheme / BubbleThemePreset / BubbleColors / bubble_colors）、maker、viewer、showcase、prelude，与 crate 根的值类型、面原语、渐进模糊幕、接线座、国旗、拖窗 drag_region、全部组件类型（含 Badge / BadgeVariant、CellLogo / CellLogoKind / UpcomingCellLogoKind / CellLogoSize / cell_logo_ink / cell_logo_tint、ListingCard / ListingHeader / ListingRow、DashboardPanel、SettingsPage / SettingsPageHeader / SettingsSection / SettingsCard / SettingsRow / SettingsDivider / SettingsMetricStack / SettingsMetricCard / SettingsMetricSegment / SettingsRadioGroup / SettingsRadioOption / SettingsRadioVariant / SettingsTone、GlassTile / GlassTileRow、MembershipPassDeck / MembershipPassCard、DirectoryPage / DirectorySection / DirectoryItem、CellUnit / CellUnitTone、BrandTile / SocialBrand、PlanCoin / PlanCoinTone / PlanCoinSize、SidebarButton、ModalShell / ModalFooter、Menu / MenuItem、Swatch、Empty、3D Switch）与拖宽热区（grip、drag_width）。
// [POS]: cell-ui 的桌面一端。它与 web、iOS、Android 同读一份令牌，web 的每件壳原语在这里有一件 GPUI 同形物，对照表在层自下而上依赖，层目录私有，公开面只在本文件按层转出，一项一条公开路径。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! Cell 设计系统的桌面一端：GPUI 组件库。
//!
//! 它与 web、iOS、Android、HarmonyOS 同读一份令牌（`cell-ui/tokens`），web 的每件原语在这里有一件
//! GPUI 同形物。gpui-kit 只出行为件（编辑器、滚动、slider），皮一律由本 crate 给。
//!
//! # 分层
//!
//! 层与层只自下而上依赖：
//!
//! | 层 | 内容 |
//! | --- | --- |
//! | foundation | 令牌值类型 [`Tone`]、生成的 [`palette`] 与 [`tokens`]、活动封面库 [`covers`]、取色 [`theme`]、字重 [`weight`]、随包字体 [`typeface`]、浮层次序 [`layer`]、动效 [`motion`]（三档、弹簧与入场配方）、控件档 [`ControlSize`]、图标 [`Icon`]、内核规则的接线座 [`install_rules`]、存储环境的接线座 [`install_storage_env`]（封面库按它取 R2 主机）、系统无障碍的接线座 [`install_access`] |
//! | [`geometry`] | 与 web、iOS 逐式同构的纯几何：平滑圆角、胶囊、阴影层、气泡与舷窗轮廓。不碰 GPUI |
//! | primitives | 路径 [`paint`]、面 [`Surface`]、皮 [`skin`]、渐进模糊软边 [`soft_edge`]（全局唯一 [`FrostEdge`] / [`HeaderFrost`] / [`FooterFrost`] / [`FrostStage`]）、渐隐 [`GradientFade`]、动态图片接缝 [`picture`] |
//! | effects | 粉尘 [`dust`]、全屏光场 [`aura`]、Lucy 输入栏流光 [`lucy_shimmer`]、暗卡热浪 [`heatwave`]、暗卡光束微尘 [`particle_rays`]、磨砂玻璃 [`frosted`] 与轻阻尼滚动 [`kinetic_scroll`] |
//! | components | 通用组件：[`Button`]、[`Input`]、[`Menu`]、[`Panel`]、[`GroupCard`] 等，每件一个模块 |
//! | [`chat`]、[`maker`]、[`viewer`] | 领域组合件：对话时间线、Maker 面板与媒体查看器 |
//!
//! # 用法
//!
//! ```ignore
//! use cell_ui::prelude::*;
//!
//! // 启动时：资源源与主题
//! gpui_kit::application().with_assets(cell_ui::Assets).run(|cx| {
//!     cell_ui::theme::sync(window.appearance(), cx);
//! });
//!
//! // 渲染里：组件只认数据与回调
//! Button::new("send").variant(ButtonVariant::Primary).label("发送").on_click(|_, _, _| {});
//! div().surface(Rounding::squircle(cell_ui::tokens::radius::CARD), Look::new().fill(ink(cell_ui::palette::CARD, cx)));
//! ```
//!
//! 动态图片要由宿主装一条实现 [`picture::Pictures`] 的管线；没装时组件落占位。

mod components;
mod effects;
mod foundation;
mod primitives;

pub mod chat;
pub mod geometry;
pub mod maker;
pub mod prelude;
pub mod showcase;
pub mod viewer;

// ━━━ foundation：令牌、取色、动效、系统无障碍、控件档、图标 ━━━
pub use foundation::access::install_access;
pub use foundation::control::ControlSize;
pub use foundation::icons::{Assets, Icon, app_mark};
pub use foundation::name_color::{
    NAME_COLORS, NameColorPaint, NameColorSpec, NameColorTier, aura_background, name_color_by_id,
    name_color_default, name_colors_in_tier, rgb_hsla, sample_gradient_3,
    swatch_fill,
};
pub use foundation::rules::{
    ClockRounding, FileLook, PaperArt, Rules, VoiceBar, install_rules,
};
pub use foundation::storage_env::{StorageEnv, install_storage_env};
pub use foundation::typeface::install_fonts;
pub use foundation::{
    Tone, covers, layer, limits, motion, name_color, palette, prices, theme, timing, tokens,
    typeface, weight,
};

// ━━━ primitives：路径、面、皮、渐隐、全局唯一渐进模糊幕、图片接缝、Tailwind-for-GPUI 原语 ━━━
pub use primitives::dsl::{
    TwExt, TwSurfaceExt, TypeStyle, center, center_col, center_sq, click_center_sq, click_col, click_row, col,
    col_full, divided_col, faint_label, grow_col, grow_col_gap, grow_row, hrule,
    hrule_subtle, hrule_subtle_inset, hstack, label, muted_label, render_gradient_name, row,
    row_between, row_between_gap, row_full, spacer, style, tone_label, trunc_label, vstack,
    vstack_full, wrap_row,
};
pub use primitives::fade::{FadeEdge, GradientFade};
pub use primitives::soft_edge::{
    FooterFrost, FrostEdge, FrostEdgeSize, FrostSide, FrostStage, HeaderFrost,
};
pub use primitives::surface::{Look, Rounding, Surface, SurfaceExt, paint_portal, shadow_reach};
pub use primitives::{dsl, paint, picture, skin, soft_edge};

// ━━━ effects：粉尘、全屏光场、Lucy 输入栏流光、暗卡热浪、暗卡光束微尘、磨砂玻璃、物理阻尼滚动 ━━━
pub use effects::{aura, dust, frosted, heatwave, kinetic_scroll, lucy_shimmer, particle_rays};

// ━━━ components：通用组件 ━━━
pub use components::avatar::{Avatar, AvatarKind};
pub use components::badge::{Badge, BadgeVariant};
pub use components::brand_tile::{BrandTile, SocialBrand};
pub use components::button::{Button, ButtonVariant};
pub use components::cell_logo::{
    CellLogo, CellLogoKind, CellLogoSize, UpcomingCellLogoKind, cell_logo_ink, cell_logo_tint,
};
pub use components::chat_header_card::ChatHeaderCard;
pub use components::count_badge::CountBadge;
pub use components::dashboard_panel::DashboardPanel;
pub use components::directory::{DirectoryItem, DirectoryPage, DirectorySection};
pub use components::empty::{Empty, EmptySize};
pub use components::fixed_list::{FixedList, FixedListState};
pub use components::flag::flag;
pub use components::glass_tile::{GlassTile, GlassTileRow, glass_tile_row};
pub use components::group_card::{GroupCard, GroupInfoRow, GroupPersonRow, GroupRow};
pub use components::input::{Input, InputVariant, TextArea, unseen_area};
pub use components::lamp::{Lamp, LampState};
pub use components::listing_row::{ListingCard, ListingHeader, ListingRow};
pub use components::membership_pass_card::{
    MembershipPassBackdrop, MembershipPassCard, MembershipPassCta, MembershipPassDeck,
    MembershipPassDensity, MembershipPassRegisterRow,
};
pub use components::menu::{Menu, MenuItem, MenuSub, OnPick, SubItem, popup};
pub use components::message_row::{MessageRow, MessageRowSkeleton, Preview};
pub use components::modal::{
    AlertShell, ModalFooter, ModalShell, ModalSlot, Shown, modal, modal_card, modal_close, modal_scrim,
    on_escape, set_modal_close_label,
};
pub use components::nav_rail::{NavRail, NavRailButton, UpdateButton};
pub use components::option_row::OptionRow;
pub use components::page::{PageContent, page_column};
pub use components::pane::{
    PagePane, PaneBody, PaneHeader, PaneRule, PaneSection, PaneTitle, list_row,
    pane_action, pane_row_look,
};
pub use components::panel::{
    FloatHeader, Panel, PanelHeader, SearchPanelFilter, SearchPanelHeader,
};
pub use components::paper;
pub use components::pass_band::Swatch;
pub use components::pass_card::{PassBee, PassBeeState, PassCard, PassCue, PassStat};
pub use components::phone_field::PhoneField;
pub use components::plan_coin::{PlanCoin, PlanCoinSize, PlanCoinTone};
pub use components::popover::{Align, Placement, Side};
pub use components::prefs;
pub use components::privacy;
pub use components::remote_image::RemoteImage;
pub use components::ripple::Ripple;
pub use components::scroll::ScrollBody;
pub use components::search::{SearchField, SearchRecents};
pub use components::segmented::{SegmentItem, Segmented};
pub use components::select::{Select, SelectItem, SelectVariant};
pub use components::settings::{
    SettingsCard, SettingsDivider, SettingsMetricCard, SettingsMetricSegment, SettingsMetricStack,
    SettingsPage, SettingsPageHeader, SettingsRadioGroup, SettingsRadioOption,
    SettingsRadioVariant, SettingsRow, SettingsSection, SettingsTone,
};
pub use components::shared_items::{SharedRow, SharedTile, shared_grid};
pub use components::sidebar_button::SidebarButton;
pub use components::skeleton::SkeletonText;
pub use components::splitter::{ResizeSide, drag_width, grip};
pub use components::cell_unit::{CellUnitTone, CellUnit};
pub use components::switch::{Switch, SwitchSize};
pub use components::tab_bar::TabBar;
pub use components::tag::tag;
pub use components::text_field::TextField;
pub use components::ticket::{Ticket, TicketTool};
pub use components::tip::tip;
pub use components::toast::{ToastKind, push_toast, toast_layer};
pub use components::window_bar::{WindowBar, drag_region};
