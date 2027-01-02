use super::updates::{check_button, controls};
use crate::domain::UpdateTarget;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, WindowExt as _,
    notification::Notification,
    button::{Button, ButtonVariants as _},
    h_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use crate::{
    appearance::metrics,
    i18n::{self, Lang, tr},
    pages::{mitm::semantic_pill, muted},
    tap::{TapDiagnosticsCapability, sidecar::TAP_GITHUB_URL},
    ui::UiAction,
    view::MainView,
};

use super::components::{SettingRow, SettingsSection, field};

const MIHOMO_GITHUB_URL: &str = "https://github.com/MetaCubeX/mihomo";

fn format_semver_label(raw: &str) -> String {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    if trimmed.starts_with(|ch: char| ch.is_ascii_digit()) {
        format!("v{trimmed}")
    } else {
        trimmed.to_owned()
    }
}

fn mihomo_version_label(view: &MainView) -> Option<String> {
    view.state
        .mihomo_version
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(format_semver_label)
}

fn tap_version_label(lang: Lang, view: &MainView) -> String {
    if let Some(version) = view
        .state
        .tap_status
        .version
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        format_semver_label(version)
    } else if view.state.tap_status.binary_available {
        tr(lang, "settings.tap.installed_unknown").to_owned()
    } else {
        tr(lang, "settings.tap.not_installed").to_owned()
    }
}

fn tap_capability_badge_key(capability: TapDiagnosticsCapability) -> &'static str {
    match capability {
        TapDiagnosticsCapability::Unknown => "settings.tap.capability.unknown",
        TapDiagnosticsCapability::Supported => "settings.tap.capability.supported",
        TapDiagnosticsCapability::Legacy => "settings.tap.capability.legacy",
    }
}

fn tap_capability_hint_key(capability: TapDiagnosticsCapability) -> &'static str {
    match capability {
        TapDiagnosticsCapability::Unknown => "settings.tap.capability.unknown_hint",
        TapDiagnosticsCapability::Supported => "settings.tap.capability.supported_hint",
        TapDiagnosticsCapability::Legacy => "settings.tap.capability.legacy_hint",
    }
}

fn tap_capability_pill(
    lang: Lang,
    capability: TapDiagnosticsCapability,
    cx: &App,
) -> Div {
    let color = match capability {
        TapDiagnosticsCapability::Unknown => cx.theme().muted_foreground,
        TapDiagnosticsCapability::Supported => cx.theme().success,
        TapDiagnosticsCapability::Legacy => cx.theme().warning,
    };
    semantic_pill(tr(lang, tap_capability_badge_key(capability)), color, cx)
        .debug_selector(|| "settings-mitm-capability-badge".into())
}

fn github_row(
    row_debug_id: &'static str,
    button_id: &'static str,
    url: &'static str,
    keywords: &[&'static str],
    lang: Lang,
) -> SettingRow {
    field()
        .debug_id(row_debug_id)
        .label(tr(lang, "settings.about.github"))
        .description(url.trim_start_matches("https://"))
        .keywords(keywords)
        .child(
            Button::new(button_id)
                .debug_selector(move || button_id.into())
                .small()
                .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                .text()
                .cursor_pointer()
                .child(
                    h_flex()
                        .items_center()
                        .gap_1()
                        .child(tr(lang, "settings.about.open_repo"))
                        .child(Icon::new(IconName::ExternalLink).xsmall()),
                )
                .on_click(move |_, _, _| {
                    crate::gui::open_external_url(url);
                }),
        )
}

pub(super) fn render(
    view: &MainView,
    app_version: Option<String>,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> Vec<SettingsSection> {
    vec![build_app_update_section(view, app_version, lang, cx)]
}

pub(super) fn render_core(
    view: &MainView,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> Vec<SettingsSection> {
    vec![
        build_mihomo_core_section(view, lang, cx),
        build_tap_core_section(view, lang, cx),
    ]
}

fn build_app_update_section(
    view: &MainView,
    app_version: Option<String>,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> SettingsSection {
    let version_text = format_semver_label(
        app_version
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(env!("CARGO_PKG_VERSION")),
    );
    let version_label = muted(version_text, cx);

    let app_write_loading = view.is_pending(&["app_update_write"]);

    let version_row = field()
        .debug_id("settings-app-version")
        .label(tr(lang, "settings.about.version"))
        .keywords(&[
            "about", "verge", "version", "release", "update", "check", "关于", "版本", "更新",
        ])
        .child(
            h_flex()
                .items_center()
                .justify_end()
                .gap_2()
                .child(version_label)
                .child(check_button(
                    "check-app-update",
                    UpdateTarget::App,
                    view,
                    cx,
                )),
        );
    #[cfg(target_os = "linux")]
    let version_row = if crate::application::portable_update::is_nix_managed() {
        version_row.description(tr(lang, "updates.nix"))
    } else {
        version_row
    };
    let section = SettingsSection::new()
        .id("settings-app-update")
        .category(tr(lang, "settings.nav.about"))
        .title(tr(lang, "settings.group.app_update"))
        .row(version_row);
    #[cfg(target_os = "linux")]
    let section = if !crate::identity::AppChannel::current().is_dev()
        && crate::application::portable_update::can_install_for_user()
    {
        section.row(field().label(tr(lang, "updates.user_install"))
            .description(tr(lang,"updates.user_install.desc"))
            .child(Button::new("install-for-user")
                .small().outline().cursor_pointer()
                .label(tr(lang,"updates.install_here"))
                .on_click(move |_, window, cx| {
                    let task = cx.background_executor().spawn(async {
                        crate::application::portable_update::install_for_user()
                    });
                    window.spawn(cx, async move |cx| {
                        let result = task.await;
                        let _ = cx.update(|window, cx| {
                            let notice = match result {
                                Ok(()) => gpui_kit::component::notification::Notification::success(tr(lang,"updates.user_installed")),
                                Err(error) => gpui_kit::component::notification::Notification::error(error.message),
                            };
                            window.push_notification(notice, cx);
                        });
                    }).detach();
                })))
    } else {section};
    controls(section, UpdateTarget::App, view, lang, cx)
        .when_some_row(view.state.app_update_installed.clone(), |version| {
            let pending_label = muted(i18n::fmt_pending_restart(lang, &version), cx);
            field()
                .label(tr(lang, "settings.app.pending_restart"))
                .keywords(&["restart", "update", "重启"])
                .child(
                    h_flex().items_center().gap_2().child(pending_label).child(
                        Button::new("restart-application")
                            .debug_selector(|| "restart-application".into())
                            .label(tr(lang, "settings.app.restart"))
                            .small()
                            .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                            .primary()
                            .loading(app_write_loading)
                            .when(!app_write_loading, |b| b.cursor_pointer())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.confirm_restart_application(window, cx);
                            })),
                    ),
                )
        })
        .row(github_row(
            "settings-about-verge-github",
            "settings-about-verge-github-link",
            crate::gui::VERGE_GITHUB_URL,
            &[
                "about", "github", "homepage", "repo", "source", "zzzgydi", "主页", "仓库",
            ],
            lang,
        ))
}

fn build_mihomo_core_section(
    view: &MainView,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> SettingsSection {
    let mihomo_version_label = mihomo_version_label(view).map(|version| muted(version, cx));
    let downloading = view.is_pending(&["geo_download"]);
    let importing = view.is_pending(&["geo_import"]);
    let mihomo_loading = downloading
        || importing
        || view.is_pending(&[
            "application_settings_write",
            "mihomo_write",
            "tap_core_update_write",
            "app_update_write",
        ]);

    let section = SettingsSection::new()
        .id("settings-core")
        .category(tr(lang, "settings.nav.core"))
        .title(tr(lang, "settings.group.core"))
        .subtitle(tr(lang, "settings.core.purpose"))
        .row(
            field()
                .debug_id("settings-core-update")
                .label(tr(lang, "settings.core.update"))
                .keywords(&[
                    "mihomo", "core", "cores", "kernel", "proxy", "routing", "update", "version",
                    "内核", "代理", "分流", "更新", "版本",
                ])
                .child(
                    h_flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .when_some(mihomo_version_label, |row, version| row.child(version))
                        .child(check_button(
                            "update-mihomo",
                            UpdateTarget::Mihomo,
                            view,
                            cx,
                        )),
                ),
        );
    controls(section, UpdateTarget::Mihomo, view, lang, cx)
        .row(
            field()
                .debug_id("settings-core-geo")
                .label(tr(lang, "settings.geo"))
                .description(tr(
                    lang,
                    if downloading {
                        "settings.geo.downloading"
                    } else {
                        "settings.geo.desc"
                    },
                ))
                .keywords(&["geo", "geoip", "geosite", "mmdb", "country", "规则库"])
                .child(
                    h_flex().gap_2().children(
                        [
                            ("GeoIP", crate::domain::GeoDataKind::GeoIp),
                            ("GeoSite", crate::domain::GeoDataKind::GeoSite),
                            ("IP DB", crate::domain::GeoDataKind::Country),
                        ]
                        .map(|(label, kind)| {
                            let geo_disabled =
                                view.state.connection_notice.is_some() || mihomo_loading;
                            Button::new(format!("update-{label}"))
                                .label(label)
                                .small()
                                .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                .outline()
                                .disabled(geo_disabled)
                                .when(!geo_disabled, |b| b.cursor_pointer())
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.dispatch(UiAction::UpdateGeoData(kind), cx)
                                }))
                        }),
                    ),
                ),
        )
        .row(
            field()
                .label(tr(lang, "settings.geo.import"))
                .description(tr(lang, "settings.geo.import_hint"))
                .keywords(&["geosite", "geoip", "offline", "离线"])
                .child(
                    Button::new("import-geo")
                        .debug_selector(|| "import-geo".into())
                        .label(tr(lang, "settings.system.settings_import.choose"))
                        .small()
                        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                        .outline()
                        .loading(importing)
                        .disabled(view.state.connection_notice.is_some() || mihomo_loading)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            let receiver = cx.prompt_for_paths(PathPromptOptions {
                                files: true,
                                directories: false,
                                multiple: false,
                                prompt: Some(tr(lang, "settings.geo.import").into()),
                            });
                            cx.spawn(async move |view, cx| {
                                let Ok(result) = receiver.await else { return };
                                let _ = view.update_in(cx, |this, window, cx| match result {
                                    Ok(Some(paths)) => {
                                        if let Some(path) = paths.first() {
                                            this.dispatch(
                                                UiAction::ImportGeoData(
                                                    path.to_string_lossy().into_owned(),
                                                ),
                                                cx,
                                            );
                                        }
                                    }
                                    Ok(None) => {}
                                    Err(error) => {
                                        window.push_notification(
                                            Notification::error(error.to_string()),
                                            cx,
                                        );
                                    }
                                });
                            })
                            .detach();
                        })),
                ),
        )
        .row(github_row(
            "settings-about-mihomo-github",
            "settings-about-mihomo-github-link",
            MIHOMO_GITHUB_URL,
            &[
                "mihomo",
                "core",
                "cores",
                "kernel",
                "github",
                "homepage",
                "repo",
                "metacubex",
                "内核",
                "主页",
                "仓库",
            ],
            lang,
        ))
}

pub(super) fn tap_version_row(
    view: &MainView,
    lang: Lang,
    on_core_page: bool,
    cx: &mut Context<MainView>,
) -> SettingRow {
    let status = &view.state.tap_status;
    let present = status.binary_available || status.running;
    let capability = status.diagnostics_capability;

    let show_capability = present && !on_core_page;
    let (id, label, update) = if on_core_page {
        (
            "settings-tap-version",
            "settings.tap.update",
            "update-tap-core",
        )
    } else {
        (
            "settings-mitm-core",
            "settings.tap.core_label",
            "mitm-legacy-update-tap-core",
        )
    };
    let mut row = field().debug_id(id).label(tr(lang, label)).keywords(&[
        "tap",
        "verge-tapd",
        "mitm",
        "capture",
        "core",
        "cores",
        "update",
        "version",
        "diagnostics",
        "legacy",
        "抓包",
        "内核",
        "更新",
        "版本",
        "诊断",
        "兼容",
    ]);
    if show_capability {
        row = row.description(tr(lang, tap_capability_hint_key(capability)));
    }
    row.child(
        h_flex()
            .items_center()
            .justify_end()
            .gap_2()
            .child(muted(tap_version_label(lang, view), cx))
            .when(show_capability, |row| {
                row.child(tap_capability_pill(lang, capability, cx))
            })
            .when(on_core_page || capability.is_legacy(), |row| {
                row.child(check_button(update, UpdateTarget::Tap, view, cx))
            }),
    )
}

fn build_tap_core_section(
    view: &MainView,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> SettingsSection {
    let section = SettingsSection::new()
        .id("settings-tap-update")
        .category(tr(lang, "settings.nav.core"))
        .title(tr(lang, "settings.group.tap_update"))
        .subtitle(tr(lang, "settings.tap.purpose"))
        .row(tap_version_row(view, lang, true, cx));

    controls(section, UpdateTarget::Tap, view, lang, cx).row(github_row(
        "settings-about-tap-github",
        "settings-about-tap-github-link",
        TAP_GITHUB_URL,
        &[
            "core",
            "cores",
            "tap",
            "mitm",
            "verge-tap",
            "github",
            "homepage",
            "repo",
            "zzzgydi",
            "内核",
            "抓包",
            "主页",
            "仓库",
        ],
        lang,
    ))
}

#[cfg(test)]
mod tests {
    use super::{format_semver_label, tap_capability_badge_key, tap_capability_hint_key};
    use crate::tap::TapDiagnosticsCapability;

    #[test]
    fn format_semver_label_normalizes_prefix() {
        assert_eq!(format_semver_label("1.19.36"), "v1.19.36");
        assert_eq!(format_semver_label("v1.19.36"), "v1.19.36");
        assert_eq!(format_semver_label("V0.1.0"), "v0.1.0");
    }

    #[test]
    fn tap_capability_keys_separate_unknown_supported_and_legacy() {
        assert_eq!(
            tap_capability_badge_key(TapDiagnosticsCapability::Unknown),
            "settings.tap.capability.unknown"
        );
        assert_eq!(
            tap_capability_badge_key(TapDiagnosticsCapability::Supported),
            "settings.tap.capability.supported"
        );
        assert_eq!(
            tap_capability_badge_key(TapDiagnosticsCapability::Legacy),
            "settings.tap.capability.legacy"
        );
        assert_eq!(
            tap_capability_hint_key(TapDiagnosticsCapability::Unknown),
            "settings.tap.capability.unknown_hint"
        );
        assert_eq!(
            tap_capability_hint_key(TapDiagnosticsCapability::Supported),
            "settings.tap.capability.supported_hint"
        );
        assert_eq!(
            tap_capability_hint_key(TapDiagnosticsCapability::Legacy),
            "settings.tap.capability.legacy_hint"
        );
    }
}
