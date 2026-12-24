use crate::{
    domain::{AppCommand, AppCommandOutput, ProfileId},
    i18n::{self, tr},
    pages::components::status_pill,
    ui::{UiAction, UiResponse, UiResponseEnvelope},
    view::MainView,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, StyledExt as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Editor, EditorState, Textarea, TextareaState},
    menu::{DropdownMenu as _, PopupMenuItem},
    notification::Notification,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

pub(crate) struct ScriptEditor {
    pub(super) scope: Option<ProfileId>,
    profile: Option<ProfileId>,
    pub(super) source: Entity<EditorState>,
    pub(super) baseline: String,
    request: Option<u64>,
    pub(super) loaded: bool,
    enabled: bool,
    error: Option<String>,
    connected: bool,
}

impl MainView {
    fn begin_script_load(
        &mut self,
        scope: Option<ProfileId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ScriptEditor> {
        self.sheet_state.update(cx, |state, cx| {
            *state = Default::default();
            cx.notify();
        });
        // A new entity for every open prevents stale replies from touching another draft.
        let lang = self.lang();
        let profile = scope
            .clone()
            .or_else(|| self.state.selected_profile.clone())
            .or_else(|| self.state.profiles.first().map(|p| p.id.clone()));
        let source = cx.new(|cx| EditorState::new(window, cx).language("javascript"));
        let editor = cx.new(|_| ScriptEditor {
            scope: scope.clone(),
            profile,
            source,
            baseline: String::new(),
            request: None,
            loaded: false,
            enabled: false,
            error: None,
            connected: true,
        });
        self.script_editor = Some(editor.clone());
        let command = AppCommand::GetProfileScript { id: scope };
        let request = self.dispatch_sheet_request(UiAction::ProfileScript(command), cx);
        editor.update(cx, |state, cx| {
            state.request = request;
            if request.is_none() {
                state.error = Some(tr(lang, "connection.incompatible").into());
            }
            cx.notify();
        });
        editor
    }

    pub(super) fn reload_inline_script(
        &mut self,
        scope: Option<ProfileId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match &scope {
            Some(id) => {
                self.profiles_page.target = Some(super::ProfileInspectTarget::Profile(id.clone()));
                self.profiles_page.subview = super::ProfileDetailSubview::Script;
            }
            None => {
                self.profiles_page.target = Some(super::ProfileInspectTarget::GlobalScript);
                self.profiles_page.subview = super::ProfileDetailSubview::Overview;
            }
        }
        self.begin_script_load(scope, window, cx);
        cx.notify();
    }

    /// 在 Profiles 右侧面板内联打开全局脚本或单配置脚本编辑器（不弹窗）。
    pub fn open_inline_script(
        &mut self,
        scope: Option<ProfileId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target_matches = match &scope {
            Some(id) => matches!(
                (&self.profiles_page.target, self.profiles_page.subview),
                (Some(super::ProfileInspectTarget::Profile(cur)), super::ProfileDetailSubview::Script)
                    if cur == id
            ),
            None => matches!(
                self.profiles_page.target,
                Some(super::ProfileInspectTarget::GlobalScript)
            ),
        };
        if target_matches
            && self
                .script_editor
                .as_ref()
                .is_some_and(|editor| editor.read(cx).scope == scope)
        {
            return;
        }
        self.stash_active_editor_draft(cx);
        self.profiles_page.yaml_loaded_baseline = None;
        self.profiles_page.merge_loaded_baseline = None;
        match &scope {
            Some(id) => {
                self.profiles_page.target = Some(super::ProfileInspectTarget::Profile(id.clone()));
                self.profiles_page.subview = super::ProfileDetailSubview::Script;
            }
            None => {
                self.profiles_page.target = Some(super::ProfileInspectTarget::GlobalScript);
                self.profiles_page.subview = super::ProfileDetailSubview::Overview;
            }
        }
        if let Some(draft) = self
            .profiles_page
            .drafts
            .get(&super::ProfileDraftKey::Script(scope.clone()))
            .cloned()
        {
            self.sheet_state.update(cx, |state, cx| {
                *state = Default::default();
                cx.notify();
            });
            let profile = scope
                .clone()
                .or_else(|| self.state.selected_profile.clone())
                .or_else(|| self.state.profiles.first().map(|p| p.id.clone()));
            let enabled = self
                .profiles_page
                .script_enabled
                .get(&scope)
                .copied()
                .unwrap_or(false);
            let source = cx.new(|cx| {
                EditorState::new(window, cx)
                    .language("javascript")
                    .default_value(draft.content)
            });
            let editor = cx.new(|_| ScriptEditor {
                scope,
                profile,
                source,
                baseline: draft.baseline,
                request: None,
                loaded: true,
                enabled,
                error: None,
                connected: self.state.connection_notice.is_none(),
            });
            self.script_editor = Some(editor);
        } else {
            self.begin_script_load(scope, window, cx);
        }
        cx.notify();
    }

    #[cfg(test)]
    pub fn open_script_sheet(
        &mut self,
        scope: Option<ProfileId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang();
        let editor = self.begin_script_load(scope.clone(), window, cx);
        let profiles = self.state.profiles.clone();
        let view = cx.entity();
        let title = match scope
            .as_ref()
            .and_then(|id| profiles.iter().find(|p| &p.id == id))
        {
            Some(profile) => format!("{} · {}", tr(lang, "profiles.script"), profile.name),
            None => tr(lang, "profiles.global_script").to_owned(),
        };
        let sheet_editor = editor.clone();
        window.open_sheet(cx, move |sheet, _, cx| {
            let editor = sheet_editor.clone();
            let state = editor.read(cx);
            let source = state.source.clone();
            let busy = state.request.is_some() || !state.connected;
            let loaded = state.loaded;
            let enabled = state.enabled;
            let has_profile = state.profile.is_some();
            let name = state
                .profile
                .as_ref()
                .and_then(|id| profiles.iter().find(|p| &p.id == id))
                .map(|p| p.name.as_str())
                .unwrap_or("—");
            let error = state.error.clone();
            sheet
                .title(title.clone())
                .size(rems(38.))
                .on_close({
                    let view = view.clone();
                    move |_, _, cx| {
                        view.update(cx, |view, _| view.script_editor = None);
                    }
                })
                .child(
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(lang, "script.desc")),
                        )
                        .child(div().text_xs().child(tr(
                            lang,
                            if enabled {
                                "script.enabled"
                            } else {
                                "script.disabled"
                            },
                        )))
                        .child(
                            Button::new("script-preview-profile")
                                .small()
                                .outline()
                                .disabled(busy || scope.is_some())
                                .label(format!("{}{name}", tr(lang, "script.preview_target")))
                                .dropdown_menu({
                                    let profiles = profiles.clone();
                                    let editor = editor.clone();
                                    move |mut menu, _, _| {
                                        for profile in &profiles {
                                            let id = profile.id.clone();
                                            let editor = editor.clone();
                                            menu = menu.item(
                                                PopupMenuItem::new(profile.name.clone()).on_click(
                                                    move |_, _, cx| {
                                                        editor.update(cx, |state, cx| {
                                                            state.profile = Some(id.clone());
                                                            cx.notify();
                                                        });
                                                    },
                                                ),
                                            );
                                        }
                                        menu
                                    }
                                }),
                        )
                        .when(!has_profile, |col| {
                            col.child(div().text_xs().child(tr(lang, "script.no_profile")))
                        })
                        .when_some(error, |col, error| {
                            col.child(div().text_xs().text_color(cx.theme().danger).child(error))
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .font_family(cx.theme().mono_font_family.clone())
                                .child(Editor::new(&source).readonly(!loaded || busy).h_full()),
                        ),
                )
                .footer(
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .justify_end()
                        .child(
                            Button::new("disable-script")
                                .label(tr(lang, "script.disable"))
                                .ghost()
                                .disabled(!loaded || busy || !enabled)
                                .on_click({
                                    let view = view.clone();
                                    move |_, _, cx| {
                                        view.update(cx, |view, cx| {
                                            view.submit_script("disable", cx)
                                        });
                                    }
                                }),
                        )
                        .child(
                            Button::new("preview-script")
                                .debug_selector(|| "preview-script".into())
                                .label(tr(lang, "script.preview"))
                                .outline()
                                .disabled(!loaded || busy || !has_profile)
                                .on_click({
                                    let view = view.clone();
                                    move |_, _, cx| {
                                        view.update(cx, |view, cx| {
                                            view.submit_script("preview", cx)
                                        });
                                    }
                                }),
                        )
                        .child(
                            Button::new("save-script-draft")
                                .debug_selector(|| "save-script-draft".into())
                                .label(tr(lang, "script.save"))
                                .outline()
                                .disabled(!loaded || busy)
                                .on_click({
                                    let view = view.clone();
                                    move |_, _, cx| {
                                        view.update(cx, |view, cx| view.submit_script("save", cx));
                                    }
                                }),
                        )
                        .child(
                            Button::new("enable-script")
                                .debug_selector(|| "enable-script".into())
                                .label(tr(lang, "script.enable"))
                                .primary()
                                .disabled(!loaded || busy || !has_profile)
                                .on_click({
                                    let view = view.clone();
                                    move |_, _, cx| {
                                        view.update(cx, |view, cx| {
                                            view.submit_script("enable", cx)
                                        });
                                    }
                                }),
                        ),
                )
        });
    }

    pub(crate) fn script_disconnected(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = &self.script_editor {
            let lang = self.lang();
            editor.update(cx, |state, cx| {
                state.request = None;
                state.connected = false;
                state.error = Some(tr(lang, "connection.reconnecting").into());
                cx.notify();
            });
            cx.notify();
        }
    }

    pub(crate) fn script_reconnected(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.script_editor.clone() else {
            return;
        };
        let id = editor.read(cx).scope.clone();
        let request = self.dispatch_sheet_request(
            UiAction::ProfileScript(AppCommand::GetProfileScript { id }),
            cx,
        );
        editor.update(cx, |state, cx| {
            state.connected = true;
            state.request = request;
            cx.notify();
        });
        cx.notify();
    }

    pub(crate) fn submit_script(&mut self, operation: &str, cx: &mut Context<Self>) {
        let Some(editor) = self.script_editor.clone() else {
            return;
        };
        let state = editor.read(cx);
        if state.request.is_some() || !state.loaded || !state.connected {
            return;
        }
        let id = state.scope.clone();
        let source = state.source.read(cx).value().to_string();
        let command = match operation {
            "save" => AppCommand::SaveScriptDraft { id, source },
            "enable" => AppCommand::SetProfileScript {
                id,
                source: Some(source),
            },
            "disable" => AppCommand::SetProfileScript { id, source: None },
            _ => {
                let Some(profile) = state.profile.clone() else {
                    return;
                };
                AppCommand::PreviewProfileScript {
                    id,
                    profile,
                    source,
                }
            }
        };
        let request = self.dispatch_sheet_request(UiAction::ProfileScript(command), cx);
        let lang = self.lang();
        editor.update(cx, |state, cx| {
            state.request = request;
            state.error = request
                .is_none()
                .then(|| tr(lang, "connection.incompatible").into());
            cx.notify();
        });
        cx.notify();
    }

    pub(crate) fn script_response(
        &mut self,
        envelope: &UiResponseEnvelope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.script_editor.clone() else {
            return;
        };
        if envelope.request_id.is_none() || envelope.request_id != editor.read(cx).request {
            return;
        }
        let UiResponse::Profile { request, result } = &envelope.response else {
            return;
        };
        let lang = self.lang();
        let scope = editor.read(cx).scope.clone();
        let mut updated_enabled = None;
        let mut clear_saved_draft = false;
        editor.update(cx, |state, cx| {
            state.request = None;
            match result {
                Err(error) => state.error = Some(error.message.clone()),
                Ok(result) => {
                    state.error = None;
                    match &result.output {
                        AppCommandOutput::ProfileScript(script) => {
                            state.enabled = script.active.is_some();
                            updated_enabled = Some(state.enabled);
                            let server_text = if script.draft.is_empty() {
                                crate::script::TEMPLATE.to_owned()
                            } else {
                                script.draft.clone()
                            };
                            if matches!(request, AppCommand::GetProfileScript { .. })
                                && !state.loaded
                            {
                                state.baseline = server_text.clone();
                                state.source.update(cx, |input, cx| {
                                    input.set_value(server_text, window, cx)
                                });
                            } else if !matches!(request, AppCommand::GetProfileScript { .. }) {
                                if matches!(
                                    request,
                                    AppCommand::SaveScriptDraft { .. }
                                        | AppCommand::SetProfileScript {
                                            source: Some(_),
                                            ..
                                        }
                                ) {
                                    state.baseline = state.source.read(cx).value().to_string();
                                    clear_saved_draft = true;
                                } else {
                                    state.baseline = server_text;
                                    if state.source.read(cx).value().as_str()
                                        == state.baseline.as_str()
                                    {
                                        clear_saved_draft = true;
                                    }
                                }
                                window.push_notification(
                                    Notification::success(tr(
                                        lang,
                                        if matches!(request, AppCommand::SaveScriptDraft { .. }) {
                                            "script.saved"
                                        } else {
                                            "script.applied"
                                        },
                                    )),
                                    cx,
                                );
                            }
                            state.loaded = true;
                        }
                        AppCommandOutput::ScriptPreview(preview) => {
                            let result = cx.new(|cx| {
                                EditorState::new(window, cx)
                                    .language("yaml")
                                    .default_value(preview.yaml.clone())
                            });
                            let logs = preview.logs.join("\n");
                            let log_editor =
                                cx.new(|cx| TextareaState::new(window, cx).default_value(logs));
                            let has_logs = !preview.logs.is_empty();
                            window.open_dialog(cx, move |dialog, window, _| {
                                dialog
                                    .title(tr(lang, "script.preview"))
                                    .width(rems(36.).to_pixels(window.rem_size()))
                                    .child(
                                        div()
                                            .h(px(if has_logs { 220. } else { 340. }))
                                            .child(Editor::new(&result).readonly(true).h_full()),
                                    )
                                    .when(has_logs, |dialog| {
                                        dialog.child(div().h(px(100.)).child(
                                            Textarea::new(&log_editor).readonly(true).h_full(),
                                        ))
                                    })
                            });
                        }
                        _ => {}
                    }
                }
            }
            cx.notify();
        });
        if clear_saved_draft {
            self.profiles_page
                .drafts
                .remove(&super::ProfileDraftKey::Script(scope.clone()));
        }
        if let Some(enabled) = updated_enabled {
            self.profiles_page.script_enabled.insert(scope, enabled);
        }
        cx.notify();
    }
}

pub(super) fn render_inline_script(
    view: &MainView,
    scope: Option<&ProfileId>,
    profile_name: Option<&str>,
    detail_width: f32,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let is_global = scope.is_none();
    let matching_editor = view
        .script_editor
        .as_ref()
        .filter(|editor| editor.read(cx).scope.as_ref() == scope)
        .cloned();

    let Some(editor) = matching_editor else {
        let scope_owned = scope.cloned();
        return v_flex()
            .debug_selector(|| "profiles-inline-script".into())
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .gap_3()
            .p_6()
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr(
                        lang,
                        if is_global {
                            "profiles.global_script"
                        } else {
                            "profiles.script"
                        },
                    )),
            )
            .child(
                Button::new("reload-inline-script")
                    .label(tr(lang, "common.refresh"))
                    .small()
                    .outline()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_inline_script(scope_owned.clone(), window, cx);
                    })),
            )
            .into_any_element();
    };

    let state = editor.read(cx);
    let source = state.source.clone();
    let busy = state.request.is_some() || !state.connected;
    let loaded = state.loaded;
    let enabled = state.enabled;
    let dirty = loaded && state.source.read(cx).value().as_str() != state.baseline.as_str();
    let discard_scope = scope.cloned();
    let selected_profile = state.profile.clone();
    let has_profile = selected_profile.is_some();
    let target_name = selected_profile
        .as_ref()
        .and_then(|id| view.state.profiles.iter().find(|p| &p.id == id))
        .map(|p| p.name.clone())
        .unwrap_or_else(|| "—".into());
    let error = state.error.clone();
    let profiles = view.state.profiles.clone();
    let view_entity = cx.entity();
    let status_color = if enabled {
        cx.theme().success
    } else {
        cx.theme().muted_foreground
    };
    let status_label = tr(
        lang,
        if enabled {
            "profiles.status.enabled"
        } else {
            "profiles.status.disabled"
        },
    );
    let title = if is_global {
        tr(lang, "profiles.global_script")
    } else {
        tr(lang, "profiles.action.script_title")
    };
    let control_h = px(crate::appearance::metrics::COMPACT_CONTROL);
    let show_notice = dirty || !has_profile || error.is_some();
    let is_zh = matches!(lang, crate::i18n::Lang::ZhCn);
    let enabled_extra = if enabled {
        if is_zh { 56. } else { 76. }
    } else {
        0.
    };
    let dirty_extra = if dirty {
        if is_zh { 84. } else { 112. }
    } else {
        0.
    };
    let single_row_min_width = if is_global {
        if is_zh { 652. } else { 812. }
    } else if is_zh {
        640.
    } else {
        788.
    } + enabled_extra
        + dirty_extra;
    let two_row_head_min_width = if is_global {
        if is_zh { 360. } else { 424. }
    } else if is_zh {
        520.
    } else {
        620.
    } + enabled_extra
        + dirty_extra;
    let two_row_controls_min_width = if is_global {
        if is_zh { 468. } else { 548. }
    } else if is_zh {
        280.
    } else {
        356.
    } + enabled_extra
        + dirty_extra;

    let identity_group = h_flex()
        .min_w_0()
        .items_center()
        .gap_1p5()
        .when_some(profile_name, |row, name| {
            row.child(
                Button::new("profiles-back-overview")
                    .debug_selector(|| "profiles-back-overview".into())
                    .icon(IconName::ArrowLeft)
                    .label(i18n::fmt(lang, "profiles.back_to", &[("name", name)]))
                    .small()
                    .max_w(px(144.))
                    .h(control_h)
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.return_to_profile_overview(cx);
                    })),
            )
            .child(div().w(px(1.)).h(px(16.)).flex_shrink_0().bg(hairline))
        })
        .child(div().text_sm().font_semibold().truncate().child(title))
        .child(status_pill(status_color, status_label, cx))
        .child(
            div()
                .id("script-help-tip")
                .debug_selector(|| "script-help-tip".into())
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
                            .debug_selector(|| "script-help-tooltip".into())
                            .w(px(300.))
                            .max_w(px(300.))
                            .whitespace_normal()
                            .text_xs()
                            .line_height(px(18.))
                            .py_0p5()
                            .child(tr(lang, "script.desc"))
                    })
                    .build(window, cx)
                })
                .child("?"),
        );

    let preview_group = h_flex()
        .flex_shrink_0()
        .items_center()
        .gap_1p5()
        .when(is_global, |group| {
            group.child(
                Button::new("script-preview-profile")
                    .debug_selector(|| "script-preview-profile".into())
                    .small()
                    .max_w(px(196.))
                    .h(control_h)
                    .outline()
                    .dropdown_caret(true)
                    .disabled(busy || profiles.is_empty())
                    .label(format!(
                        "{}{}",
                        tr(lang, "script.preview_target"),
                        target_name
                    ))
                    .dropdown_menu({
                        let profiles = profiles.clone();
                        let selected_profile = selected_profile.clone();
                        let editor = editor.clone();
                        let view_entity = view_entity.clone();
                        move |mut menu, _, _| {
                            for profile in &profiles {
                                let id = profile.id.clone();
                                let is_selected = selected_profile.as_ref() == Some(&id);
                                let editor = editor.clone();
                                let view_entity = view_entity.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(profile.name.clone())
                                        .checked(is_selected)
                                        .on_click(move |_, _, cx| {
                                            editor.update(cx, |state, cx| {
                                                state.profile = Some(id.clone());
                                                cx.notify();
                                            });
                                            view_entity.update(cx, |_, cx| cx.notify());
                                        }),
                                );
                            }
                            menu
                        }
                    }),
            )
        })
        .child(
            Button::new("preview-script")
                .debug_selector(|| "preview-script".into())
                .label(tr(lang, "script.preview"))
                .small()
                .h(control_h)
                .outline()
                .disabled(!loaded || busy || !has_profile)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.submit_script("preview", cx);
                })),
        );

    let action_group = h_flex()
        .flex_shrink_0()
        .items_center()
        .gap_1p5()
        .when(enabled, |group| {
            group.child(
                Button::new("disable-script")
                    .debug_selector(|| "disable-script".into())
                    .label(tr(lang, "script.disable"))
                    .small()
                    .h(control_h)
                    .danger()
                    .outline()
                    .disabled(!loaded || busy)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.submit_script("disable", cx);
                    })),
            )
        })
        .when(dirty, |group| {
            group.child(
                Button::new("profiles-discard-draft")
                    .debug_selector(|| "profiles-discard-draft".into())
                    .label(tr(lang, "profiles.discard_draft"))
                    .small()
                    .h(control_h)
                    .ghost()
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.discard_inline_draft(
                            super::ProfileDraftKey::Script(discard_scope.clone()),
                            window,
                            cx,
                        );
                    })),
            )
        })
        .child(
            Button::new("save-script-draft")
                .debug_selector(|| "save-script-draft".into())
                .label(tr(lang, "script.save"))
                .small()
                .h(control_h)
                .outline()
                .disabled(!loaded || busy)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.submit_script("save", cx);
                })),
        )
        .child(
            Button::new("enable-script")
                .debug_selector(|| "enable-script".into())
                .label(tr(lang, "script.enable"))
                .small()
                .h(control_h)
                .primary()
                .disabled(!loaded || busy || !has_profile)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.submit_script("enable", cx);
                })),
        );

    let toolbar = if detail_width >= single_row_min_width {
        h_flex()
            .debug_selector(|| "profiles-script-toolbar".into())
            .w_full()
            .flex_shrink_0()
            .px(px(16.))
            .py(px(10.))
            .gap_2()
            .items_center()
            .justify_between()
            .bg(cx.theme().group_box)
            .border_b_1()
            .border_color(hairline)
            .child(identity_group)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_2()
                    .child(preview_group)
                    .child(div().w(px(1.)).h(px(16.)).bg(hairline))
                    .child(action_group),
            )
            .into_any_element()
    } else if detail_width >= two_row_head_min_width {
        v_flex()
            .debug_selector(|| "profiles-script-toolbar".into())
            .w_full()
            .flex_shrink_0()
            .px(px(16.))
            .py(px(10.))
            .gap(px(8.))
            .bg(cx.theme().group_box)
            .border_b_1()
            .border_color(hairline)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(identity_group)
                    .child(action_group),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(preview_group),
            )
            .into_any_element()
    } else if detail_width >= two_row_controls_min_width {
        v_flex()
            .debug_selector(|| "profiles-script-toolbar".into())
            .w_full()
            .flex_shrink_0()
            .px(px(16.))
            .py(px(10.))
            .gap(px(8.))
            .bg(cx.theme().group_box)
            .border_b_1()
            .border_color(hairline)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .child(identity_group),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(preview_group)
                    .child(action_group),
            )
            .into_any_element()
    } else {
        v_flex()
            .debug_selector(|| "profiles-script-toolbar".into())
            .w_full()
            .flex_shrink_0()
            .px(px(16.))
            .py(px(10.))
            .gap(px(8.))
            .bg(cx.theme().group_box)
            .border_b_1()
            .border_color(hairline)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .child(identity_group),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(preview_group),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(action_group),
            )
            .into_any_element()
    };

    v_flex()
        .debug_selector(|| "profiles-inline-script".into())
        .flex_1()
        .min_h_0()
        .w_full()
        .child(toolbar)
        .when(show_notice, |panel| {
            panel.child(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(16.))
                    .py(px(6.))
                    .gap_1()
                    .border_b_1()
                    .border_color(hairline)
                    .when(dirty, |col| {
                        col.child(
                            div()
                                .debug_selector(|| "script-dirty-hint".into())
                                .text_xs()
                                .text_color(cx.theme().warning)
                                .child(tr(lang, "script.dirty_hint")),
                        )
                    })
                    .when(!has_profile, |col| {
                        col.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().warning)
                                .child(tr(lang, "script.no_profile")),
                        )
                    })
                    .when_some(error, |col, error| {
                        col.child(div().text_xs().text_color(cx.theme().danger).child(error))
                    }),
            )
        })
        .child(
            div()
                .debug_selector(|| "profiles-inline-script-editor".into())
                .flex_1()
                .min_h_0()
                .w_full()
                .font_family(cx.theme().mono_font_family.clone())
                .text_xs()
                .child(
                    Editor::new(&source)
                        .bordered(false)
                        .readonly(!loaded || busy)
                        .rounded_none()
                        .h_full(),
                ),
        )
        .into_any_element()
}
