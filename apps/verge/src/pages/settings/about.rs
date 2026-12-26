use std::{path::PathBuf, sync::OnceLock};

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use crate::{
    appearance::metrics,
    i18n::{self, Lang, tr},
    pages::{mitm::semantic_pill, muted},
    tap::{TapCoreUpdateStatus, TapDiagnosticsCapability, sidecar::TAP_GITHUB_URL},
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

fn manifest_mihomo_version() -> Option<String> {
    static VERSION: OnceLock<Option<String>> = OnceLock::new();
    VERSION
        .get_or_init(|| {
            let bundled_resources = std::env::current_exe().ok().and_then(|exe| {
                let parent = exe.parent()?;
                if let Some(contents) = parent.parent()
                    && parent.file_name().is_some_and(|name| name == "MacOS")
                    && contents.file_name().is_some_and(|name| name == "Contents")
                {
                    return Some(contents.join("Resources"));
                }
                Some(parent.to_path_buf())
            });
            let manifest_path = std::env::var_os("VERGE_MIHOMO_MANIFEST")
                .map(PathBuf::from)
                .or_else(|| {
                    bundled_resources
                        .as_deref()
                        .and_then(crate::mihomo::resolve_bundled_manifest)
                })
                .unwrap_or_else(|| {
                    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                        .join("../../assets/mihomo/manifest.json")
                });
            crate::mihomo::SidecarManifest::load(&manifest_path)
                .ok()
                .map(|manifest| manifest.version)
                .filter(|version| !version.trim().is_empty())
        })
        .clone()
}

fn mihomo_version_label(view: &MainView) -> Option<String> {
    view.state
        .mihomo_version
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(format_semver_label)
        .or_else(|| manifest_mihomo_version().map(|version| format_semver_label(&version)))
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
    debug_id: &'static str,
    cx: &App,
) -> Div {
    let color = match capability {
        TapDiagnosticsCapability::Unknown => cx.theme().muted_foreground,
        TapDiagnosticsCapability::Supported => cx.theme().success,
        TapDiagnosticsCapability::Legacy => cx.theme().warning,
    };
    semantic_pill(tr(lang, tap_capability_badge_key(capability)), color, cx)
        .debug_selector(move || debug_id.into())
}

fn github_row(
    row_debug_id: &'static str,
    button_id: &'static str,
    repo_label: &'static str,
    url: &'static str,
    keywords: &[&'static str],
    lang: Lang,
) -> SettingRow {
    field()
        .debug_id(row_debug_id)
        .label(tr(lang, "settings.about.github"))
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
                        .child(repo_label)
                        .child(Icon::new(IconName::ChevronRight).xsmall()),
                )
                .on_click(move |_, _, _| {
                    crate::gui::open_external_url(url);
                }),
        )
}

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
    let version_text = format_semver_label(
        app_version
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(env!("CARGO_PKG_VERSION")),
    );
    let version_label = muted(version_text, cx);
    let app_check_loading = view.is_pending(&["app_update"]);
    let app_write_loading = view.is_pending(&["app_update_write"]);

    SettingsSection::new()
        .id("settings-app-update")
        .category(tr(lang, "settings.nav.about"))
        .title(tr(lang, "settings.group.app_update"))
        .row(
            field()
                .debug_id("settings-app-version")
                .label(tr(lang, "settings.about.version"))
                .keywords(&[
                    "about", "verge", "version", "release", "update", "check", "关于", "版本",
                    "更新",
                ])
                .child(
                    h_flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(version_label)
                        .child(
                            Button::new("check-app-update")
                                .debug_selector(|| "check-app-update".into())
                                .disabled(dev)
                                .label(tr(lang, "settings.app.check"))
                                .small()
                                .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                .outline()
                                .loading(app_check_loading)
                                .when(!dev && !app_check_loading, |b| b.cursor_pointer())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.dispatch(UiAction::CheckAppUpdate, cx);
                                })),
                        ),
                ),
        )
        .when_some_row(view.state.app_update.clone(), |status| {
            field()
                .label(tr(lang, "settings.app.latest"))
                .keywords(&["about", "update", "latest", "version", "最新", "版本"])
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
                    .keywords(&["update", "download", "upgrade", "更新", "下载"])
                    .child(
                        h_flex().child(
                            Button::new("update-application")
                                .debug_selector(|| "update-application".into())
                                .disabled(dev)
                                .label(tr(lang, "settings.app.update.download"))
                                .small()
                                .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                .outline()
                                .loading(app_write_loading)
                                .when(!dev && !app_write_loading, |b| b.cursor_pointer())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.confirm_update_application(window, cx);
                                })),
                        ),
                    )
            },
        )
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
            "zzzgydi/verge",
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
    let mihomo_loading = view.is_pending(&["application_settings_write"]);

    SettingsSection::new()
        .id("settings-core")
        .category(tr(lang, "settings.nav.about"))
        .title(tr(lang, "settings.group.core"))
        .row(
            field()
                .debug_id("settings-core-update")
                .label(tr(lang, "settings.core.update"))
                .keywords(&[
                    "mihomo", "core", "kernel", "update", "version", "内核", "更新", "版本",
                ])
                .child(
                    h_flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .when_some(mihomo_version_label, |row, version| row.child(version))
                        .child(
                            Button::new("update-mihomo")
                                .debug_selector(|| "update-mihomo".into())
                                .label(tr(lang, "settings.app.check"))
                                .small()
                                .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                .outline()
                                .loading(mihomo_loading)
                                .when(!mihomo_loading, |b| b.cursor_pointer())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.dispatch(UiAction::UpdateMihomo, cx);
                                })),
                        ),
                ),
        )
        .row(
            field()
                .debug_id("settings-core-geo")
                .label(tr(lang, "settings.geo"))
                .keywords(&["geo", "geoip", "geosite", "mmdb", "country", "规则库"])
                .child(
                    h_flex().gap_2().children(
                        [
                            ("GeoIP", crate::domain::GeoDataKind::GeoIp),
                            ("GeoSite", crate::domain::GeoDataKind::GeoSite),
                            ("IP DB", crate::domain::GeoDataKind::Country),
                        ]
                        .map(|(label, kind)| {
                            let geo_disabled = view.state.selected_profile.is_none()
                                || view.state.connection_notice.is_some()
                                || mihomo_loading;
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
        .row(github_row(
            "settings-about-mihomo-github",
            "settings-about-mihomo-github-link",
            "MetaCubeX/mihomo",
            MIHOMO_GITHUB_URL,
            &[
                "about",
                "mihomo",
                "core",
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
    about: bool,
    cx: &mut Context<MainView>,
) -> SettingRow {
    let status = &view.state.tap_status;
    let present = status.binary_available || status.running;
    let capability = status.diagnostics_capability;
    let loading = view.is_pending(&["tap_core_update"]);
    let (id, label, badge, update) = if about {
        (
            "settings-tap-version",
            "settings.tap.update",
            "settings-tap-capability-badge",
            "update-tap-core",
        )
    } else {
        (
            "settings-mitm-core",
            "settings.tap.core_label",
            "settings-mitm-capability-badge",
            "mitm-legacy-update-tap-core",
        )
    };
    let mut row = field().debug_id(id).label(tr(lang, label)).keywords(&[
        "tap",
        "verge-tapd",
        "mitm",
        "core",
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
    if present {
        row = row.description(tr(lang, tap_capability_hint_key(capability)));
    }
    row.child(
        h_flex()
            .items_center()
            .justify_end()
            .gap_2()
            .child(muted(tap_version_label(lang, view), cx))
            .when(present, |row| {
                row.child(tap_capability_pill(lang, capability, badge, cx))
            })
            .when(about || capability.is_legacy(), |row| {
                row.child(
                    Button::new(update)
                        .debug_selector(move || update.into())
                        .label(tr(lang, "settings.tap.update.button"))
                        .small()
                        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                        .outline()
                        .loading(loading)
                        .when(!loading, |b| b.cursor_pointer())
                        .on_click(
                            cx.listener(|this, _, _, cx| {
                                this.dispatch(UiAction::UpdateTapCore, cx)
                            }),
                        ),
                )
            }),
    )
}

fn build_tap_core_section(
    view: &MainView,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> SettingsSection {
    let tap_update = view.state.tap_core_update.clone();
    let section = SettingsSection::new()
        .id("settings-tap-update")
        .category(tr(lang, "settings.nav.about"))
        .title(tr(lang, "settings.group.tap_update"))
        .row(tap_version_row(view, lang, true, cx));

    section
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
        .row(github_row(
            "settings-about-tap-github",
            "settings-about-tap-github-link",
            "zzzgydi/verge-tap",
            TAP_GITHUB_URL,
            &[
                "about",
                "verge-tap",
                "github",
                "homepage",
                "repo",
                "zzzgydi",
                "抓包",
                "主页",
                "仓库",
            ],
            lang,
        ))
}

#[cfg(test)]
mod tests {
    use super::{
        format_semver_label, manifest_mihomo_version, tap_capability_badge_key,
        tap_capability_hint_key,
    };
    use crate::tap::TapDiagnosticsCapability;

    #[test]
    fn format_semver_label_normalizes_prefix() {
        assert_eq!(format_semver_label("1.19.36"), "v1.19.36");
        assert_eq!(format_semver_label("v1.19.36"), "v1.19.36");
        assert_eq!(format_semver_label("V0.1.0"), "v0.1.0");
    }

    #[test]
    fn manifest_mihomo_version_loads_bundled_manifest() {
        let version = manifest_mihomo_version().expect("bundled mihomo manifest version");
        assert!(!version.trim().is_empty());
        assert!(format_semver_label(&version).starts_with('v'));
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
