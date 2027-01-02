// [INPUT]: 依赖 cell_ui（palette、tokens、theme、Icon、Button、ButtonVariant、Switch、SwitchSize、Badge、BadgeVariant、Segmented、SegmentItem、Empty、EmptySize、SurfaceExt、TwExt、TwSurfaceExt、Look、Rounding）与 gpui_kit。
// [OUTPUT]: 提供 Verge 全站统一的 Cell 范式桥接层：iOS 同源 Hugeicons Stroke Rounded 路径映射（resolve_hugeicon_path）、Cell 语义色/延迟色映射、Cell 卡片与工具按钮工厂。
// [POS]: apps/verge 接入本地复制版 crates/cell-ui 的唯一架构接缝；确保零硬编码散色、零 Lucide/Kubai 图标回流，所有页面与组件共用同一套 Cell 桌面大端原语。
// [PROTOCOL]: 变更时更新此头部，然后检查 GEMINI.md

#![allow(dead_code)]

use std::rc::Rc;
use std::sync::Arc;

use cell_ui::palette as c;
use cell_ui::prelude::*;
use cell_ui::tokens::{icon as I, radius, role::line};
use gpui_kit::{
    AnyElement, App, ClickEvent, ElementId, Entity, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, ParentElement as _, Point, Pixels, SharedString,
    StatefulInteractiveElement as _, Styled as _, Svg, Window, div, prelude::FluentBuilder as _,
    px,
};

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

/// Cell semantic badge variant for proxy latency tiers (unified quiet badge grammar).
#[inline]
pub fn delay_badge_variant(delay_ms: u32) -> BadgeVariant {
    match delay_ms {
        0 => BadgeVariant::Danger,
        1..200 => BadgeVariant::Success,
        200..800 => BadgeVariant::Warning,
        _ => BadgeVariant::Tinted,
    }
}

/// Build a 1:1 Cell Figma 3034:405 dropdown trigger + floating Menu (`popup` + `Shown::reveal`).
///
/// The `build_trigger` closure receives `(is_open, toggle_callback)` and renders any Cell button/pill;
/// the `build_menu` closure receives `dismiss_callback` and returns a `cell_ui::Menu`.
/// Clicking an item, pressing Escape, or clicking outside automatically closes the popup.
pub fn cell_dropdown(
    id: impl Into<ElementId>,
    placement: Placement,
    window: &mut Window,
    cx: &mut App,
    build_trigger: impl FnOnce(bool, Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>) -> AnyElement,
    build_menu: impl FnOnce(Rc<dyn Fn(&mut Window, &mut App)>) -> cell_ui::Menu,
) -> AnyElement {
    let id = id.into();
    let open_id = ElementId::NamedChild(Arc::new(id.clone()), "open".into());
    let menu_id = ElementId::NamedChild(Arc::new(id), "menu".into());
    let open: Entity<bool> = window.use_keyed_state(open_id, cx, |_, _| false);
    let is_open = *open.read(cx);
    let shown = Shown::reveal(menu_id, is_open, cell_ui::motion::transition::MENU, window, cx);

    let toggle_state = open.clone();
    let toggle: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)> = Rc::new(move |_, _, cx| {
        toggle_state.update(cx, |o, cx| {
            *o = !*o;
            cx.notify();
        });
    });

    let close_state = open.clone();
    let dismiss: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |_, cx| {
        close_state.update(cx, |o, cx| {
            if *o {
                *o = false;
                cx.notify();
            }
        });
    });

    let trigger_el = build_trigger(is_open, toggle);
    let popup_el = shown.map(|shown| {
        let menu = build_menu(dismiss.clone());
        let dismiss_out = dismiss.clone();
        cell_ui::popup(
            placement,
            None,
            shown,
            menu,
            move |_: &MouseDownEvent, window, cx| dismiss_out(window, cx),
            window,
            cx,
        )
    });

    div()
        .relative()
        .flex_none()
        .child(trigger_el)
        .children(popup_el)
        .into_any_element()
}

/// Build a 1:1 Cell right-click context menu around any child element (`popup` anchored at cursor).
pub fn cell_context_menu(
    id: impl Into<ElementId>,
    child: impl IntoElement,
    window: &mut Window,
    cx: &mut App,
    build_menu: impl FnOnce(Rc<dyn Fn(&mut Window, &mut App)>) -> cell_ui::Menu,
) -> AnyElement {
    let id = id.into();
    let state_id = ElementId::NamedChild(Arc::new(id.clone()), "ctx-pos".into());
    let menu_id = ElementId::NamedChild(Arc::new(id.clone()), "ctx-menu".into());
    let pos_state: Entity<Option<Point<Pixels>>> =
        window.use_keyed_state(state_id, cx, |_, _| None);
    let current_pos = *pos_state.read(cx);
    let is_open = current_pos.is_some();
    let shown = Shown::reveal(
        menu_id,
        is_open,
        cell_ui::motion::transition::MENU,
        window,
        cx,
    );

    let open_state = pos_state.clone();
    let close_state = pos_state.clone();
    let dismiss: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |_, cx| {
        close_state.update(cx, |p, cx| {
            if p.is_some() {
                *p = None;
                cx.notify();
            }
        });
    });

    let popup_el = shown.map(|shown| {
        let menu = build_menu(dismiss.clone());
        let dismiss_out = dismiss.clone();
        cell_ui::popup(
            Placement::new(Side::Below, Align::Start),
            current_pos,
            shown,
            menu,
            move |_: &MouseDownEvent, window, cx| dismiss_out(window, cx),
            window,
            cx,
        )
    });

    div()
        .id(id)
        .relative()
        .w_full()
        .on_mouse_down(MouseButton::Right, move |ev: &MouseDownEvent, _, cx| {
            cx.stop_propagation();
            open_state.update(cx, |p, cx| {
                *p = Some(ev.position);
                cx.notify();
            });
        })
        .child(child)
        .children(popup_el)
        .into_any_element()
}

/// Convenience `RenderOnce` wrapper around [`cell_menu_pill_trigger`] that resolves colors
/// during `render`, avoiding `&mut App` vs `&App` borrow conflicts inside `cell_dropdown`.
#[derive(gpui_kit::IntoElement)]
pub struct CellMenuPillTrigger {
    id: ElementId,
    label_text: SharedString,
    leading_icon: Option<Icon>,
    active: bool,
    is_open: bool,
    on_click: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>,
}

impl CellMenuPillTrigger {
    pub fn new(
        id: impl Into<ElementId>,
        label_text: impl Into<SharedString>,
        leading_icon: Option<Icon>,
        active: bool,
        is_open: bool,
        on_click: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>,
    ) -> Self {
        Self {
            id: id.into(),
            label_text: label_text.into(),
            leading_icon,
            active,
            is_open,
            on_click,
        }
    }
}

impl gpui_kit::RenderOnce for CellMenuPillTrigger {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        cell_menu_pill_trigger(
            self.id,
            self.label_text,
            self.leading_icon,
            self.active,
            self.is_open,
            self.on_click,
            cx,
        )
    }
}

/// Convenience Cell pill dropdown trigger styled 1:1 like `cell_ui::SelectVariant::Pill`
/// (secondary cream pill, 36px height, label + trailing chevron, ring border while open).
pub fn cell_menu_pill_trigger(
    id: impl Into<ElementId>,
    label_text: impl Into<SharedString>,
    leading_icon: Option<Icon>,
    active: bool,
    is_open: bool,
    on_click: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>,
    cx: &App,
) -> AnyElement {
    let fg = if active {
        ink(c::FOREGROUND, cx)
    } else {
        ink(c::MUTED_FOREGROUND, cx)
    };
    let glyph = if active {
        ink(c::PRIMARY, cx)
    } else {
        ink(c::GLYPH, cx)
    };
    let mut look = cell_ui::skin::secondary(cx);
    if is_open || active {
        look = look.border(1., ink(c::RING, cx));
    }
    click_row(id, cell_ui::tokens::space::_6)
        .h_n(cell_ui::tokens::role::control::SMALL)
        .px_n(cell_ui::tokens::space::_12)
        .type_style(if active { style::LABEL_MEDIUM } else { style::LABEL })
        .text_color(fg)
        .when_some(leading_icon, |d, ic| d.child(ic.el(I::SM, glyph)))
        .child(div().min_w_0().truncate().child(label_text.into()))
        .child(Icon::ChevronDown.el(I::XS, ink(c::MUTED_FOREGROUND, cx)))
        .on_click(move |ev, window, cx| on_click(ev, window, cx))
        .capsule_look(look)
        .into_any_element()
}
