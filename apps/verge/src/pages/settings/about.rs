use gpui_kit::component::{
    Disableable as _, Icon, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
};
use gpui_kit::*;

use crate::{
    appearance::metrics,
    i18n::{self, Lang, tr},
    pages::muted,
    tap::sidecar::TAP_GITHUB_URL,
    ui::UiAction,
    view::MainView,
};

use super::components::{SettingsSection, field};

pub(super) fn format_semver_label(raw: &str) -> String {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    if trimmed.starts_with(|ch: char| ch.is_ascii_digit()) {
        format!("v{trimmed}")
    } else {
        trimmed.to_owned()
    }
}

pub(super) fn tap_version_label(lang: Lang, view: &MainView) -> String {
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

pub(super) fn render(
    view: &MainView,
    app_version: Option<String>,
    dev: bool,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> Vec<SettingsSection> {
    vec![
        build_verge_section(view, app_version, dev, lang, cx),
        build_verge_tap_section(view, lang, cx),
    ]
}

fn build_verge_section(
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
    let version_desc = if dev || app_version.is_none() {
        tr(lang, "settings.app.version_dev")
    } else {
        tr(lang, "settings.app.check.desc")
    };

    SettingsSection::new()
        .id("settings-about-verge")
        .category(tr(lang, "settings.nav.about"))
        .title(crate::identity::AppChannel::current().name())
        .subtitle(tr(lang, "settings.about.verge.desc"))
        .row(
            field()
                .debug_id("settings-about-verge-version")
                .label(tr(lang, "settings.about.version"))
                .description(version_desc)
                .keywords(&[
                    "about", "verge", "version", "update", "check", "关于", "版本", "更新",
                ])
                .child(
                    h_flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(muted(version_text, cx))
                        .child(
                            Button::new("about-check-app-update")
                                .debug_selector(|| "about-check-app-update".into())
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
                .keywords(&["about", "update", "latest", "version", "最新", "版本"])
                .child(muted(
                    i18n::fmt_app_latest(lang, &status.latest_version, status.update_available),
                    cx,
                ))
        })
        .row(
            field()
                .label(tr(lang, "settings.about.license"))
                .keywords(&["about", "license", "gpl", "open source", "开源", "协议"])
                .child(muted("GPL-3.0-or-later", cx)),
        )
        .row(
            field()
                .debug_id("settings-about-verge-github")
                .label(tr(lang, "settings.about.github"))
                .keywords(&[
                    "about", "github", "homepage", "repo", "source", "zzzgydi", "主页", "仓库",
                ])
                .child(
                    Button::new("settings-about-verge-github-link")
                        .debug_selector(|| "settings-about-verge-github-link".into())
                        .small()
                        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                        .ghost()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1()
                                .child("zzzgydi/verge")
                                .child(Icon::new(IconName::ChevronRight).xsmall()),
                        )
                        .on_click(|_, _, _| {
                            crate::gui::open_external_url(crate::gui::VERGE_GITHUB_URL);
                        }),
                ),
        )
}

fn build_verge_tap_section(
    view: &MainView,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> SettingsSection {
    let tap_version = tap_version_label(lang, view);
    let mut version_row = field()
        .debug_id("settings-about-tap-version")
        .label(tr(lang, "settings.about.version"))
        .keywords(&[
            "about",
            "verge-tap",
            "verge-tapd",
            "tap",
            "mitm",
            "version",
            "抓包",
            "内核",
            "版本",
        ]);
    if let Some(path) = view.state.tap_status.binary_path.clone() {
        version_row = version_row.description(path).description_mono(true);
    }

    SettingsSection::new()
        .id("settings-about-tap")
        .category(tr(lang, "settings.nav.about"))
        .title(tr(lang, "settings.about.tap.title"))
        .subtitle(tr(lang, "settings.about.tap.desc"))
        .row(version_row.child(muted(tap_version, cx)))
        .row(
            field()
                .label(tr(lang, "settings.about.license"))
                .keywords(&["about", "verge-tap", "license", "mit", "开源", "协议"])
                .child(muted("MIT", cx)),
        )
        .row(
            field()
                .debug_id("settings-about-tap-github")
                .label(tr(lang, "settings.about.github"))
                .keywords(&[
                    "about",
                    "verge-tap",
                    "github",
                    "homepage",
                    "repo",
                    "zzzgydi",
                    "抓包",
                    "主页",
                    "仓库",
                ])
                .child(
                    Button::new("settings-about-tap-github-link")
                        .debug_selector(|| "settings-about-tap-github-link".into())
                        .small()
                        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                        .ghost()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1()
                                .child("zzzgydi/verge-tap")
                                .child(Icon::new(IconName::ChevronRight).xsmall()),
                        )
                        .on_click(|_, _, _| {
                            crate::gui::open_external_url(TAP_GITHUB_URL);
                        }),
                ),
        )
}
