use crate::{
    domain::{AppCommand, AppCommandOutput, ProfileId},
    i18n::tr,
    ui::{UiAction, UiResponse, UiResponseEnvelope},
    view::MainView,
};
use cell_ui::palette as c;
use cell_ui::prelude::{TwExt as _, ink};
use cell_ui::tokens::{role::line, space, style};
use cell_ui::{
    Align as CellAlign, Badge as CellBadge, BadgeVariant as CellBadgeVariant, Button as CellButton,
    ButtonVariant as CellButtonVariant, Empty as CellEmpty, EmptySize as CellEmptySize,
    Icon as CellIcon, Menu as CellMenu, MenuItem as CellMenuItem, Placement as CellPlacement,
    Side as CellSide, Switch as CellSwitch, SwitchSize as CellSwitchSize,
};
use gpui_kit::component::{
    ActiveTheme as _, WindowExt as _,
    h_flex,
    input::{Editor, EditorState, Textarea, TextareaState},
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
    has_published: bool,
    published: Option<String>,
    has_draft: bool,
    revision: String,
    load_error: Option<String>,
    connected: bool,
}

pub(crate) fn draft_differs_from_published(
    loaded: bool,
    has_draft: bool,
    dirty: bool,
    published: Option<&str>,
    current_source: &str,
) -> bool {
    if !loaded || (!has_draft && !dirty) {
        return false;
    }
    published != Some(current_source)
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
            has_published: false,
            published: None,
            has_draft: false,
            revision: String::new(),
            load_error: None,
            connected: true,
        });
        self.script_editor = Some(editor.clone());
        let command = AppCommand::GetProfileScript { id: scope };
        let request = self.dispatch_sheet_request(UiAction::ProfileScript(command), cx);
        let dispatch_error = request.is_none().then(|| {
            self.state
                .last_error
                .as_ref()
                .map(|error| error.message.clone())
                .unwrap_or_else(|| tr(lang, "connection.incompatible").into())
        });
        editor.update(cx, |state, cx| {
            state.request = request;
            state.load_error = dispatch_error.clone();
            cx.notify();
        });
        if let Some(message) = dispatch_error {
            window.push_notification(Notification::error(message).autohide(false), cx);
        }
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
        self.reset_inline_yaml_baseline();
        self.reset_inline_merge_baseline();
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
            let published = enabled.then(|| draft.baseline.clone());
            let editor = cx.new(|_| ScriptEditor {
                scope,
                profile,
                source,
                baseline: draft.baseline,
                request: None,
                loaded: true,
                enabled,
                has_published: enabled,
                published,
                has_draft: true,
                revision: String::new(),
                load_error: None,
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
        window.open_sheet(cx, move |sheet, window, cx| {
            let editor = editor.clone();
            let state = editor.read(cx);
            let source = state.source.clone();
            let busy = state.request.is_some() || !state.connected;
            let loaded = state.loaded;
            let enabled = state.enabled;
            let has_published = state.has_published;
            let has_profile = state.profile.is_some();
            let selected_profile = state.profile.clone();
            let name = selected_profile
                .as_ref()
                .and_then(|id| profiles.iter().find(|p| &p.id == id))
                .map(|p| p.name.as_str())
                .unwrap_or("—");
            let preview_disabled = busy || scope.is_some();
            let preview_label: SharedString =
                format!("{}{name}", tr(lang, "script.preview_target")).into();
            let preview_selector = if preview_disabled {
                CellButton::new("script-preview-profile")
                    .variant(CellButtonVariant::Secondary)
                    .label(preview_label)
                    .disabled(true)
                    .into_any_element()
            } else {
                let profiles = profiles.clone();
                let editor = editor.clone();
                crate::cell_bridge::cell_dropdown(
                    "script-preview-profile",
                    CellPlacement::new(CellSide::Below, CellAlign::Start).gap(space::_6),
                    window,
                    cx,
                    move |is_open, toggle| {
                        super::CellPillTrigger::new(
                            "script-preview-profile-trigger",
                            preview_label,
                            has_profile,
                            is_open,
                            toggle,
                        )
                        .into_any_element()
                    },
                    move |dismiss| {
                        let mut menu = CellMenu::new("script-preview-profile-menu").width(220.);
                        for (ix, profile) in profiles.iter().enumerate() {
                            let id = profile.id.clone();
                            let is_selected = selected_profile.as_ref() == Some(&id);
                            let editor = editor.clone();
                            let dismiss = dismiss.clone();
                            menu = menu.item(
                                CellMenuItem::new(
                                    ("script-preview-profile-item", ix),
                                    profile.name.clone(),
                                )
                                .icon(CellIcon::FileText)
                                .active(is_selected)
                                .trailing(is_selected.then_some(CellIcon::Check))
                                .on_click(move |_, window, cx| {
                                    dismiss(window, cx);
                                    editor.update(cx, |state, cx| {
                                        state.profile = Some(id.clone());
                                        cx.notify();
                                    });
                                }),
                            );
                        }
                        menu
                    },
                )
            };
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
                                .type_style(style::NOTE)
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(lang, "script.desc")),
                        )
                        .child(div().type_style(style::LABEL).child(tr(
                            lang,
                            if enabled {
                                "script.enabled"
                            } else {
                                "script.disabled"
                            },
                        )))
                        .child(preview_selector)
                        .when(!has_profile, |col| {
                            col.child(
                                div()
                                    .type_style(style::NOTE)
                                    .child(tr(lang, "script.no_profile")),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .mono()
                                .child(Editor::new(&source).readonly(!loaded || busy).h_full()),
                        ),
                )
                .footer(
                    h_flex()
                        .gap_n(space::_8)
                        .flex_wrap()
                        .items_center()
                        .justify_end()
                        .child(
                            h_flex()
                                .debug_selector(|| "script-enable-switch".into())
                                .gap_n(space::_8)
                                .items_center()
                                .child(
                                    div()
                                        .type_style(style::LABEL)
                                        .fg(cx)
                                        .child(tr(lang, "script.enable_toggle")),
                                )
                                .child(
                                    CellSwitch::new("script-sheet-enable-switch", enabled)
                                        .size(CellSwitchSize::Small)
                                        .disabled(
                                            !loaded
                                                || busy
                                                || (!enabled && (!has_profile || !has_published)),
                                        )
                                        .on_change({
                                            let view = view.clone();
                                            move |checked, window, cx| {
                                                let op =
                                                    if checked { "enable" } else { "disable" };
                                                view.update(cx, |view, cx| {
                                                    view.submit_script(op, window, cx)
                                                });
                                            }
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .debug_selector(|| "preview-script".into())
                                .child(
                                    CellButton::new("preview-script")
                                        .variant(CellButtonVariant::Secondary)
                                        .label(tr(lang, "script.preview"))
                                        .disabled(!loaded || busy || !has_profile)
                                        .on_click({
                                            let view = view.clone();
                                            move |_, window, cx| {
                                                view.update(cx, |view, cx| {
                                                    view.submit_script("preview", window, cx)
                                                });
                                            }
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .debug_selector(|| "save-script-draft".into())
                                .child(
                                    CellButton::new("save-script-draft")
                                        .variant(CellButtonVariant::Primary)
                                        .label(tr(lang, "script.save"))
                                        .disabled(!loaded || busy)
                                        .on_click({
                                            let view = view.clone();
                                            move |_, window, cx| {
                                                view.update(cx, |view, cx| {
                                                    view.submit_script("save", window, cx)
                                                });
                                            }
                                        }),
                                ),
                        ),
                )
        });
    }

    pub(crate) fn script_disconnected(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = &self.script_editor {
            editor.update(cx, |state, cx| {
                state.request = None;
                state.connected = false;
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
            if request.is_some() {
                state.load_error = None;
            }
            cx.notify();
        });
        cx.notify();
    }

    pub(crate) fn submit_script(
        &mut self,
        operation: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.script_editor.clone() else {
            return;
        };
        let state = editor.read(cx);
        if state.request.is_some() || !state.loaded || !state.connected {
            return;
        }
        let id = state.scope.clone();
        let source = state.source.read(cx).value().to_string();
        let expected_revision = state.revision.clone();
        let command = match operation {
            "save_draft" => AppCommand::SaveScriptDraft { id, source },
            "save" => {
                if state.enabled && state.profile.is_some() {
                    AppCommand::PublishScriptDraft {
                        id,
                        source: Some(source),
                        expected_revision,
                    }
                } else {
                    AppCommand::SaveScriptDraft { id, source }
                }
            }
            "publish" => AppCommand::PublishScriptDraft {
                id,
                source: Some(source),
                expected_revision,
            },
            "enable" => AppCommand::SetScriptEnabled { id, enabled: true },
            "disable" => AppCommand::SetScriptEnabled { id, enabled: false },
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
            cx.notify();
        });
        if request.is_none() {
            let message = self
                .state
                .last_error
                .as_ref()
                .map(|error| error.message.clone())
                .unwrap_or_else(|| tr(lang, "connection.incompatible").into());
            window.push_notification(Notification::error(message).autohide(false), cx);
        }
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
        let mut error_message = None;
        editor.update(cx, |state, cx| {
            state.request = None;
            match result {
                Err(error) => {
                    if !state.loaded {
                        state.load_error = Some(error.message.clone());
                    }
                    error_message = Some(error.message.clone());
                }
                Ok(result) => match &result.output {
                    AppCommandOutput::ProfileScript(script) => {
                        state.enabled = script.active.is_some();
                        state.published =
                            script.published.clone().or_else(|| script.active.clone());
                        state.has_published = state.published.is_some();
                        state.has_draft = script.has_draft;
                        state.revision = script.revision.clone();
                        updated_enabled = Some(state.enabled);
                        let server_text = if script.draft.is_empty() {
                            crate::script::TEMPLATE.to_owned()
                        } else {
                            script.draft.clone()
                        };
                        if matches!(request, AppCommand::GetProfileScript { .. }) && !state.loaded {
                            state.baseline = server_text.clone();
                            state
                                .source
                                .update(cx, |input, cx| input.set_value(server_text, window, cx));
                        } else if !matches!(request, AppCommand::GetProfileScript { .. }) {
                            if matches!(
                                request,
                                AppCommand::SaveScriptDraft { .. }
                                    | AppCommand::PublishScriptDraft {
                                        source: Some(_),
                                        ..
                                    }
                                    | AppCommand::SetProfileScript {
                                        source: Some(_),
                                        ..
                                    }
                            ) {
                                state.baseline = state.source.read(cx).value().to_string();
                                clear_saved_draft = true;
                            } else if !matches!(request, AppCommand::SetScriptEnabled { .. }) {
                                state.baseline = server_text;
                                if state.source.read(cx).value().as_str() == state.baseline.as_str()
                                {
                                    clear_saved_draft = true;
                                }
                            }
                            window.push_notification(
                                Notification::success(tr(
                                    lang,
                                    match request {
                                        AppCommand::SaveScriptDraft { .. } => "script.saved",
                                        AppCommand::PublishScriptDraft { .. } => "script.published",
                                        _ => "script.applied",
                                    },
                                )),
                                cx,
                            );
                        }
                        state.load_error = None;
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
                                    dialog.child(
                                        div().h(px(100.)).child(
                                            Textarea::new(&log_editor).readonly(true).h_full(),
                                        ),
                                    )
                                })
                        });
                    }
                    _ => {}
                },
            }
            cx.notify();
        });
        if let Some(message) = error_message {
            window.push_notification(Notification::error(message).autohide(false), cx);
        }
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
    detail_width: f32,
    hairline: Hsla,
    window: &mut Window,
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
            .px(px(crate::appearance::metrics::PAGE_INSET))
            .py_n(space::_16)
            .child(
                div()
                    .type_style(style::BASE)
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
                CellButton::new("reload-inline-script")
                    .variant(CellButtonVariant::Secondary)
                    .leading(CellIcon::RotateCw)
                    .label(tr(lang, "common.refresh"))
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
    let has_published = state.has_published;
    let has_draft = state.has_draft;
    let current_source = state.source.read(cx).value().to_string();
    let dirty = loaded && current_source.as_str() != state.baseline.as_str();
    let show_unpublished_draft = draft_differs_from_published(
        loaded,
        has_draft,
        dirty,
        state.published.as_deref(),
        &current_source,
    );
    let discard_scope = scope.cloned();
    let retry_scope = scope.cloned();
    let load_error = (!loaded).then(|| state.load_error.clone()).flatten();
    let selected_profile = state.profile.clone();
    let has_profile = selected_profile.is_some();
    let target_name = selected_profile
        .as_ref()
        .and_then(|id| view.state.profiles.iter().find(|p| &p.id == id))
        .map(|p| p.name.clone())
        .unwrap_or_else(|| "—".into());
    let profiles = view.state.profiles.clone();
    let view_entity = cx.entity();
    let title = if is_global {
        tr(lang, "profiles.global_script")
    } else {
        tr(lang, "profiles.action.script_title")
    };
    let control_h = px(crate::appearance::metrics::COMPACT_CONTROL);
    let show_notice = dirty || !has_profile;
    let is_zh = matches!(lang, crate::i18n::Lang::ZhCn);
    let status_badge_extra = if is_zh { 58. } else { 76. };
    let draft_badge_extra = if show_unpublished_draft {
        if is_zh { 78. } else { 124. }
    } else {
        0.
    };
    let dirty_extra = if dirty {
        if is_zh { 130. } else { 206. }
    } else {
        0.
    };
    let single_row_min_width = if is_global {
        if is_zh { 550. } else { 736. }
    } else if is_zh {
        420.
    } else {
        650.
    } + status_badge_extra
        + draft_badge_extra
        + dirty_extra;
    let two_row_head_min_width =
        (if is_zh { 340. } else { 420. }) + status_badge_extra + draft_badge_extra + dirty_extra;

    let status_variant = if enabled {
        CellBadgeVariant::Success
    } else {
        CellBadgeVariant::Secondary
    };
    let status_label = tr(
        lang,
        if enabled {
            "profiles.status.enabled"
        } else {
            "profiles.status.disabled"
        },
    );

    let narrow_global_separate_badges =
        is_global && detail_width < single_row_min_width && detail_width < two_row_head_min_width;
    let status_badges = loaded.then(|| {
        h_flex()
            .flex_shrink_0()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .debug_selector(|| "script-status-pill".into())
                    .child(CellBadge::new(status_label).variant(status_variant).dot(true)),
            )
            .when(show_unpublished_draft, |row| {
                row.child(
                    div()
                        .debug_selector(|| "script-draft-unpublished-pill".into())
                        .child(
                            CellBadge::new(tr(lang, "script.draft_unpublished"))
                                .variant(CellBadgeVariant::Warning)
                                .dot(true),
                        ),
                )
            })
    });
    let (mut inline_status_badges, separated_status_badges) = if narrow_global_separate_badges {
        (None, status_badges)
    } else {
        (status_badges, None)
    };

    let identity_group = h_flex()
        .min_w_0()
        .items_center()
        .gap_1p5()
        .when(!is_global, |row| {
            row.child(super::sheets::inline_back_button(lang, cx))
                .child(div().w(px(1.)).h(px(16.)).flex_shrink_0().bg(hairline))
        })
        .child(crate::cell_bridge::fade_text(
            title,
            style::BASE,
            false,
            ink(c::FOREGROUND, cx),
            cx,
        ))
        .when_some(inline_status_badges.take(), |row, badges| row.child(badges))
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
                .border(px(line::HAIRLINE))
                .border_color(ink(c::HAIRLINE_STRONG, cx))
                .type_style(style::CAPTION)
                .text_color(cx.theme().muted_foreground)
                .hover(|style| {
                    style
                        .text_color(cx.theme().foreground)
                        .border_color(ink(c::PRIMARY, cx))
                })
                .tooltip(move |window, cx| {
                    Tooltip::element(move |_, _| {
                        div()
                            .debug_selector(|| "script-help-tooltip".into())
                            .w(px(300.))
                            .max_w(px(300.))
                            .whitespace_normal()
                            .type_style(style::NOTE)
                            .py_0p5()
                            .child(tr(lang, "script.desc"))
                    })
                    .build(window, cx)
                })
                .child("?"),
        );

    let preview_target = is_global.then(|| {
        let disabled = busy || profiles.is_empty();
        let label_text: SharedString = format!(
            "{}{}",
            tr(lang, "script.preview_target"),
            target_name
        )
        .into();
        if disabled {
            div()
                .flex_none()
                .debug_selector(|| "script-preview-profile".into())
                .child(
                    CellButton::new("script-preview-profile")
                        .variant(CellButtonVariant::Secondary)
                        .label(label_text)
                        .disabled(true),
                )
                .into_any_element()
        } else {
            let profiles = profiles.clone();
            let selected_profile = selected_profile.clone();
            let editor = editor.clone();
            let view_entity = view_entity.clone();
            div()
                .flex_none()
                .debug_selector(|| "script-preview-profile".into())
                .child(crate::cell_bridge::cell_dropdown(
                    "script-preview-profile",
                    CellPlacement::new(CellSide::Below, CellAlign::End).gap(space::_6),
                    window,
                    cx,
                    move |is_open, toggle| {
                        super::CellPillTrigger::new(
                            "script-preview-profile-trigger",
                            label_text,
                            has_profile,
                            is_open,
                            toggle,
                        )
                        .max_w(px(196.))
                        .into_any_element()
                    },
                    move |dismiss| {
                        let mut menu = CellMenu::new("script-preview-profile-menu").width(220.);
                        for (ix, profile) in profiles.iter().enumerate() {
                            let id = profile.id.clone();
                            let is_selected = selected_profile.as_ref() == Some(&id);
                            let editor = editor.clone();
                            let view_entity = view_entity.clone();
                            let dismiss = dismiss.clone();
                            menu = menu.item(
                                CellMenuItem::new(
                                    ("script-preview-profile-item", ix),
                                    profile.name.clone(),
                                )
                                .icon(CellIcon::FileText)
                                .active(is_selected)
                                .trailing(is_selected.then_some(CellIcon::Check))
                                .on_click(move |_, window, cx| {
                                    dismiss(window, cx);
                                    editor.update(cx, |state, cx| {
                                        state.profile = Some(id.clone());
                                        cx.notify();
                                    });
                                    view_entity.update(cx, |_, cx| cx.notify());
                                }),
                            );
                        }
                        menu
                    },
                ))
                .into_any_element()
        }
    });

    let switch_entity = cx.entity().downgrade();
    let action_group = h_flex()
        .flex_shrink_0()
        .items_center()
        .gap_n(space::_6)
        .child(
            h_flex()
                .id("script-enable-switch-wrap")
                .debug_selector(|| "script-enable-switch".into())
                .flex_shrink_0()
                .h(control_h)
                .gap_n(space::_8)
                .items_center()
                .when(loaded && !enabled && !has_published, |row| {
                    row.tooltip(move |window, cx| {
                        Tooltip::new(tr(lang, "script.enable_needs_publish")).build(window, cx)
                    })
                })
                .child(
                    CellSwitch::new("script-enabled-switch", enabled)
                        .size(CellSwitchSize::Small)
                        .disabled(!loaded || busy || (!enabled && (!has_profile || !has_published)))
                        .on_change(move |checked, window, cx| {
                            let _ = switch_entity.update(cx, |this, cx| {
                                this.submit_script(
                                    if checked { "enable" } else { "disable" },
                                    window,
                                    cx,
                                );
                            });
                        }),
                )
                .child(
                    div()
                        .type_style(style::LABEL)
                        .text_color(if loaded {
                            ink(c::FOREGROUND, cx)
                        } else {
                            ink(c::MUTED_FOREGROUND, cx)
                        })
                        .child(tr(lang, "script.enable_toggle")),
                ),
        )
        .child(div().w(px(1.)).h(px(16.)).flex_shrink_0().bg(hairline))
        .when(dirty, |group| {
            group.child(
                div()
                    .flex_none()
                    .debug_selector(|| "profiles-discard-draft".into())
                    .child(
                        CellButton::new("profiles-discard-draft")
                            .variant(CellButtonVariant::Ghost)
                            .label(tr(lang, "profiles.discard_draft"))
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.discard_inline_draft(
                                    super::ProfileDraftKey::Script(discard_scope.clone()),
                                    window,
                                    cx,
                                );
                            })),
                    ),
            )
        })
        .child(
            div()
                .flex_none()
                .debug_selector(|| "preview-script".into())
                .child(
                    CellButton::new("preview-script")
                        .variant(CellButtonVariant::Secondary)
                        .label(tr(lang, "script.preview"))
                        .disabled(!loaded || busy || !has_profile)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.submit_script("preview", window, cx);
                        })),
                ),
        )
        .when(enabled && dirty, |group| {
            group.child(
                div()
                    .flex_none()
                    .debug_selector(|| "save-script-draft-only".into())
                    .child(
                        CellButton::new("save-script-draft-only")
                            .variant(CellButtonVariant::Secondary)
                            .label(tr(lang, "script.save_draft"))
                            .disabled(!loaded || busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit_script("save_draft", window, cx);
                            })),
                    ),
            )
        })
        .when(
            !enabled && has_profile && (dirty || has_draft || !has_published),
            |group| {
                group.child(
                    div()
                        .flex_none()
                        .debug_selector(|| "publish-script-draft".into())
                        .child(
                            CellButton::new("publish-script-draft")
                                .variant(CellButtonVariant::Secondary)
                                .label(tr(lang, "script.publish"))
                                .disabled(!loaded || busy)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.submit_script("publish", window, cx);
                                })),
                        ),
                )
            },
        )
        .child(
            div()
                .flex_none()
                .debug_selector(|| "save-script-draft".into())
                .child(
                    CellButton::new("save-script-draft")
                        .variant(CellButtonVariant::Primary)
                        .label(tr(lang, "script.save"))
                        .disabled(!loaded || busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.submit_script("save", window, cx);
                        })),
                ),
        );

    let toolbar = if detail_width >= single_row_min_width {
        h_flex()
            .debug_selector(|| "profiles-script-toolbar".into())
            .w_full()
            .flex_shrink_0()
            .px_n(space::_20)
            .py_n(space::_12)
            .gap_n(space::_12)
            .items_center()
            .justify_between()
            .flex_wrap()
            .bg_card(cx)
            .border_b_1()
            .border_color(ink(c::HAIRLINE_SUBTLE, cx))
            .child(identity_group)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_2()
                    .when_some(preview_target, |row, target| row.child(target))
                    .child(action_group),
            )
            .into_any_element()
    } else if is_global && detail_width >= two_row_head_min_width {
        v_flex()
            .debug_selector(|| "profiles-script-toolbar".into())
            .w_full()
            .flex_shrink_0()
            .px_n(space::_20)
            .py_n(space::_12)
            .gap_n(space::_8)
            .bg_card(cx)
            .border_b_1()
            .border_color(ink(c::HAIRLINE_SUBTLE, cx))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap_n(space::_8)
                    .child(identity_group)
                    .child(action_group),
            )
            .when_some(preview_target, |col, target| {
                col.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .child(target),
                )
            })
            .into_any_element()
    } else {
        v_flex()
            .debug_selector(|| "profiles-script-toolbar".into())
            .w_full()
            .flex_shrink_0()
            .px_n(space::_20)
            .py_n(space::_12)
            .gap_n(space::_8)
            .bg_card(cx)
            .border_b_1()
            .border_color(ink(c::HAIRLINE_SUBTLE, cx))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap_n(space::_8)
                    .child(identity_group)
                    .when_some(preview_target, |row, target| row.child(target)),
            )
            .when_some(separated_status_badges, |col, badges| col.child(badges))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_end()
                    .flex_wrap()
                    .gap_1p5()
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
                    .px_n(space::_20)
                    .py_n(space::_8)
                    .gap_n(space::_4)
                    .border_b_1()
                    .border_color(ink(c::HAIRLINE_SUBTLE, cx))
                    .when(dirty, |col| {
                        col.child(
                            div()
                                .debug_selector(|| "script-dirty-hint".into())
                                .type_style(style::NOTE)
                                .text_color(cx.theme().warning)
                                .child(tr(lang, "script.dirty_hint")),
                        )
                    })
                    .when(!has_profile, |col| {
                        col.child(
                            div()
                                .type_style(style::NOTE)
                                .text_color(cx.theme().warning)
                                .child(tr(lang, "script.no_profile")),
                        )
                    }),
            )
        })
        .child(if let Some(err) = load_error {
            div()
                .debug_selector(|| "profiles-inline-script-load-error".into())
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_n(space::_12)
                .px_n(space::_24)
                .child(
                    CellEmpty::new(tr(lang, "alert.op_failed"))
                        .size(CellEmptySize::Small)
                        .icon(CellIcon::TriangleAlert)
                        .description(err),
                )
                .child(
                    div()
                        .flex_none()
                        .debug_selector(|| "retry-inline-script".into())
                        .child(
                            CellButton::new("retry-inline-script")
                                .variant(CellButtonVariant::Secondary)
                                .leading(CellIcon::RotateCw)
                                .label(tr(lang, "common.refresh"))
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.reload_inline_script(retry_scope.clone(), window, cx);
                                })),
                        ),
                )
                .into_any_element()
        } else {
            div()
                .debug_selector(|| "profiles-inline-script-editor".into())
                .flex_1()
                .min_h_0()
                .w_full()
                .mono()
                .type_style(style::LABEL)
                .child(
                    Editor::new(&source)
                        .bordered(false)
                        .readonly(!loaded || busy)
                        .rounded_none()
                        .h_full(),
                )
                .into_any_element()
        })
        .into_any_element()
}

#[cfg(test)]
mod unit_tests {
    use super::draft_differs_from_published;

    #[test]
    fn unpublished_draft_pill_tracks_orthogonal_three_state_contract() {
        assert!(!draft_differs_from_published(false, true, true, None, "a"));
        assert!(!draft_differs_from_published(
            true,
            false,
            false,
            Some("v1"),
            "v1"
        ));
        assert!(draft_differs_from_published(true, true, false, None, "v1"));
        assert!(draft_differs_from_published(
            true,
            true,
            false,
            Some("v1"),
            "v2"
        ));
        assert!(!draft_differs_from_published(
            true,
            true,
            false,
            Some("v1"),
            "v1"
        ));
        assert!(draft_differs_from_published(
            true,
            false,
            true,
            Some("v1"),
            "v2"
        ));
        assert!(!draft_differs_from_published(
            true,
            false,
            true,
            Some("v1"),
            "v1"
        ));
    }
}
