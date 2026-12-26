use crate::{
    appearance,
    domain::{AppCommand, AppCommandOutput, AppError, ErrorCode, ProfileId},
    format,
    i18n::{self, Lang, tr},
    pages::components::{status_pill, tag_pill},
    ui::{UiAction, UiResponse, UiResponseEnvelope},
    view::{MainView, RuntimeSheetMeta, SheetState},
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Side, Sizable as _, StyledExt as _,
    WindowExt as _,
    button::{Button, ButtonVariants as _},
    dialog::DialogButtonProps,
    h_flex,
    input::{Editor, EditorState},
    notification::Notification,
    switch::Switch,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

fn copy_editor_value(lang: Lang, editor: &Entity<EditorState>, window: &mut Window, cx: &mut App) {
    let yaml = editor.read(cx).value().to_string();
    cx.write_to_clipboard(ClipboardItem::new_string(yaml));
    window.push_notification(Notification::success(tr(lang, "common.copied")), cx);
}

pub(crate) fn is_empty_merge_yaml(yaml: &str) -> bool {
    let trimmed = yaml.trim();
    if trimmed.is_empty() || trimmed == "rules: []" || trimmed == "{}" {
        return true;
    }
    !trimmed
        .lines()
        .any(|line| line.trim_start().starts_with('#'))
        && crate::config::parse_merge_yaml(yaml)
            .ok()
            .is_some_and(|config| config.rules.is_empty())
}

pub(crate) fn merge_editor_display_yaml(lang: Lang, yaml: &str) -> String {
    if is_empty_merge_yaml(yaml) {
        tr(lang, "sheet.merge.default_template").to_owned()
    } else {
        yaml.to_owned()
    }
}

pub(super) fn inline_back_button(lang: Lang, cx: &mut Context<MainView>) -> Button {
    Button::new("profiles-back-overview")
        .debug_selector(|| "profiles-back-overview".into())
        .icon(IconName::ArrowLeft)
        .accessibility_label(tr(lang, "common.back"))
        .tooltip(tr(lang, "common.back"))
        .small()
        .w(px(appearance::metrics::COMPACT_CONTROL))
        .h(px(appearance::metrics::COMPACT_CONTROL))
        .ghost()
        .cursor_pointer()
        .on_click(cx.listener(|this, _, _, cx| {
            this.return_to_profile_overview(cx);
        }))
}

fn merge_help_tip(lang: Lang, desc_key: &'static str, cx: &App) -> impl IntoElement {
    div()
        .id("merge-help-tip")
        .debug_selector(|| "merge-help-tip".into())
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .size(px(18.))
        .rounded_full()
        .border_1()
        .border_color(cx.theme().border)
        .text_size(px(11.))
        .font_medium()
        .text_color(cx.theme().muted_foreground)
        .hover(|style| {
            style
                .text_color(cx.theme().foreground)
                .border_color(cx.theme().muted_foreground)
        })
        .tooltip(move |window, cx| {
            Tooltip::element(move |_, _| {
                div()
                    .debug_selector(|| "merge-help-tooltip".into())
                    .w(px(300.))
                    .max_w(px(300.))
                    .whitespace_normal()
                    .text_xs()
                    .line_height(px(18.))
                    .py_0p5()
                    .child(tr(lang, desc_key))
            })
            .build(window, cx)
        })
        .child("?")
}

impl MainView {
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
                .on_close({
                    let sheet_state = sheet_state.clone();
                    move |_, _, cx| {
                        sheet_state.update(cx, |state, cx| {
                            *state = SheetState::default();
                            cx.notify();
                        })
                    }
                })
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .font_family(mono)
                        .text_xs()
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

    /// 只消费当前编辑器请求的结果；无关响应和上次缓存都不能结束加载。
    pub(crate) fn profile_sheet_response(
        &mut self,
        envelope: &UiResponseEnvelope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let UiResponse::Profile {
            request,
            result: Ok(_),
        } = &envelope.response
        {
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
                AppCommand::UpdateMergeConfig { yaml } => {
                    self.profiles_page
                        .drafts
                        .remove(&super::ProfileDraftKey::GlobalMerge);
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
                AppCommand::UpdateProfileMergeConfig { id, yaml } => {
                    let saved_revision = envelope.request_id.and_then(|rid| {
                        self.profiles_page.profile_merge_save_revisions.remove(&rid)
                    });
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
                }
                AppCommand::UndoLastPinnedRule => {
                    if let Some(id) = self.state.last_pinned_profile.clone()
                        && self.daemon_supports_profile_merge()
                    {
                        self.dispatch(UiAction::LoadProfileMergeConfig(id), cx);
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
            AppCommand::GetMergeConfig if self.sheet_state.read(cx).pending_merge => match result {
                Ok(result) => {
                    if let AppCommandOutput::MergeConfigYaml { yaml, .. } = &result.output {
                        self.ensure_inline_editor_dirty_subscriptions(cx);
                        self.sheet_state.update(cx, |state, cx| {
                            state.pending_merge = false;
                            cx.notify();
                        });
                        let display_yaml = merge_editor_display_yaml(self.lang(), yaml);
                        self.profiles_page.merge_loaded_baseline =
                            Some((None, display_yaml.clone()));
                        self.sync_merge_editor_placeholder(window, cx);
                        self.merge_editor
                            .update(cx, |editor, cx| editor.set_value(display_yaml, window, cx));
                        self.refresh_inline_merge_dirty(cx);
                    }
                }
                Err(error) => self.fail_merge_sheet(error, window, cx),
            },
            AppCommand::GetProfileMergeConfig { id }
                if self.sheet_state.read(cx).pending_profile_merge.as_ref() == Some(id) =>
            {
                match result {
                    Ok(result) => {
                        if let AppCommandOutput::ProfileMergeConfigYaml { yaml, .. } =
                            &result.output
                        {
                            self.ensure_inline_editor_dirty_subscriptions(cx);
                            self.sheet_state.update(cx, |state, cx| {
                                state.pending_profile_merge = None;
                                cx.notify();
                            });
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
        self.load_profile_sheet(UiAction::LoadMergeConfig, window, cx);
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
        let preview_while_disabled =
            self.daemon_supports_merge_toggle() && self.state.merge_config_enabled == Some(false);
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
                        this.dispatch(UiAction::SaveMergeConfig { yaml }, cx);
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
                .on_close({
                    let sheet_state = sheet_state.clone();
                    move |_, _, cx| {
                        sheet_state.update(cx, |state, cx| {
                            *state = SheetState::default();
                            cx.notify();
                        })
                    }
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
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tr(lang, "sheet.merge.desc")),
                                )
                                .child(
                                    div()
                                        .text_xs()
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
                                .text_xs()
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
                                .on_click({
                                    let view = view.clone();
                                    move |_, window, cx| {
                                        view.update(cx, |this, cx| {
                                            this.confirm_save_merge(window, cx);
                                        });
                                    }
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
        self.load_profile_sheet(UiAction::LoadProfileMergeConfig(id), window, cx);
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
        let preview_while_disabled = self.daemon_supports_merge_toggle()
            && self.state.profile_merge_enabled(&id) == Some(false);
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
        let req_id = self.dispatch_sheet_request(UiAction::SaveProfileMergeConfig { id, yaml }, cx);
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
                .on_close({
                    let sheet_state = sheet_state.clone();
                    move |_, _, cx| {
                        sheet_state.update(cx, |state, cx| {
                            *state = SheetState::default();
                            cx.notify();
                        })
                    }
                })
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .font_family(mono)
                        .text_xs()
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
                                        .text_xs()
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
                .py(px(10.))
                .gap_3()
                .items_center()
                .justify_between()
                .flex_wrap()
                .bg(cx.theme().group_box)
                .border_b_1()
                .border_color(hairline)
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .child(inline_back_button(lang, cx))
                        .child(div().w(px(1.)).h(px(16.)).bg(hairline))
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .truncate()
                                .child(tr(lang, "profiles.action.yaml_title")),
                        ),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_2()
                        .items_center()
                        .when(dirty, |row| {
                            row.child(
                                Button::new("profiles-discard-draft")
                                    .debug_selector(|| "profiles-discard-draft".into())
                                    .label(tr(lang, "profiles.discard_draft"))
                                    .small()
                                    .h(px(appearance::metrics::COMPACT_CONTROL))
                                    .ghost()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.discard_inline_draft(
                                            super::ProfileDraftKey::Yaml(discard_id.clone()),
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                        })
                        .child(
                            Button::new("copy-yaml")
                                .label(tr(lang, "common.copy"))
                                .small()
                                .h(px(appearance::metrics::COMPACT_CONTROL))
                                .ghost()
                                .disabled(loading)
                                .when(!loading, |b| b.cursor_pointer())
                                .on_click(move |_, window, cx| {
                                    copy_editor_value(lang, &copy_editor, window, cx);
                                }),
                        )
                        .child(
                            Button::new("save-yaml")
                                .debug_selector(|| "save-yaml".into())
                                .label(tr(lang, "sheet.yaml.save"))
                                .small()
                                .h(px(appearance::metrics::COMPACT_CONTROL))
                                .primary()
                                .disabled(loading)
                                .when(!loading, |b| b.cursor_pointer())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.confirm_save_yaml(save_id.clone(), window, cx);
                                })),
                        ),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .font_family(cx.theme().mono_font_family.clone())
                .text_xs()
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
                .py(px(10.))
                .gap_3()
                .items_center()
                .justify_between()
                .flex_wrap()
                .bg(cx.theme().group_box)
                .border_b_1()
                .border_color(hairline)
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .child(inline_back_button(lang, cx))
                        .child(div().w(px(1.)).h(px(16.)).bg(hairline))
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .truncate()
                                .child(tr(lang, "profiles.action.merged_title")),
                        )
                        .child(tag_pill(tr(lang, "profiles.readonly"), false, cx)),
                )
                .child(
                    Button::new("copy-merged")
                        .label(tr(lang, "common.copy"))
                        .small()
                        .h(px(appearance::metrics::COMPACT_CONTROL))
                        .ghost()
                        .disabled(loading)
                        .when(!loading, |b| b.cursor_pointer())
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
                .font_family(cx.theme().mono_font_family.clone())
                .text_xs()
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
    let lang = view.lang();
    let loading = view.sheet_state.read(cx).pending_merge;
    let write_pending = view.is_pending(&["profile_write"]);
    let dirty = view.is_inline_merge_dirty(cx);
    let editor = view.merge_editor.clone();
    let selected_profile = view.state.selected_profile.clone();
    let merge_enabled = super::global_merge_enabled(view).unwrap_or(false);
    let control_h = px(appearance::metrics::COMPACT_CONTROL);

    v_flex()
        .debug_selector(|| "profiles-inline-merge".into())
        .flex_1()
        .min_h_0()
        .w_full()
        .child(
            h_flex()
                .debug_selector(|| "profiles-merge-toolbar".into())
                .w_full()
                .flex_shrink_0()
                .px(px(appearance::metrics::PAGE_INSET))
                .py(px(10.))
                .gap_2()
                .items_center()
                .justify_between()
                .flex_wrap()
                .bg(cx.theme().group_box)
                .border_b_1()
                .border_color(hairline)
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .truncate()
                                .child(tr(lang, "profiles.global_merge")),
                        )
                        .child(merge_help_tip(lang, "sheet.merge.desc", cx)),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_1p5()
                        .items_center()
                        .child(
                            h_flex()
                                .debug_selector(|| "merge-enable-switch".into())
                                .flex_shrink_0()
                                .h(control_h)
                                .items_center()
                                .child(
                                    Switch::new("merge-enabled-switch")
                                        .small()
                                        .label_side(Side::Left)
                                        .label(tr(lang, "script.enable_toggle"))
                                        .checked(merge_enabled)
                                        .disabled(loading || write_pending)
                                        .when(!(loading || write_pending), |s| s.cursor_pointer())
                                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                            this.dispatch(UiAction::SetMergeEnabled(*checked), cx);
                                        })),
                                ),
                        )
                        .child(div().w(px(1.)).h(px(16.)).flex_shrink_0().bg(hairline))
                        .when(dirty, |row| {
                            row.child(
                                Button::new("profiles-discard-draft")
                                    .debug_selector(|| "profiles-discard-draft".into())
                                    .label(tr(lang, "profiles.discard_draft"))
                                    .small()
                                    .h(control_h)
                                    .ghost()
                                    .disabled(loading || write_pending)
                                    .when(!(loading || write_pending), |b| b.cursor_pointer())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.discard_inline_draft(
                                            super::ProfileDraftKey::GlobalMerge,
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                        })
                        .child(
                            Button::new("preview-merge")
                                .debug_selector(|| "preview-merge".into())
                                .label(tr(lang, "sheet.merge.preview"))
                                .small()
                                .h(control_h)
                                .outline()
                                .disabled(loading || selected_profile.is_none())
                                .when(!(loading || selected_profile.is_none()), |b| {
                                    b.cursor_pointer()
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if let Some(id) = selected_profile.clone() {
                                        this.preview_merge_draft(id, window, cx);
                                    }
                                })),
                        )
                        .child(
                            Button::new("save-merge")
                                .debug_selector(|| "save-merge".into())
                                .label(tr(lang, "common.save"))
                                .small()
                                .h(control_h)
                                .primary()
                                .disabled(loading || write_pending)
                                .when(!(loading || write_pending), |b| b.cursor_pointer())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.confirm_save_merge(window, cx);
                                })),
                        ),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .font_family(cx.theme().mono_font_family.clone())
                .text_xs()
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

pub(super) fn render_inline_profile_merge(
    view: &MainView,
    id: &ProfileId,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let loading = view.sheet_state.read(cx).pending_profile_merge.as_ref() == Some(id);
    let write_pending = view.is_pending(&["profile_write"]);
    let dirty = view.is_inline_profile_merge_dirty(id, cx);
    let editor = view.merge_editor.clone();
    let merge_enabled = view.state.profile_merge_enabled(id).unwrap_or(false);
    let discard_id = id.clone();
    let preview_id = id.clone();
    let toggle_id = id.clone();
    let save_id = id.clone();
    let control_h = px(appearance::metrics::COMPACT_CONTROL);

    v_flex()
        .debug_selector(|| "profiles-inline-profile-merge".into())
        .flex_1()
        .min_h_0()
        .w_full()
        .child(
            h_flex()
                .debug_selector(|| "profiles-profile-merge-toolbar".into())
                .w_full()
                .flex_shrink_0()
                .px(px(appearance::metrics::PAGE_INSET))
                .py(px(10.))
                .gap_2()
                .items_center()
                .justify_between()
                .flex_wrap()
                .bg(cx.theme().group_box)
                .border_b_1()
                .border_color(hairline)
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap_1p5()
                        .child(inline_back_button(lang, cx))
                        .child(div().w(px(1.)).h(px(16.)).flex_shrink_0().bg(hairline))
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .truncate()
                                .child(tr(lang, "sheet.profile_merge.title")),
                        )
                        .child(merge_help_tip(lang, "sheet.profile_merge.desc", cx)),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_1p5()
                        .items_center()
                        .child(
                            h_flex()
                                .debug_selector(|| "profile-merge-enable-switch".into())
                                .flex_shrink_0()
                                .h(control_h)
                                .items_center()
                                .child(
                                    Switch::new("profile-merge-enabled-switch")
                                        .small()
                                        .label_side(Side::Left)
                                        .label(tr(lang, "script.enable_toggle"))
                                        .checked(merge_enabled)
                                        .disabled(loading || write_pending)
                                        .when(!(loading || write_pending), |s| s.cursor_pointer())
                                        .on_click(cx.listener(
                                            move |this, checked: &bool, _, cx| {
                                                this.dispatch(
                                                    UiAction::SetProfileMergeEnabled {
                                                        id: toggle_id.clone(),
                                                        enabled: *checked,
                                                    },
                                                    cx,
                                                );
                                            },
                                        )),
                                ),
                        )
                        .child(div().w(px(1.)).h(px(16.)).flex_shrink_0().bg(hairline))
                        .when(dirty, |row| {
                            row.child(
                                Button::new("profiles-discard-draft")
                                    .debug_selector(|| "profiles-discard-draft".into())
                                    .label(tr(lang, "profiles.discard_draft"))
                                    .small()
                                    .h(control_h)
                                    .ghost()
                                    .disabled(loading || write_pending)
                                    .when(!(loading || write_pending), |b| b.cursor_pointer())
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.discard_inline_draft(
                                            super::ProfileDraftKey::ProfileMerge(
                                                discard_id.clone(),
                                            ),
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                        })
                        .child(
                            Button::new("preview-profile-merge")
                                .debug_selector(|| "preview-profile-merge".into())
                                .label(tr(lang, "sheet.merge.preview"))
                                .small()
                                .h(control_h)
                                .outline()
                                .disabled(loading)
                                .when(!loading, |b| b.cursor_pointer())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.preview_profile_merge_draft(
                                        preview_id.clone(),
                                        window,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new("save-profile-merge")
                                .debug_selector(|| "save-profile-merge".into())
                                .label(tr(lang, "common.save"))
                                .small()
                                .h(control_h)
                                .primary()
                                .disabled(loading || write_pending)
                                .when(!(loading || write_pending), |b| b.cursor_pointer())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.confirm_save_profile_merge(save_id.clone(), window, cx);
                                })),
                        ),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .font_family(cx.theme().mono_font_family.clone())
                .text_xs()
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
                .py(px(10.))
                .gap_3()
                .items_center()
                .justify_between()
                .flex_wrap()
                .bg(cx.theme().group_box)
                .border_b_1()
                .border_color(hairline)
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .truncate()
                                .child(tr(lang, "sheet.runtime.title")),
                        )
                        .child(tag_pill(tr(lang, "profiles.readonly"), false, cx))
                        .when_some(meta.as_ref(), |row, meta| {
                            let status_color = if meta.core_running {
                                cx.theme().success
                            } else {
                                cx.theme().muted_foreground
                            };
                            let status_label = tr(
                                lang,
                                if meta.core_running {
                                    "sheet.runtime.running"
                                } else {
                                    "sheet.runtime.stopped"
                                },
                            );
                            row.child(status_pill(status_color, status_label, cx))
                        }),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_2()
                        .items_center()
                        .child(
                            Button::new("reveal-runtime-config")
                                .label(tr(lang, "sheet.runtime.reveal"))
                                .small()
                                .h(px(appearance::metrics::COMPACT_CONTROL))
                                .ghost()
                                .disabled(loading || !has_file)
                                .when(!(loading || !has_file), |b| b.cursor_pointer())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.dispatch(UiAction::RevealRuntimeConfig, cx);
                                })),
                        )
                        .child(
                            Button::new("refresh-runtime-config")
                                .label(tr(lang, "common.refresh"))
                                .small()
                                .h(px(appearance::metrics::COMPACT_CONTROL))
                                .ghost()
                                .disabled(loading)
                                .when(!loading, |b| b.cursor_pointer())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.refresh_runtime_sheet(window, cx);
                                })),
                        )
                        .child(
                            Button::new("copy-runtime-config")
                                .label(tr(lang, "common.copy"))
                                .small()
                                .h(px(appearance::metrics::COMPACT_CONTROL))
                                .primary()
                                .disabled(loading || !has_file)
                                .when(!(loading || !has_file), |b| b.cursor_pointer())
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
                    .px(px(20.))
                    .py(px(8.))
                    .gap_1()
                    .border_b_1()
                    .border_color(hairline)
                    .child(
                        h_flex()
                            .gap_3()
                            .flex_wrap()
                            .text_xs()
                            .child(div().font_medium().child(format!(
                                "{}: {profile_text}",
                                tr(lang, "sheet.runtime.active_profile")
                            )))
                            .child(
                                div()
                                    .text_color(cx.theme().muted_foreground)
                                    .font_features(appearance::tabular_nums())
                                    .child(format!(
                                        "{}: {updated_text}",
                                        tr(lang, "sheet.runtime.generated_at")
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .id("runtime-meta-path")
                            .text_xs()
                            .font_family(mono.clone())
                            .text_color(cx.theme().muted_foreground)
                            .truncate()
                            .tooltip(move |window, cx| {
                                Tooltip::new(path_tip.clone()).build(window, cx)
                            })
                            .child(meta.path),
                    )
                    .when(meta.secret_redacted, |box_el| {
                        box_el.child(
                            div()
                                .text_xs()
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
                    .py(px(16.))
                    .child(
                        div()
                            .max_w(px(420.))
                            .text_sm()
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
                    .text_xs()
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
