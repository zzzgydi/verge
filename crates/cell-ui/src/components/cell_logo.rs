// [INPUT]: 依赖 gpui-kit（App、Hsla、IntoElement、ObjectFit、RenderOnce、Styled、Window、img、px），foundation::{palette, theme::{ink, mix}}，以及 foundation::icons::Assets 内嵌注册的 cells/*.png 位图路径。
// [OUTPUT]: 提供 CellLogo、CellLogoKind、UpcomingCellLogoKind、CellLogoSize、cell_logo_ink 与 cell_logo_tint。
// [POS]: components 层的官方与即将推出细胞图标唯一入口（对齐 web ui/cell-logo.tsx 与 iOS CCCellLogo）。CellLogoKind 与 UpcomingCellLogoKind 类型正交，即将推出的细胞无法进入仅收 CellLogoKind 的槽位。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::foundation::{
    palette as c,
    theme::{ink, mix},
};

/// 现行官方细胞图标标识（约会 · 找服务 · 提供服务 · 商业寻人 · 活动）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CellLogoKind {
    Dating,
    Services,
    Channels,
    Business,
    Activities,
}

impl CellLogoKind {
    pub const fn asset_path(self) -> &'static str {
        match self {
            Self::Dating => "cells/dating.png",
            Self::Services => "cells/services.png",
            Self::Channels => "cells/channels.png",
            Self::Business => "cells/business.png",
            Self::Activities => "cells/activities.png",
        }
    }
}

/// 即将推出的官方细胞图标标识（按目录规范次序，与 CellLogoKind 独立分型）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UpcomingCellLogoKind {
    Travel,
    Jobs,
    Rentals,
}

impl UpcomingCellLogoKind {
    pub const fn asset_path(self) -> &'static str {
        match self {
            Self::Travel => "cells/travel.png",
            Self::Jobs => "cells/jobs.png",
            Self::Rentals => "cells/rentals.png",
        }
    }
}

/// 细胞图标尺寸档（对齐 web CELL_LOGO_SIZE）
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CellLogoSize {
    /// 18px（聊天输入栏细胞标签）
    Inline,
    /// 28px（侧栏紧凑行）
    Compact,
    /// 40px（上架列表行）
    #[default]
    Row,
    /// 72px（细胞主页）
    Hero,
}

impl CellLogoSize {
    pub const fn px(self) -> f32 {
        match self {
            Self::Inline => 18.0,
            Self::Compact => 28.0,
            Self::Row => 40.0,
            Self::Hero => 72.0,
        }
    }
}

/// 聊天输入框句首细胞标签的前景色（对齐 web CELL_LOGO_META[kind].ink）
pub fn cell_logo_ink(kind: CellLogoKind, cx: &App) -> Hsla {
    match kind {
        CellLogoKind::Dating => ink(c::NEON_TYPE, cx),
        CellLogoKind::Services => mix(ink(c::AZURE, cx), ink(c::NEON_TYPE, cx), 0.42),
        CellLogoKind::Business => ink(c::AZURE, cx),
        CellLogoKind::Channels | CellLogoKind::Activities => ink(c::FOREGROUND, cx),
    }
}

/// 细胞主页示例看板柱状条主色（对齐 web CELL_LOGO_META[kind].tint）
pub fn cell_logo_tint(kind: CellLogoKind, cx: &App) -> Hsla {
    match kind {
        CellLogoKind::Dating => ink(c::NEON, cx),
        CellLogoKind::Services => mix(ink(c::AZURE, cx), ink(c::NEON, cx), 0.42),
        CellLogoKind::Channels => mix(ink(c::SOL, cx), ink(c::WARNING, cx), 0.55),
        CellLogoKind::Business => ink(c::AZURE, cx),
        CellLogoKind::Activities => ink(c::AQUA, cx),
    }
}

/// 官方与即将推出细胞的位图图标元素
#[derive(IntoElement)]
pub struct CellLogo {
    path: &'static str,
    size: CellLogoSize,
}

impl CellLogo {
    /// 现行官方细胞图标（缺省 Row 40px）
    pub fn new(kind: CellLogoKind) -> Self {
        Self {
            path: kind.asset_path(),
            size: CellLogoSize::Row,
        }
    }

    /// 即将推出的官方细胞图标（缺省 Row 40px）
    pub fn upcoming(kind: UpcomingCellLogoKind) -> Self {
        Self {
            path: kind.asset_path(),
            size: CellLogoSize::Row,
        }
    }

    /// 尺寸档（Inline 18 / Compact 28 / Row 40 / Hero 72）
    pub fn size(mut self, size: CellLogoSize) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for CellLogo {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let side = self.size.px();
        img(self.path)
            .size(px(side))
            .object_fit(ObjectFit::Contain)
            .flex_none()
    }
}
