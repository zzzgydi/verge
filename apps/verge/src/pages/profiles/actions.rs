use crate::{
    domain::{AppError, ErrorCode, Profile, ProfileId, ProfileSource, UpdatePolicy},
    i18n::{self, Lang, tr},
    ui::{UiAction, UiResponseEnvelope},
    view::MainView,
};
use cell_ui::palette as c;
use cell_ui::prelude::{Look, TwExt as _, TwSurfaceExt as _, ink};
use cell_ui::tokens::{radius, role::line, space, style};
use cell_ui::{
    Button as CellButton, ButtonVariant as CellButtonVariant, Icon as CellIcon, Input as CellInput,
};
use gpui_kit::component::{
    Disableable as _, WindowExt as _,
    alert::Alert,
    dialog::DialogButtonProps,
    form::{field, v_form},
    h_flex,
    input::{Editor, InputState},
    notification::Notification,
    tab::{Tab, TabBar},
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::io::Read as _;
use std::path::Path;

pub(crate) const MAX_LOCAL_PROFILE_FILE_BYTES: u64 = 8 * 1024 * 1024;

pub(crate) fn generate_short_profile_id(existing: &[Profile]) -> String {
    let mut bytes = [0u8; 4];
    for attempt in 0..32u32 {
        if getrandom::fill(&mut bytes).is_err() {
            let fallback = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.subsec_nanos())
                .unwrap_or(0)
                .wrapping_add(attempt.wrapping_mul(0x9e37_79b9));
            bytes = fallback.to_le_bytes();
        }
        let candidate = format!(
            "{:02x}{:02x}{:02x}{:02x}",
            bytes[0], bytes[1], bytes[2], bytes[3]
        );
        if !existing
            .iter()
            .any(|profile| profile.id.as_str() == candidate)
        {
            return candidate;
        }
    }
    format!(
        "{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3]
    )
}

pub(crate) fn read_local_profile_yaml_file(
    lang: Lang,
    path: &Path,
) -> Result<(String, Option<String>), AppError> {
    let file = std::fs::File::open(path).map_err(|error| {
        AppError::new(
            ErrorCode::InvalidInput,
            i18n::fmt_load_failed(lang, "sheet.yaml.load_failed", &error.to_string()),
        )
    })?;
    let mut bytes = Vec::new();
    file.take(MAX_LOCAL_PROFILE_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| {
            AppError::new(
                ErrorCode::InvalidInput,
                i18n::fmt_load_failed(lang, "sheet.yaml.load_failed", &error.to_string()),
            )
        })?;
    if bytes.len() as u64 > MAX_LOCAL_PROFILE_FILE_BYTES {
        let reason = match lang {
            Lang::ZhCn => "文件超过 8 MB 体积上限",
            _ => "File exceeds the 8 MB size limit",
        };
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            i18n::fmt_load_failed(lang, "sheet.yaml.load_failed", reason),
        ));
    }
    let yaml = String::from_utf8(bytes).map_err(|_| {
        let reason = match lang {
            Lang::ZhCn => "文件不是有效的 UTF-8 文本",
            _ => "File is not valid UTF-8 text",
        };
        AppError::new(
            ErrorCode::InvalidInput,
            i18n::fmt_load_failed(lang, "sheet.yaml.load_failed", reason),
        )
    })?;
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .map(str::trim)
        .filter(|stem| !stem.is_empty())
        .map(str::to_owned);
    Ok((yaml, stem))
}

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
            self.profiles_page.last_auto_generated_id = None;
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

    pub(crate) fn apply_local_profile_file_result(
        &mut self,
        result: Result<(String, Option<String>), AppError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok((yaml, stem)) => {
                self.profile_yaml
                    .update(cx, |input, cx| input.set_value(yaml, window, cx));
                if self.profile_name.read(cx).value().trim().is_empty()
                    && let Some(stem) = stem
                {
                    self.profile_name
                        .update(cx, |input, cx| input.set_value(stem, window, cx));
                }
                self.profile_import.update(cx, |state, cx| {
                    state.error = None;
                    cx.notify();
                });
            }
            Err(error) => {
                let message = error.message;
                self.profile_import.update(cx, |state, cx| {
                    state.error = Some(message.clone());
                    cx.notify();
                });
                if !window.has_active_dialog(cx) {
                    window.push_notification(Notification::error(message), cx);
                }
            }
        }
    }

    pub(crate) fn choose_local_profile_file(&mut self, cx: &mut Context<Self>) {
        if self.profile_import.read(cx).pending.is_some() {
            return;
        }
        let lang = self.lang();
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr(lang, "profiles.choose_file").into()),
        });
        cx.spawn(async move |view, cx| match receiver.await {
            Ok(Ok(Some(paths))) => {
                if let Some(path) = paths.into_iter().next() {
                    let result = cx
                        .background_executor()
                        .spawn(async move { read_local_profile_yaml_file(lang, &path) })
                        .await;
                    let _ = view.update_in(cx, |this, window, cx| {
                        this.apply_local_profile_file_result(result, window, cx);
                    });
                }
            }
            Ok(Err(error)) => {
                let message = error.to_string();
                let _ = view.update_in(cx, |this, window, cx| {
                    this.profile_import.update(cx, |state, cx| {
                        state.error = Some(message.clone());
                        cx.notify();
                    });
                    if !window.has_active_dialog(cx) {
                        window.push_notification(Notification::error(message), cx);
                    }
                });
            }
            Ok(Ok(None)) | Err(_) => {}
        })
        .detach();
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
        let current_id = self.profile_id.read(cx).value().to_string();
        let should_generate_id = current_id.trim().is_empty()
            || self
                .profiles_page
                .last_auto_generated_id
                .as_deref()
                .is_some_and(|previous| previous == current_id);
        if should_generate_id {
            let generated = generate_short_profile_id(&self.state.profiles);
            self.profiles_page.last_auto_generated_id = Some(generated.clone());
            self.profile_id.update(cx, |input, cx| {
                input.set_value(generated, window, cx);
            });
        }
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
        let initial_focus = std::cell::Cell::new(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            let _observation = &observation;
            if initial_focus.replace(false) {
                name_input.focus_handle(cx).focus(window, cx);
            }
            let local = state.read(cx).local;
            let source = state.clone();
            let busy = state.read(cx).pending.is_some();
            let error = state.read(cx).error.clone();
            let closed_state = state.clone();
            let cancel_state = state.clone();
            let view_file = view.clone();
            let submit = view.clone();
            dialog
                .title(tr(lang, "dialog.import.title"))
                .width(rems(35.).to_pixels(window.rem_size()))
                .child(
                    TabBar::new("import-source")
                        .segmented()
                        .selected_index(usize::from(local))
                        .on_click(move |ix: &usize, _, cx| {
                            source.update(cx, |state, cx| {
                                let local = *ix == 1;
                                if state.pending.is_none() && state.local != local {
                                    state.local = local;
                                    state.error = None;
                                    cx.notify();
                                }
                            });
                        })
                        .children(
                            [
                                ("import-source-remote", "dialog.import.remote"),
                                ("import-source-local", "dialog.import.local"),
                            ]
                            .map(|(id, key)| {
                                Tab::new().flex_1().disabled(busy).child(
                                    div().debug_selector(move || id.into()).child(tr(lang, key)),
                                )
                            }),
                        ),
                )
                .child(
                    v_form()
                        .columns(2)
                        .gap_x(px(12.))
                        .child(
                            field()
                                .label(tr(lang, "dialog.import.id"))
                                .required(true)
                                .child(
                                    div()
                                        .debug_selector(|| "import-profile-id".into())
                                        .child(CellInput::new(&id_input).disabled(busy)),
                                ),
                        )
                        .child(
                            field()
                                .label(tr(lang, "dialog.import.name"))
                                .required(true)
                                .child(
                                    div()
                                        .debug_selector(|| "import-profile-name".into())
                                        .child(CellInput::new(&name_input).disabled(busy)),
                                ),
                        )
                        .when(!local, |form| {
                            form.child(
                                field()
                                    .col_span(2)
                                    .label(tr(lang, "dialog.import.url"))
                                    .description(tr(lang, "dialog.import.url.desc"))
                                    .child(
                                        div()
                                            .debug_selector(|| "import-profile-url".into())
                                            .child(CellInput::new(&url_input).disabled(busy)),
                                    ),
                            )
                            .child(
                                field().label(tr(lang, "dialog.import.interval")).child(
                                    div()
                                        .debug_selector(|| "import-profile-interval".into())
                                        .child(CellInput::new(&interval_input).disabled(busy)),
                                ),
                            )
                            .child(
                                field()
                                    .label("User-Agent")
                                    .description(tr(lang, "dialog.import.user_agent.desc"))
                                    .child(
                                        div()
                                            .debug_selector(|| "import-profile-ua".into())
                                            .child(CellInput::new(&ua_input).disabled(busy)),
                                    ),
                            )
                        })
                        .when(local, |form| {
                            form.child(
                                field().col_span(2).label_indent(false).child(
                                    v_flex()
                                        .debug_selector(|| "import-profile-yaml".into())
                                        .w_full()
                                        .gap_n(space::_8)
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .items_center()
                                                .justify_between()
                                                .flex_wrap()
                                                .gap_n(space::_8)
                                                .child(
                                                    div()
                                                        .type_style(style::BASE)
                                                        .child(tr(lang, "dialog.import.yaml")),
                                                )
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .debug_selector(|| {
                                                            "import-choose-local-file".into()
                                                        })
                                                        .child(
                                                            CellButton::new(
                                                                "import-choose-local-file",
                                                            )
                                                            .variant(CellButtonVariant::Secondary)
                                                            .leading(CellIcon::Folder)
                                                            .label(tr(
                                                                lang,
                                                                "profiles.choose_file",
                                                            ))
                                                            .disabled(busy)
                                                            .on_click(move |_, _, cx| {
                                                                view_file.update(cx, |this, cx| {
                                                                    this.choose_local_profile_file(
                                                                        cx,
                                                                    );
                                                                });
                                                            }),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .overflow_hidden()
                                                .mono()
                                                .type_style(style::LABEL)
                                                .child(
                                                    Editor::new(&yaml_input)
                                                        .bordered(false)
                                                        .readonly(busy)
                                                        .h(px(180.)),
                                                )
                                                .squircle_look(
                                                    radius::CARD,
                                                    Look::new()
                                                        .fill(ink(c::CARD, cx))
                                                        .border(
                                                            line::HAIRLINE,
                                                            ink(c::HAIRLINE_SUBTLE, cx),
                                                        )
                                                        .clip(),
                                                ),
                                        ),
                                ),
                            )
                        }),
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
                                    .type_style(style::BODY)
                                    .child(tr(lang, "dialog.import.pending")),
                            )
                        })
                        .child(
                            h_flex()
                                .gap_n(space::_8)
                                .justify_end()
                                .child(
                                    CellButton::new("cancel")
                                        .variant(CellButtonVariant::Secondary)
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
                                    div()
                                        .flex_none()
                                        .debug_selector(|| "import-submit".into())
                                        .child(
                                            CellButton::new("import-submit")
                                                .variant(CellButtonVariant::Primary)
                                                .label(tr(lang, "dialog.import.submit"))
                                                .disabled(busy)
                                                .on_click(move |_, _, cx| {
                                                    submit.update(cx, |this, cx| {
                                                        this.import_profile(!local, cx)
                                                    });
                                                }),
                                        ),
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
                            .child(CellInput::new(&interval_input)),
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
