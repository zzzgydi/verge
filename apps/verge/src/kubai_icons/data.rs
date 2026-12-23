//! Static Kubai Line icon geometry and motion definitions.
//!
//! Single source of truth for both static `currentColor` SVG assets (`assets.rs`)
//! and multi-part spring micro-motion icons (`element.rs`).
//!
//! Source: https://github.com/kubai087/kubai-icons (`icons-line/*.json`).
//! Licensed under the MIT License:
//! Copyright (c) 2026 Kubai087 and the Kubai Icons contributors.

use super::schema::{
    ClipKind, FromSpec, FxKind, FxSpec, FxTarget, KeysSpec, KubaiLineVariant, LineArea, LineClip,
    LineCut, LineIconDef, LineLayer, LineSnapshot,
};

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KubaiLineIcon {
    AppWindows,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    ArrowUpDown,
    Asterisk,
    Ban,
    Battery,
    BatteryCharging,
    BatteryLow,
    BatteryMedium,
    Bell,
    BookOpen,
    Bot,
    Building,
    Calendar,
    CaseSensitive,
    ChartPie,
    Check,
    ChevronDown,
    ChevronLeft,
    ChevronRight,
    ChevronUp,
    ChevronsDownUp,
    ChevronsUpDown,
    CircleAlert,
    CircleCheck,
    CircleStop,
    CircleX,
    Clock,
    Copy,
    Cpu,
    Delete,
    ExternalLink,
    Eye,
    EyeOff,
    File,
    FileText,
    Folder,
    FolderOpen,
    Frame,
    GalleryVerticalEnd,
    Gauge,
    GitBranch,
    Globe,
    HardDrive,
    Heart,
    Inbox,
    Info,
    Inspect,
    Layers,
    LayoutDashboard,
    LayoutList,
    Loader,
    LoaderCircle,
    LocateFixed,
    Map,
    Maximize,
    MemoryStick,
    Menu,
    Mic,
    Minimize,
    Minus,
    Moon,
    MoreHorizontal,
    MoreVertical,
    MoveDiagonal2,
    Network,
    Palette,
    PanelBottom,
    PanelBottomOpen,
    PanelLeftClose,
    PanelLeftOpen,
    PanelRight,
    PanelRightClose,
    PanelRightOpen,
    Pause,
    Play,
    Plus,
    Redo,
    Redo2,
    Replace,
    RotateCw,
    Search,
    Settings,
    Sidebar,
    SignalHigh,
    SignalLow,
    SignalMedium,
    Sliders,
    Sparkles,
    Square,
    SquareTerminal,
    Star,
    StarOff,
    Sun,
    Table,
    TextSize,
    ThumbsDown,
    ThumbsUp,
    Trash,
    TriangleAlert,
    Undo,
    Undo2,
    User,
    UserRound,
    X,
    Zap,
}

impl KubaiLineIcon {
    #[cfg(test)]
    pub const ALL: &'static [Self] = &[
        Self::AppWindows,
        Self::ArrowDown,
        Self::ArrowLeft,
        Self::ArrowRight,
        Self::ArrowUp,
        Self::ArrowUpDown,
        Self::Asterisk,
        Self::Ban,
        Self::Battery,
        Self::BatteryCharging,
        Self::BatteryLow,
        Self::BatteryMedium,
        Self::Bell,
        Self::BookOpen,
        Self::Bot,
        Self::Building,
        Self::Calendar,
        Self::CaseSensitive,
        Self::ChartPie,
        Self::Check,
        Self::ChevronDown,
        Self::ChevronLeft,
        Self::ChevronRight,
        Self::ChevronUp,
        Self::ChevronsDownUp,
        Self::ChevronsUpDown,
        Self::CircleAlert,
        Self::CircleCheck,
        Self::CircleStop,
        Self::CircleX,
        Self::Clock,
        Self::Copy,
        Self::Cpu,
        Self::Delete,
        Self::ExternalLink,
        Self::Eye,
        Self::EyeOff,
        Self::File,
        Self::FileText,
        Self::Folder,
        Self::FolderOpen,
        Self::Frame,
        Self::GalleryVerticalEnd,
        Self::Gauge,
        Self::GitBranch,
        Self::Globe,
        Self::HardDrive,
        Self::Heart,
        Self::Inbox,
        Self::Info,
        Self::Inspect,
        Self::Layers,
        Self::LayoutDashboard,
        Self::LayoutList,
        Self::Loader,
        Self::LoaderCircle,
        Self::LocateFixed,
        Self::Map,
        Self::Maximize,
        Self::MemoryStick,
        Self::Menu,
        Self::Mic,
        Self::Minimize,
        Self::Minus,
        Self::Moon,
        Self::MoreHorizontal,
        Self::MoreVertical,
        Self::MoveDiagonal2,
        Self::Network,
        Self::Palette,
        Self::PanelBottom,
        Self::PanelBottomOpen,
        Self::PanelLeftClose,
        Self::PanelLeftOpen,
        Self::PanelRight,
        Self::PanelRightClose,
        Self::PanelRightOpen,
        Self::Pause,
        Self::Play,
        Self::Plus,
        Self::Redo,
        Self::Redo2,
        Self::Replace,
        Self::RotateCw,
        Self::Search,
        Self::Settings,
        Self::Sidebar,
        Self::SignalHigh,
        Self::SignalLow,
        Self::SignalMedium,
        Self::Sliders,
        Self::Sparkles,
        Self::Square,
        Self::SquareTerminal,
        Self::Star,
        Self::StarOff,
        Self::Sun,
        Self::Table,
        Self::TextSize,
        Self::ThumbsDown,
        Self::ThumbsUp,
        Self::Trash,
        Self::TriangleAlert,
        Self::Undo,
        Self::Undo2,
        Self::User,
        Self::UserRound,
        Self::X,
        Self::Zap,
    ];

    pub const fn def(self) -> &'static LineIconDef {
        match self {
            Self::AppWindows => &APP_WINDOWS,
            Self::ArrowDown => &ARROW_DOWN,
            Self::ArrowLeft => &ARROW_LEFT,
            Self::ArrowRight => &ARROW_RIGHT,
            Self::ArrowUp => &ARROW_UP,
            Self::ArrowUpDown => &ARROW_UP_DOWN,
            Self::Asterisk => &ASTERISK,
            Self::Ban => &BAN,
            Self::Battery => &BATTERY,
            Self::BatteryCharging => &BATTERY_CHARGING,
            Self::BatteryLow => &BATTERY_LOW,
            Self::BatteryMedium => &BATTERY_MEDIUM,
            Self::Bell => &BELL,
            Self::BookOpen => &BOOK_OPEN,
            Self::Bot => &BOT,
            Self::Building => &BUILDING,
            Self::Calendar => &CALENDAR,
            Self::CaseSensitive => &CASE_SENSITIVE,
            Self::ChartPie => &CHART_PIE,
            Self::Check => &CHECK,
            Self::ChevronDown => &CHEVRON_DOWN,
            Self::ChevronLeft => &CHEVRON_LEFT,
            Self::ChevronRight => &CHEVRON_RIGHT,
            Self::ChevronUp => &CHEVRON_UP,
            Self::ChevronsDownUp => &CHEVRONS_DOWN_UP,
            Self::ChevronsUpDown => &CHEVRONS_UP_DOWN,
            Self::CircleAlert => &CIRCLE_ALERT,
            Self::CircleCheck => &CIRCLE_CHECK,
            Self::CircleStop => &CIRCLE_STOP,
            Self::CircleX => &CIRCLE_X,
            Self::Clock => &CLOCK,
            Self::Copy => &COPY,
            Self::Cpu => &CPU,
            Self::Delete => &DELETE,
            Self::ExternalLink => &EXTERNAL_LINK,
            Self::Eye => &EYE,
            Self::EyeOff => &EYE_OFF,
            Self::File => &FILE,
            Self::FileText => &FILE_TEXT,
            Self::Folder => &FOLDER,
            Self::FolderOpen => &FOLDER_OPEN,
            Self::Frame => &FRAME,
            Self::GalleryVerticalEnd => &GALLERY_VERTICAL_END,
            Self::Gauge => &GAUGE,
            Self::GitBranch => &GIT_BRANCH,
            Self::Globe => &GLOBE,
            Self::HardDrive => &HARD_DRIVE,
            Self::Heart => &HEART,
            Self::Inbox => &INBOX,
            Self::Info => &INFO,
            Self::Inspect => &INSPECT,
            Self::Layers => &LAYERS,
            Self::LayoutDashboard => &LAYOUT_DASHBOARD,
            Self::LayoutList => &LAYOUT_LIST,
            Self::Loader => &LOADER,
            Self::LoaderCircle => &LOADER_CIRCLE,
            Self::LocateFixed => &LOCATE_FIXED,
            Self::Map => &MAP,
            Self::Maximize => &MAXIMIZE,
            Self::MemoryStick => &MEMORY_STICK,
            Self::Menu => &MENU,
            Self::Mic => &MIC,
            Self::Minimize => &MINIMIZE,
            Self::Minus => &MINUS,
            Self::Moon => &MOON,
            Self::MoreHorizontal => &MORE_HORIZONTAL,
            Self::MoreVertical => &MORE_VERTICAL,
            Self::MoveDiagonal2 => &MOVE_DIAGONAL_2,
            Self::Network => &NETWORK,
            Self::Palette => &PALETTE,
            Self::PanelBottom => &PANEL_BOTTOM,
            Self::PanelBottomOpen => &PANEL_BOTTOM_OPEN,
            Self::PanelLeftClose => &PANEL_LEFT_CLOSE,
            Self::PanelLeftOpen => &PANEL_LEFT_OPEN,
            Self::PanelRight => &PANEL_RIGHT,
            Self::PanelRightClose => &PANEL_RIGHT_CLOSE,
            Self::PanelRightOpen => &PANEL_RIGHT_OPEN,
            Self::Pause => &PAUSE,
            Self::Play => &PLAY,
            Self::Plus => &PLUS,
            Self::Redo => &REDO,
            Self::Redo2 => &REDO_2,
            Self::Replace => &REPLACE,
            Self::RotateCw => &ROTATE_CW,
            Self::Search => &SEARCH,
            Self::Settings => &SETTINGS,
            Self::Sidebar => &SIDEBAR,
            Self::SignalHigh => &SIGNAL_HIGH,
            Self::SignalLow => &SIGNAL_LOW,
            Self::SignalMedium => &SIGNAL_MEDIUM,
            Self::Sliders => &SLIDERS,
            Self::Sparkles => &SPARKLES,
            Self::Square => &SQUARE,
            Self::SquareTerminal => &SQUARE_TERMINAL,
            Self::Star => &STAR,
            Self::StarOff => &STAR_OFF,
            Self::Sun => &SUN,
            Self::Table => &TABLE,
            Self::TextSize => &TEXT_SIZE,
            Self::ThumbsDown => &THUMBS_DOWN,
            Self::ThumbsUp => &THUMBS_UP,
            Self::Trash => &TRASH,
            Self::TriangleAlert => &TRIANGLE_ALERT,
            Self::Undo => &UNDO,
            Self::Undo2 => &UNDO_2,
            Self::User => &USER,
            Self::UserRound => &USER_ROUND,
            Self::X => &X,
            Self::Zap => &ZAP,
        }
    }
}

/// All Verge and `gpui-component` UI icon asset paths served directly by Kubai Line.
pub const KUBAI_ASSET_PATHS: &[&str] = &[
    "icons/a-large-small.svg",
    "icons/arrow-down.svg",
    "icons/arrow-left.svg",
    "icons/arrow-right.svg",
    "icons/arrow-up.svg",
    "icons/arrow-up-down.svg",
    "icons/asterisk.svg",
    "icons/ban.svg",
    "icons/battery.svg",
    "icons/battery-charging.svg",
    "icons/battery-full.svg",
    "icons/battery-low.svg",
    "icons/battery-medium.svg",
    "icons/battery-warning.svg",
    "icons/bell.svg",
    "icons/book-open.svg",
    "icons/bot.svg",
    "icons/building-2.svg",
    "icons/calendar.svg",
    "icons/case-sensitive.svg",
    "icons/chart-pie.svg",
    "icons/check.svg",
    "icons/chevron-down.svg",
    "icons/chevron-left.svg",
    "icons/chevron-right.svg",
    "icons/chevron-up.svg",
    "icons/chevrons-down-up.svg",
    "icons/chevrons-up-down.svg",
    "icons/circle-alert.svg",
    "icons/circle-check.svg",
    "icons/circle-stop.svg",
    "icons/circle-user.svg",
    "icons/circle-x.svg",
    "icons/clock.svg",
    "icons/close.svg",
    "icons/copy.svg",
    "icons/cpu.svg",
    "icons/dash.svg",
    "icons/delete.svg",
    "icons/ellipsis.svg",
    "icons/ellipsis-vertical.svg",
    "icons/external-link.svg",
    "icons/eye.svg",
    "icons/eye-off.svg",
    "icons/file.svg",
    "icons/file-text.svg",
    "icons/folder.svg",
    "icons/folder-closed.svg",
    "icons/folder-open.svg",
    "icons/frame.svg",
    "icons/gallery-vertical-end.svg",
    "icons/gauge.svg",
    "icons/github.svg",
    "icons/globe.svg",
    "icons/hard-drive.svg",
    "icons/heart.svg",
    "icons/heart-off.svg",
    "icons/inbox.svg",
    "icons/info.svg",
    "icons/inspector.svg",
    "icons/layers.svg",
    "icons/layout-dashboard.svg",
    "icons/layout-list.svg",
    "icons/loader.svg",
    "icons/loader-circle.svg",
    "icons/locate-fixed.svg",
    "icons/map.svg",
    "icons/maximize.svg",
    "icons/memory-stick.svg",
    "icons/menu.svg",
    "icons/mic.svg",
    "icons/minimize.svg",
    "icons/minus.svg",
    "icons/moon.svg",
    "icons/network.svg",
    "icons/palette.svg",
    "icons/panel-bottom.svg",
    "icons/panel-bottom-open.svg",
    "icons/panel-left.svg",
    "icons/panel-left-close.svg",
    "icons/panel-left-open.svg",
    "icons/panel-right.svg",
    "icons/panel-right-close.svg",
    "icons/panel-right-open.svg",
    "icons/pause.svg",
    "icons/play.svg",
    "icons/plus.svg",
    "icons/redo.svg",
    "icons/redo-2.svg",
    "icons/refresh-cw.svg",
    "icons/replace.svg",
    "icons/resize-corner.svg",
    "icons/rotate-cw.svg",
    "icons/search.svg",
    "icons/settings.svg",
    "icons/settings-2.svg",
    "icons/signal-high.svg",
    "icons/signal-low.svg",
    "icons/signal-medium.svg",
    "icons/sort-ascending.svg",
    "icons/sort-descending.svg",
    "icons/sparkles.svg",
    "icons/square.svg",
    "icons/square-terminal.svg",
    "icons/star.svg",
    "icons/star-fill.svg",
    "icons/star-off.svg",
    "icons/sun.svg",
    "icons/table-2.svg",
    "icons/thumbs-down.svg",
    "icons/thumbs-up.svg",
    "icons/trash.svg",
    "icons/triangle-alert.svg",
    "icons/undo.svg",
    "icons/undo-2.svg",
    "icons/user.svg",
    "icons/whole-word.svg",
    "icons/window-close.svg",
    "icons/window-maximize.svg",
    "icons/window-minimize.svg",
    "icons/window-restore.svg",
    "icons/zap.svg",
];

/// Resolves an `icons/<name>.svg` asset path to its Kubai Line icon definition and variant.
pub fn resolve_asset_path(path: &str) -> Option<(KubaiLineIcon, KubaiLineVariant)> {
    match path {
        "icons/a-large-small.svg" => Some((KubaiLineIcon::TextSize, KubaiLineVariant::Outline)),
        "icons/arrow-down.svg" => Some((KubaiLineIcon::ArrowDown, KubaiLineVariant::Outline)),
        "icons/arrow-left.svg" => Some((KubaiLineIcon::ArrowLeft, KubaiLineVariant::Outline)),
        "icons/arrow-right.svg" => Some((KubaiLineIcon::ArrowRight, KubaiLineVariant::Outline)),
        "icons/arrow-up.svg" => Some((KubaiLineIcon::ArrowUp, KubaiLineVariant::Outline)),
        "icons/arrow-up-down.svg" => Some((KubaiLineIcon::ArrowUpDown, KubaiLineVariant::Outline)),
        "icons/asterisk.svg" => Some((KubaiLineIcon::Asterisk, KubaiLineVariant::Outline)),
        "icons/ban.svg" => Some((KubaiLineIcon::Ban, KubaiLineVariant::Outline)),
        "icons/battery.svg" => Some((KubaiLineIcon::Battery, KubaiLineVariant::Outline)),
        "icons/battery-charging.svg" => {
            Some((KubaiLineIcon::BatteryCharging, KubaiLineVariant::Outline))
        }
        "icons/battery-full.svg" => Some((KubaiLineIcon::Battery, KubaiLineVariant::Outline)),
        "icons/battery-low.svg" => Some((KubaiLineIcon::BatteryLow, KubaiLineVariant::Outline)),
        "icons/battery-medium.svg" => {
            Some((KubaiLineIcon::BatteryMedium, KubaiLineVariant::Outline))
        }
        "icons/battery-warning.svg" => Some((KubaiLineIcon::BatteryLow, KubaiLineVariant::Outline)),
        "icons/bell.svg" => Some((KubaiLineIcon::Bell, KubaiLineVariant::Outline)),
        "icons/book-open.svg" => Some((KubaiLineIcon::BookOpen, KubaiLineVariant::Outline)),
        "icons/bot.svg" => Some((KubaiLineIcon::Bot, KubaiLineVariant::Outline)),
        "icons/building-2.svg" => Some((KubaiLineIcon::Building, KubaiLineVariant::Outline)),
        "icons/calendar.svg" => Some((KubaiLineIcon::Calendar, KubaiLineVariant::Outline)),
        "icons/case-sensitive.svg" => {
            Some((KubaiLineIcon::CaseSensitive, KubaiLineVariant::Outline))
        }
        "icons/chart-pie.svg" => Some((KubaiLineIcon::ChartPie, KubaiLineVariant::Outline)),
        "icons/check.svg" => Some((KubaiLineIcon::Check, KubaiLineVariant::Outline)),
        "icons/chevron-down.svg" => Some((KubaiLineIcon::ChevronDown, KubaiLineVariant::Outline)),
        "icons/chevron-left.svg" => Some((KubaiLineIcon::ChevronLeft, KubaiLineVariant::Outline)),
        "icons/chevron-right.svg" => Some((KubaiLineIcon::ChevronRight, KubaiLineVariant::Outline)),
        "icons/chevron-up.svg" => Some((KubaiLineIcon::ChevronUp, KubaiLineVariant::Outline)),
        "icons/chevrons-down-up.svg" => {
            Some((KubaiLineIcon::ChevronsDownUp, KubaiLineVariant::Outline))
        }
        "icons/chevrons-up-down.svg" => {
            Some((KubaiLineIcon::ChevronsUpDown, KubaiLineVariant::Outline))
        }
        "icons/circle-alert.svg" => Some((KubaiLineIcon::CircleAlert, KubaiLineVariant::Outline)),
        "icons/circle-check.svg" => Some((KubaiLineIcon::CircleCheck, KubaiLineVariant::Outline)),
        "icons/circle-stop.svg" => Some((KubaiLineIcon::CircleStop, KubaiLineVariant::Outline)),
        "icons/circle-user.svg" => Some((KubaiLineIcon::UserRound, KubaiLineVariant::Outline)),
        "icons/circle-x.svg" => Some((KubaiLineIcon::CircleX, KubaiLineVariant::Outline)),
        "icons/clock.svg" => Some((KubaiLineIcon::Clock, KubaiLineVariant::Outline)),
        "icons/close.svg" => Some((KubaiLineIcon::X, KubaiLineVariant::Outline)),
        "icons/copy.svg" => Some((KubaiLineIcon::Copy, KubaiLineVariant::Outline)),
        "icons/cpu.svg" => Some((KubaiLineIcon::Cpu, KubaiLineVariant::Outline)),
        "icons/dash.svg" => Some((KubaiLineIcon::Minus, KubaiLineVariant::Outline)),
        "icons/delete.svg" => Some((KubaiLineIcon::Delete, KubaiLineVariant::Outline)),
        "icons/ellipsis.svg" => Some((KubaiLineIcon::MoreHorizontal, KubaiLineVariant::Outline)),
        "icons/ellipsis-vertical.svg" => {
            Some((KubaiLineIcon::MoreVertical, KubaiLineVariant::Outline))
        }
        "icons/external-link.svg" => Some((KubaiLineIcon::ExternalLink, KubaiLineVariant::Outline)),
        "icons/eye.svg" => Some((KubaiLineIcon::Eye, KubaiLineVariant::Outline)),
        "icons/eye-off.svg" => Some((KubaiLineIcon::EyeOff, KubaiLineVariant::Outline)),
        "icons/file.svg" => Some((KubaiLineIcon::File, KubaiLineVariant::Outline)),
        "icons/file-text.svg" => Some((KubaiLineIcon::FileText, KubaiLineVariant::Outline)),
        "icons/folder.svg" => Some((KubaiLineIcon::Folder, KubaiLineVariant::Outline)),
        "icons/folder-closed.svg" => Some((KubaiLineIcon::Folder, KubaiLineVariant::Outline)),
        "icons/folder-open.svg" => Some((KubaiLineIcon::FolderOpen, KubaiLineVariant::Outline)),
        "icons/frame.svg" => Some((KubaiLineIcon::Frame, KubaiLineVariant::Outline)),
        "icons/gallery-vertical-end.svg" => {
            Some((KubaiLineIcon::GalleryVerticalEnd, KubaiLineVariant::Outline))
        }
        "icons/gauge.svg" => Some((KubaiLineIcon::Gauge, KubaiLineVariant::Outline)),
        "icons/github.svg" => Some((KubaiLineIcon::GitBranch, KubaiLineVariant::Outline)),
        "icons/globe.svg" => Some((KubaiLineIcon::Globe, KubaiLineVariant::Outline)),
        "icons/hard-drive.svg" => Some((KubaiLineIcon::HardDrive, KubaiLineVariant::Outline)),
        "icons/heart.svg" => Some((KubaiLineIcon::Heart, KubaiLineVariant::Outline)),
        "icons/heart-off.svg" => Some((KubaiLineIcon::Heart, KubaiLineVariant::Outline)),
        "icons/inbox.svg" => Some((KubaiLineIcon::Inbox, KubaiLineVariant::Outline)),
        "icons/info.svg" => Some((KubaiLineIcon::Info, KubaiLineVariant::Outline)),
        "icons/inspector.svg" => Some((KubaiLineIcon::Inspect, KubaiLineVariant::Outline)),
        "icons/layers.svg" => Some((KubaiLineIcon::Layers, KubaiLineVariant::Outline)),
        "icons/layout-dashboard.svg" => {
            Some((KubaiLineIcon::LayoutDashboard, KubaiLineVariant::Outline))
        }
        "icons/layout-list.svg" => Some((KubaiLineIcon::LayoutList, KubaiLineVariant::Outline)),
        "icons/loader.svg" => Some((KubaiLineIcon::Loader, KubaiLineVariant::Outline)),
        "icons/loader-circle.svg" => Some((KubaiLineIcon::LoaderCircle, KubaiLineVariant::Outline)),
        "icons/locate-fixed.svg" => Some((KubaiLineIcon::LocateFixed, KubaiLineVariant::Outline)),
        "icons/map.svg" => Some((KubaiLineIcon::Map, KubaiLineVariant::Outline)),
        "icons/maximize.svg" => Some((KubaiLineIcon::Maximize, KubaiLineVariant::Outline)),
        "icons/memory-stick.svg" => Some((KubaiLineIcon::MemoryStick, KubaiLineVariant::Outline)),
        "icons/menu.svg" => Some((KubaiLineIcon::Menu, KubaiLineVariant::Outline)),
        "icons/mic.svg" => Some((KubaiLineIcon::Mic, KubaiLineVariant::Outline)),
        "icons/minimize.svg" => Some((KubaiLineIcon::Minimize, KubaiLineVariant::Outline)),
        "icons/minus.svg" => Some((KubaiLineIcon::Minus, KubaiLineVariant::Outline)),
        "icons/moon.svg" => Some((KubaiLineIcon::Moon, KubaiLineVariant::Outline)),
        "icons/network.svg" => Some((KubaiLineIcon::Network, KubaiLineVariant::Outline)),
        "icons/palette.svg" => Some((KubaiLineIcon::Palette, KubaiLineVariant::Outline)),
        "icons/panel-bottom.svg" => Some((KubaiLineIcon::PanelBottom, KubaiLineVariant::Outline)),
        "icons/panel-bottom-open.svg" => {
            Some((KubaiLineIcon::PanelBottomOpen, KubaiLineVariant::Outline))
        }
        "icons/panel-left.svg" => Some((KubaiLineIcon::Sidebar, KubaiLineVariant::Outline)),
        "icons/panel-left-close.svg" => {
            Some((KubaiLineIcon::PanelLeftClose, KubaiLineVariant::Outline))
        }
        "icons/panel-left-open.svg" => {
            Some((KubaiLineIcon::PanelLeftOpen, KubaiLineVariant::Outline))
        }
        "icons/panel-right.svg" => Some((KubaiLineIcon::PanelRight, KubaiLineVariant::Outline)),
        "icons/panel-right-close.svg" => {
            Some((KubaiLineIcon::PanelRightClose, KubaiLineVariant::Outline))
        }
        "icons/panel-right-open.svg" => {
            Some((KubaiLineIcon::PanelRightOpen, KubaiLineVariant::Outline))
        }
        "icons/pause.svg" => Some((KubaiLineIcon::Pause, KubaiLineVariant::Outline)),
        "icons/play.svg" => Some((KubaiLineIcon::Play, KubaiLineVariant::Outline)),
        "icons/plus.svg" => Some((KubaiLineIcon::Plus, KubaiLineVariant::Outline)),
        "icons/redo.svg" => Some((KubaiLineIcon::Redo, KubaiLineVariant::Outline)),
        "icons/redo-2.svg" => Some((KubaiLineIcon::Redo2, KubaiLineVariant::Outline)),
        "icons/refresh-cw.svg" => Some((KubaiLineIcon::RotateCw, KubaiLineVariant::Outline)),
        "icons/replace.svg" => Some((KubaiLineIcon::Replace, KubaiLineVariant::Outline)),
        "icons/resize-corner.svg" => {
            Some((KubaiLineIcon::MoveDiagonal2, KubaiLineVariant::Outline))
        }
        "icons/rotate-cw.svg" => Some((KubaiLineIcon::RotateCw, KubaiLineVariant::Outline)),
        "icons/search.svg" => Some((KubaiLineIcon::Search, KubaiLineVariant::Outline)),
        "icons/settings.svg" => Some((KubaiLineIcon::Settings, KubaiLineVariant::Outline)),
        "icons/settings-2.svg" => Some((KubaiLineIcon::Sliders, KubaiLineVariant::Outline)),
        "icons/signal-high.svg" => Some((KubaiLineIcon::SignalHigh, KubaiLineVariant::Outline)),
        "icons/signal-low.svg" => Some((KubaiLineIcon::SignalLow, KubaiLineVariant::Outline)),
        "icons/signal-medium.svg" => Some((KubaiLineIcon::SignalMedium, KubaiLineVariant::Outline)),
        "icons/sort-ascending.svg" => Some((KubaiLineIcon::ChevronUp, KubaiLineVariant::Outline)),
        "icons/sort-descending.svg" => {
            Some((KubaiLineIcon::ChevronDown, KubaiLineVariant::Outline))
        }
        "icons/sparkles.svg" => Some((KubaiLineIcon::Sparkles, KubaiLineVariant::Outline)),
        "icons/square.svg" => Some((KubaiLineIcon::Square, KubaiLineVariant::Outline)),
        "icons/square-terminal.svg" => {
            Some((KubaiLineIcon::SquareTerminal, KubaiLineVariant::Outline))
        }
        "icons/star.svg" => Some((KubaiLineIcon::Star, KubaiLineVariant::Outline)),
        "icons/star-fill.svg" => Some((KubaiLineIcon::Star, KubaiLineVariant::Fill)),
        "icons/star-off.svg" => Some((KubaiLineIcon::StarOff, KubaiLineVariant::Outline)),
        "icons/sun.svg" => Some((KubaiLineIcon::Sun, KubaiLineVariant::Outline)),
        "icons/table-2.svg" => Some((KubaiLineIcon::Table, KubaiLineVariant::Outline)),
        "icons/thumbs-down.svg" => Some((KubaiLineIcon::ThumbsDown, KubaiLineVariant::Outline)),
        "icons/thumbs-up.svg" => Some((KubaiLineIcon::ThumbsUp, KubaiLineVariant::Outline)),
        "icons/trash.svg" => Some((KubaiLineIcon::Trash, KubaiLineVariant::Outline)),
        "icons/triangle-alert.svg" => {
            Some((KubaiLineIcon::TriangleAlert, KubaiLineVariant::Outline))
        }
        "icons/undo.svg" => Some((KubaiLineIcon::Undo, KubaiLineVariant::Outline)),
        "icons/undo-2.svg" => Some((KubaiLineIcon::Undo2, KubaiLineVariant::Outline)),
        "icons/user.svg" => Some((KubaiLineIcon::User, KubaiLineVariant::Outline)),
        "icons/whole-word.svg" => Some((KubaiLineIcon::TextSize, KubaiLineVariant::Outline)),
        "icons/window-close.svg" => Some((KubaiLineIcon::X, KubaiLineVariant::Outline)),
        "icons/window-maximize.svg" => Some((KubaiLineIcon::Square, KubaiLineVariant::Outline)),
        "icons/window-minimize.svg" => Some((KubaiLineIcon::Minus, KubaiLineVariant::Outline)),
        "icons/window-restore.svg" => Some((KubaiLineIcon::AppWindows, KubaiLineVariant::Outline)),
        "icons/zap.svg" => Some((KubaiLineIcon::Zap, KubaiLineVariant::Outline)),
        _ => None,
    }
}

const APP_WINDOWS: LineIconDef = LineIconDef {
    name: "app-windows",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["front", "bar"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_x: &[-0.9],
                translate_y: &[0.9],
                ..KeysSpec::DEFAULT
            }),
        },
        FxSpec {
            target: FxTarget::Groups(&[&["back"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_x: &[0.9],
                translate_y: &[-0.9],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M7 6.05C7 4.378 7 3.318 7.659 2.659C8.318 2 9.378 2 11.05 2L17.95 2C19.622 2 20.682 2 21.341 2.659C22 3.318 22 4.378 22 6.05L22 8.95C22 10.622 22 11.682 21.341 12.341C20.682 13 19.622 13 17.95 13L11.05 13C9.378 13 8.318 13 7.659 12.341C7 11.682 7 10.622 7 8.95Z",
                key: "back",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M2 15.05C2 13.378 2 12.318 2.659 11.659C3.318 11 4.378 11 6.05 11L12.95 11C14.622 11 15.682 11 16.341 11.659C17 12.318 17 13.378 17 15.05L17 17.95C17 19.622 17 20.682 16.341 21.341C15.682 22 14.622 22 12.95 22L6.05 22C4.378 22 3.318 22 2.659 21.341C2 20.682 2 19.622 2 17.95Z",
                key: "front",
                part: Some("#1"),
                tint: true,
                occ: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M3 15L16 15",
                key: "bar",
                part: Some("#2"),
                lit: true,
                host: Some("front"),
                clips: &[LineClip {
                    key: "front",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M7 6.05C7 4.378 7 3.318 7.659 2.659C8.318 2 9.378 2 11.05 2L17.95 2C19.622 2 20.682 2 21.341 2.659C22 3.318 22 4.378 22 6.05L22 8.95C22 10.622 22 11.682 21.341 12.341C20.682 13 19.622 13 17.95 13L11.05 13C9.378 13 8.318 13 7.659 12.341C7 11.682 7 10.622 7 8.95Z",
                key: "back",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M2 15.05C2 13.378 2 12.318 2.659 11.659C3.318 11 4.378 11 6.05 11L12.95 11C14.622 11 15.682 11 16.341 11.659C17 12.318 17 13.378 17 15.05L17 17.95C17 19.622 17 20.682 16.341 21.341C15.682 22 14.622 22 12.95 22L6.05 22C4.378 22 3.318 22 2.659 21.341C2 20.682 2 19.622 2 17.95Z",
                key: "front",
                part: Some("#1"),
                occ: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M4 15L15 15",
                key: "bar",
                part: Some("#2"),
                host: Some("front"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const SPARKLES: LineIconDef = LineIconDef {
    name: "sparkles",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["big"]]),
            origin: Some([10.9, 13.1]),
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                scale: &[0.82, 1.05],
                ..KeysSpec::DEFAULT
            }),
        },
        FxSpec {
            target: FxTarget::Groups(&[&["small"]]),
            origin: Some([19.7, 4.3]),
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                duration_ms: Some(380.0),
                scale: &[1.3, 0.6],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M9.344 7.244C9.986 5.021 10.223 4.2 10.9 4.2C11.577 4.2 11.814 5.021 12.456 7.244L13.282 10.103C13.339 10.3 13.379 10.439 13.47 10.53C13.561 10.621 13.7 10.661 13.897 10.718L16.756 11.544C18.979 12.186 19.8 12.423 19.8 13.1C19.8 13.777 18.979 14.014 16.756 14.656L13.897 15.482C13.7 15.539 13.561 15.579 13.47 15.67C13.379 15.761 13.339 15.9 13.282 16.097L12.456 18.956C11.814 21.179 11.577 22 10.9 22C10.223 22 9.986 21.179 9.344 18.956L8.518 16.097C8.461 15.9 8.421 15.761 8.33 15.67C8.239 15.579 8.1 15.539 7.903 15.482L5.044 14.656C2.821 14.014 2 13.777 2 13.1C2 12.423 2.821 12.186 5.044 11.544L7.903 10.718C8.1 10.661 8.239 10.621 8.33 10.53C8.421 10.439 8.461 10.3 8.518 10.103Z",
                key: "big",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M19.098 2.104C19.347 1.307 19.442 1 19.7 1C19.958 1 20.053 1.307 20.302 2.104L20.624 3.139C20.647 3.214 20.663 3.267 20.698 3.302C20.733 3.337 20.786 3.353 20.861 3.376L21.896 3.698C22.693 3.947 23 4.042 23 4.3C23 4.558 22.693 4.653 21.896 4.902L20.861 5.224C20.786 5.247 20.733 5.263 20.698 5.298C20.663 5.333 20.647 5.386 20.624 5.461L20.302 6.496C20.053 7.293 19.958 7.6 19.7 7.6C19.442 7.6 19.347 7.293 19.098 6.496L18.776 5.461C18.753 5.386 18.737 5.333 18.702 5.298C18.667 5.263 18.614 5.247 18.539 5.224L17.504 4.902C16.707 4.653 16.4 4.558 16.4 4.3C16.4 4.042 16.707 3.947 17.504 3.698L18.539 3.376C18.614 3.353 18.667 3.337 18.702 3.302C18.737 3.267 18.753 3.214 18.776 3.139Z",
                key: "small",
                part: Some("#1"),
                lit: true,
                ..LineLayer::SOLID
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M9.344 7.244C9.986 5.021 10.223 4.2 10.9 4.2C11.577 4.2 11.814 5.021 12.456 7.244L13.282 10.103C13.339 10.3 13.379 10.439 13.47 10.53C13.561 10.621 13.7 10.661 13.897 10.718L16.756 11.544C18.979 12.186 19.8 12.423 19.8 13.1C19.8 13.777 18.979 14.014 16.756 14.656L13.897 15.482C13.7 15.539 13.561 15.579 13.47 15.67C13.379 15.761 13.339 15.9 13.282 16.097L12.456 18.956C11.814 21.179 11.577 22 10.9 22C10.223 22 9.986 21.179 9.344 18.956L8.518 16.097C8.461 15.9 8.421 15.761 8.33 15.67C8.239 15.579 8.1 15.539 7.903 15.482L5.044 14.656C2.821 14.014 2 13.777 2 13.1C2 12.423 2.821 12.186 5.044 11.544L7.903 10.718C8.1 10.661 8.239 10.621 8.33 10.53C8.421 10.439 8.461 10.3 8.518 10.103Z",
                key: "big",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M19.098 2.104C19.347 1.307 19.442 1 19.7 1C19.958 1 20.053 1.307 20.302 2.104L20.624 3.139C20.647 3.214 20.663 3.267 20.698 3.302C20.733 3.337 20.786 3.353 20.861 3.376L21.896 3.698C22.693 3.947 23 4.042 23 4.3C23 4.558 22.693 4.653 21.896 4.902L20.861 5.224C20.786 5.247 20.733 5.263 20.698 5.298C20.663 5.333 20.647 5.386 20.624 5.461L20.302 6.496C20.053 7.293 19.958 7.6 19.7 7.6C19.442 7.6 19.347 7.293 19.098 6.496L18.776 5.461C18.753 5.386 18.737 5.333 18.702 5.298C18.667 5.263 18.614 5.247 18.539 5.224L17.504 4.902C16.707 4.653 16.4 4.558 16.4 4.3C16.4 4.042 16.707 3.947 17.504 3.698L18.539 3.376C18.614 3.353 18.667 3.337 18.702 3.302C18.737 3.267 18.753 3.214 18.776 3.139Z",
                key: "small",
                part: Some("#1"),
                ..LineLayer::SOLID
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const ARROW_DOWN: LineIconDef = LineIconDef {
    name: "arrow-down",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            translate_x: &[0.0, 0.0],
            translate_y: &[1.2, -0.3],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[LineLayer {
            path_data: "M12 2.3L12 20.3M17.5 14.8L12 20.3L6.5 14.8",
            key: "arrow",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        fill: &[LineLayer {
            path_data: "M12 2.3L12 20.3M17.5 14.8L12 20.3L6.5 14.8",
            key: "arrow",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const ARROW_LEFT: LineIconDef = LineIconDef {
    name: "arrow-left",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            translate_x: &[-1.2, 0.3],
            translate_y: &[0.0, 0.0],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[LineLayer {
            path_data: "M21.7 12L3.7 12M9.2 17.5L3.7 12L9.2 6.5",
            key: "arrow",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        fill: &[LineLayer {
            path_data: "M21.7 12L3.7 12M9.2 17.5L3.7 12L9.2 6.5",
            key: "arrow",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const ARROW_RIGHT: LineIconDef = LineIconDef {
    name: "arrow-right",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            translate_x: &[1.2, -0.3],
            translate_y: &[0.0, 0.0],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[LineLayer {
            path_data: "M2.3 12L20.3 12M14.8 6.5L20.3 12L14.8 17.5",
            key: "arrow",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        fill: &[LineLayer {
            path_data: "M2.3 12L20.3 12M14.8 6.5L20.3 12L14.8 17.5",
            key: "arrow",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const ARROW_UP: LineIconDef = LineIconDef {
    name: "arrow-up",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            translate_x: &[0.0, 0.0],
            translate_y: &[-1.2, 0.3],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[LineLayer {
            path_data: "M12 21.7L12 3.7M6.5 9.2L12 3.7L17.5 9.2",
            key: "arrow",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        fill: &[LineLayer {
            path_data: "M12 21.7L12 3.7M6.5 9.2L12 3.7L17.5 9.2",
            key: "arrow",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const ARROW_UP_DOWN: LineIconDef = LineIconDef {
    name: "arrow-up-down",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["a1"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_y: &[-1.2, 0.3],
                ..KeysSpec::DEFAULT
            }),
        },
        FxSpec {
            target: FxTarget::Groups(&[&["a2"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_y: &[1.2, -0.3],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M7 21L7 3M2.5 7.5L7 3L11.5 7.5",
                key: "a1",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M17 3L17 21M21.5 16.5L17 21L12.5 16.5",
                key: "a2",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M7 21L7 3M2.5 7.5L7 3L11.5 7.5",
                key: "a1",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M17 3L17 21M21.5 16.5L17 21L12.5 16.5",
                key: "a2",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const ASTERISK: LineIconDef = LineIconDef {
    name: "asterisk",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Rotate {
            deg: 60.0,
            dip: 0.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[LineLayer {
            path_data: "M12 3L12 21M4.206 7.5L19.794 16.5M19.794 7.5L4.206 16.5",
            key: "star",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        fill: &[LineLayer {
            path_data: "M12 3L12 21M4.206 7.5L19.794 16.5M19.794 7.5L4.206 16.5",
            key: "star",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const BAN: LineIconDef = LineIconDef {
    name: "ban",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["bar"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Draw { stagger_ms: 150.0 },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 12A10 10 0 1 1 22 12A10 10 0 1 1 2 12Z",
                key: "ring",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M4.929 4.929L19.071 19.071",
                key: "bar",
                part: Some("#1"),
                host: Some("ring"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 12A10 10 0 1 1 22 12A10 10 0 1 1 2 12Z",
                key: "ring",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M6.379 6.379L17.621 17.621",
                key: "bar",
                part: Some("#1"),
                host: Some("ring"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const BATTERY: LineIconDef = LineIconDef {
    name: "battery",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["c0"], &["c1"], &["c2"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Variable {
            iterative: false,
            step_ms: 220.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 10.95C2 8.907 2 7.611 2.805 6.805C3.611 6 4.907 6 6.95 6L15.05 6C17.093 6 18.389 6 19.195 6.805C20 7.611 20 8.907 20 10.95L20 13.05C20 15.093 20 16.389 19.195 17.195C18.389 18 17.093 18 15.05 18L6.95 18C4.907 18 3.611 18 2.805 17.195C2 16.389 2 15.093 2 13.05Z",
                key: "body",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M20 10L21 10C21.679 10 22.268 10 22.634 10.366C23 10.732 23 11.321 23 12L23 12C23 12.679 23 13.268 22.634 13.634C22.268 14 21.679 14 21 14L20 14Z",
                key: "nub",
                part: Some("#1"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M6 10C6 9.951 6 9.527 6.264 9.264C6.527 9 6.951 9 7 9L7 9C7.049 9 7.473 9 7.736 9.264C8 9.527 8 9.951 8 10L8 14C8 14.049 8 14.473 7.736 14.736C7.473 15 7.049 15 7 15L7 15C6.951 15 6.527 15 6.264 14.736C6 14.473 6 14.049 6 14Z",
                key: "c0",
                part: Some("#2"),
                lit: true,
                host: Some("body"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M10 10C10 9.951 10 9.527 10.264 9.264C10.527 9 10.951 9 11 9L11 9C11.049 9 11.473 9 11.736 9.264C12 9.527 12 9.951 12 10L12 14C12 14.049 12 14.473 11.736 14.736C11.473 15 11.049 15 11 15L11 15C10.951 15 10.527 15 10.264 14.736C10 14.473 10 14.049 10 14Z",
                key: "c1",
                part: Some("#3"),
                lit: true,
                host: Some("body"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M14 10C14 9.951 14 9.527 14.264 9.264C14.527 9 14.951 9 15 9L15 9C15.049 9 15.473 9 15.736 9.264C16 9.527 16 9.951 16 10L16 14C16 14.049 16 14.473 15.736 14.736C15.473 15 15.049 15 15 15L15 15C14.951 15 14.527 15 14.264 14.736C14 14.473 14 14.049 14 14Z",
                key: "c2",
                part: Some("#4"),
                lit: true,
                host: Some("body"),
                ..LineLayer::SOLID
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 10.95C2 8.907 2 7.611 2.805 6.805C3.611 6 4.907 6 6.95 6L15.05 6C17.093 6 18.389 6 19.195 6.805C20 7.611 20 8.907 20 10.95L20 13.05C20 15.093 20 16.389 19.195 17.195C18.389 18 17.093 18 15.05 18L6.95 18C4.907 18 3.611 18 2.805 17.195C2 16.389 2 15.093 2 13.05Z",
                key: "body",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M20 10L21 10C21.679 10 22.268 10 22.634 10.366C23 10.732 23 11.321 23 12L23 12C23 12.679 23 13.268 22.634 13.634C22.268 14 21.679 14 21 14L20 14Z",
                key: "nub",
                part: Some("#1"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M6 10C6 9.951 6 9.527 6.264 9.264C6.527 9 6.951 9 7 9L7 9C7.049 9 7.473 9 7.736 9.264C8 9.527 8 9.951 8 10L8 14C8 14.049 8 14.473 7.736 14.736C7.473 15 7.049 15 7 15L7 15C6.951 15 6.527 15 6.264 14.736C6 14.473 6 14.049 6 14Z",
                key: "c0",
                part: Some("#2"),
                host: Some("body"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M10 10C10 9.951 10 9.527 10.264 9.264C10.527 9 10.951 9 11 9L11 9C11.049 9 11.473 9 11.736 9.264C12 9.527 12 9.951 12 10L12 14C12 14.049 12 14.473 11.736 14.736C11.473 15 11.049 15 11 15L11 15C10.951 15 10.527 15 10.264 14.736C10 14.473 10 14.049 10 14Z",
                key: "c1",
                part: Some("#3"),
                host: Some("body"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M14 10C14 9.951 14 9.527 14.264 9.264C14.527 9 14.951 9 15 9L15 9C15.049 9 15.473 9 15.736 9.264C16 9.527 16 9.951 16 10L16 14C16 14.049 16 14.473 15.736 14.736C15.473 15 15.049 15 15 15L15 15C14.951 15 14.527 15 14.264 14.736C14 14.473 14 14.049 14 14Z",
                key: "c2",
                part: Some("#4"),
                host: Some("body"),
                ..LineLayer::SOLID
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const BATTERY_CHARGING: LineIconDef = LineIconDef {
    name: "battery-charging",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["bolt"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Variable {
            iterative: true,
            step_ms: 260.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 10.95C2 8.907 2 7.611 2.805 6.805C3.611 6 4.907 6 6.95 6L15.05 6C17.093 6 18.389 6 19.195 6.805C20 7.611 20 8.907 20 10.95L20 13.05C20 15.093 20 16.389 19.195 17.195C18.389 18 17.093 18 15.05 18L6.95 18C4.907 18 3.611 18 2.805 17.195C2 16.389 2 15.093 2 13.05Z",
                key: "body",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M20 10L21 10C21.679 10 22.268 10 22.634 10.366C23 10.732 23 11.321 23 12L23 12C23 12.679 23 13.268 22.634 13.634C22.268 14 21.679 14 21 14L20 14Z",
                key: "nub",
                part: Some("#1"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M11.643 10.346C12.306 7.314 12.499 6.435 11.891 6.175C11.283 5.915 10.779 6.66 9.043 9.233L8.016 10.754C7.39 11.681 7.073 12.151 7.299 12.575C7.524 13 8.091 13 9.209 13L10.5 13L10.357 13.654C9.694 16.686 9.501 17.565 10.109 17.825C10.717 18.085 11.221 17.34 12.957 14.767L13.984 13.246C14.61 12.319 14.927 11.849 14.701 11.425C14.476 11 13.909 11 12.791 11L11.5 11Z",
                key: "bolt",
                part: Some("#2"),
                lit: true,
                occ: true,
                ..LineLayer::SOLID
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 10.95C2 8.907 2 7.611 2.805 6.805C3.611 6 4.907 6 6.95 6L15.05 6C17.093 6 18.389 6 19.195 6.805C20 7.611 20 8.907 20 10.95L20 13.05C20 15.093 20 16.389 19.195 17.195C18.389 18 17.093 18 15.05 18L6.95 18C4.907 18 3.611 18 2.805 17.195C2 16.389 2 15.093 2 13.05Z",
                key: "body",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M20 10L21 10C21.679 10 22.268 10 22.634 10.366C23 10.732 23 11.321 23 12L23 12C23 12.679 23 13.268 22.634 13.634C22.268 14 21.679 14 21 14L20 14Z",
                key: "nub",
                part: Some("#1"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M12.75 5L7.5 12.778L10.611 12.778L9.25 19L14.5 11.222L11.389 11.222Z",
                key: "bolt",
                part: Some("#2"),
                occ: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M7.551 4A2 2 0 0 1 9.208 7.119M14.449 20A2 2 0 0 1 12.792 16.881",
                key: "fillets",
                part: Some("#3"),
                host: Some("body"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const BATTERY_LOW: LineIconDef = LineIconDef {
    name: "battery-low",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["c0"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Variable {
            iterative: true,
            step_ms: 220.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 10.95C2 8.907 2 7.611 2.805 6.805C3.611 6 4.907 6 6.95 6L15.05 6C17.093 6 18.389 6 19.195 6.805C20 7.611 20 8.907 20 10.95L20 13.05C20 15.093 20 16.389 19.195 17.195C18.389 18 17.093 18 15.05 18L6.95 18C4.907 18 3.611 18 2.805 17.195C2 16.389 2 15.093 2 13.05Z",
                key: "body",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M20 10L21 10C21.679 10 22.268 10 22.634 10.366C23 10.732 23 11.321 23 12L23 12C23 12.679 23 13.268 22.634 13.634C22.268 14 21.679 14 21 14L20 14Z",
                key: "nub",
                part: Some("#1"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M6 10C6 9.951 6 9.527 6.264 9.264C6.527 9 6.951 9 7 9L7 9C7.049 9 7.473 9 7.736 9.264C8 9.527 8 9.951 8 10L8 14C8 14.049 8 14.473 7.736 14.736C7.473 15 7.049 15 7 15L7 15C6.951 15 6.527 15 6.264 14.736C6 14.473 6 14.049 6 14Z",
                key: "c0",
                part: Some("#2"),
                lit: true,
                host: Some("body"),
                ..LineLayer::SOLID
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 10.95C2 8.907 2 7.611 2.805 6.805C3.611 6 4.907 6 6.95 6L15.05 6C17.093 6 18.389 6 19.195 6.805C20 7.611 20 8.907 20 10.95L20 13.05C20 15.093 20 16.389 19.195 17.195C18.389 18 17.093 18 15.05 18L6.95 18C4.907 18 3.611 18 2.805 17.195C2 16.389 2 15.093 2 13.05Z",
                key: "body",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M20 10L21 10C21.679 10 22.268 10 22.634 10.366C23 10.732 23 11.321 23 12L23 12C23 12.679 23 13.268 22.634 13.634C22.268 14 21.679 14 21 14L20 14Z",
                key: "nub",
                part: Some("#1"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M6 10C6 9.951 6 9.527 6.264 9.264C6.527 9 6.951 9 7 9L7 9C7.049 9 7.473 9 7.736 9.264C8 9.527 8 9.951 8 10L8 14C8 14.049 8 14.473 7.736 14.736C7.473 15 7.049 15 7 15L7 15C6.951 15 6.527 15 6.264 14.736C6 14.473 6 14.049 6 14Z",
                key: "c0",
                part: Some("#2"),
                host: Some("body"),
                ..LineLayer::SOLID
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const BATTERY_MEDIUM: LineIconDef = LineIconDef {
    name: "battery-medium",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["c0"], &["c1"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Variable {
            iterative: false,
            step_ms: 220.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 10.95C2 8.907 2 7.611 2.805 6.805C3.611 6 4.907 6 6.95 6L15.05 6C17.093 6 18.389 6 19.195 6.805C20 7.611 20 8.907 20 10.95L20 13.05C20 15.093 20 16.389 19.195 17.195C18.389 18 17.093 18 15.05 18L6.95 18C4.907 18 3.611 18 2.805 17.195C2 16.389 2 15.093 2 13.05Z",
                key: "body",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M20 10L21 10C21.679 10 22.268 10 22.634 10.366C23 10.732 23 11.321 23 12L23 12C23 12.679 23 13.268 22.634 13.634C22.268 14 21.679 14 21 14L20 14Z",
                key: "nub",
                part: Some("#1"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M6 10C6 9.951 6 9.527 6.264 9.264C6.527 9 6.951 9 7 9L7 9C7.049 9 7.473 9 7.736 9.264C8 9.527 8 9.951 8 10L8 14C8 14.049 8 14.473 7.736 14.736C7.473 15 7.049 15 7 15L7 15C6.951 15 6.527 15 6.264 14.736C6 14.473 6 14.049 6 14Z",
                key: "c0",
                part: Some("#2"),
                lit: true,
                host: Some("body"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M10 10C10 9.951 10 9.527 10.264 9.264C10.527 9 10.951 9 11 9L11 9C11.049 9 11.473 9 11.736 9.264C12 9.527 12 9.951 12 10L12 14C12 14.049 12 14.473 11.736 14.736C11.473 15 11.049 15 11 15L11 15C10.951 15 10.527 15 10.264 14.736C10 14.473 10 14.049 10 14Z",
                key: "c1",
                part: Some("#3"),
                lit: true,
                host: Some("body"),
                ..LineLayer::SOLID
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 10.95C2 8.907 2 7.611 2.805 6.805C3.611 6 4.907 6 6.95 6L15.05 6C17.093 6 18.389 6 19.195 6.805C20 7.611 20 8.907 20 10.95L20 13.05C20 15.093 20 16.389 19.195 17.195C18.389 18 17.093 18 15.05 18L6.95 18C4.907 18 3.611 18 2.805 17.195C2 16.389 2 15.093 2 13.05Z",
                key: "body",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M20 10L21 10C21.679 10 22.268 10 22.634 10.366C23 10.732 23 11.321 23 12L23 12C23 12.679 23 13.268 22.634 13.634C22.268 14 21.679 14 21 14L20 14Z",
                key: "nub",
                part: Some("#1"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M6 10C6 9.951 6 9.527 6.264 9.264C6.527 9 6.951 9 7 9L7 9C7.049 9 7.473 9 7.736 9.264C8 9.527 8 9.951 8 10L8 14C8 14.049 8 14.473 7.736 14.736C7.473 15 7.049 15 7 15L7 15C6.951 15 6.527 15 6.264 14.736C6 14.473 6 14.049 6 14Z",
                key: "c0",
                part: Some("#2"),
                host: Some("body"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M10 10C10 9.951 10 9.527 10.264 9.264C10.527 9 10.951 9 11 9L11 9C11.049 9 11.473 9 11.736 9.264C12 9.527 12 9.951 12 10L12 14C12 14.049 12 14.473 11.736 14.736C11.473 15 11.049 15 11 15L11 15C10.951 15 10.527 15 10.264 14.736C10 14.473 10 14.049 10 14Z",
                key: "c1",
                part: Some("#3"),
                host: Some("body"),
                ..LineLayer::SOLID
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const BELL: LineIconDef = LineIconDef {
    name: "bell",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["body", "rim"]]),
            origin: Some([12.0, 2.0]),
            origin_from_badge: false,
            kind: FxKind::Wiggle {
                deg: 8.0,
                hz: 3.0,
                delay_ms: 0.0,
            },
        },
        FxSpec {
            target: FxTarget::Groups(&[&["clapper"]]),
            origin: Some([12.0, 2.0]),
            origin_from_badge: false,
            kind: FxKind::Wiggle {
                deg: 11.0,
                hz: 3.0,
                delay_ms: 50.0,
            },
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M5 10C5 6.134 8.134 3 12 3L12 3C15.866 3 19 6.134 19 10L19 16L5 16Z",
                key: "body",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M3 16L21 16",
                key: "rim",
                part: Some("#1"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M10 19.6C10 19.529 10 19.293 10.146 19.146C10.293 19 10.528 19 10.6 19L13.4 19C13.472 19 13.707 19 13.854 19.146C14 19.293 14 19.529 14 19.6L14 20C14 21.105 13.105 22 12 22L12 22C10.895 22 10 21.105 10 20Z",
                key: "clapper",
                part: Some("#2"),
                lit: true,
                ..LineLayer::SOLID
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M5 10C5 6.134 8.134 3 12 3L12 3C15.866 3 19 6.134 19 10L19 16L5 16Z",
                key: "body",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M3 16L21 16",
                key: "rim",
                part: Some("#1"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M10 19.6C10 19.529 10 19.293 10.146 19.146C10.293 19 10.528 19 10.6 19L13.4 19C13.472 19 13.707 19 13.854 19.146C14 19.293 14 19.529 14 19.6L14 20C14 21.105 13.105 22 12 22L12 22C10.895 22 10 21.105 10 20Z",
                key: "clapper",
                part: Some("#2"),
                ..LineLayer::SOLID
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const BOOK_OPEN: LineIconDef = LineIconDef {
    name: "book-open",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["leaf1"], &["leaf2"]]),
        origin: Some([12.0, 12.0]),
        origin_from_badge: false,
        kind: FxKind::Leaf {
            duration_ms: 560.0,
            stagger_ms: 220.0,
            axis_y: false,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M12 8A3 3 0 0 1 15 5H20.25A1.75 1.75 0 0 1 22 6.75V16.25A1.75 1.75 0 0 1 20.25 18H15A3 3 0 0 0 12 21A3 3 0 0 0 9 18H3.75A1.75 1.75 0 0 1 2 16.25V6.75A1.75 1.75 0 0 1 3.75 5H9A3 3 0 0 1 12 8Z",
                key: "book",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M12 8L12 21",
                key: "spine",
                part: Some("#1"),
                lit: true,
                host: Some("book"),
                clips: &[LineClip {
                    key: "book",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M12 8A3 3 0 0 1 15 5H20.25A1.75 1.75 0 0 1 22 6.75V16.25A1.75 1.75 0 0 1 20.25 18H15A3 3 0 0 0 12 21Z",
                key: "leaf1",
                part: Some("#2"),
                tint: true,
                ghost: true,
                cut_path: Some(
                    "M12 8A3 3 0 0 1 15 5H20.25A1.75 1.75 0 0 1 22 6.75V16.25A1.75 1.75 0 0 1 20.25 18H15A3 3 0 0 0 12 21Z",
                ),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M12 8A3 3 0 0 1 15 5H20.25A1.75 1.75 0 0 1 22 6.75V16.25A1.75 1.75 0 0 1 20.25 18H15A3 3 0 0 0 12 21Z",
                key: "leaf2",
                part: Some("#3"),
                tint: true,
                ghost: true,
                cut_path: Some(
                    "M12 8A3 3 0 0 1 15 5H20.25A1.75 1.75 0 0 1 22 6.75V16.25A1.75 1.75 0 0 1 20.25 18H15A3 3 0 0 0 12 21Z",
                ),
                ..LineLayer::SHELL
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M12 8A3 3 0 0 1 15 5H20.25A1.75 1.75 0 0 1 22 6.75V16.25A1.75 1.75 0 0 1 20.25 18H15A3 3 0 0 0 12 21A3 3 0 0 0 9 18H3.75A1.75 1.75 0 0 1 2 16.25V6.75A1.75 1.75 0 0 1 3.75 5H9A3 3 0 0 1 12 8Z",
                key: "book",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M12 10L12 17",
                key: "spine",
                part: Some("#1"),
                host: Some("book"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M12 8A3 3 0 0 1 15 5H20.25A1.75 1.75 0 0 1 22 6.75V16.25A1.75 1.75 0 0 1 20.25 18H15A3 3 0 0 0 12 21Z",
                key: "leaf1",
                part: Some("#2"),
                ghost: true,
                occ: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M12 8A3 3 0 0 1 15 5H20.25A1.75 1.75 0 0 1 22 6.75V16.25A1.75 1.75 0 0 1 20.25 18H15A3 3 0 0 0 12 21Z",
                key: "leaf2",
                part: Some("#3"),
                ghost: true,
                occ: true,
                ..LineLayer::SHELL
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const BOT: LineIconDef = LineIconDef {
    name: "bot",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["eyes"]]),
        origin: Some([12.0, 14.0]),
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            duration_ms: Some(420.0),
            scale_y: &[0.1, 1.0, 0.1],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M12 3.5L12 7",
                key: "antenna",
                part: Some("head"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M10.4 3A1.6 1.6 0 1 1 13.6 3A1.6 1.6 0 1 1 10.4 3Z",
                key: "tip",
                part: Some("head"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M2 14L3 14M21 14L22 14",
                key: "ears",
                part: Some("head"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M4 14C4 11.7 4 10.05 5.025 9.025C6.05 8 7.7 8 10 8L14 8C16.3 8 17.95 8 18.975 9.025C20 10.05 20 11.7 20 14L20 14C20 16.3 20 17.95 18.975 18.975C17.95 20 16.3 20 14 20L10 20C7.7 20 6.05 20 5.025 18.975C4 17.95 4 16.3 4 14Z",
                key: "head",
                part: Some("head"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M9 12.5L9 15.5M15 12.5L15 15.5",
                key: "eyes",
                part: Some("#4"),
                lit: true,
                host: Some("head"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M12 3.5L12 7",
                key: "antenna",
                part: Some("head"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M10.4 3A1.6 1.6 0 1 1 13.6 3A1.6 1.6 0 1 1 10.4 3Z",
                key: "tip",
                part: Some("head"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M2 14L3 14M21 14L22 14",
                key: "ears",
                part: Some("head"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M4 14C4 11.7 4 10.05 5.025 9.025C6.05 8 7.7 8 10 8L14 8C16.3 8 17.95 8 18.975 9.025C20 10.05 20 11.7 20 14L20 14C20 16.3 20 17.95 18.975 18.975C17.95 20 16.3 20 14 20L10 20C7.7 20 6.05 20 5.025 18.975C4 17.95 4 16.3 4 14Z",
                key: "head",
                part: Some("head"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M9 12.5L9 15.5M15 12.5L15 15.5",
                key: "eyes",
                part: Some("#4"),
                host: Some("head"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const BUILDING: LineIconDef = LineIconDef {
    name: "building",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["w0"], &["w1"], &["w2"], &["w3"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Variable {
            iterative: false,
            step_ms: 140.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M5 21V5.5A2.5 2.5 0 0 1 7.5 3H16.5A2.5 2.5 0 0 1 19 5.5V21",
                key: "body",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M3 21L21 21",
                key: "ground",
                part: Some("#1"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M10 21V19A2 2 0 0 1 14 19V21",
                key: "door",
                part: Some("#2"),
                lit: true,
                host: Some("body"),
                clips: &[LineClip {
                    key: "ground",
                    kind: ClipKind::Side,
                    area: Some("M-37 21L61 21L61 -19L-37 -19Z"),
                }],
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M8.38 7.5A1.1199999999999999 1.1199999999999999 0 1 1 10.62 7.5A1.1199999999999999 1.1199999999999999 0 1 1 8.38 7.5Z",
                key: "w0",
                part: Some("#3"),
                lit: true,
                host: Some("body"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M13.38 7.5A1.1199999999999999 1.1199999999999999 0 1 1 15.62 7.5A1.1199999999999999 1.1199999999999999 0 1 1 13.38 7.5Z",
                key: "w1",
                part: Some("#4"),
                lit: true,
                host: Some("body"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M8.38 11.5A1.1199999999999999 1.1199999999999999 0 1 1 10.62 11.5A1.1199999999999999 1.1199999999999999 0 1 1 8.38 11.5Z",
                key: "w2",
                part: Some("#5"),
                lit: true,
                host: Some("body"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M13.38 11.5A1.1199999999999999 1.1199999999999999 0 1 1 15.62 11.5A1.1199999999999999 1.1199999999999999 0 1 1 13.38 11.5Z",
                key: "w3",
                part: Some("#6"),
                lit: true,
                host: Some("body"),
                ..LineLayer::SOLID
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M5 7.5C5 5.643 5 4.464 5.732 3.732C6.464 3 7.643 3 9.5 3L14.5 3C16.357 3 17.536 3 18.268 3.732C19 4.464 19 5.643 19 7.5L19 21L5 21Z",
                key: "body",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M3 21L21 21",
                key: "ground",
                part: Some("#1"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M9 22V19A3 3 0 0 1 15 19V22Z",
                key: "door",
                part: Some("#2"),
                host: Some("body"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M8.38 7.5A1.1199999999999999 1.1199999999999999 0 1 1 10.62 7.5A1.1199999999999999 1.1199999999999999 0 1 1 8.38 7.5Z",
                key: "w0",
                part: Some("#3"),
                host: Some("body"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M13.38 7.5A1.1199999999999999 1.1199999999999999 0 1 1 15.62 7.5A1.1199999999999999 1.1199999999999999 0 1 1 13.38 7.5Z",
                key: "w1",
                part: Some("#4"),
                host: Some("body"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M8.38 11.5A1.1199999999999999 1.1199999999999999 0 1 1 10.62 11.5A1.1199999999999999 1.1199999999999999 0 1 1 8.38 11.5Z",
                key: "w2",
                part: Some("#5"),
                host: Some("body"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M13.38 11.5A1.1199999999999999 1.1199999999999999 0 1 1 15.62 11.5A1.1199999999999999 1.1199999999999999 0 1 1 13.38 11.5Z",
                key: "w3",
                part: Some("#6"),
                host: Some("body"),
                ..LineLayer::SOLID
            },
        ],
        extra_areas: &[LineArea {
            key: "body",
            path_data: "M5 7.5C5 5.643 5 4.464 5.732 3.732C6.464 3 7.643 3 9.5 3L14.5 3C16.357 3 17.536 3 18.268 3.732C19 4.464 19 5.643 19 7.5L19 21L5 21Z",
            transform: None,
        }],
        accent_areas: &[],
    }],
};

const CALENDAR: LineIconDef = LineIconDef {
    name: "calendar",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["d0"], &["d1"], &["d2"], &["d3"], &["d4"], &["d5"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Variable {
            iterative: false,
            step_ms: 110.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M3 10.2C3 7.228 3 5.343 4.172 4.172C5.343 3 7.228 3 10.2 3L13.8 3C16.772 3 18.657 3 19.828 4.172C21 5.343 21 7.228 21 10.2L21 13.8C21 16.772 21 18.657 19.828 19.828C18.657 21 16.772 21 13.8 21L10.2 21C7.228 21 5.343 21 4.172 19.828C3 18.657 3 16.772 3 13.8Z",
                key: "box",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M4 8L20 8",
                key: "band",
                part: Some("#1"),
                lit: true,
                clips: &[LineClip {
                    key: "box",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M6.38 12.293A1.1199999999999999 1.1199999999999999 0 1 1 8.62 12.293A1.1199999999999999 1.1199999999999999 0 1 1 6.38 12.293Z",
                key: "d0",
                part: Some("#2"),
                lit: true,
                host: Some("box"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M10.88 12.293A1.1199999999999999 1.1199999999999999 0 1 1 13.12 12.293A1.1199999999999999 1.1199999999999999 0 1 1 10.88 12.293Z",
                key: "d1",
                part: Some("#3"),
                lit: true,
                host: Some("box"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M15.38 12.293A1.1199999999999999 1.1199999999999999 0 1 1 17.62 12.293A1.1199999999999999 1.1199999999999999 0 1 1 15.38 12.293Z",
                key: "d2",
                part: Some("#4"),
                lit: true,
                host: Some("box"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M6.38 16.707A1.1199999999999999 1.1199999999999999 0 1 1 8.62 16.707A1.1199999999999999 1.1199999999999999 0 1 1 6.38 16.707Z",
                key: "d3",
                part: Some("#5"),
                lit: true,
                host: Some("box"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M10.88 16.707A1.1199999999999999 1.1199999999999999 0 1 1 13.12 16.707A1.1199999999999999 1.1199999999999999 0 1 1 10.88 16.707Z",
                key: "d4",
                part: Some("#6"),
                lit: true,
                host: Some("box"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M15.38 16.707A1.1199999999999999 1.1199999999999999 0 1 1 17.62 16.707A1.1199999999999999 1.1199999999999999 0 1 1 15.38 16.707Z",
                key: "d5",
                part: Some("#7"),
                lit: true,
                host: Some("box"),
                ..LineLayer::SOLID
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M3 10.2C3 7.228 3 5.343 4.172 4.172C5.343 3 7.228 3 10.2 3L13.8 3C16.772 3 18.657 3 19.828 4.172C21 5.343 21 7.228 21 10.2L21 13.8C21 16.772 21 18.657 19.828 19.828C18.657 21 16.772 21 13.8 21L10.2 21C7.228 21 5.343 21 4.172 19.828C3 18.657 3 16.772 3 13.8Z",
                key: "box",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M6.38 12.293A1.1199999999999999 1.1199999999999999 0 1 1 8.62 12.293A1.1199999999999999 1.1199999999999999 0 1 1 6.38 12.293Z",
                key: "d0",
                part: Some("#1"),
                host: Some("box"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M10.88 12.293A1.1199999999999999 1.1199999999999999 0 1 1 13.12 12.293A1.1199999999999999 1.1199999999999999 0 1 1 10.88 12.293Z",
                key: "d1",
                part: Some("#2"),
                host: Some("box"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M15.38 12.293A1.1199999999999999 1.1199999999999999 0 1 1 17.62 12.293A1.1199999999999999 1.1199999999999999 0 1 1 15.38 12.293Z",
                key: "d2",
                part: Some("#3"),
                host: Some("box"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M6.38 16.707A1.1199999999999999 1.1199999999999999 0 1 1 8.62 16.707A1.1199999999999999 1.1199999999999999 0 1 1 6.38 16.707Z",
                key: "d3",
                part: Some("#4"),
                host: Some("box"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M10.88 16.707A1.1199999999999999 1.1199999999999999 0 1 1 13.12 16.707A1.1199999999999999 1.1199999999999999 0 1 1 10.88 16.707Z",
                key: "d4",
                part: Some("#5"),
                host: Some("box"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M15.38 16.707A1.1199999999999999 1.1199999999999999 0 1 1 17.62 16.707A1.1199999999999999 1.1199999999999999 0 1 1 15.38 16.707Z",
                key: "d5",
                part: Some("#6"),
                host: Some("box"),
                ..LineLayer::SOLID
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const CASE_SENSITIVE: LineIconDef = LineIconDef {
    name: "case-sensitive",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["a"]]),
        origin: Some([18.0, 20.0]),
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            duration_ms: Some(300.0),
            scale: &[1.2],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2.75 19.25L6.875 3L11 19.25M5.542 14L8.208 14",
                key: "A",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M14 15.5A3.5 3.5 0 1 1 21 15.5A3.5 3.5 0 1 1 14 15.5ZM21 12L21 19",
                key: "a",
                part: Some("#1"),
                lit: true,
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2.75 19.25L6.875 3L11 19.25M5.542 14L8.208 14",
                key: "A",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M14 15.5A3.5 3.5 0 1 1 21 15.5A3.5 3.5 0 1 1 14 15.5ZM21 12L21 19",
                key: "a",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const CHART_PIE: LineIconDef = LineIconDef {
    name: "chart-pie",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["slice"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            duration_ms: Some(300.0),
            translate_x: &[0.9],
            translate_y: &[-0.9],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M10 14L20.485 14A1 1 0 0 1 21.428 15.333A10 10 0 1 1 8.667 2.572A1 1 0 0 1 10 3.515Z",
                key: "pie",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M14 9.25L14 3.515A1 1 0 0 1 15.333 2.572A10 10 0 0 1 21.428 8.667A1 1 0 0 1 20.485 10L14.75 10A0.75 0.75 0 0 1 14 9.25Z",
                key: "slice",
                part: Some("#1"),
                lit: true,
                tint: true,
                ..LineLayer::SHELL
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M10 14L20.485 14A1 1 0 0 1 21.428 15.333A10 10 0 1 1 8.667 2.572A1 1 0 0 1 10 3.515Z",
                key: "pie",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M14 9.25L14 3.515A1 1 0 0 1 15.333 2.572A10 10 0 0 1 21.428 8.667A1 1 0 0 1 20.485 10L14.75 10A0.75 0.75 0 0 1 14 9.25Z",
                key: "slice",
                part: Some("#1"),
                ..LineLayer::SHELL
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const CHECK: LineIconDef = LineIconDef {
    name: "check",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["check"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Draw { stagger_ms: 150.0 },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[LineLayer {
            path_data: "M2.991 11.784L9.316 18.11L20.991 5.29",
            key: "check",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        fill: &[LineLayer {
            path_data: "M2.991 11.784L9.316 18.11L20.991 5.29",
            key: "check",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const CHEVRON_DOWN: LineIconDef = LineIconDef {
    name: "chevron-down",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            translate_x: &[0.0, 0.0],
            translate_y: &[1.6, -0.3],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[LineLayer {
            path_data: "M4 8L12 16L20 8",
            key: "chev",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        fill: &[LineLayer {
            path_data: "M4 8L12 16L20 8",
            key: "chev",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const CHEVRON_LEFT: LineIconDef = LineIconDef {
    name: "chevron-left",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            translate_x: &[-1.6, 0.3],
            translate_y: &[0.0, 0.0],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[LineLayer {
            path_data: "M16 4L8 12L16 20",
            key: "chev",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        fill: &[LineLayer {
            path_data: "M16 4L8 12L16 20",
            key: "chev",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const CHEVRON_RIGHT: LineIconDef = LineIconDef {
    name: "chevron-right",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            translate_x: &[1.6, -0.3],
            translate_y: &[0.0, 0.0],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[LineLayer {
            path_data: "M8 20L16 12L8 4",
            key: "chev",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        fill: &[LineLayer {
            path_data: "M8 20L16 12L8 4",
            key: "chev",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const CHEVRON_UP: LineIconDef = LineIconDef {
    name: "chevron-up",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            translate_x: &[0.0, 0.0],
            translate_y: &[-1.6, 0.3],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[LineLayer {
            path_data: "M20 16L12 8L4 16",
            key: "chev",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        fill: &[LineLayer {
            path_data: "M20 16L12 8L4 16",
            key: "chev",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const CHEVRONS_DOWN_UP: LineIconDef = LineIconDef {
    name: "chevrons-down-up",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["c1"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_y: &[1.2, 0.0],
                ..KeysSpec::DEFAULT
            }),
        },
        FxSpec {
            target: FxTarget::Groups(&[&["c2"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_y: &[-1.2, 0.0],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M6 3L12 9L18 3",
                key: "c1",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M18 21L12 15L6 21",
                key: "c2",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M6 3L12 9L18 3",
                key: "c1",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M18 21L12 15L6 21",
                key: "c2",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const CHEVRONS_UP_DOWN: LineIconDef = LineIconDef {
    name: "chevrons-up-down",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["c1"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_y: &[-1.2, 0.0],
                ..KeysSpec::DEFAULT
            }),
        },
        FxSpec {
            target: FxTarget::Groups(&[&["c2"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_y: &[1.2, 0.0],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M18 9L12 3L6 9",
                key: "c1",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M6 15L12 21L18 15",
                key: "c2",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M18 9L12 3L6 9",
                key: "c1",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M6 15L12 21L18 15",
                key: "c2",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const CIRCLE_ALERT: LineIconDef = LineIconDef {
    name: "circle-alert",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["stem", "dot"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Shake {
            amp_x: 0.8,
            duration_ms: 520.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 12A10 10 0 1 1 22 12A10 10 0 1 1 2 12Z",
                key: "ring",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M12 6.25L12 12.75",
                key: "stem",
                part: Some("#1"),
                lit: true,
                host: Some("ring"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M10.4 17A1.6 1.6 0 1 1 13.6 17A1.6 1.6 0 1 1 10.4 17Z",
                key: "dot",
                part: Some("#2"),
                lit: true,
                host: Some("ring"),
                ..LineLayer::SOLID
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 12A10 10 0 1 1 22 12A10 10 0 1 1 2 12Z",
                key: "ring",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M12 6.075L12 12.575",
                key: "stem",
                part: Some("#1"),
                host: Some("ring"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M10.4 17.175A1.6 1.6 0 1 1 13.6 17.175A1.6 1.6 0 1 1 10.4 17.175Z",
                key: "dot",
                part: Some("#2"),
                host: Some("ring"),
                ..LineLayer::SOLID
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const CIRCLE_CHECK: LineIconDef = LineIconDef {
    name: "circle-check",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["check"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Draw { stagger_ms: 150.0 },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 12A10 10 0 1 1 22 12A10 10 0 1 1 2 12Z",
                key: "ring",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M7.2 12.4L10.57 15.77L16.79 8.94",
                key: "check",
                part: Some("#1"),
                lit: true,
                host: Some("ring"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 12A10 10 0 1 1 22 12A10 10 0 1 1 2 12Z",
                key: "ring",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M7.2 12.4L10.57 15.77L16.79 8.94",
                key: "check",
                part: Some("#1"),
                host: Some("ring"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const CIRCLE_STOP: LineIconDef = LineIconDef {
    name: "circle-stop",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["sq"]]),
        origin: Some([12.0, 12.0]),
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            duration_ms: Some(240.0),
            scale: &[0.84],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 12A10 10 0 1 1 22 12A10 10 0 1 1 2 12Z",
                key: "encl",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M5 8.15C5 6.85 5 6.025 5.513 5.513C6.025 5 6.85 5 8.15 5L15.85 5C17.15 5 17.975 5 18.487 5.513C19 6.025 19 6.85 19 8.15L19 15.85C19 17.15 19 17.975 18.487 18.487C17.975 19 17.15 19 15.85 19L8.15 19C6.85 19 6.025 19 5.513 18.487C5 17.975 5 17.15 5 15.85Z",
                key: "sq",
                part: Some("#1"),
                lit: true,
                tint: true,
                host: Some("encl"),
                transform: Some("translate(12 12) scale(0.5) translate(-12 -12)"),
                stroke_scale: Some(0.5),
                ..LineLayer::SHELL
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 12A10 10 0 1 1 22 12A10 10 0 1 1 2 12Z",
                key: "encl",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M5 8.15C5 6.85 5 6.025 5.513 5.513C6.025 5 6.85 5 8.15 5L15.85 5C17.15 5 17.975 5 18.487 5.513C19 6.025 19 6.85 19 8.15L19 15.85C19 17.15 19 17.975 18.487 18.487C17.975 19 17.15 19 15.85 19L8.15 19C6.85 19 6.025 19 5.513 18.487C5 17.975 5 17.15 5 15.85Z",
                key: "sq",
                part: Some("#1"),
                host: Some("encl"),
                transform: Some("translate(12 12) scale(0.5) translate(-12 -12)"),
                stroke_scale: Some(0.5),
                ..LineLayer::SHELL
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const CIRCLE_X: LineIconDef = LineIconDef {
    name: "circle-x",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["x"]]),
        origin: Some([12.0, 12.0]),
        origin_from_badge: false,
        kind: FxKind::Rotate {
            deg: 90.0,
            dip: 0.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 12A10 10 0 1 1 22 12A10 10 0 1 1 2 12Z",
                key: "ring",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M8 8L16 16M16 8L8 16",
                key: "x",
                part: Some("#1"),
                lit: true,
                host: Some("ring"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 12A10 10 0 1 1 22 12A10 10 0 1 1 2 12Z",
                key: "ring",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M8 8L16 16M16 8L8 16",
                key: "x",
                part: Some("#1"),
                host: Some("ring"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const CLOCK: LineIconDef = LineIconDef {
    name: "clock",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["min"]]),
        origin: Some([12.0, 12.0]),
        origin_from_badge: false,
        kind: FxKind::Rotate {
            deg: 360.0,
            dip: 0.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 12A10 10 0 1 1 22 12A10 10 0 1 1 2 12Z",
                key: "face",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M12 12L12 6.25",
                key: "min",
                part: Some("#1"),
                lit: true,
                host: Some("face"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M12 12L16.3 14.5",
                key: "hour",
                part: Some("#2"),
                lit: true,
                host: Some("face"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 12A10 10 0 1 1 22 12A10 10 0 1 1 2 12Z",
                key: "face",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M12 12L12 6.25",
                key: "min",
                part: Some("#1"),
                host: Some("face"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M12 12L16.3 14.5",
                key: "hour",
                part: Some("#2"),
                host: Some("face"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const COPY: LineIconDef = LineIconDef {
    name: "copy",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["front"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_x: &[1.0],
                translate_y: &[1.0],
                ..KeysSpec::DEFAULT
            }),
        },
        FxSpec {
            target: FxTarget::Groups(&[&["back"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_x: &[-0.9],
                translate_y: &[-0.9],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M3 7.5C3 5.643 3 4.464 3.732 3.732C4.464 3 5.643 3 7.5 3L10.5 3C12.357 3 13.536 3 14.268 3.732C15 4.464 15 5.643 15 7.5L15 10.5C15 12.357 15 13.536 14.268 14.268C13.536 15 12.357 15 10.5 15L7.5 15C5.643 15 4.464 15 3.732 14.268C3 13.536 3 12.357 3 10.5Z",
                key: "back",
                part: Some("#0"),
                lit: true,
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M9 13.5C9 11.643 9 10.464 9.732 9.732C10.464 9 11.643 9 13.5 9L16.5 9C18.357 9 19.536 9 20.268 9.732C21 10.464 21 11.643 21 13.5L21 16.5C21 18.357 21 19.536 20.268 20.268C19.536 21 18.357 21 16.5 21L13.5 21C11.643 21 10.464 21 9.732 20.268C9 19.536 9 18.357 9 16.5Z",
                key: "front",
                part: Some("#1"),
                tint: true,
                occ: true,
                ..LineLayer::SHELL
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M3 7.5C3 5.643 3 4.464 3.732 3.732C4.464 3 5.643 3 7.5 3L10.5 3C12.357 3 13.536 3 14.268 3.732C15 4.464 15 5.643 15 7.5L15 10.5C15 12.357 15 13.536 14.268 14.268C13.536 15 12.357 15 10.5 15L7.5 15C5.643 15 4.464 15 3.732 14.268C3 13.536 3 12.357 3 10.5Z",
                key: "back",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M9 13.5C9 11.643 9 10.464 9.732 9.732C10.464 9 11.643 9 13.5 9L16.5 9C18.357 9 19.536 9 20.268 9.732C21 10.464 21 11.643 21 13.5L21 16.5C21 18.357 21 19.536 20.268 20.268C19.536 21 18.357 21 16.5 21L13.5 21C11.643 21 10.464 21 9.732 20.268C9 19.536 9 18.357 9 16.5Z",
                key: "front",
                part: Some("#1"),
                occ: true,
                ..LineLayer::SHELL
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const CPU: LineIconDef = LineIconDef {
    name: "cpu",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["core"]]),
        origin: Some([12.0, 12.0]),
        origin_from_badge: false,
        kind: FxKind::Beat { amp: 0.16 },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M9 3L9 6M9 21L9 18M3 9L6 9M21 9L18 9M15 3L15 6M15 21L15 18M3 15L6 15M21 15L18 15",
                key: "pins",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M6 10.5C6 8.643 6 7.464 6.732 6.732C7.464 6 8.643 6 10.5 6L13.5 6C15.357 6 16.536 6 17.268 6.732C18 7.464 18 8.643 18 10.5L18 13.5C18 15.357 18 16.536 17.268 17.268C16.536 18 15.357 18 13.5 18L10.5 18C8.643 18 7.464 18 6.732 17.268C6 16.536 6 15.357 6 13.5Z",
                key: "chip",
                part: Some("#1"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M10 10.9C10 10.528 10 10.293 10.146 10.146C10.293 10 10.528 10 10.9 10L13.1 10C13.472 10 13.707 10 13.854 10.146C14 10.293 14 10.528 14 10.9L14 13.1C14 13.472 14 13.707 13.854 13.854C13.707 14 13.472 14 13.1 14L10.9 14C10.528 14 10.293 14 10.146 13.854C10 13.707 10 13.472 10 13.1Z",
                key: "core",
                part: Some("#2"),
                lit: true,
                host: Some("chip"),
                ..LineLayer::SHELL
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M9 3L9 6M9 21L9 18M3 9L6 9M21 9L18 9M15 3L15 6M15 21L15 18M3 15L6 15M21 15L18 15",
                key: "pins",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M6 10.5C6 8.643 6 7.464 6.732 6.732C7.464 6 8.643 6 10.5 6L13.5 6C15.357 6 16.536 6 17.268 6.732C18 7.464 18 8.643 18 10.5L18 13.5C18 15.357 18 16.536 17.268 17.268C16.536 18 15.357 18 13.5 18L10.5 18C8.643 18 7.464 18 6.732 17.268C6 16.536 6 15.357 6 13.5Z",
                key: "chip",
                part: Some("#1"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M10 10.9C10 10.528 10 10.293 10.146 10.146C10.293 10 10.528 10 10.9 10L13.1 10C13.472 10 13.707 10 13.854 10.146C14 10.293 14 10.528 14 10.9L14 13.1C14 13.472 14 13.707 13.854 13.854C13.707 14 13.472 14 13.1 14L10.9 14C10.528 14 10.293 14 10.146 13.854C10 13.707 10 13.472 10 13.1Z",
                key: "core",
                part: Some("#2"),
                host: Some("chip"),
                ..LineLayer::SHELL
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const DELETE: LineIconDef = LineIconDef {
    name: "delete",
    effects: &[
        FxSpec {
            target: FxTarget::All,
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                duration_ms: Some(220.0),
                translate_x: &[-0.8, 0.2],
                ..KeysSpec::DEFAULT
            }),
        },
        FxSpec {
            target: FxTarget::Groups(&[&["x"]]),
            origin: Some([14.75, 12.0]),
            origin_from_badge: false,
            kind: FxKind::Rotate {
                deg: 90.0,
                dip: 0.0,
            },
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2.913 13.461C2.359 12.858 2 12.467 2 12C2 11.533 2.359 11.142 2.913 10.539L7.465 5.582C7.686 5.342 7.845 5.169 8.037 5.084C8.229 5 8.464 5 8.791 5L16.6 5C18.829 5 20.243 5 21.121 5.879C22 6.757 22 8.171 22 10.4L22 13.6C22 15.829 22 17.243 21.121 18.121C20.243 19 18.829 19 16.6 19L8.791 19C8.464 19 8.229 19 8.037 18.916C7.845 18.831 7.686 18.658 7.465 18.418Z",
                key: "key",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M11.75 9L17.75 15M17.75 9L11.75 15",
                key: "x",
                part: Some("#1"),
                lit: true,
                host: Some("key"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2.913 13.461C2.359 12.858 2 12.467 2 12C2 11.533 2.359 11.142 2.913 10.539L7.465 5.582C7.686 5.342 7.845 5.169 8.037 5.084C8.229 5 8.464 5 8.791 5L16.6 5C18.829 5 20.243 5 21.121 5.879C22 6.757 22 8.171 22 10.4L22 13.6C22 15.829 22 17.243 21.121 18.121C20.243 19 18.829 19 16.6 19L8.791 19C8.464 19 8.229 19 8.037 18.916C7.845 18.831 7.686 18.658 7.465 18.418Z",
                key: "key",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M11.75 9L17.75 15M17.75 9L11.75 15",
                key: "x",
                part: Some("#1"),
                host: Some("key"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const EXTERNAL_LINK: LineIconDef = LineIconDef {
    name: "external-link",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["arrow"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            translate_x: &[1.2, -0.2],
            translate_y: &[-1.2, 0.2],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M11 6H6A3 3 0 0 0 3 9V18A3 3 0 0 0 6 21H15A3 3 0 0 0 18 18V13",
                key: "box",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M10 14L21 3M14.636 3L21 3L21 9.364",
                key: "arrow",
                part: Some("#1"),
                lit: true,
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M11 6H6A3 3 0 0 0 3 9V18A3 3 0 0 0 6 21H15A3 3 0 0 0 18 18V13",
                key: "box",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M10 14L21 3M14.636 3L21 3L21 9.364",
                key: "arrow",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[LineArea {
            key: "box",
            path_data: "M3 11.4C3 9.171 3 7.757 3.879 6.879C4.757 6 6.171 6 8.4 6L12.6 6C14.829 6 16.243 6 17.121 6.879C18 7.757 18 9.171 18 11.4L18 15.6C18 17.829 18 19.243 17.121 20.121C16.243 21 14.829 21 12.6 21L8.4 21C6.171 21 4.757 21 3.879 20.121C3 19.243 3 17.829 3 15.6Z",
            transform: None,
        }],
    }],
};

const EYE: LineIconDef = LineIconDef {
    name: "eye",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: Some([12.0, 12.0]),
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            duration_ms: Some(420.0),
            scale_y: &[0.12, 1.0],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 12A10.522 10.522 0 0 1 22 12A10.522 10.522 0 0 1 2 12Z",
                key: "eye",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M9.75 12A2.25 2.25 0 1 1 14.25 12A2.25 2.25 0 1 1 9.75 12Z",
                key: "iris",
                part: Some("#1"),
                lit: true,
                host: Some("eye"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 12A10.522 10.522 0 0 1 22 12A10.522 10.522 0 0 1 2 12Z",
                key: "eye",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M9.75 12A2.25 2.25 0 1 1 14.25 12A2.25 2.25 0 1 1 9.75 12Z",
                key: "iris",
                part: Some("#1"),
                host: Some("eye"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const EYE_OFF: LineIconDef = LineIconDef {
    name: "eye-off",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["slash"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Draw { stagger_ms: 150.0 },
        },
        FxSpec {
            target: FxTarget::Groups(&[&["eye", "iris"]]),
            origin: Some([12.0, 12.0]),
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                duration_ms: Some(260.0),
                scale_y: &[0.2],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 12A10.522 10.522 0 0 1 22 12A10.522 10.522 0 0 1 2 12Z",
                key: "eye",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M13.591 13.591A2.25 2.25 0 0 1 10.409 10.409",
                key: "iris",
                part: Some("#1"),
                lit: true,
                host: Some("eye"),
                clips: &[LineClip {
                    key: "slash",
                    kind: ClipKind::Side,
                    area: Some("M-24.077 -24.077L48.077 48.077L19.793 76.362L-52.362 4.207Z"),
                }],
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M4.207 4.207L19.793 19.793",
                key: "slash",
                part: Some("slash"),
                cut_stroke: Some(LineCut {
                    path_data: "M4.119 2.881L21.119 19.881",
                    width: 3.75,
                }),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 12A10.522 10.522 0 0 1 22 12A10.522 10.522 0 0 1 2 12Z",
                key: "eye",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M9.75 12A2.25 2.25 0 1 1 14.25 12A2.25 2.25 0 1 1 9.75 12Z",
                key: "iris",
                part: Some("#1"),
                host: Some("eye"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M4.207 4.207L19.793 19.793",
                key: "slash",
                part: Some("slash"),
                cut_stroke: Some(LineCut {
                    path_data: "M4.119 2.881L21.119 19.881",
                    width: 3.75,
                }),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const FILE: LineIconDef = LineIconDef {
    name: "file",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: Some([12.0, 23.0]),
        origin_from_badge: false,
        kind: FxKind::Bounce {
            amp: 0.5,
            dir_down: false,
            by_group: false,
            stagger_ms: 90.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[LineLayer {
            path_data: "M4 7.85C4 5.435 4 3.904 4.952 2.952C5.904 2 7.435 2 9.85 2L14.15 2C16.565 2 18.096 2 19.048 2.952C20 3.904 20 5.435 20 7.85L20 16.15C20 18.565 20 20.096 19.048 21.048C18.096 22 16.565 22 14.15 22L9.85 22C7.435 22 5.904 22 4.952 21.048C4 20.096 4 18.565 4 16.15Z",
            key: "page",
            part: Some("#0"),
            tint: true,
            ..LineLayer::SHELL
        }],
        fill: &[LineLayer {
            path_data: "M4 7.85C4 5.435 4 3.904 4.952 2.952C5.904 2 7.435 2 9.85 2L14.15 2C16.565 2 18.096 2 19.048 2.952C20 3.904 20 5.435 20 7.85L20 16.15C20 18.565 20 20.096 19.048 21.048C18.096 22 16.565 22 14.15 22L9.85 22C7.435 22 5.904 22 4.952 21.048C4 20.096 4 18.565 4 16.15Z",
            key: "page",
            part: Some("#0"),
            ..LineLayer::SHELL
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const FILE_TEXT: LineIconDef = LineIconDef {
    name: "file-text",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["l1"], &["l2"], &["l3"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Draw { stagger_ms: 150.0 },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M4 7.85C4 5.435 4 3.904 4.952 2.952C5.904 2 7.435 2 9.85 2L14.15 2C16.565 2 18.096 2 19.048 2.952C20 3.904 20 5.435 20 7.85L20 16.15C20 18.565 20 20.096 19.048 21.048C18.096 22 16.565 22 14.15 22L9.85 22C7.435 22 5.904 22 4.952 21.048C4 20.096 4 18.565 4 16.15Z",
                key: "page",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M8 8L16 8",
                key: "l1",
                part: Some("#1"),
                lit: true,
                host: Some("page"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M8 12L16 12",
                key: "l2",
                part: Some("#2"),
                lit: true,
                host: Some("page"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M8 16L12.4 16",
                key: "l3",
                part: Some("#3"),
                lit: true,
                host: Some("page"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M4 7.85C4 5.435 4 3.904 4.952 2.952C5.904 2 7.435 2 9.85 2L14.15 2C16.565 2 18.096 2 19.048 2.952C20 3.904 20 5.435 20 7.85L20 16.15C20 18.565 20 20.096 19.048 21.048C18.096 22 16.565 22 14.15 22L9.85 22C7.435 22 5.904 22 4.952 21.048C4 20.096 4 18.565 4 16.15Z",
                key: "page",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M8 8L16 8",
                key: "l1",
                part: Some("#1"),
                host: Some("page"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M8 12L16 12",
                key: "l2",
                part: Some("#2"),
                host: Some("page"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M8 16L12.4 16",
                key: "l3",
                part: Some("#3"),
                host: Some("page"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const FOLDER: LineIconDef = LineIconDef {
    name: "folder",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["front"]]),
            origin: Some([12.0, 21.0]),
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                duration_ms: Some(300.0),
                geom_scale_y: &[0.5],
                ..KeysSpec::DEFAULT
            }),
        },
        FxSpec {
            target: FxTarget::All,
            origin: Some([12.0, 22.0]),
            origin_from_badge: false,
            kind: FxKind::Bounce {
                amp: 0.5,
                dir_down: false,
                by_group: false,
                stagger_ms: 90.0,
            },
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 6.06C2 4.797 2 3.996 2.498 3.498C2.996 3 3.797 3 5.06 3L7.602 3C8.138 3 8.521 3 8.829 3.148C9.137 3.296 9.376 3.595 9.711 4.013L10.76 5.324C10.983 5.603 11.142 5.803 11.347 5.901C11.553 6 11.808 6 12.165 6L17.05 6C19.093 6 20.389 6 21.195 6.805C22 7.611 22 8.907 22 10.95L22 15.15C22 17.565 22 19.096 21.048 20.048C20.096 21 18.565 21 16.15 21L7.85 21C5.435 21 3.904 21 2.952 20.048C2 19.096 2 17.565 2 15.15Z",
                key: "folder",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M6.75 10L17.25 10",
                key: "front",
                part: Some("#1"),
                lit: true,
                ..LineLayer::LINE
            },
        ],
        fill: &[LineLayer {
            path_data: "M2 6.06C2 4.797 2 3.996 2.498 3.498C2.996 3 3.797 3 5.06 3L7.602 3C8.138 3 8.521 3 8.829 3.148C9.137 3.296 9.376 3.595 9.711 4.013L10.76 5.324C10.983 5.603 11.142 5.803 11.347 5.901C11.553 6 11.808 6 12.165 6L17.05 6C19.093 6 20.389 6 21.195 6.805C22 7.611 22 8.907 22 10.95L22 15.15C22 17.565 22 19.096 21.048 20.048C20.096 21 18.565 21 16.15 21L7.85 21C5.435 21 3.904 21 2.952 20.048C2 19.096 2 17.565 2 15.15Z",
            key: "folder",
            part: Some("#0"),
            ..LineLayer::SHELL
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const FOLDER_OPEN: LineIconDef = LineIconDef {
    name: "folder-open",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: Some([12.0, 22.0]),
        origin_from_badge: false,
        kind: FxKind::Bounce {
            amp: 1.6,
            dir_down: false,
            by_group: false,
            stagger_ms: 90.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 6.06C2 4.797 2 3.996 2.498 3.498C2.996 3 3.797 3 5.06 3L7.602 3C8.138 3 8.521 3 8.829 3.148C9.137 3.296 9.376 3.595 9.711 4.013L10.76 5.324C10.983 5.603 11.142 5.803 11.347 5.901C11.553 6 11.808 6 12.165 6L14.95 6C16.622 6 17.682 6 18.341 6.659C19 7.318 19 8.378 19 10.05L19 11L19.823 11C20.721 11 21.243 11 21.512 11.363C21.782 11.726 21.633 12.225 21.374 13.086L19.77 18.434C19.452 19.493 19.237 20.209 18.706 20.605C18.174 21 17.427 21 16.321 21L7.85 21C5.435 21 3.904 21 2.952 20.048C2 19.096 2 17.565 2 15.15Z",
                key: "folder",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M19 11H5L2.47 19.433",
                key: "front",
                part: Some("#1"),
                host: Some("folder"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 6.06C2 4.797 2 3.996 2.498 3.498C2.996 3 3.797 3 5.06 3L7.602 3C8.138 3 8.521 3 8.829 3.148C9.137 3.296 9.376 3.595 9.711 4.013L10.76 5.324C10.983 5.603 11.142 5.803 11.347 5.901C11.553 6 11.808 6 12.165 6L14.95 6C16.622 6 17.682 6 18.341 6.659C19 7.318 19 8.378 19 10.05L19 11L19.823 11C20.721 11 21.243 11 21.512 11.363C21.782 11.726 21.633 12.225 21.374 13.086L19.77 18.434C19.452 19.493 19.237 20.209 18.706 20.605C18.174 21 17.427 21 16.321 21L7.85 21C5.435 21 3.904 21 2.952 20.048C2 19.096 2 17.565 2 15.15Z",
                key: "folder",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M17 11L5 11L4.007 14.309",
                key: "front",
                part: Some("#1"),
                host: Some("folder"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const FRAME: LineIconDef = LineIconDef {
    name: "frame",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["h"], &["v"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Draw { stagger_ms: 150.0 },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 6L22 6M2 18L22 18",
                key: "h",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M6 2L6 22M18 2L18 22",
                key: "v",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 6L22 6M2 18L22 18",
                key: "h",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M6 2L6 22M18 2L18 22",
                key: "v",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const GALLERY_VERTICAL_END: LineIconDef = LineIconDef {
    name: "gallery-vertical-end",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["card"], &["l1"], &["l0"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::From(FromSpec {
            delay_ms: 0.0,
            by_group: true,
            stagger_ms: 70.0,
            freq_hz: 2.2,
            damping: 0.55,
            translate_x: None,
            translate_y: Some(2.0),
            rotate_deg: None,
            scale: None,
            scale_x: None,
            scale_y: None,
            geom_scale_x: None,
            geom_scale_y: None,
            opacity: None,
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M7 2L17 2",
                key: "l0",
                part: Some("#0"),
                lit: true,
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M5 6L19 6",
                key: "l1",
                part: Some("#1"),
                lit: true,
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M3 13.6C3 12.114 3 11.172 3.586 10.586C4.172 10 5.114 10 6.6 10L17.4 10C18.886 10 19.828 10 20.414 10.586C21 11.172 21 12.114 21 13.6L21 16.4C21 17.886 21 18.828 20.414 19.414C19.828 20 18.886 20 17.4 20L6.6 20C5.114 20 4.172 20 3.586 19.414C3 18.828 3 17.886 3 16.4Z",
                key: "card",
                part: Some("#2"),
                tint: true,
                ..LineLayer::SHELL
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M7 2L17 2",
                key: "l0",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M5 6L19 6",
                key: "l1",
                part: Some("#1"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M3 13.6C3 12.114 3 11.172 3.586 10.586C4.172 10 5.114 10 6.6 10L17.4 10C18.886 10 19.828 10 20.414 10.586C21 11.172 21 12.114 21 13.6L21 16.4C21 17.886 21 18.828 20.414 19.414C19.828 20 18.886 20 17.4 20L6.6 20C5.114 20 4.172 20 3.586 19.414C3 18.828 3 17.886 3 16.4Z",
                key: "card",
                part: Some("#2"),
                ..LineLayer::SHELL
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const GAUGE: LineIconDef = LineIconDef {
    name: "gauge",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["needle"]]),
        origin: Some([12.0, 14.0]),
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            duration_ms: Some(640.0),
            rotate_deg: &[70.0, 0.0],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M3.808 19.736A10 10 0 1 1 20.192 19.736",
                key: "dial",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M12 14L7.985 9.541",
                key: "needle",
                part: Some("needle"),
                lit: true,
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M10 14A2 2 0 1 1 14 14A2 2 0 1 1 10 14Z",
                key: "hub",
                part: Some("needle"),
                lit: true,
                ..LineLayer::SOLID
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M3.808 19.736A10 10 0 1 1 20.192 19.736",
                key: "dial",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M12 14L7.985 9.541",
                key: "needle",
                part: Some("needle"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M10 14A2 2 0 1 1 14 14A2 2 0 1 1 10 14Z",
                key: "hub",
                part: Some("needle"),
                ..LineLayer::SOLID
            },
        ],
        extra_areas: &[],
        accent_areas: &[LineArea {
            key: "dial",
            path_data: "M3.808 19.736A10 10 0 1 1 20.192 19.736Z",
            transform: None,
        }],
    }],
};

const GIT_BRANCH: LineIconDef = LineIconDef {
    name: "git-branch",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["branch"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Draw { stagger_ms: 150.0 },
        },
        FxSpec {
            target: FxTarget::Groups(&[&["n1"]]),
            origin: Some([18.0, 6.5]),
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                duration_ms: Some(320.0),
                scale: &[0.6, 1.1],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M6 3.5L6 15.75",
                key: "main",
                part: Some("graph"),
                lit: true,
                clips: &[LineClip {
                    key: "n2",
                    kind: ClipKind::Out,
                    area: None,
                }],
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M8.75 18.5A9.25 9.25 0 0 0 18 9.25",
                key: "branch",
                part: Some("graph"),
                lit: true,
                clips: &[
                    LineClip {
                        key: "n1",
                        kind: ClipKind::Out,
                        area: None,
                    },
                    LineClip {
                        key: "n2",
                        kind: ClipKind::Out,
                        area: None,
                    },
                ],
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M15.25 6.5A2.75 2.75 0 1 1 20.75 6.5A2.75 2.75 0 1 1 15.25 6.5Z",
                key: "n1",
                part: Some("graph"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M3.25 18.5A2.75 2.75 0 1 1 8.75 18.5A2.75 2.75 0 1 1 3.25 18.5Z",
                key: "n2",
                part: Some("graph"),
                tint: true,
                ..LineLayer::SHELL
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M6 3.5L6 15.75",
                key: "main",
                part: Some("graph"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M8.75 18.5A9.25 9.25 0 0 0 18 9.25",
                key: "branch",
                part: Some("graph"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M15.25 6.5A2.75 2.75 0 1 1 20.75 6.5A2.75 2.75 0 1 1 15.25 6.5Z",
                key: "n1",
                part: Some("graph"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M3.25 18.5A2.75 2.75 0 1 1 8.75 18.5A2.75 2.75 0 1 1 3.25 18.5Z",
                key: "n2",
                part: Some("graph"),
                ..LineLayer::SHELL
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const GLOBE: LineIconDef = LineIconDef {
    name: "globe",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["west"], &["east"], &["back"]]),
        origin: Some([12.0, 12.0]),
        origin_from_badge: false,
        kind: FxKind::Turn {
            longitudes: &[-30.51, 30.51, -91.53],
            step_deg: 61.02,
            duration_ms: 900.0,
            edge_deg: [66.0, 90.0],
            fill_edge_deg: Some([38.0, 54.0]),
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 12A10 10 0 1 1 22 12A10 10 0 1 1 2 12Z",
                key: "ring",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M12 2A4.95 10 0 0 0 12 22",
                key: "west",
                part: Some("meridian"),
                lit: true,
                host: Some("ring"),
                clips: &[LineClip {
                    key: "ring",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M12 2A4.95 10 0 0 1 12 22",
                key: "east",
                part: Some("meridian"),
                lit: true,
                host: Some("ring"),
                clips: &[LineClip {
                    key: "ring",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M2.25 12L21.75 12",
                key: "equator",
                part: Some("#3"),
                lit: true,
                host: Some("ring"),
                clips: &[LineClip {
                    key: "ring",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M12 2A9.747 10 0 0 0 12 22",
                key: "back",
                part: Some("meridian"),
                lit: true,
                ghost: true,
                host: Some("ring"),
                clips: &[LineClip {
                    key: "ring",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 12A10 10 0 1 1 22 12A10 10 0 1 1 2 12Z",
                key: "ring",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M12 4A4.427 8 0 0 0 12 20",
                key: "west",
                part: Some("meridian"),
                host: Some("ring"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M12 4A4.427 8 0 0 1 12 20",
                key: "east",
                part: Some("meridian"),
                host: Some("ring"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M4.05 12L19.95 12",
                key: "equator",
                part: Some("#3"),
                host: Some("ring"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M12 4A8.718 8 0 0 0 12 20",
                key: "back",
                part: Some("meridian"),
                ghost: true,
                host: Some("ring"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const HARD_DRIVE: LineIconDef = LineIconDef {
    name: "hard-drive",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["bar"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Draw { stagger_ms: 150.0 },
        },
        FxSpec {
            target: FxTarget::Groups(&[&["led"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                opacity: &[0.2, 1.0, 0.2, 1.0],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 11.4C2 9.171 2 7.757 2.879 6.879C3.757 6 5.171 6 7.4 6L16.6 6C18.829 6 20.243 6 21.121 6.879C22 7.757 22 9.171 22 11.4L22 12.6C22 14.829 22 16.243 21.121 17.121C20.243 18 18.829 18 16.6 18L7.4 18C5.171 18 3.757 18 2.879 17.121C2 16.243 2 14.829 2 12.6Z",
                key: "case",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M5.38 12A1.1199999999999999 1.1199999999999999 0 1 1 7.62 12A1.1199999999999999 1.1199999999999999 0 1 1 5.38 12Z",
                key: "led",
                part: Some("#1"),
                lit: true,
                host: Some("case"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M11 12L18 12",
                key: "bar",
                part: Some("#2"),
                lit: true,
                host: Some("case"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 11.4C2 9.171 2 7.757 2.879 6.879C3.757 6 5.171 6 7.4 6L16.6 6C18.829 6 20.243 6 21.121 6.879C22 7.757 22 9.171 22 11.4L22 12.6C22 14.829 22 16.243 21.121 17.121C20.243 18 18.829 18 16.6 18L7.4 18C5.171 18 3.757 18 2.879 17.121C2 16.243 2 14.829 2 12.6Z",
                key: "case",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M5.38 12A1.1199999999999999 1.1199999999999999 0 1 1 7.62 12A1.1199999999999999 1.1199999999999999 0 1 1 5.38 12Z",
                key: "led",
                part: Some("#1"),
                host: Some("case"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M11 12L18 12",
                key: "bar",
                part: Some("#2"),
                host: Some("case"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const HEART: LineIconDef = LineIconDef {
    name: "heart",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: Some([12.0, 12.5]),
        origin_from_badge: false,
        kind: FxKind::Beat { amp: 0.08 },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[LineLayer {
            path_data: "M12 21.6L5 14.6C3.5 13.1 2 11.848 2 9.856A5.556 5.556 0 0 1 12 6.522A5.556 5.556 0 0 1 22 9.856C22 11.848 20.5 13.1 19 14.6Z",
            key: "heart",
            part: Some("#0"),
            tint: true,
            ..LineLayer::SHELL
        }],
        fill: &[LineLayer {
            path_data: "M12 21.6L5 14.6C3.5 13.1 2 11.848 2 9.856A5.556 5.556 0 0 1 12 6.522A5.556 5.556 0 0 1 22 9.856C22 11.848 20.5 13.1 19 14.6Z",
            key: "heart",
            part: Some("#0"),
            ..LineLayer::SHELL
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const INBOX: LineIconDef = LineIconDef {
    name: "inbox",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["slot"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            duration_ms: Some(460.0),
            translate_y: &[1.3],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                key: "tray",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M2 12L6.5 12L9 16L15 16L17.5 12L22 12",
                key: "slot",
                part: Some("#1"),
                lit: true,
                host: Some("tray"),
                clips: &[LineClip {
                    key: "tray",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                key: "tray",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M0 12L6.5 12L9 16L15 16L17.5 12L24 12",
                key: "slot",
                part: Some("#1"),
                host: Some("tray"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const INFO: LineIconDef = LineIconDef {
    name: "info",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["dot"], &["stem"]]),
        origin: Some([12.0, 17.75]),
        origin_from_badge: false,
        kind: FxKind::Bounce {
            amp: 1.1,
            dir_down: false,
            by_group: true,
            stagger_ms: 90.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 12A10 10 0 1 1 22 12A10 10 0 1 1 2 12Z",
                key: "ring",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M10.4 7A1.6 1.6 0 1 1 13.6 7A1.6 1.6 0 1 1 10.4 7Z",
                key: "dot",
                part: Some("#1"),
                lit: true,
                host: Some("ring"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M12 11.25L12 17.75",
                key: "stem",
                part: Some("#2"),
                lit: true,
                host: Some("ring"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 12A10 10 0 1 1 22 12A10 10 0 1 1 2 12Z",
                key: "ring",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M10.4 6.65A1.6 1.6 0 1 1 13.6 6.65A1.6 1.6 0 1 1 10.4 6.65Z",
                key: "dot",
                part: Some("#1"),
                host: Some("ring"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M12 11.25L12 17.75",
                key: "stem",
                part: Some("#2"),
                host: Some("ring"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const INSPECT: LineIconDef = LineIconDef {
    name: "inspect",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["arrow"]]),
        origin: Some([12.0, 12.0]),
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            duration_ms: Some(200.0),
            scale: &[0.86],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M21 11V7A4 4 0 0 0 17 3H7A4 4 0 0 0 3 7V17A4 4 0 0 0 7 21H11",
                key: "frame",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M14.18 16.699C13.508 15.019 13.184 14.21 13.697 13.697C14.21 13.184 15.019 13.508 16.699 14.18L18.117 14.747C18.98 15.092 19.913 15.465 19.853 16.269C19.793 17.073 18.814 17.303 17.91 17.516L17.91 17.516C17.846 17.531 17.721 17.561 17.641 17.641C17.561 17.721 17.531 17.846 17.516 17.91L17.516 17.91C17.303 18.814 17.073 19.793 16.269 19.853C15.465 19.913 15.092 18.98 14.747 18.117Z",
                key: "arrow",
                part: Some("#1"),
                lit: true,
                tint: true,
                ..LineLayer::SHELL
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M21 11V7A4 4 0 0 0 17 3H7A4 4 0 0 0 3 7V17A4 4 0 0 0 7 21H11",
                key: "frame",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M14.18 16.699C13.508 15.019 13.184 14.21 13.697 13.697C14.21 13.184 15.019 13.508 16.699 14.18L18.117 14.747C18.98 15.092 19.913 15.465 19.853 16.269C19.793 17.073 18.814 17.303 17.91 17.516L17.91 17.516C17.846 17.531 17.721 17.561 17.641 17.641C17.561 17.721 17.531 17.846 17.516 17.91L17.516 17.91C17.303 18.814 17.073 19.793 16.269 19.853C15.465 19.913 15.092 18.98 14.747 18.117Z",
                key: "arrow",
                part: Some("#1"),
                ..LineLayer::SHELL
            },
        ],
        extra_areas: &[],
        accent_areas: &[LineArea {
            key: "frame",
            path_data: "M3 10.2C3 7.228 3 5.343 4.172 4.172C5.343 3 7.228 3 10.2 3L13.8 3C16.772 3 18.657 3 19.828 4.172C21 5.343 21 7.228 21 10.2L21 13.8C21 16.772 21 18.657 19.828 19.828C18.657 21 16.772 21 13.8 21L10.2 21C7.228 21 5.343 21 4.172 19.828C3 18.657 3 16.772 3 13.8Z",
            transform: None,
        }],
    }],
};

const LAYERS: LineIconDef = LineIconDef {
    name: "layers",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["top"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                duration_ms: Some(320.0),
                translate_y: &[-1.2, 0.3],
                ..KeysSpec::DEFAULT
            }),
        },
        FxSpec {
            target: FxTarget::Groups(&[&["l2"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                duration_ms: Some(320.0),
                translate_y: &[-0.6, 0.15],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M3 17.04L12 20.82L21 17.04",
                key: "l3",
                part: Some("#0"),
                lit: true,
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M3 12.44L12 16.22L21 12.44",
                key: "l2",
                part: Some("#1"),
                lit: true,
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M6.265 9.211C4.308 8.389 3.423 8.018 3.423 7.22C3.423 6.422 4.308 6.051 6.265 5.229L10.954 3.259C11.386 3.078 11.698 2.947 12 2.947C12.302 2.947 12.614 3.078 13.046 3.259L17.735 5.229C19.692 6.051 20.577 6.422 20.577 7.22C20.577 8.018 19.692 8.389 17.735 9.211L13.046 11.181C12.614 11.362 12.302 11.493 12 11.493C11.698 11.493 11.386 11.362 10.954 11.181Z",
                key: "top",
                part: Some("#2"),
                tint: true,
                ..LineLayer::SHELL
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M3 17.04L12 20.82L21 17.04",
                key: "l3",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M3 12.44L12 16.22L21 12.44",
                key: "l2",
                part: Some("#1"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M6.265 9.211C4.308 8.389 3.423 8.018 3.423 7.22C3.423 6.422 4.308 6.051 6.265 5.229L10.954 3.259C11.386 3.078 11.698 2.947 12 2.947C12.302 2.947 12.614 3.078 13.046 3.259L17.735 5.229C19.692 6.051 20.577 6.422 20.577 7.22C20.577 8.018 19.692 8.389 17.735 9.211L13.046 11.181C12.614 11.362 12.302 11.493 12 11.493C11.698 11.493 11.386 11.362 10.954 11.181Z",
                key: "top",
                part: Some("#2"),
                ..LineLayer::SHELL
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const LAYOUT_DASHBOARD: LineIconDef = LineIconDef {
    name: "layout-dashboard",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["hl"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_y: &[-2.5, 0.3],
                ..KeysSpec::DEFAULT
            }),
        },
        FxSpec {
            target: FxTarget::Groups(&[&["hr"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_y: &[2.5, -0.3],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                key: "frame",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M12 5L12 19",
                key: "v",
                part: Some("#1"),
                lit: true,
                host: Some("frame"),
                clips: &[LineClip {
                    key: "frame",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M3 15L12 15",
                key: "hl",
                part: Some("#2"),
                lit: true,
                host: Some("frame"),
                clips: &[LineClip {
                    key: "frame",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M12 9L21 9",
                key: "hr",
                part: Some("#3"),
                lit: true,
                host: Some("frame"),
                clips: &[LineClip {
                    key: "frame",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                key: "frame",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M12 6L12 18",
                key: "v",
                part: Some("#1"),
                host: Some("frame"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M4.05 15L12 15",
                key: "hl",
                part: Some("#2"),
                host: Some("frame"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M12 9L19.95 9",
                key: "hr",
                part: Some("#3"),
                host: Some("frame"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const LAYOUT_LIST: LineIconDef = LineIconDef {
    name: "layout-list",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["t0", "l0", "l1"], &["t1", "l2", "l3"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Draw { stagger_ms: 150.0 },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M4 5.25C4 4.321 4 3.732 4.366 3.366C4.732 3 5.321 3 6.25 3L8.75 3C9.679 3 10.268 3 10.634 3.366C11 3.732 11 4.321 11 5.25L11 7.75C11 8.679 11 9.268 10.634 9.634C10.268 10 9.679 10 8.75 10L6.25 10C5.321 10 4.732 10 4.366 9.634C4 9.268 4 8.679 4 7.75Z",
                key: "t0",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M4 16.25C4 15.321 4 14.732 4.366 14.366C4.732 14 5.321 14 6.25 14L8.75 14C9.679 14 10.268 14 10.634 14.366C11 14.732 11 15.321 11 16.25L11 18.75C11 19.679 11 20.268 10.634 20.634C10.268 21 9.679 21 8.75 21L6.25 21C5.321 21 4.732 21 4.366 20.634C4 20.268 4 19.679 4 18.75Z",
                key: "t1",
                part: Some("#1"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M16 4L22 4",
                key: "l0",
                part: Some("#2"),
                lit: true,
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M16 9L22 9",
                key: "l1",
                part: Some("#3"),
                lit: true,
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M16 15L22 15",
                key: "l2",
                part: Some("#4"),
                lit: true,
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M16 20L22 20",
                key: "l3",
                part: Some("#5"),
                lit: true,
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M4 5.25C4 4.321 4 3.732 4.366 3.366C4.732 3 5.321 3 6.25 3L8.75 3C9.679 3 10.268 3 10.634 3.366C11 3.732 11 4.321 11 5.25L11 7.75C11 8.679 11 9.268 10.634 9.634C10.268 10 9.679 10 8.75 10L6.25 10C5.321 10 4.732 10 4.366 9.634C4 9.268 4 8.679 4 7.75Z",
                key: "t0",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M4 16.25C4 15.321 4 14.732 4.366 14.366C4.732 14 5.321 14 6.25 14L8.75 14C9.679 14 10.268 14 10.634 14.366C11 14.732 11 15.321 11 16.25L11 18.75C11 19.679 11 20.268 10.634 20.634C10.268 21 9.679 21 8.75 21L6.25 21C5.321 21 4.732 21 4.366 20.634C4 20.268 4 19.679 4 18.75Z",
                key: "t1",
                part: Some("#1"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M16 4L22 4",
                key: "l0",
                part: Some("#2"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M16 9L22 9",
                key: "l1",
                part: Some("#3"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M16 15L22 15",
                key: "l2",
                part: Some("#4"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M16 20L22 20",
                key: "l3",
                part: Some("#5"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const LOADER: LineIconDef = LineIconDef {
    name: "loader",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[
            &["r0"],
            &["r1"],
            &["r2"],
            &["r3"],
            &["r4"],
            &["r5"],
            &["r6"],
            &["r7"],
        ]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Variable {
            iterative: true,
            step_ms: 90.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M12 6.25L12 2",
                key: "r0",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M16.066 7.934L19.071 4.929",
                key: "r1",
                part: Some("#1"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M17.75 12L22 12",
                key: "r2",
                part: Some("#2"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M16.066 16.066L19.071 19.071",
                key: "r3",
                part: Some("#3"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M12 17.75L12 22",
                key: "r4",
                part: Some("#4"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M7.934 16.066L4.929 19.071",
                key: "r5",
                part: Some("#5"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M6.25 12L2 12",
                key: "r6",
                part: Some("#6"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M7.934 7.934L4.929 4.929",
                key: "r7",
                part: Some("#7"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M12 6.25L12 2",
                key: "r0",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M16.066 7.934L19.071 4.929",
                key: "r1",
                part: Some("#1"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M17.75 12L22 12",
                key: "r2",
                part: Some("#2"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M16.066 16.066L19.071 19.071",
                key: "r3",
                part: Some("#3"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M12 17.75L12 22",
                key: "r4",
                part: Some("#4"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M7.934 16.066L4.929 19.071",
                key: "r5",
                part: Some("#5"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M6.25 12L2 12",
                key: "r6",
                part: Some("#6"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M7.934 7.934L4.929 4.929",
                key: "r7",
                part: Some("#7"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const LOADER_CIRCLE: LineIconDef = LineIconDef {
    name: "loader-circle",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: Some([12.0, 12.0]),
        origin_from_badge: false,
        kind: FxKind::Rotate {
            deg: 360.0,
            dip: 0.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[LineLayer {
            path_data: "M21.659 9.412A10 10 0 1 1 14.588 2.341",
            key: "arc",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        fill: &[LineLayer {
            path_data: "M21.659 9.412A10 10 0 1 1 14.588 2.341",
            key: "arc",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const LOCATE_FIXED: LineIconDef = LineIconDef {
    name: "locate-fixed",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["ticks"]]),
            origin: Some([12.0, 12.0]),
            origin_from_badge: false,
            kind: FxKind::Rotate {
                deg: 90.0,
                dip: 0.0,
            },
        },
        FxSpec {
            target: FxTarget::Groups(&[&["dot"]]),
            origin: Some([12.0, 12.0]),
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                duration_ms: Some(300.0),
                scale: &[1.5, 0.9],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M5 12A7 7 0 1 1 19 12A7 7 0 1 1 5 12Z",
                key: "ring",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M12 2.25L12 5M12 19L12 21.75M2.25 12L5 12M19 12L21.75 12",
                key: "ticks",
                part: Some("#1"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M9.92 12A2.08 2.08 0 1 1 14.08 12A2.08 2.08 0 1 1 9.92 12Z",
                key: "dot",
                part: Some("#2"),
                lit: true,
                host: Some("ring"),
                ..LineLayer::SOLID
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M5 12A7 7 0 1 1 19 12A7 7 0 1 1 5 12Z",
                key: "ring",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M12 2.25L12 5M12 19L12 21.75M2.25 12L5 12M19 12L21.75 12",
                key: "ticks",
                part: Some("#1"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M9.92 12A2.08 2.08 0 1 1 14.08 12A2.08 2.08 0 1 1 9.92 12Z",
                key: "dot",
                part: Some("#2"),
                host: Some("ring"),
                ..LineLayer::SOLID
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const MAP: LineIconDef = LineIconDef {
    name: "map",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["away"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                duration_ms: Some(640.0),
                opacity: &[1.0],
                ..KeysSpec::DEFAULT
            }),
        },
        FxSpec {
            target: FxTarget::Groups(&[&["panel"]]),
            origin: Some([15.0, 12.0]),
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                duration_ms: Some(640.0),
                geom_scale_x: &[-1.0, -1.0, 1.03],
                opacity: &[1.0],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 8.376C2 7.395 2 6.734 2.353 6.266C2.706 5.798 3.342 5.617 4.285 5.347L8.786 4.061C8.874 4.036 8.939 4.017 9 4.019C9.06 4.02 9.124 4.041 9.211 4.07L14.789 5.93C14.876 5.959 14.94 5.98 15 5.981C15.061 5.983 15.126 5.964 15.214 5.939L17.985 5.147C19.642 4.674 20.608 4.398 21.304 4.923C22 5.448 22 6.452 22 8.176L22 15.624C22 16.605 22 17.266 21.647 17.734C21.294 18.202 20.658 18.383 19.715 18.653L15.214 19.939C15.126 19.964 15.061 19.983 15 19.981C14.94 19.98 14.876 19.959 14.789 19.93L9.211 18.07C9.124 18.041 9.06 18.02 9 18.019C8.939 18.017 8.874 18.036 8.786 18.061L6.015 18.853C4.358 19.326 3.392 19.602 2.696 19.077C2 18.552 2 17.548 2 15.824Z",
                key: "map",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M9 4L9 18",
                key: "f1",
                part: Some("#1"),
                lit: true,
                host: Some("map"),
                clips: &[LineClip {
                    key: "map",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M15 6L15 20",
                key: "f2",
                part: Some("#2"),
                lit: true,
                host: Some("map"),
                clips: &[LineClip {
                    key: "map",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M15 12",
                key: "away",
                part: Some("#3"),
                ghost: true,
                cut_path: Some("M15 4.4L23.6 2.4L23.6 19.6L15 21.6Z"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M15 6L17.985 5.147C19.642 4.674 20.608 4.398 21.304 4.923C22 5.448 22 6.452 22 8.176L22 15.624C22 16.605 22 17.266 21.647 17.734C21.294 18.202 20.658 18.383 19.715 18.653L15 20Z",
                key: "panel",
                part: Some("#4"),
                tint: true,
                ghost: true,
                ..LineLayer::SHELL
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 8.376C2 7.395 2 6.734 2.353 6.266C2.706 5.798 3.342 5.617 4.285 5.347L8.786 4.061C8.874 4.036 8.939 4.017 9 4.019C9.06 4.02 9.124 4.041 9.211 4.07L14.789 5.93C14.876 5.959 14.94 5.98 15 5.981C15.061 5.983 15.126 5.964 15.214 5.939L17.985 5.147C19.642 4.674 20.608 4.398 21.304 4.923C22 5.448 22 6.452 22 8.176L22 15.624C22 16.605 22 17.266 21.647 17.734C21.294 18.202 20.658 18.383 19.715 18.653L15.214 19.939C15.126 19.964 15.061 19.983 15 19.981C14.94 19.98 14.876 19.959 14.789 19.93L9.211 18.07C9.124 18.041 9.06 18.02 9 18.019C8.939 18.017 8.874 18.036 8.786 18.061L6.015 18.853C4.358 19.326 3.392 19.602 2.696 19.077C2 18.552 2 17.548 2 15.824Z",
                key: "map",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M9 2L9 20.15",
                key: "f1",
                part: Some("#1"),
                host: Some("map"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M15 3.85L15 22",
                key: "f2",
                part: Some("#2"),
                host: Some("map"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M15 12",
                key: "away",
                part: Some("#3"),
                ghost: true,
                cut_path: Some("M15 4.4L23.6 2.4L23.6 19.6L15 21.6Z"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M17 5.429L17.985 5.147C19.642 4.674 20.608 4.398 21.304 4.923C22 5.448 22 6.452 22 8.176L22 15.624C22 16.605 22 17.266 21.647 17.734C21.294 18.202 20.658 18.383 19.715 18.653L17 19.429Z",
                key: "panel",
                part: Some("#4"),
                ghost: true,
                occ: true,
                ..LineLayer::SHELL
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const MAXIMIZE: LineIconDef = LineIconDef {
    name: "maximize",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["tl"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_x: &[-0.9, 0.2],
                translate_y: &[-0.9, 0.2],
                ..KeysSpec::DEFAULT
            }),
        },
        FxSpec {
            target: FxTarget::Groups(&[&["br"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_x: &[0.9, -0.2],
                translate_y: &[0.9, -0.2],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M10 3L3 3L3 10M3 3L10.25 10.25",
                key: "tl",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M14 21L21 21L21 14M21 21L13.75 13.75",
                key: "br",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M10 3L3 3L3 10M3 3L10.25 10.25",
                key: "tl",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M14 21L21 21L21 14M21 21L13.75 13.75",
                key: "br",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const MEMORY_STICK: LineIconDef = LineIconDef {
    name: "memory-stick",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["c0"], &["c1"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Variable {
            iterative: false,
            step_ms: 160.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M6 15L6 20M10 15L10 20M14 15L14 20M18 15L18 20",
                key: "pins",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M2 8.6C2 7.114 2 6.172 2.586 5.586C3.172 5 4.114 5 5.6 5L18.4 5C19.886 5 20.828 5 21.414 5.586C22 6.172 22 7.114 22 8.6L22 11.4C22 12.886 22 13.828 21.414 14.414C20.828 15 19.886 15 18.4 15L5.6 15C4.114 15 3.172 15 2.586 14.414C2 13.828 2 12.886 2 11.4Z",
                key: "board",
                part: Some("#1"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M5 9.8C5 9.057 5 8.586 5.293 8.293C5.586 8 6.057 8 6.8 8L8.2 8C8.943 8 9.414 8 9.707 8.293C10 8.586 10 9.057 10 9.8L10 10.2C10 10.943 10 11.414 9.707 11.707C9.414 12 8.943 12 8.2 12L6.8 12C6.057 12 5.586 12 5.293 11.707C5 11.414 5 10.943 5 10.2Z",
                key: "c0",
                part: Some("#2"),
                lit: true,
                host: Some("board"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M14 9.8C14 9.057 14 8.586 14.293 8.293C14.586 8 15.057 8 15.8 8L17.2 8C17.943 8 18.414 8 18.707 8.293C19 8.586 19 9.057 19 9.8L19 10.2C19 10.943 19 11.414 18.707 11.707C18.414 12 17.943 12 17.2 12L15.8 12C15.057 12 14.586 12 14.293 11.707C14 11.414 14 10.943 14 10.2Z",
                key: "c1",
                part: Some("#3"),
                lit: true,
                host: Some("board"),
                ..LineLayer::SOLID
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M6 15L6 20M10 15L10 20M14 15L14 20M18 15L18 20",
                key: "pins",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M2 8.6C2 7.114 2 6.172 2.586 5.586C3.172 5 4.114 5 5.6 5L18.4 5C19.886 5 20.828 5 21.414 5.586C22 6.172 22 7.114 22 8.6L22 11.4C22 12.886 22 13.828 21.414 14.414C20.828 15 19.886 15 18.4 15L5.6 15C4.114 15 3.172 15 2.586 14.414C2 13.828 2 12.886 2 11.4Z",
                key: "board",
                part: Some("#1"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M5 9.8C5 9.057 5 8.586 5.293 8.293C5.586 8 6.057 8 6.8 8L8.2 8C8.943 8 9.414 8 9.707 8.293C10 8.586 10 9.057 10 9.8L10 10.2C10 10.943 10 11.414 9.707 11.707C9.414 12 8.943 12 8.2 12L6.8 12C6.057 12 5.586 12 5.293 11.707C5 11.414 5 10.943 5 10.2Z",
                key: "c0",
                part: Some("#2"),
                host: Some("board"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M14 9.8C14 9.057 14 8.586 14.293 8.293C14.586 8 15.057 8 15.8 8L17.2 8C17.943 8 18.414 8 18.707 8.293C19 8.586 19 9.057 19 9.8L19 10.2C19 10.943 19 11.414 18.707 11.707C18.414 12 17.943 12 17.2 12L15.8 12C15.057 12 14.586 12 14.293 11.707C14 11.414 14 10.943 14 10.2Z",
                key: "c1",
                part: Some("#3"),
                host: Some("board"),
                ..LineLayer::SOLID
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const MENU: LineIconDef = LineIconDef {
    name: "menu",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["l0"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_y: &[-1.2, 0.2],
                ..KeysSpec::DEFAULT
            }),
        },
        FxSpec {
            target: FxTarget::Groups(&[&["l2"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_y: &[1.2, -0.2],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M3 5L21 5",
                key: "l0",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M3 12L21 12",
                key: "l1",
                part: Some("#1"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M3 19L21 19",
                key: "l2",
                part: Some("#2"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M3 5L21 5",
                key: "l0",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M3 12L21 12",
                key: "l1",
                part: Some("#1"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M3 19L21 19",
                key: "l2",
                part: Some("#2"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const MIC: LineIconDef = LineIconDef {
    name: "mic",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["g1"], &["g2"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            by_group: true,
            stagger_ms: 120.0,
            ghost: true,
            opacity: &[1.0, 1.0, 1.0],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M9 5C9 3.343 10.343 2 12 2L12 2C13.657 2 15 3.343 15 5L15 11C15 12.657 13.657 14 12 14L12 14C10.343 14 9 12.657 9 11Z",
                key: "head",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M19.5 11A7.5 7.5 0 0 1 4.5 11",
                key: "stand",
                part: Some("#1"),
                lit: true,
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M12 18.5L12 22M9 22L15 22",
                key: "foot",
                part: Some("#2"),
                lit: true,
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M10.7 6L13.3 6",
                key: "g1",
                part: Some("#3"),
                ghost: true,
                host: Some("head"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M10.7 10L13.3 10",
                key: "g2",
                part: Some("#4"),
                ghost: true,
                host: Some("head"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M9 5C9 3.343 10.343 2 12 2L12 2C13.657 2 15 3.343 15 5L15 11C15 12.657 13.657 14 12 14L12 14C10.343 14 9 12.657 9 11Z",
                key: "head",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M19.5 11A7.5 7.5 0 0 1 4.5 11",
                key: "stand",
                part: Some("#1"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M12 18.5L12 22M9 22L15 22",
                key: "foot",
                part: Some("#2"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M10.7 6L13.3 6",
                key: "g1",
                part: Some("#3"),
                ghost: true,
                host: Some("head"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M10.7 10L13.3 10",
                key: "g2",
                part: Some("#4"),
                ghost: true,
                host: Some("head"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const MINIMIZE: LineIconDef = LineIconDef {
    name: "minimize",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["tl"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_x: &[0.9, -0.2],
                translate_y: &[0.9, -0.2],
                ..KeysSpec::DEFAULT
            }),
        },
        FxSpec {
            target: FxTarget::Groups(&[&["br"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_x: &[-0.9, 0.2],
                translate_y: &[-0.9, 0.2],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M3 10L10 10L10 3M10 10L3 3",
                key: "tl",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M21 14L14 14L14 21M14 14L21 21",
                key: "br",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M3 10L10 10L10 3M10 10L3 3",
                key: "tl",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M21 14L14 14L14 21M14 14L21 21",
                key: "br",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const MINUS: LineIconDef = LineIconDef {
    name: "minus",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["minus"]]),
        origin: Some([12.0, 12.0]),
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            duration_ms: Some(260.0),
            scale_x: &[0.55],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[LineLayer {
            path_data: "M2 12L22 12",
            key: "minus",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        fill: &[LineLayer {
            path_data: "M2 12L22 12",
            key: "minus",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const MOON: LineIconDef = LineIconDef {
    name: "moon",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: Some([12.0, 12.0]),
        origin_from_badge: false,
        kind: FxKind::Wiggle {
            deg: 12.0,
            hz: 2.2,
            delay_ms: 0.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[LineLayer {
            path_data: "M11.31 2.018A9.6 9.6 0 1 0 21.982 12.69A8.36 8.36 0 0 1 11.31 2.018Z",
            key: "moon",
            part: Some("#0"),
            tint: true,
            ..LineLayer::SHELL
        }],
        fill: &[LineLayer {
            path_data: "M11.31 2.018A9.6 9.6 0 1 0 21.982 12.69A8.36 8.36 0 0 1 11.31 2.018Z",
            key: "moon",
            part: Some("#0"),
            ..LineLayer::SHELL
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const MORE_HORIZONTAL: LineIconDef = LineIconDef {
    name: "more-horizontal",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["d0"], &["d1"], &["d2"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Variable {
            iterative: true,
            step_ms: 160.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 12A2 2 0 1 1 6 12A2 2 0 1 1 2 12Z",
                key: "d0",
                part: Some("#0"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M10 12A2 2 0 1 1 14 12A2 2 0 1 1 10 12Z",
                key: "d1",
                part: Some("#1"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M18 12A2 2 0 1 1 22 12A2 2 0 1 1 18 12Z",
                key: "d2",
                part: Some("#2"),
                ..LineLayer::SOLID
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 12A2 2 0 1 1 6 12A2 2 0 1 1 2 12Z",
                key: "d0",
                part: Some("#0"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M10 12A2 2 0 1 1 14 12A2 2 0 1 1 10 12Z",
                key: "d1",
                part: Some("#1"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M18 12A2 2 0 1 1 22 12A2 2 0 1 1 18 12Z",
                key: "d2",
                part: Some("#2"),
                ..LineLayer::SOLID
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const MORE_VERTICAL: LineIconDef = LineIconDef {
    name: "more-vertical",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["d0"], &["d1"], &["d2"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Variable {
            iterative: true,
            step_ms: 160.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M10 4A2 2 0 1 1 14 4A2 2 0 1 1 10 4Z",
                key: "d0",
                part: Some("#0"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M10 12A2 2 0 1 1 14 12A2 2 0 1 1 10 12Z",
                key: "d1",
                part: Some("#1"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M10 20A2 2 0 1 1 14 20A2 2 0 1 1 10 20Z",
                key: "d2",
                part: Some("#2"),
                ..LineLayer::SOLID
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M10 4A2 2 0 1 1 14 4A2 2 0 1 1 10 4Z",
                key: "d0",
                part: Some("#0"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M10 12A2 2 0 1 1 14 12A2 2 0 1 1 10 12Z",
                key: "d1",
                part: Some("#1"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M10 20A2 2 0 1 1 14 20A2 2 0 1 1 10 20Z",
                key: "d2",
                part: Some("#2"),
                ..LineLayer::SOLID
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const MOVE_DIAGONAL_2: LineIconDef = LineIconDef {
    name: "move-diagonal-2",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            translate_x: &[0.9, -0.9, 0.0],
            translate_y: &[0.9, -0.9, 0.0],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[LineLayer {
            path_data: "M3 3L21 21M21 14.636L21 21L14.636 21M3 9.364L3 3L9.364 3",
            key: "arrow",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        fill: &[LineLayer {
            path_data: "M3 3L21 21M21 14.636L21 21L14.636 21M3 9.364L3 3L9.364 3",
            key: "arrow",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const NETWORK: LineIconDef = LineIconDef {
    name: "network",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["top"], &["links"], &["left", "right"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Variable {
            iterative: false,
            step_ms: 180.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M12 7V11M6 15V13A2 2 0 0 1 8 11H16A2 2 0 0 1 18 13V15",
                key: "links",
                part: Some("#0"),
                lit: true,
                clips: &[
                    LineClip {
                        key: "top",
                        kind: ClipKind::Out,
                        area: None,
                    },
                    LineClip {
                        key: "left",
                        kind: ClipKind::Out,
                        area: None,
                    },
                    LineClip {
                        key: "right",
                        kind: ClipKind::Out,
                        area: None,
                    },
                ],
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M8 3.35C8 2.793 8 2.439 8.22 2.22C8.439 2 8.793 2 9.35 2L14.65 2C15.207 2 15.561 2 15.78 2.22C16 2.439 16 2.793 16 3.35L16 5.65C16 6.207 16 6.561 15.78 6.78C15.561 7 15.207 7 14.65 7L9.35 7C8.793 7 8.439 7 8.22 6.78C8 6.561 8 6.207 8 5.65Z",
                key: "top",
                part: Some("#1"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M3 16.35C3 15.793 3 15.439 3.22 15.22C3.439 15 3.793 15 4.35 15L7.65 15C8.207 15 8.561 15 8.78 15.22C9 15.439 9 15.793 9 16.35L9 18.65C9 19.207 9 19.561 8.78 19.78C8.561 20 8.207 20 7.65 20L4.35 20C3.793 20 3.439 20 3.22 19.78C3 19.561 3 19.207 3 18.65Z",
                key: "left",
                part: Some("#2"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M15 16.35C15 15.793 15 15.439 15.22 15.22C15.439 15 15.793 15 16.35 15L19.65 15C20.207 15 20.561 15 20.78 15.22C21 15.439 21 15.793 21 16.35L21 18.65C21 19.207 21 19.561 20.78 19.78C20.561 20 20.207 20 19.65 20L16.35 20C15.793 20 15.439 20 15.22 19.78C15 19.561 15 19.207 15 18.65Z",
                key: "right",
                part: Some("#3"),
                tint: true,
                ..LineLayer::SHELL
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M12 7V11M6 15V13A2 2 0 0 1 8 11H16A2 2 0 0 1 18 13V15",
                key: "links",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M8 3.35C8 2.793 8 2.439 8.22 2.22C8.439 2 8.793 2 9.35 2L14.65 2C15.207 2 15.561 2 15.78 2.22C16 2.439 16 2.793 16 3.35L16 5.65C16 6.207 16 6.561 15.78 6.78C15.561 7 15.207 7 14.65 7L9.35 7C8.793 7 8.439 7 8.22 6.78C8 6.561 8 6.207 8 5.65Z",
                key: "top",
                part: Some("#1"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M3 16.35C3 15.793 3 15.439 3.22 15.22C3.439 15 3.793 15 4.35 15L7.65 15C8.207 15 8.561 15 8.78 15.22C9 15.439 9 15.793 9 16.35L9 18.65C9 19.207 9 19.561 8.78 19.78C8.561 20 8.207 20 7.65 20L4.35 20C3.793 20 3.439 20 3.22 19.78C3 19.561 3 19.207 3 18.65Z",
                key: "left",
                part: Some("#2"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M15 16.35C15 15.793 15 15.439 15.22 15.22C15.439 15 15.793 15 16.35 15L19.65 15C20.207 15 20.561 15 20.78 15.22C21 15.439 21 15.793 21 16.35L21 18.65C21 19.207 21 19.561 20.78 19.78C20.561 20 20.207 20 19.65 20L16.35 20C15.793 20 15.439 20 15.22 19.78C15 19.561 15 19.207 15 18.65Z",
                key: "right",
                part: Some("#3"),
                ..LineLayer::SHELL
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const PALETTE: LineIconDef = LineIconDef {
    name: "palette",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["p0"], &["p1"], &["p2"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Variable {
            iterative: true,
            step_ms: 160.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M14.419 21.703A10 10 0 1 1 21.703 14.419A5.356 5.356 0 0 0 14.419 21.703Z",
                key: "board",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M5.778 12.418A1.44 1.44 0 1 1 8.658 12.418A1.44 1.44 0 1 1 5.778 12.418Z",
                key: "p0",
                part: Some("#1"),
                lit: true,
                host: Some("board"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M7.807 8.068A1.44 1.44 0 1 1 10.687 8.068A1.44 1.44 0 1 1 7.807 8.068Z",
                key: "p1",
                part: Some("#2"),
                lit: true,
                host: Some("board"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M12.589 7.65A1.44 1.44 0 1 1 15.469 7.65A1.44 1.44 0 1 1 12.589 7.65Z",
                key: "p2",
                part: Some("#3"),
                lit: true,
                host: Some("board"),
                ..LineLayer::SOLID
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M14.419 21.703A10 10 0 1 1 21.703 14.419A5.356 5.356 0 0 0 14.419 21.703Z",
                key: "board",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M5.778 12.418A1.44 1.44 0 1 1 8.658 12.418A1.44 1.44 0 1 1 5.778 12.418Z",
                key: "p0",
                part: Some("#1"),
                host: Some("board"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M7.807 8.068A1.44 1.44 0 1 1 10.687 8.068A1.44 1.44 0 1 1 7.807 8.068Z",
                key: "p1",
                part: Some("#2"),
                host: Some("board"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M12.589 7.65A1.44 1.44 0 1 1 15.469 7.65A1.44 1.44 0 1 1 12.589 7.65Z",
                key: "p2",
                part: Some("#3"),
                host: Some("board"),
                ..LineLayer::SOLID
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const PANEL_BOTTOM: LineIconDef = LineIconDef {
    name: "panel-bottom",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["h"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            translate_y: &[2.0, -0.3],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                key: "frame",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M3 15L21 15",
                key: "h",
                part: Some("#1"),
                lit: true,
                host: Some("frame"),
                clips: &[LineClip {
                    key: "frame",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                key: "frame",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M4.05 15L19.95 15",
                key: "h",
                part: Some("#1"),
                host: Some("frame"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const PANEL_BOTTOM_OPEN: LineIconDef = LineIconDef {
    name: "panel-bottom-open",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["h"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::From(FromSpec {
                delay_ms: 0.0,
                by_group: false,
                stagger_ms: 80.0,
                freq_hz: 2.2,
                damping: 0.55,
                translate_x: None,
                translate_y: Some(4.0),
                rotate_deg: None,
                scale: None,
                scale_x: None,
                scale_y: None,
                geom_scale_x: None,
                geom_scale_y: None,
                opacity: None,
            }),
        },
        FxSpec {
            target: FxTarget::Groups(&[&["chev"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_y: &[-0.8, 0.15],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                key: "frame",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M3 15L21 15",
                key: "h",
                part: Some("#1"),
                lit: true,
                host: Some("frame"),
                clips: &[LineClip {
                    key: "frame",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M15 11L12 8L9 11",
                key: "chev",
                part: Some("#2"),
                lit: true,
                host: Some("frame"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                key: "frame",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M4.05 15L19.95 15",
                key: "h",
                part: Some("#1"),
                host: Some("frame"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M15 10L12 7L9 10",
                key: "chev",
                part: Some("#2"),
                host: Some("frame"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const PANEL_LEFT_CLOSE: LineIconDef = LineIconDef {
    name: "panel-left-close",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["v"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_x: &[-3.5, 0.3],
                ..KeysSpec::DEFAULT
            }),
        },
        FxSpec {
            target: FxTarget::Groups(&[&["chev"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_x: &[-1.2, 0.2],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                key: "frame",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M9 5L9 19",
                key: "v",
                part: Some("#1"),
                lit: true,
                host: Some("frame"),
                clips: &[LineClip {
                    key: "frame",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M17 9L14 12L17 15",
                key: "chev",
                part: Some("#2"),
                lit: true,
                host: Some("frame"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                key: "frame",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M9 6L9 18",
                key: "v",
                part: Some("#1"),
                host: Some("frame"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M17 9L14 12L17 15",
                key: "chev",
                part: Some("#2"),
                host: Some("frame"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const PANEL_LEFT_OPEN: LineIconDef = LineIconDef {
    name: "panel-left-open",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["v"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::From(FromSpec {
                delay_ms: 0.0,
                by_group: false,
                stagger_ms: 80.0,
                freq_hz: 2.2,
                damping: 0.55,
                translate_x: Some(-4.0),
                translate_y: None,
                rotate_deg: None,
                scale: None,
                scale_x: None,
                scale_y: None,
                geom_scale_x: None,
                geom_scale_y: None,
                opacity: None,
            }),
        },
        FxSpec {
            target: FxTarget::Groups(&[&["chev"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_x: &[1.2, -0.2],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                key: "frame",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M9 5L9 19",
                key: "v",
                part: Some("#1"),
                lit: true,
                host: Some("frame"),
                clips: &[LineClip {
                    key: "frame",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M14 15L17 12L14 9",
                key: "chev",
                part: Some("#2"),
                lit: true,
                host: Some("frame"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                key: "frame",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M9 6L9 18",
                key: "v",
                part: Some("#1"),
                host: Some("frame"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M14 15L17 12L14 9",
                key: "chev",
                part: Some("#2"),
                host: Some("frame"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const PANEL_RIGHT: LineIconDef = LineIconDef {
    name: "panel-right",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["v"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            translate_x: &[3.5, -0.3],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                key: "frame",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M15 5L15 19",
                key: "v",
                part: Some("#1"),
                lit: true,
                host: Some("frame"),
                clips: &[LineClip {
                    key: "frame",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                key: "frame",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M15 6L15 18",
                key: "v",
                part: Some("#1"),
                host: Some("frame"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const PANEL_RIGHT_CLOSE: LineIconDef = LineIconDef {
    name: "panel-right-close",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["v"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_x: &[3.5, 0.3],
                ..KeysSpec::DEFAULT
            }),
        },
        FxSpec {
            target: FxTarget::Groups(&[&["chev"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_x: &[1.2, -0.2],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                key: "frame",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M15 5L15 19",
                key: "v",
                part: Some("#1"),
                lit: true,
                host: Some("frame"),
                clips: &[LineClip {
                    key: "frame",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M7 15L10 12L7 9",
                key: "chev",
                part: Some("#2"),
                lit: true,
                host: Some("frame"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                key: "frame",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M15 6L15 18",
                key: "v",
                part: Some("#1"),
                host: Some("frame"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M7 15L10 12L7 9",
                key: "chev",
                part: Some("#2"),
                host: Some("frame"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const PANEL_RIGHT_OPEN: LineIconDef = LineIconDef {
    name: "panel-right-open",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["v"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::From(FromSpec {
                delay_ms: 0.0,
                by_group: false,
                stagger_ms: 80.0,
                freq_hz: 2.2,
                damping: 0.55,
                translate_x: Some(4.0),
                translate_y: None,
                rotate_deg: None,
                scale: None,
                scale_x: None,
                scale_y: None,
                geom_scale_x: None,
                geom_scale_y: None,
                opacity: None,
            }),
        },
        FxSpec {
            target: FxTarget::Groups(&[&["chev"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_x: &[-1.2, 0.2],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                key: "frame",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M15 5L15 19",
                key: "v",
                part: Some("#1"),
                lit: true,
                host: Some("frame"),
                clips: &[LineClip {
                    key: "frame",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M10 9L7 12L10 15",
                key: "chev",
                part: Some("#2"),
                lit: true,
                host: Some("frame"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                key: "frame",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M15 6L15 18",
                key: "v",
                part: Some("#1"),
                host: Some("frame"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M10 9L7 12L10 15",
                key: "chev",
                part: Some("#2"),
                host: Some("frame"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const PAUSE: LineIconDef = LineIconDef {
    name: "pause",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["p1"], &["p2"]]),
        origin: Some([12.0, 12.0]),
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            duration_ms: Some(420.0),
            by_group: true,
            scale_y: &[0.8],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M4 5.5C4 4.85 4 4.025 4.513 3.513C5.025 3 5.85 3 6.5 3L6.5 3C7.15 3 7.975 3 8.487 3.513C9 4.025 9 4.85 9 5.5L9 18.5C9 19.15 9 19.975 8.487 20.487C7.975 21 7.15 21 6.5 21L6.5 21C5.85 21 5.025 21 4.513 20.487C4 19.975 4 19.15 4 18.5Z",
                key: "p1",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M15 5.5C15 4.85 15 4.025 15.513 3.513C16.025 3 16.85 3 17.5 3L17.5 3C18.15 3 18.975 3 19.487 3.513C20 4.025 20 4.85 20 5.5L20 18.5C20 19.15 20 19.975 19.487 20.487C18.975 21 18.15 21 17.5 21L17.5 21C16.85 21 16.025 21 15.513 20.487C15 19.975 15 19.15 15 18.5Z",
                key: "p2",
                part: Some("#1"),
                tint: true,
                ..LineLayer::SHELL
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M4 5.5C4 4.85 4 4.025 4.513 3.513C5.025 3 5.85 3 6.5 3L6.5 3C7.15 3 7.975 3 8.487 3.513C9 4.025 9 4.85 9 5.5L9 18.5C9 19.15 9 19.975 8.487 20.487C7.975 21 7.15 21 6.5 21L6.5 21C5.85 21 5.025 21 4.513 20.487C4 19.975 4 19.15 4 18.5Z",
                key: "p1",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M15 5.5C15 4.85 15 4.025 15.513 3.513C16.025 3 16.85 3 17.5 3L17.5 3C18.15 3 18.975 3 19.487 3.513C20 4.025 20 4.85 20 5.5L20 18.5C20 19.15 20 19.975 19.487 20.487C18.975 21 18.15 21 17.5 21L17.5 21C16.85 21 16.025 21 15.513 20.487C15 19.975 15 19.15 15 18.5Z",
                key: "p2",
                part: Some("#1"),
                ..LineLayer::SHELL
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const PLAY: LineIconDef = LineIconDef {
    name: "play",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            duration_ms: Some(420.0),
            translate_x: &[1.2],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[LineLayer {
            path_data: "M5 9.331C5 5.686 5 3.795 6.405 3.007C7.811 2.219 9.424 3.206 12.533 5.108L16.897 7.777C19.746 9.52 21.28 10.458 21.28 12C21.28 13.542 19.746 14.48 16.897 16.223L12.533 18.892C9.424 20.794 7.811 21.781 6.405 20.993C5 20.205 5 18.314 5 14.669Z",
            key: "tri",
            part: Some("#0"),
            tint: true,
            ..LineLayer::SHELL
        }],
        fill: &[LineLayer {
            path_data: "M5 9.331C5 5.686 5 3.795 6.405 3.007C7.811 2.219 9.424 3.206 12.533 5.108L16.897 7.777C19.746 9.52 21.28 10.458 21.28 12C21.28 13.542 19.746 14.48 16.897 16.223L12.533 18.892C9.424 20.794 7.811 21.781 6.405 20.993C5 20.205 5 18.314 5 14.669Z",
            key: "tri",
            part: Some("#0"),
            ..LineLayer::SHELL
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const PLUS: LineIconDef = LineIconDef {
    name: "plus",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["plus"]]),
        origin: Some([12.0, 12.0]),
        origin_from_badge: false,
        kind: FxKind::Rotate {
            deg: 90.0,
            dip: 0.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[LineLayer {
            path_data: "M12 2L12 22M2 12L22 12",
            key: "plus",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        fill: &[LineLayer {
            path_data: "M12 2L12 22M2 12L22 12",
            key: "plus",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const REDO: LineIconDef = LineIconDef {
    name: "redo",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: Some([10.75, 15.15]),
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            rotate_deg: &[28.0, -4.0],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2.68 16.865A8.25 8.25 0 1 1 18.82 16.865",
                key: "arc",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M16.221 14.025L18.82 16.865L21.66 14.267",
                key: "head",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2.68 16.865A8.25 8.25 0 1 1 18.82 16.865",
                key: "arc",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M16.221 14.025L18.82 16.865L21.66 14.267",
                key: "head",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const REDO_2: LineIconDef = LineIconDef {
    name: "redo-2",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            translate_x: &[1.2, -0.25],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[LineLayer {
            path_data: "M21 9L9 9A6 6 0 0 0 9 21L14 21M15.5 3.5L21 9L15.5 14.5",
            key: "arrow",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        fill: &[LineLayer {
            path_data: "M21 9L9 9A6 6 0 0 0 9 21L14 21M15.5 3.5L21 9L15.5 14.5",
            key: "arrow",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const REPLACE: LineIconDef = LineIconDef {
    name: "replace",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["arrow"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Draw { stagger_ms: 150.0 },
        },
        FxSpec {
            target: FxTarget::Groups(&[&["box"]]),
            origin: Some([8.0, 17.0]),
            origin_from_badge: false,
            kind: FxKind::From(FromSpec {
                delay_ms: 300.0,
                by_group: false,
                stagger_ms: 80.0,
                freq_hz: 2.2,
                damping: 0.55,
                translate_x: None,
                translate_y: None,
                rotate_deg: None,
                scale: Some(0.55),
                scale_x: None,
                scale_y: None,
                geom_scale_x: None,
                geom_scale_y: None,
                opacity: None,
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M15 4.75A1.75 1.75 0 0 1 16.75 3M20.25 3A1.75 1.75 0 0 1 22 4.75M22 8.25A1.75 1.75 0 0 1 20.25 10M16.75 10A1.75 1.75 0 0 1 15 8.25",
                key: "found",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M4 15.7C4 14.585 4 13.879 4.439 13.439C4.879 13 5.585 13 6.7 13L9.3 13C10.415 13 11.121 13 11.561 13.439C12 13.879 12 14.585 12 15.7L12 18.3C12 19.415 12 20.121 11.561 20.561C11.121 21 10.415 21 9.3 21L6.7 21C5.585 21 4.879 21 4.439 20.561C4 20.121 4 19.415 4 18.3Z",
                key: "box",
                part: Some("#1"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M11.5 3H11A3 3 0 0 0 8 6V9.5M5 6.5L8 9.5L11 6.5",
                key: "arrow",
                part: Some("#2"),
                lit: true,
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M15 4.75A1.75 1.75 0 0 1 16.75 3M20.25 3A1.75 1.75 0 0 1 22 4.75M22 8.25A1.75 1.75 0 0 1 20.25 10M16.75 10A1.75 1.75 0 0 1 15 8.25",
                key: "found",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M4 15.7C4 14.585 4 13.879 4.439 13.439C4.879 13 5.585 13 6.7 13L9.3 13C10.415 13 11.121 13 11.561 13.439C12 13.879 12 14.585 12 15.7L12 18.3C12 19.415 12 20.121 11.561 20.561C11.121 21 10.415 21 9.3 21L6.7 21C5.585 21 4.879 21 4.439 20.561C4 20.121 4 19.415 4 18.3Z",
                key: "box",
                part: Some("#1"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M11.5 3H11A3 3 0 0 0 8 6V9.5M5 6.5L8 9.5L11 6.5",
                key: "arrow",
                part: Some("#2"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const ROTATE_CW: LineIconDef = LineIconDef {
    name: "rotate-cw",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Rotate {
            deg: 360.0,
            dip: 0.07,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M18.985 8.785A8.25 8.25 0 1 1 16.482 5.992",
                key: "arc",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M15.2 2.362L16.482 5.992L12.852 7.274",
                key: "head",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M18.985 8.785A8.25 8.25 0 1 1 16.482 5.992",
                key: "arc",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M15.2 2.362L16.482 5.992L12.852 7.274",
                key: "head",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[LineArea {
            key: "arc",
            path_data: "M3.5 12.75A8.25 8.25 0 1 1 20 12.75A8.25 8.25 0 1 1 3.5 12.75Z",
            transform: None,
        }],
    }],
};

const SEARCH: LineIconDef = LineIconDef {
    name: "search",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Orbit {
            turns: 1.0,
            radius: 0.9,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2.5 11A8.5 8.5 0 1 1 19.5 11A8.5 8.5 0 1 1 2.5 11Z",
                key: "lens",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M17.01 17.01L21 21",
                key: "handle",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2.5 11A8.5 8.5 0 1 1 19.5 11A8.5 8.5 0 1 1 2.5 11Z",
                key: "lens",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M17.01 17.01L21 21",
                key: "handle",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const SETTINGS: LineIconDef = LineIconDef {
    name: "settings",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Rotate {
            deg: 90.0,
            dip: 0.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M9.191 5.218C9.063 5.271 8.933 5.146 8.981 5.016L9.716 3.034C9.819 2.758 9.954 2.394 10.237 2.197C10.52 2 10.909 2 11.203 2L12.797 2C13.091 2 13.48 2 13.763 2.197C14.046 2.394 14.181 2.758 14.284 3.034L15.019 5.016C15.067 5.146 14.937 5.271 14.809 5.218L14.809 5.218C14.681 5.165 14.678 4.985 14.804 4.927L16.725 4.045C16.992 3.923 17.346 3.761 17.685 3.822C18.025 3.883 18.3 4.157 18.507 4.365L19.635 5.493C19.843 5.7 20.117 5.975 20.178 6.315C20.239 6.654 20.077 7.008 19.955 7.275L19.073 9.196C19.015 9.322 18.835 9.319 18.782 9.191L18.782 9.191C18.729 9.063 18.854 8.933 18.984 8.981L20.966 9.716C21.242 9.819 21.606 9.954 21.803 10.237C22 10.52 22 10.909 22 11.203L22 12.797C22 13.091 22 13.48 21.803 13.763C21.606 14.046 21.242 14.181 20.966 14.284L18.984 15.019C18.854 15.067 18.729 14.937 18.782 14.809L18.782 14.809C18.835 14.681 19.015 14.678 19.073 14.804L19.955 16.725C20.077 16.992 20.239 17.346 20.178 17.685C20.117 18.025 19.843 18.3 19.635 18.507L18.507 19.635C18.3 19.843 18.025 20.117 17.685 20.178C17.346 20.239 16.992 20.077 16.725 19.955L14.804 19.073C14.678 19.015 14.681 18.835 14.809 18.782L14.809 18.782C14.937 18.729 15.067 18.854 15.019 18.984L14.284 20.966C14.181 21.242 14.046 21.606 13.763 21.803C13.48 22 13.091 22 12.797 22L11.203 22C10.909 22 10.52 22 10.237 21.803C9.954 21.606 9.819 21.242 9.716 20.966L8.981 18.984C8.933 18.854 9.063 18.729 9.191 18.782L9.191 18.782C9.319 18.835 9.322 19.015 9.196 19.073L7.275 19.955C7.008 20.077 6.654 20.239 6.315 20.178C5.975 20.117 5.7 19.843 5.493 19.635L4.365 18.507C4.157 18.3 3.883 18.025 3.822 17.685C3.761 17.346 3.923 16.992 4.045 16.725L4.927 14.804C4.985 14.678 5.165 14.681 5.218 14.809L5.218 14.809C5.271 14.937 5.146 15.067 5.016 15.019L3.034 14.284C2.758 14.181 2.394 14.046 2.197 13.763C2 13.48 2 13.091 2 12.797L2 11.203C2 10.909 2 10.52 2.197 10.237C2.394 9.954 2.758 9.819 3.034 9.716L5.016 8.981C5.146 8.933 5.271 9.063 5.218 9.191L5.218 9.191C5.165 9.319 4.985 9.322 4.927 9.196L4.045 7.275C3.923 7.008 3.761 6.654 3.822 6.315C3.883 5.975 4.157 5.7 4.365 5.493L5.493 4.365C5.7 4.157 5.975 3.883 6.315 3.822C6.654 3.761 7.008 3.923 7.275 4.045L9.196 4.927C9.322 4.985 9.319 5.165 9.191 5.218Z",
                key: "gear",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M9.125 12A2.875 2.875 0 1 1 14.875 12A2.875 2.875 0 1 1 9.125 12Z",
                key: "hole",
                part: Some("#1"),
                lit: true,
                host: Some("gear"),
                ..LineLayer::SHELL
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M9.191 5.218C9.063 5.271 8.933 5.146 8.981 5.016L9.716 3.034C9.819 2.758 9.954 2.394 10.237 2.197C10.52 2 10.909 2 11.203 2L12.797 2C13.091 2 13.48 2 13.763 2.197C14.046 2.394 14.181 2.758 14.284 3.034L15.019 5.016C15.067 5.146 14.937 5.271 14.809 5.218L14.809 5.218C14.681 5.165 14.678 4.985 14.804 4.927L16.725 4.045C16.992 3.923 17.346 3.761 17.685 3.822C18.025 3.883 18.3 4.157 18.507 4.365L19.635 5.493C19.843 5.7 20.117 5.975 20.178 6.315C20.239 6.654 20.077 7.008 19.955 7.275L19.073 9.196C19.015 9.322 18.835 9.319 18.782 9.191L18.782 9.191C18.729 9.063 18.854 8.933 18.984 8.981L20.966 9.716C21.242 9.819 21.606 9.954 21.803 10.237C22 10.52 22 10.909 22 11.203L22 12.797C22 13.091 22 13.48 21.803 13.763C21.606 14.046 21.242 14.181 20.966 14.284L18.984 15.019C18.854 15.067 18.729 14.937 18.782 14.809L18.782 14.809C18.835 14.681 19.015 14.678 19.073 14.804L19.955 16.725C20.077 16.992 20.239 17.346 20.178 17.685C20.117 18.025 19.843 18.3 19.635 18.507L18.507 19.635C18.3 19.843 18.025 20.117 17.685 20.178C17.346 20.239 16.992 20.077 16.725 19.955L14.804 19.073C14.678 19.015 14.681 18.835 14.809 18.782L14.809 18.782C14.937 18.729 15.067 18.854 15.019 18.984L14.284 20.966C14.181 21.242 14.046 21.606 13.763 21.803C13.48 22 13.091 22 12.797 22L11.203 22C10.909 22 10.52 22 10.237 21.803C9.954 21.606 9.819 21.242 9.716 20.966L8.981 18.984C8.933 18.854 9.063 18.729 9.191 18.782L9.191 18.782C9.319 18.835 9.322 19.015 9.196 19.073L7.275 19.955C7.008 20.077 6.654 20.239 6.315 20.178C5.975 20.117 5.7 19.843 5.493 19.635L4.365 18.507C4.157 18.3 3.883 18.025 3.822 17.685C3.761 17.346 3.923 16.992 4.045 16.725L4.927 14.804C4.985 14.678 5.165 14.681 5.218 14.809L5.218 14.809C5.271 14.937 5.146 15.067 5.016 15.019L3.034 14.284C2.758 14.181 2.394 14.046 2.197 13.763C2 13.48 2 13.091 2 12.797L2 11.203C2 10.909 2 10.52 2.197 10.237C2.394 9.954 2.758 9.819 3.034 9.716L5.016 8.981C5.146 8.933 5.271 9.063 5.218 9.191L5.218 9.191C5.165 9.319 4.985 9.322 4.927 9.196L4.045 7.275C3.923 7.008 3.761 6.654 3.822 6.315C3.883 5.975 4.157 5.7 4.365 5.493L5.493 4.365C5.7 4.157 5.975 3.883 6.315 3.822C6.654 3.761 7.008 3.923 7.275 4.045L9.196 4.927C9.322 4.985 9.319 5.165 9.191 5.218Z",
                key: "gear",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M9.125 12A2.875 2.875 0 1 1 14.875 12A2.875 2.875 0 1 1 9.125 12Z",
                key: "hole",
                part: Some("#1"),
                host: Some("gear"),
                ..LineLayer::SHELL
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const SIDEBAR: LineIconDef = LineIconDef {
    name: "sidebar",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["v"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            translate_x: &[-3.5, 0.3],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                key: "frame",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M9 5L9 19",
                key: "v",
                part: Some("#1"),
                lit: true,
                host: Some("frame"),
                clips: &[LineClip {
                    key: "frame",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                key: "frame",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M9 6L9 18",
                key: "v",
                part: Some("#1"),
                host: Some("frame"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const SIGNAL_HIGH: LineIconDef = LineIconDef {
    name: "signal-high",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["b0"], &["b1"], &["b2"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Variable {
            iterative: false,
            step_ms: 160.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M1 15.5C1 15.057 1 14.586 1.293 14.293C1.586 14 2.057 14 2.5 14L2.5 14C2.943 14 3.414 14 3.707 14.293C4 14.586 4 15.057 4 15.5L4 20.5C4 20.943 4 21.414 3.707 21.707C3.414 22 2.943 22 2.5 22L2.5 22C2.057 22 1.586 22 1.293 21.707C1 21.414 1 20.943 1 20.5Z",
                key: "b0",
                part: Some("#0"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M7 11.5C7 11.057 7 10.586 7.293 10.293C7.586 10 8.057 10 8.5 10L8.5 10C8.943 10 9.414 10 9.707 10.293C10 10.586 10 11.057 10 11.5L10 20.5C10 20.943 10 21.414 9.707 21.707C9.414 22 8.943 22 8.5 22L8.5 22C8.057 22 7.586 22 7.293 21.707C7 21.414 7 20.943 7 20.5Z",
                key: "b1",
                part: Some("#1"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M13 7.5C13 7.057 13 6.586 13.293 6.293C13.586 6 14.057 6 14.5 6L14.5 6C14.943 6 15.414 6 15.707 6.293C16 6.586 16 7.057 16 7.5L16 20.5C16 20.943 16 21.414 15.707 21.707C15.414 22 14.943 22 14.5 22L14.5 22C14.057 22 13.586 22 13.293 21.707C13 21.414 13 20.943 13 20.5Z",
                key: "b2",
                part: Some("#2"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M19 20.5C19 20.057 19 19.586 19.293 19.293C19.586 19 20.057 19 20.5 19L20.5 19C20.943 19 21.414 19 21.707 19.293C22 19.586 22 20.057 22 20.5L22 20.5C22 20.943 22 21.414 21.707 21.707C21.414 22 20.943 22 20.5 22L20.5 22C20.057 22 19.586 22 19.293 21.707C19 21.414 19 20.943 19 20.5Z",
                key: "b3",
                part: Some("#3"),
                lit: true,
                ..LineLayer::SOLID
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M1 15.5C1 15.057 1 14.586 1.293 14.293C1.586 14 2.057 14 2.5 14L2.5 14C2.943 14 3.414 14 3.707 14.293C4 14.586 4 15.057 4 15.5L4 20.5C4 20.943 4 21.414 3.707 21.707C3.414 22 2.943 22 2.5 22L2.5 22C2.057 22 1.586 22 1.293 21.707C1 21.414 1 20.943 1 20.5Z",
                key: "b0",
                part: Some("#0"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M7 11.5C7 11.057 7 10.586 7.293 10.293C7.586 10 8.057 10 8.5 10L8.5 10C8.943 10 9.414 10 9.707 10.293C10 10.586 10 11.057 10 11.5L10 20.5C10 20.943 10 21.414 9.707 21.707C9.414 22 8.943 22 8.5 22L8.5 22C8.057 22 7.586 22 7.293 21.707C7 21.414 7 20.943 7 20.5Z",
                key: "b1",
                part: Some("#1"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M13 7.5C13 7.057 13 6.586 13.293 6.293C13.586 6 14.057 6 14.5 6L14.5 6C14.943 6 15.414 6 15.707 6.293C16 6.586 16 7.057 16 7.5L16 20.5C16 20.943 16 21.414 15.707 21.707C15.414 22 14.943 22 14.5 22L14.5 22C14.057 22 13.586 22 13.293 21.707C13 21.414 13 20.943 13 20.5Z",
                key: "b2",
                part: Some("#2"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M19 20.5C19 20.057 19 19.586 19.293 19.293C19.586 19 20.057 19 20.5 19L20.5 19C20.943 19 21.414 19 21.707 19.293C22 19.586 22 20.057 22 20.5L22 20.5C22 20.943 22 21.414 21.707 21.707C21.414 22 20.943 22 20.5 22L20.5 22C20.057 22 19.586 22 19.293 21.707C19 21.414 19 20.943 19 20.5Z",
                key: "b3",
                part: Some("#3"),
                ..LineLayer::SOLID
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const SIGNAL_LOW: LineIconDef = LineIconDef {
    name: "signal-low",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["b0"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Variable {
            iterative: true,
            step_ms: 160.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M1 15.5C1 15.057 1 14.586 1.293 14.293C1.586 14 2.057 14 2.5 14L2.5 14C2.943 14 3.414 14 3.707 14.293C4 14.586 4 15.057 4 15.5L4 20.5C4 20.943 4 21.414 3.707 21.707C3.414 22 2.943 22 2.5 22L2.5 22C2.057 22 1.586 22 1.293 21.707C1 21.414 1 20.943 1 20.5Z",
                key: "b0",
                part: Some("#0"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M7 20.5C7 20.057 7 19.586 7.293 19.293C7.586 19 8.057 19 8.5 19L8.5 19C8.943 19 9.414 19 9.707 19.293C10 19.586 10 20.057 10 20.5L10 20.5C10 20.943 10 21.414 9.707 21.707C9.414 22 8.943 22 8.5 22L8.5 22C8.057 22 7.586 22 7.293 21.707C7 21.414 7 20.943 7 20.5Z",
                key: "b1",
                part: Some("#1"),
                lit: true,
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M13 20.5C13 20.057 13 19.586 13.293 19.293C13.586 19 14.057 19 14.5 19L14.5 19C14.943 19 15.414 19 15.707 19.293C16 19.586 16 20.057 16 20.5L16 20.5C16 20.943 16 21.414 15.707 21.707C15.414 22 14.943 22 14.5 22L14.5 22C14.057 22 13.586 22 13.293 21.707C13 21.414 13 20.943 13 20.5Z",
                key: "b2",
                part: Some("#2"),
                lit: true,
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M19 20.5C19 20.057 19 19.586 19.293 19.293C19.586 19 20.057 19 20.5 19L20.5 19C20.943 19 21.414 19 21.707 19.293C22 19.586 22 20.057 22 20.5L22 20.5C22 20.943 22 21.414 21.707 21.707C21.414 22 20.943 22 20.5 22L20.5 22C20.057 22 19.586 22 19.293 21.707C19 21.414 19 20.943 19 20.5Z",
                key: "b3",
                part: Some("#3"),
                lit: true,
                ..LineLayer::SOLID
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M1 15.5C1 15.057 1 14.586 1.293 14.293C1.586 14 2.057 14 2.5 14L2.5 14C2.943 14 3.414 14 3.707 14.293C4 14.586 4 15.057 4 15.5L4 20.5C4 20.943 4 21.414 3.707 21.707C3.414 22 2.943 22 2.5 22L2.5 22C2.057 22 1.586 22 1.293 21.707C1 21.414 1 20.943 1 20.5Z",
                key: "b0",
                part: Some("#0"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M7 20.5C7 20.057 7 19.586 7.293 19.293C7.586 19 8.057 19 8.5 19L8.5 19C8.943 19 9.414 19 9.707 19.293C10 19.586 10 20.057 10 20.5L10 20.5C10 20.943 10 21.414 9.707 21.707C9.414 22 8.943 22 8.5 22L8.5 22C8.057 22 7.586 22 7.293 21.707C7 21.414 7 20.943 7 20.5Z",
                key: "b1",
                part: Some("#1"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M13 20.5C13 20.057 13 19.586 13.293 19.293C13.586 19 14.057 19 14.5 19L14.5 19C14.943 19 15.414 19 15.707 19.293C16 19.586 16 20.057 16 20.5L16 20.5C16 20.943 16 21.414 15.707 21.707C15.414 22 14.943 22 14.5 22L14.5 22C14.057 22 13.586 22 13.293 21.707C13 21.414 13 20.943 13 20.5Z",
                key: "b2",
                part: Some("#2"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M19 20.5C19 20.057 19 19.586 19.293 19.293C19.586 19 20.057 19 20.5 19L20.5 19C20.943 19 21.414 19 21.707 19.293C22 19.586 22 20.057 22 20.5L22 20.5C22 20.943 22 21.414 21.707 21.707C21.414 22 20.943 22 20.5 22L20.5 22C20.057 22 19.586 22 19.293 21.707C19 21.414 19 20.943 19 20.5Z",
                key: "b3",
                part: Some("#3"),
                ..LineLayer::SOLID
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const SIGNAL_MEDIUM: LineIconDef = LineIconDef {
    name: "signal-medium",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["b0"], &["b1"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Variable {
            iterative: false,
            step_ms: 160.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M1 15.5C1 15.057 1 14.586 1.293 14.293C1.586 14 2.057 14 2.5 14L2.5 14C2.943 14 3.414 14 3.707 14.293C4 14.586 4 15.057 4 15.5L4 20.5C4 20.943 4 21.414 3.707 21.707C3.414 22 2.943 22 2.5 22L2.5 22C2.057 22 1.586 22 1.293 21.707C1 21.414 1 20.943 1 20.5Z",
                key: "b0",
                part: Some("#0"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M7 11.5C7 11.057 7 10.586 7.293 10.293C7.586 10 8.057 10 8.5 10L8.5 10C8.943 10 9.414 10 9.707 10.293C10 10.586 10 11.057 10 11.5L10 20.5C10 20.943 10 21.414 9.707 21.707C9.414 22 8.943 22 8.5 22L8.5 22C8.057 22 7.586 22 7.293 21.707C7 21.414 7 20.943 7 20.5Z",
                key: "b1",
                part: Some("#1"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M13 20.5C13 20.057 13 19.586 13.293 19.293C13.586 19 14.057 19 14.5 19L14.5 19C14.943 19 15.414 19 15.707 19.293C16 19.586 16 20.057 16 20.5L16 20.5C16 20.943 16 21.414 15.707 21.707C15.414 22 14.943 22 14.5 22L14.5 22C14.057 22 13.586 22 13.293 21.707C13 21.414 13 20.943 13 20.5Z",
                key: "b2",
                part: Some("#2"),
                lit: true,
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M19 20.5C19 20.057 19 19.586 19.293 19.293C19.586 19 20.057 19 20.5 19L20.5 19C20.943 19 21.414 19 21.707 19.293C22 19.586 22 20.057 22 20.5L22 20.5C22 20.943 22 21.414 21.707 21.707C21.414 22 20.943 22 20.5 22L20.5 22C20.057 22 19.586 22 19.293 21.707C19 21.414 19 20.943 19 20.5Z",
                key: "b3",
                part: Some("#3"),
                lit: true,
                ..LineLayer::SOLID
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M1 15.5C1 15.057 1 14.586 1.293 14.293C1.586 14 2.057 14 2.5 14L2.5 14C2.943 14 3.414 14 3.707 14.293C4 14.586 4 15.057 4 15.5L4 20.5C4 20.943 4 21.414 3.707 21.707C3.414 22 2.943 22 2.5 22L2.5 22C2.057 22 1.586 22 1.293 21.707C1 21.414 1 20.943 1 20.5Z",
                key: "b0",
                part: Some("#0"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M7 11.5C7 11.057 7 10.586 7.293 10.293C7.586 10 8.057 10 8.5 10L8.5 10C8.943 10 9.414 10 9.707 10.293C10 10.586 10 11.057 10 11.5L10 20.5C10 20.943 10 21.414 9.707 21.707C9.414 22 8.943 22 8.5 22L8.5 22C8.057 22 7.586 22 7.293 21.707C7 21.414 7 20.943 7 20.5Z",
                key: "b1",
                part: Some("#1"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M13 20.5C13 20.057 13 19.586 13.293 19.293C13.586 19 14.057 19 14.5 19L14.5 19C14.943 19 15.414 19 15.707 19.293C16 19.586 16 20.057 16 20.5L16 20.5C16 20.943 16 21.414 15.707 21.707C15.414 22 14.943 22 14.5 22L14.5 22C14.057 22 13.586 22 13.293 21.707C13 21.414 13 20.943 13 20.5Z",
                key: "b2",
                part: Some("#2"),
                ..LineLayer::SOLID
            },
            LineLayer {
                path_data: "M19 20.5C19 20.057 19 19.586 19.293 19.293C19.586 19 20.057 19 20.5 19L20.5 19C20.943 19 21.414 19 21.707 19.293C22 19.586 22 20.057 22 20.5L22 20.5C22 20.943 22 21.414 21.707 21.707C21.414 22 20.943 22 20.5 22L20.5 22C20.057 22 19.586 22 19.293 21.707C19 21.414 19 20.943 19 20.5Z",
                key: "b3",
                part: Some("#3"),
                ..LineLayer::SOLID
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const SLIDERS: LineIconDef = LineIconDef {
    name: "sliders",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["k1"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_x: &[-8.6, -8.6, 0.0],
                ..KeysSpec::DEFAULT
            }),
        },
        FxSpec {
            target: FxTarget::Groups(&[&["k2"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_x: &[8.6, 8.6, 0.0],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M3 6L21 6",
                key: "t1",
                part: Some("#0"),
                lit: true,
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M3 18L21 18",
                key: "t2",
                part: Some("#1"),
                lit: true,
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M13.5 6A3 3 0 1 1 19.5 6A3 3 0 1 1 13.5 6Z",
                key: "k1",
                part: Some("#2"),
                tint: true,
                occ: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M4.5 18A3 3 0 1 1 10.5 18A3 3 0 1 1 4.5 18Z",
                key: "k2",
                part: Some("#3"),
                tint: true,
                occ: true,
                ..LineLayer::SHELL
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M3 6L21 6",
                key: "t1",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M3 18L21 18",
                key: "t2",
                part: Some("#1"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M13.5 6A3 3 0 1 1 19.5 6A3 3 0 1 1 13.5 6Z",
                key: "k1",
                part: Some("#2"),
                occ: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M4.5 18A3 3 0 1 1 10.5 18A3 3 0 1 1 4.5 18Z",
                key: "k2",
                part: Some("#3"),
                occ: true,
                ..LineLayer::SHELL
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const SQUARE: LineIconDef = LineIconDef {
    name: "square",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Rotate {
            deg: 90.0,
            dip: 0.08,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[LineLayer {
            path_data: "M3 10.2C3 7.228 3 5.343 4.172 4.172C5.343 3 7.228 3 10.2 3L13.8 3C16.772 3 18.657 3 19.828 4.172C21 5.343 21 7.228 21 10.2L21 13.8C21 16.772 21 18.657 19.828 19.828C18.657 21 16.772 21 13.8 21L10.2 21C7.228 21 5.343 21 4.172 19.828C3 18.657 3 16.772 3 13.8Z",
            key: "shape",
            part: Some("#0"),
            tint: true,
            ..LineLayer::SHELL
        }],
        fill: &[LineLayer {
            path_data: "M3 10.2C3 7.228 3 5.343 4.172 4.172C5.343 3 7.228 3 10.2 3L13.8 3C16.772 3 18.657 3 19.828 4.172C21 5.343 21 7.228 21 10.2L21 13.8C21 16.772 21 18.657 19.828 19.828C18.657 21 16.772 21 13.8 21L10.2 21C7.228 21 5.343 21 4.172 19.828C3 18.657 3 16.772 3 13.8Z",
            key: "shape",
            part: Some("#0"),
            ..LineLayer::SHELL
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const SQUARE_TERMINAL: LineIconDef = LineIconDef {
    name: "square-terminal",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["cursor"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            duration_ms: Some(720.0),
            opacity: &[0.0, 1.0, 0.0, 1.0],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M3 10.2C3 7.228 3 5.343 4.172 4.172C5.343 3 7.228 3 10.2 3L13.8 3C16.772 3 18.657 3 19.828 4.172C21 5.343 21 7.228 21 10.2L21 13.8C21 16.772 21 18.657 19.828 19.828C18.657 21 16.772 21 13.8 21L10.2 21C7.228 21 5.343 21 4.172 19.828C3 18.657 3 16.772 3 13.8Z",
                key: "window",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M7 8L11 12L7 16",
                key: "prompt",
                part: Some("#1"),
                lit: true,
                host: Some("window"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M13.5 16L17 16",
                key: "cursor",
                part: Some("#2"),
                lit: true,
                host: Some("window"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M3 10.2C3 7.228 3 5.343 4.172 4.172C5.343 3 7.228 3 10.2 3L13.8 3C16.772 3 18.657 3 19.828 4.172C21 5.343 21 7.228 21 10.2L21 13.8C21 16.772 21 18.657 19.828 19.828C18.657 21 16.772 21 13.8 21L10.2 21C7.228 21 5.343 21 4.172 19.828C3 18.657 3 16.772 3 13.8Z",
                key: "window",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M6.927 8L10.927 12L6.927 16",
                key: "prompt",
                part: Some("#1"),
                host: Some("window"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M13.573 16L17 16",
                key: "cursor",
                part: Some("#2"),
                host: Some("window"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const STAR: LineIconDef = LineIconDef {
    name: "star",
    effects: &[
        FxSpec {
            target: FxTarget::All,
            origin: Some([12.0, 12.3]),
            origin_from_badge: false,
            kind: FxKind::Rotate {
                deg: 72.0,
                dip: 0.0,
            },
        },
        FxSpec {
            target: FxTarget::All,
            origin: Some([12.0, 12.3]),
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                scale: &[0.84, 1.04],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[LineLayer {
            path_data: "M10.224 4.238C10.957 2.753 11.316 2.026 12 2.026C12.684 2.026 13.043 2.753 13.776 4.238L15.05 6.82C15.205 7.135 15.316 7.358 15.495 7.489C15.675 7.62 15.922 7.655 16.27 7.706L19.119 8.12C20.758 8.358 21.56 8.475 21.771 9.125C21.983 9.775 21.402 10.341 20.216 11.497L18.154 13.507C17.903 13.752 17.724 13.926 17.656 14.138C17.587 14.349 17.629 14.594 17.688 14.941L18.175 17.779C18.455 19.411 18.592 20.21 18.039 20.612C17.486 21.014 16.768 20.637 15.302 19.866L12.754 18.526C12.443 18.363 12.222 18.247 12 18.247C11.778 18.247 11.557 18.363 11.246 18.526L8.698 19.866C7.232 20.637 6.514 21.014 5.961 20.612C5.408 20.21 5.545 19.411 5.825 17.779L6.312 14.941C6.371 14.594 6.413 14.349 6.344 14.138C6.276 13.926 6.097 13.752 5.846 13.507L3.784 11.497C2.598 10.341 2.017 9.775 2.229 9.125C2.44 8.475 3.242 8.358 4.881 8.12L7.73 7.706C8.078 7.655 8.325 7.62 8.505 7.489C8.684 7.358 8.795 7.135 8.95 6.82Z",
            key: "star",
            part: Some("#0"),
            tint: true,
            ..LineLayer::SHELL
        }],
        fill: &[LineLayer {
            path_data: "M10.224 4.238C10.957 2.753 11.316 2.026 12 2.026C12.684 2.026 13.043 2.753 13.776 4.238L15.05 6.82C15.205 7.135 15.316 7.358 15.495 7.489C15.675 7.62 15.922 7.655 16.27 7.706L19.119 8.12C20.758 8.358 21.56 8.475 21.771 9.125C21.983 9.775 21.402 10.341 20.216 11.497L18.154 13.507C17.903 13.752 17.724 13.926 17.656 14.138C17.587 14.349 17.629 14.594 17.688 14.941L18.175 17.779C18.455 19.411 18.592 20.21 18.039 20.612C17.486 21.014 16.768 20.637 15.302 19.866L12.754 18.526C12.443 18.363 12.222 18.247 12 18.247C11.778 18.247 11.557 18.363 11.246 18.526L8.698 19.866C7.232 20.637 6.514 21.014 5.961 20.612C5.408 20.21 5.545 19.411 5.825 17.779L6.312 14.941C6.371 14.594 6.413 14.349 6.344 14.138C6.276 13.926 6.097 13.752 5.846 13.507L3.784 11.497C2.598 10.341 2.017 9.775 2.229 9.125C2.44 8.475 3.242 8.358 4.881 8.12L7.73 7.706C8.078 7.655 8.325 7.62 8.505 7.489C8.684 7.358 8.795 7.135 8.95 6.82Z",
            key: "star",
            part: Some("#0"),
            ..LineLayer::SHELL
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const STAR_OFF: LineIconDef = LineIconDef {
    name: "star-off",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["slash"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Draw { stagger_ms: 150.0 },
        },
        FxSpec {
            target: FxTarget::Groups(&[&["star"]]),
            origin: Some([12.0, 12.3]),
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                duration_ms: Some(240.0),
                scale: &[0.86],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M18.278 18.388C18.479 19.617 18.518 20.264 18.039 20.612C17.486 21.014 16.768 20.637 15.302 19.866L12.754 18.526C12.443 18.363 12.222 18.247 12 18.247C11.778 18.247 11.557 18.363 11.246 18.526L8.698 19.866C7.232 20.637 6.514 21.014 5.961 20.612C5.408 20.21 5.545 19.411 5.825 17.779L6.312 14.941C6.371 14.594 6.413 14.349 6.344 14.138C6.276 13.926 6.097 13.752 5.846 13.507L3.784 11.497C2.598 10.341 2.017 9.775 2.229 9.125C2.44 8.475 3.242 8.358 4.881 8.12M10.224 4.238C10.957 2.753 11.316 2.026 12 2.026C12.684 2.026 13.043 2.753 13.776 4.238L15.05 6.82C15.205 7.135 15.316 7.358 15.495 7.489C15.675 7.62 15.922 7.655 16.27 7.706L19.119 8.12C20.758 8.358 21.56 8.475 21.771 9.125C21.983 9.775 21.402 10.341 20.216 11.497L18.154 13.507",
                key: "star",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M4.307 4.307L19.693 19.693",
                key: "slash",
                part: Some("slash"),
                cut_stroke: Some(LineCut {
                    path_data: "M4.219 2.981L21.019 19.781",
                    width: 3.75,
                }),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M10.224 4.238C10.957 2.753 11.316 2.026 12 2.026C12.684 2.026 13.043 2.753 13.776 4.238L15.05 6.82C15.205 7.135 15.316 7.358 15.495 7.489C15.675 7.62 15.922 7.655 16.27 7.706L19.119 8.12C20.758 8.358 21.56 8.475 21.771 9.125C21.983 9.775 21.402 10.341 20.216 11.497L18.154 13.507C17.903 13.752 17.724 13.926 17.656 14.138C17.587 14.349 17.629 14.594 17.688 14.941L18.175 17.779C18.455 19.411 18.592 20.21 18.039 20.612C17.486 21.014 16.768 20.637 15.302 19.866L12.754 18.526C12.443 18.363 12.222 18.247 12 18.247C11.778 18.247 11.557 18.363 11.246 18.526L8.698 19.866C7.232 20.637 6.514 21.014 5.961 20.612C5.408 20.21 5.545 19.411 5.825 17.779L6.312 14.941C6.371 14.594 6.413 14.349 6.344 14.138C6.276 13.926 6.097 13.752 5.846 13.507L3.784 11.497C2.598 10.341 2.017 9.775 2.229 9.125C2.44 8.475 3.242 8.358 4.881 8.12L7.73 7.706C8.078 7.655 8.325 7.62 8.505 7.489C8.684 7.358 8.795 7.135 8.95 6.82Z",
                key: "star",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M4.307 4.307L19.693 19.693",
                key: "slash",
                part: Some("slash"),
                cut_stroke: Some(LineCut {
                    path_data: "M4.219 2.981L21.019 19.781",
                    width: 3.75,
                }),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const SUN: LineIconDef = LineIconDef {
    name: "sun",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["rays"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Rotate {
                deg: 45.0,
                dip: 0.0,
            },
        },
        FxSpec {
            target: FxTarget::Groups(&[&["core"]]),
            origin: Some([12.0, 12.0]),
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                scale: &[0.86, 1.0],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M7.9 12A4.1 4.1 0 1 1 16.1 12A4.1 4.1 0 1 1 7.9 12Z",
                key: "core",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M20.85 12L22 12M18.258 18.258L19.071 19.071M12 20.85L12 22M5.742 18.258L4.929 19.071M3.15 12L2 12M5.742 5.742L4.929 4.929M12 3.15L12 2M18.258 5.742L19.071 4.929",
                key: "rays",
                part: Some("#1"),
                lit: true,
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M7.9 12A4.1 4.1 0 1 1 16.1 12A4.1 4.1 0 1 1 7.9 12Z",
                key: "core",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M20.85 12L22 12M18.258 18.258L19.071 19.071M12 20.85L12 22M5.742 18.258L4.929 19.071M3.15 12L2 12M5.742 5.742L4.929 4.929M12 3.15L12 2M18.258 5.742L19.071 4.929",
                key: "rays",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const TABLE: LineIconDef = LineIconDef {
    name: "table",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["r1"], &["r2"], &["c1"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Draw { stagger_ms: 150.0 },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M3 10.2C3 7.228 3 5.343 4.172 4.172C5.343 3 7.228 3 10.2 3L13.8 3C16.772 3 18.657 3 19.828 4.172C21 5.343 21 7.228 21 10.2L21 13.8C21 16.772 21 18.657 19.828 19.828C18.657 21 16.772 21 13.8 21L10.2 21C7.228 21 5.343 21 4.172 19.828C3 18.657 3 16.772 3 13.8Z",
                key: "frame",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M3 9L21 9",
                key: "r1",
                part: Some("#1"),
                lit: true,
                host: Some("frame"),
                clips: &[LineClip {
                    key: "frame",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M3 15L21 15",
                key: "r2",
                part: Some("#2"),
                lit: true,
                host: Some("frame"),
                clips: &[LineClip {
                    key: "frame",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M12 3L12 21",
                key: "c1",
                part: Some("#3"),
                lit: true,
                host: Some("frame"),
                clips: &[LineClip {
                    key: "frame",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M3 10.2C3 7.228 3 5.343 4.172 4.172C5.343 3 7.228 3 10.2 3L13.8 3C16.772 3 18.657 3 19.828 4.172C21 5.343 21 7.228 21 10.2L21 13.8C21 16.772 21 18.657 19.828 19.828C18.657 21 16.772 21 13.8 21L10.2 21C7.228 21 5.343 21 4.172 19.828C3 18.657 3 16.772 3 13.8Z",
                key: "frame",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M5.05 9L18.95 9",
                key: "r1",
                part: Some("#1"),
                host: Some("frame"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M5.05 15L18.95 15",
                key: "r2",
                part: Some("#2"),
                host: Some("frame"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M12 5L12 19",
                key: "c1",
                part: Some("#3"),
                host: Some("frame"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const TEXT_SIZE: LineIconDef = LineIconDef {
    name: "text-size",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["small"]]),
        origin: Some([2.0, 22.0]),
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            duration_ms: Some(300.0),
            scale: &[1.3],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M3 11L9 11M6 11L6 21",
                key: "small",
                part: Some("#0"),
                lit: true,
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M11 6V3H21V6M16 3L16 21M13.5 21L18.5 21",
                key: "big",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M3 11L9 11M6 11L6 21",
                key: "small",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M11 6V3H21V6M16 3L16 21M13.5 21L18.5 21",
                key: "big",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const THUMBS_DOWN: LineIconDef = LineIconDef {
    name: "thumbs-down",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: Some([12.0, 3.0]),
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            translate_y: &[1.0, -0.3],
            rotate_deg: &[5.0, -2.0],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M3 13.02C3 13.837 3 14.356 3.322 14.678C3.644 15 4.163 15 4.98 15L6.773 15C7.279 15 7.631 15 7.898 15.165C8.164 15.33 8.321 15.646 8.546 16.099L10.522 20.079C10.683 20.402 11.103 21.25 11.878 21.563C12.652 21.876 13.544 21.559 13.884 21.438L13.884 21.438C14.11 21.358 14.717 21.143 15.022 20.661C15.327 20.179 15.262 19.538 15.237 19.3L14.961 16.586C14.895 15.931 14.854 15.527 15.092 15.264C15.33 15 15.736 15 16.394 15L16.768 15C18.701 15 19.87 15 20.529 14.221C21.188 13.442 20.994 12.289 20.674 10.383L20.156 7.303C19.926 5.94 19.775 5.041 19.16 4.52C18.545 4 17.633 4 16.25 4L4.98 4C4.163 4 3.644 4 3.322 4.322C3 4.644 3 5.163 3 5.98Z",
                key: "hand",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M8 15L8 4",
                key: "seam",
                part: Some("#1"),
                lit: true,
                host: Some("hand"),
                clips: &[LineClip {
                    key: "hand",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M3 13.02C3 13.837 3 14.356 3.322 14.678C3.644 15 4.163 15 4.98 15L6.773 15C7.279 15 7.631 15 7.898 15.165C8.164 15.33 8.321 15.646 8.546 16.099L10.522 20.079C10.683 20.402 11.103 21.25 11.878 21.563C12.652 21.876 13.544 21.559 13.884 21.438L13.884 21.438C14.11 21.358 14.717 21.143 15.022 20.661C15.327 20.179 15.262 19.538 15.237 19.3L14.961 16.586C14.895 15.931 14.854 15.527 15.092 15.264C15.33 15 15.736 15 16.394 15L16.768 15C18.701 15 19.87 15 20.529 14.221C21.188 13.442 20.994 12.289 20.674 10.383L20.156 7.303C19.926 5.94 19.775 5.041 19.16 4.52C18.545 4 17.633 4 16.25 4L4.98 4C4.163 4 3.644 4 3.322 4.322C3 4.644 3 5.163 3 5.98Z",
                key: "hand",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M8 13.05L8 6",
                key: "seam",
                part: Some("#1"),
                host: Some("hand"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const THUMBS_UP: LineIconDef = LineIconDef {
    name: "thumbs-up",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: Some([12.0, 21.0]),
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            translate_y: &[-1.0, 0.3],
            rotate_deg: &[-5.0, 2.0],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M3 10.98C3 10.163 3 9.644 3.322 9.322C3.644 9 4.163 9 4.98 9L6.773 9C7.279 9 7.631 9 7.898 8.835C8.164 8.67 8.321 8.354 8.546 7.901L10.522 3.921C10.683 3.598 11.103 2.75 11.878 2.437C12.652 2.124 13.544 2.441 13.884 2.562L13.884 2.562C14.11 2.642 14.717 2.857 15.022 3.339C15.327 3.821 15.262 4.462 15.237 4.7L14.961 7.414C14.895 8.069 14.854 8.473 15.092 8.736C15.33 9 15.736 9 16.394 9L16.768 9C18.701 9 19.87 9 20.529 9.779C21.188 10.558 20.994 11.711 20.674 13.617L20.156 16.697C19.926 18.06 19.775 18.959 19.16 19.48C18.545 20 17.633 20 16.25 20L4.98 20C4.163 20 3.644 20 3.322 19.678C3 19.356 3 18.837 3 18.02Z",
                key: "hand",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M8 9L8 20",
                key: "seam",
                part: Some("#1"),
                lit: true,
                host: Some("hand"),
                clips: &[LineClip {
                    key: "hand",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M3 10.98C3 10.163 3 9.644 3.322 9.322C3.644 9 4.163 9 4.98 9L6.773 9C7.279 9 7.631 9 7.898 8.835C8.164 8.67 8.321 8.354 8.546 7.901L10.522 3.921C10.683 3.598 11.103 2.75 11.878 2.437C12.652 2.124 13.544 2.441 13.884 2.562L13.884 2.562C14.11 2.642 14.717 2.857 15.022 3.339C15.327 3.821 15.262 4.462 15.237 4.7L14.961 7.414C14.895 8.069 14.854 8.473 15.092 8.736C15.33 9 15.736 9 16.394 9L16.768 9C18.701 9 19.87 9 20.529 9.779C21.188 10.558 20.994 11.711 20.674 13.617L20.156 16.697C19.926 18.06 19.775 18.959 19.16 19.48C18.545 20 17.633 20 16.25 20L4.98 20C4.163 20 3.644 20 3.322 19.678C3 19.356 3 18.837 3 18.02Z",
                key: "hand",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M8 10.95L8 18",
                key: "seam",
                part: Some("#1"),
                host: Some("hand"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const TRASH: LineIconDef = LineIconDef {
    name: "trash",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["lid"]]),
        origin: Some([20.5, 5.1]),
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            translate_y: &[-1.6, -1.3],
            rotate_deg: &[-12.0, -10.0],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M5 9V19.5A2.5 2.5 0 0 0 7.5 22H16.5A2.5 2.5 0 0 0 19 19.5V9",
                key: "can",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M10 12L10 18",
                key: "r1",
                part: Some("#1"),
                lit: true,
                host: Some("can"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M14 12L14 18",
                key: "r2",
                part: Some("#2"),
                lit: true,
                host: Some("can"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M9 5V3A1 1 0 0 1 10 2H14A1 1 0 0 1 15 3V5M4 5L20 5",
                key: "lid",
                part: Some("#3"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M5 9H19V19.5A2.5 2.5 0 0 1 16.5 22H7.5A2.5 2.5 0 0 1 5 19.5Z",
                key: "can",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M10 12L10 18",
                key: "r1",
                part: Some("#1"),
                host: Some("can"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M14 12L14 18",
                key: "r2",
                part: Some("#2"),
                host: Some("can"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M9 5V3A1 1 0 0 1 10 2H14A1 1 0 0 1 15 3V5M4 5L20 5",
                key: "lid",
                part: Some("#3"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[LineArea {
            key: "can",
            path_data: "M5 9H19V19.5A2.5 2.5 0 0 1 16.5 22H7.5A2.5 2.5 0 0 1 5 19.5Z",
            transform: None,
        }],
        accent_areas: &[],
    }],
};

const TRIANGLE_ALERT: LineIconDef = LineIconDef {
    name: "triangle-alert",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["stem", "dot"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Shake {
            amp_x: 0.8,
            duration_ms: 520.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M8.102 6.253C9.711 3.465 10.556 2 12 2C13.444 2 14.289 3.465 15.898 6.253L19.935 13.251C21.542 16.037 22.387 17.501 21.665 18.75C20.943 20 19.253 20 16.037 20L7.963 20C4.747 20 3.057 20 2.335 18.75C1.613 17.501 2.458 16.037 4.065 13.251Z",
                key: "tri",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M12 8L12 11.3",
                key: "stem",
                part: Some("#1"),
                lit: true,
                host: Some("tri"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M10.4 15.4A1.6 1.6 0 1 1 13.6 15.4A1.6 1.6 0 1 1 10.4 15.4Z",
                key: "dot",
                part: Some("#2"),
                lit: true,
                host: Some("tri"),
                ..LineLayer::SOLID
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M8.102 6.253C9.711 3.465 10.556 2 12 2C13.444 2 14.289 3.465 15.898 6.253L19.935 13.251C21.542 16.037 22.387 17.501 21.665 18.75C20.943 20 19.253 20 16.037 20L7.963 20C4.747 20 3.057 20 2.335 18.75C1.613 17.501 2.458 16.037 4.065 13.251Z",
                key: "tri",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M12 8L12 11.3",
                key: "stem",
                part: Some("#1"),
                host: Some("tri"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M10.4 15.9A1.6 1.6 0 1 1 13.6 15.9A1.6 1.6 0 1 1 10.4 15.9Z",
                key: "dot",
                part: Some("#2"),
                host: Some("tri"),
                ..LineLayer::SOLID
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const UNDO: LineIconDef = LineIconDef {
    name: "undo",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: Some([13.25, 15.15]),
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            rotate_deg: &[-28.0, 4.0],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M21.32 16.865A8.25 8.25 0 1 0 5.18 16.865",
                key: "arc",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M7.779 14.025L5.18 16.865L2.34 14.267",
                key: "head",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M21.32 16.865A8.25 8.25 0 1 0 5.18 16.865",
                key: "arc",
                part: Some("#0"),
                ..LineLayer::LINE
            },
            LineLayer {
                path_data: "M7.779 14.025L5.18 16.865L2.34 14.267",
                key: "head",
                part: Some("#1"),
                ..LineLayer::LINE
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const UNDO_2: LineIconDef = LineIconDef {
    name: "undo-2",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            translate_x: &[-1.2, 0.25],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[LineLayer {
            path_data: "M3 9L15 9A6 6 0 0 1 15 21L10 21M8.5 14.5L3 9L8.5 3.5",
            key: "arrow",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        fill: &[LineLayer {
            path_data: "M3 9L15 9A6 6 0 0 1 15 21L10 21M8.5 14.5L3 9L8.5 3.5",
            key: "arrow",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const USER: LineIconDef = LineIconDef {
    name: "user",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["head"], &["body"]]),
        origin: Some([12.0, 22.0]),
        origin_from_badge: false,
        kind: FxKind::Bounce {
            amp: 1.3,
            dir_down: false,
            by_group: true,
            stagger_ms: 90.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M7.6 7.1A4.4 4.4 0 1 1 16.4 7.1A4.4 4.4 0 1 1 7.6 7.1Z",
                key: "head",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M4 19.645C4 17.08 6.08 15 8.645 15L15.355 15C17.92 15 20 17.08 20 19.645L20 19.645C20 20.393 19.393 21 18.645 21L5.355 21C4.607 21 4 20.393 4 19.645Z",
                key: "body",
                part: Some("#1"),
                tint: true,
                ..LineLayer::SHELL
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M7.6 7.1A4.4 4.4 0 1 1 16.4 7.1A4.4 4.4 0 1 1 7.6 7.1Z",
                key: "head",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M4 19.645C4 17.08 6.08 15 8.645 15L15.355 15C17.92 15 20 17.08 20 19.645L20 19.645C20 20.393 19.393 21 18.645 21L5.355 21C4.607 21 4 20.393 4 19.645Z",
                key: "body",
                part: Some("#1"),
                ..LineLayer::SHELL
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const USER_ROUND: LineIconDef = LineIconDef {
    name: "user-round",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["head"]]),
        origin: Some([12.0, 12.5]),
        origin_from_badge: false,
        kind: FxKind::Bounce {
            amp: 1.1,
            dir_down: false,
            by_group: false,
            stagger_ms: 90.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[
            LineLayer {
                path_data: "M2 12A10 10 0 1 1 22 12A10 10 0 1 1 2 12Z",
                key: "ring",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M9.25 9.25A2.75 2.75 0 1 1 14.75 9.25A2.75 2.75 0 1 1 9.25 9.25Z",
                key: "head",
                part: Some("#1"),
                lit: true,
                tint: true,
                host: Some("ring"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M5.918 19.938A6.6 6.6 0 0 1 18.082 19.938",
                key: "body",
                part: Some("#2"),
                lit: true,
                host: Some("ring"),
                clips: &[LineClip {
                    key: "ring",
                    kind: ClipKind::In,
                    area: None,
                }],
                ..LineLayer::LINE
            },
        ],
        fill: &[
            LineLayer {
                path_data: "M2 12A10 10 0 1 1 22 12A10 10 0 1 1 2 12Z",
                key: "ring",
                part: Some("#0"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M9.25 9.15A2.75 2.75 0 1 1 14.75 9.15A2.75 2.75 0 1 1 9.25 9.15Z",
                key: "head",
                part: Some("#1"),
                host: Some("ring"),
                ..LineLayer::SHELL
            },
            LineLayer {
                path_data: "M6.4 22.5A5.6 5.6 0 1 1 17.6 22.5A5.6 5.6 0 1 1 6.4 22.5Z",
                key: "body",
                part: Some("#2"),
                host: Some("ring"),
                ..LineLayer::SHELL
            },
        ],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const X: LineIconDef = LineIconDef {
    name: "x",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["x"]]),
        origin: Some([12.0, 12.0]),
        origin_from_badge: false,
        kind: FxKind::Rotate {
            deg: 90.0,
            dip: 0.0,
        },
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[LineLayer {
            path_data: "M4 4L20 20M20 4L4 20",
            key: "x",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        fill: &[LineLayer {
            path_data: "M4 4L20 20M20 4L4 20",
            key: "x",
            part: Some("#0"),
            ..LineLayer::LINE
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};

const ZAP: LineIconDef = LineIconDef {
    name: "zap",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: Some([12.0, 12.0]),
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            duration_ms: Some(520.0),
            scale: &[1.05],
            opacity: &[0.15, 1.0, 0.15, 1.0],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[LineSnapshot {
        stroke: 2.0,
        outline: &[LineLayer {
            path_data: "M13.388 5.509C13.583 3.256 13.66 2.361 12.994 2.077C12.328 1.793 11.736 2.467 10.243 4.166L4.226 11.012C3.142 12.245 2.633 12.824 2.899 13.412C3.165 14 3.936 14 5.578 14L11 14L10.612 18.491C10.417 20.744 10.34 21.639 11.006 21.923C11.672 22.207 12.264 21.533 13.757 19.834L19.774 12.988C20.858 11.755 21.367 11.176 21.101 10.588C20.835 10 20.064 10 18.422 10L13 10Z",
            key: "bolt",
            part: Some("#0"),
            tint: true,
            ..LineLayer::SHELL
        }],
        fill: &[LineLayer {
            path_data: "M13.388 5.509C13.583 3.256 13.66 2.361 12.994 2.077C12.328 1.793 11.736 2.467 10.243 4.166L4.226 11.012C3.142 12.245 2.633 12.824 2.899 13.412C3.165 14 3.936 14 5.578 14L11 14L10.612 18.491C10.417 20.744 10.34 21.639 11.006 21.923C11.672 22.207 12.264 21.533 13.757 19.834L19.774 12.988C20.858 11.755 21.367 11.176 21.101 10.588C20.835 10 20.064 10 18.422 10L13 10Z",
            key: "bolt",
            part: Some("#0"),
            ..LineLayer::SHELL
        }],
        extra_areas: &[],
        accent_areas: &[],
    }],
};
