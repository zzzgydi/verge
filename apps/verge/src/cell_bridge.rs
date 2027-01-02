// [INPUT]: 依赖 cell_ui（palette、tokens、theme、Icon、Button、ButtonVariant、Switch、SwitchSize、Badge、BadgeVariant、Segmented、SegmentItem、Empty、EmptySize、SurfaceExt、TwExt、TwSurfaceExt、Look、Rounding）与 gpui_kit。
// [OUTPUT]: 提供 Verge 全站统一的 Cell 范式桥接层：iOS 同源 Hugeicons Stroke Rounded 路径映射（resolve_hugeicon_path）、Cell 语义色/延迟色映射、Cell 卡片与工具按钮工厂。
// [POS]: apps/verge 接入本地复制版 crates/cell-ui 的唯一架构接缝；确保零硬编码散色、零 Lucide/Kubai 图标回流，所有页面与组件共用同一套 Cell 桌面大端原语。
// [PROTOCOL]: 变更时更新此头部，然后检查 GEMINI.md

#![allow(dead_code)]

use cell_ui::palette as c;
use cell_ui::prelude::*;
use cell_ui::tokens::{self, icon as I, radius, role::line, space};
use gpui_kit::{App, Hsla, Svg, px};

/// Resolve any legacy `icons/<name>.svg` asset path (from gpui-kit components or Verge legacy calls)
/// onto Cell's canonical Hugeicons Stroke Rounded SVG bytes (100% aligned with Cell iOS).
pub fn resolve_hugeicon_svg(path: &str) -> Option<&'static [u8]> {
    let icon = match path {
        "icons/search.svg" => Icon::Search,
        "icons/close.svg" | "icons/x.svg" | "icons/window-close.svg" => Icon::Close,
        "icons/plus.svg" => Icon::Plus,
        "icons/minus.svg" | "icons/window-minimize.svg" => Icon::Minus,
        "icons/check.svg" => Icon::Check,
        "icons/circle-check.svg" | "icons/check-circle.svg" => Icon::CheckOk,
        "icons/circle-x.svg" | "icons/close-circle.svg" => Icon::CrossCircle,
        "icons/circle-alert.svg" | "icons/alert-circle.svg" => Icon::Alert,
        "icons/triangle-alert.svg" => Icon::TriangleAlert,
        "icons/info.svg" => Icon::Info,
        "icons/copy.svg" => Icon::Copy,
        "icons/trash.svg" | "icons/delete.svg" => Icon::Trash,
        "icons/settings.svg" => Icon::Settings,
        "icons/settings-2.svg" | "icons/sliders.svg" => Icon::Sliders,
        "icons/globe.svg" => Icon::Globe,
        "icons/network.svg" => Icon::Network,
        "icons/layout-dashboard.svg" | "icons/dashboard.svg" => Icon::Dashboard,
        "icons/layout-list.svg" => Icon::LayoutList,
        "icons/layers.svg" => Icon::Layers,
        "icons/gauge.svg" => Icon::Gauge,
        "icons/file.svg" => Icon::File,
        "icons/file-text.svg" => Icon::FileText,
        "icons/folder.svg" => Icon::Folder,
        "icons/folder-open.svg" => Icon::FolderOpen,
        "icons/git-branch.svg" => Icon::GitBranch,
        "icons/activity.svg" => Icon::Activity,
        "icons/square-terminal.svg" => Icon::SquareTerminal,
        "icons/terminal.svg" => Icon::Terminal,
        "icons/play.svg" => Icon::Play,
        "icons/pause.svg" => Icon::Pause,
        "icons/square.svg" | "icons/circle-stop.svg" | "icons/stop-circle.svg" => Icon::ToolKill,
        "icons/refresh-cw.svg" | "icons/rotate-cw.svg" | "icons/refresh.svg" => Icon::RotateCw,
        "icons/undo.svg" | "icons/undo-2.svg" | "icons/rotate-ccw.svg" => Icon::Undo,
        "icons/redo.svg" | "icons/redo-2.svg" => Icon::Redo,
        "icons/eye.svg" => Icon::Eye,
        "icons/eye-off.svg" => Icon::EyeOff,
        "icons/sun.svg" => Icon::Sun,
        "icons/moon.svg" => Icon::Moon,
        "icons/monitor.svg" => Icon::Monitor,
        "icons/palette.svg" => Icon::Palette,
        "icons/sparkles.svg" => Icon::Sparkles,
        "icons/zap.svg" | "icons/bolt.svg" => Icon::Bolt,
        "icons/bot.svg" => Icon::Bot,
        "icons/clock.svg" => Icon::Clock,
        "icons/calendar.svg" => Icon::Calendar,
        "icons/external-link.svg" | "icons/arrow-up-right.svg" => Icon::ArrowUpRight,
        "icons/arrow-up.svg" => Icon::ArrowUp,
        "icons/arrow-down.svg" => Icon::ArrowDown,
        "icons/arrow-left.svg" => Icon::ArrowLeft,
        "icons/arrow-right.svg" => Icon::ArrowRight,
        "icons/arrow-up-down.svg"
        | "icons/sort-ascending.svg"
        | "icons/sort-descending.svg" => Icon::ArrowUpDown,
        "icons/chevron-up.svg" => Icon::ChevronUp,
        "icons/chevron-down.svg" => Icon::ChevronDown,
        "icons/chevron-left.svg" => Icon::Back,
        "icons/chevron-right.svg" => Icon::ChevronRight,
        "icons/chevrons-up-down.svg" => Icon::ChevronsUpDown,
        "icons/chevrons-down-up.svg" => Icon::ChevronsDownUp,
        "icons/ellipsis.svg" | "icons/more-horizontal.svg" | "icons/more.svg" => Icon::More,
        "icons/more-vertical.svg" => Icon::MoreVertical,
        "icons/panel-left.svg" | "icons/panel-left-open.svg" | "icons/sidebar.svg" => {
            Icon::SidebarOpen
        }
        "icons/panel-left-close.svg" => Icon::SidebarClose,
        "icons/panel-right.svg" | "icons/panel-right-open.svg" => Icon::SidebarRightOpen,
        "icons/panel-right-close.svg" => Icon::SidebarRightClose,
        "icons/maximize.svg" | "icons/window-maximize.svg" => Icon::Fullscreen,
        "icons/minimize.svg" | "icons/window-restore.svg" => Icon::Minimize,
        "icons/table.svg" | "icons/table-2.svg" => Icon::Table,
        "icons/inspector.svg" | "icons/inspect.svg" => Icon::Inspect,
        "icons/inbox.svg" => Icon::Inbox,
        "icons/book-open.svg" => Icon::BookOpen,
        "icons/github.svg" => Icon::Github,
        "icons/star.svg" | "icons/star-fill.svg" => Icon::Star,
        "icons/ban.svg" => Icon::Ban,
        "icons/loader.svg" | "icons/loader-circle.svg" => Icon::Spinner,
        "icons/locate-fixed.svg" => Icon::Locate,
        "icons/cpu.svg" => Icon::Cpu,
        "icons/hard-drive.svg" => Icon::HardDrive,
        "icons/user.svg" | "icons/user-round.svg" => Icon::User,
        "icons/mic.svg" => Icon::Mic,
        "icons/bell.svg" => Icon::Bell,
        "icons/shield.svg" | "icons/shield-check.svg" => Icon::Shield,
        "icons/lock.svg" => Icon::Lock,
        "icons/key.svg" => Icon::Key,
        "icons/pin.svg" => Icon::Pin,
        "icons/link.svg" => Icon::Link,
        "icons/wifi.svg" => Icon::Wifi,
        "icons/filter.svg" => Icon::Filter,
        "icons/download.svg" => Icon::Download,
        "icons/upload.svg" => Icon::Share,
        "icons/qr-code.svg" => Icon::QrCode,
        "icons/map.svg" => Icon::Map,
        "icons/heart.svg" => Icon::Heart,
        "icons/home.svg" => Icon::Home,
        "icons/code.svg" => Icon::Code,
        _ => return None,
    };
    Some(icon.bytes())
}

/// Render an authentic Cell Hugeicons Stroke Rounded glyph (matching Cell iOS paradigm).
#[inline]
pub fn hugeicon(icon: Icon, size: f32, color: Hsla) -> Svg {
    icon.el(size, color)
}

/// Standard 16px Cell icon tinted with foreground or muted ink.
#[inline]
pub fn nav_icon(icon: Icon, active: bool, cx: &App) -> Svg {
    let color = if active {
        ink(c::FOREGROUND, cx)
    } else {
        ink(c::GLYPH, cx)
    };
    icon.el(I::MD, color)
}

/// Cell-semantic delay tone for proxy latency badges and indicators.
#[inline]
pub fn delay_tone(delay_ms: u32) -> cell_ui::Tone {
    match delay_ms {
        0 => c::DESTRUCTIVE,
        1..200 => c::SUCCESS,
        200..800 => c::WARNING,
        _ => c::NEON_STRONG,
    }
}

/// Cell squircle card look (opaque CARD fill + 1px HAIRLINE stroke, zero heavy double borders).
#[inline]
pub fn card_look(cx: &App) -> Look {
    Look::new()
        .fill(ink(c::CARD, cx))
        .border(line::HAIRLINE, ink(c::HAIRLINE, cx))
}

/// Cell recessed tonal well look (MUTED fill + subtle hairline).
#[inline]
pub fn well_look(cx: &App) -> Look {
    Look::new()
        .fill(ink(c::MUTED, cx))
        .border(line::HAIRLINE, ink(c::HAIRLINE_SUBTLE, cx))
}

/// Cell interactive row look (hover ACCENT, press ACCENT_PRESSED).
#[inline]
pub fn interactive_row_look(selected: bool, cx: &App) -> Look {
    if selected {
        Look::new()
            .fill(ink(c::SIDEBAR_SELECTED, cx))
            .border(line::HAIRLINE, ink(c::HAIRLINE_STRONG, cx))
    } else {
        Look::new()
            .hover(ink(c::ACCENT, cx))
            .press(ink(c::ACCENT_PRESSED, cx))
    }
}

/// Cell squircle radius constants re-exported for Verge surfaces.
pub mod radii {
    use super::radius;
    pub const PANE: f32 = radius::SURFACE;
    pub const CARD: f32 = radius::CARD;
    pub const CONTROL: f32 = radius::CONTROL;
    pub const MD: f32 = radius::MD;
    pub const SM: f32 = radius::SM;
}

/// Convenience helper for Cell section headers matching `tokens::style::TITLE`.
#[inline]
pub fn section_title(text: impl Into<gpui_kit::SharedString>, cx: &App) -> gpui_kit::Div {
    gpui_kit::div()
        .type_style(style::TITLE)
        .fg(cx)
        .child(text.into())
}

/// Convenience helper for Cell monospace telemetry values (`Google Sans Code` + `tnum`).
#[inline]
pub fn mono_metric(
    text: impl Into<gpui_kit::SharedString>,
    ts: TypeStyle,
    cx: &App,
) -> gpui_kit::Div {
    gpui_kit::div()
        .type_style(ts.tabular())
        .mono()
        .fg(cx)
        .child(text.into())
}

/// Compact Cell hairline divider matching `cell_ui::palette::HAIRLINE`.
#[inline]
pub fn divider_h(cx: &App) -> gpui_kit::Div {
    gpui_kit::div()
        .w_full()
        .h(px(line::HAIRLINE))
        .bg(ink(c::HAIRLINE, cx))
        .flex_shrink_0()
}

/// Compact Cell spacing tokens shortcut.
pub use space as spacing;
pub use tokens::style as type_scale;
