use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use crate::{
    appearance::metrics,
    i18n::{self, Lang, tr},
    pages::muted,
    tap::TapCoreUpdateStatus,
    ui::UiAction,
    view::MainView,
};

use super::{
    about::{format_semver_label, tap_version_label},
    components::{SettingsSection, field},
};

pub(super) fn render(
    view: &MainView,
    app_version: Option<String>,
    dev: bool,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> Vec<SettingsSection> {
    vec![
        build_app_update_section(view, app_version, dev, lang, cx),
        build_mihomo_core_section(view, lang, cx),
        build_tap_core_section(view, lang, cx),
    ]
}

fn build_app_update_section(
    view: &MainView,
    app_version: Option<String>,
    dev: bool,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> SettingsSection {
    let version_desc = if app_version.is_none() {
        tr(lang, "settings.app.version_dev")
    } else {
        tr(lang, "settings.app.check.desc")
    };
    SettingsSection::new()
        .id("settings-app-update")
        .category(tr(lang, "settings.nav.updates"))
        .title(tr(lang, "settings.group.app_update"))
        .subtitle(tr(lang, "settings.group.app_update.desc"))
        .row(
            field()
                .debug_id("settings-app-version")
                .label(tr(lang, "settings.app.version"))
                .description(version_desc)
                .keywords(&[
                    "version", "release", "update", "check", "github", "版本", "更新",
                ])
                .child(
                    h_flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .when_some(app_version, |row, version| {
                            row.child(muted(format_semver_label(&version), cx))
                        })
                        .child(
                            Button::new("check-app-update")
                                .debug_selector(|| "check-app-update".into())
                                .disabled(dev)
                                .label(tr(lang, "settings.app.check"))
                                .small()
                                .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                .outline()
                                .loading(view.is_pending(&["app_update"]))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.dispatch(UiAction::CheckAppUpdate, cx);
                                })),
                        ),
                ),
        )
        .when_some_row(view.state.app_update.clone(), |status| {
            field()
                .label(tr(lang, "settings.app.latest"))
                .keywords(&["update", "latest", "version"])
                .child(muted(
                    i18n::fmt_app_latest(lang, &status.latest_version, status.update_available),
                    cx,
                ))
        })
        .when_row(
            view.state
                .app_update
                .as_ref()
                .is_some_and(|status| status.update_available),
            || {
                field()
                    .label(tr(lang, "settings.app.update"))
                    .keywords(&["update", "download", "upgrade"])
                    .child(
                        h_flex().child(
                            Button::new("update-application")
                                .debug_selector(|| "update-application".into())
                                .disabled(dev)
                                .label(tr(lang, "settings.app.update.download"))
                                .small()
                                .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                .outline()
                                .loading(view.is_pending(&["app_update_write"]))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.confirm_update_application(window, cx);
                                })),
                        ),
                    )
            },
        )
        .when_some_row(view.state.app_update_installed.clone(), |version| {
            field()
                .label(tr(lang, "settings.app.pending_restart"))
                .keywords(&["restart", "update", "重启"])
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(muted(i18n::fmt_pending_restart(lang, &version), cx))
                        .child(
                            Button::new("restart-application")
                                .debug_selector(|| "restart-application".into())
                                .label(tr(lang, "settings.app.restart"))
                                .small()
                                .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                .primary()
                                .loading(view.is_pending(&["app_update_write"]))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.confirm_restart_application(window, cx);
                                })),
                        ),
                )
        })
}

fn build_mihomo_core_section(
    view: &MainView,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> SettingsSection {
    SettingsSection::new()
        .id("settings-core")
        .category(tr(lang, "settings.nav.updates"))
        .title(tr(lang, "settings.group.core"))
        .subtitle(tr(lang, "settings.group.core.desc"))
        .row(
            field()
                .label(tr(lang, "settings.core.update"))
                .description(tr(lang, "settings.core.update.desc"))
                .keywords(&["mihomo", "core", "kernel", "update", "内核"])
                .child(
                    h_flex().child(
                        Button::new("update-mihomo")
                            .label(tr(lang, "common.update_now"))
                            .small()
                            .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                            .outline()
                            .loading(view.is_pending(&["application_settings_write"]))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dispatch(UiAction::UpdateMihomo, cx);
                            })),
                    ),
                ),
        )
        .row(
            field()
                .label(tr(lang, "settings.geo"))
                .description(tr(lang, "settings.geo.desc"))
                .keywords(&["geo", "geoip", "geosite", "mmdb", "country"])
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
                                .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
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
        .when_some_row(view.state.mihomo_version.clone(), |version| {
            field()
                .label(tr(lang, "settings.core.version"))
                .keywords(&["mihomo", "version", "版本"])
                .child(muted(i18n::fmt_core_installed(lang, &version), cx))
        })
}

fn build_tap_core_section(
    view: &MainView,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> SettingsSection {
    let tap_version = tap_version_label(lang, view);
    let tap_update = view.state.tap_core_update.clone();

    SettingsSection::new()
        .id("settings-tap-update")
        .category(tr(lang, "settings.nav.updates"))
        .title(tr(lang, "settings.group.tap_update"))
        .subtitle(tr(lang, "settings.group.tap_update.desc"))
        .row(
            field()
                .debug_id("settings-tap-version")
                .label(tr(lang, "settings.tap.update"))
                .description(tr(lang, "settings.tap.update.desc"))
                .keywords(&[
                    "tap",
                    "verge-tap",
                    "verge-tapd",
                    "mitm",
                    "core",
                    "update",
                    "抓包",
                    "内核",
                    "更新",
                ])
                .child(
                    h_flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(muted(tap_version, cx))
                        .child(
                            Button::new("update-tap-core")
                                .debug_selector(|| "update-tap-core".into())
                                .label(tr(lang, "settings.tap.update.button"))
                                .small()
                                .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                .outline()
                                .loading(view.is_pending(&["tap_core_update"]))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.dispatch(UiAction::UpdateTapCore, cx);
                                })),
                        ),
                ),
        )
        .when_some_row(tap_update, |result| {
            let status_text = match result.status {
                TapCoreUpdateStatus::Updated => {
                    let version = result
                        .latest_version
                        .as_deref()
                        .or(result.installed_version.as_deref())
                        .map(format_semver_label)
                        .unwrap_or_default();
                    i18n::fmt(
                        lang,
                        "settings.tap.update.updated",
                        &[("version", &version)],
                    )
                }
                TapCoreUpdateStatus::AlreadyUpToDate => {
                    if let Some(version) = result
                        .latest_version
                        .as_deref()
                        .or(result.installed_version.as_deref())
                        .map(format_semver_label)
                    {
                        i18n::fmt(
                            lang,
                            "settings.tap.update.up_to_date",
                            &[("version", &version)],
                        )
                    } else {
                        tr(lang, "settings.tap.update.up_to_date_generic").to_owned()
                    }
                }
                TapCoreUpdateStatus::NoReleasePublished => {
                    tr(lang, "settings.tap.update.no_release").to_owned()
                }
            };
            field()
                .label(tr(lang, "settings.tap.update.status"))
                .keywords(&["tap", "verge-tap", "status", "version", "更新", "版本"])
                .child(muted(status_text, cx))
        })
}
