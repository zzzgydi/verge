use super::updates::{check_button, controls};
use crate::domain::UpdateTarget;

use cell_ui::tokens::{space, style as ts};
use cell_ui::{Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Icon, TwExt as _, muted_label};
use gpui_kit::component::{WindowExt as _, h_flex, notification::Notification};
use gpui_kit::{prelude::FluentBuilder as _, *};

use crate::{
    i18n::{self, Lang, tr},
    tap::{TapDiagnosticsCapability, sidecar::TAP_GITHUB_URL},
    ui::{Page, UiAction},
    view::MainView,
};

use super::components::{SettingRow, SettingsSection, cell_button_box, field};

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

fn tap_capability_pill(lang: Lang, capability: TapDiagnosticsCapability) -> Div {
    let (variant, icon) = match capability {
        TapDiagnosticsCapability::Unknown => (BadgeVariant::Secondary, Icon::Info),
        TapDiagnosticsCapability::Supported => (BadgeVariant::Success, Icon::CheckOk),
        TapDiagnosticsCapability::Legacy => (BadgeVariant::Danger, Icon::Alert),
    };
    div()
        .fixed_box()
        .debug_selector(|| "settings-mitm-capability-badge".into())
        .child(
            Badge::new(tr(lang, tap_capability_badge_key(capability)))
                .variant(variant)
                .icon(icon),
        )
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
        .icon(Icon::Github)
        .label(tr(lang, "settings.about.github"))
        .description(url.trim_start_matches("https://"))
        .description_mono(true)
        .keywords(keywords)
        .child(cell_button_box(
            button_id,
            Button::new(button_id)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Small)
                .leading(Icon::ArrowUpRight)
                .label(tr(lang, "settings.about.open_repo"))
                .on_click(move |_, _, _| {
                    crate::gui::open_external_url(url);
                }),
        ))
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
    let version_label = muted_label(version_text, ts::LABEL.tabular(), cx).mono();

    let app_write_loading = view.is_pending(&["app_update_write"]);

    let section = SettingsSection::new()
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
                        .gap_n(space::_8)
                        .child(version_label)
                        .child(check_button(
                            "check-app-update",
                            UpdateTarget::App,
                            view,
                            cx,
                        )),
                ),
        );
    #[cfg(target_os = "linux")]
    let section = if !crate::identity::AppChannel::current().is_dev()
        && crate::application::portable_update::can_install_for_user()
    {
        section.row(
            field()
                .label(tr(lang, "updates.user_install"))
                .description(tr(lang, "updates.user_install.desc"))
                .child(
                    Button::new("install-for-user")
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Small)
                        .label(tr(lang, "updates.install_here"))
                        .on_click(move |_, window, cx| {
                            let task = cx.background_executor().spawn(async {
                                crate::application::portable_update::install_for_user()
                            });
                            window
                                .spawn(cx, async move |cx| {
                                    let result = task.await;
                                    let _ = cx.update(|window, cx| {
                                        let notice = match result {
                                            Ok(()) => Notification::success(tr(
                                                lang,
                                                "updates.user_installed",
                                            )),
                                            Err(error) => Notification::error(error.message),
                                        };
                                        window.push_notification(notice, cx);
                                    });
                                })
                                .detach();
                        }),
                ),
        )
    } else {
        section
    };

    let ds_row = field()
        .debug_id("settings-about-design-system-card")
        .icon(Icon::Palette)
        .label(if lang == Lang::ZhCn {
            "设计系统展台"
        } else {
            "Design System Showcase"
        })
        .description(if lang == Lang::ZhCn {
            "查看 Verge 接入的 Cell GPUI 语义色板、排版刻度、3D 硬件开关与交互组件"
        } else {
            "Explore Verge's Cell GPUI semantic tokens, typography scale, 3D switches, and live components"
        })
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
            "open-about-design-system",
            Button::new("open-about-design-system")
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Small)
                .leading(Icon::ArrowUpRight)
                .label(if lang == Lang::ZhCn {
                    "打开"
                } else {
                    "Open"
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.navigate(Page::DesignSystem, cx);
                })),
        ));

    controls(section, UpdateTarget::App, view, lang, cx)
        .when_some_row(view.state.app_update_installed.clone(), |version| {
            let pending_label =
                muted_label(i18n::fmt_pending_restart(lang, &version), ts::LABEL, cx);
            field()
                .label(tr(lang, "settings.app.pending_restart"))
                .keywords(&["restart", "update", "重启"])
                .child(
                    h_flex()
                        .items_center()
                        .justify_end()
                        .flex_wrap()
                        .gap_n(space::_8)
                        .child(pending_label)
                        .child(cell_button_box(
                            "restart-application",
                            Button::new("restart-application")
                                .variant(ButtonVariant::Primary)
                                .size(ControlSize::Small)
                                .disabled(app_write_loading)
                                .label(tr(lang, "settings.app.restart"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.confirm_restart_application(window, cx);
                                })),
                        )),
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
        .row(ds_row)
}

fn build_mihomo_core_section(
    view: &MainView,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> SettingsSection {
    let mihomo_version_label = mihomo_version_label(view)
        .map(|version| muted_label(version, ts::LABEL.tabular(), cx).mono());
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
                        .gap_n(space::_8)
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
                    h_flex().flex_wrap().justify_end().gap_n(space::_8).children(
                        [
                            ("GeoIP", crate::domain::GeoDataKind::GeoIp),
                            ("GeoSite", crate::domain::GeoDataKind::GeoSite),
                            ("IP DB", crate::domain::GeoDataKind::Country),
                        ]
                        .map(|(label, kind)| {
                            let geo_disabled =
                                view.state.connection_notice.is_some() || mihomo_loading;
                            Button::new(SharedString::from(format!("update-{label}")))
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Small)
                                .label(label)
                                .disabled(geo_disabled)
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
                .child(cell_button_box(
                    "import-geo",
                    Button::new("import-geo")
                        .variant(ButtonVariant::Secondary)
                        .size(ControlSize::Small)
                        .label(tr(lang, "settings.system.settings_import.choose"))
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
                )),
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
            .gap_n(space::_8)
            .child(muted_label(tap_version_label(lang, view), ts::LABEL.tabular(), cx).mono())
            .when(show_capability, |row| {
                row.child(tap_capability_pill(lang, capability))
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
