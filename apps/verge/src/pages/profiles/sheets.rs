use std::rc::Rc;

use crate::{
    appearance,
    domain::{AppCommand, AppCommandOutput, AppError, ErrorCode, ProfileId},
    format,
    i18n::{self, Lang, tr},
    mcp::backend::McpNodePoolEntry,
    ui::{UiAction, UiResponse, UiResponseEnvelope},
    view::{MainView, RuntimeSheetMeta, SheetState},
};
use cell_ui::palette as c;
use cell_ui::prelude::{Look, Rounding, TwExt as _, TwSurfaceExt as _, ink};
use cell_ui::tokens::{radius, role::line, space, style};
use cell_ui::{
    Badge as CellBadge, BadgeVariant as CellBadgeVariant, Button as CellButton,
    ButtonVariant as CellButtonVariant, Icon as CellIcon, Input as CellInput,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, WindowExt as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    dialog::DialogButtonProps,
    form::{field, v_form},
    h_flex,
    input::{Editor, EditorState, InputState},
    notification::Notification,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

pub(super) struct NodeYamlDialogState {
    load_request_id: Option<u64>,
    loading: bool,
    load_error: Option<String>,
    save_request_id: Option<u64>,
    saving: bool,
    save_error: Option<String>,
    is_manual: bool,
    manual_node_id: Option<String>,
    initial_name: String,
    name_input: Entity<InputState>,
    tags_input: Entity<InputState>,
    editor: Entity<EditorState>,
}

pub(crate) fn resolve_edited_display_name(
    name_input: &str,
    initial_name: &str,
    yaml: &str,
) -> Option<String> {
    let trimmed = name_input.trim();
    if trimmed != initial_name.trim() {
        return (!trimmed.is_empty()).then(|| trimmed.to_owned());
    }
    if let Ok(serde_yaml::Value::Mapping(map)) = serde_yaml::from_str::<serde_yaml::Value>(yaml)
        && let Some(yaml_name) = map
            .get(serde_yaml::Value::String("name".to_owned()))
            .and_then(serde_yaml::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        && yaml_name != initial_name.trim()
    {
        return None;
    }
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn copy_editor_value(lang: Lang, editor: &Entity<EditorState>, window: &mut Window, cx: &mut App) {
    let yaml = editor.read(cx).value().to_string();
    cx.write_to_clipboard(ClipboardItem::new_string(yaml));
    window.push_notification(Notification::success(tr(lang, "common.copied")), cx);
}

pub(crate) fn is_empty_merge_yaml(yaml: &str) -> bool {
    let trimmed = yaml.trim();
    if trimmed.is_empty()
        || trimmed == "rules: []"
        || trimmed == "{}"
        || trimmed == crate::config::EMPTY_PIPELINE_YAML.trim()
    {
        return true;
    }
    !trimmed
        .lines()
        .any(|line| line.trim_start().starts_with('#'))
        && crate::config::parse_merge_yaml(yaml)
            .ok()
            .is_some_and(|config| config.steps.is_empty())
}

pub(crate) fn merge_editor_display_yaml(lang: Lang, yaml: &str) -> String {
    if is_empty_merge_yaml(yaml) {
        tr(lang, "sheet.merge.default_template").to_owned()
    } else {
        yaml.to_owned()
    }
}

pub(super) fn inline_back_button(lang: Lang, cx: &mut Context<MainView>) -> impl IntoElement {
    let tip = tr(lang, "common.back");
    div()
        .id("profiles-back-overview-wrap")
        .flex_none()
        .debug_selector(|| "profiles-back-overview".into())
        .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
        .child(
            CellButton::new("profiles-back-overview")
                .variant(CellButtonVariant::Icon)
                .icon(CellIcon::ArrowLeft)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.return_to_profile_overview(cx);
                })),
        )
}

impl MainView {
    pub(super) fn request_node_yaml(
        &mut self,
        node: McpNodePoolEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if node.origin == "provider" {
            return;
        }
        let Some(request_id) = self.dispatch_sheet_request(
            UiAction::LoadNodeYaml {
                node_ref: node.node_ref.clone(),
                name: node.name.clone(),
            },
            cx,
        ) else {
            return;
        };
        let lang = self.lang();
        let view_entity = cx.entity();
        let is_manual = node.origin == "manual";
        let manual_node_id = is_manual.then(|| node.node_id.clone()).flatten();
        let initial_name = super::nodepool::effective_node_name(&node).to_owned();
        let initial_tags = node.tags.join(", ");
        let dialog_state = cx.new(|cx| NodeYamlDialogState {
            load_request_id: Some(request_id),
            loading: true,
            load_error: None,
            save_request_id: None,
            saving: false,
            save_error: None,
            is_manual,
            manual_node_id,
            initial_name: initial_name.clone(),
            name_input: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(initial_name)
                    .placeholder(tr(lang, "profiles.nodepool.import.name_placeholder"))
            }),
            tags_input: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(initial_tags)
                    .placeholder(tr(lang, "profiles.nodepool.import.tags_placeholder"))
            }),
            editor: cx.new(|cx| {
                EditorState::new(window, cx)
                    .language("yaml")
                    .default_value(tr(lang, "sheet.yaml.loading"))
            }),
        });
        let observation = Rc::new(cx.observe(&dialog_state, |_, _, cx| cx.notify()));
        // The dialog owns the plaintext. Closing it also drops any late reply.
        self.profiles_page.node_yaml_dialog = Some(dialog_state.downgrade());

        window.open_dialog(cx, move |dialog, window, cx| {
            let _observation = &observation;
            let _ = (cx.theme().mono_font_family.as_ref(), cx.theme().border);
            let (
                loading,
                load_error,
                saving,
                save_error,
                is_manual,
                name_input,
                tags_input,
                editor,
            ) = {
                let state = dialog_state.read(cx);
                (
                    state.loading,
                    state.load_error.clone(),
                    state.saving,
                    state.save_error.clone(),
                    state.is_manual,
                    state.name_input.clone(),
                    state.tags_input.clone(),
                    state.editor.clone(),
                )
            };
            let locked = loading || saving || load_error.is_some();
            let error_message = load_error.or(save_error);
            let editor_for_copy = editor.clone();
            let submit_state = dialog_state.clone();
            let submit_view = view_entity.clone();
            let save_label = tr(
                lang,
                if is_manual {
                    "profiles.nodepool.edit.save"
                } else {
                    "profiles.nodepool.edit.save_copy"
                },
            );

            dialog
                .title(tr(lang, "profiles.nodepool.full_yaml"))
                .width(rems(38.).to_pixels(window.rem_size()))
                .child(
                    v_flex()
                        .debug_selector(|| "nodepool-yaml-dialog".into())
                        .w_full()
                        .gap_3()
                        .child(if is_manual {
                            div()
                                .type_style(style::NOTE)
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(lang, "profiles.nodepool.edit.manual_hint"))
                                .into_any_element()
                        } else {
                            div()
                                .debug_selector(|| "nodepool-yaml-cow-notice".into())
                                .child(Alert::info(
                                    "nodepool-yaml-cow-alert",
                                    tr(lang, "profiles.nodepool.edit.cow_notice"),
                                ))
                                .into_any_element()
                        })
                        .child(
                            v_form()
                                .columns(2)
                                .gap_x_n(space::_12)
                                .child(
                                    field()
                                        .label(tr(lang, "profiles.nodepool.edit.name_label"))
                                        .child(
                                            div()
                                                .debug_selector(|| "nodepool-yaml-name".into())
                                                .child(
                                                    CellInput::new(&name_input).disabled(locked),
                                                ),
                                        ),
                                )
                                .child(
                                    field()
                                        .label(tr(lang, "profiles.nodepool.edit.tags_label"))
                                        .child(
                                            div()
                                                .debug_selector(|| "nodepool-yaml-tags".into())
                                                .child(
                                                    CellInput::new(&tags_input).disabled(locked),
                                                ),
                                        ),
                                ),
                        )
                        .child(
                            v_flex()
                                .w_full()
                                .gap_1p5()
                                .child(
                                    h_flex()
                                        .w_full()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .type_style(style::LABEL)
                                                .text_color(cx.theme().foreground)
                                                .child(tr(
                                                    lang,
                                                    "profiles.nodepool.edit.yaml_label",
                                                )),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .debug_selector(|| "nodepool-yaml-copy".into())
                                                .child(
                                                    CellButton::new("nodepool-yaml-copy")
                                                        .variant(CellButtonVariant::Ghost)
                                                        .leading(CellIcon::Copy)
                                                        .label(tr(lang, "common.copy"))
                                                        .disabled(locked)
                                                        .on_click(move |_, window, cx| {
                                                            copy_editor_value(
                                                                lang,
                                                                &editor_for_copy,
                                                                window,
                                                                cx,
                                                            );
                                                        }),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .debug_selector(|| "nodepool-yaml-editor".into())
                                        .w_full()
                                        .h(px(300.))
                                        .overflow_hidden()
                                        .mono()
                                        .type_style(style::LABEL)
                                        .child(Editor::new(&editor).readonly(locked).h_full())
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
                .on_ok(|_, _, _| false)
                .footer(
                    v_flex()
                        .w_full()
                        .gap_2()
                        .when_some(error_message, |footer, message| {
                            footer.child(
                                div()
                                    .debug_selector(|| "nodepool-yaml-error".into())
                                    .child(Alert::error("nodepool-yaml-error-alert", message)),
                            )
                        })
                        .child(
                            h_flex()
                                .w_full()
                                .justify_end()
                                .gap_2()
                                .child(
                                    Button::new("nodepool-yaml-cancel")
                                        .debug_selector(|| "nodepool-yaml-cancel".into())
                                        .outline()
                                        .cursor_pointer()
                                        .label(tr(lang, "common.cancel"))
                                        .on_click(|_, window, cx| {
                                            window.close_dialog(cx);
                                        }),
                                )
                                .child(
                                    Button::new("nodepool-yaml-save")
                                        .debug_selector(|| "nodepool-yaml-save".into())
                                        .primary()
                                        .loading(saving)
                                        .disabled(locked)
                                        .when(!locked, |b| b.cursor_pointer())
                                        .label(save_label)
                                        .on_click(move |_, _, cx| {
                                            let (
                                                is_locked,
                                                yaml_raw,
                                                name_raw,
                                                tags_raw,
                                                is_manual,
                                                manual_node_id,
                                                initial_name,
                                            ) = {
                                                let state = submit_state.read(cx);
                                                (
                                                    state.loading
                                                        || state.saving
                                                        || state.load_error.is_some(),
                                                    state.editor.read(cx).value().to_string(),
                                                    state.name_input.read(cx).value().to_string(),
                                                    state.tags_input.read(cx).value().to_string(),
                                                    state.is_manual,
                                                    state.manual_node_id.clone(),
                                                    state.initial_name.clone(),
                                                )
                                            };
                                            if is_locked {
                                                return;
                                            }
                                            if yaml_raw.trim().is_empty() {
                                                submit_state.update(cx, |state, cx| {
                                                    state.save_error = Some(
                                                        tr(
                                                            lang,
                                                            "profiles.nodepool.edit.error_empty_yaml",
                                                        )
                                                        .to_owned(),
                                                    );
                                                    cx.notify();
                                                });
                                                return;
                                            }
                                            let display_name = resolve_edited_display_name(
                                                &name_raw,
                                                &initial_name,
                                                &yaml_raw,
                                            );
                                            let tags = super::nodepool::parse_tags_csv(&tags_raw);
                                            let target_node_id =
                                                if is_manual { manual_node_id } else { None };
                                            submit_view.update(cx, |this, cx| {
                                                let expected_revision = is_manual
                                                    .then_some(this.state.nodes_revision);
                                                let request_id = this.dispatch_sheet_request(
                                                    UiAction::UpsertManualNode {
                                                        node_id: target_node_id,
                                                        display_name,
                                                        tags: Some(tags),
                                                        uri: None,
                                                        yaml: Some(yaml_raw),
                                                        proxy: None,
                                                        expected_revision,
                                                        include_hidden: this
                                                            .state
                                                            .nodes_include_hidden,
                                                    },
                                                    cx,
                                                );
                                                submit_state.update(cx, |state, cx| {
                                                    state.save_request_id = request_id;
                                                    state.saving = request_id.is_some();
                                                    state.save_error = if request_id.is_some() {
                                                        None
                                                    } else {
                                                        this.state
                                                            .last_error
                                                            .as_ref()
                                                            .map(|e| e.message.clone())
                                                    };
                                                    cx.notify();
                                                });
                                            });
                                        }),
                                ),
                        ),
                )
        });
    }

    fn begin_yaml_load(&mut self, id: ProfileId, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_inline_editor_dirty_subscriptions(cx);
        self.profiles_page.yaml_dirty = false;
        self.script_editor = None;
        let lang = self.lang();
        self.sheet_state.update(cx, |state, cx| {
            *state = SheetState {
                pending_yaml: Some(id.clone()),
                ..Default::default()
            };
            cx.notify();
        });
        self.yaml_editor.update(cx, |editor, cx| {
            editor.set_value(tr(lang, "sheet.yaml.loading"), window, cx)
        });
        self.refresh_inline_yaml_dirty(cx);
        self.load_profile_sheet(UiAction::LoadProfileYaml(id), window, cx);
    }

    pub(super) fn reload_inline_yaml(
        &mut self,
        id: ProfileId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.profiles_page.target = Some(super::ProfileInspectTarget::Profile(id.clone()));
        self.profiles_page.subview = super::ProfileDetailSubview::Yaml;
        self.begin_yaml_load(id, window, cx);
        cx.notify();
    }

    /// 在 Profiles 右侧面板内联打开单配置原始 YAML 编辑器（不弹窗）。
    pub fn open_inline_yaml(&mut self, id: ProfileId, window: &mut Window, cx: &mut Context<Self>) {
        let already_open = matches!(
            (&self.profiles_page.target, self.profiles_page.subview),
            (Some(super::ProfileInspectTarget::Profile(current)), super::ProfileDetailSubview::Yaml)
                if current == &id
        );
        if already_open {
            return;
        }
        self.stash_active_editor_draft(cx);
        self.ensure_inline_editor_dirty_subscriptions(cx);
        self.profiles_page.target = Some(super::ProfileInspectTarget::Profile(id.clone()));
        self.profiles_page.subview = super::ProfileDetailSubview::Yaml;
        if let Some(draft) = self
            .profiles_page
            .drafts
            .get(&super::ProfileDraftKey::Yaml(id.clone()))
            .cloned()
        {
            self.script_editor = None;
            self.reset_inline_merge_baseline();
            self.profiles_page.yaml_loaded_baseline = Some((id, draft.baseline));
            self.sheet_state.update(cx, |state, cx| {
                *state = SheetState::default();
                cx.notify();
            });
            self.yaml_editor
                .update(cx, |editor, cx| editor.set_value(draft.content, window, cx));
            self.refresh_inline_yaml_dirty(cx);
        } else {
            self.reset_inline_yaml_baseline();
            self.reset_inline_merge_baseline();
            self.begin_yaml_load(id, window, cx);
        }
        cx.notify();
    }

    pub(super) fn confirm_save_yaml(
        &mut self,
        id: ProfileId,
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
                .title(i18n::fmt_save_yaml_title(lang, id.as_str()))
                .description(tr(lang, "sheet.yaml.confirm_desc"))
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(tr(lang, "common.save"))
                        .cancel_text(tr(lang, "common.cancel"))
                        .show_cancel(true),
                )
                .on_ok(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        let yaml = this.yaml_editor.read(cx).value().to_string();
                        this.dispatch(
                            UiAction::UpdateProfileYaml {
                                id: id.clone(),
                                yaml,
                            },
                            cx,
                        );
                    });
                    true
                })
        });
    }

    #[cfg(test)]
    pub fn open_yaml_sheet(&mut self, id: ProfileId, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang();
        self.begin_yaml_load(id.clone(), window, cx);
        let sheet_state = self.sheet_state.clone();
        let view = cx.entity();
        let editor = self.yaml_editor.clone();
        let mono = cx.theme().mono_font_family.clone();
        window.open_sheet(cx, move |sheet, _, cx| {
            let sheet_state = sheet_state.clone();
            let id = id.clone();
            let editor = editor.clone();
            let mono = mono.clone();
            let loading = sheet_state.read(cx).pending_yaml.as_ref() == Some(&id);
            sheet
                .title(i18n::fmt_titled(lang, "sheet.yaml.title", id.as_str()))
                .size(rems(32.))
                .on_close(move |_, _, cx| {
                    sheet_state.update(cx, |state, cx| {
                        *state = SheetState::default();
                        cx.notify();
                    })
                })
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .font_family(mono)
                        .type_style(style::LABEL)
                        .child(Editor::new(&editor).h_full()),
                )
                .footer(
                    h_flex()
                        .gap_2()
                        .justify_end()
                        .child(
                            Button::new("copy-yaml")
                                .label(tr(lang, "common.copy"))
                                .ghost()
                                .disabled(loading)
                                .when(!loading, |b| b.cursor_pointer())
                                .on_click({
                                    let editor = editor.clone();
                                    move |_, window, cx| {
                                        copy_editor_value(lang, &editor, window, cx);
                                    }
                                }),
                        )
                        .child(
                            Button::new("save-yaml")
                                .debug_selector(|| "save-yaml".into())
                                .label(tr(lang, "sheet.yaml.save"))
                                .primary()
                                .disabled(loading)
                                .when(!loading, |b| b.cursor_pointer())
                                .on_click({
                                    let view = view.clone();
                                    let id = id.clone();
                                    move |_, window, cx| {
                                        view.update(cx, |this, cx| {
                                            this.confirm_save_yaml(id.clone(), window, cx);
                                        });
                                    }
                                }),
                        ),
                )
        });
    }

    fn load_profile_sheet(
        &mut self,
        action: UiAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request_id = self.dispatch_sheet_request(action, cx);
        self.sheet_state.update(cx, |state, cx| {
            state.request_id = request_id;
            cx.notify();
        });
        if request_id.is_none() {
            let error = self.state.last_error.clone().unwrap_or_else(|| {
                AppError::new(
                    ErrorCode::Conflict,
                    tr(self.lang(), "connection.reconnecting"),
                )
            });
            if self.sheet_state.read(cx).pending_yaml.is_some() {
                self.fail_yaml_sheet(&error, window, cx);
            } else if self.sheet_state.read(cx).pending_merge {
                self.fail_merge_sheet(&error, window, cx);
            } else if self.sheet_state.read(cx).pending_profile_merge.is_some() {
                self.fail_profile_merge_sheet(&error, window, cx);
            } else if self.sheet_state.read(cx).pending_runtime {
                self.fail_runtime_sheet(&error, window, cx);
            } else {
                self.fail_merged_sheet(&error, window, cx);
            }
        }
    }

    fn open_pending_rules(
        &mut self,
        request: &AppCommand,
        message: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (id, retry) = match request {
            AppCommand::SelectProfile { id } => {
                (Some(id.clone()), UiAction::SelectProfile(id.clone()))
            }
            AppCommand::RegenerateComposedProfile { id } => (
                Some(id.clone()),
                UiAction::RegenerateComposedProfile { id: id.clone() },
            ),
            AppCommand::ComposeProfile { id, name, recipe } => (
                None,
                UiAction::ComposeProfile {
                    id: id.clone(),
                    name: name.clone(),
                    recipe: (**recipe).clone(),
                },
            ),
            _ => return,
        };
        let lang = self.lang();
        let view = cx.entity();
        let message = message.to_owned();
        window.open_dialog(cx, move |dialog, window, _| {
            let retry_view = view.clone();
            let retry_action = retry.clone();
            let continue_view = view.clone();
            let continue_action = UiAction::ApplyWithPendingRules(Box::new(retry.clone()));
            dialog
                .title(tr(lang, "profiles.rules_unavailable"))
                .width(rems(34.).to_pixels(window.rem_size()))
                .child(div().type_style(style::BODY).child(message.clone()))
                .child(
                    div()
                        .type_style(style::BODY)
                        .child(tr(lang, "profiles.rules_pending_note")),
                )
                .footer(
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .justify_end()
                        .child(
                            Button::new("pending-edit")
                                .debug_selector(|| "pending-edit".into())
                                .label(tr(lang, "profiles.rules_change_proxy"))
                                .on_click({
                                    let view = view.clone();
                                    let profile_id = id.clone();
                                    move |_, window, cx| {
                                        window.close_dialog(cx);
                                        if let Some(id) = profile_id.clone() {
                                            view.update(cx, |view, cx| {
                                                view.dispatch(UiAction::EditComposition(id), cx)
                                            });
                                        }
                                    }
                                }),
                        )
                        .child(
                            Button::new("pending-continue")
                                .debug_selector(|| "pending-continue".into())
                                .label(tr(lang, "profiles.rules_continue"))
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    continue_view.update(cx, |view, cx| {
                                        view.retry_composition(continue_action.clone(), true, cx)
                                    });
                                }),
                        )
                        .child(
                            Button::new("pending-retry")
                                .debug_selector(|| "pending-retry".into())
                                .label(tr(lang, "profiles.rules_retry"))
                                .primary()
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    retry_view.update(cx, |view, cx| {
                                        view.retry_composition(retry_action.clone(), false, cx)
                                    });
                                }),
                        ),
                )
        });
    }

    /// 只消费当前编辑器请求的结果；无关响应和上次缓存都不能结束加载。
    pub(crate) fn profile_sheet_response(
        &mut self,
        envelope: &UiResponseEnvelope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let UiResponse::Profile {
            request,
            result: Err(error),
        } = &envelope.response
            && error.code == ErrorCode::RuleSetsUnavailable
        {
            self.open_pending_rules(request, &error.message, window, cx);
        }
        self.finish_node_dialog(envelope, window, cx);
        if let UiResponse::Profile {
            request: AppCommand::GetNodeYaml { .. },
            result,
        } = &envelope.response
        {
            if let Some(dialog_state) = self
                .profiles_page
                .node_yaml_dialog
                .as_ref()
                .and_then(WeakEntity::upgrade)
                && dialog_state.read(cx).load_request_id == envelope.request_id
                && envelope.request_id.is_some()
            {
                let editor = dialog_state.read(cx).editor.clone();
                match result {
                    Ok(res) => {
                        let AppCommandOutput::NodeYaml(yaml) = &res.output else {
                            return;
                        };
                        editor.update(cx, |state, cx| state.set_value(yaml.clone(), window, cx));
                        dialog_state.update(cx, |state, cx| {
                            state.load_request_id = None;
                            state.loading = false;
                            state.load_error = None;
                            cx.notify();
                        });
                    }
                    Err(error) => {
                        editor.update(cx, |state, cx| {
                            state.set_value(error.message.clone(), window, cx)
                        });
                        dialog_state.update(cx, |state, cx| {
                            state.load_request_id = None;
                            state.loading = false;
                            state.load_error = Some(error.message.clone());
                            cx.notify();
                        });
                    }
                }
            }
            return;
        }
        if let UiResponse::Profile {
            request: AppCommand::UpsertManualNode { .. },
            result,
        } = &envelope.response
            && let Some(dialog_state) = self
                .profiles_page
                .node_yaml_dialog
                .as_ref()
                .and_then(WeakEntity::upgrade)
            && dialog_state.read(cx).save_request_id == envelope.request_id
            && envelope.request_id.is_some()
        {
            match result {
                Ok(res) => {
                    let is_manual = dialog_state.read(cx).is_manual;
                    let saved_id = match &res.output {
                        AppCommandOutput::ManualNodeUpserted(out) => {
                            (!out.node_id.is_empty()).then(|| out.node_id.clone())
                        }
                        _ => None,
                    };
                    self.profiles_page.node_yaml_dialog = None;
                    window.close_dialog(cx);
                    if window.has_active_dialog(cx) {
                        window.close_dialog(cx);
                    }
                    let lang = self.lang();
                    let notice = if is_manual {
                        tr(lang, "profiles.nodepool.edit.saved").to_owned()
                    } else if let Some(id) = saved_id.as_deref() {
                        i18n::fmt(lang, "profiles.nodepool.edit.saved_copy", &[("id", id)])
                    } else {
                        tr(lang, "profiles.nodepool.edit.saved_copy_generic").to_owned()
                    };
                    window.push_notification(Notification::success(notice), cx);
                }
                Err(error) => {
                    dialog_state.update(cx, |state, cx| {
                        state.save_request_id = None;
                        state.saving = false;
                        state.save_error = Some(error.message.clone());
                        cx.notify();
                    });
                }
            }
            return;
        }
        if let UiResponse::Profile {
            request,
            result: Ok(res),
        } = &envelope.response
        {
            match &res.output {
                AppCommandOutput::Composition { id, name, recipe } => {
                    super::composer::open(
                        self,
                        Some((id.clone(), name.clone(), (**recipe).clone())),
                        window,
                        cx,
                    );
                    return;
                }
                AppCommandOutput::CompositionPreview { yaml, warnings } => {
                    let editor = cx.new(|cx| {
                        EditorState::new(window, cx)
                            .language("yaml")
                            .default_value(yaml.clone())
                    });
                    let detail = warnings.join("\n");
                    let lang = self.lang();
                    window.open_dialog(cx, move |dialog, window, _| {
                        dialog
                            .title(tr(lang, "profiles.action.preview_composition"))
                            .width(rems(40.).to_pixels(window.rem_size()))
                            .when(!detail.is_empty(), |d| {
                                d.child(div().type_style(style::BODY).child(detail.clone()))
                            })
                            .child(
                                div()
                                    .h(px(360.))
                                    .child(Editor::new(&editor).readonly(true).h_full()),
                            )
                    });
                    return;
                }
                _ => {}
            }
            if let AppCommandOutput::CompositionReview {
                node_count,
                warnings,
            } = &res.output
            {
                let action = match request {
                    AppCommand::RegenerateComposedProfile { id } => {
                        UiAction::RegenerateComposedProfile { id: id.clone() }
                    }
                    AppCommand::ComposeProfile { id, name, recipe } => UiAction::ComposeProfile {
                        id: id.clone(),
                        name: name.clone(),
                        recipe: (**recipe).clone(),
                    },
                    _ => return,
                };
                let lang = self.lang();
                let title = i18n::fmt(
                    lang,
                    "profiles.compose.review",
                    &[("count", &node_count.to_string())],
                );
                let detail = warnings.join("\n");
                let view = cx.entity();
                window.open_alert_dialog(cx, move |alert, _, _| {
                    let view = view.clone();
                    let action = action.clone();
                    alert
                        .confirm()
                        .title(title.clone())
                        .description(detail.clone())
                        .button_props(
                            DialogButtonProps::default()
                                .ok_text(tr(lang, "profiles.compose.continue"))
                                .cancel_text(tr(lang, "common.cancel"))
                                .show_cancel(true),
                        )
                        .on_ok(move |_, _, cx| {
                            view.update(cx, |this, cx| {
                                this.retry_composition(action.clone(), true, cx)
                            });
                            true
                        })
                });
                return;
            }
            match request {
                AppCommand::UpdateProfileYaml { id, yaml } => {
                    self.profiles_page
                        .drafts
                        .remove(&super::ProfileDraftKey::Yaml(id.clone()));
                    if self
                        .profiles_page
                        .yaml_loaded_baseline
                        .as_ref()
                        .is_some_and(|(cur, _)| cur == id)
                    {
                        self.profiles_page.yaml_loaded_baseline = Some((id.clone(), yaml.clone()));
                        self.refresh_inline_yaml_dirty(cx);
                    }
                }
                AppCommand::UpdateMergeConfig { yaml }
                | AppCommand::SavePipelineConfig { id: None, yaml, .. } => {
                    self.profiles_page
                        .drafts
                        .remove(&super::ProfileDraftKey::GlobalMerge);
                    if let AppCommandOutput::PipelineConfig { revision, .. } = &res.output {
                        self.profiles_page
                            .pipeline_editor_revisions
                            .insert(None, revision.clone());
                    }
                    if self
                        .profiles_page
                        .merge_loaded_baseline
                        .as_ref()
                        .is_some_and(|(scope, _)| scope.is_none())
                    {
                        self.profiles_page.merge_loaded_baseline = Some((None, yaml.clone()));
                        self.refresh_inline_merge_dirty(cx);
                    }
                }
                AppCommand::UpdateProfileMergeConfig { id, yaml }
                | AppCommand::SavePipelineConfig {
                    id: Some(id), yaml, ..
                } => {
                    let saved_revision = envelope.request_id.and_then(|rid| {
                        self.profiles_page.profile_merge_save_revisions.remove(&rid)
                    });
                    if let AppCommandOutput::PipelineConfig { revision, .. } = &res.output {
                        self.profiles_page
                            .pipeline_editor_revisions
                            .insert(Some(id.clone()), revision.clone());
                    }
                    let key = super::ProfileDraftKey::ProfileMerge(id.clone());
                    let should_remove = match self.profiles_page.drafts.get(&key) {
                        Some(draft) => match saved_revision {
                            Some(saved_rev) => draft.revision <= saved_rev,
                            None => draft.content == *yaml,
                        },
                        None => false,
                    };
                    if should_remove {
                        self.profiles_page.drafts.remove(&key);
                    } else if let Some(draft) = self.profiles_page.drafts.get_mut(&key) {
                        // A newer stashed draft exists: keep its content intact and advance its baseline.
                        draft.baseline = yaml.clone();
                    }
                    if self
                        .profiles_page
                        .merge_loaded_baseline
                        .as_ref()
                        .is_some_and(|(scope, _)| scope.as_ref() == Some(id))
                    {
                        self.profiles_page.merge_loaded_baseline =
                            Some((Some(id.clone()), yaml.clone()));
                        self.refresh_inline_merge_dirty(cx);
                    }
                }
                AppCommand::GetPipelineConfig { .. }
                    if envelope.request_id.is_none()
                        || envelope.request_id != self.sheet_state.read(cx).request_id =>
                {
                    if let AppCommandOutput::PipelineConfig {
                        id, yaml, revision, ..
                    } = &res.output
                    {
                        // Background metadata refresh (e.g. after Enable toggle, Pin, or Undo):
                        // only advance the editor's cached CAS revision when the returned persisted
                        // YAML still matches the editor's loaded/stashed baseline, preserving any
                        // unsaved draft without silently clobbering external YAML edits.
                        let display_yaml = merge_editor_display_yaml(self.lang(), yaml);
                        let baseline = self
                            .profiles_page
                            .merge_loaded_baseline
                            .as_ref()
                            .and_then(|(scope, base)| (scope == id).then_some(base))
                            .or_else(|| {
                                let key = match id {
                                    None => super::ProfileDraftKey::GlobalMerge,
                                    Some(pid) => super::ProfileDraftKey::ProfileMerge(pid.clone()),
                                };
                                self.profiles_page.drafts.get(&key).map(|d| &d.baseline)
                            });
                        if baseline.is_some_and(|base| *base == display_yaml) {
                            self.profiles_page
                                .pipeline_editor_revisions
                                .insert(id.clone(), revision.clone());
                        }
                    }
                }
                AppCommand::SetMergeEnabled { .. } => {
                    self.dispatch(UiAction::GetPipelineConfig { id: None }, cx);
                }
                AppCommand::SetProfileMergeEnabled { id, .. } => {
                    self.dispatch(
                        UiAction::GetPipelineConfig {
                            id: Some(id.clone()),
                        },
                        cx,
                    );
                }
                AppCommand::PinConnectionRule { .. } => {
                    if let AppCommandOutput::PinnedRule {
                        profile_id: Some(id),
                        ..
                    } = &res.output
                    {
                        self.dispatch(
                            UiAction::GetPipelineConfig {
                                id: Some(id.clone()),
                            },
                            cx,
                        );
                    }
                }
                AppCommand::DeleteProfile { id } => {
                    self.profiles_page
                        .drafts
                        .remove(&super::ProfileDraftKey::Yaml(id.clone()));
                    self.profiles_page
                        .drafts
                        .remove(&super::ProfileDraftKey::ProfileMerge(id.clone()));
                    self.profiles_page
                        .drafts
                        .remove(&super::ProfileDraftKey::Script(Some(id.clone())));
                    self.profiles_page
                        .pipeline_editor_revisions
                        .remove(&Some(id.clone()));
                }
                AppCommand::UndoLastPinnedRule => {
                    if let Some(id) = self.state.last_pinned_profile.clone() {
                        self.dispatch(UiAction::GetPipelineConfig { id: Some(id) }, cx);
                    }
                }
                _ => {}
            }
        }
        if envelope.request_id.is_none()
            || envelope.request_id != self.sheet_state.read(cx).request_id
        {
            return;
        }
        let UiResponse::Profile { request, result } = &envelope.response else {
            return;
        };
        self.sheet_state.update(cx, |state, cx| {
            state.request_id = None;
            cx.notify();
        });
        match request {
            AppCommand::GetProfileYaml { id }
                if self.sheet_state.read(cx).pending_yaml.as_ref() == Some(id) =>
            {
                match result {
                    Ok(result) => {
                        if let AppCommandOutput::ProfileYaml { yaml, .. } = &result.output {
                            self.ensure_inline_editor_dirty_subscriptions(cx);
                            self.sheet_state.update(cx, |state, cx| {
                                state.pending_yaml = None;
                                cx.notify();
                            });
                            self.profiles_page.yaml_loaded_baseline =
                                Some((id.clone(), yaml.clone()));
                            self.yaml_editor.update(cx, |editor, cx| {
                                editor.set_value(yaml.clone(), window, cx)
                            });
                            self.refresh_inline_yaml_dirty(cx);
                        }
                    }
                    Err(error) => self.fail_yaml_sheet(error, window, cx),
                }
            }
            AppCommand::GetMergeConfig | AppCommand::GetPipelineConfig { id: None }
                if self.sheet_state.read(cx).pending_merge =>
            {
                match result {
                    Ok(result) => {
                        let loaded_yaml = match &result.output {
                            AppCommandOutput::PipelineConfig { yaml, .. }
                            | AppCommandOutput::MergeConfigYaml { yaml, .. } => Some(yaml),
                            _ => None,
                        };
                        if let Some(yaml) = loaded_yaml {
                            self.ensure_inline_editor_dirty_subscriptions(cx);
                            self.sheet_state.update(cx, |state, cx| {
                                state.pending_merge = false;
                                cx.notify();
                            });
                            if let AppCommandOutput::PipelineConfig { revision, .. } =
                                &result.output
                            {
                                self.profiles_page
                                    .pipeline_editor_revisions
                                    .insert(None, revision.clone());
                            }
                            let display_yaml = merge_editor_display_yaml(self.lang(), yaml);
                            self.profiles_page.merge_loaded_baseline =
                                Some((None, display_yaml.clone()));
                            self.sync_merge_editor_placeholder(window, cx);
                            self.merge_editor.update(cx, |editor, cx| {
                                editor.set_value(display_yaml, window, cx)
                            });
                            self.refresh_inline_merge_dirty(cx);
                        }
                    }
                    Err(error) => self.fail_merge_sheet(error, window, cx),
                }
            }
            AppCommand::GetProfileMergeConfig { id }
            | AppCommand::GetPipelineConfig { id: Some(id) }
                if self.sheet_state.read(cx).pending_profile_merge.as_ref() == Some(id) =>
            {
                match result {
                    Ok(result) => {
                        let loaded_yaml = match &result.output {
                            AppCommandOutput::PipelineConfig { yaml, .. }
                            | AppCommandOutput::ProfileMergeConfigYaml { yaml, .. } => Some(yaml),
                            _ => None,
                        };
                        if let Some(yaml) = loaded_yaml {
                            self.ensure_inline_editor_dirty_subscriptions(cx);
                            self.sheet_state.update(cx, |state, cx| {
                                state.pending_profile_merge = None;
                                cx.notify();
                            });
                            if let AppCommandOutput::PipelineConfig { revision, .. } =
                                &result.output
                            {
                                self.profiles_page
                                    .pipeline_editor_revisions
                                    .insert(Some(id.clone()), revision.clone());
                            }
                            let display_yaml = merge_editor_display_yaml(self.lang(), yaml);
                            self.profiles_page.merge_loaded_baseline =
                                Some((Some(id.clone()), display_yaml.clone()));
                            self.sync_merge_editor_placeholder(window, cx);
                            self.merge_editor.update(cx, |editor, cx| {
                                editor.set_value(display_yaml, window, cx)
                            });
                            self.refresh_inline_merge_dirty(cx);
                        }
                    }
                    Err(error) => self.fail_profile_merge_sheet(error, window, cx),
                }
            }
            AppCommand::GetMergedProfileYaml { id }
            | AppCommand::PreviewMergeConfig { id, .. }
            | AppCommand::PreviewProfileMergeConfig { id, .. }
                if self.sheet_state.read(cx).pending_merged.as_ref() == Some(id) =>
            {
                match result {
                    Ok(result) => {
                        if let AppCommandOutput::MergedProfileYaml { yaml, .. } = &result.output {
                            self.show_merged_result(yaml.clone(), window, cx);
                        }
                    }
                    Err(error) => self.fail_merged_sheet(error, window, cx),
                }
            }
            AppCommand::GetRuntimeConfigYaml if self.sheet_state.read(cx).pending_runtime => {
                match result {
                    Ok(result) => {
                        if let AppCommandOutput::RuntimeConfigYaml(snapshot) = &result.output {
                            let profile_name = snapshot.profile_name.clone().or_else(|| {
                                snapshot
                                    .profile_id
                                    .as_ref()
                                    .map(|id| id.as_str().to_owned())
                            });
                            self.sheet_state.update(cx, |state, cx| {
                                state.pending_runtime = false;
                                state.runtime_missing = false;
                                state.runtime_meta = Some(RuntimeSheetMeta {
                                    path: snapshot.path.clone(),
                                    modified_at: snapshot.modified_at,
                                    profile_name,
                                    core_running: snapshot.core_running,
                                    secret_redacted: snapshot.secret_redacted,
                                });
                                cx.notify();
                            });
                            self.runtime_editor.update(cx, |editor, cx| {
                                editor.set_value(snapshot.yaml.clone(), window, cx)
                            });
                        }
                    }
                    Err(error) => self.fail_runtime_sheet(error, window, cx),
                }
            }
            _ => {}
        }
    }

    /// YAML 加载失败时保留 Sheet，并在编辑器内直接显示错误。
    pub fn fail_yaml_sheet(
        &mut self,
        error: &AppError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reset_inline_yaml_baseline();
        self.sheet_state.update(cx, |state, cx| {
            state.pending_yaml = None;
            cx.notify();
        });
        self.yaml_editor.update(cx, |editor, cx| {
            editor.set_value(
                i18n::fmt_load_failed(self.lang(), "sheet.yaml.load_failed", &error.message),
                window,
                cx,
            )
        });
        self.refresh_inline_yaml_dirty(cx);
    }

    fn sync_merge_editor_placeholder(&self, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = tr(self.lang(), "sheet.merge.placeholder");
        self.merge_editor.update(cx, |editor, cx| {
            editor.set_placeholder(placeholder, window, cx);
        });
    }

    fn begin_merge_load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_inline_editor_dirty_subscriptions(cx);
        self.profiles_page.merge_dirty = false;
        self.script_editor = None;
        let lang = self.lang();
        self.sheet_state.update(cx, |state, cx| {
            *state = SheetState {
                pending_merge: true,
                ..Default::default()
            };
            cx.notify();
        });
        self.sync_merge_editor_placeholder(window, cx);
        self.merge_editor.update(cx, |editor, cx| {
            editor.set_value(tr(lang, "sheet.merge.loading"), window, cx)
        });
        self.refresh_inline_merge_dirty(cx);
        self.load_profile_sheet(UiAction::GetPipelineConfig { id: None }, window, cx);
    }

    pub(super) fn reload_inline_merge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.profiles_page.target = Some(super::ProfileInspectTarget::GlobalMerge);
        self.profiles_page.subview = super::ProfileDetailSubview::Overview;
        self.begin_merge_load(window, cx);
        cx.notify();
    }

    /// 在 Profiles 右侧面板内联打开全局覆写（Merge YAML）编辑器（不弹窗）。
    pub fn open_inline_merge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(
            self.profiles_page.target,
            Some(super::ProfileInspectTarget::GlobalMerge)
        ) {
            return;
        }
        self.stash_active_editor_draft(cx);
        self.ensure_inline_editor_dirty_subscriptions(cx);
        self.profiles_page.target = Some(super::ProfileInspectTarget::GlobalMerge);
        self.profiles_page.subview = super::ProfileDetailSubview::Overview;
        if let Some(draft) = self
            .profiles_page
            .drafts
            .get(&super::ProfileDraftKey::GlobalMerge)
            .cloned()
        {
            self.script_editor = None;
            self.reset_inline_yaml_baseline();
            self.profiles_page.merge_loaded_baseline = Some((None, draft.baseline));
            self.sheet_state.update(cx, |state, cx| {
                *state = SheetState::default();
                cx.notify();
            });
            self.sync_merge_editor_placeholder(window, cx);
            self.merge_editor
                .update(cx, |editor, cx| editor.set_value(draft.content, window, cx));
            self.refresh_inline_merge_dirty(cx);
        } else {
            self.reset_inline_yaml_baseline();
            self.reset_inline_merge_baseline();
            self.begin_merge_load(window, cx);
        }
        cx.notify();
    }

    pub(super) fn preview_merge_draft(
        &mut self,
        id: ProfileId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang();
        let yaml = self.merge_editor.read(cx).value().to_string();
        let preview_while_disabled = self.state.merge_config_enabled == Some(false);
        self.sheet_state.update(cx, |state, cx| {
            state.pending_merged = Some(id.clone());
            state.merge_preview_dialog = true;
            state.merge_preview_while_disabled = preview_while_disabled;
            cx.notify();
        });
        self.state.merged_yaml = None;
        self.load_profile_sheet(UiAction::PreviewMergeConfig { id, yaml }, window, cx);
        let note_key = if preview_while_disabled {
            "sheet.merge.preview_note_disabled"
        } else {
            "sheet.merge.preview_note"
        };
        window.push_notification(Notification::info(tr(lang, note_key)), cx);
    }

    pub(super) fn confirm_save_merge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang();
        let view = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let view = view.clone();
            alert
                .confirm()
                .title(tr(lang, "sheet.merge.confirm_title"))
                .description(tr(lang, "sheet.merge.confirm_desc"))
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(tr(lang, "common.save"))
                        .cancel_text(tr(lang, "common.cancel"))
                        .show_cancel(true),
                )
                .on_ok(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        let yaml = this.merge_editor.read(cx).value().to_string();
                        let expected_revision = this
                            .profiles_page
                            .pipeline_editor_revisions
                            .get(&None)
                            .cloned()
                            .or_else(|| this.state.pipeline_revision_for(None).map(str::to_owned));
                        this.dispatch(
                            UiAction::SavePipelineConfig {
                                id: None,
                                yaml,
                                enabled: None,
                                expected_revision,
                            },
                            cx,
                        );
                    });
                    true
                })
        });
    }

    /// 点击后立即打开 Merge 配置 Sheet；匹配的响应到达后填入编辑器。
    #[cfg(test)]
    pub fn open_merge_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lang = self.lang();
        self.begin_merge_load(window, cx);
        let view = cx.entity();
        let sheet_state = self.sheet_state.clone();
        let editor = self.merge_editor.clone();
        let mono = cx.theme().mono_font_family.clone();
        let selected_profile = self.state.selected_profile.clone();
        window.open_sheet(cx, move |sheet, _, cx| {
            let view = view.clone();
            let sheet_state = sheet_state.clone();
            let editor = editor.clone();
            let mono = mono.clone();
            let loading = sheet_state.read(cx).pending_merge;
            sheet
                .title(tr(lang, "sheet.merge.title"))
                .size(rems(32.))
                .on_close(move |_, _, cx| {
                    sheet_state.update(cx, |state, cx| {
                        *state = SheetState::default();
                        cx.notify();
                    })
                })
                .child(
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .gap_2()
                        .child(
                            v_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .type_style(style::NOTE)
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tr(lang, "sheet.merge.desc")),
                                )
                                .child(
                                    div()
                                        .type_style(style::LABEL)
                                        .font_family(mono.clone())
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tr(lang, "sheet.merge.example_hint")),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .font_family(mono)
                                .type_style(style::LABEL)
                                .child(Editor::new(&editor).h_full()),
                        ),
                )
                .footer(
                    h_flex()
                        .gap_2()
                        .justify_end()
                        .child(
                            Button::new("preview-merge")
                                .debug_selector(|| "preview-merge".into())
                                .label(tr(lang, "sheet.merge.preview"))
                                .outline()
                                .disabled(loading || selected_profile.is_none())
                                .when(!(loading || selected_profile.is_none()), |b| {
                                    b.cursor_pointer()
                                })
                                .on_click({
                                    let view = view.clone();
                                    let selected = selected_profile.clone();
                                    move |_, window, cx| {
                                        if let Some(id) = selected.clone() {
                                            view.update(cx, |view, cx| {
                                                view.preview_merge_draft(id, window, cx);
                                            });
                                        }
                                    }
                                }),
                        )
                        .child(
                            Button::new("save-merge")
                                .label(tr(lang, "sheet.merge.save"))
                                .primary()
                                .disabled(loading)
                                .when(!loading, |b| b.cursor_pointer())
                                .on_click(move |_, window, cx| {
                                    view.update(cx, |this, cx| {
                                        this.confirm_save_merge(window, cx);
                                    });
                                }),
                        ),
                )
        });
    }

    /// Merge 配置加载失败时保留 Sheet，并在编辑器内直接显示错误。
    pub fn fail_merge_sheet(
        &mut self,
        error: &AppError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reset_inline_merge_baseline();
        self.sheet_state.update(cx, |state, cx| {
            state.pending_merge = false;
            cx.notify();
        });
        self.merge_editor.update(cx, |editor, cx| {
            editor.set_value(
                i18n::fmt_load_failed(self.lang(), "sheet.merge.load_failed", &error.message),
                window,
                cx,
            )
        });
        self.refresh_inline_merge_dirty(cx);
    }

    fn begin_profile_merge_load(
        &mut self,
        id: ProfileId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_inline_editor_dirty_subscriptions(cx);
        self.profiles_page.merge_dirty = false;
        self.script_editor = None;
        let lang = self.lang();
        self.sheet_state.update(cx, |state, cx| {
            *state = SheetState {
                pending_profile_merge: Some(id.clone()),
                ..Default::default()
            };
            cx.notify();
        });
        self.sync_merge_editor_placeholder(window, cx);
        self.merge_editor.update(cx, |editor, cx| {
            editor.set_value(tr(lang, "sheet.profile_merge.loading"), window, cx)
        });
        self.refresh_inline_merge_dirty(cx);
        self.load_profile_sheet(UiAction::GetPipelineConfig { id: Some(id) }, window, cx);
    }

    pub(super) fn reload_inline_profile_merge(
        &mut self,
        id: ProfileId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.profiles_page.target = Some(super::ProfileInspectTarget::Profile(id.clone()));
        self.profiles_page.subview = super::ProfileDetailSubview::Merge;
        self.begin_profile_merge_load(id, window, cx);
        cx.notify();
    }

    /// 在 Profiles 右侧面板内联打开单配置覆写（Profile Merge YAML）编辑器（不弹窗）。
    pub fn open_inline_profile_merge(
        &mut self,
        id: ProfileId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let already_open = matches!(
            (&self.profiles_page.target, self.profiles_page.subview),
            (Some(super::ProfileInspectTarget::Profile(current)), super::ProfileDetailSubview::Merge)
                if current == &id
        );
        if already_open {
            return;
        }
        self.stash_active_editor_draft(cx);
        self.ensure_inline_editor_dirty_subscriptions(cx);
        self.profiles_page.target = Some(super::ProfileInspectTarget::Profile(id.clone()));
        self.profiles_page.subview = super::ProfileDetailSubview::Merge;
        if let Some(draft) = self
            .profiles_page
            .drafts
            .get(&super::ProfileDraftKey::ProfileMerge(id.clone()))
            .cloned()
        {
            self.script_editor = None;
            self.reset_inline_yaml_baseline();
            self.profiles_page.merge_loaded_baseline = Some((Some(id), draft.baseline));
            self.sheet_state.update(cx, |state, cx| {
                *state = SheetState::default();
                cx.notify();
            });
            self.sync_merge_editor_placeholder(window, cx);
            self.merge_editor
                .update(cx, |editor, cx| editor.set_value(draft.content, window, cx));
            self.refresh_inline_merge_dirty(cx);
        } else {
            self.reset_inline_yaml_baseline();
            self.reset_inline_merge_baseline();
            self.begin_profile_merge_load(id, window, cx);
        }
        cx.notify();
    }

    pub(super) fn preview_profile_merge_draft(
        &mut self,
        id: ProfileId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang();
        let yaml = self.merge_editor.read(cx).value().to_string();
        let preview_while_disabled = self.state.profile_merge_enabled(&id) == Some(false);
        self.sheet_state.update(cx, |state, cx| {
            state.pending_merged = Some(id.clone());
            state.merge_preview_dialog = true;
            state.merge_preview_while_disabled = preview_while_disabled;
            cx.notify();
        });
        self.state.merged_yaml = None;
        self.load_profile_sheet(UiAction::PreviewProfileMergeConfig { id, yaml }, window, cx);
        let note_key = if preview_while_disabled {
            "sheet.merge.preview_note_disabled"
        } else {
            "sheet.merge.preview_note"
        };
        window.push_notification(Notification::info(tr(lang, note_key)), cx);
    }

    pub(crate) fn has_profile_merge_external_conflict(&self, id: &ProfileId) -> bool {
        if self.state.profile_merge_externally_changed.contains(id) {
            return true;
        }
        let baseline = self
            .profiles_page
            .merge_loaded_baseline
            .as_ref()
            .and_then(|(scope, base)| (scope.as_ref() == Some(id)).then_some(base));
        if let (Some(baseline), Some(latest)) =
            (baseline, self.state.authoritative_profile_merge.get(id))
        {
            return *baseline != merge_editor_display_yaml(self.lang(), latest);
        }
        false
    }

    pub(crate) fn dispatch_save_profile_merge(
        &mut self,
        id: ProfileId,
        yaml: String,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        let revision = self.profiles_page.merge_revision;
        let expected_revision = self
            .profiles_page
            .pipeline_editor_revisions
            .get(&Some(id.clone()))
            .cloned()
            .or_else(|| {
                self.state
                    .pipeline_revision_for(Some(&id))
                    .map(str::to_owned)
            });
        let req_id = self.dispatch_sheet_request(
            UiAction::SavePipelineConfig {
                id: Some(id),
                yaml,
                enabled: None,
                expected_revision,
            },
            cx,
        );
        if let Some(rid) = req_id {
            self.profiles_page
                .profile_merge_save_revisions
                .insert(rid, revision);
        }
        req_id
    }

    pub(super) fn confirm_save_profile_merge(
        &mut self,
        id: ProfileId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang();
        let view = cx.entity();
        let has_conflict = self.has_profile_merge_external_conflict(&id);
        let (title_key, desc_key) = if has_conflict {
            (
                "sheet.profile_merge.conflict_title",
                "sheet.profile_merge.conflict_desc",
            )
        } else {
            (
                "sheet.profile_merge.confirm_title",
                "sheet.profile_merge.confirm_desc",
            )
        };
        window.open_alert_dialog(cx, move |alert, _, _| {
            let view = view.clone();
            let id = id.clone();
            alert
                .confirm()
                .title(tr(lang, title_key))
                .description(tr(lang, desc_key))
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(tr(lang, "common.save"))
                        .cancel_text(tr(lang, "common.cancel"))
                        .show_cancel(true),
                )
                .on_ok(move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        if has_conflict
                            && let Some(latest_rev) = this
                                .state
                                .pipeline_revision_for(Some(&id))
                                .map(str::to_owned)
                        {
                            this.profiles_page
                                .pipeline_editor_revisions
                                .insert(Some(id.clone()), latest_rev);
                        }
                        let yaml = this.merge_editor.read(cx).value().to_string();
                        this.dispatch_save_profile_merge(id.clone(), yaml, cx);
                    });
                    true
                })
        });
    }

    pub fn fail_profile_merge_sheet(
        &mut self,
        error: &AppError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reset_inline_merge_baseline();
        self.sheet_state.update(cx, |state, cx| {
            state.pending_profile_merge = None;
            cx.notify();
        });
        self.merge_editor.update(cx, |editor, cx| {
            editor.set_value(
                i18n::fmt_load_failed(
                    self.lang(),
                    "sheet.profile_merge.load_failed",
                    &error.message,
                ),
                window,
                cx,
            )
        });
        self.refresh_inline_merge_dirty(cx);
    }

    fn begin_merged_load(&mut self, id: ProfileId, window: &mut Window, cx: &mut Context<Self>) {
        self.script_editor = None;
        let lang = self.lang();
        self.sheet_state.update(cx, |state, cx| {
            *state = SheetState {
                pending_merged: Some(id.clone()),
                ..Default::default()
            };
            cx.notify();
        });
        self.merged_editor.update(cx, |editor, cx| {
            editor.set_value(tr(lang, "sheet.merged.loading"), window, cx)
        });
        self.load_profile_sheet(UiAction::LoadMergedYaml(id), window, cx);
    }

    /// 在 Profiles 右侧面板内联打开单配置的合并后只读预览（不弹窗）。
    pub fn open_inline_merged(
        &mut self,
        id: ProfileId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let already_open = matches!(
            (&self.profiles_page.target, self.profiles_page.subview),
            (Some(super::ProfileInspectTarget::Profile(current)), super::ProfileDetailSubview::Merged)
                if current == &id
        );
        if already_open {
            return;
        }
        self.stash_active_editor_draft(cx);
        self.reset_inline_yaml_baseline();
        self.reset_inline_merge_baseline();
        self.profiles_page.target = Some(super::ProfileInspectTarget::Profile(id.clone()));
        self.profiles_page.subview = super::ProfileDetailSubview::Merged;
        self.begin_merged_load(id, window, cx);
        cx.notify();
    }

    /// 点击后立即打开合并结果 Sheet（只读）；加载完成后由响应轮询填入内容。
    #[cfg(test)]
    pub fn open_merged_sheet(
        &mut self,
        id: ProfileId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang();
        self.begin_merged_load(id.clone(), window, cx);
        let sheet_state = self.sheet_state.clone();
        let editor = self.merged_editor.clone();
        let mono = cx.theme().mono_font_family.clone();
        window.open_sheet(cx, move |sheet, _, cx| {
            let editor = editor.clone();
            let mono = mono.clone();
            let sheet_state = sheet_state.clone();
            let loading = sheet_state.read(cx).pending_merged.is_some();
            sheet
                .title(i18n::fmt_titled(lang, "sheet.merged.title", id.as_str()))
                .size(rems(32.))
                .on_close(move |_, _, cx| {
                    sheet_state.update(cx, |state, cx| {
                        *state = SheetState::default();
                        cx.notify();
                    })
                })
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .font_family(mono)
                        .type_style(style::LABEL)
                        .child(Editor::new(&editor).readonly(true).h_full()),
                )
                .footer(
                    h_flex().gap_2().justify_end().child(
                        Button::new("copy-merged")
                            .label(tr(lang, "common.copy"))
                            .ghost()
                            .disabled(loading)
                            .when(!loading, |b| b.cursor_pointer())
                            .on_click({
                                let editor = editor.clone();
                                move |_, window, cx| {
                                    copy_editor_value(lang, &editor, window, cx);
                                }
                            }),
                    ),
                )
        });
    }

    fn show_merged_result(&mut self, yaml: String, window: &mut Window, cx: &mut Context<Self>) {
        self.sheet_state.update(cx, |state, cx| {
            state.pending_merged = None;
            cx.notify();
        });
        self.merged_editor
            .update(cx, |editor, cx| editor.set_value(yaml.clone(), window, cx));
        if self.sheet_state.read(cx).merge_preview_dialog {
            let preview_while_disabled = self.sheet_state.read(cx).merge_preview_while_disabled;
            self.sheet_state.update(cx, |state, cx| {
                state.merge_preview_dialog = false;
                state.merge_preview_while_disabled = false;
                cx.notify();
            });
            let editor = self.merged_editor.clone();
            let lang = self.lang();
            window.open_dialog(cx, move |dialog, window, cx| {
                let muted = cx.theme().muted_foreground;
                dialog
                    .title(tr(lang, "sheet.merge.preview"))
                    .width(rems(36.).to_pixels(window.rem_size()))
                    .child(
                        v_flex()
                            .gap_2()
                            .when(preview_while_disabled, |el| {
                                el.child(
                                    div()
                                        .debug_selector(|| "merge-preview-disabled-note".into())
                                        .type_style(style::NOTE)
                                        .text_color(muted)
                                        .child(tr(lang, "sheet.merge.preview_note_disabled")),
                                )
                            })
                            .child(
                                div()
                                    .h(px(340.))
                                    .child(Editor::new(&editor).readonly(true).h_full()),
                            ),
                    )
            });
        }
    }

    /// 合并结果生成失败时保留 Sheet，并在编辑器内直接显示错误。
    pub fn fail_merged_sheet(
        &mut self,
        error: &AppError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sheet_state.update(cx, |state, cx| {
            state.pending_merged = None;
            state.merge_preview_dialog = false;
            state.merge_preview_while_disabled = false;
            cx.notify();
        });
        self.merged_editor.update(cx, |editor, cx| {
            editor.set_value(
                i18n::fmt_load_failed(self.lang(), "sheet.merged.load_failed", &error.message),
                window,
                cx,
            )
        });
    }

    fn begin_runtime_load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.script_editor = None;
        let lang = self.lang();
        self.sheet_state.update(cx, |state, cx| {
            *state = SheetState {
                pending_runtime: true,
                ..Default::default()
            };
            cx.notify();
        });
        self.runtime_editor.update(cx, |editor, cx| {
            editor.set_value(tr(lang, "sheet.runtime.loading"), window, cx)
        });
        self.load_profile_sheet(UiAction::LoadRuntimeConfigYaml, window, cx);
    }

    /// 在 Profiles 右侧面板内联打开当前 Mihomo 只读运行配置查看器（不弹窗）。
    pub fn open_inline_runtime(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(
            self.profiles_page.target,
            Some(super::ProfileInspectTarget::RuntimeConfig)
        ) {
            return;
        }
        self.stash_active_editor_draft(cx);
        self.reset_inline_yaml_baseline();
        self.reset_inline_merge_baseline();
        self.profiles_page.target = Some(super::ProfileInspectTarget::RuntimeConfig);
        self.profiles_page.subview = super::ProfileDetailSubview::Overview;
        self.begin_runtime_load(window, cx);
        cx.notify();
    }

    fn refresh_runtime_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sheet_state.update(cx, |state, cx| {
            state.pending_runtime = true;
            cx.notify();
        });
        self.load_profile_sheet(UiAction::LoadRuntimeConfigYaml, window, cx);
    }

    pub fn fail_runtime_sheet(
        &mut self,
        error: &AppError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let not_found = error.code == ErrorCode::NotFound;
        self.sheet_state.update(cx, |state, cx| {
            state.pending_runtime = false;
            state.runtime_meta = None;
            state.runtime_missing = not_found;
            cx.notify();
        });
        if !not_found {
            self.runtime_editor.update(cx, |editor, cx| {
                editor.set_value(
                    i18n::fmt_load_failed(self.lang(), "sheet.runtime.load_failed", &error.message),
                    window,
                    cx,
                )
            });
        }
    }
}

pub(super) fn render_inline_yaml(
    view: &MainView,
    id: &ProfileId,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let loading = view.sheet_state.read(cx).pending_yaml.as_ref() == Some(id);
    let dirty = view.is_inline_yaml_dirty(id, cx);
    let editor = view.yaml_editor.clone();
    let save_id = id.clone();
    let discard_id = id.clone();
    let copy_editor = editor.clone();

    let overwrite_hint = view
        .state
        .profiles
        .iter()
        .find(|profile| &profile.id == id)
        .and_then(|profile| match profile.source {
            crate::domain::ProfileSource::Composed => Some("profiles.yaml.regenerate_hint"),
            crate::domain::ProfileSource::Remote { .. } => Some("profiles.yaml.refresh_hint"),
            crate::domain::ProfileSource::Local => None,
        });
    v_flex()
        .debug_selector(|| "profiles-inline-yaml".into())
        .flex_1()
        .min_h_0()
        .w_full()
        .child(
            h_flex()
                .w_full()
                .flex_shrink_0()
                .px(px(appearance::metrics::PAGE_INSET))
                .py_n(space::_10)
                .gap_3()
                .items_center()
                .justify_between()
                .flex_wrap()
                .bg_card(cx)
                .border_b_1()
                .border_color(hairline)
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap_n(space::_8)
                        .child(inline_back_button(lang, cx))
                        .child(div().w(px(1.)).h(px(16.)).bg(hairline))
                        .child(crate::cell_bridge::fade_text(
                            tr(lang, "profiles.action.yaml_title"),
                            style::BASE,
                            false,
                            ink(c::FOREGROUND, cx),
                            cx,
                        )),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_n(space::_8)
                        .items_center()
                        .when(dirty, |row| {
                            row.child(
                                div()
                                    .flex_none()
                                    .debug_selector(|| "profiles-discard-draft".into())
                                    .child(
                                        CellButton::new("profiles-discard-draft")
                                            .variant(CellButtonVariant::Ghost)
                                            .label(tr(lang, "profiles.discard_draft"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.discard_inline_draft(
                                                    super::ProfileDraftKey::Yaml(discard_id.clone()),
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                        })
                        .child(
                            CellButton::new("copy-yaml")
                                .variant(CellButtonVariant::Ghost)
                                .leading(CellIcon::Copy)
                                .label(tr(lang, "common.copy"))
                                .disabled(loading)
                                .on_click(move |_, window, cx| {
                                    copy_editor_value(lang, &copy_editor, window, cx);
                                }),
                        )
                        .child(
                            div()
                                .flex_none()
                                .debug_selector(|| "save-yaml".into())
                                .child(
                                    CellButton::new("save-yaml")
                                        .variant(CellButtonVariant::Primary)
                                        .label(tr(lang, "sheet.yaml.save"))
                                        .disabled(loading)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.confirm_save_yaml(save_id.clone(), window, cx);
                                        })),
                                ),
                        ),
                ),
        )
        .when_some(overwrite_hint, |el, key| {
            el.child(
                div()
                    .px_n(space::_20)
                    .py_n(space::_4)
                    .type_style(style::LABEL)
                    .muted_fg(cx)
                    .child(tr(lang, key)),
            )
        })
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .mono()
                .type_style(style::LABEL)
                .child(
                    Editor::new(&editor)
                        .bordered(false)
                        .readonly(loading)
                        .rounded_none()
                        .h_full(),
                ),
        )
        .into_any_element()
}

pub(super) fn render_inline_merged(
    view: &MainView,
    id: &ProfileId,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let loading = view.sheet_state.read(cx).pending_merged.as_ref() == Some(id);
    let editor = view.merged_editor.clone();
    let copy_editor = editor.clone();

    v_flex()
        .debug_selector(|| "profiles-inline-merged".into())
        .flex_1()
        .min_h_0()
        .w_full()
        .child(
            h_flex()
                .w_full()
                .flex_shrink_0()
                .px(px(appearance::metrics::PAGE_INSET))
                .py_n(space::_10)
                .gap_3()
                .items_center()
                .justify_between()
                .flex_wrap()
                .bg_card(cx)
                .border_b_1()
                .border_color(hairline)
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap_n(space::_8)
                        .child(inline_back_button(lang, cx))
                        .child(div().w(px(1.)).h(px(16.)).bg(hairline))
                        .child(crate::cell_bridge::fade_text(
                            tr(lang, "profiles.action.merged_title"),
                            style::BASE,
                            false,
                            ink(c::FOREGROUND, cx),
                            cx,
                        ))
                        .child(
                            CellBadge::new(tr(lang, "profiles.readonly"))
                                .variant(CellBadgeVariant::Outline),
                        ),
                )
                .child(
                    CellButton::new("copy-merged")
                        .variant(CellButtonVariant::Ghost)
                        .leading(CellIcon::Copy)
                        .label(tr(lang, "common.copy"))
                        .disabled(loading)
                        .on_click(move |_, window, cx| {
                            copy_editor_value(lang, &copy_editor, window, cx);
                        }),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .mono()
                .type_style(style::LABEL)
                .child(
                    Editor::new(&editor)
                        .bordered(false)
                        .readonly(true)
                        .rounded_none()
                        .h_full(),
                ),
        )
        .into_any_element()
}

pub(super) fn render_inline_merge(
    view: &MainView,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    super::pipeline_editor::render_inline_pipeline(view, None, hairline, cx)
}

pub(super) fn render_inline_profile_merge(
    view: &MainView,
    id: &ProfileId,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    super::pipeline_editor::render_inline_pipeline(view, Some(id.clone()), hairline, cx)
}

pub(super) fn render_inline_runtime(
    view: &MainView,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let (loading, missing, meta) = {
        let state = view.sheet_state.read(cx);
        (
            state.pending_runtime,
            state.runtime_missing,
            state.runtime_meta.clone(),
        )
    };
    let has_file = meta.is_some() && !missing;
    let editor = view.runtime_editor.clone();
    let copy_editor = editor.clone();
    let mono = cx.theme().mono_font_family.clone();

    v_flex()
        .debug_selector(|| "profiles-inline-runtime".into())
        .flex_1()
        .min_h_0()
        .w_full()
        .child(
            h_flex()
                .w_full()
                .flex_shrink_0()
                .px(px(appearance::metrics::PAGE_INSET))
                .py_n(space::_10)
                .gap_3()
                .items_center()
                .justify_between()
                .flex_wrap()
                .bg_card(cx)
                .border_b_1()
                .border_color(hairline)
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap_n(space::_8)
                        .child(crate::cell_bridge::fade_text(
                            tr(lang, "sheet.runtime.title"),
                            style::BASE,
                            false,
                            ink(c::FOREGROUND, cx),
                            cx,
                        ))
                        .child(
                            CellBadge::new(tr(lang, "profiles.readonly"))
                                .variant(CellBadgeVariant::Outline),
                        )
                        .when_some(meta.as_ref(), |row, meta| {
                            let status_variant = if meta.core_running {
                                CellBadgeVariant::Success
                            } else {
                                CellBadgeVariant::Secondary
                            };
                            let status_label = tr(
                                lang,
                                if meta.core_running {
                                    "sheet.runtime.running"
                                } else {
                                    "sheet.runtime.stopped"
                                },
                            );
                            row.child(
                                CellBadge::new(status_label)
                                    .variant(status_variant)
                                    .dot(true),
                            )
                        }),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_n(space::_8)
                        .items_center()
                        .child(
                            CellButton::new("reveal-runtime-config")
                                .variant(CellButtonVariant::Ghost)
                                .leading(CellIcon::Folder)
                                .label(tr(lang, "sheet.runtime.reveal"))
                                .disabled(loading || !has_file)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.dispatch(UiAction::RevealRuntimeConfig, cx);
                                })),
                        )
                        .child(
                            CellButton::new("refresh-runtime-config")
                                .variant(CellButtonVariant::Ghost)
                                .leading(CellIcon::RotateCw)
                                .label(tr(lang, "common.refresh"))
                                .disabled(loading)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.refresh_runtime_sheet(window, cx);
                                })),
                        )
                        .child(
                            CellButton::new("copy-runtime-config")
                                .variant(CellButtonVariant::Primary)
                                .leading(CellIcon::Copy)
                                .label(tr(lang, "common.copy"))
                                .disabled(loading || !has_file)
                                .on_click(move |_, window, cx| {
                                    copy_editor_value(lang, &copy_editor, window, cx);
                                }),
                        ),
                ),
        )
        .when_some(meta, |col, meta| {
            let profile_text = meta
                .profile_name
                .as_deref()
                .unwrap_or_else(|| tr(lang, "sheet.runtime.no_profile"));
            let updated_text = meta
                .modified_at
                .map(|ts| format::updated_at(lang, ts))
                .unwrap_or_else(|| tr(lang, "profiles.never_updated").to_owned());
            let path_tip = meta.path.clone();
            col.child(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    .px_n(space::_20)
                    .py_n(space::_12)
                    .gap_n(space::_6)
                    .bg_card(cx)
                    .border_b_1()
                    .border_color(ink(c::HAIRLINE_SUBTLE, cx))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_n(space::_12)
                            .items_center()
                            .flex_wrap()
                            .child(crate::cell_bridge::fade_text(
                                format!(
                                    "{}: {profile_text}",
                                    tr(lang, "sheet.runtime.active_profile")
                                ),
                                style::LABEL,
                                false,
                                ink(c::FOREGROUND, cx),
                                cx,
                            ))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .type_style(style::LABEL.tabular())
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!(
                                        "{}: {updated_text}",
                                        tr(lang, "sheet.runtime.generated_at")
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .id("runtime-meta-path")
                            .w_full()
                            .min_w_0()
                            .tooltip(move |window, cx| {
                                Tooltip::new(path_tip.clone()).build(window, cx)
                            })
                            .child(crate::cell_bridge::fade_text_tail(
                                meta.path,
                                style::LABEL,
                                true,
                                ink(c::MUTED_FOREGROUND, cx),
                                cx,
                            )),
                    )
                    .when(meta.secret_redacted, |box_el| {
                        box_el.child(
                            div()
                                .type_style(style::NOTE)
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(lang, "sheet.runtime.redacted_note")),
                        )
                    }),
            )
        })
        .when(missing && !loading, |col| {
            col.child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .items_center()
                    .justify_center()
                    .px(px(appearance::metrics::PAGE_INSET))
                    .py_n(space::_16)
                    .child(
                        div()
                            .max_w(px(420.))
                            .type_style(style::BODY)
                            .text_center()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr(lang, "sheet.runtime.not_generated")),
                    ),
            )
        })
        .when(!missing || loading, |col| {
            col.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .font_family(mono)
                    .type_style(style::LABEL)
                    .child(
                        Editor::new(&editor)
                            .bordered(false)
                            .readonly(true)
                            .rounded_none()
                            .h_full(),
                    ),
            )
        })
        .into_any_element()
}
