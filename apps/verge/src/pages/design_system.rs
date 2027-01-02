// [INPUT]: 依赖 cell_ui（showcase、palette、tokens、theme、typeface、frosted、skin、push_toast、SearchField、Input、Select、Menu、Button、Switch、Segmented、Badge、ScrollBody、Icon、TwExt、TwSurfaceExt），gpui_kit，crate::cell_bridge（cell_dropdown、cell_list_group、delay_tone、fade_end、fade_start、fade_text、fade_text_tail、icon_rims_x、list_rims、top_frost），crate::i18n（Lang、tr、fmt）与 crate::view::MainView。
// [OUTPUT]: 导出 DesignSystemState 状态结构体与 render(view, window, cx) 渲染入口，承载 12 分区 Cell UI ShowcaseView 与 Verge × Cell 暮紫品牌体系（#796295 / #C9ABE6）、渐进模糊与文字渐隐范式展台、统一分组卡片与 64 枚 Hugeicons Stroke Rounded 图库。
// [POS]: apps/verge/src/pages 的实时交互式设计系统展台页，与 MainView 仅通过 DesignSystemState 和 render 接缝耦合。
// [PROTOCOL]: 变更时更新此头部，然后检查 GEMINI.md

use std::rc::Rc;

use cell_ui::palette as c;
use cell_ui::showcase::{ShowcaseCallbacks, ShowcaseSection, ShowcaseState, ShowcaseView};
use cell_ui::theme::{ink, is_dark};
use cell_ui::tokens::{icon as I, radius, role, space, width};
use cell_ui::{
    Align, Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Icon, Input as CellInput, Look,
    Menu, MenuItem, Placement, ScrollBody, SearchField, SegmentItem, Segmented, Select, SelectItem,
    SelectVariant, Side, Switch, SwitchSize, ToastKind, Tone, TwExt as _, TwSurfaceExt as _,
    TypeStyle, center_sq, click_col, click_row, frosted, hstack, push_toast,
    row_between_gap, style, typeface, vstack, vstack_full, wrap_row,
};
use gpui_kit::component::input::InputState;
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, ClipboardItem, Context, Div, Element, ElementId,
    Entity, GlobalElementId, Hsla, InspectorElementId, InteractiveElement as _, IntoElement,
    LayoutId, ParentElement as _, Pixels, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div, point,
    prelude::FluentBuilder as _, px, rgba,
};

use crate::cell_bridge::{
    cell_dropdown, cell_list_group, delay_tone, fade_end, fade_start, fade_text, fade_text_tail,
    icon_rims_x, list_rims, top_frost,
};
use crate::i18n::{self, Lang, tr};
use crate::view::MainView;

/// Stored on `MainView` as the single cross-module seam for the Design System page.
#[derive(Clone, Debug, Default)]
pub struct DesignSystemState {
    pub showcase: ShowcaseState,
    pub scroll_epoch: u64,
    pub nav_epoch: u64,
    pub verge_tab: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum PreviewPolarity {
    #[default]
    Auto,
    Light,
    Dark,
}

impl PreviewPolarity {
    fn id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    fn from_id(id: &str) -> Self {
        match id {
            "light" => Self::Light,
            "dark" => Self::Dark,
            _ => Self::Auto,
        }
    }

    fn resolve_dark(self, system_dark: bool) -> bool {
        match self {
            Self::Auto => system_dark,
            Self::Light => false,
            Self::Dark => true,
        }
    }
}

#[derive(Clone, Debug)]
struct VergeDemoState {
    polarity: PreviewPolarity,
    routing_mode: SharedString,
    protocol: SharedString,
    menu_action: SharedString,
    fade_width: SharedString,
    sys_proxy: bool,
    tun_mode: bool,
    ipv6_enabled: bool,
}

impl Default for VergeDemoState {
    fn default() -> Self {
        Self {
            polarity: PreviewPolarity::Auto,
            routing_mode: "rule".into(),
            protocol: "mixed".into(),
            menu_action: "ping_all".into(),
            fade_width: "medium".into(),
            sys_proxy: true,
            tun_mode: false,
            ipv6_enabled: true,
        }
    }
}

fn routing_mode_label(lang: Lang, id: &str) -> &'static str {
    match id {
        "global" => tr(lang, "ds.controls.mode_global"),
        "direct" => tr(lang, "ds.controls.mode_direct"),
        _ => tr(lang, "ds.controls.mode_rule"),
    }
}

fn protocol_label(lang: Lang, id: &str) -> &'static str {
    match id {
        "http" => tr(lang, "ds.controls.proto_http"),
        "socks5" => tr(lang, "ds.controls.proto_socks5"),
        "tun" => tr(lang, "ds.controls.proto_tun"),
        _ => tr(lang, "ds.controls.proto_mixed"),
    }
}

fn menu_action_label(lang: Lang, id: &str) -> &'static str {
    match id {
        "reload_core" => tr(lang, "ds.menu.reload_core"),
        "export_diagnostics" => tr(lang, "ds.menu.export_diagnostics"),
        "clear_connections" => tr(lang, "ds.menu.clear_connections"),
        _ => tr(lang, "ds.menu.ping_all"),
    }
}

/// Post-prepaint scroll viewport wrapper painting progressive `top_frost` and/or `list_rims`
/// (or horizontal `icon_rims_x`) directly over the live scroll offset with zero stale frames.
struct ScrollFrostFrame {
    child: AnyElement,
    handle: ScrollHandle,
    tone: Hsla,
    mode: FrostFrameMode,
}

#[derive(Clone, Copy)]
enum FrostFrameMode {
    VerticalTopAndBottom,
    HorizontalRims,
}

impl IntoElement for ScrollFrostFrame {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for ScrollFrostFrame {
    type RequestLayoutState = ();
    type PrepaintState = AnyElement;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.child.prepaint(window, cx);
        let overlay_inner = match self.mode {
            FrostFrameMode::VerticalTopAndBottom => {
                let above = (-f32::from(self.handle.offset().y)).max(0.);
                let rest = (f32::from(self.handle.max_offset().y) - above).max(0.);
                div()
                    .absolute()
                    .inset_0()
                    .child(top_frost(self.tone, above, cx))
                    .child(list_rims(self.tone, 0., rest, cx))
            }
            FrostFrameMode::HorizontalRims => {
                let left = (-f32::from(self.handle.offset().x)).max(0.);
                let rest = (f32::from(self.handle.max_offset().x) - left).max(0.);
                icon_rims_x(self.tone, left, rest, cx)
            }
        };
        let mut overlay = div()
            .size_full()
            .child(overlay_inner)
            .into_any_element();
        overlay.prepaint_as_root(
            bounds.origin,
            bounds.size.map(AvailableSpace::Definite),
            window,
            cx,
        );
        overlay
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        overlay: &mut AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        overlay.paint(window, cx);
    }
}

#[inline]
fn tone_color(tone: Tone, dark: bool) -> Hsla {
    rgba(tone.of(dark)).into()
}

#[inline]
fn tone_alpha(tone: Tone, alpha: f32, dark: bool) -> Hsla {
    let mut color: Hsla = rgba(tone.of(dark)).into();
    color.a *= alpha;
    color
}

fn hex_label(tone: Tone, dark: bool) -> String {
    let raw = tone.of(dark);
    let (rgb, alpha) = (raw >> 8, raw & 0xFF);
    if alpha == 0xFF {
        format!("#{rgb:06X}")
    } else {
        format!("#{rgb:06X} · {}%", (alpha * 100 + 127) / 255)
    }
}

fn copy_and_toast(lang: Lang, symbol: &'static str, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(symbol.to_string()));
    push_toast(
        ToastKind::Success,
        i18n::fmt(lang, "ds.toast.copied", &[("symbol", symbol)]),
        cx,
    );
}

fn section_head(
    lang: Lang,
    title: &'static str,
    subtitle: &'static str,
    chip: &'static str,
    id: &'static str,
    dark: bool,
) -> Div {
    let fg = tone_color(c::FOREGROUND, dark);
    let muted = tone_color(c::MUTED_FOREGROUND, dark);
    row_between_gap(space::_12)
        .flex_wrap()
        .min_w_0()
        .child(
            vstack(space::_2)
                .min_w_0()
                .child(div().type_style(style::PROSE).text_color(fg).child(title))
                .child(
                    div()
                        .type_style(style::NOTE)
                        .text_color(muted)
                        .child(subtitle),
                ),
        )
        .child(
            Button::new(id)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Small)
                .icon(Icon::Copy)
                .label(chip)
                .on_click(move |_, _, cx| copy_and_toast(lang, chip, cx)),
        )
}

#[derive(Clone, Copy)]
enum TextSource {
    Key(&'static str),
    Literal(&'static str),
}

impl TextSource {
    fn resolve(self, lang: Lang) -> &'static str {
        match self {
            Self::Key(key) => tr(lang, key),
            Self::Literal(text) => text,
        }
    }
}

const PALETTE_SWATCHES: [(&str, &str, &str, Tone, Tone); 12] = [
    (
        "Canvas",
        "palette::BACKGROUND",
        "ds.palette.background.hint",
        c::BACKGROUND,
        c::FOREGROUND,
    ),
    (
        "Window",
        "palette::WINDOW",
        "ds.palette.window.hint",
        c::WINDOW,
        c::FOREGROUND,
    ),
    (
        "Card",
        "palette::CARD",
        "ds.palette.card.hint",
        c::CARD,
        c::FOREGROUND,
    ),
    (
        "Muted",
        "palette::MUTED",
        "ds.palette.muted.hint",
        c::MUTED,
        c::FOREGROUND,
    ),
    (
        "Hairline",
        "palette::HAIRLINE",
        "ds.palette.hairline.hint",
        c::HAIRLINE,
        c::FOREGROUND,
    ),
    (
        "Primary",
        "palette::PRIMARY",
        "ds.palette.primary.hint",
        c::PRIMARY,
        c::PRIMARY_FOREGROUND,
    ),
    (
        "Primary Hover",
        "palette::PRIMARY_HOVER",
        "ds.palette.primary_hover.hint",
        c::PRIMARY_HOVER,
        c::PRIMARY_FOREGROUND,
    ),
    (
        "Excite Wash",
        "palette::EXCITE_WASH",
        "ds.palette.excite_wash.hint",
        c::EXCITE_WASH,
        c::FOREGROUND,
    ),
    (
        "Success",
        "palette::SUCCESS",
        "ds.palette.success.hint",
        c::SUCCESS,
        c::INVERSE,
    ),
    (
        "Warning",
        "palette::WARNING",
        "ds.palette.warning.hint",
        c::WARNING,
        c::SCRIM,
    ),
    (
        "Destructive",
        "palette::DESTRUCTIVE",
        "ds.palette.destructive.hint",
        c::DESTRUCTIVE,
        c::DESTRUCTIVE_FOREGROUND,
    ),
    (
        "Info",
        "palette::INFO",
        "ds.palette.info.hint",
        c::INFO,
        c::INVERSE,
    ),
];

const DELAY_TIERS: [(TextSource, &str, u32, &str); 4] = [
    (TextSource::Literal("< 200 ms"), "ds.delay.fast", 68, "palette::SUCCESS"),
    (TextSource::Literal("200–799 ms"), "ds.delay.normal", 342, "palette::WARNING"),
    (TextSource::Literal("≥ 800 ms"), "ds.delay.slow", 980, "palette::PRIMARY"),
    (TextSource::Key("ds.delay.failed_label"), "ds.delay.timeout", 0, "palette::DESTRUCTIVE"),
];

const TYPE_TIERS: [(&str, &str, TypeStyle, TextSource); 11] = [
    ("style::HERO", "36 / 44 · Regular", style::HERO, TextSource::Key("ds.type.sample.hero")),
    ("style::PAGE", "28 / 36 · Regular", style::PAGE, TextSource::Key("ds.type.sample.page")),
    ("style::HEAD", "22 / 28 · Regular", style::HEAD, TextSource::Key("ds.type.sample.head")),
    ("style::TITLE", "16 / 22 · Medium", style::TITLE, TextSource::Key("ds.type.sample.title")),
    (
        "style::PROSE",
        "16 / 26 · Regular",
        style::PROSE,
        TextSource::Key("ds.type.sample.prose"),
    ),
    (
        "style::BODY",
        "14 / 22 · Regular",
        style::BODY,
        TextSource::Key("ds.type.sample.body"),
    ),
    (
        "style::BASE",
        "14 / 20 · Regular",
        style::BASE,
        TextSource::Key("ds.type.sample.base"),
    ),
    (
        "style::CHAT",
        "13 / 20 · Regular",
        style::CHAT,
        TextSource::Literal("RULE-SET,apple,DIRECT · MATCH,Proxy"),
    ),
    (
        "style::NOTE",
        "12 / 18 · Regular",
        style::NOTE,
        TextSource::Key("ds.type.sample.note"),
    ),
    (
        "style::LABEL",
        "12 / 16 · Regular",
        style::LABEL,
        TextSource::Key("ds.type.sample.label"),
    ),
    (
        "style::CAPTION",
        "11 / 16 · Regular",
        style::CAPTION,
        TextSource::Literal("MIHOMO · HTTP/SOCKS5 · IPv4/IPv6"),
    ),
];

const RADII_SPECS: [(&str, f32, &str); 5] = [
    ("radius::SM", radius::SM, "ds.radius.sm"),
    ("radius::MD", radius::MD, "ds.radius.md"),
    ("radius::LG", radius::LG, "ds.radius.lg"),
    ("radius::CARD", radius::CARD, "ds.radius.card"),
    ("radius::SURFACE", radius::SURFACE, "ds.radius.surface"),
];

struct IconEntry {
    variant: Icon,
    symbol: &'static str,
    slug: &'static str,
}

const ICON_GROUPS: [(&str, &[IconEntry]); 4] = [
    (
        "ds.icons.group.navigation",
        &[
            IconEntry { variant: Icon::Home, symbol: "Icon::Home", slug: "home" },
            IconEntry { variant: Icon::Apps, symbol: "Icon::Apps", slug: "apps" },
            IconEntry { variant: Icon::Discover, symbol: "Icon::Discover", slug: "search" },
            IconEntry { variant: Icon::Dashboard, symbol: "Icon::Dashboard", slug: "grid" },
            IconEntry { variant: Icon::Settings, symbol: "Icon::Settings", slug: "settings" },
            IconEntry { variant: Icon::Sliders, symbol: "Icon::Sliders", slug: "sliders" },
            IconEntry { variant: Icon::Layers, symbol: "Icon::Layers", slug: "layers" },
            IconEntry { variant: Icon::Gauge, symbol: "Icon::Gauge", slug: "gauge" },
            IconEntry { variant: Icon::Network, symbol: "Icon::Network", slug: "network" },
            IconEntry { variant: Icon::GitBranch, symbol: "Icon::GitBranch", slug: "git-branch" },
            IconEntry { variant: Icon::SidebarOpen, symbol: "Icon::SidebarOpen", slug: "sidebar-open" },
            IconEntry { variant: Icon::SidebarClose, symbol: "Icon::SidebarClose", slug: "sidebar-close" },
            IconEntry { variant: Icon::SidebarRightOpen, symbol: "Icon::SidebarRightOpen", slug: "sidebar-right-open" },
            IconEntry { variant: Icon::SidebarRightClose, symbol: "Icon::SidebarRightClose", slug: "sidebar-right-close" },
            IconEntry { variant: Icon::Back, symbol: "Icon::Back", slug: "chevron-left" },
            IconEntry { variant: Icon::Forward, symbol: "Icon::Forward", slug: "chevron-right" },
        ],
    ),
    (
        "ds.icons.group.actions",
        &[
            IconEntry { variant: Icon::Plus, symbol: "Icon::Plus", slug: "plus" },
            IconEntry { variant: Icon::Minus, symbol: "Icon::Minus", slug: "minus" },
            IconEntry { variant: Icon::Close, symbol: "Icon::Close", slug: "close" },
            IconEntry { variant: Icon::Check, symbol: "Icon::Check", slug: "check" },
            IconEntry { variant: Icon::Search, symbol: "Icon::Search", slug: "search" },
            IconEntry { variant: Icon::Filter, symbol: "Icon::Filter", slug: "filter" },
            IconEntry { variant: Icon::Copy, symbol: "Icon::Copy", slug: "copy" },
            IconEntry { variant: Icon::Trash, symbol: "Icon::Trash", slug: "trash" },
            IconEntry { variant: Icon::Pen, symbol: "Icon::Pen", slug: "edit-line" },
            IconEntry { variant: Icon::Undo, symbol: "Icon::Undo", slug: "rotate-ccw" },
            IconEntry { variant: Icon::Redo, symbol: "Icon::Redo", slug: "redo" },
            IconEntry { variant: Icon::RotateCw, symbol: "Icon::RotateCw", slug: "rotate-cw" },
            IconEntry { variant: Icon::Download, symbol: "Icon::Download", slug: "download" },
            IconEntry { variant: Icon::Share, symbol: "Icon::Share", slug: "upload" },
            IconEntry { variant: Icon::More, symbol: "Icon::More", slug: "more" },
            IconEntry { variant: Icon::MoreVertical, symbol: "Icon::MoreVertical", slug: "more-vertical" },
        ],
    ),
    (
        "ds.icons.group.network",
        &[
            IconEntry { variant: Icon::Activity, symbol: "Icon::Activity", slug: "activity" },
            IconEntry { variant: Icon::Bolt, symbol: "Icon::Bolt", slug: "bolt" },
            IconEntry { variant: Icon::Compass, symbol: "Icon::Compass", slug: "compass" },
            IconEntry { variant: Icon::Locate, symbol: "Icon::Locate", slug: "locate" },
            IconEntry { variant: Icon::Globe, symbol: "Icon::Globe", slug: "globe" },
            IconEntry { variant: Icon::Wifi, symbol: "Icon::Wifi", slug: "wifi" },
            IconEntry { variant: Icon::Cpu, symbol: "Icon::Cpu", slug: "cpu" },
            IconEntry { variant: Icon::HardDrive, symbol: "Icon::HardDrive", slug: "hard-drive" },
            IconEntry { variant: Icon::Table, symbol: "Icon::Table", slug: "table" },
            IconEntry { variant: Icon::LayoutList, symbol: "Icon::LayoutList", slug: "layout-list" },
            IconEntry { variant: Icon::Inspect, symbol: "Icon::Inspect", slug: "inspect" },
            IconEntry { variant: Icon::SquareTerminal, symbol: "Icon::SquareTerminal", slug: "square-terminal" },
            IconEntry { variant: Icon::Terminal, symbol: "Icon::Terminal", slug: "terminal" },
            IconEntry { variant: Icon::Play, symbol: "Icon::Play", slug: "play" },
            IconEntry { variant: Icon::Pause, symbol: "Icon::Pause", slug: "pause" },
            IconEntry { variant: Icon::ToolKill, symbol: "Icon::ToolKill", slug: "stop-circle" },
        ],
    ),
    (
        "ds.icons.group.status",
        &[
            IconEntry { variant: Icon::CheckOk, symbol: "Icon::CheckOk", slug: "check-circle" },
            IconEntry { variant: Icon::CrossCircle, symbol: "Icon::CrossCircle", slug: "close-circle" },
            IconEntry { variant: Icon::Alert, symbol: "Icon::Alert", slug: "alert-circle" },
            IconEntry { variant: Icon::TriangleAlert, symbol: "Icon::TriangleAlert", slug: "triangle-alert" },
            IconEntry { variant: Icon::Info, symbol: "Icon::Info", slug: "info" },
            IconEntry { variant: Icon::Ban, symbol: "Icon::Ban", slug: "ban" },
            IconEntry { variant: Icon::Shield, symbol: "Icon::Shield", slug: "shield-check" },
            IconEntry { variant: Icon::Lock, symbol: "Icon::Lock", slug: "lock" },
            IconEntry { variant: Icon::Key, symbol: "Icon::Key", slug: "key" },
            IconEntry { variant: Icon::Eye, symbol: "Icon::Eye", slug: "eye" },
            IconEntry { variant: Icon::EyeOff, symbol: "Icon::EyeOff", slug: "eye-off" },
            IconEntry { variant: Icon::Sun, symbol: "Icon::Sun", slug: "sun" },
            IconEntry { variant: Icon::Moon, symbol: "Icon::Moon", slug: "moon" },
            IconEntry { variant: Icon::Monitor, symbol: "Icon::Monitor", slug: "monitor" },
            IconEntry { variant: Icon::Palette, symbol: "Icon::Palette", slug: "palette" },
            IconEntry { variant: Icon::Star, symbol: "Icon::Star", slug: "star" },
        ],
    ),
];

/// Render the Verge Design System page combining `cell_ui::showcase::ShowcaseView`
/// and the Verge × Cell Domain & Hugeicons Gallery tab.
pub fn render(
    view: &MainView,
    window: &mut Window,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let verge_tab = view.design_system.verge_tab;
    let entity = cx.entity().downgrade();
    let use_glass = !frosted::reduced(cx);
    let system_dark = is_dark(cx);

    let mode_items = vec![
        SegmentItem::new("showcase", tr(lang, "ds.mode.showcase")).icon(Icon::Apps),
        SegmentItem::new("verge", tr(lang, "ds.mode.verge")).icon(Icon::Layers),
    ];
    let active_mode = if verge_tab { "verge" } else { "showcase" };
    let mode_entity = entity.clone();
    let mode_switch = Segmented::new("verge-ds-top-mode", mode_items, active_mode)
        .glass(use_glass)
        .tone(ink(c::CARD, cx))
        .on_change(move |id, _window, cx| {
            let next_verge = id.as_ref() == "verge";
            let _ = mode_entity.update(cx, |this, cx| {
                this.design_system.verge_tab = next_verge;
                cx.notify();
            });
        });

    let top_bar = row_between_gap(space::_12)
        .relative()
        .fixed_box()
        .w_full()
        .pxy(space::_16, space::_10)
        .bg_card(cx)
        .hairline_b(cx)
        .child(
            hstack(space::_10)
                .min_w_0()
                .flex_1()
                .child(Icon::Palette.el(I::LG, ink(c::FOREGROUND, cx)))
                .child(
                    fade_text(
                        tr(lang, "ds.title"),
                        style::BASE,
                        false,
                        ink(c::FOREGROUND, cx),
                        cx,
                    )
                    .flex_shrink_1(),
                )
                .child(
                    Badge::new(tr(
                        lang,
                        if system_dark {
                            "ds.polarity.dark_badge"
                        } else {
                            "ds.polarity.light_badge"
                        },
                    ))
                    .variant(BadgeVariant::Outline)
                    .icon(if system_dark { Icon::Moon } else { Icon::Sun }),
                )
                .child(
                    Badge::new("Cell GPUI · Hugeicons")
                        .variant(BadgeVariant::Secondary),
                ),
        )
        .child(mode_switch);

    let card_tone = ink(c::CARD, cx);
    let body: AnyElement = if verge_tab {
        render_verge_system(lang, entity, use_glass, system_dark, window, cx)
    } else {
        // Wrap ShowcaseView with subtle top_frost + list_rims boundary seams seated inside its padding.
        div()
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .child(render_cell_showcase(view, lang, entity))
            .child(top_frost(card_tone, space::_10, cx))
            .child(list_rims(card_tone, 0., space::_10, cx))
            .into_any_element()
    };

    vstack(0.0)
        .size_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .bg_card(cx)
        .fg(cx)
        .child(top_bar)
        .child(div().flex_1().w_full().min_w_0().min_h_0().child(body))
        .into_any_element()
}

fn render_cell_showcase(view: &MainView, lang: Lang, entity: WeakEntity<MainView>) -> AnyElement {
    let on_select_section: Rc<dyn Fn(ShowcaseSection, &mut Window, &mut App)> = {
        let entity = entity.clone();
        Rc::new(move |sec, _window, cx| {
            let _ = entity.update(cx, |this, cx| {
                if this.design_system.showcase.active == sec {
                    this.design_system.scroll_epoch =
                        this.design_system.scroll_epoch.wrapping_add(1);
                } else {
                    this.design_system.showcase.active = sec;
                }
                cx.notify();
            });
        })
    };

    let on_update_state: Rc<dyn Fn(Box<dyn FnOnce(&mut ShowcaseState)>, &mut Window, &mut App)> = {
        let entity = entity.clone();
        Rc::new(move |mutate, _window, cx| {
            let _ = entity.update(cx, |this, cx| {
                mutate(&mut this.design_system.showcase);
                cx.notify();
            });
        })
    };

    let on_toast: Rc<dyn Fn(ToastKind, SharedString, &mut Window, &mut App)> =
        Rc::new(|kind, msg, _window, cx| {
            push_toast(kind, msg, cx);
        });

    let callbacks = ShowcaseCallbacks {
        on_select_section,
        on_update_state,
        on_toast,
    };

    ShowcaseView::new(view.design_system.showcase.clone(), callbacks)
        .title(tr(lang, "ds.showcase.title"))
        .scroll_epoch(view.design_system.scroll_epoch)
        .nav_epoch(view.design_system.nav_epoch)
        .into_any_element()
}

fn render_verge_system(
    lang: Lang,
    entity: WeakEntity<MainView>,
    use_glass: bool,
    system_dark: bool,
    window: &mut Window,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let demo_handle =
        window.use_keyed_state("verge-ds-demo-state", cx, |_, _| VergeDemoState::default());
    let demo = demo_handle.read(cx).clone();
    let preview_dark = demo.polarity.resolve_dark(system_dark);

    let bg_card = tone_color(c::CARD, preview_dark);
    let bg_window = tone_color(c::WINDOW, preview_dark);
    let bg_muted = tone_color(c::MUTED, preview_dark);
    let fg = tone_color(c::FOREGROUND, preview_dark);
    let muted_fg = tone_color(c::MUTED_FOREGROUND, preview_dark);
    let line_color = tone_color(c::HAIRLINE, preview_dark);
    let strong_line = tone_color(c::HAIRLINE_STRONG, preview_dark);

    let polarity_items = vec![
        SegmentItem::new("auto", tr(lang, "ds.polarity.auto")).icon(Icon::Monitor),
        SegmentItem::new("light", tr(lang, "ds.polarity.light")).icon(Icon::Sun),
        SegmentItem::new("dark", tr(lang, "ds.polarity.dark")).icon(Icon::Moon),
    ];
    let pol_handle = demo_handle.clone();
    let pol_entity = entity.clone();
    let polarity_switch = Segmented::new("verge-ds-polarity", polarity_items, demo.polarity.id())
        .glass(use_glass)
        .tone(ink(c::CARD, cx))
        .on_change(move |id, _window, cx| {
            let next = PreviewPolarity::from_id(id.as_ref());
            pol_handle.update(cx, |s, _| s.polarity = next);
            let _ = pol_entity.update(cx, |_, cx| cx.notify());
        });

    let hero = row_between_gap(space::_16)
        .flex_wrap()
        .w_full()
        .p_n(space::_20)
        .squircle_look(
            radius::SURFACE,
            Look::new()
                .fill(bg_window)
                .border(role::line::HAIRLINE, strong_line),
        )
        .child(
            vstack(space::_6)
                .min_w_0()
                .child(
                    div()
                        .type_style(style::PAGE)
                        .text_color(fg)
                        .child(tr(lang, "ds.hero.title")),
                )
                .child(
                    div()
                        .type_style(style::BODY)
                        .text_color(muted_fg)
                        .child(i18n::fmt(
                            lang,
                            "ds.hero.subtitle",
                            &[
                                ("brand", typeface::BRAND),
                                ("mono", typeface::MONO),
                                (
                                    "polarity",
                                    tr(
                                        lang,
                                        if preview_dark {
                                            "ds.polarity.dark_badge"
                                        } else {
                                            "ds.polarity.light_badge"
                                        },
                                    ),
                                ),
                            ],
                        )),
                ),
        )
        .child(polarity_switch);

    let search_input = window.use_keyed_state("verge-ds-search-input", cx, |window, cx| {
        InputState::new(window, cx).placeholder(tr(lang, "ds.controls.search_placeholder"))
    });
    let form_input = window.use_keyed_state("verge-ds-form-input", cx, |window, cx| {
        InputState::new(window, cx).placeholder("127.0.0.1:7897")
    });
    let scroll_handle = window
        .use_keyed_state("verge-ds-scroll-handle", cx, |_, _| ScrollHandle::new())
        .read(cx)
        .clone();
    let rims_x_handle = window
        .use_keyed_state("verge-ds-rims-x-handle", cx, |_, _| ScrollHandle::new())
        .read(cx)
        .clone();

    let palette_section = render_palette_and_telemetry(
        lang,
        preview_dark,
        bg_muted,
        bg_card,
        line_color,
        fg,
        muted_fg,
        cx,
    );
    let type_section =
        render_typography_section(lang, preview_dark, bg_card, line_color, fg, muted_fg, cx);
    let fade_section = render_fade_and_frost_section(
        lang,
        &demo,
        &demo_handle,
        &rims_x_handle,
        &entity,
        use_glass,
        preview_dark,
        bg_card,
        bg_muted,
        line_color,
        fg,
        muted_fg,
        cx,
    );
    let controls_section = render_controls_and_radii(
        lang,
        &demo,
        &demo_handle,
        &search_input,
        &form_input,
        &entity,
        use_glass,
        preview_dark,
        bg_card,
        bg_window,
        bg_muted,
        line_color,
        fg,
        muted_fg,
        window,
        cx,
    );
    let icons_section = render_hugeicons_gallery(
        lang,
        preview_dark,
        bg_card,
        bg_muted,
        line_color,
        fg,
        muted_fg,
        cx,
    );

    let scroll_body = ScrollBody::new("verge-ds-scroll")
        .track_scroll(&scroll_handle)
        .flex()
        .flex_col()
        .size_full()
        .min_h_0()
        .bar()
        .child(
            vstack_full(space::_28)
                .fixed_box()
                .max_w_n(width::_920)
                .mx_auto()
                .px_n(space::_24)
                .ptb(space::_24, space::_40)
                .child(hero)
                .child(palette_section)
                .child(type_section)
                .child(fade_section)
                .child(controls_section)
                .child(icons_section),
        );

    ScrollFrostFrame {
        child: scroll_body.into_any_element(),
        handle: scroll_handle,
        tone: ink(c::CARD, cx),
        mode: FrostFrameMode::VerticalTopAndBottom,
    }
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_palette_and_telemetry(
    lang: Lang,
    dark: bool,
    bg_muted: Hsla,
    bg_card: Hsla,
    line_color: Hsla,
    fg: Hsla,
    muted_fg: Hsla,
    cx: &App,
) -> Div {
    let swatch_cards = PALETTE_SWATCHES
        .iter()
        .enumerate()
        .map(|(i, &(name, symbol, hint_key, fill, sample_ink))| {
            click_col(("verge-ds-swatch", i), space::_8)
                .flex_1()
                .min_w_n(width::_160)
                .p_n(space::_10)
                .on_click(move |_, _, cx| copy_and_toast(lang, symbol, cx))
                .child(
                    vstack(space::_6)
                        .w_full()
                        .h_n(space::_64)
                        .justify_between()
                        .p_n(space::_10)
                        .squircle_look(
                            radius::LG,
                            Look::new()
                                .fill(tone_color(fill, dark))
                                .border(role::line::HAIRLINE, line_color),
                        )
                        .child(
                            div()
                                .mono()
                                .type_style(style::CAPTION.tabular())
                                .text_color(tone_alpha(sample_ink, 0.85, dark))
                                .child(hex_label(fill, dark)),
                        )
                        .child(
                            div()
                                .type_style(style::LABEL)
                                .text_color(tone_color(sample_ink, dark))
                                .child(name),
                        ),
                )
                .child(
                    vstack(space::_2)
                        .min_w_0()
                        .child(fade_text(symbol, style::CAPTION, true, fg, cx).w_full())
                        .child(
                            div()
                                .type_style(style::CAPTION)
                                .text_color(muted_fg)
                                .child(tr(lang, hint_key)),
                        ),
                )
                .squircle_look(
                    radius::XL,
                    Look::new()
                        .fill(bg_card)
                        .border(role::line::HAIRLINE, line_color)
                        .hover(tone_color(c::ACCENT, dark)),
                )
        });

    let delay_cards = DELAY_TIERS
        .iter()
        .enumerate()
        .map(|(i, &(range_source, desc_key, sample_ms, token_name))| {
            let tone = delay_tone(sample_ms);
            let sample_text = if sample_ms == 0 {
                tr(lang, "ds.delay.timeout").to_string()
            } else {
                format!("{sample_ms} ms")
            };
            click_col(("verge-ds-delay", i), space::_8)
                .flex_1()
                .min_w_n(width::_160)
                .p_n(space::_14)
                .on_click(move |_, _, cx| copy_and_toast(lang, token_name, cx))
                .child(
                    row_between_gap(space::_8)
                        .child(
                            hstack(space::_6)
                                .child(
                                    div()
                                        .sq(space::_8)
                                        .round_full()
                                        .bg(tone_color(tone, dark)),
                                )
                                .child(
                                    div()
                                        .type_style(style::LABEL)
                                        .text_color(fg)
                                        .child(range_source.resolve(lang)),
                                ),
                        )
                        .child(
                            div()
                                .mono()
                                .type_style(style::LABEL.tabular())
                                .text_color(tone_color(tone, dark))
                                .child(sample_text),
                        ),
                )
                .child(
                    div()
                        .type_style(style::CAPTION)
                        .text_color(muted_fg)
                        .child(format!("{} · {token_name}", tr(lang, desc_key))),
                )
                .squircle_look(
                    radius::CARD,
                    Look::new()
                        .fill(bg_card)
                        .border(role::line::HAIRLINE, line_color)
                        .hover(tone_alpha(tone, 0.10, dark)),
                )
        });

    vstack_full(space::_16)
        .child(section_head(
            lang,
            tr(lang, "ds.palette.section_title"),
            tr(lang, "ds.palette.section_subtitle"),
            "cell_ui::palette",
            "verge-ds-copy-palette",
            dark,
        ))
        .child(
            wrap_row(space::_12)
                .w_full()
                .items_stretch()
                .p_n(space::_16)
                .squircle_look(radius::SURFACE, Look::new().fill(bg_muted))
                .children(swatch_cards),
        )
        .child(
            wrap_row(space::_12)
                .w_full()
                .items_stretch()
                .children(delay_cards),
        )
}

fn render_typography_section(
    lang: Lang,
    dark: bool,
    _bg_card: Hsla,
    line_color: Hsla,
    fg: Hsla,
    muted_fg: Hsla,
    cx: &App,
) -> Div {
    let rows: Vec<AnyElement> = TYPE_TIERS
        .iter()
        .map(|&(name, spec, ts, sample)| {
            vstack_full(space::_4)
                .pxy(space::_20, space::_12)
                .child(
                    row_between_gap(space::_12)
                        .flex_wrap()
                        .child(
                            div()
                                .mono()
                                .type_style(style::CAPTION)
                                .text_color(muted_fg)
                                .child(name),
                        )
                        .child(
                            div()
                                .mono()
                                .type_style(style::CAPTION.tabular())
                                .text_color(muted_fg)
                                .child(spec),
                        ),
                )
                .child(
                    div()
                        .type_style(ts)
                        .text_color(fg)
                        .child(sample.resolve(lang)),
                )
                .into_any_element()
        })
        .collect();

    let metrics_strip = wrap_row(space::_16)
        .w_full()
        .p_n(space::_16)
        .squircle_look(
            radius::CARD,
            Look::new()
                .fill(tone_color(c::MUTED, dark))
                .border(role::line::HAIRLINE, line_color),
        )
        .children(
            [
                (tr(lang, "ds.type.metric.download"), "42.8 MB/s", c::INFO),
                (tr(lang, "ds.type.metric.upload"), "6.4 MB/s", c::PRIMARY),
                (tr(lang, "ds.type.metric.latency"), "38 ms", c::SUCCESS),
                (tr(lang, "ds.type.metric.active"), "124", c::FOREGROUND),
            ]
            .into_iter()
            .map(|(title, value, tone)| {
                vstack(space::_4)
                    .flex_1()
                    .min_w_n(width::_160)
                    .child(
                        div()
                            .type_style(style::CAPTION)
                            .text_color(muted_fg)
                            .child(title),
                    )
                    .child(
                        div()
                            .mono()
                            .type_style(style::PAGE.tabular())
                            .text_color(tone_color(tone, dark))
                            .child(value),
                    )
            }),
        );

    vstack_full(space::_16)
        .child(section_head(
            lang,
            tr(lang, "ds.type.section_title"),
            tr(lang, "ds.type.section_subtitle"),
            "cell_ui::tokens::style",
            "verge-ds-copy-type",
            dark,
        ))
        .child(metrics_strip)
        .child(cell_list_group(
            Some(tr(lang, "ds.type.group_title").into()),
            None,
            rows,
            cx,
        ))
}

#[allow(clippy::too_many_arguments)]
fn render_fade_and_frost_section(
    lang: Lang,
    demo: &VergeDemoState,
    demo_handle: &Entity<VergeDemoState>,
    rims_x_handle: &ScrollHandle,
    entity: &WeakEntity<MainView>,
    use_glass: bool,
    dark: bool,
    _bg_card: Hsla,
    bg_muted: Hsla,
    line_color: Hsla,
    fg: Hsla,
    muted_fg: Hsla,
    cx: &App,
) -> Div {
    let width_px = match demo.fade_width.as_ref() {
        "narrow" => 180.0,
        "wide" => 440.0,
        _ => 280.0,
    };
    let width_h = demo_handle.clone();
    let width_e = entity.clone();
    let width_switch = Segmented::new(
        "verge-ds-fade-width",
        vec![
            SegmentItem::new("narrow", tr(lang, "ds.fade.width.narrow")),
            SegmentItem::new("medium", tr(lang, "ds.fade.width.medium")),
            SegmentItem::new("wide", tr(lang, "ds.fade.width.wide")),
        ],
        demo.fade_width.clone(),
    )
    .glass(use_glass)
    .tone(ink(c::CARD, cx))
    .on_change(move |val, _, cx| {
        let next = val.clone();
        width_h.update(cx, |s, _| s.fade_width = next);
        let _ = width_e.update(cx, |_, cx| cx.notify());
    });

    let leading_row = row_between_gap(space::_16)
        .flex_wrap()
        .pxy(space::_20, space::_14)
        .child(
            vstack(space::_2)
                .min_w_0()
                .child(
                    div()
                        .mono()
                        .type_style(style::CAPTION)
                        .text_color(fg)
                        .child("fade_text"),
                )
                .child(
                    div()
                        .type_style(style::NOTE)
                        .text_color(muted_fg)
                        .child(tr(lang, "ds.fade.leading_desc")),
                ),
        )
        .child(
            hstack(space::_8)
                .w(px(width_px))
                .max_w_full()
                .pxy(space::_12, space::_8)
                .squircle_look(radius::LG, Look::new().fill(bg_muted))
                .child(
                    fade_text(
                        "HK-01 · IPLC · Low Latency · Streaming Optimized · Hong Kong BGP",
                        style::BASE,
                        false,
                        fg,
                        cx,
                    )
                    .flex_1(),
                )
                .child(div().flex_shrink_0().child(Icon::ChevronRight.el(I::SM, muted_fg))),
        )
        .into_any_element();

    let tail_row = row_between_gap(space::_16)
        .flex_wrap()
        .pxy(space::_20, space::_14)
        .child(
            vstack(space::_2)
                .min_w_0()
                .child(
                    div()
                        .mono()
                        .type_style(style::CAPTION)
                        .text_color(fg)
                        .child("fade_text_tail"),
                )
                .child(
                    div()
                        .type_style(style::NOTE)
                        .text_color(muted_fg)
                        .child(tr(lang, "ds.fade.tail_desc")),
                ),
        )
        .child(
            hstack(space::_8)
                .w(px(width_px))
                .max_w_full()
                .pxy(space::_12, space::_8)
                .squircle_look(radius::LG, Look::new().fill(bg_muted))
                .child(div().flex_shrink_0().child(Icon::FileText.el(I::SM, muted_fg)))
                .child(
                    fade_text_tail(
                        "/Users/verge/Library/Application Support/verge/profiles/prod-hk-bgp-2027.yaml",
                        style::CAPTION,
                        true,
                        fg,
                        cx,
                    )
                    .flex_1(),
                ),
        )
        .into_any_element();

    let band_row = row_between_gap(space::_16)
        .flex_wrap()
        .pxy(space::_20, space::_14)
        .child(
            vstack(space::_2)
                .min_w_0()
                .child(
                    div()
                        .mono()
                        .type_style(style::CAPTION)
                        .text_color(fg)
                        .child("fade_start / fade_end"),
                )
                .child(
                    div()
                        .type_style(style::NOTE)
                        .text_color(muted_fg)
                        .child(tr(lang, "ds.fade.band_desc")),
                ),
        )
        .child(
            hstack(space::_8)
                .w(px(width_px))
                .max_w_full()
                .pxy(space::_12, space::_8)
                .squircle_look(radius::LG, Look::new().fill(bg_muted).clip())
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .child(
                            div()
                                .whitespace_nowrap()
                                .type_style(style::CAPTION)
                                .text_color(fg)
                                .child(tr(lang, "ds.fade.band_sample")),
                        )
                        .child(fade_start(bg_muted))
                        .child(fade_end(bg_muted)),
                )
                .child(
                    Button::new("verge-ds-copy-fade-end")
                        .variant(ButtonVariant::Icon)
                        .size(ControlSize::Small)
                        .icon(Icon::Copy)
                        .on_click(move |_, _, cx| copy_and_toast(lang, "cell_bridge::fade_end", cx)),
                ),
        )
        .into_any_element();

    let left_nudge_h = rims_x_handle.clone();
    let left_nudge_e = entity.clone();
    let right_nudge_h = rims_x_handle.clone();
    let right_nudge_e = entity.clone();

    let strip_chips: Vec<AnyElement> = [
        (tr(lang, "ds.chip.overview"), Icon::Dashboard),
        (tr(lang, "ds.chip.proxies"), Icon::Globe),
        (tr(lang, "ds.chip.profiles"), Icon::FileText),
        (tr(lang, "ds.chip.rules"), Icon::BookOpen),
        (tr(lang, "ds.chip.connections"), Icon::Network),
        (tr(lang, "ds.chip.test"), Icon::Bolt),
        ("MitM", Icon::Inspect),
        (tr(lang, "ds.chip.logs"), Icon::SquareTerminal),
        (tr(lang, "ds.chip.settings"), Icon::Settings),
        (tr(lang, "ds.chip.design"), Icon::Palette),
        ("TUN", Icon::Shield),
        ("TLS", Icon::Lock),
        ("DNS", Icon::Compass),
        ("MCP", Icon::Cpu),
    ]
    .into_iter()
    .enumerate()
    .map(|(ix, (label_text, icon))| {
        click_row(("verge-ds-rim-chip", ix), space::_6)
            .flex_shrink_0()
            .h_n(space::_32)
            .px_n(space::_12)
            .on_click(move |_, _, cx| {
                push_toast(
                    ToastKind::Info,
                    i18n::fmt(lang, "ds.toast.selected", &[("item", label_text)]),
                    cx,
                );
            })
            .child(icon.el(I::SM, muted_fg))
            .child(
                div()
                    .whitespace_nowrap()
                    .type_style(style::LABEL)
                    .text_color(fg)
                    .child(label_text),
            )
            .capsule_look(
                Look::new()
                    .fill(bg_muted)
                    .border(role::line::HAIRLINE, line_color)
                    .hover(tone_color(c::ACCENT, dark)),
            )
            .into_any_element()
    })
    .collect();

    let rims_x_strip = ScrollFrostFrame {
        child: div()
            .id("verge-ds-rims-x-scroll")
            .w_full()
            .overflow_x_scroll()
            .track_scroll(rims_x_handle)
            .child(
                hstack(space::_8)
                    .py_n(space::_4)
                    .px_n(space::_4)
                    .children(strip_chips),
            )
            .into_any_element(),
        handle: rims_x_handle.clone(),
        tone: ink(c::CARD, cx),
        mode: FrostFrameMode::HorizontalRims,
    };

    let rims_x_row = vstack_full(space::_10)
        .pxy(space::_20, space::_14)
        .child(
            row_between_gap(space::_12)
                .flex_wrap()
                .child(
                    vstack(space::_2)
                        .min_w_0()
                        .child(
                            div()
                                .mono()
                                .type_style(style::CAPTION)
                                .text_color(fg)
                                .child("icon_rims_x"),
                        )
                        .child(
                            div()
                                .type_style(style::NOTE)
                                .text_color(muted_fg)
                                .child(tr(lang, "ds.fade.rims_x_desc")),
                        ),
                )
                .child(
                    hstack(space::_6)
                        .child(
                            Button::new("verge-ds-rims-x-left")
                                .variant(ButtonVariant::Icon)
                                .size(ControlSize::Small)
                                .icon(Icon::Back)
                                .on_click(move |_, _, cx| {
                                    let cur = -f32::from(left_nudge_h.offset().x);
                                    let next = (cur - 180.0).max(0.0);
                                    left_nudge_h.set_offset(point(px(-next), px(0.)));
                                    let _ = left_nudge_e.update(cx, |_, cx| cx.notify());
                                }),
                        )
                        .child(
                            Button::new("verge-ds-rims-x-right")
                                .variant(ButtonVariant::Icon)
                                .size(ControlSize::Small)
                                .icon(Icon::ChevronRight)
                                .on_click(move |_, _, cx| {
                                    let cur = -f32::from(right_nudge_h.offset().x);
                                    let max = f32::from(right_nudge_h.max_offset().x).max(0.0);
                                    let next = (cur + 180.0).min(max);
                                    right_nudge_h.set_offset(point(px(-next), px(0.)));
                                    let _ = right_nudge_e.update(cx, |_, cx| cx.notify());
                                }),
                        ),
                ),
        )
        .child(div().w_full().min_w_0().child(rims_x_strip))
        .into_any_element();

    vstack_full(space::_16)
        .child(section_head(
            lang,
            tr(lang, "ds.fade.section_title"),
            tr(lang, "ds.fade.section_subtitle"),
            "cell_bridge::fade_text",
            "verge-ds-copy-fade",
            dark,
        ))
        .child(cell_list_group(
            Some(tr(lang, "ds.fade.group_title").into()),
            Some(width_switch.into_any_element()),
            vec![leading_row, tail_row, band_row, rims_x_row],
            cx,
        ))
}

#[allow(clippy::too_many_arguments)]
fn render_controls_and_radii(
    lang: Lang,
    demo: &VergeDemoState,
    demo_handle: &Entity<VergeDemoState>,
    search_input: &Entity<InputState>,
    form_input: &Entity<InputState>,
    entity: &WeakEntity<MainView>,
    use_glass: bool,
    dark: bool,
    bg_card: Hsla,
    bg_window: Hsla,
    bg_muted: Hsla,
    line_color: Hsla,
    fg: Hsla,
    muted_fg: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let sw_sys_h = demo_handle.clone();
    let sw_sys_e = entity.clone();
    let sw_tun_h = demo_handle.clone();
    let sw_tun_e = entity.clone();
    let sw_ipv6_h = demo_handle.clone();
    let sw_ipv6_e = entity.clone();

    let switches_card = cell_list_group(
        Some(tr(lang, "ds.controls.switches_title").into()),
        None,
        vec![
            row_between_gap(space::_12)
                .pxy(space::_20, space::_14)
                .child(
                    div()
                        .type_style(style::BASE)
                        .text_color(fg)
                        .child(tr(lang, "ds.controls.sw_sys_proxy")),
                )
                .child(
                    Switch::new("verge-ds-sw-sys", demo.sys_proxy)
                        .size(SwitchSize::Small)
                        .on_change(move |next, _, cx| {
                            sw_sys_h.update(cx, |s, _| s.sys_proxy = next);
                            let _ = sw_sys_e.update(cx, |_, cx| cx.notify());
                            push_toast(
                                ToastKind::Info,
                                i18n::fmt(
                                    lang,
                                    "ds.toast.toggled",
                                    &[
                                        ("name", tr(lang, "ds.controls.name_sys_proxy")),
                                        (
                                            "state",
                                            tr(
                                                lang,
                                                if next {
                                                    "ds.controls.state_on"
                                                } else {
                                                    "ds.controls.state_off"
                                                },
                                            ),
                                        ),
                                    ],
                                ),
                                cx,
                            );
                        }),
                )
                .into_any_element(),
            row_between_gap(space::_12)
                .pxy(space::_20, space::_14)
                .child(
                    div()
                        .type_style(style::BASE)
                        .text_color(fg)
                        .child(tr(lang, "ds.controls.sw_tun_mode")),
                )
                .child(
                    Switch::new("verge-ds-sw-tun", demo.tun_mode)
                        .size(SwitchSize::Medium)
                        .on_change(move |next, _, cx| {
                            sw_tun_h.update(cx, |s, _| s.tun_mode = next);
                            let _ = sw_tun_e.update(cx, |_, cx| cx.notify());
                            push_toast(
                                ToastKind::Info,
                                i18n::fmt(
                                    lang,
                                    "ds.toast.toggled",
                                    &[
                                        ("name", tr(lang, "ds.controls.name_tun_mode")),
                                        (
                                            "state",
                                            tr(
                                                lang,
                                                if next {
                                                    "ds.controls.state_on"
                                                } else {
                                                    "ds.controls.state_off"
                                                },
                                            ),
                                        ),
                                    ],
                                ),
                                cx,
                            );
                        }),
                )
                .into_any_element(),
            row_between_gap(space::_12)
                .pxy(space::_20, space::_14)
                .child(
                    div()
                        .type_style(style::BASE)
                        .text_color(fg)
                        .child(tr(lang, "ds.controls.sw_ipv6")),
                )
                .child(
                    Switch::new("verge-ds-sw-ipv6", demo.ipv6_enabled)
                        .size(SwitchSize::Large)
                        .on_change(move |next, _, cx| {
                            sw_ipv6_h.update(cx, |s, _| s.ipv6_enabled = next);
                            let _ = sw_ipv6_e.update(cx, |_, cx| cx.notify());
                            push_toast(
                                ToastKind::Info,
                                i18n::fmt(
                                    lang,
                                    "ds.toast.toggled",
                                    &[
                                        ("name", tr(lang, "ds.controls.name_ipv6")),
                                        (
                                            "state",
                                            tr(
                                                lang,
                                                if next {
                                                    "ds.controls.state_on"
                                                } else {
                                                    "ds.controls.state_off"
                                                },
                                            ),
                                        ),
                                    ],
                                ),
                                cx,
                            );
                        }),
                )
                .into_any_element(),
        ],
        cx,
    )
    .flex_1()
    .min_w_n(width::_240);

    let seg_h = demo_handle.clone();
    let seg_e = entity.clone();
    let routing_seg = Segmented::new(
        "verge-ds-routing-mode",
        vec![
            SegmentItem::new("rule", tr(lang, "ds.controls.mode_rule")).icon(Icon::GitBranch),
            SegmentItem::new("global", tr(lang, "ds.controls.mode_global")).icon(Icon::Globe),
            SegmentItem::new("direct", tr(lang, "ds.controls.mode_direct")).icon(Icon::Bolt),
        ],
        demo.routing_mode.clone(),
    )
    .glass(use_glass)
    .tone(ink(c::CARD, cx))
    .on_change(move |val, _, cx| {
        let next = val.clone();
        let mode_label = routing_mode_label(lang, next.as_ref());
        seg_h.update(cx, |s, _| s.routing_mode = next);
        let _ = seg_e.update(cx, |_, cx| cx.notify());
        push_toast(
            ToastKind::Success,
            i18n::fmt(lang, "ds.toast.routing_mode", &[("mode", mode_label)]),
            cx,
        );
    });

    let buttons_card = cell_list_group(
        Some(tr(lang, "ds.controls.buttons_title").into()),
        None,
        vec![
            wrap_row(space::_8)
                .pxy(space::_20, space::_14)
                .child(
                    Button::new("verge-ds-btn-primary")
                        .variant(ButtonVariant::Primary)
                        .size(ControlSize::Small)
                        .leading(Icon::Activity)
                        .label(tr(lang, "ds.controls.btn_diagnostics"))
                        .on_click(move |_, _, cx| copy_and_toast(lang, "ButtonVariant::Primary", cx)),
                )
                .child(
                    Button::new("verge-ds-btn-secondary")
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Small)
                        .leading(Icon::RotateCw)
                        .label(tr(lang, "ds.controls.btn_refresh"))
                        .on_click(move |_, _, cx| {
                            copy_and_toast(lang, "ButtonVariant::Secondary", cx)
                        }),
                )
                .child(
                    Button::new("verge-ds-btn-glass")
                        .variant(ButtonVariant::Glass)
                        .size(ControlSize::Small)
                        .label(tr(lang, "ds.controls.btn_glass"))
                        .on_click(move |_, _, cx| copy_and_toast(lang, "ButtonVariant::Glass", cx)),
                )
                .child(
                    Button::new("verge-ds-btn-photon")
                        .variant(ButtonVariant::Photon)
                        .size(ControlSize::Small)
                        .leading(Icon::Bolt)
                        .label(tr(lang, "ds.controls.btn_photon"))
                        .on_click(move |_, _, cx| copy_and_toast(lang, "ButtonVariant::Photon", cx)),
                )
                .child(
                    Button::new("verge-ds-btn-danger")
                        .variant(ButtonVariant::Danger)
                        .size(ControlSize::Small)
                        .leading(Icon::Trash)
                        .label(tr(lang, "ds.controls.btn_close_all"))
                        .on_click(move |_, _, cx| copy_and_toast(lang, "ButtonVariant::Danger", cx)),
                )
                .child(
                    Button::new("verge-ds-btn-icon")
                        .variant(ButtonVariant::Icon)
                        .icon(Icon::Settings)
                        .on_click(move |_, _, cx| copy_and_toast(lang, "ButtonVariant::Icon", cx)),
                )
                .into_any_element(),
            div().pxy(space::_20, space::_14).child(routing_seg).into_any_element(),
            wrap_row(space::_8)
                .pxy(space::_20, space::_14)
                .child(
                    Badge::new(tr(lang, "ds.controls.badge_running"))
                        .variant(BadgeVariant::Success)
                        .dot(true),
                )
                .child(
                    Badge::new(tr(lang, "ds.controls.badge_upgrade"))
                        .variant(BadgeVariant::Warning)
                        .dot(true),
                )
                .child(
                    Badge::new(tr(lang, "ds.controls.badge_error"))
                        .variant(BadgeVariant::Danger)
                        .dot(true),
                )
                .child(
                    Badge::new(tr(lang, "ds.controls.badge_info"))
                        .variant(BadgeVariant::Info)
                        .icon(Icon::Info),
                )
                .child(
                    Badge::new(tr(lang, "ds.controls.badge_primary"))
                        .variant(BadgeVariant::Primary)
                        .icon(Icon::CheckOk),
                )
                .child(
                    Badge::new(tr(lang, "ds.controls.badge_tinted"))
                        .variant(BadgeVariant::Tinted)
                        .icon(Icon::Shield),
                )
                .child(
                    Badge::new(tr(lang, "ds.controls.badge_secondary"))
                        .variant(BadgeVariant::Secondary)
                        .icon(Icon::Cpu),
                )
                .child(
                    Badge::new(tr(lang, "ds.controls.badge_outline"))
                        .variant(BadgeVariant::Outline)
                        .icon(Icon::Wifi),
                )
                .into_any_element(),
        ],
        cx,
    )
    .flex_1()
    .min_w_n(width::_280);

    let sel_h = demo_handle.clone();
    let sel_e = entity.clone();
    let protocol_select = Select::new(
        "verge-ds-select-pill",
        vec![
            SelectItem::new("mixed", tr(lang, "ds.controls.proto_mixed")),
            SelectItem::new("http", tr(lang, "ds.controls.proto_http")),
            SelectItem::new("socks5", tr(lang, "ds.controls.proto_socks5")),
            SelectItem::new("tun", tr(lang, "ds.controls.proto_tun")),
        ],
        demo.protocol.clone(),
    )
    .variant(SelectVariant::Pill)
    .size(ControlSize::Small)
    .width(196.)
    .on_change(move |val, _, cx| {
        let next = val.clone();
        let proto_label = protocol_label(lang, next.as_ref());
        sel_h.update(cx, |s, _| s.protocol = next);
        let _ = sel_e.update(cx, |_, cx| cx.notify());
        push_toast(
            ToastKind::Info,
            i18n::fmt(lang, "ds.toast.protocol", &[("protocol", proto_label)]),
            cx,
        );
    });

    let menu_label = menu_action_label(lang, demo.menu_action.as_ref());
    let menu_h = demo_handle.clone();
    let menu_e = entity.clone();
    let menu_active_id = demo.menu_action.clone();
    let dropdown_demo = cell_dropdown(
        "verge-ds-menu-demo",
        Placement::new(Side::Below, Align::Start),
        window,
        cx,
        |is_open, toggle| {
            crate::cell_bridge::CellMenuPillTrigger::new(
                "verge-ds-menu-trigger",
                menu_label,
                Some(Icon::Sliders),
                is_open,
                is_open,
                toggle,
            )
            .into_any_element()
        },
        move |dismiss| {
            let mut menu = Menu::new("verge-ds-actions-menu").width(196.);
            for (ix, (action_id, label_text, icon, destructive)) in [
                ("ping_all", tr(lang, "ds.menu.ping_all"), Icon::Activity, false),
                ("reload_core", tr(lang, "ds.menu.reload_core"), Icon::RotateCw, false),
                (
                    "export_diagnostics",
                    tr(lang, "ds.menu.export_diagnostics"),
                    Icon::Download,
                    false,
                ),
                (
                    "clear_connections",
                    tr(lang, "ds.menu.clear_connections"),
                    Icon::Trash,
                    true,
                ),
            ]
            .into_iter()
            .enumerate()
            {
                let active = menu_active_id.as_ref() == action_id;
                let h = menu_h.clone();
                let e = menu_e.clone();
                let d = dismiss.clone();
                menu = menu.item(
                    MenuItem::new(("verge-ds-menu-item", ix), label_text)
                        .icon(icon)
                        .active(active)
                        .destructive(destructive)
                        .trailing(active.then_some(Icon::Check))
                        .on_click(move |_, window, cx| {
                            d(window, cx);
                            h.update(cx, |s, _| s.menu_action = action_id.into());
                            let _ = e.update(cx, |_, cx| cx.notify());
                            push_toast(
                                ToastKind::Success,
                                i18n::fmt(lang, "ds.toast.selected", &[("item", label_text)]),
                                cx,
                            );
                        }),
                );
            }
            menu
        },
    );

    let inputs_card = cell_list_group(
        Some(tr(lang, "ds.controls.inputs_title").into()),
        None,
        vec![
            wrap_row(space::_12)
                .w_full()
                .pxy(space::_20, space::_16)
                .items_center()
                .child(div().flex_1().min_w_n(width::_240).child(SearchField::new(search_input).hint("⌘K")))
                .child(div().w_n(width::_240).child(CellInput::new(form_input).size(ControlSize::Small)))
                .child(protocol_select)
                .child(dropdown_demo)
                .into_any_element(),
            row_between_gap(space::_12)
                .pxy(space::_20, space::_12)
                .child(
                    div()
                        .type_style(style::NOTE)
                        .text_color(muted_fg)
                        .child(tr(lang, "ds.controls.divider_note")),
                )
                .child(
                    div()
                        .mono()
                        .type_style(style::CAPTION)
                        .text_color(fg)
                        .child("mx(20px) · 1px HAIRLINE_SUBTLE"),
                )
                .into_any_element(),
        ],
        cx,
    );
    let _ = bg_card;

    let radii_cards = RADII_SPECS.iter().enumerate().map(|(i, &(name, r, desc_key))| {
        click_col(("verge-ds-radius", i), space::_8)
            .flex_1()
            .min_w_n(width::_160)
            .p_n(space::_14)
            .on_click(move |_, _, cx| copy_and_toast(lang, name, cx))
            .child(
                div()
                    .w_full()
                    .h_n(space::_40)
                    .squircle_look(
                        r,
                        Look::new()
                            .fill(bg_muted)
                            .border(role::line::HAIRLINE, tone_color(c::HAIRLINE_STRONG, dark)),
                    ),
            )
            .child(
                div()
                    .mono()
                    .type_style(style::CAPTION)
                    .text_color(fg)
                    .child(name),
            )
            .child(
                div()
                    .type_style(style::CAPTION)
                    .text_color(muted_fg)
                    .child(tr(lang, desc_key)),
            )
            .squircle_look(
                radius::CARD,
                Look::new()
                    .fill(bg_card)
                    .border(role::line::HAIRLINE, line_color),
            )
    });

    vstack_full(space::_16)
        .child(section_head(
            lang,
            tr(lang, "ds.controls.section_title"),
            tr(lang, "ds.controls.section_subtitle"),
            "cell_ui::prelude::*",
            "verge-ds-copy-controls",
            dark,
        ))
        .child(
            wrap_row(space::_16)
                .w_full()
                .items_stretch()
                .child(switches_card)
                .child(buttons_card),
        )
        .child(inputs_card)
        .child(
            vstack_full(space::_12)
                .p_n(space::_16)
                .squircle_look(radius::SURFACE, Look::new().fill(bg_window))
                .child(wrap_row(space::_12).w_full().items_stretch().children(radii_cards)),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_hugeicons_gallery(
    lang: Lang,
    dark: bool,
    bg_card: Hsla,
    bg_muted: Hsla,
    line_color: Hsla,
    fg: Hsla,
    muted_fg: Hsla,
    cx: &App,
) -> Div {
    let groups = ICON_GROUPS.iter().enumerate().map(|(gi, &(title_key, entries))| {
        let tiles = entries.iter().enumerate().map(|(ii, entry)| {
            let icon = entry.variant;
            let symbol = entry.symbol;
            let slug = entry.slug;
            click_row(("verge-ds-icon", gi * 100 + ii), space::_10)
                .flex_1()
                .min_w_n(width::_160)
                .pxy(space::_10, space::_8)
                .on_click(move |_, _, cx| copy_and_toast(lang, symbol, cx))
                .child(
                    center_sq(space::_32)
                        .child(icon.el(I::XL, fg))
                        .squircle_look(radius::MD, Look::new().fill(bg_muted)),
                )
                .child(
                    vstack(space::_2)
                        .min_w_0()
                        .flex_1()
                        .child(
                            fade_text(
                                symbol.strip_prefix("Icon::").unwrap_or(symbol),
                                style::CAPTION,
                                true,
                                fg,
                                cx,
                            )
                            .w_full(),
                        )
                        .child(fade_text(slug, style::CAPTION, true, muted_fg, cx).w_full()),
                )
                .squircle_look(
                    radius::LG,
                    Look::new()
                        .fill(bg_card)
                        .border(role::line::HAIRLINE, line_color)
                        .hover(tone_color(c::ACCENT, dark)),
                )
        });

        vstack_full(space::_10)
            .child(
                div()
                    .type_style(style::LABEL)
                    .text_color(muted_fg)
                    .child(tr(lang, title_key)),
            )
            .child(wrap_row(space::_8).w_full().items_stretch().children(tiles))
    });

    vstack_full(space::_20)
        .child(section_head(
            lang,
            tr(lang, "ds.icons.section_title"),
            tr(lang, "ds.icons.section_subtitle"),
            "cell_ui::Icon",
            "verge-ds-copy-icons",
            dark,
        ))
        .children(groups)
        .child(
            div()
                .type_style(style::CAPTION)
                .text_color(muted_fg)
                .child(tr(lang, "ds.icons.footer")),
        )
}
