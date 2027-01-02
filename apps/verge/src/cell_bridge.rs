// [INPUT]: 依赖 cell_ui（palette、tokens、theme、Icon、Button、ButtonVariant、Switch、SwitchSize、Badge、BadgeVariant、Segmented、SegmentItem、Empty、EmptySize、SurfaceExt、TwExt、TwSurfaceExt、Look、Rounding）与 gpui_kit。
// [OUTPUT]: 提供 Verge 全站统一的 Cell 范式桥接层：iOS 同源 Hugeicons Stroke Rounded 路径映射（resolve_hugeicon_path）、Cell 语义色/延迟色映射、Cell 卡片与工具按钮工厂。
// [POS]: apps/verge 接入本地复制版 crates/cell-ui 的唯一架构接缝；确保零硬编码散色、零 Lucide/Kubai 图标回流，所有页面与组件共用同一套 Cell 桌面大端原语。
// [PROTOCOL]: 变更时更新此头部，然后检查 GEMINI.md

#![allow(dead_code)]

use std::rc::Rc;
use std::sync::Arc;

use cell_ui::FadeEdge;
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
        _ => c::PRIMARY,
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

/// Convenience helper for Cell section headers matching thin-editorial `tokens::style::PROSE`.
#[inline]
pub fn section_title(text: impl Into<gpui_kit::SharedString>, cx: &App) -> gpui_kit::Div {
    gpui_kit::div()
        .type_style(style::PROSE)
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
        .type_style(style::LABEL)
        .text_color(fg)
        .when_some(leading_icon, |d, ic| d.child(ic.el(I::SM, glyph)))
        .child(fade_text(
            label_text.into(),
            style::LABEL,
            false,
            fg,
            cx,
        ))
        .child(Icon::ChevronDown.el(I::XS, ink(c::MUTED_FOREGROUND, cx)))
        .on_click(move |ev, window, cx| on_click(ev, window, cx))
        .capsule_look(look)
        .into_any_element()
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// CrommaCode Progressive Blur & Per-Glyph Smoothstep Text Fade Paradigm
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// Exact 5-stop ease-out curve matching CrommaCode `edge.rs` & `cell_ui::soft_edge`.
const FADE_STOPS: &[(f32, f32)] = &[
    (0.00, 0.99),
    (0.38, 0.94),
    (0.62, 0.68),
    (0.82, 0.24),
    (1.00, 0.00),
];

/// Solid-background right-edge fade (replaces harsh `...` ellipsis or hard edge beside trailing icons).
/// Oklab-interpolated, zero blur pass cost, non-blocking overlay.
pub fn fade_end(tone: Hsla) -> gpui_kit::Div {
    fade_band(FadeEdge::Right, tone, cell_ui::tokens::edge::EDGE_BLUR_TEXT)
}

/// Solid-background left-edge fade (protects leading icons / pinned badges from hard text cuts).
pub fn fade_start(tone: Hsla) -> gpui_kit::Div {
    fade_band(FadeEdge::Left, tone, cell_ui::tokens::edge::EDGE_BLUR_TEXT)
}

/// Solid-background directional fade strip of custom logical width (Oklab 5-stop curve).
pub fn fade_band(edge: FadeEdge, tone: Hsla, width_px: f32) -> gpui_kit::Div {
    let angle = match edge {
        FadeEdge::Top => 180.,
        FadeEdge::Bottom => 0.,
        FadeEdge::Left => 90.,
        FadeEdge::Right => 270.,
    };
    let vertical = matches!(edge, FadeEdge::Top | FadeEdge::Bottom);
    let mut strip = div().absolute().top_0().bottom_0().w(px(width_px)).flex();
    strip = match edge {
        FadeEdge::Left => strip.left_0().flex_row(),
        FadeEdge::Right => strip.right_0().flex_row_reverse(),
        FadeEdge::Top => strip.left_0().right_0().flex_col(),
        FadeEdge::Bottom => strip.left_0().right_0().flex_col_reverse(),
    };
    strip.children(FADE_STOPS.windows(2).map(|w| {
        let span = (w[1].0 - w[0].0).max(0.);
        let seg = if vertical {
            div().w_full().h(gpui_kit::relative(span))
        } else {
            div().h_full().w(gpui_kit::relative(span))
        };
        seg.bg(
            gpui_kit::linear_gradient(
                angle,
                gpui_kit::linear_color_stop(tone.opacity(w[0].1), 0.),
                gpui_kit::linear_color_stop(tone.opacity(w[1].1), 1.),
            )
            .color_space(gpui_kit::ColorSpace::Oklab),
        )
    }))
}

/// Background-agnostic single-line progressive fade text (1:1 port of CrommaCode `edge::fade_text`).
/// Zero color-mismatch patches on hover/selected/transparent/textured surfaces, zero idle frames.
/// When text fits inside bounds it renders identically at full opacity; when overflowing it smoothly
/// dissolves trailing glyphs via smoothstep alpha without `...` cliffs.
pub fn fade_text(
    text: impl Into<SharedString>,
    ts: TypeStyle,
    use_mono: bool,
    color: Hsla,
    cx: &App,
) -> gpui_kit::Div {
    fade_text_inner(text.into(), ts, use_mono, color, false, cx)
}

/// Tail-preserving progressive fade text (1:1 port of CrommaCode `edge::fade_text_tail`).
/// Ideal for long URLs, paths, or endpoints where the right-hand tail carries the key identity.
pub fn fade_text_tail(
    text: impl Into<SharedString>,
    ts: TypeStyle,
    use_mono: bool,
    color: Hsla,
    cx: &App,
) -> gpui_kit::Div {
    fade_text_inner(text.into(), ts, use_mono, color, true, cx)
}

fn fade_text_inner(
    text: SharedString,
    ts: TypeStyle,
    use_mono: bool,
    color: Hsla,
    keep_tail: bool,
    cx: &App,
) -> gpui_kit::Div {
    let font = gpui_kit::Font {
        family: if use_mono {
            SharedString::new_static(cell_ui::typeface::MONO)
        } else {
            cell_ui::typeface::family(cx)
        },
        features: cell_ui::typeface::features(ts.small, ts.digits),
        weight: gpui_kit::FontWeight(ts.weight),
        ..Default::default()
    };
    let size = px(ts.size);
    let line_h = px(ts.line);
    let ghost = div()
        .whitespace_nowrap()
        .font(font.clone())
        .text_size(size)
        .line_height(line_h)
        .text_color(color.opacity(0.))
        .child(text.clone());
    let paint = gpui_kit::canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            let room = f32::from(bounds.size.width);
            if text.is_empty() || room <= 0.0 {
                return;
            }
            let make_run = |len: usize, col: Hsla| gpui_kit::TextRun {
                len,
                font: font.clone(),
                color: col,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let base = window
                .text_system()
                .shape_line(text.clone(), size, &[make_run(text.len(), color)], None);
            let shaped = if f32::from(base.width) <= room + 0.5 {
                base
            } else {
                let runs = build_fading_runs(&base, room, color, &make_run, keep_tail);
                window.text_system().shape_line(text.clone(), size, &runs, None)
            };
            let top = bounds.origin.y + (bounds.size.height - line_h) * 0.5;
            let left = if keep_tail {
                bounds.origin.x.min(bounds.right() - shaped.width)
            } else {
                bounds.origin.x
            };
            let _ = shaped.paint(
                gpui_kit::point(left, top),
                line_h,
                gpui_kit::TextAlign::Left,
                None,
                window,
                cx,
            );
        },
    )
    .absolute()
    .inset_0();
    div()
        .relative()
        .flex()
        .items_center()
        .min_w_0()
        .overflow_hidden()
        .child(ghost)
        .child(paint)
}

fn build_fading_runs(
    line: &gpui_kit::ShapedLine,
    room: f32,
    color: Hsla,
    make_run: &impl Fn(usize, Hsla) -> gpui_kit::TextRun,
    keep_tail: bool,
) -> Vec<gpui_kit::TextRun> {
    let span = cell_ui::tokens::edge::EDGE_BLUR_TEXT
        .min(room * 0.5)
        .max(1.);
    let mut glyphs: Vec<(usize, f32)> = line
        .runs
        .iter()
        .flat_map(|r| r.glyphs.iter().map(|g| (g.index, f32::from(g.position.x))))
        .collect();
    if glyphs.windows(2).any(|w| w[0].0 > w[1].0) {
        glyphs.sort_by_key(|g| g.0);
    }
    glyphs.dedup_by_key(|g| g.0);
    let len = line.text.len();
    let mut out: Vec<gpui_kit::TextRun> = Vec::with_capacity(12);
    let mut push = |seg_len: usize, col: Hsla| {
        if seg_len == 0 {
            return;
        }
        if let Some(last) = out.last_mut()
            && last.color == col
        {
            last.len += seg_len;
        } else {
            out.push(make_run(seg_len, col));
        }
    };
    if let Some(&(first, _)) = glyphs.first() {
        push(first, color);
    }
    for (i, &(at, x)) in glyphs.iter().enumerate() {
        let (end, right) = glyphs
            .get(i + 1)
            .map_or((len, f32::from(line.width)), |&(next, nx)| (next, nx.max(x)));
        let distance = if keep_tail {
            x + room - f32::from(line.width)
        } else {
            room - right
        };
        let t = (distance / span).clamp(0., 1.);
        push(end.saturating_sub(at), color.opacity(t * t * (3. - 2. * t)));
    }
    out
}

/// Progressive horizontal blur rims around scrollable icon/chip strips (delegates to `cell_ui::soft_edge::rims_x`).
#[inline]
pub fn icon_rims_x(tone: Hsla, scrolled: f32, rest: f32, cx: &App) -> gpui_kit::Div {
    cell_ui::soft_edge::rims_x(tone, scrolled, rest, cx)
}

/// Progressive vertical blur rims for scrollable lists (delegates to `cell_ui::soft_edge::rims`).
#[inline]
pub fn list_rims(tone: Hsla, scrolled: f32, rest: f32, cx: &App) -> gpui_kit::Div {
    cell_ui::soft_edge::rims(tone, scrolled, rest, cx)
}

/// Progressive top frost edge for sticky headers over scrollable content.
#[inline]
pub fn top_frost(tone: Hsla, scrolled: f32, cx: &App) -> gpui_kit::Div {
    cell_ui::soft_edge::top_scrolled(tone, scrolled, cx)
}

/// CrommaCode `preferences/kit.rs` unified grouped list card (`radius::CARD`, single outer hairline,
/// inset `mx(20px)` dividers between adjacent rows — zero nested border soup).
pub fn cell_list_group(
    title: Option<SharedString>,
    action: Option<AnyElement>,
    rows: Vec<AnyElement>,
    cx: &App,
) -> gpui_kit::Div {
    let has_rows = !rows.is_empty();
    let mut body = div()
        .flex()
        .flex_col()
        .w_full()
        .flex_none()
        .squircle_look(
            radius::CARD,
            Look::new()
                .fill(ink(c::CARD, cx))
                .border(line::HAIRLINE, ink(c::HAIRLINE_SUBTLE, cx))
                .clip(),
        );
    for (index, row) in rows.into_iter().enumerate() {
        if index > 0 {
            body = body.child(cell_list_divider(cx));
        }
        body = body.child(row);
    }
    let has_head = title.is_some() || action.is_some();
    div()
        .flex()
        .flex_col()
        .flex_none()
        .w_full()
        .gap_n(cell_ui::tokens::space::_10)
        .when(has_head, |col| {
            col.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_n(cell_ui::tokens::space::_12)
                    .px_n(cell_ui::tokens::space::_4)
                    .children(title.map(|t| {
                        div()
                            .min_w_0()
                            .flex_1()
                            .type_style(style::BASE)
                            .fg(cx)
                            .child(t)
                    }))
                    .children(action),
            )
        })
        .when(has_rows, |col| col.child(body))
}

/// Inset 1px hairline divider (`mx(20px)`) matching CrommaCode `preferences/kit.rs::divider()`.
#[inline]
pub fn cell_list_divider(cx: &App) -> gpui_kit::Div {
    div()
        .mx_n(cell_ui::tokens::space::_20)
        .h(px(line::HAIRLINE))
        .bg(ink(c::HAIRLINE_SUBTLE, cx))
        .flex_shrink_0()
}
