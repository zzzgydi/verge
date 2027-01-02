use super::components::{
    ScrollEdgeMode, ScrollEdgeOverlay, SettingsSection, cell_button_box, cell_switch_box, field,
};
use crate::{
    domain::UpdateTarget,
    i18n::{self, Lang, tr},
    ui::UiAction,
    view::MainView,
};
use cell_ui::palette as c;
use cell_ui::theme::ink;
use cell_ui::tokens::{space, style as ts};
use cell_ui::{Button, ButtonVariant, ControlSize, Switch, SwitchSize, TwExt as _};
use gpui_kit::component::{
    WindowExt as _, h_flex,
    notification::Notification,
    scroll::ScrollableElement as _,
    text::{SelectionFormat, TextView, TextViewState, TextViewStyle},
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

impl UpdateTarget {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::App => "Verge",
            Self::Mihomo => "Mihomo",
            Self::Tap => "Verge Tap",
        }
    }

    fn install(self, version: String) -> UiAction {
        match self {
            Self::App => UiAction::UpdateApplication(version),
            Self::Mihomo => UiAction::UpdateMihomo(version),
            Self::Tap => UiAction::UpdateTapCore(version),
        }
    }
}

fn unavailable(view: &MainView, target: UpdateTarget) -> bool {
    view.state.connection_notice.is_some()
        || (target == UpdateTarget::App
            && (crate::identity::AppChannel::current().is_dev()
                || view.state.app_update_installed.is_some()))
        || view.is_pending(&["app_update_write", "mihomo_write", "tap_core_update_write"])
}

pub(super) fn check_button(
    id: &'static str,
    target: UpdateTarget,
    view: &MainView,
    cx: &mut Context<MainView>,
) -> Div {
    let installing = view.is_pending(&[match target {
        UpdateTarget::App => "app_update_write",
        UpdateTarget::Mihomo => "mihomo_write",
        UpdateTarget::Tap => "tap_core_update_write",
    }]);
    let busy = installing || view.is_pending(&[target.check_key()]);
    let disabled = busy || unavailable(view, target);
    cell_button_box(
        id,
        Button::new(id)
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Small)
            .label(tr(
                view.lang(),
                if installing {
                    "updates.installing"
                } else {
                    "settings.app.check"
                },
            ))
            .disabled(disabled)
            .on_click(
                cx.listener(move |this, _, _, cx| this.dispatch(UiAction::CheckUpdate(target), cx)),
            ),
    )
}

pub(super) fn controls(
    section: SettingsSection,
    target: UpdateTarget,
    view: &MainView,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> SettingsSection {
    let switch_id = match target {
        UpdateTarget::App => "auto-check-app",
        UpdateTarget::Mihomo => "auto-check-mihomo",
        UpdateTarget::Tap => "auto-check-tap",
    };
    let checked = view.check_enabled(target);
    let disabled = view.state.connection_notice.is_some()
        || view.is_pending(&["application_settings_write"])
        || (target == UpdateTarget::App && crate::identity::AppChannel::current().is_dev());
    let section = if target == UpdateTarget::App {
        let beta = view
            .state
            .application_settings
            .as_ref()
            .is_some_and(|snapshot| {
                snapshot.settings.update_channel == crate::application::signed_update::Channel::Beta
            });
        let beta_owner = cx.entity();
        section.row(
            field()
                .label(tr(lang, "updates.beta"))
                .description(tr(lang, "updates.beta.desc"))
                .keywords(&["beta", "stable", "更新通道", "测试版"])
                .child(cell_switch_box(
                    "beta-channel",
                    Switch::new("beta-channel", beta)
                        .size(SwitchSize::Medium)
                        .disabled(
                            disabled || view.is_pending(&["app_update_write", target.check_key()]),
                        )
                        .on_change(move |enabled, _, cx| {
                            beta_owner.update(cx, |this, cx| {
                                use crate::application::signed_update::Channel;
                                let Some(snapshot) = &this.state.application_settings else {
                                    return;
                                };
                                let mut settings = snapshot.settings.clone();
                                settings.update_channel = if enabled {
                                    Channel::Beta
                                } else {
                                    Channel::Stable
                                };
                                this.state.update_checks.remove(&UpdateTarget::App);
                                this.dispatch(UiAction::UpdateSettings(settings), cx);
                            });
                        }),
                )),
        )
    } else {
        section
    };
    let auto_owner = cx.entity();
    section.row(
        field()
            .label(tr(lang, "updates.auto"))
            .description(tr(lang, "updates.auto.desc"))
            .keywords(&["自动更新", "自动检查", "auto", "updates"])
            .child(cell_switch_box(
                switch_id,
                Switch::new(switch_id, checked)
                    .size(SwitchSize::Medium)
                    .disabled(disabled)
                    .on_change(move |enabled, _, cx| {
                        auto_owner.update(cx, |this, cx| {
                            let Some(snapshot) = &this.state.application_settings else {
                                return;
                            };
                            let mut settings = snapshot.settings.clone();
                            settings.auto_update_checks.set(target, enabled);
                            this.dispatch(UiAction::UpdateSettings(settings), cx);
                        });
                    }),
            )),
    )
}

fn release_notes(markdown: Option<&str>, lang: Lang, cx: &mut App) -> Entity<TextViewState> {
    let source = markdown
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| tr(lang, "updates.no_notes"));
    cx.new(|cx| TextViewState::markdown(source, cx))
}

impl MainView {
    pub(crate) fn check_app_from_menu(&mut self, cx: &mut Context<Self>) {
        if !unavailable(self, UpdateTarget::App)
            && !self.is_pending(&[UpdateTarget::App.check_key()])
        {
            self.dispatch(UiAction::CheckUpdate(UpdateTarget::App), cx);
        }
    }

    fn check_enabled(&self, target: UpdateTarget) -> bool {
        self.state
            .application_settings
            .as_ref()
            .is_some_and(|s| s.settings.auto_update_checks.enabled(target))
    }

    pub(crate) fn check_enabled_updates(&mut self, cx: &mut Context<Self>) {
        for target in [UpdateTarget::App, UpdateTarget::Mihomo, UpdateTarget::Tap] {
            if self.check_enabled(target)
                && !unavailable(self, target)
                && !self.is_pending(&[target.check_key()])
                && let Some(id) = self.dispatch_sheet_request(UiAction::CheckUpdate(target), cx)
            {
                self.automatic_checks.insert(target, id);
            }
        }
    }

    pub(crate) fn update_check_finished(
        &mut self,
        target: UpdateTarget,
        automatic: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.remove_notification1::<UpdateTarget>(target.name(), cx);
        if automatic && !self.check_enabled(target) {
            return;
        }
        let Some(checked) = self.state.update_checks.get(&target) else {
            return;
        };
        let Some(status) = checked else {
            if !automatic {
                window.push_notification(
                    Notification::info(tr(self.lang(), "updates.no_release"))
                        .id1::<UpdateTarget>(target.name()),
                    cx,
                );
            }
            return;
        };
        if !status.update_available {
            if !automatic {
                window.push_notification(
                    Notification::info(tr(self.lang(), "updates.up_to_date"))
                        .id1::<UpdateTarget>(target.name()),
                    cx,
                );
            }
            return;
        }
        if !automatic && !window.has_active_dialog(cx) {
            self.show_update(target, window, cx);
            return;
        }
        let view = cx.weak_entity();
        let text = i18n::fmt(
            self.lang(),
            "updates.available",
            &[("name", target.name()), ("version", &status.latest_version)],
        );
        window.push_notification(
            Notification::info(text)
                .id1::<UpdateTarget>(target.name())
                .autohide(false)
                .on_click(move |_, window, cx| {
                    let _ = view.update(cx, |this, cx| this.show_update(target, window, cx));
                }),
            cx,
        );
    }

    fn install_reviewed(&mut self, target: UpdateTarget, expected: &str, cx: &mut Context<Self>) {
        let Some(Some(status)) = self.state.update_checks.get(&target) else {
            return;
        };
        if !unavailable(self, target)
            && status.update_available
            && status.latest_version == expected
        {
            self.dispatch_confirmed(target.install(expected.to_owned()), cx);
        }
    }

    fn show_update(&self, target: UpdateTarget, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Some(status)) = self.state.update_checks.get(&target) else {
            return;
        };
        if !status.update_available || unavailable(self, target) {
            return;
        }
        if window.has_active_dialog(cx) {
            return;
        }
        window.remove_notification1::<UpdateTarget>(target.name(), cx);
        let lang = self.lang();
        let version = status.latest_version.clone();
        let title = i18n::fmt(
            lang,
            "updates.available",
            &[("name", target.name()), ("version", &version)],
        );
        let impact = tr(
            lang,
            match target {
                UpdateTarget::App => "dialog.update_app.desc",
                UpdateTarget::Mihomo => "updates.mihomo.impact",
                UpdateTarget::Tap => "updates.tap.impact",
            },
        );
        let network_warning = target == UpdateTarget::App
            && self
                .state
                .network_settings
                .as_ref()
                .is_some_and(|n| n.tun_enabled);
        let capture_warning = target == UpdateTarget::App && self.state.tap_status.running;
        let document = release_notes(status.release_notes.as_deref(), lang, cx);
        let notes = TextView::new(&document)
            .w_full()
            .selection_format(SelectionFormat::Plain)
            .style(
                TextViewStyle::default()
                    .paragraph_gap(rems(0.5))
                    .heading_font_size(|level, _| match level {
                        1 => px(18.),
                        2 => px(16.),
                        _ => px(14.),
                    }),
            );
        let view = cx.entity();
        window.open_dialog(cx, move |dialog, window, cx| {
            let owner = view.clone();
            let expected = version.clone();
            let notes_scroll = window
                .use_keyed_state("release-notes-scroll-handle", cx, |_, _| ScrollHandle::new())
                .read(cx)
                .clone();
            let notes_viewport = div()
                .relative()
                .w_full()
                .max_h(px(240.))
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .child(
                    div()
                        .id("release-notes-scroll")
                        .w_full()
                        .max_h(px(240.))
                        .min_w_0()
                        .overflow_y_scroll()
                        .track_scroll(&notes_scroll)
                        .pr_n(space::_12)
                        .type_style(ts::BASE)
                        .child(notes.clone()),
                )
                .vertical_scrollbar(&notes_scroll);
            dialog
                .title(title.clone())
                .width(px(488.))
                .child(
                    v_flex()
                        .gap_n(space::_12)
                        .min_w_0()
                        .debug_selector(|| "update-release-notes".into())
                        .child(div().type_style(ts::BASE).muted_fg(cx).child(impact))
                        .when(network_warning, |stack| {
                            stack.child(
                                div()
                                    .type_style(ts::BASE)
                                    .destructive_fg(cx)
                                    .child(tr(lang, "updates.tun")),
                            )
                        })
                        .when(capture_warning, |stack| {
                            stack.child(
                                div()
                                    .type_style(ts::BASE)
                                    .destructive_fg(cx)
                                    .child(tr(lang, "updates.capture")),
                            )
                        })
                        .child(
                            div()
                                .type_style(ts::BASE)
                                .fg(cx)
                                .child(tr(lang, "updates.notes")),
                        )
                        .child(ScrollEdgeOverlay::new(
                            notes_viewport,
                            notes_scroll,
                            ScrollEdgeMode::ListRims(ink(c::POPOVER, cx)),
                        )),
                )
                .footer(
                    h_flex()
                        .justify_end()
                        .gap_n(space::_8)
                        .child(cell_button_box(
                            "cancel-update",
                            Button::new("cancel-update")
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Small)
                                .label(tr(lang, "common.cancel"))
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        ))
                        .child(cell_button_box(
                            "install-update",
                            Button::new("install-update")
                                .variant(ButtonVariant::Primary)
                                .size(ControlSize::Small)
                                .label(tr(lang, "updates.install"))
                                .on_click(move |_, window, cx| {
                                    owner.update(cx, |this, cx| {
                                        if target == UpdateTarget::App {
                                            this.stash_active_editor_draft(cx);
                                            let mitm = this.mitm_page.read(cx);
                                            if !this.profiles_page.drafts.is_empty()
                                                || (mitm.rules_loaded && mitm.is_rules_dirty(cx))
                                            {
                                                window.push_notification(
                                                    Notification::warning(tr(
                                                        lang,
                                                        "updates.unsaved",
                                                    )),
                                                    cx,
                                                );
                                                return;
                                            }
                                        }
                                        this.install_reviewed(target, &expected, cx);
                                    });
                                    window.close_dialog(cx);
                                }),
                        )),
                )
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{UiAction, UpdateTarget};
    use crate::domain::{ApplicationSettings, CommandRisk, SettingsScope};

    #[gpui_kit::test]
    fn release_notes_render_markdown_and_fall_back_for_empty_bodies(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use crate::i18n::{Lang, tr};
        use gpui_kit::AppContext as _;

        cx.update(gpui_kit::init);
        let source = concat!(
            "## Changes\n\n- **Windows** on ARM\n- [Guide](https://example.org)\n\n",
            "| Platform | File |\n| --- | --- |\n| macOS | `app.dmg` |\n\n",
            "```text\nabc  package.zip\n```",
        );
        let notes = cx.update(|cx| super::release_notes(Some(source), Lang::En, cx));
        cx.run_until_parked();
        cx.read_entity(&notes, |notes, _| {
            let text = notes.rendered_text();
            let text = text.as_str();
            for expected in [
                "Changes",
                "Windows on ARM",
                "Guide",
                "app.dmg",
                "abc  package.zip",
            ] {
                assert!(text.contains(expected), "{text:?}");
            }
            for syntax in ["##", "**", "](https:", "| ---", "`app.dmg`", "```"] {
                assert!(!text.contains(syntax), "{text:?}");
            }
        });
        for body in [None, Some("  \n ")] {
            let empty = cx.update(|cx| super::release_notes(body, Lang::ZhCn, cx));
            cx.run_until_parked();
            cx.read_entity(&empty, |notes, _| {
                assert_eq!(
                    notes.rendered_text().as_str().trim(),
                    tr(Lang::ZhCn, "updates.no_notes")
                );
            });
        }
    }

    #[test]
    fn app_checks_default_on_and_engine_preferences_remain_independent() {
        let mut old = serde_json::to_value(ApplicationSettings::default()).unwrap();
        old.as_object_mut().unwrap().remove("auto_update_checks");
        let mut settings: ApplicationSettings = serde_json::from_value(old).unwrap();
        assert_eq!(settings.auto_update_checks, Default::default());
        for target in [UpdateTarget::App, UpdateTarget::Tap, UpdateTarget::Mihomo] {
            assert_eq!(
                settings.auto_update_checks.enabled(target),
                target == UpdateTarget::App
            );
            settings.auto_update_checks.set(target, true);
            assert!(settings.auto_update_checks.enabled(target));
            let saved = serde_json::to_vec(&settings).unwrap();
            assert_eq!(
                serde_json::from_slice::<ApplicationSettings>(&saved).unwrap(),
                settings
            );
            assert_eq!(
                UiAction::CheckUpdate(target).requests()[0].risk(),
                CommandRisk::ReadOnly
            );
            assert_eq!(
                target.install("1.2.3".into()).requests()[0].risk(),
                CommandRisk::PrivilegedWrite
            );
        }
        settings.update_channel = crate::application::signed_update::Channel::Beta;
        let saved = serde_json::to_vec(&settings).unwrap();
        assert_eq!(
            serde_json::from_slice::<ApplicationSettings>(&saved)
                .unwrap()
                .update_channel,
            crate::application::signed_update::Channel::Beta
        );
        settings.reset_scope(SettingsScope::System);
        assert_eq!(
            settings.update_channel,
            crate::application::signed_update::Channel::Stable
        );
        assert_eq!(settings.auto_update_checks, Default::default());
    }
}
