mod actions;
mod automation;
mod components;
pub(crate) mod network;
mod system_proxy;
pub(crate) mod tailscale;
use crate::domain::{HelperStatus, SettingsScope, ThemePreference};
use crate::ui::UiAction;
use components::{SettingsSection, field, v_form};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, NumberInput},
    scroll::ScrollableElement as _,
    switch::Switch,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use crate::{
    i18n::{self, Lang, tr},
    view::MainView,
};

use super::{components::PageHeader, muted};

fn helper_label(lang: Lang, view: &MainView) -> String {
    match &view.state.helper_status {
        Some(HelperStatus::Ready { protocol_version }) => {
            i18n::fmt_helper_ready(lang, *protocol_version)
        }
        Some(HelperStatus::NotInstalled) => tr(lang, "settings.helper.not_installed").into(),
        Some(HelperStatus::Incompatible { message }) => {
            i18n::fmt_helper_incompatible(lang, message)
        }
        None => tr(lang, "common.unknown").into(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettingsCategory {
    General,
    Network,
    Tailscale,
    Automation,
    Updates,
    System,
}

pub fn render(view: &MainView, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let Some(snapshot) = view.state.application_settings.clone() else {
        return v_flex()
            .gap_4()
            .child(PageHeader::new(tr(lang, "settings.title")))
            .child(super::skeleton_rows(4))
            .into_any_element();
    };
    let dev = crate::identity::AppChannel::current().is_dev();
    let settings = snapshot.settings;
    let data_directory = snapshot.data_directory;
    let app_version = snapshot.app_version;
    let network_scene_status = snapshot.network_scene_status;
    let diagnostic_path = format!("{data_directory}/diagnostics.json");
    let settings_export_path = format!("{data_directory}/settings-export.json");
    let helper = helper_label(lang, view);
    // 未安装/不兼容 → 提供“安装/修复”；就绪 → 提供“卸载”（确认弹窗 + 显式授权）。
    let helper_installable = matches!(
        view.state.helper_status,
        Some(HelperStatus::NotInstalled | HelperStatus::Incompatible { .. })
    );
    let helper_ready = matches!(view.state.helper_status, Some(HelperStatus::Ready { .. }));
    let mono = cx.theme().mono_font_family.clone();

    let general_group = SettingsSection::new()
        .id("settings-general")
        .title(tr(lang, "settings.group.general"))
        .child(
            v_form()
                .child(
                    field().label(tr(lang, "settings.theme")).child(
                        h_flex().gap_2().children(
                            [
                                (ThemePreference::System, tr(lang, "settings.theme.system")),
                                (ThemePreference::Light, tr(lang, "settings.theme.light")),
                                (ThemePreference::Dark, tr(lang, "settings.theme.dark")),
                            ]
                            .map(|(theme, label)| {
                                let mut updated = settings.clone();
                                updated.theme = theme;
                                Button::new(format!("theme-{theme:?}"))
                                    .label(label)
                                    .small()
                                    .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                                    .outline()
                                    .selected(settings.theme == theme)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.dispatch(
                                            UiAction::UpdateSettings(updated.clone()),
                                            cx,
                                        );
                                    }))
                            }),
                        ),
                    ),
                )
                .child(
                    field().label(tr(lang, "settings.language")).child(
                        h_flex()
                            .gap_2()
                            .flex_wrap()
                            .children(i18n::supported_languages().map(|(language, label)| {
                                let mut updated = settings.clone();
                                updated.language = language.into();
                                Button::new(format!("language-{language}"))
                                    .label(label)
                                    .small()
                                    .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                                    .outline()
                                    .selected(settings.language == language)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.dispatch(
                                            UiAction::UpdateSettings(updated.clone()),
                                            cx,
                                        );
                                    }))
                            })),
                    ),
                )
                .child(
                    field()
                        .label(tr(lang, "settings.log_limit"))
                        .description(tr(lang, "settings.log_limit.desc"))
                        .child(NumberInput::new(&view.log_limit)),
                )
                .child(
                    field()
                        .label(tr(lang, "settings.launch_at_login"))
                        .description(tr(lang, "settings.launch_at_login.desc"))
                        .child({
                            let current = settings.clone();
                            h_flex().child(
                                Switch::new("switch-launch-at-login")
                                    .accessibility_label(tr(lang, "settings.launch_at_login"))
                                    .checked(settings.launch_at_login)
                                    .disabled(
                                        dev || view.is_pending(&["application_settings_write"]),
                                    )
                                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                        let mut updated = current.clone();
                                        updated.launch_at_login = *checked;
                                        this.dispatch(UiAction::UpdateSettings(updated), cx);
                                    })),
                            )
                        }),
                )
                .child(
                    field()
                        .label(tr(lang, "settings.global_hotkey"))
                        .description(tr(lang, "settings.global_hotkey.desc"))
                        .child(
                            h_flex()
                                .w_full()
                                .gap_2()
                                .child(Input::new(&view.global_hotkey))
                                .child(
                                    Button::new("save-global-hotkey")
                                        .disabled(dev)
                                        .label(tr(lang, "common.save"))
                                        .small()
                                        .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                                        .outline()
                                        .loading(view.is_pending(&["application_settings_write"]))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let value = this
                                                .global_hotkey
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            let Some(snapshot) =
                                                this.state.application_settings.clone()
                                            else {
                                                return;
                                            };
                                            let mut updated = snapshot.settings;
                                            updated.global_hotkey =
                                                if value.is_empty() { None } else { Some(value) };
                                            this.dispatch(UiAction::UpdateSettings(updated), cx);
                                        })),
                                ),
                        ),
                )
                .child(
                    field()
                        .label(tr(lang, "settings.reset_default"))
                        .description(tr(lang, "settings.reset_default.desc"))
                        .child(
                            h_flex().gap_2().children(
                                [
                                    (
                                        SettingsScope::Appearance,
                                        tr(lang, "settings.scope.appearance"),
                                    ),
                                    (SettingsScope::Network, tr(lang, "settings.scope.network")),
                                    (SettingsScope::System, tr(lang, "settings.scope.system")),
                                ]
                                .map(|(scope, label)| {
                                    Button::new(format!("reset-scope-{scope:?}"))
                                        .label(label)
                                        .small()
                                        .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                                        .outline()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.confirm_reset_scope(scope, window, cx);
                                        }))
                                }),
                            ),
                        ),
                ),
        );

    let network_group = network::render(view, cx);

    let proxy_group = system_proxy::render(view, cx);

    let core_group = SettingsSection::new()
        .id("settings-core")
        .title(tr(lang, "settings.group.core"))
        .child(
            v_form()
                .child(
                    field()
                        .label(tr(lang, "settings.core.update"))
                        .description(tr(lang, "settings.core.update.desc"))
                        .child(
                            h_flex().child(
                                Button::new("update-mihomo")
                                    .label(tr(lang, "common.update_now"))
                                    .small()
                                    .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                                    .outline()
                                    .loading(view.is_pending(&["application_settings_write"]))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dispatch(UiAction::UpdateMihomo, cx);
                                    })),
                            ),
                        ),
                )
                .child(
                    field()
                        .label(tr(lang, "settings.geo"))
                        .description(tr(lang, "settings.geo.desc"))
                        .child(
                            h_flex().gap_2().children(
                                [
                                    ("GeoIP", crate::domain::GeoDataKind::GeoIp),
                                    ("GeoSite", crate::domain::GeoDataKind::GeoSite),
                                    ("IP DB", crate::domain::GeoDataKind::Country),
                                ]
                                .map(|(label, kind)| {
                                    Button::new(format!("update-{label}"))
                                        .label(label)
                                        .small()
                                        .outline()
                                        .disabled(
                                            view.state.selected_profile.is_none()
                                                || view.state.connection_notice.is_some()
                                                || view.is_pending(&["application_settings_write"]),
                                        )
                                        .on_click(cx.listener(move |view, _, _, cx| {
                                            view.dispatch(UiAction::UpdateGeoData(kind), cx)
                                        }))
                                }),
                            ),
                        ),
                )
                .when_some(view.state.mihomo_version.clone(), |form, version| {
                    form.child(
                        field()
                            .label(tr(lang, "settings.core.version"))
                            .child(muted(i18n::fmt_core_installed(lang, &version), cx)),
                    )
                }),
        );

    let app_update_group = SettingsSection::new()
        .id("settings-app-update")
        .title(tr(lang, "settings.group.app_update"))
        .child(
            v_form()
                .child(field().label(tr(lang, "settings.app.version")).child(muted(
                    app_version.map_or_else(
                        || tr(lang, "settings.app.version_dev").into(),
                        |version| format!("v{version}"),
                    ),
                    cx,
                )))
                .child(
                    field()
                        .label(tr(lang, "settings.app.check"))
                        .description(tr(lang, "settings.app.check.desc"))
                        .child(
                            h_flex().child(
                                Button::new("check-app-update")
                                    .disabled(dev)
                                    .label(tr(lang, "settings.app.check"))
                                    .small()
                                    .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                                    .outline()
                                    .loading(view.is_pending(&["app_update"]))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dispatch(UiAction::CheckAppUpdate, cx);
                                    })),
                            ),
                        ),
                )
                .when_some(view.state.app_update.clone(), |form, status| {
                    form.child(field().label(tr(lang, "settings.app.latest")).child(muted(
                        i18n::fmt_app_latest(lang, &status.latest_version, status.update_available),
                        cx,
                    )))
                })
                .when(
                    view.state
                        .app_update
                        .as_ref()
                        .is_some_and(|status| status.update_available),
                    |form| {
                        form.child(
                            field().label(tr(lang, "settings.app.update")).child(
                                h_flex().child(
                                    Button::new("update-application")
                                        .disabled(dev)
                                        .label(tr(lang, "settings.app.update.download"))
                                        .small()
                                        .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                                        .outline()
                                        .loading(view.is_pending(&["app_update_write"]))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.confirm_update_application(window, cx);
                                        })),
                                ),
                            ),
                        )
                    },
                )
                .when_some(view.state.app_update_installed.clone(), |form, version| {
                    form.child(
                        field()
                            .label(tr(lang, "settings.app.pending_restart"))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(muted(i18n::fmt_pending_restart(lang, &version), cx))
                                    .child(
                                        Button::new("restart-application")
                                            .label(tr(lang, "settings.app.restart"))
                                            .small()
                                            .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                                            .primary()
                                            .loading(view.is_pending(&["app_update_write"]))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.confirm_restart_application(window, cx);
                                            })),
                                    ),
                            ),
                    )
                }),
        );

    let system_group = SettingsSection::new()
        .id("settings-system")
        .title(tr(lang, "settings.group.system"))
        .child(
            v_form()
                .child(
                    field().label(tr(lang, "settings.system.data_dir")).child(
                        super::selectable_text("settings-data-dir", data_directory)
                            .font_family(mono)
                            .text_sm(),
                    ),
                )
                .child(
                    field().label(tr(lang, "settings.system.helper")).child(
                        h_flex()
                            .gap_2()
                            .child(muted(helper, cx))
                            .when(helper_installable, |row| {
                                row.child(
                                    Button::new("install-helper")
                                        .disabled(dev)
                                        .label(tr(lang, "settings.system.helper.install"))
                                        .small()
                                        .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                                        .outline()
                                        .loading(view.is_pending(&["helper_write"]))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.dispatch(UiAction::InstallHelper, cx);
                                        })),
                                )
                            })
                            .when(helper_ready, |row| {
                                row.child(
                                    Button::new("uninstall-helper")
                                        .disabled(dev)
                                        .label(tr(lang, "settings.system.helper.uninstall"))
                                        .small()
                                        .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                                        .outline()
                                        .danger()
                                        .loading(view.is_pending(&["helper_write"]))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.confirm_uninstall_helper(window, cx);
                                        })),
                                )
                            }),
                    ),
                )
                .child(
                    field()
                        .label(tr(lang, "settings.system.diagnostics"))
                        .child(
                            h_flex().child(
                                Button::new("export-diagnostics")
                                    .label(tr(lang, "settings.system.diagnostics.export"))
                                    .small()
                                    .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                                    .outline()
                                    .loading(view.is_pending(&["application_settings_write"]))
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
                .child(
                    field()
                        .label(tr(lang, "settings.system.settings_export"))
                        .description(tr(lang, "settings.system.settings_export.desc"))
                        .child(
                            h_flex().child(
                                Button::new("export-application-settings")
                                    .label(tr(lang, "settings.system.settings_export.button"))
                                    .small()
                                    .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                                    .outline()
                                    .loading(view.is_pending(&["application_settings_write"]))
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
                .child(
                    field()
                        .label(tr(lang, "settings.system.settings_import"))
                        .description(tr(lang, "settings.system.settings_import.desc"))
                        .child(
                            h_flex()
                                .w_full()
                                .gap_2()
                                .child(Input::new(&view.settings_import_path))
                                .child(
                                    Button::new("preview-settings-import")
                                        .label(tr(lang, "settings.system.settings_import.button"))
                                        .small()
                                        .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                                        .outline()
                                        .loading(view.is_pending(&["settings_import_preview"]))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let _ = this.preview_settings_import(cx);
                                        })),
                                ),
                        ),
                ),
        );

    let categories = [
        (
            SettingsCategory::General,
            "settings.group.general",
            crate::kubai_icons::KubaiLineIcon::Palette,
        ),
        (
            SettingsCategory::Network,
            "settings.group.network",
            crate::kubai_icons::KubaiLineIcon::Network,
        ),
        (
            SettingsCategory::Tailscale,
            "ts.title",
            crate::kubai_icons::KubaiLineIcon::Globe,
        ),
        (
            SettingsCategory::Automation,
            "settings.group.automation",
            crate::kubai_icons::KubaiLineIcon::Sliders,
        ),
        (
            SettingsCategory::Updates,
            "settings.group.app_update",
            crate::kubai_icons::KubaiLineIcon::Redo,
        ),
        (
            SettingsCategory::System,
            "settings.group.system",
            crate::kubai_icons::KubaiLineIcon::Settings,
        ),
    ];
    let tabs = h_flex().flex_shrink_0().child(
        h_flex()
            .p(px(3.))
            .gap(px(2.))
            .rounded(px(9.))
            .bg(cx.theme().muted)
            .border_1()
            .border_color(cx.theme().border)
            .children(categories.map(|(category, label, icon)| {
                let active = view.settings_category == category;
                let slot = crate::kubai_icons::KubaiIconSlot::SettingsTab(category);
                crate::kubai_icons::attach_kubai_button_icon(
                    Button::new(format!("settings-category-{label}"))
                        .debug_selector(move || format!("settings-category-{label}"))
                        .small()
                        .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(gpui_kit::transparent_black())
                        .ghost()
                        .selected(active)
                        .when(active, |button| {
                            button
                                .bg(cx.theme().group_box)
                                .border_color(cx.theme().list_active_border.opacity(0.75))
                                .shadow(crate::appearance::elevated_pill_shadows(cx))
                                .text_color(cx.theme().accent_foreground)
                                .font_medium()
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.settings_category = category;
                            this.kubai_icons.update(cx, |icons, cx| {
                                icons.trigger_play(slot, icon, cx);
                            });
                            cx.notify();
                        })),
                    view.kubai_icons.clone(),
                    slot,
                    icon,
                    px(16.),
                    Some(tr(lang, label).into()),
                    false,
                    false,
                )
            })),
    );
    let content = match view.settings_category {
        SettingsCategory::General => v_flex().gap_4().child(general_group),
        SettingsCategory::Network => v_flex().gap_4().child(proxy_group).child(network_group),
        SettingsCategory::Tailscale => v_flex().child(tailscale::render(view, cx)),
        SettingsCategory::Automation => v_flex().gap_4().child(automation::render(
            view,
            &settings,
            &network_scene_status,
            lang,
            cx,
        )),
        SettingsCategory::Updates => v_flex().gap_4().child(core_group).child(app_update_group),
        SettingsCategory::System => v_flex()
            .gap_4()
            .child(system_group)
            .when_some(view.state.last_diagnostic_path.clone(), |group, path| {
                group.child(muted(i18n::fmt_exported(lang, &path), cx))
            }),
    };
    v_flex()
        .flex_1()
        .min_h_0()
        .gap_4()
        .child(super::components::PageHeader::new(tr(
            lang,
            "settings.title",
        )))
        .child(tabs)
        .child(
            v_flex()
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .id(SharedString::from(format!(
                    "settings-body-{:?}",
                    view.settings_category
                )))
                .child(
                    content
                        .w_full()
                        .max_w(px(crate::appearance::metrics::SETTINGS_WIDTH)),
                ),
        )
        .into_any_element()
}
