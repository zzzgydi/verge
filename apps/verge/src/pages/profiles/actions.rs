use crate::{
    domain::{AppError, ErrorCode, ProfileId, ProfileSource, UpdatePolicy},
    i18n::{self, tr},
    ui::{UiAction, UiResponseEnvelope},
    view::MainView,
};
use gpui_kit::component::{
    Disableable as _, WindowExt as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    dialog::DialogButtonProps,
    form::{field, v_form},
    h_flex,
    input::{Editor, Input, InputState},
    notification::Notification,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

impl MainView {
    pub(crate) fn finish_profile_import(
        &mut self,
        envelope: &UiResponseEnvelope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::domain::AppCommand;
        if envelope.request_id.is_none()
            || envelope.request_id != self.profile_import.read(cx).pending
        {
            return;
        }
        let crate::ui::UiResponse::Profile { request, result } = &envelope.response else {
            return;
        };
        if !matches!(
            request,
            AppCommand::ImportProfile { .. } | AppCommand::ImportRemoteProfile { .. }
        ) {
            return;
        }
        self.profile_import.update(cx, |state, cx| {
            state.pending = None;
            state.error = result.as_ref().err().map(|error| error.message.clone());
            cx.notify();
        });
        if result.is_err() {
            return;
        }
        let matches = match request {
            AppCommand::ImportProfile { id, name, yaml, .. } => {
                self.profile_id.read(cx).value().as_str() == id.as_str()
                    && self.profile_name.read(cx).value().as_str() == name
                    && self.profile_yaml.read(cx).value().as_str() == yaml
            }
            AppCommand::ImportRemoteProfile {
                id,
                name,
                url,
                update_policy,
                user_agent,
            } => {
                self.profile_id.read(cx).value().as_str() == id.as_str()
                    && self.profile_name.read(cx).value().as_str() == name
                    && self.profile_url.read(cx).value().as_str() == url
                    && matches!(update_policy, UpdatePolicy::Interval { seconds } if self.profile_interval.read(cx).value().parse::<u64>().ok() == Some(*seconds))
                    && self.profile_user_agent.read(cx).value().trim()
                        == user_agent.as_deref().unwrap_or("")
            }
            _ => false,
        };
        if matches {
            for input in [&self.profile_id, &self.profile_name] {
                input.update(cx, |input, cx| input.set_value("", window, cx));
            }
            if matches!(request, AppCommand::ImportRemoteProfile { .. }) {
                for input in [&self.profile_url, &self.profile_user_agent] {
                    input.update(cx, |input, cx| input.set_value("", window, cx));
                }
                self.profile_interval
                    .update(cx, |input, cx| input.set_value("3600", window, cx));
            } else {
                self.profile_yaml.update(cx, |input, cx| {
                    input.set_value(
                        "mode: rule\nmixed-port: 7890\nproxies: []\nproxy-groups: []\nrules: []\n",
                        window,
                        cx,
                    )
                });
            }
            window.close_dialog(cx);
        }
    }

    pub fn import_profile(&mut self, remote: bool, cx: &mut Context<Self>) {
        if self.profile_import.read(cx).pending.is_some() {
            return;
        }
        let action = (|| -> Result<UiAction, AppError> {
            let id = ProfileId::parse(self.profile_id.read(cx).value().to_string())?;
            let name = self.profile_name.read(cx).value().to_string();
            if remote {
                let seconds = self
                    .profile_interval
                    .read(cx)
                    .value()
                    .parse::<u64>()
                    .ok()
                    .filter(|seconds| *seconds > 0)
                    .ok_or_else(|| {
                        AppError::new(
                            ErrorCode::InvalidInput,
                            tr(self.lang(), "profiles.interval.invalid"),
                        )
                    })?;
                let user_agent = self.profile_user_agent.read(cx).value().trim().to_string();
                Ok(UiAction::ImportRemoteProfile {
                    id,
                    name,
                    url: self.profile_url.read(cx).value().to_string(),
                    update_policy: UpdatePolicy::Interval { seconds },
                    user_agent: (!user_agent.is_empty()).then_some(user_agent),
                })
            } else {
                Ok(UiAction::ImportProfile {
                    id,
                    name,
                    yaml: self.profile_yaml.read(cx).value().to_string(),
                    source: ProfileSource::Local,
                    update_policy: UpdatePolicy::Manual,
                })
            }
        })();
        let (pending, error) = match action {
            Ok(action) => {
                let pending = self.dispatch_sheet_request(action, cx);
                let error = pending.is_none().then(|| {
                    self.state
                        .connection_notice
                        .clone()
                        .or_else(|| {
                            self.state
                                .last_error
                                .as_ref()
                                .map(|error| error.message.clone())
                        })
                        .unwrap_or_else(|| tr(self.lang(), "connection.action_unavailable").into())
                });
                (pending, error)
            }
            Err(error) => (None, Some(error.message)),
        };
        self.profile_import.update(cx, |state, cx| {
            state.pending = pending;
            state.error = error;
            cx.notify();
        });
    }

    pub fn set_update_interval(
        &mut self,
        id: ProfileId,
        value: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), AppError> {
        match value.parse::<u64>() {
            Ok(seconds) if seconds > 0 => {
                self.dispatch(
                    UiAction::SetProfileUpdatePolicy {
                        id,
                        update_policy: UpdatePolicy::Interval { seconds },
                    },
                    cx,
                );
                Ok(())
            }
            _ => {
                let error = AppError::new(
                    ErrorCode::InvalidInput,
                    tr(self.lang(), "profiles.interval.invalid"),
                );
                self.state.set_error(error.clone());
                cx.notify();
                Err(error)
            }
        }
    }

    /// 导入配置对话框：表单字段持有 MainView 上的输入状态，确认后 dispatch。
    pub fn open_import_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.profile_import.update(cx, |state, cx| {
            *state = Default::default();
            cx.notify();
        });
        let lang = self.lang();
        let view = cx.entity();
        let state = self.profile_import.clone();
        let observation = std::rc::Rc::new(cx.observe(&state, |_, _, cx| cx.notify()));
        let id_input = self.profile_id.clone();
        let name_input = self.profile_name.clone();
        let url_input = self.profile_url.clone();
        let interval_input = self.profile_interval.clone();
        let ua_input = self.profile_user_agent.clone();
        let yaml_input = self.profile_yaml.clone();
        window.open_dialog(cx, move |dialog, window, cx| {
            let _observation = &observation;
            let busy = state.read(cx).pending.is_some();
            let error = state.read(cx).error.clone();
            let closed_state = state.clone();
            let cancel_state = state.clone();
            let view_local = view.clone();
            let view_remote = view.clone();
            dialog
                .title(tr(lang, "dialog.import.title"))
                .width(rems(35.).to_pixels(window.rem_size()))
                .child(
                    v_form()
                        .child(
                            field()
                                .label(tr(lang, "dialog.import.id"))
                                .required(true)
                                .child(Input::new(&id_input).readonly(busy)),
                        )
                        .child(
                            field()
                                .label(tr(lang, "dialog.import.name"))
                                .required(true)
                                .child(Input::new(&name_input).readonly(busy)),
                        )
                        .child(
                            field()
                                .label(tr(lang, "dialog.import.url"))
                                .description(tr(lang, "dialog.import.url.desc"))
                                .child(Input::new(&url_input).readonly(busy)),
                        )
                        .child(
                            field()
                                .label(tr(lang, "dialog.import.interval"))
                                .child(Input::new(&interval_input).readonly(busy)),
                        )
                        .child(
                            field()
                                .label("User-Agent")
                                .description(tr(lang, "dialog.import.user_agent.desc"))
                                .child(Input::new(&ua_input).readonly(busy)),
                        )
                        .child(
                            field()
                                .label(tr(lang, "dialog.import.yaml"))
                                .child(Editor::new(&yaml_input).readonly(busy).h_32()),
                        ),
                )
                .on_close(move |_, _, cx| {
                    closed_state.update(cx, |state, cx| {
                        state.pending = None;
                        cx.notify();
                    });
                })
                .on_ok(|_, _, _| false)
                .footer(
                    v_flex()
                        .w_full()
                        .gap_2()
                        .when_some(error, |footer, error| {
                            footer.child(
                                div()
                                    .debug_selector(|| "profile-import-feedback".into())
                                    .child(Alert::error("profile-import-error", error)),
                            )
                        })
                        .when(busy, |footer| {
                            footer.child(
                                div()
                                    .debug_selector(|| "profile-import-feedback".into())
                                    .text_sm()
                                    .child(tr(lang, "dialog.import.pending")),
                            )
                        })
                        .child(
                            h_flex()
                                .gap_2()
                                .justify_end()
                                .child(
                                    Button::new("cancel")
                                        .label(tr(
                                            lang,
                                            if busy {
                                                "common.close"
                                            } else {
                                                "common.cancel"
                                            },
                                        ))
                                        .on_click(move |_, window, cx| {
                                            cancel_state.update(cx, |state, cx| {
                                                state.pending = None;
                                                cx.notify();
                                            });
                                            window.close_dialog(cx);
                                        }),
                                )
                                .child(
                                    Button::new("import-local")
                                        .label(tr(lang, "dialog.import.local"))
                                        .outline()
                                        .disabled(busy)
                                        .on_click(move |_, _, cx| {
                                            view_local.update(cx, |this, cx| {
                                                this.import_profile(false, cx)
                                            });
                                        }),
                                )
                                .child(
                                    Button::new("import-remote")
                                        .label(tr(lang, "dialog.import.remote"))
                                        .primary()
                                        .disabled(busy)
                                        .on_click(move |_, _, cx| {
                                            view_remote.update(cx, |this, cx| {
                                                this.import_profile(true, cx)
                                            });
                                        }),
                                ),
                        ),
                )
        });
    }

    /// “设置间隔”对话框：从目标配置初始化，独立于导入表单。
    pub fn open_interval_dialog(
        &mut self,
        id: ProfileId,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang();
        let view = cx.entity();
        let value = self
            .state
            .profiles
            .iter()
            .find(|profile| profile.id == id)
            .and_then(|profile| match profile.update_policy {
                UpdatePolicy::Interval { seconds } => Some(seconds.to_string()),
                UpdatePolicy::Manual => None,
            })
            .unwrap_or_default();
        let interval_input = cx.new(|cx| InputState::new(window, cx).default_value(value));
        window.open_dialog(cx, move |dialog, window, _| {
            let view = view.clone();
            let id = id.clone();
            let interval_input = interval_input.clone();
            dialog
                .title(i18n::fmt_titled(lang, "dialog.interval.title", &name))
                .width(rems(26.).to_pixels(window.rem_size()))
                .child(
                    v_form().child(
                        field()
                            .label(tr(lang, "dialog.import.interval"))
                            .description(tr(lang, "dialog.interval.desc"))
                            .child(Input::new(&interval_input)),
                    ),
                )
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(tr(lang, "common.save"))
                        .cancel_text(tr(lang, "common.cancel"))
                        .show_cancel(true),
                )
                .on_ok(move |_, window, cx| {
                    let value = interval_input.read(cx).value();
                    match view.update(cx, |this, cx| {
                        this.set_update_interval(id.clone(), &value, cx)
                    }) {
                        Ok(()) => true,
                        Err(error) => {
                            window.push_notification(
                                Notification::error(error.message).autohide(false),
                                cx,
                            );
                            false
                        }
                    }
                })
        });
    }

    /// 删除配置的确认弹窗。
    pub fn confirm_delete_profile(
        &mut self,
        id: ProfileId,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang();
        let view = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let view = view.clone();
            let id = id.clone();
            alert
                .confirm()
                .title(i18n::fmt_delete_profile_title(lang, &name))
                .description(tr(lang, "dialog.delete_profile.desc"))
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(tr(lang, "common.delete"))
                        .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
                        .cancel_text(tr(lang, "common.cancel"))
                        .show_cancel(true),
                )
                .on_ok(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.dispatch_confirmed(UiAction::DeleteProfile(id.clone()), cx);
                    });
                    true
                })
        });
    }
}
