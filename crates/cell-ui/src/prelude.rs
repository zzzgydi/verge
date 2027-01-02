// [INPUT]: 依赖 crate 根转出的组件类型、面原语、渐进模糊幕、Icon、ControlSize、五档会员名字颜色类型与助手，与 theme 的 ink、ink_alpha。
// [OUTPUT]: 提供一行 `use cell_ui::prelude::*` 即可写界面的常用名字。
// [POS]: cell-ui 公开面的便捷入口。它只转出 crate 根已有的名字，不新增类型。命名空间（palette、tokens、chat、viewer 等）不进 prelude，照常按路径取。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 常用名字：组件、面原语、渐进模糊幕、图标与取色。

pub use crate::theme::{ink, ink_alpha};
pub use crate::{
    Align, Avatar, AvatarKind, Badge, BadgeVariant, BrandTile, Button, ButtonVariant,
    CellLogo, CellLogoKind, CellLogoSize, ChatHeaderCard,
    ControlSize, CountBadge, DashboardPanel, DirectoryItem, DirectoryPage,
    DirectorySection, Empty, EmptySize, FloatHeader, FooterFrost, FrostEdge, FrostEdgeSize,
    FrostSide, FrostStage, GlassTile, GlassTileRow, GroupCard, GroupInfoRow, GroupPersonRow,
    GroupRow, HeaderFrost, Icon, Input, InputVariant, ListingCard, ListingHeader, ListingRow,
    Look, MembershipPassBackdrop,
    MembershipPassCard, MembershipPassCta, MembershipPassDeck, MembershipPassDensity,
    MembershipPassRegisterRow, Menu, MenuItem, MenuSub, MessageRow,
    AlertShell, MessageRowSkeleton, ModalFooter, ModalShell, ModalSlot, NAME_COLORS, NameColorPaint,
    NameColorSpec, NameColorTier, OptionRow, PageContent, PagePane, PaneBody, PaneHeader,
    PaneRule,PaneSection, PaneTitle, Panel, PanelHeader, PassBee, PassBeeState,
    PassCard, PassCue, PassStat, Placement, PlanCoin, PlanCoinSize, PlanCoinTone,
    Preview, RemoteImage, Ripple, Rounding, ScrollBody, SearchField, SearchPanelFilter,
    SearchPanelHeader, SearchRecents, SegmentItem, Segmented, Select, SelectItem, SelectVariant,
    SettingsCard, SettingsDivider, SettingsMetricCard, SettingsMetricSegment, SettingsMetricStack,
    SettingsPage, SettingsPageHeader, SettingsRadioGroup, SettingsRadioOption,
    SettingsRadioVariant, SettingsRow, SettingsSection, SettingsTone, SharedRow, SharedTile,
    Shown, Side, SidebarButton, SkeletonText, SocialBrand, SubItem, CellUnitTone,
    CellUnit, Surface, SurfaceExt, Swatch, Switch, SwitchSize, TabBar, TextArea, TextField,
    ToastKind, TwExt, TwSurfaceExt, TypeStyle, UpcomingCellLogoKind, WindowBar, aura_background,
    cell_logo_ink, cell_logo_tint, center, center_col, center_sq,
    click_center_sq, click_col, click_row, col, col_full, divided_col, drag_region, faint_label,
    glass_tile_row, grow_col, grow_col_gap, grow_row, hrule, hrule_subtle,
    hrule_subtle_inset, hstack,
    label, modal, modal_scrim, muted_label, name_color_by_id,
    name_color_default, name_colors_in_tier, popup, render_gradient_name, rgb_hsla, row,
    row_between, row_between_gap, row_full, shared_grid, spacer, style, swatch_fill, tip, toast_layer,
    tone_label, trunc_label, vstack, vstack_full, wrap_row,
};
