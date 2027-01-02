use crate::{
    domain::{AppCommand, AppError, ErrorCode, Profile, ProfileSource, UpdatePolicy},
    i18n::tr,
    ui::{UiAction, UiResponse, UiResponseEnvelope},
    view::MainView,
};
use cell_ui::prelude::{TwExt as _, ink};
use cell_ui::tokens::space;
use cell_ui::{
    Button as CellButton, ButtonVariant as CellButtonVariant, Input as CellInput, palette as c,
};
use gpui_kit::component::{
    WindowExt as _,
    dialog::DialogButtonProps,
    form::{field, v_form},
    h_flex,
    input::InputState,
    notification::Notification,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

type SaveDetails = std::rc::Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) -> bool>;

impl MainView {
    pub fn open_profile_details(
        &mut self,
        profile: Profile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.details_request.update(cx, |request, cx| {
            *request = None;
            cx.notify();
        });
        let lang = self.lang();
        let remote = matches!(profile.source, ProfileSource::Remote { .. });
        let name = cx.new(|cx| InputState::new(window, cx).default_value(profile.name.clone()));
        let url = cx.new(|cx| {
            InputState::new(window, cx).default_value(match &profile.source {
                ProfileSource::Remote { url } => url.clone(),
                _ => String::new(),
            })
        });
        let interval = cx.new(|cx| {
            InputState::new(window, cx).default_value(match profile.update_policy {
                UpdatePolicy::Interval { seconds } => seconds.to_string(),
                _ => String::new(),
            })
        });
        let ua = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "placeholder.profile_user_agent"))
                .default_value(profile.user_agent.clone().unwrap_or_default())
        });
        let view = cx.entity();
        let request = self.details_request.clone();
        let observation = std::rc::Rc::new(cx.observe(&request, |_, _, cx| cx.notify()));
        window.open_dialog(cx, move |dialog, window, cx| {
            let _observation = &observation;
            let busy = request.read(cx).is_some();
            let name = name.clone();
            let url = url.clone();
            let interval = interval.clone();
            let ua = ua.clone();
            let view = view.clone();
            let id = profile.id.clone();
            let original_source = profile.source.clone();
            let save: SaveDetails = {
                let name = name.clone();
                let url = url.clone();
                let interval = interval.clone();
                let ua = ua.clone();
                let view = view.clone();
                std::rc::Rc::new(move |_, window, cx| {
                    let result = (|| -> Result<(), AppError> {
                        let value = interval.read(cx).value().trim().to_owned();
                        let update_policy =
                            if !remote || value.is_empty() {
                                UpdatePolicy::Manual
                            } else {
                                let seconds =
                                    value.parse::<u64>().ok().filter(|s| *s > 0).ok_or_else(
                                        || {
                                            AppError::new(
                                                ErrorCode::InvalidInput,
                                                tr(lang, "profile.interval_optional"),
                                            )
                                        },
                                    )?;
                                UpdatePolicy::Interval { seconds }
                            };
                        let name = name.read(cx).value().to_string();
                        let source = if remote {
                            ProfileSource::Remote {
                                url: url.read(cx).value().trim().to_owned(),
                            }
                        } else {
                            original_source.clone()
                        };
                        let agent = ua.read(cx).value().trim().to_owned();
                        let user_agent = (remote && !agent.is_empty()).then_some(agent);
                        Profile::new(
                            id.clone(),
                            &name,
                            source.clone(),
                            update_policy.clone(),
                            0,
                            user_agent.clone(),
                        )?;
                        view.update(cx, |view, cx| {
                            if view.details_request.read(cx).is_none() {
                                let pending = view.dispatch_sheet_request(
                                    UiAction::UpdateProfileDetails {
                                        id: id.clone(),
                                        name,
                                        source,
                                        update_policy,
                                        user_agent,
                                    },
                                    cx,
                                );
                                view.details_request.update(cx, |request, cx| {
                                    *request = pending;
                                    cx.notify();
                                });
                            }
                        });
                        Ok(())
                    })();
                    if let Err(error) = result {
                        window.push_notification(Notification::error(error.message), cx);
                    }
                    false
                })
            };
            let save_click = save.clone();
            dialog
                .title(tr(lang, "profiles.edit_details"))
                .width(rems(32.).to_pixels(window.rem_size()))
                .child(
                    v_form()
                        .gap_n(space::_12)
                        .child(
                            field()
                                .label(tr(lang, "dialog.import.name"))
                                .required(true)
                                .description(tr(
                                    lang,
                                    if remote {
                                        "profile.details.desc"
                                    } else {
                                        "profile.local_edit_desc"
                                    },
                                ))
                                .child(
                                    div()
                                        .debug_selector(|| "profile-details-name".into())
                                        .child(CellInput::new(&name).disabled(busy)),
                                ),
                        )
                        .when(remote, |form| {
                            form.child(
                                field()
                                    .label(tr(lang, "dialog.import.url"))
                                    .required(true)
                                    .child(CellInput::new(&url).disabled(busy)),
                            )
                            .child(
                                field()
                                    .label(tr(lang, "dialog.import.interval"))
                                    .description(tr(lang, "profile.interval_optional"))
                                    .child(CellInput::new(&interval).disabled(busy)),
                            )
                            .child(
                                field()
                                    .label("User-Agent")
                                    .child(CellInput::new(&ua).disabled(busy)),
                            )
                        }),
                )
                .footer(
                    h_flex()
                        .gap_n(space::_8)
                        .justify_end()
                        .child(
                            CellButton::new("profile-details-cancel")
                                .variant(CellButtonVariant::Secondary)
                                .label(tr(lang, "common.cancel"))
                                .on_click({
                                    let view = view.clone();
                                    move |_, window, cx| {
                                        view.update(cx, |view, cx| {
                                            view.details_request.update(cx, |request, cx| {
                                                *request = None;
                                                cx.notify();
                                            });
                                        });
                                        window.close_dialog(cx);
                                    }
                                }),
                        )
                        .child(
                            div()
                                .flex_none()
                                .debug_selector(|| "profile-details-save".into())
                                .child({
                                    let save_btn = CellButton::new("profile-details-save")
                                        .variant(CellButtonVariant::Primary)
                                        .label(tr(lang, "common.save"))
                                        .disabled(busy)
                                        .on_click(move |event, window, cx| {
                                            save_click(event, window, cx);
                                        });
                                    if busy {
                                        save_btn.icon_slot(cell_ui::motion::spinner(
                                            "profile-details-save-spin",
                                            cell_ui::tokens::icon::MD,
                                            ink(c::PRIMARY_FOREGROUND, cx),
                                        ))
                                    } else {
                                        save_btn
                                    }
                                }),
                        ),
                )
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(tr(lang, "common.save"))
                        .cancel_text(tr(lang, "common.cancel"))
                        .show_cancel(true),
                )
                .on_close(move |_, _, cx| {
                    view.update(cx, |view, cx| {
                        view.details_request.update(cx, |request, cx| {
                            *request = None;
                            cx.notify();
                        });
                    });
                })
                .on_ok(move |event, window, cx| save(event, window, cx))
        });
    }

    pub(crate) fn details_response(
        &mut self,
        envelope: &UiResponseEnvelope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if envelope.request_id.is_none() || envelope.request_id != *self.details_request.read(cx) {
            return;
        }
        if let UiResponse::Profile {
            request: AppCommand::UpdateProfileDetails { .. },
            result,
        } = &envelope.response
        {
            self.details_request.update(cx, |request, cx| {
                *request = None;
                cx.notify();
            });
            if result.is_ok() {
                window.close_dialog(cx);
            }
        }
    }
}
