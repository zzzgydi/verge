mod about;
mod accent;
mod actions;
mod automation;
mod components;
pub(crate) mod mcp;
pub(crate) mod mitm;
pub(crate) mod network;
mod qr;
pub(crate) mod system_proxy;
pub(crate) mod tailscale;
mod updates;

use cell_ui::palette as c;
use cell_ui::theme::ink;
use cell_ui::tokens::space;
use cell_ui::{
    Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Empty, EmptySize, Icon, Input as CellInput,
    SearchField, SegmentItem, Segmented, SettingsPage, SidebarButton, Switch, SwitchSize,
    TwExt as _,
};
use crate::appearance::metrics;
use crate::domain::{ApplicationSettings, HelperStatus, SettingsScope, ThemePreference};
use crate::ui::{Page, UiAction};
use components::{
    ScrollEdgeMode, ScrollEdgeOverlay, SettingsSearch, SettingsSection, cell_button_box,
    cell_button_tip, cell_notice_banner, cell_segmented_box, cell_switch_box, field,
};
use gpui_kit::component::{
    WindowExt as _, h_flex, notification::Notification, scroll::ScrollableElement as _, v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use crate::{
    i18n::{self, Lang, tr},
    view::MainView,
};

use super::components::{PageHeader, full_bleed_topbar};

const SETTINGS_NAV_WIDTH: f32 = 192.;
const SETTINGS_NARROW_BREAKPOINT: f32 = 760.;

fn helper_label(lang: Lang, view: &MainView) -> String {
    match &view.state.helper_status {
        Some(HelperStatus::Ready {
            protocol_version,
            helper_version,
            bundled_version,
            upgrade_available,
        }) => i18n::fmt_helper_ready_status(
            lang,
            *protocol_version,
            helper_version.as_deref(),
            bundled_version.as_deref(),
            *upgrade_available,
        ),
        Some(HelperStatus::NotInstalled) => tr(lang, "settings.helper.not_installed").into(),
        Some(HelperStatus::Incompatible {
            reason, message, ..
        }) => i18n::fmt_helper_incompatible(lang, *reason, message),
        None => tr(lang, "common.unknown").into(),
    }
}

fn helper_badge_spec(status: Option<&HelperStatus>) -> (BadgeVariant, bool) {
    match status {
        Some(HelperStatus::Ready {
            upgrade_available: false,
            ..
        }) => (BadgeVariant::Success, true),
        Some(HelperStatus::Ready {
            upgrade_available: true,
            ..
        }) => (BadgeVariant::Warning, true),
        Some(HelperStatus::Incompatible { .. }) => (BadgeVariant::Danger, true),
        Some(HelperStatus::NotInstalled) | None => (BadgeVariant::Secondary, false),
    }
}

pub(crate) struct SettingsExportedToast;

/// Consolidated floating notification for exported diagnostics or application settings,
/// keeping Reveal in Finder and Copy Path actions with zero Settings layout shift.
pub(crate) fn push_settings_exported_notification(
    lang: Lang,
    title_key: &'static str,
    path: String,
    window: &mut Window,
    cx: &mut App,
) {
    if window
        .root::<gpui_kit::component::Root>()
        .flatten()
        .is_none()
    {
        return;
    }
    let reveal_path = path.clone();
    let copy_path = path.clone();
    let note = Notification::success(i18n::fmt_exported(lang, &path))
        .id::<SettingsExportedToast>()
        .title(tr(lang, title_key))
        .autohide(false)
        .content(move |_note, _window, _cx| {
            let reveal_path = reveal_path.clone();
            let copy_path = copy_path.clone();
            h_flex()
                .pt_n(space::_8)
                .gap_n(space::_8)
                .items_center()
                .child(cell_button_box(
                    "reveal-exported-file",
                    Button::new("reveal-exported-file")
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Small)
                        .label(tr(lang, "settings.system.reveal_in_finder"))
                        .on_click(move |_, window, cx| {
                            open_path_in_finder(&reveal_path, true, lang, window, cx);
                        }),
                ))
                .child(cell_button_box(
                    "copy-exported-path",
                    Button::new("copy-exported-path")
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Small)
                        .leading(Icon::Copy)
                        .label(tr(lang, "settings.system.copy_path"))
                        .on_click(move |_, window, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_path.clone()));
                            window.push_notification(
                                Notification::success(tr(lang, "settings.system.path_copied")),
                                cx,
                            );
                        }),
                ))
                .into_any_element()
        });
    window.push_notification(note, cx);
}

fn open_path_in_finder(path: &str, reveal: bool, lang: Lang, window: &mut Window, cx: &mut App) {
    let target = std::path::Path::new(path);
    if !target.exists() {
        window.push_notification(
            Notification::error(tr(lang, "settings.system.path_not_found")),
            cx,
        );
        return;
    }
    let mut command = std::process::Command::new("/usr/bin/open");
    if reveal {
        command.arg("-R");
    }
    command.arg(target);
    match command.spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(error) => {
            window.push_notification(
                Notification::error(format!(
                    "{}: {error}",
                    tr(lang, "settings.system.open_failed")
                )),
                cx,
            );
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettingsCategory {
    General,
    Network,
    Tailscale,
    Automation,
    Mcp,
    Mitm,
    Core,
    System,
    About,
}

const CATEGORIES: [(SettingsCategory, &str, &str, Icon); 9] = [
    (
        SettingsCategory::General,
        "settings.group.general",
        "settings.nav.general",
        Icon::Settings,
    ),
    (
        SettingsCategory::Network,
        "settings.group.network",
        "settings.group.network",
        Icon::Network,
    ),
    (
        SettingsCategory::Tailscale,
        "ts.title",
        "ts.title",
        Icon::Globe,
    ),
    (
        SettingsCategory::Automation,
        "settings.group.automation",
        "settings.group.automation",
        Icon::Bolt,
    ),
    (
        SettingsCategory::Mcp,
        "settings.group.mcp",
        "settings.nav.mcp",
        Icon::Bot,
    ),
    (
        SettingsCategory::Mitm,
        "settings.group.mitm",
        "settings.nav.mitm",
        Icon::Shield,
    ),
    (
        SettingsCategory::Core,
        "settings.group.core",
        "settings.nav.core",
        Icon::Cpu,
    ),
    (
        SettingsCategory::System,
        "settings.group.system",
        "settings.group.system",
        Icon::Monitor,
    ),
    (
        SettingsCategory::About,
        "settings.group.about",
        "settings.nav.about",
        Icon::Info,
    ),
];

pub fn render(view: &MainView, window: &mut Window, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let hairline_subtle = ink(c::HAIRLINE_SUBTLE, cx);
    let content_bg = ink(c::BACKGROUND, cx);
    let sidebar_width = if view.sidebar_collapsed() {
        metrics::SIDEBAR_COLLAPSED_WIDTH
    } else {
        metrics::SIDEBAR_EXPANDED_WIDTH
    };
    let chrome_inset = metrics::WINDOW_INSET + 2.;
    let content_width = f32::from(window.bounds().size.width) - sidebar_width - chrome_inset;
    let narrow = content_width < SETTINGS_NARROW_BREAKPOINT;
    let topbar = render_topbar(view, narrow, hairline_subtle, lang);

    let Some(snapshot) = view.state.application_settings.clone() else {
        return v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(topbar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .p_n(space::_24)
                    .child(super::skeleton_rows(4)),
            )
            .into_any_element();
    };
    let dev = crate::identity::AppChannel::current().is_dev();
    let settings = snapshot.settings;
    let data_directory = snapshot.data_directory;
    let app_version = snapshot.app_version;
    let network_scene_status = snapshot.network_scene_status;
    let diagnostic_path = format!("{data_directory}/diagnostics.json");
    let settings_export_path = format!("{data_directory}/settings-export.json");

    let raw_query = view.settings_search.read(cx).value();
    let search = SettingsSearch::new(raw_query.as_ref());
    let search_active = search.is_active();

    let sections: Vec<SettingsSection> = if search_active {
        let mut all = Vec::with_capacity(14);
        all.push(build_general_section(
            view, &settings, dev, lang, window, cx,
        ));
        all.push(network::render(view, cx));
        all.extend(tailscale::render(view, &search, cx));
        all.extend(automation::render(
            view,
            &settings,
            &network_scene_status,
            lang,
            window,
            cx,
        ));
        all.extend(mcp::render(view, &search, cx));
        all.extend(mitm::render(view, &search, cx));
        all.extend(about::render_core(view, lang, cx));
        all.push(build_system_section(
            view,
            data_directory,
            diagnostic_path,
            settings_export_path,
            dev,
            lang,
            cx,
        ));
        all.extend(about::render(view, app_version, lang, cx));
        all
    } else {
        match view.settings_category {
            SettingsCategory::General => {
                vec![build_general_section(
                    view, &settings, dev, lang, window, cx,
                )]
            }
            SettingsCategory::Network => vec![network::render(view, cx)],
            SettingsCategory::Tailscale => tailscale::render(view, &search, cx),
            SettingsCategory::Automation => {
                automation::render(view, &settings, &network_scene_status, lang, window, cx)
            }
            SettingsCategory::Mcp => mcp::render(view, &search, cx),
            SettingsCategory::Mitm => mitm::render(view, &search, cx),
            SettingsCategory::Core => about::render_core(view, lang, cx),
            SettingsCategory::System => vec![build_system_section(
                view,
                data_directory,
                diagnostic_path,
                settings_export_path,
                dev,
                lang,
                cx,
            )],
            SettingsCategory::About => about::render(view, app_version, lang, cx),
        }
    };

    let rendered_sections: Vec<AnyElement> = sections
        .into_iter()
        .filter_map(|section| section.into_filtered_element(&search))
        .collect();

    let scroll_key = if search_active {
        "settings-body-search".to_owned()
    } else {
        format!("settings-body-{:?}", view.settings_category)
    };
    let scroll_handle = window
        .use_keyed_state(
            SharedString::from(format!("{scroll_key}-handle")),
            cx,
            |_, _| ScrollHandle::new(),
        )
        .read(cx)
        .clone();
    let scroll_viewport = div()
        .id(SharedString::from(scroll_key.clone()))
        .debug_selector(|| "settings-scroll-pane".into())
        .relative()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .overflow_hidden()
        .child(
            v_flex()
                .id(SharedString::from(format!("{scroll_key}-scroll")))
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&scroll_handle)
                .child(if rendered_sections.is_empty() {
                    v_flex()
                        .w_full()
                        .items_center()
                        .py_n(space::_24)
                        .px_n(space::_24)
                        .gap_n(space::_8)
                        .child(
                            Empty::new(tr(lang, "settings.search.empty"))
                                .size(EmptySize::Medium)
                                .icon(Icon::Search)
                                .description(tr(lang, "settings.search.empty.desc")),
                        )
                        .child(cell_button_box(
                            "settings-clear-search",
                            Button::new("settings-clear-search")
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Small)
                                .label(tr(lang, "settings.search.clear"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.clear_settings_search(window, cx);
                                    cx.notify();
                                })),
                        ))
                        .into_any_element()
                } else {
                    div()
                        .w_full()
                        .pxy(space::_24, space::_20)
                        .child(SettingsPage::new().children(rendered_sections))
                        .into_any_element()
                }),
        )
        .vertical_scrollbar(&scroll_handle);
    let scroll_pane = ScrollEdgeOverlay::new(
        scroll_viewport,
        scroll_handle,
        ScrollEdgeMode::HeaderAndBottomRim(content_bg),
    );

    let body: AnyElement = if narrow {
        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(render_nav_strip(
                view,
                search_active,
                hairline_subtle,
                content_bg,
                lang,
                window,
                cx,
            ))
            .child(scroll_pane)
            .into_any_element()
    } else {
        h_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .items_stretch()
            .child(render_nav_rail(
                view,
                search_active,
                hairline_subtle,
                lang,
                cx,
            ))
            .child(scroll_pane)
            .into_any_element()
    };

    v_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(topbar)
        .child(body)
        .into_any_element()
}

fn render_topbar(view: &MainView, narrow: bool, hairline: Hsla, lang: Lang) -> Div {
    let search_width = if narrow { 184. } else { 240. };
    full_bleed_topbar("settings-topbar", hairline).child(
        PageHeader::new(tr(lang, "settings.title")).child(
            h_flex()
                .items_center()
                .gap_n(space::_8)
                .flex_shrink_0()
                .child(
                    div()
                        .debug_selector(|| "settings-search".into())
                        .w(px(search_width))
                        .min_w(px(140.))
                        .flex_shrink_0()
                        .child(SearchField::new(&view.settings_search)),
                )
                .child(cell_button_tip(
                    "settings-github-tip",
                    Some("settings-github"),
                    tr(lang, "settings.github.tooltip"),
                    Button::new("settings-github")
                        .variant(ButtonVariant::Icon)
                        .icon(Icon::Github)
                        .on_click(|_, _, _| {
                            crate::gui::open_external_url(crate::gui::VERGE_GITHUB_URL);
                        }),
                )),
        ),
    )
}

fn render_nav_rail(
    view: &MainView,
    search_active: bool,
    hairline: Hsla,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> Div {
    v_flex()
        .debug_selector(|| "settings-nav-rail".into())
        .w(px(SETTINGS_NAV_WIDTH))
        .flex_shrink_0()
        .h_full()
        .px_n(space::_8)
        .py_n(space::_12)
        .gap_n(space::_2)
        .border_r_1()
        .border_color(hairline)
        .children(CATEGORIES.map(|(category, selector_key, label_key, icon)| {
            let active = !search_active && view.settings_category == category;
            let accessible_name = tr(lang, label_key);
            let row_id = SharedString::from(format!("settings-category-{selector_key}"));
            div()
                .w_full()
                .debug_selector(move || format!("settings-category-{selector_key}"))
                .child(
                    SidebarButton::new(row_id)
                        .icon(icon)
                        .label(accessible_name)
                        .active(active)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.settings_category = category;
                            this.clear_settings_search(window, cx);
                            if category == SettingsCategory::Mcp {
                                this.dispatch(UiAction::LoadMcpSnapshot, cx);
                            } else if matches!(
                                category,
                                SettingsCategory::Mitm | SettingsCategory::Core
                            ) {
                                this.dispatch(UiAction::RefreshTapStatus, cx);
                            }
                            cx.notify();
                        })),
                )
        }))
}

fn render_nav_strip(
    view: &MainView,
    search_active: bool,
    hairline: Hsla,
    content_bg: Hsla,
    lang: Lang,
    window: &mut Window,
    cx: &mut Context<MainView>,
) -> ScrollEdgeOverlay {
    let strip_scroll = window
        .use_keyed_state("settings-nav-strip-scroll-handle", cx, |_, _| {
            ScrollHandle::new()
        })
        .read(cx)
        .clone();
    let strip = h_flex()
        .id("settings-nav-strip")
        .debug_selector(|| "settings-nav-strip".into())
        .relative()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .overflow_x_scroll()
        .track_scroll(&strip_scroll)
        .px_n(space::_12)
        .py_n(space::_8)
        .gap_n(space::_4)
        .items_center()
        .border_b_1()
        .border_color(hairline)
        .children(CATEGORIES.map(|(category, selector_key, label_key, icon)| {
            let active = !search_active && view.settings_category == category;
            let btn_id = SharedString::from(format!("settings-category-{selector_key}"));
            div()
                .fixed_box()
                .debug_selector(move || format!("settings-category-{selector_key}"))
                .child(
                    Button::new(btn_id)
                        .variant(if active {
                            ButtonVariant::Selected
                        } else {
                            ButtonVariant::Ghost
                        })
                        .size(ControlSize::Small)
                        .leading(icon)
                        .label(tr(lang, label_key))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.settings_category = category;
                            this.clear_settings_search(window, cx);
                            if category == SettingsCategory::Mcp {
                                this.dispatch(UiAction::LoadMcpSnapshot, cx);
                            } else if matches!(
                                category,
                                SettingsCategory::Mitm | SettingsCategory::Core
                            ) {
                                this.dispatch(UiAction::RefreshTapStatus, cx);
                            }
                            cx.notify();
                        })),
                )
        }));
    ScrollEdgeOverlay::new(strip, strip_scroll, ScrollEdgeMode::StripRimsX(content_bg))
}

fn theme_preference_id(theme: ThemePreference) -> &'static str {
    match theme {
        ThemePreference::System => "system",
        ThemePreference::Light => "light",
        ThemePreference::Dark => "dark",
    }
}

fn parse_theme_preference_id(id: &str) -> ThemePreference {
    match id {
        "light" => ThemePreference::Light,
        "dark" => ThemePreference::Dark,
        _ => ThemePreference::System,
    }
}

fn build_general_section(
    view: &MainView,
    settings: &ApplicationSettings,
    dev: bool,
    lang: Lang,
    window: &mut Window,
    cx: &mut Context<MainView>,
) -> SettingsSection {
    let theme_settings = settings.clone();
    let theme_items = vec![
        SegmentItem::new("system", tr(lang, "settings.theme.system")).icon(Icon::Monitor),
        SegmentItem::new("light", tr(lang, "settings.theme.light")).icon(Icon::Sun),
        SegmentItem::new("dark", tr(lang, "settings.theme.dark")).icon(Icon::Moon),
    ];

    let lang_settings = settings.clone();
    let lang_items: Vec<SegmentItem> = i18n::supported_languages()
        .into_iter()
        .map(|(code, label)| SegmentItem::new(code, label))
        .collect();

    let launch_owner = cx.entity();
    let launch_current = settings.clone();
    let launch_disabled = dev || view.is_pending(&["application_settings_write"]);

    let hotkey_desc = global_hotkey_description(
        &view.state.desktop_capabilities,
        &view.state.global_hotkey_status,
        lang,
    );
    let hotkey_loading = view.is_pending(&["application_settings_write"])
        || view.state.global_hotkey_status.state
            == crate::domain::GlobalHotkeyState::PendingAuthorization;

    let ds_title = if lang == Lang::ZhCn {
        "设计系统"
    } else {
        "Design System"
    };
    let ds_desc = if lang == Lang::ZhCn {
        "浏览 Verge 的 Cell GPUI 设计令牌、组件原语与实时交互展台"
    } else {
        "Inspect Verge's live Cell GPUI design tokens, components, and interactive showcase"
    };
    let ds_cta = if lang == Lang::ZhCn {
        "打开展台"
    } else {
        "Open Showcase"
    };

    let mut section = SettingsSection::new()
        .id("settings-general")
        .category(tr(lang, "settings.nav.general"))
        .title(tr(lang, "settings.nav.general"))
        .subtitle(tr(lang, "settings.group.general.desc"))
        .row(
            field()
                .debug_id("settings-accent-color")
                .label(tr(lang, "settings.theme"))
                .keywords(&[
                    "theme",
                    "appearance",
                    "dark",
                    "light",
                    "accent",
                    "color",
                    "hex",
                    "hsl",
                    "brand",
                    "purple",
                    "主题色",
                    "配色",
                    "主色",
                    "颜色",
                    "外观",
                    "深色",
                    "浅色",
                ])
                .child(
                    h_flex()
                        .items_center()
                        .justify_end()
                        .flex_wrap()
                        .gap_n(space::_8)
                        .child(accent::picker(
                            view,
                            settings.accent_color,
                            lang,
                            window,
                            cx,
                        ))
                        .child(cell_segmented_box(
                            "settings-theme-modes",
                            Segmented::new(
                                "settings-theme-modes",
                                theme_items,
                                theme_preference_id(settings.theme),
                            )
                            .on_change(cx.listener(
                                move |this, val: &SharedString, _, cx| {
                                    let mut updated = theme_settings.clone();
                                    updated.theme = parse_theme_preference_id(val.as_ref());
                                    this.dispatch(UiAction::UpdateSettings(updated), cx);
                                },
                            )),
                        )),
                ),
        )
        .row(
            field()
                .label(tr(lang, "settings.language"))
                .keywords(&["language", "locale", "english", "chinese", "中文"])
                .child(
                    Segmented::new(
                        "settings-language-segmented",
                        lang_items,
                        settings.language.clone(),
                    )
                    .glass(true)
                    .on_change(cx.listener(move |this, val: &SharedString, _, cx| {
                        let mut updated = lang_settings.clone();
                        updated.language = val.to_string();
                        this.dispatch(UiAction::UpdateSettings(updated), cx);
                    })),
                ),
        )
        .row(
            field()
                .label(tr(lang, "settings.launch_at_login"))
                .description(tr(lang, "settings.launch_at_login.desc"))
                .keywords(&["launch", "login", "autostart", "startup", "自启"])
                .child(cell_switch_box(
                    "switch-launch-at-login",
                    Switch::new("switch-launch-at-login", settings.launch_at_login)
                        .size(SwitchSize::Medium)
                        .disabled(launch_disabled)
                        .on_change(move |checked, _, cx| {
                            let mut updated = launch_current.clone();
                            updated.launch_at_login = checked;
                            launch_owner.update(cx, |this, cx| {
                                this.dispatch(UiAction::UpdateSettings(updated.clone()), cx);
                            });
                        }),
                )),
        )
        .row(
            field()
                .debug_id("settings-global-hotkey")
                .label(tr(lang, "settings.global_hotkey"))
                .description(hotkey_desc)
                .keywords(&[
                    "hotkey",
                    "shortcut",
                    "keybinding",
                    "portal",
                    "wayland",
                    "快捷键",
                ])
                .child(
                    h_flex()
                        .items_center()
                        .justify_end()
                        .flex_wrap()
                        .gap_n(space::_8)
                        .child(
                            div()
                                .w(px(180.))
                                .child(CellInput::new(&view.global_hotkey).size(ControlSize::Small)),
                        )
                        .child(cell_button_box(
                            "save-global-hotkey",
                            Button::new("save-global-hotkey")
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Small)
                                .disabled(dev || hotkey_loading)
                                .label(tr(lang, "common.save"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let value =
                                        this.global_hotkey.read(cx).value().trim().to_string();
                                    let Some(snapshot) = this.state.application_settings.clone()
                                    else {
                                        return;
                                    };
                                    let mut updated = snapshot.settings;
                                    updated.global_hotkey =
                                        if value.is_empty() { None } else { Some(value) };
                                    this.dispatch(UiAction::UpdateSettings(updated), cx);
                                })),
                        )),
                ),
        )
        .row(
            field()
                .debug_id("settings-design-system")
                .icon(Icon::Palette)
                .label(ds_title)
                .description(ds_desc)
                .keywords(&[
                    "design",
                    "system",
                    "cell",
                    "ui",
                    "tokens",
                    "palette",
                    "components",
                    "showcase",
                    "设计系统",
                    "组件",
                    "规范",
                ])
                .child(cell_button_box(
                    "open-design-system",
                    Button::new("open-design-system")
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Small)
                        .leading(Icon::Palette)
                        .label(ds_cta)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.navigate(Page::DesignSystem, cx);
                        })),
                )),
        );
    if let Some(notice) = render_global_hotkey_status_notice(view, lang, cx) {
        section = section.notice(notice);
    }
    section
}

pub(crate) fn global_hotkey_description(
    capabilities: &crate::domain::DesktopCapabilities,
    status: &crate::domain::GlobalHotkeyStatus,
    lang: Lang,
) -> String {
    use crate::domain::{GlobalHotkeyBackendKind, GlobalHotkeyState};
    match status.state {
        GlobalHotkeyState::Disabled => {
            if capabilities.global_hotkey_uses_portal {
                tr(lang, "settings.global_hotkey.wayland_desc").into()
            } else {
                tr(lang, "settings.global_hotkey.desc").into()
            }
        }
        GlobalHotkeyState::PendingAuthorization => {
            tr(lang, "settings.global_hotkey.status.pending").into()
        }
        GlobalHotkeyState::Active => {
            if status.backend == GlobalHotkeyBackendKind::WaylandPortal
                && let Some(trigger) = status
                    .active_trigger
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            {
                i18n::fmt(
                    lang,
                    "settings.global_hotkey.status.active_portal",
                    &[("trigger", trigger)],
                )
            } else {
                tr(lang, "settings.global_hotkey.desc").into()
            }
        }
        GlobalHotkeyState::PermissionDenied => {
            tr(lang, "settings.global_hotkey.status.denied").into()
        }
        GlobalHotkeyState::Unsupported => {
            tr(lang, "settings.global_hotkey.status.unsupported").into()
        }
        GlobalHotkeyState::Failed => match status
            .detail
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(detail) => i18n::fmt(
                lang,
                "settings.global_hotkey.status.failed_detail",
                &[("error", detail)],
            ),
            None => tr(lang, "settings.global_hotkey.status.failed").into(),
        },
    }
}

fn render_global_hotkey_status_notice(view: &MainView, lang: Lang, cx: &App) -> Option<AnyElement> {
    use crate::domain::GlobalHotkeyState;
    let status = &view.state.global_hotkey_status;
    let is_problem = matches!(
        status.state,
        GlobalHotkeyState::PermissionDenied
            | GlobalHotkeyState::Unsupported
            | GlobalHotkeyState::Failed
    );
    if !is_problem && status.state != GlobalHotkeyState::PendingAuthorization {
        return None;
    }
    let tone = if status.state == GlobalHotkeyState::Failed {
        c::DESTRUCTIVE
    } else if is_problem {
        c::WARNING
    } else {
        c::INFO
    };
    let text = global_hotkey_description(&view.state.desktop_capabilities, status, lang);
    Some(
        cell_notice_banner(
            "settings-global-hotkey-status",
            tone,
            Some(Icon::Alert),
            text,
            cx,
        )
        .into_any_element(),
    )
}

fn build_system_section(
    view: &MainView,
    data_directory: String,
    diagnostic_path: String,
    settings_export_path: String,
    dev: bool,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> SettingsSection {
    let helper = helper_label(lang, view);
    let (helper_variant, helper_dot) = helper_badge_spec(view.state.helper_status.as_ref());
    let helper_busy = view.is_pending(&["helper_write"]);
    let settings_writing = view.is_pending(&["application_settings_write"]);
    let import_preview_loading = view.is_pending(&["settings_import_preview"]);
    let helper_action_label_key = match &view.state.helper_status {
        Some(HelperStatus::NotInstalled) => Some("settings.system.helper.install"),
        Some(HelperStatus::Incompatible { .. }) => Some("settings.system.helper.repair"),
        Some(HelperStatus::Ready {
            upgrade_available: true,
            ..
        }) => Some("settings.system.helper.upgrade"),
        _ => None,
    };
    let helper_description = match &view.state.helper_status {
        Some(HelperStatus::Ready {
            upgrade_available: true,
            bundled_version,
            ..
        }) => i18n::fmt_system_helper_upgrade_desc(lang, bundled_version.as_deref()),
        Some(HelperStatus::Incompatible {
            reason, message, ..
        }) => i18n::fmt_tun_helper_incompatible(lang, *reason, message),
        _ => i18n::helper_platform_desc(lang).to_owned(),
    };
    let helper_uninstallable = !dev
        && matches!(
            view.state.helper_status,
            Some(HelperStatus::Ready { .. } | HelperStatus::Incompatible { .. })
        );
    let data_directory_open = data_directory.clone();
    let data_directory_copy = data_directory.clone();

    SettingsSection::new()
        .id("settings-system")
        .category(tr(lang, "settings.group.system"))
        .title(tr(lang, "settings.group.system"))
        .subtitle(tr(lang, "settings.group.system.desc"))
        .row(
            field()
                .debug_id("settings-data-dir")
                .label(tr(lang, "settings.system.data_dir"))
                .description(data_directory)
                .description_mono(true)
                .keywords(&["data", "directory", "folder", "path", "目录"])
                .child(
                    h_flex()
                        .justify_end()
                        .items_center()
                        .flex_wrap()
                        .gap_n(space::_8)
                        .child(cell_button_box(
                            "open-data-dir",
                            Button::new("open-data-dir")
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Small)
                                .leading(Icon::FolderOpen)
                                .label(tr(lang, "settings.system.data_dir.open"))
                                .on_click(move |_, window, cx| {
                                    open_path_in_finder(
                                        &data_directory_open,
                                        false,
                                        lang,
                                        window,
                                        cx,
                                    );
                                }),
                        ))
                        .child(cell_button_tip(
                            "copy-data-dir-tip",
                            Some("copy-data-dir"),
                            tr(lang, "settings.system.copy_path"),
                            Button::new("copy-data-dir")
                                .variant(ButtonVariant::Icon)
                                .icon(Icon::Copy)
                                .on_click(move |_, window, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        data_directory_copy.clone(),
                                    ));
                                    window.push_notification(
                                        Notification::success(tr(
                                            lang,
                                            "settings.system.path_copied",
                                        )),
                                        cx,
                                    );
                                }),
                        )),
                ),
        )
        .row(
            field()
                .debug_id("settings-helper")
                .label(tr(lang, "settings.system.helper"))
                .description(helper_description)
                .keywords(&[
                    "helper",
                    "daemon",
                    "tun",
                    "privilege",
                    "upgrade",
                    "特权",
                    "卸载",
                    "安装",
                    "升级",
                ])
                .child(
                    h_flex()
                        .items_center()
                        .justify_end()
                        .flex_wrap()
                        .gap_n(space::_8)
                        .child(Badge::new(helper).variant(helper_variant).dot(helper_dot))
                        .when_some(helper_action_label_key, |row, label_key| {
                            row.child(cell_button_box(
                                "install-helper",
                                Button::new("install-helper")
                                    .variant(ButtonVariant::Secondary)
                                    .size(ControlSize::Small)
                                    .disabled(dev || helper_busy)
                                    .label(tr(lang, label_key))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dispatch(UiAction::InstallHelper, cx);
                                    })),
                            ))
                        })
                        .when(helper_uninstallable, |row| {
                            row.child(cell_button_box(
                                "uninstall-helper",
                                Button::new("uninstall-helper")
                                    .variant(ButtonVariant::Danger)
                                    .size(ControlSize::Small)
                                    .disabled(helper_busy)
                                    .label(tr(lang, "settings.system.helper.uninstall"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.confirm_uninstall_helper(window, cx);
                                    })),
                            ))
                        }),
                ),
        )
        .row(
            field()
                .label(tr(lang, "settings.system.diagnostics"))
                .description(tr(lang, "settings.system.diagnostics.desc"))
                .keywords(&["diagnostics", "export", "logs", "诊断", "日志"])
                .child(cell_button_box(
                    "export-diagnostics",
                    Button::new("export-diagnostics")
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Small)
                        .disabled(settings_writing)
                        .label(tr(lang, "settings.system.diagnostics.export"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dispatch(
                                UiAction::ExportDiagnostics {
                                    destination: diagnostic_path.clone(),
                                },
                                cx,
                            );
                        })),
                )),
        )
        .row(
            field()
                .label(tr(lang, "settings.system.settings_export"))
                .description(tr(lang, "settings.system.settings_export.desc"))
                .keywords(&["export", "backup", "migration", "导出", "迁移"])
                .child(cell_button_box(
                    "export-application-settings",
                    Button::new("export-application-settings")
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Small)
                        .disabled(settings_writing)
                        .label(tr(lang, "settings.system.settings_export.button"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dispatch(
                                UiAction::ExportApplicationSettings {
                                    destination: settings_export_path.clone(),
                                },
                                cx,
                            );
                        })),
                )),
        )
        .row(
            field()
                .label(tr(lang, "settings.system.settings_import"))
                .description(tr(lang, "settings.system.settings_import.desc"))
                .keywords(&["import", "restore", "migration", "导入", "迁移"])
                .child(cell_button_box(
                    "preview-settings-import",
                    Button::new("preview-settings-import")
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Small)
                        .disabled(import_preview_loading)
                        .label(tr(lang, "settings.system.settings_import.choose"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let lang = this.lang();
                            let receiver = cx.prompt_for_paths(PathPromptOptions {
                                files: true,
                                directories: false,
                                multiple: false,
                                prompt: Some(
                                    tr(lang, "settings.system.settings_import.prompt").into(),
                                ),
                            });
                            cx.spawn(async move |view, cx| match receiver.await {
                                Ok(Ok(Some(paths))) => {
                                    if let Some(path) = paths.into_iter().next() {
                                        let selected = path.to_string_lossy().into_owned();
                                        let _ = view.update_in(cx, |this, window, cx| {
                                            this.settings_import_path.update(cx, |input, cx| {
                                                input.set_value(selected.clone(), window, cx);
                                            });
                                            let _ = this.preview_settings_import_path(selected, cx);
                                        });
                                    }
                                }
                                Ok(Err(error)) => {
                                    let message = error.to_string();
                                    let _ = view.update_in(cx, |_, window, cx| {
                                        window.push_notification(Notification::error(message), cx);
                                    });
                                }
                                Ok(Ok(None)) | Err(_) => {}
                            })
                            .detach();
                        })),
                )),
        )
        .row(
            field()
                .debug_id("settings-reset-default")
                .label(tr(lang, "settings.reset_default"))
                .description(tr(lang, "settings.reset_default.desc"))
                .keywords(&["reset", "default", "restore", "重置", "恢复默认"])
                .child(
                    h_flex().flex_wrap().justify_end().gap_n(space::_8).children(
                        [
                            (
                                SettingsScope::Appearance,
                                tr(lang, "settings.reset.appearance"),
                            ),
                            (SettingsScope::Network, tr(lang, "settings.reset.network")),
                            (SettingsScope::System, tr(lang, "settings.reset.system")),
                        ]
                        .map(|(scope, label)| {
                            let id = format!("reset-scope-{scope:?}");
                            cell_button_box(
                                id.clone(),
                                Button::new(SharedString::from(id))
                                    .variant(ButtonVariant::Secondary)
                                    .size(ControlSize::Small)
                                    .label(label)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.confirm_reset_scope(scope, window, cx);
                                    })),
                            )
                        }),
                    ),
                ),
        )
}

#[cfg(test)]
mod hotkey_status_tests {
    use super::global_hotkey_description;
    use crate::domain::{
        DesktopCapabilities, DesktopEnvironmentKind, GlobalHotkeyBackendKind, GlobalHotkeyState,
        GlobalHotkeyStatus,
    };
    use crate::i18n::Lang;

    #[test]
    fn formats_wayland_portal_and_error_hotkey_descriptions_in_both_locales() {
        let wayland_caps = DesktopCapabilities {
            system_proxy_supported: true,
            desktop_kind: DesktopEnvironmentKind::Gnome,
            detected_desktop: Some("GNOME".into()),
            global_hotkey_uses_portal: true,
        };
        let disabled = GlobalHotkeyStatus {
            backend: GlobalHotkeyBackendKind::WaylandPortal,
            state: GlobalHotkeyState::Disabled,
            active_trigger: None,
            detail: None,
        };
        assert!(
            global_hotkey_description(&wayland_caps, &disabled, Lang::En)
                .contains("GlobalShortcuts")
        );
        assert!(global_hotkey_description(&wayland_caps, &disabled, Lang::ZhCn).contains("Portal"));

        let active = GlobalHotkeyStatus {
            backend: GlobalHotkeyBackendKind::WaylandPortal,
            state: GlobalHotkeyState::Active,
            active_trigger: Some("Ctrl+Shift+V".into()),
            detail: None,
        };
        assert!(
            global_hotkey_description(&wayland_caps, &active, Lang::En).contains("Ctrl+Shift+V")
        );
        assert!(
            global_hotkey_description(&wayland_caps, &active, Lang::ZhCn).contains("Ctrl+Shift+V")
        );

        let denied = GlobalHotkeyStatus {
            backend: GlobalHotkeyBackendKind::WaylandPortal,
            state: GlobalHotkeyState::PermissionDenied,
            active_trigger: None,
            detail: None,
        };
        assert!(global_hotkey_description(&wayland_caps, &denied, Lang::En).contains("denied"));
        assert!(global_hotkey_description(&wayland_caps, &denied, Lang::ZhCn).contains("拒绝"));

        let unsupported = GlobalHotkeyStatus {
            backend: GlobalHotkeyBackendKind::WaylandPortal,
            state: GlobalHotkeyState::Unsupported,
            active_trigger: None,
            detail: None,
        };
        assert!(
            global_hotkey_description(&wayland_caps, &unsupported, Lang::En)
                .contains("not supported")
        );
        assert!(
            global_hotkey_description(&wayland_caps, &unsupported, Lang::ZhCn).contains("不支持")
        );

        let failed = GlobalHotkeyStatus {
            backend: GlobalHotkeyBackendKind::X11,
            state: GlobalHotkeyState::Failed,
            active_trigger: None,
            detail: Some("already grabbed".into()),
        };
        assert!(
            global_hotkey_description(&wayland_caps, &failed, Lang::En).contains("already grabbed")
        );
        assert!(
            global_hotkey_description(&wayland_caps, &failed, Lang::ZhCn)
                .contains("already grabbed")
        );
    }
}
