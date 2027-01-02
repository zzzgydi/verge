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
use crate::appearance::metrics;
use crate::domain::{ApplicationSettings, HelperStatus, SettingsScope, ThemePreference};
use crate::kubai_icons::{KubaiIconSlot, KubaiLineIcon, kubai_line_icon};
use crate::ui::UiAction;
use components::{SettingsSearch, SettingsSection, field, segmented_group, segmented_option};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
    StyledExt as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    notification::Notification,
    scroll::ScrollableElement as _,
    switch::Switch,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use crate::{
    i18n::{self, Lang, tr},
    view::MainView,
};

use super::{
    EmptyState,
    components::{PageHeader, full_bleed_topbar},
    muted,
};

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
                .pt_2()
                .gap_2()
                .items_center()
                .child(
                    Button::new("reveal-exported-file")
                        .debug_selector(|| "reveal-exported-file".into())
                        .label(tr(lang, "settings.system.reveal_in_finder"))
                        .xsmall()
                        .outline()
                        .cursor_pointer()
                        .on_click(move |_, window, cx| {
                            open_path_in_finder(&reveal_path, true, lang, window, cx);
                        }),
                )
                .child(
                    Button::new("copy-exported-path")
                        .debug_selector(|| "copy-exported-path".into())
                        .xsmall()
                        .icon(IconName::Copy)
                        .label(tr(lang, "settings.system.copy_path"))
                        .outline()
                        .cursor_pointer()
                        .on_click(move |_, window, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_path.clone()));
                            window.push_notification(
                                Notification::success(tr(lang, "settings.system.path_copied")),
                                cx,
                            );
                        }),
                )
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

const CATEGORIES: [(SettingsCategory, &str, &str, KubaiLineIcon); 9] = [
    (
        SettingsCategory::General,
        "settings.group.general",
        "settings.nav.general",
        KubaiLineIcon::Palette,
    ),
    (
        SettingsCategory::Network,
        "settings.group.network",
        "settings.group.network",
        KubaiLineIcon::Network,
    ),
    (
        SettingsCategory::Tailscale,
        "ts.title",
        "ts.title",
        KubaiLineIcon::Globe,
    ),
    (
        SettingsCategory::Automation,
        "settings.group.automation",
        "settings.group.automation",
        KubaiLineIcon::Sliders,
    ),
    (
        SettingsCategory::Mcp,
        "settings.group.mcp",
        "settings.nav.mcp",
        KubaiLineIcon::Bot,
    ),
    (
        SettingsCategory::Mitm,
        "settings.group.mitm",
        "settings.nav.mitm",
        KubaiLineIcon::Inspect,
    ),
    (
        SettingsCategory::Core,
        "settings.group.core",
        "settings.nav.core",
        KubaiLineIcon::Cpu,
    ),
    (
        SettingsCategory::System,
        "settings.group.system",
        "settings.group.system",
        KubaiLineIcon::Settings,
    ),
    (
        SettingsCategory::About,
        "settings.group.about",
        "settings.nav.about",
        KubaiLineIcon::Info,
    ),
];

pub fn render(view: &MainView, window: &mut Window, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let hairline = cx.theme().border;
    let sidebar_width = if view.sidebar_collapsed() {
        metrics::SIDEBAR_COLLAPSED_WIDTH
    } else {
        metrics::SIDEBAR_EXPANDED_WIDTH
    };
    let chrome_inset = metrics::WINDOW_INSET + 2.;
    let content_width = f32::from(window.bounds().size.width) - sidebar_width - chrome_inset;
    let narrow = content_width < SETTINGS_NARROW_BREAKPOINT;
    let topbar = render_topbar(view, narrow, hairline, lang);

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
                    .p(px(24.))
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
                automation::render(view, &settings, &network_scene_status, lang, cx)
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
    let scroll_pane = div()
        .id(SharedString::from(scroll_key.clone()))
        .debug_selector(|| "settings-scroll-pane".into())
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .overflow_hidden()
        .child(
            v_flex()
                .size_full()
                .overflow_y_scrollbar()
                .id(SharedString::from(format!("{scroll_key}-scroll")))
                .child(if rendered_sections.is_empty() {
                    div()
                        .w_full()
                        .py_12()
                        .px_6()
                        .child(
                            EmptyState::new(
                                IconName::Search,
                                tr(lang, "settings.search.empty"),
                                tr(lang, "settings.search.empty.desc"),
                            )
                            .action(
                                Button::new("settings-clear-search")
                                    .debug_selector(|| "settings-clear-search".into())
                                    .small()
                                    .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                    .outline()
                                    .cursor_pointer()
                                    .label(tr(lang, "settings.search.clear"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.clear_settings_search(window, cx);
                                        cx.notify();
                                    })),
                            ),
                        )
                        .into_any_element()
                } else {
                    v_flex()
                        .w_full()
                        .pb(px(16.))
                        .children(rendered_sections)
                        .into_any_element()
                }),
        );

    let body: AnyElement = if narrow {
        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(render_nav_strip(view, search_active, hairline, lang, cx))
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
                hairline,
                lang,
                window,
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
    let search_width = if narrow { 184. } else { 236. };
    let control_height = px(metrics::TOOLBAR_CONTROL_HEIGHT);
    full_bleed_topbar("settings-topbar", hairline).child(
        PageHeader::new(tr(lang, "settings.title")).child(
            h_flex()
                .items_center()
                .gap_2()
                .flex_shrink_0()
                .child(
                    div()
                        .debug_selector(|| "settings-search".into())
                        .w(px(search_width))
                        .min_w(px(140.))
                        .h(control_height)
                        .flex_shrink_0()
                        .child(gpui_kit::Styled::h(
                            Input::new(&view.settings_search)
                                .small()
                                .cleanable(true)
                                .prefix(Icon::new(IconName::Search).size(px(13.))),
                            control_height,
                        )),
                )
                .child(
                    Button::new("settings-github")
                        .debug_selector(|| "settings-github".into())
                        .tab_stop(false)
                        .icon(Icon::empty().path("icons/github.svg").size(px(16.)))
                        .ghost()
                        .small()
                        .w(control_height)
                        .h(control_height)
                        .cursor_pointer()
                        .tooltip(tr(lang, "settings.github.tooltip"))
                        .on_click(|_, _, _| {
                            crate::gui::open_external_url(crate::gui::VERGE_GITHUB_URL);
                        }),
                ),
        ),
    )
}

fn render_nav_rail(
    view: &MainView,
    search_active: bool,
    hairline: Hsla,
    lang: Lang,
    window: &mut Window,
    cx: &mut Context<MainView>,
) -> Div {
    v_flex()
        .debug_selector(|| "settings-nav-rail".into())
        .w(px(SETTINGS_NAV_WIDTH))
        .flex_shrink_0()
        .h_full()
        .border_r_1()
        .border_color(hairline)
        .children(CATEGORIES.map(|(category, selector_key, label_key, icon)| {
            let active = !search_active && view.settings_category == category;
            let slot = KubaiIconSlot::SettingsTab(category);
            let hovered = view.kubai_icons.read(cx).is_hovered(slot);
            let icon_color = if active {
                cx.theme().primary
            } else if hovered {
                cx.theme().foreground
            } else {
                cx.theme().muted_foreground
            };
            let label_color = if active {
                cx.theme().accent_foreground
            } else if hovered {
                cx.theme().foreground
            } else {
                cx.theme().muted_foreground
            };
            let icons_for_hover = view.kubai_icons.clone();
            let accessible_name = tr(lang, label_key);
            let row_id = SharedString::from(format!("settings-category-{selector_key}"));
            let focus_handle = window
                .use_keyed_state(row_id.clone(), cx, |_, cx| cx.focus_handle())
                .read(cx)
                .clone()
                .tab_index(0)
                .tab_stop(true);
            div()
                .id(row_id)
                .debug_selector(move || format!("settings-category-{selector_key}"))
                .role(Role::Tab)
                .aria_label(accessible_name)
                .aria_selected(active)
                .track_focus(&focus_handle)
                .focus_visible(|style| {
                    style.shadow(vec![BoxShadow {
                        color: cx.theme().ring,
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(0.),
                        spread_radius: px(2.),
                        inset: true,
                    }])
                })
                .relative()
                .w_full()
                .pl(px(metrics::PAGE_INSET))
                .pr(px(16.))
                .py(px(12.))
                .border_b_1()
                .border_color(hairline)
                .cursor_pointer()
                .when(active, |row| row.bg(cx.theme().list_active))
                .when(!active, |row| {
                    row.hover(|style| style.bg(cx.theme().list_hover))
                })
                .on_mouse_down(MouseButton::Left, |_, window, _| {
                    window.prevent_default();
                })
                .on_hover(move |is_hovered, window, cx| {
                    let window_active = window.is_window_active();
                    icons_for_hover.update(cx, |icons, cx| {
                        icons.set_hovered(slot, icon, *is_hovered, window_active, cx);
                    });
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.settings_category = category;
                    this.clear_settings_search(window, cx);
                    if category == SettingsCategory::Mcp {
                        this.dispatch(UiAction::LoadMcpSnapshot, cx);
                    } else if matches!(category, SettingsCategory::Mitm | SettingsCategory::Core) {
                        this.dispatch(UiAction::RefreshTapStatus, cx);
                    }
                    this.kubai_icons.update(cx, |icons, cx| {
                        icons.trigger_play(slot, icon, cx);
                    });
                    cx.notify();
                }))
                .when(active, |row| {
                    row.child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(3.))
                            .bg(cx.theme().primary),
                    )
                })
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .gap(px(10.))
                        .child(kubai_line_icon(
                            view.kubai_icons.clone(),
                            slot,
                            icon,
                            px(16.),
                            icon_color,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .whitespace_nowrap()
                                .text_size(px(13.5))
                                .line_height(px(18.))
                                .when(active, |title| title.font_semibold())
                                .when(!active, |title| title.font_medium())
                                .text_color(label_color)
                                .child(tr(lang, label_key)),
                        ),
                )
        }))
}

fn render_nav_strip(
    view: &MainView,
    search_active: bool,
    hairline: Hsla,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> Stateful<Div> {
    let dark = cx.theme().is_dark();
    h_flex()
        .id("settings-nav-strip")
        .debug_selector(|| "settings-nav-strip".into())
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .overflow_x_scroll()
        .px(px(12.))
        .py(px(6.))
        .gap(px(2.))
        .items_center()
        .border_b_1()
        .border_color(hairline)
        .children(CATEGORIES.map(|(category, selector_key, label_key, icon)| {
            let active = !search_active && view.settings_category == category;
            let slot = KubaiIconSlot::SettingsTab(category);
            let hovered = view.kubai_icons.read(cx).is_hovered(slot);
            let icon_color = if active {
                cx.theme().primary
            } else if hovered {
                cx.theme().foreground
            } else {
                cx.theme().muted_foreground
            };
            let icons_for_hover = view.kubai_icons.clone();
            let accessible_name = tr(lang, label_key);
            let button = Button::new(format!("settings-category-{selector_key}"))
                .debug_selector(move || format!("settings-category-{selector_key}"))
                .accessibility_label(accessible_name)
                .ghost()
                .small()
                .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                .cursor_pointer()
                .px(px(7.))
                .rounded(px(6.))
                .border_1()
                .border_color(gpui_kit::transparent_black())
                .text_color(if active {
                    cx.theme().accent_foreground
                } else if hovered {
                    cx.theme().foreground
                } else {
                    cx.theme().muted_foreground
                })
                .selected(active)
                .when(active, |button| {
                    button
                        .bg(cx.theme().list_active)
                        .border_color(cx.theme().list_active_border.opacity(if dark {
                            0.55
                        } else {
                            0.75
                        }))
                        .font_medium()
                })
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(4.))
                        .child(kubai_line_icon(
                            view.kubai_icons.clone(),
                            slot,
                            icon,
                            px(14.),
                            icon_color,
                        ))
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_size(px(12.5))
                                .child(tr(lang, label_key)),
                        ),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.settings_category = category;
                    this.clear_settings_search(window, cx);
                    if category == SettingsCategory::Mcp {
                        this.dispatch(UiAction::LoadMcpSnapshot, cx);
                    } else if matches!(category, SettingsCategory::Mitm | SettingsCategory::Core) {
                        this.dispatch(UiAction::RefreshTapStatus, cx);
                    }
                    this.kubai_icons.update(cx, |icons, cx| {
                        icons.trigger_play(slot, icon, cx);
                    });
                    cx.notify();
                }));
            div()
                .id(SharedString::from(format!(
                    "settings-nav-chip-{selector_key}"
                )))
                .relative()
                .flex_shrink_0()
                .on_hover(move |is_hovered, window, cx| {
                    let window_active = window.is_window_active();
                    icons_for_hover.update(cx, |icons, cx| {
                        icons.set_hovered(slot, icon, *is_hovered, window_active, cx);
                    });
                })
                .child(button)
                .when(active, |chip| {
                    chip.child(
                        div()
                            .absolute()
                            .left(px(8.))
                            .right(px(8.))
                            .bottom(px(0.))
                            .h(px(2.5))
                            .rounded_full()
                            .bg(cx.theme().primary),
                    )
                })
        }))
}

fn build_general_section(
    view: &MainView,
    settings: &ApplicationSettings,
    dev: bool,
    lang: Lang,
    window: &mut Window,
    cx: &mut Context<MainView>,
) -> SettingsSection {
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
                        .gap_2()
                        .child(accent::picker(
                            view,
                            settings.accent_color,
                            lang,
                            window,
                            cx,
                        ))
                        .child(
                            segmented_group(cx)
                                .debug_selector(|| "settings-theme-modes".into())
                                .children(
                                    [
                                        (
                                            ThemePreference::System,
                                            tr(lang, "settings.theme.system"),
                                        ),
                                        (ThemePreference::Light, tr(lang, "settings.theme.light")),
                                        (ThemePreference::Dark, tr(lang, "settings.theme.dark")),
                                    ]
                                    .map(|(theme, label)| {
                                        let mut updated = settings.clone();
                                        updated.theme = theme;
                                        segmented_option(
                                            format!("theme-{theme:?}"),
                                            label,
                                            settings.theme == theme,
                                            cx,
                                        )
                                        .cursor_pointer()
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.dispatch(
                                                    UiAction::UpdateSettings(updated.clone()),
                                                    cx,
                                                );
                                            }),
                                        )
                                    }),
                                ),
                        ),
                ),
        )
        .row(
            field()
                .label(tr(lang, "settings.language"))
                .keywords(&["language", "locale", "english", "chinese", "中文"])
                .child(
                    segmented_group(cx).children(i18n::supported_languages().map(
                        |(language, label)| {
                            let mut updated = settings.clone();
                            updated.language = language.into();
                            segmented_option(
                                format!("language-{language}"),
                                label,
                                settings.language == language,
                                cx,
                            )
                            .cursor_pointer()
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.dispatch(UiAction::UpdateSettings(updated.clone()), cx);
                                },
                            ))
                        },
                    )),
                ),
        )
        .row(
            field()
                .label(tr(lang, "settings.launch_at_login"))
                .description(tr(lang, "settings.launch_at_login.desc"))
                .keywords(&["launch", "login", "autostart", "startup", "自启"])
                .child({
                    let current = settings.clone();
                    let launch_disabled = dev || view.is_pending(&["application_settings_write"]);
                    h_flex().child(
                        Switch::new("switch-launch-at-login")
                            .accessibility_label(tr(lang, "settings.launch_at_login"))
                            .checked(settings.launch_at_login)
                            .disabled(launch_disabled)
                            .when(!launch_disabled, |s| s.cursor_pointer())
                            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                let mut updated = current.clone();
                                updated.launch_at_login = *checked;
                                if !checked {
                                    updated.launch_in_tray = false;
                                }
                                this.dispatch(UiAction::UpdateSettings(updated), cx);
                            })),
                    )
                }),
        )
        .when_row(cfg!(windows) && settings.launch_at_login, || {
            let current = settings.clone();
            let disabled = dev || view.is_pending(&["application_settings_write"]);
            field()
                .label(tr(lang, "settings.launch_in_tray"))
                .description(tr(lang, "settings.launch_in_tray.desc"))
                .keywords(&["silent", "tray", "login", "静默", "托盘"])
                .child(
                    Switch::new("switch-launch-in-tray")
                        .accessibility_label(tr(lang, "settings.launch_in_tray"))
                        .checked(settings.launch_in_tray)
                        .disabled(disabled)
                        .when(!disabled, |s| s.cursor_pointer())
                        .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                            let mut updated = current.clone();
                            updated.launch_in_tray = *checked;
                            this.dispatch(UiAction::UpdateSettings(updated), cx);
                        })),
                )
        })
        .row({
            let hotkey_desc = global_hotkey_description(
                &view.state.desktop_capabilities,
                &view.state.global_hotkey_status,
                lang,
            );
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
                        .w_full()
                        .items_center()
                        .gap_2()
                        .child(gpui_kit::Styled::h(
                            Input::new(&view.global_hotkey).small(),
                            px(metrics::TOOLBAR_CONTROL_HEIGHT),
                        ))
                        .child({
                            let hotkey_loading = view.is_pending(&["application_settings_write"])
                                || view.state.global_hotkey_status.state
                                    == crate::domain::GlobalHotkeyState::PendingAuthorization;
                            Button::new("save-global-hotkey")
                                .disabled(dev)
                                .label(tr(lang, "common.save"))
                                .small()
                                .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                .outline()
                                .loading(hotkey_loading)
                                .when(!dev && !hotkey_loading, |b| b.cursor_pointer())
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
                                }))
                        }),
                )
        });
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
    let dark = cx.theme().is_dark();
    let tint = if status.state == GlobalHotkeyState::Failed {
        cx.theme().danger
    } else if is_problem {
        cx.theme().warning
    } else {
        cx.theme().primary
    };
    let text = global_hotkey_description(&view.state.desktop_capabilities, status, lang);
    Some(
        div()
            .debug_selector(|| "settings-global-hotkey-status".into())
            .w_full()
            .px(px(24.))
            .pr(px(38.))
            .py(px(10.))
            .border_b_1()
            .border_color(cx.theme().border.opacity(0.65))
            .bg(cx.theme().background)
            .child(
                div()
                    .w_full()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .bg(tint.opacity(if dark { 0.12 } else { 0.08 }))
                    .border_1()
                    .border_color(tint.opacity(if dark { 0.34 } else { 0.28 }))
                    .text_xs()
                    .line_height(px(17.))
                    .text_color(cx.theme().foreground)
                    .child(text),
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
    let helper_busy = view.is_pending(&["helper_write"]);
    let settings_writing = view.is_pending(&["application_settings_write"]);
    let import_preview_loading = view.is_pending(&["settings_import_preview"]);
    let nixos = crate::platform::helper_managed_by_nixos();
    let helper_action_label_key = match &view.state.helper_status {
        Some(HelperStatus::NotInstalled) => Some("settings.system.helper.install"),
        Some(HelperStatus::Incompatible { .. }) => Some("settings.system.helper.repair"),
        Some(HelperStatus::Ready {
            upgrade_available: true,
            ..
        }) => Some("settings.system.helper.upgrade"),
        _ => None,
    }
    .filter(|_| !nixos);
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
        && !nixos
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
                        .gap_2()
                        .child(
                            Button::new("open-data-dir")
                                .debug_selector(|| "open-data-dir".into())
                                .label(tr(lang, "settings.system.data_dir.open"))
                                .small()
                                .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                .outline()
                                .cursor_pointer()
                                .on_click(move |_, window, cx| {
                                    open_path_in_finder(
                                        &data_directory_open,
                                        false,
                                        lang,
                                        window,
                                        cx,
                                    );
                                }),
                        )
                        .child(
                            Button::new("copy-data-dir")
                                .debug_selector(|| "copy-data-dir".into())
                                .small()
                                .w(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                .icon(IconName::Copy)
                                .accessibility_label(tr(lang, "settings.system.copy_path"))
                                .tooltip(tr(lang, "settings.system.copy_path"))
                                .outline()
                                .cursor_pointer()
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
                        ),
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
                        .gap_2()
                        .child(muted(helper, cx))
                        .when_some(helper_action_label_key, |row, label_key| {
                            row.child(
                                Button::new("install-helper")
                                    .debug_selector(|| "install-helper".into())
                                    .disabled(dev || helper_busy)
                                    .label(tr(lang, label_key))
                                    .small()
                                    .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                    .outline()
                                    .loading(helper_busy)
                                    .when(!dev && !helper_busy, |b| b.cursor_pointer())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dispatch(UiAction::InstallHelper, cx);
                                    })),
                            )
                        })
                        .when(helper_uninstallable, |row| {
                            row.child(
                                Button::new("uninstall-helper")
                                    .debug_selector(|| "uninstall-helper".into())
                                    .disabled(helper_busy)
                                    .label(tr(lang, "settings.system.helper.uninstall"))
                                    .small()
                                    .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                    .outline()
                                    .danger()
                                    .loading(helper_busy)
                                    .when(!helper_busy, |b| b.cursor_pointer())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.confirm_uninstall_helper(window, cx);
                                    })),
                            )
                        }),
                ),
        )
        .row(
            field()
                .label(tr(lang, "settings.system.diagnostics"))
                .description(tr(lang, "settings.system.diagnostics.desc"))
                .keywords(&["diagnostics", "export", "logs", "诊断", "日志"])
                .child(
                    h_flex().child(
                        Button::new("export-diagnostics")
                            .debug_selector(|| "export-diagnostics".into())
                            .label(tr(lang, "settings.system.diagnostics.export"))
                            .small()
                            .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                            .outline()
                            .loading(settings_writing)
                            .when(!settings_writing, |b| b.cursor_pointer())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.dispatch(
                                    UiAction::ExportDiagnostics {
                                        destination: diagnostic_path.clone(),
                                    },
                                    cx,
                                );
                            })),
                    ),
                ),
        )
        .row(
            field()
                .label(tr(lang, "settings.system.settings_export"))
                .description(tr(lang, "settings.system.settings_export.desc"))
                .keywords(&["export", "backup", "migration", "导出", "迁移"])
                .child(
                    h_flex().child(
                        Button::new("export-application-settings")
                            .debug_selector(|| "export-application-settings".into())
                            .label(tr(lang, "settings.system.settings_export.button"))
                            .small()
                            .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                            .outline()
                            .loading(settings_writing)
                            .when(!settings_writing, |b| b.cursor_pointer())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.dispatch(
                                    UiAction::ExportApplicationSettings {
                                        destination: settings_export_path.clone(),
                                    },
                                    cx,
                                );
                            })),
                    ),
                ),
        )
        .row(
            field()
                .label(tr(lang, "settings.system.settings_import"))
                .description(tr(lang, "settings.system.settings_import.desc"))
                .keywords(&["import", "restore", "migration", "导入", "迁移"])
                .child(
                    h_flex().justify_end().child(
                        Button::new("preview-settings-import")
                            .debug_selector(|| "preview-settings-import".into())
                            .label(tr(lang, "settings.system.settings_import.choose"))
                            .small()
                            .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                            .outline()
                            .loading(import_preview_loading)
                            .when(!import_preview_loading, |b| b.cursor_pointer())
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
                                                this.settings_import_path.update(
                                                    cx,
                                                    |input, cx| {
                                                        input.set_value(
                                                            selected.clone(),
                                                            window,
                                                            cx,
                                                        );
                                                    },
                                                );
                                                let _ =
                                                    this.preview_settings_import_path(selected, cx);
                                            });
                                        }
                                    }
                                    Ok(Err(error)) => {
                                        let message = error.to_string();
                                        let _ = view.update_in(cx, |_, window, cx| {
                                            window.push_notification(
                                                Notification::error(message),
                                                cx,
                                            );
                                        });
                                    }
                                    Ok(Ok(None)) | Err(_) => {}
                                })
                                .detach();
                            })),
                    ),
                ),
        )
        .row(
            field()
                .debug_id("settings-reset-default")
                .label(tr(lang, "settings.reset_default"))
                .description(tr(lang, "settings.reset_default.desc"))
                .keywords(&["reset", "default", "restore", "重置", "恢复默认"])
                .child(
                    h_flex().flex_wrap().justify_end().gap_2().children(
                        [
                            (
                                SettingsScope::Appearance,
                                tr(lang, "settings.reset.appearance"),
                            ),
                            (SettingsScope::Network, tr(lang, "settings.reset.network")),
                            (SettingsScope::System, tr(lang, "settings.reset.system")),
                        ]
                        .map(|(scope, label)| {
                            Button::new(format!("reset-scope-{scope:?}"))
                                .debug_selector(move || format!("reset-scope-{scope:?}"))
                                .label(label)
                                .small()
                                .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                .outline()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.confirm_reset_scope(scope, window, cx);
                                }))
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
