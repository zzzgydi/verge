// [INPUT]: 依赖 cell_ui（showcase、palette、tokens、theme、typeface、frosted、skin、push_toast、SearchField、Input、Select、Menu、Button、Switch、Segmented、Badge、ScrollBody、Icon、TwExt、TwSurfaceExt），gpui_kit，crate::cell_bridge（cell_dropdown、cell_menu_pill_trigger、delay_tone）与 crate::view::MainView。
// [OUTPUT]: 导出 DesignSystemState 状态结构体与 render(view, window, cx) 渲染入口，承载 12 分区 Cell UI ShowcaseView 与 Verge × Cell 暮紫品牌体系（#796295 / #C9ABE6）、交互控件展台与 64 枚 Hugeicons Stroke Rounded 图库。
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
    TypeStyle, center_sq, click_col, click_row, frosted, hstack, label, push_toast,
    row_between_gap, style, typeface, vstack, vstack_full, wrap_row,
};
use gpui_kit::component::input::InputState;
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Div, Entity, Hsla, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div,
    prelude::FluentBuilder as _, rgba,
};

use crate::cell_bridge::{cell_dropdown, cell_menu_pill_trigger, delay_tone};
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
            menu_action: "Ping All".into(),
            sys_proxy: true,
            tun_mode: false,
            ipv6_enabled: true,
        }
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

fn copy_and_toast(symbol: &'static str, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(symbol.to_string()));
    push_toast(ToastKind::Success, format!("已复制 {symbol}"), cx);
}

fn section_head(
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
                .child(div().type_style(style::TITLE).text_color(fg).child(title))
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
                .on_click(move |_, _, cx| copy_and_toast(chip, cx)),
        )
}

const PALETTE_SWATCHES: [(&str, &str, &str, Tone, Tone); 12] = [
    (
        "Canvas",
        "palette::BACKGROUND",
        "页面主底",
        c::BACKGROUND,
        c::FOREGROUND,
    ),
    (
        "Window",
        "palette::WINDOW",
        "外壳框架",
        c::WINDOW,
        c::FOREGROUND,
    ),
    (
        "Card",
        "palette::CARD",
        "标准表面",
        c::CARD,
        c::FOREGROUND,
    ),
    (
        "Muted",
        "palette::MUTED",
        "内凹井底",
        c::MUTED,
        c::FOREGROUND,
    ),
    (
        "Hairline",
        "palette::HAIRLINE",
        "1px 细边",
        c::HAIRLINE,
        c::FOREGROUND,
    ),
    (
        "Primary",
        "palette::PRIMARY",
        "Verge 暮紫主色 · #796295 / #C9ABE6",
        c::PRIMARY,
        c::PRIMARY_FOREGROUND,
    ),
    (
        "Primary Hover",
        "palette::PRIMARY_HOVER",
        "暮紫悬停态",
        c::PRIMARY_HOVER,
        c::PRIMARY_FOREGROUND,
    ),
    (
        "Excite Wash",
        "palette::EXCITE_WASH",
        "柔紫轻洗底",
        c::EXCITE_WASH,
        c::FOREGROUND,
    ),
    (
        "Success",
        "palette::SUCCESS",
        "正常/低延迟",
        c::SUCCESS,
        c::INVERSE,
    ),
    (
        "Warning",
        "palette::WARNING",
        "告警/中延迟",
        c::WARNING,
        c::SCRIM,
    ),
    (
        "Destructive",
        "palette::DESTRUCTIVE",
        "危险/失败",
        c::DESTRUCTIVE,
        c::DESTRUCTIVE_FOREGROUND,
    ),
    (
        "Info",
        "palette::INFO",
        "克制板蓝 · #4C74B8 / #7BA7EB",
        c::INFO,
        c::INVERSE,
    ),
];

const DELAY_TIERS: [(&str, &str, u32, &str); 4] = [
    ("< 200 ms", "优 · Fast", 68, "palette::SUCCESS"),
    ("200–799 ms", "良 · Normal", 342, "palette::WARNING"),
    ("≥ 800 ms", "慢 · Slow", 980, "palette::PRIMARY"),
    ("Failed", "超时 · Timeout", 0, "palette::DESTRUCTIVE"),
];

const TYPE_TIERS: [(&str, &str, TypeStyle, &str); 11] = [
    ("style::HERO", "36 / 44 · Regular", style::HERO, "Verge 代理内核"),
    ("style::PAGE", "28 / 36 · Regular", style::PAGE, "网络工作台"),
    ("style::HEAD", "22 / 28 · Regular", style::HEAD, "节点延迟矩阵"),
    ("style::TITLE", "16 / 22 · Medium", style::TITLE, "分流规则与策略组"),
    (
        "style::PROSE",
        "16 / 26 · Regular",
        style::PROSE,
        "以克制的黑白灰纸面层级与超椭圆角承载高频网络遥测数据。",
    ),
    (
        "style::BODY",
        "14 / 22 · Regular",
        style::BODY,
        "所有实时速率、延迟与连接计数均启用 OpenType 等宽数字，零跳动。",
    ),
    (
        "style::BASE",
        "14 / 20 · Regular",
        style::BASE,
        "系统代理 · TUN 模式 · 本地监听端口 7890",
    ),
    (
        "style::CHAT",
        "13 / 20 · Regular",
        style::CHAT,
        "RULE-SET,apple,DIRECT · MATCH,Proxy",
    ),
    (
        "style::NOTE",
        "12 / 18 · Regular",
        style::NOTE,
        "上次测速 12 秒前 · 共 48 个可用节点",
    ),
    (
        "style::LABEL",
        "12 / 16 · Regular",
        style::LABEL,
        "筛选 · 排序 · 测速 · 复制配置",
    ),
    (
        "style::CAPTION",
        "11 / 16 · Regular",
        style::CAPTION,
        "MIHOMO · HTTP/SOCKS5 · IPv4/IPv6",
    ),
];

const RADII_SPECS: [(&str, f32, &str); 5] = [
    ("radius::SM", radius::SM, "4px · 静音小签"),
    ("radius::MD", radius::MD, "6px · 菜单/代码井"),
    ("radius::LG", radius::LG, "10px · 控件/PEER"),
    ("radius::CARD", radius::CARD, "14px · 标准卡片"),
    ("radius::SURFACE", radius::SURFACE, "24px · 主面板容器"),
];

struct IconEntry {
    variant: Icon,
    symbol: &'static str,
    slug: &'static str,
}

const ICON_GROUPS: [(&str, &[IconEntry]); 4] = [
    (
        "导航与壳层 · Navigation & Shell (16)",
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
        "动作与控件 · Actions & Controls (16)",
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
        "网络与遥测 · Verge Network & Telemetry (16)",
        &[
            IconEntry { variant: Icon::Activity, symbol: "Icon::Activity", slug: "activity" },
            IconEntry { variant: Icon::Bolt, symbol: "Icon::Bolt", slug: "bolt" },
            IconEntry { variant: Icon::Sparkles, symbol: "Icon::Sparkles", slug: "sparkles" },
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
        "状态、安全与外观 · Status, Security & Appearance (16)",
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
    let verge_tab = view.design_system.verge_tab;
    let entity = cx.entity().downgrade();
    let use_glass = !frosted::reduced(cx);
    let system_dark = is_dark(cx);

    let mode_items = vec![
        SegmentItem::new("showcase", "Cell UI 展台 (12 分区)").icon(Icon::Sparkles),
        SegmentItem::new("verge", "Verge × Cell 体系").icon(Icon::Layers),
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
        .fixed_box()
        .w_full()
        .pxy(space::_16, space::_10)
        .bg_card(cx)
        .hairline_b(cx)
        .child(
            hstack(space::_10)
                .min_w_0()
                .child(Icon::Palette.el(I::LG, ink(c::FOREGROUND, cx)))
                .child(label("Verge Design System", style::BASE_MEDIUM, cx).shrink0())
                .child(
                    Badge::new(if system_dark { "Dark" } else { "Light" })
                        .variant(BadgeVariant::Outline)
                        .icon(if system_dark { Icon::Moon } else { Icon::Sun }),
                )
                .child(
                    Badge::new("Cell GPUI · Hugeicons")
                        .variant(BadgeVariant::Secondary),
                ),
        )
        .child(mode_switch);

    let body: AnyElement = if verge_tab {
        render_verge_system(entity, use_glass, system_dark, window, cx)
    } else {
        render_cell_showcase(view, entity)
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

fn render_cell_showcase(view: &MainView, entity: WeakEntity<MainView>) -> AnyElement {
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
        .title("Cell UI 设计系统")
        .scroll_epoch(view.design_system.scroll_epoch)
        .nav_epoch(view.design_system.nav_epoch)
        .into_any_element()
}

fn render_verge_system(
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
        SegmentItem::new("auto", "跟随系统").icon(Icon::Monitor),
        SegmentItem::new("light", "Light 亮色").icon(Icon::Sun),
        SegmentItem::new("dark", "Dark 暗色").icon(Icon::Moon),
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
                        .child("Verge × Cell 桌面设计体系"),
                )
                .child(
                    div()
                        .type_style(style::BODY)
                        .text_color(muted_fg)
                        .child(format!(
                            "Verge 暮紫品牌色 (#796295 / #C9ABE6) × Cell 纸面/黑曜单色阶 · {} + {} · 预览极性: {}",
                            typeface::BRAND,
                            typeface::MONO,
                            if preview_dark { "Dark" } else { "Light" }
                        )),
                ),
        )
        .child(polarity_switch);

    let search_input = window.use_keyed_state("verge-ds-search-input", cx, |window, cx| {
        InputState::new(window, cx).placeholder("Search nodes, rules, settings…")
    });
    let form_input = window.use_keyed_state("verge-ds-form-input", cx, |window, cx| {
        InputState::new(window, cx).placeholder("127.0.0.1:7897")
    });

    let palette_section = render_palette_and_telemetry(preview_dark, bg_muted, bg_card, line_color, fg, muted_fg);
    let type_section = render_typography_section(preview_dark, bg_card, line_color, fg, muted_fg);
    let controls_section = render_controls_and_radii(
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
    let icons_section = render_hugeicons_gallery(preview_dark, bg_card, bg_muted, line_color, fg, muted_fg);

    ScrollBody::new("verge-ds-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .w_full()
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
                .child(controls_section)
                .child(icons_section),
        )
        .into_any_element()
}

fn render_palette_and_telemetry(
    dark: bool,
    bg_muted: Hsla,
    bg_card: Hsla,
    line_color: Hsla,
    fg: Hsla,
    muted_fg: Hsla,
) -> Div {
    let swatch_cards = PALETTE_SWATCHES
        .iter()
        .enumerate()
        .map(|(i, &(name, symbol, hint, fill, sample_ink))| {
            click_col(("verge-ds-swatch", i), space::_8)
                .flex_1()
                .min_w_n(width::_160)
                .p_n(space::_10)
                .on_click(move |_, _, cx| copy_and_toast(symbol, cx))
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
                                .type_style(style::LABEL_MEDIUM)
                                .text_color(tone_color(sample_ink, dark))
                                .child(name),
                        ),
                )
                .child(
                    vstack(space::_2)
                        .min_w_0()
                        .child(
                            div()
                                .mono()
                                .type_style(style::CAPTION)
                                .text_color(fg)
                                .truncate_line()
                                .child(symbol),
                        )
                        .child(
                            div()
                                .type_style(style::CAPTION)
                                .text_color(muted_fg)
                                .child(hint),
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
        .map(|(i, &(range_label, desc, sample_ms, token_name))| {
            let tone = delay_tone(sample_ms);
            let sample_text = if sample_ms == 0 {
                "Timeout".to_string()
            } else {
                format!("{sample_ms} ms")
            };
            click_col(("verge-ds-delay", i), space::_8)
                .flex_1()
                .min_w_n(width::_160)
                .p_n(space::_14)
                .on_click(move |_, _, cx| copy_and_toast(token_name, cx))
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
                                        .type_style(style::LABEL_MEDIUM)
                                        .text_color(fg)
                                        .child(range_label),
                                ),
                        )
                        .child(
                            div()
                                .mono()
                                .type_style(style::LABEL_MEDIUM.tabular())
                                .text_color(tone_color(tone, dark))
                                .child(sample_text),
                        ),
                )
                .child(
                    div()
                        .type_style(style::CAPTION)
                        .text_color(muted_fg)
                        .child(format!("{desc} · {token_name}")),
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
            "Cell 语义色板与 Verge 延迟分档",
            "点击色卡或延迟分档复制对应令牌常量 · 支持 Light/Dark 实时切换预览",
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
    dark: bool,
    bg_card: Hsla,
    line_color: Hsla,
    fg: Hsla,
    muted_fg: Hsla,
) -> Div {
    let rows = TYPE_TIERS.iter().enumerate().map(|(i, &(name, spec, ts, sample))| {
        vstack_full(space::_4)
            .pxy(space::_16, space::_12)
            .when(i > 0, |d| d.border_t_1().border_color(line_color))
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
            .child(div().type_style(ts).text_color(fg).child(sample))
    });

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
                ("下行速率 Download", "42.8 MB/s", c::INFO),
                ("上行速率 Upload", "6.4 MB/s", c::PRIMARY),
                ("主节点延迟 Latency", "38 ms", c::SUCCESS),
                ("活跃连接 Active", "124", c::FOREGROUND),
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
            "Cell Sans 11 档字阶与 Google Sans Code 等宽遥测",
            "全部字号为整数像素 · 遥测速率/延迟/计数强制启用 tnum 等宽数字",
            "cell_ui::tokens::style",
            "verge-ds-copy-type",
            dark,
        ))
        .child(metrics_strip)
        .child(
            vstack_full(0.0)
                .squircle_look(
                    radius::SURFACE,
                    Look::new()
                        .fill(bg_card)
                        .border(role::line::HAIRLINE, line_color)
                        .clip(),
                )
                .children(rows),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_controls_and_radii(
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

    let switches_card = vstack(space::_12)
        .flex_1()
        .min_w_n(width::_240)
        .p_n(space::_20)
        .squircle_look(
            radius::SURFACE,
            Look::new()
                .fill(bg_card)
                .border(role::line::HAIRLINE, line_color),
        )
        .child(
            div()
                .type_style(style::LABEL_MEDIUM)
                .text_color(fg)
                .child("3D 硬件拟物开关 · Switch"),
        )
        .child(
            row_between_gap(space::_12)
                .child(div().type_style(style::BASE).text_color(fg).child("System Proxy (Small 36×20)"))
                .child(
                    Switch::new("verge-ds-sw-sys", demo.sys_proxy)
                        .size(SwitchSize::Small)
                        .on_change(move |next, _, cx| {
                            sw_sys_h.update(cx, |s, _| s.sys_proxy = next);
                            let _ = sw_sys_e.update(cx, |_, cx| cx.notify());
                            push_toast(
                                ToastKind::Info,
                                if next { "System Proxy 已开启" } else { "System Proxy 已关闭" },
                                cx,
                            );
                        }),
                ),
        )
        .child(
            row_between_gap(space::_12)
                .child(div().type_style(style::BASE).text_color(fg).child("TUN Mode (Medium 44×24)"))
                .child(
                    Switch::new("verge-ds-sw-tun", demo.tun_mode)
                        .size(SwitchSize::Medium)
                        .on_change(move |next, _, cx| {
                            sw_tun_h.update(cx, |s, _| s.tun_mode = next);
                            let _ = sw_tun_e.update(cx, |_, cx| cx.notify());
                            push_toast(
                                ToastKind::Info,
                                if next { "TUN Mode 已开启" } else { "TUN Mode 已关闭" },
                                cx,
                            );
                        }),
                ),
        )
        .child(
            row_between_gap(space::_12)
                .child(div().type_style(style::BASE).text_color(fg).child("IPv6 Routing (Large 52×28)"))
                .child(
                    Switch::new("verge-ds-sw-ipv6", demo.ipv6_enabled)
                        .size(SwitchSize::Large)
                        .on_change(move |next, _, cx| {
                            sw_ipv6_h.update(cx, |s, _| s.ipv6_enabled = next);
                            let _ = sw_ipv6_e.update(cx, |_, cx| cx.notify());
                            push_toast(
                                ToastKind::Info,
                                if next { "IPv6 已开启" } else { "IPv6 已关闭" },
                                cx,
                            );
                        }),
                ),
        );

    let seg_h = demo_handle.clone();
    let seg_e = entity.clone();
    let routing_seg = Segmented::new(
        "verge-ds-routing-mode",
        vec![
            SegmentItem::new("rule", "Rule 规则").icon(Icon::GitBranch),
            SegmentItem::new("global", "Global 全局").icon(Icon::Globe),
            SegmentItem::new("direct", "Direct 直连").icon(Icon::Bolt),
        ],
        demo.routing_mode.clone(),
    )
    .glass(use_glass)
    .tone(ink(c::CARD, cx))
    .on_change(move |val, _, cx| {
        let next = val.clone();
        seg_h.update(cx, |s, _| s.routing_mode = next.clone());
        let _ = seg_e.update(cx, |_, cx| cx.notify());
        push_toast(ToastKind::Success, format!("路由模式切换为 {next}"), cx);
    });

    let buttons_card = vstack(space::_14)
        .flex_1()
        .min_w_n(width::_280)
        .p_n(space::_20)
        .squircle_look(
            radius::SURFACE,
            Look::new()
                .fill(bg_card)
                .border(role::line::HAIRLINE, line_color),
        )
        .child(
            div()
                .type_style(style::LABEL_MEDIUM)
                .text_color(fg)
                .child("奶油胶囊按钮 · 液态玻璃分段 · 状态徽章"),
        )
        .child(
            wrap_row(space::_8)
                .child(
                    Button::new("verge-ds-btn-primary")
                        .variant(ButtonVariant::Primary)
                        .size(ControlSize::Small)
                        .leading(Icon::Sparkles)
                        .label("Diagnostics")
                        .on_click(|_, _, cx| copy_and_toast("ButtonVariant::Primary", cx)),
                )
                .child(
                    Button::new("verge-ds-btn-secondary")
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Small)
                        .leading(Icon::RotateCw)
                        .label("Refresh")
                        .on_click(|_, _, cx| copy_and_toast("ButtonVariant::Secondary", cx)),
                )
                .child(
                    Button::new("verge-ds-btn-glass")
                        .variant(ButtonVariant::Glass)
                        .size(ControlSize::Small)
                        .label("Glass")
                        .on_click(|_, _, cx| copy_and_toast("ButtonVariant::Glass", cx)),
                )
                .child(
                    Button::new("verge-ds-btn-photon")
                        .variant(ButtonVariant::Photon)
                        .size(ControlSize::Small)
                        .leading(Icon::Bolt)
                        .label("Photon")
                        .on_click(|_, _, cx| copy_and_toast("ButtonVariant::Photon", cx)),
                )
                .child(
                    Button::new("verge-ds-btn-danger")
                        .variant(ButtonVariant::Danger)
                        .size(ControlSize::Small)
                        .leading(Icon::Trash)
                        .label("Close All")
                        .on_click(|_, _, cx| copy_and_toast("ButtonVariant::Danger", cx)),
                )
                .child(
                    Button::new("verge-ds-btn-icon")
                        .variant(ButtonVariant::Icon)
                        .icon(Icon::Settings)
                        .on_click(|_, _, cx| copy_and_toast("ButtonVariant::Icon", cx)),
                ),
        )
        .child(routing_seg)
        .child(
            wrap_row(space::_8)
                .child(Badge::new("Running").variant(BadgeVariant::Success).dot(true))
                .child(Badge::new("Upgrade").variant(BadgeVariant::Warning).dot(true))
                .child(Badge::new("Error").variant(BadgeVariant::Danger).dot(true))
                .child(Badge::new("Info").variant(BadgeVariant::Info).icon(Icon::Info))
                .child(Badge::new("Primary").variant(BadgeVariant::Primary).icon(Icon::Sparkles))
                .child(Badge::new("Tinted").variant(BadgeVariant::Tinted).icon(Icon::Shield))
                .child(Badge::new("Secondary").variant(BadgeVariant::Secondary).icon(Icon::Cpu))
                .child(Badge::new("Outline").variant(BadgeVariant::Outline).icon(Icon::Wifi)),
        );

    let sel_h = demo_handle.clone();
    let sel_e = entity.clone();
    let protocol_select = Select::new(
        "verge-ds-select-pill",
        vec![
            SelectItem::new("mixed", "Mixed (HTTP+SOCKS)"),
            SelectItem::new("http", "HTTP Proxy"),
            SelectItem::new("socks5", "SOCKS5"),
            SelectItem::new("tun", "TUN Virtual NIC"),
        ],
        demo.protocol.clone(),
    )
    .variant(SelectVariant::Pill)
    .size(ControlSize::Small)
    .width(196.)
    .on_change(move |val, _, cx| {
        let next = val.clone();
        sel_h.update(cx, |s, _| s.protocol = next.clone());
        let _ = sel_e.update(cx, |_, cx| cx.notify());
        push_toast(ToastKind::Info, format!("协议切换为 {next}"), cx);
    });

    let menu_label = demo.menu_action.clone();
    let menu_h = demo_handle.clone();
    let menu_e = entity.clone();
    let menu_active_label = demo.menu_action.clone();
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
            for (ix, (label_text, icon, destructive)) in [
                ("Ping All", Icon::Activity, false),
                ("Reload Core", Icon::RotateCw, false),
                ("Export Diagnostics", Icon::Download, false),
                ("Clear Connections", Icon::Trash, true),
            ]
            .into_iter()
            .enumerate()
            {
                let active = menu_active_label.as_ref() == label_text;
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
                            h.update(cx, |s, _| s.menu_action = label_text.into());
                            let _ = e.update(cx, |_, cx| cx.notify());
                            push_toast(ToastKind::Success, format!("已选择 {label_text}"), cx);
                        }),
                );
            }
            menu
        },
    );

    let inputs_card = vstack(space::_12)
        .w_full()
        .p_n(space::_20)
        .squircle_look(
            radius::SURFACE,
            Look::new()
                .fill(bg_card)
                .border(role::line::HAIRLINE, line_color),
        )
        .child(
            div()
                .type_style(style::LABEL_MEDIUM)
                .text_color(fg)
                .child("输入原语与浮层菜单 · SearchField / Input / Select (Pill) / Menu"),
        )
        .child(
            wrap_row(space::_12)
                .w_full()
                .items_center()
                .child(div().flex_1().min_w_n(width::_240).child(SearchField::new(search_input).hint("⌘K")))
                .child(div().w_n(width::_240).child(CellInput::new(form_input).size(ControlSize::Small)))
                .child(protocol_select)
                .child(dropdown_demo),
        );

    let radii_cards = RADII_SPECS.iter().enumerate().map(|(i, &(name, r, desc))| {
        click_col(("verge-ds-radius", i), space::_8)
            .flex_1()
            .min_w_n(width::_160)
            .p_n(space::_14)
            .on_click(move |_, _, cx| copy_and_toast(name, cx))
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
                    .child(desc),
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
            "交互原语与 GPU 超椭圆圆角阶",
            "全部控件直出 crates/cell-ui · 物理弹簧、液态玻璃折射与平滑超椭圆曲率",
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

fn render_hugeicons_gallery(
    dark: bool,
    bg_card: Hsla,
    bg_muted: Hsla,
    line_color: Hsla,
    fg: Hsla,
    muted_fg: Hsla,
) -> Div {
    let groups = ICON_GROUPS.iter().enumerate().map(|(gi, &(title, entries))| {
        let tiles = entries.iter().enumerate().map(|(ii, entry)| {
            let icon = entry.variant;
            let symbol = entry.symbol;
            let slug = entry.slug;
            click_row(("verge-ds-icon", gi * 100 + ii), space::_10)
                .flex_1()
                .min_w_n(width::_160)
                .pxy(space::_10, space::_8)
                .on_click(move |_, _, cx| copy_and_toast(symbol, cx))
                .child(
                    center_sq(space::_32)
                        .child(icon.el(I::XL, fg))
                        .squircle_look(radius::MD, Look::new().fill(bg_muted)),
                )
                .child(
                    vstack(space::_2)
                        .min_w_0()
                        .child(
                            div()
                                .mono()
                                .type_style(style::CAPTION)
                                .text_color(fg)
                                .truncate_line()
                                .child(symbol.strip_prefix("Icon::").unwrap_or(symbol)),
                        )
                        .child(
                            div()
                                .mono()
                                .type_style(style::CAPTION)
                                .text_color(muted_fg)
                                .truncate_line()
                                .child(slug),
                        ),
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
                    .type_style(style::LABEL_MEDIUM)
                    .text_color(muted_fg)
                    .child(title),
            )
            .child(wrap_row(space::_8).w_full().items_stretch().children(tiles))
    });

    vstack_full(space::_20)
        .child(section_head(
            "Hugeicons Stroke Rounded 全景图库 (64 枚)",
            "100% 对齐 Cell iOS 图标范式 · 点击任意图砖复制 canonical Icon::* 枚举名",
            "cell_ui::Icon",
            "verge-ds-copy-icons",
            dark,
        ))
        .children(groups)
        .child(
            div()
                .type_style(style::CAPTION)
                .text_color(muted_fg)
                .child("更多内置字形位于 crates/cell-ui/src/foundation/icons.rs。"),
        )
}
