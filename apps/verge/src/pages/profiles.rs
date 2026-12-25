mod actions;
mod details;
pub(crate) mod scripts;
mod sheets;
#[cfg(test)]
mod tests;

use std::collections::HashMap;

use super::components::{PageHeader, full_bleed_topbar, status_pill, tag_pill};
use crate::appearance::{self, metrics};
use crate::{
    domain::{Profile, ProfileId, ProfileSource, UpdatePolicy},
    format,
    i18n::{self, Lang, tr},
    ui::{CoreStatus, UiAction},
    view::{MainView, SheetState},
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, StyledExt as _,
    WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{EditorState, InputEvent},
    menu::{DropdownMenu as _, PopupMenuItem},
    notification::Notification,
    scroll::ScrollableElement as _,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

const MASTER_PANE_WIDTH: f32 = 256.;
const NARROW_BREAKPOINT: f32 = 760.;

#[derive(Default)]
pub(crate) struct ImportDialogState {
    pub pending: Option<u64>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProfileInspectTarget {
    Profile(ProfileId),
    GlobalMerge,
    GlobalScript,
    RuntimeConfig,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ProfileDetailSubview {
    #[default]
    Overview,
    Yaml,
    Script,
    Merged,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum ProfileDraftKey {
    Yaml(ProfileId),
    GlobalMerge,
    Script(Option<ProfileId>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileEditorDraft {
    pub content: String,
    pub baseline: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct RopeSnapshotToken {
    len: usize,
    first_chunk_ptr: usize,
    first_chunk_len: usize,
    small_head: [u8; 64],
}

impl Default for RopeSnapshotToken {
    fn default() -> Self {
        Self {
            len: 0,
            first_chunk_ptr: 0,
            first_chunk_len: 0,
            small_head: [0; 64],
        }
    }
}

impl RopeSnapshotToken {
    fn from_editor(editor: &EditorState) -> Self {
        let text = editor.text();
        let len = text.len();
        let mut first_chunk_ptr = 0;
        let mut first_chunk_len = 0;
        let mut small_head = [0u8; 64];
        if let Some(first) = text.chunks().next() {
            let bytes = first.as_bytes();
            first_chunk_ptr = bytes.as_ptr() as usize;
            first_chunk_len = bytes.len();
            if len <= small_head.len() {
                let mut offset = 0;
                for chunk in text.chunks() {
                    let bytes = chunk.as_bytes();
                    let take = bytes.len().min(small_head.len() - offset);
                    small_head[offset..offset + take].copy_from_slice(&bytes[..take]);
                    offset += take;
                    if offset >= small_head.len() {
                        break;
                    }
                }
            }
        }
        Self {
            len,
            first_chunk_ptr,
            first_chunk_len,
            small_head,
        }
    }
}

fn editor_differs_from_baseline(editor: &EditorState, baseline: &str) -> bool {
    let text = editor.text();
    if text.len() != baseline.len() {
        return true;
    }
    let baseline = baseline.as_bytes();
    let mut offset = 0;
    for chunk in text.chunks() {
        let bytes = chunk.as_bytes();
        if bytes != &baseline[offset..offset + bytes.len()] {
            return true;
        }
        offset += bytes.len();
    }
    false
}

#[derive(Default)]
pub struct ProfilesPageState {
    pub target: Option<ProfileInspectTarget>,
    pub subview: ProfileDetailSubview,
    pub script_enabled: HashMap<Option<ProfileId>, bool>,
    pub drafts: HashMap<ProfileDraftKey, ProfileEditorDraft>,
    pub(crate) yaml_loaded_baseline: Option<(ProfileId, String)>,
    pub(crate) merge_loaded_baseline: Option<String>,
    pub(crate) yaml_dirty: bool,
    pub(crate) merge_dirty: bool,
    pub(crate) yaml_token: RopeSnapshotToken,
    pub(crate) merge_token: RopeSnapshotToken,
    pub(crate) last_auto_generated_id: Option<String>,
    editor_subscriptions: Vec<Subscription>,
}

impl MainView {
    pub(crate) fn ensure_inline_editor_dirty_subscriptions(&mut self, cx: &mut Context<Self>) {
        if !self.profiles_page.editor_subscriptions.is_empty() {
            return;
        }
        let yaml_change = cx.subscribe(
            &self.yaml_editor,
            |this, _editor, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let was_dirty = this.profiles_page.yaml_dirty;
                    this.refresh_inline_yaml_dirty(cx);
                    if this.profiles_page.yaml_dirty != was_dirty {
                        cx.notify();
                    }
                }
            },
        );
        let yaml_observe = cx.observe(&self.yaml_editor, |this, editor, cx| {
            let token = RopeSnapshotToken::from_editor(editor.read(cx));
            if token != this.profiles_page.yaml_token {
                let was_dirty = this.profiles_page.yaml_dirty;
                this.refresh_inline_yaml_dirty(cx);
                if this.profiles_page.yaml_dirty != was_dirty {
                    cx.notify();
                }
            }
        });
        let merge_change = cx.subscribe(
            &self.merge_editor,
            |this, _editor, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let was_dirty = this.profiles_page.merge_dirty;
                    this.refresh_inline_merge_dirty(cx);
                    if this.profiles_page.merge_dirty != was_dirty {
                        cx.notify();
                    }
                }
            },
        );
        let merge_observe = cx.observe(&self.merge_editor, |this, editor, cx| {
            let token = RopeSnapshotToken::from_editor(editor.read(cx));
            if token != this.profiles_page.merge_token {
                let was_dirty = this.profiles_page.merge_dirty;
                this.refresh_inline_merge_dirty(cx);
                if this.profiles_page.merge_dirty != was_dirty {
                    cx.notify();
                }
            }
        });
        self.profiles_page.editor_subscriptions =
            vec![yaml_change, yaml_observe, merge_change, merge_observe];
    }

    pub(crate) fn refresh_inline_yaml_dirty(&mut self, cx: &App) {
        let editor = self.yaml_editor.read(cx);
        self.profiles_page.yaml_token = RopeSnapshotToken::from_editor(editor);
        self.profiles_page.yaml_dirty = self.sheet_state.read(cx).pending_yaml.is_none()
            && self
                .profiles_page
                .yaml_loaded_baseline
                .as_ref()
                .is_some_and(|(_, baseline)| editor_differs_from_baseline(editor, baseline));
    }

    pub(crate) fn refresh_inline_merge_dirty(&mut self, cx: &App) {
        let editor = self.merge_editor.read(cx);
        self.profiles_page.merge_token = RopeSnapshotToken::from_editor(editor);
        self.profiles_page.merge_dirty = !self.sheet_state.read(cx).pending_merge
            && self
                .profiles_page
                .merge_loaded_baseline
                .as_ref()
                .is_some_and(|baseline| editor_differs_from_baseline(editor, baseline));
    }

    pub(crate) fn reset_inline_yaml_baseline(&mut self) {
        self.profiles_page.yaml_loaded_baseline = None;
        self.profiles_page.yaml_dirty = false;
    }

    pub(crate) fn reset_inline_merge_baseline(&mut self) {
        self.profiles_page.merge_loaded_baseline = None;
        self.profiles_page.merge_dirty = false;
    }

    /// 离开当前内联编辑器前，按 `(target/profile_id, editor_kind)` 保留脏草稿，
    /// 防止切项或点击「← 返回」静默丢失未保存编辑。
    pub(crate) fn stash_active_editor_draft(&mut self, cx: &App) {
        if let Some(editor) = &self.script_editor {
            let state = editor.read(cx);
            if state.loaded {
                let key = ProfileDraftKey::Script(state.scope.clone());
                let content = state.source.read(cx).value().to_string();
                if content != state.baseline {
                    self.profiles_page.drafts.insert(
                        key,
                        ProfileEditorDraft {
                            content,
                            baseline: state.baseline.clone(),
                        },
                    );
                } else {
                    self.profiles_page.drafts.remove(&key);
                }
            }
        }
        if matches!(
            (&self.profiles_page.target, self.profiles_page.subview),
            (
                Some(ProfileInspectTarget::Profile(_)),
                ProfileDetailSubview::Yaml
            )
        ) && self.sheet_state.read(cx).pending_yaml.is_none()
            && let Some((id, baseline)) = self.profiles_page.yaml_loaded_baseline.clone()
        {
            let key = ProfileDraftKey::Yaml(id);
            let editor = self.yaml_editor.read(cx);
            if editor_differs_from_baseline(editor, &baseline) {
                let content = editor.value().to_string();
                self.profiles_page
                    .drafts
                    .insert(key, ProfileEditorDraft { content, baseline });
            } else {
                self.profiles_page.drafts.remove(&key);
            }
        }
        if matches!(
            self.profiles_page.target,
            Some(ProfileInspectTarget::GlobalMerge)
        ) && !self.sheet_state.read(cx).pending_merge
            && let Some(baseline) = self.profiles_page.merge_loaded_baseline.clone()
        {
            let key = ProfileDraftKey::GlobalMerge;
            let editor = self.merge_editor.read(cx);
            if editor_differs_from_baseline(editor, &baseline) {
                let content = editor.value().to_string();
                self.profiles_page
                    .drafts
                    .insert(key, ProfileEditorDraft { content, baseline });
            } else {
                self.profiles_page.drafts.remove(&key);
            }
        }
    }

    pub(crate) fn is_inline_yaml_dirty(&self, id: &ProfileId, cx: &App) -> bool {
        if self.sheet_state.read(cx).pending_yaml.is_some() {
            return false;
        }
        self.profiles_page.yaml_dirty
            && self
                .profiles_page
                .yaml_loaded_baseline
                .as_ref()
                .is_some_and(|(loaded_id, _)| loaded_id == id)
    }

    pub(crate) fn is_inline_merge_dirty(&self, cx: &App) -> bool {
        if self.sheet_state.read(cx).pending_merge {
            return false;
        }
        self.profiles_page.merge_dirty && self.profiles_page.merge_loaded_baseline.is_some()
    }

    pub fn discard_inline_draft(
        &mut self,
        key: ProfileDraftKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.profiles_page.drafts.remove(&key);
        match key {
            ProfileDraftKey::Yaml(id) => {
                self.reset_inline_yaml_baseline();
                self.reload_inline_yaml(id, window, cx);
            }
            ProfileDraftKey::GlobalMerge => {
                self.reset_inline_merge_baseline();
                self.reload_inline_merge(window, cx);
            }
            ProfileDraftKey::Script(scope) => {
                self.reload_inline_script(scope, window, cx);
            }
        }
    }

    pub(crate) fn clear_inline_profile_editors(&mut self, cx: &mut Context<Self>) {
        self.stash_active_editor_draft(cx);
        self.script_editor = None;
        self.reset_inline_yaml_baseline();
        self.reset_inline_merge_baseline();
        self.sheet_state.update(cx, |state, cx| {
            *state = SheetState::default();
            cx.notify();
        });
    }

    /// 选中普通配置并在右侧打开其默认概览态（不展示源码）。
    pub fn select_profile_inspect(&mut self, id: ProfileId, cx: &mut Context<Self>) {
        let same_overview = matches!(
            (&self.profiles_page.target, self.profiles_page.subview),
            (Some(ProfileInspectTarget::Profile(current)), ProfileDetailSubview::Overview)
                if current == &id
        );
        if same_overview {
            return;
        }
        self.clear_inline_profile_editors(cx);
        self.profiles_page.target = Some(ProfileInspectTarget::Profile(id));
        self.profiles_page.subview = ProfileDetailSubview::Overview;
        cx.notify();
    }

    /// 从右侧钻入子视图（YAML / 配置脚本 / 合并预览）返回当前配置概览态。
    pub fn return_to_profile_overview(&mut self, cx: &mut Context<Self>) {
        self.clear_inline_profile_editors(cx);
        self.profiles_page.subview = ProfileDetailSubview::Overview;
        cx.notify();
    }
}

pub(super) fn global_merge_enabled(view: &MainView) -> Option<bool> {
    view.state.merge_config_enabled()
}

fn global_merge_active(view: &MainView) -> bool {
    global_merge_enabled(view) == Some(true)
}

fn resolve_inspect_target(view: &MainView) -> (Option<ProfileInspectTarget>, ProfileDetailSubview) {
    match &view.profiles_page.target {
        Some(
            target @ (ProfileInspectTarget::GlobalMerge
            | ProfileInspectTarget::GlobalScript
            | ProfileInspectTarget::RuntimeConfig),
        ) => (Some(target.clone()), ProfileDetailSubview::Overview),
        Some(ProfileInspectTarget::Profile(id))
            if view.state.profiles.iter().any(|profile| &profile.id == id) =>
        {
            (
                Some(ProfileInspectTarget::Profile(id.clone())),
                view.profiles_page.subview,
            )
        }
        _ => {
            let fallback = view
                .state
                .selected_profile
                .as_ref()
                .filter(|id| view.state.profiles.iter().any(|p| &p.id == *id))
                .cloned()
                .or_else(|| view.state.profiles.first().map(|p| p.id.clone()))
                .map(ProfileInspectTarget::Profile);
            (fallback, ProfileDetailSubview::Overview)
        }
    }
}

fn status_label_and_color(lang: Lang, enabled: bool, cx: &App) -> (&'static str, Hsla) {
    if enabled {
        (tr(lang, "profiles.status.enabled"), cx.theme().success)
    } else {
        (
            tr(lang, "profiles.status.disabled"),
            cx.theme().muted_foreground,
        )
    }
}

fn format_profile_last_error(lang: Lang, error: &str) -> &str {
    if error.trim() == "profile YAML root must be a mapping" {
        tr(lang, "profiles.error.yaml_not_mapping")
    } else {
        error
    }
}

pub fn render(view: &MainView, window: &mut Window, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let dark = cx.theme().is_dark();
    let hairline = cx.theme().border.opacity(if dark { 0.85 } else { 0.9 });
    let refreshing = view.is_pending(&["profiles"]);
    let sidebar_width = if view.sidebar_collapsed() {
        metrics::SIDEBAR_COLLAPSED_WIDTH
    } else {
        metrics::SIDEBAR_EXPANDED_WIDTH
    };
    let chrome_inset = metrics::WINDOW_INSET + 2.;
    let content_width = f32::from(window.bounds().size.width) - sidebar_width - chrome_inset;
    let narrow = content_width < NARROW_BREAKPOINT;
    let detail_width = if narrow {
        content_width
    } else {
        (content_width - MASTER_PANE_WIDTH).max(0.)
    };
    let (resolved_target, subview) = resolve_inspect_target(view);

    let topbar = full_bleed_topbar("profiles-topbar", hairline).child(
        PageHeader::new(tr(lang, "profiles.title"))
            .title_suffix(
                tag_pill(view.state.profiles.len().to_string(), false, cx)
                    .font_features(appearance::tabular_nums()),
            )
            .child(crate::kubai_icons::attach_kubai_button_icon(
                Button::new("open-import-dialog")
                    .debug_selector(|| "open-import-dialog".into())
                    .small()
                    .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                    .primary()
                    .on_click(
                        cx.listener(|this, _, window, cx| this.open_import_dialog(window, cx)),
                    ),
                view.kubai_icons.clone(),
                crate::kubai_icons::KubaiIconSlot::Toolbar(
                    crate::kubai_icons::ToolbarIconSlot::ProfilesImport,
                ),
                crate::kubai_icons::KubaiLineIcon::Plus,
                px(14.),
                Some(tr(lang, "profiles.import").into()),
                false,
                false,
            ))
            .child(crate::kubai_icons::attach_kubai_button_icon(
                Button::new("refresh-profiles")
                    .debug_selector(|| "refresh-profiles".into())
                    .accessibility_label(tr(lang, "common.refresh"))
                    .tooltip(tr(lang, "common.refresh"))
                    .small()
                    .w(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                    .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                    .ghost()
                    .on_click(
                        cx.listener(|this, _, _, cx| this.dispatch(UiAction::RefreshProfiles, cx)),
                    ),
                view.kubai_icons.clone(),
                crate::kubai_icons::KubaiIconSlot::Toolbar(
                    crate::kubai_icons::ToolbarIconSlot::ProfilesRefresh,
                ),
                crate::kubai_icons::KubaiLineIcon::RotateCw,
                px(14.),
                None,
                false,
                refreshing,
            )),
    );

    let detail_pane = render_detail_pane(
        view,
        resolved_target.as_ref(),
        subview,
        detail_width,
        hairline,
        cx,
    );

    let body = if narrow {
        v_flex()
            .debug_selector(|| "profiles-main-split".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .child(render_narrow_selector(
                view,
                resolved_target.as_ref(),
                hairline,
                cx,
            ))
            .child(detail_pane)
            .into_any_element()
    } else {
        h_flex()
            .debug_selector(|| "profiles-main-split".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .items_stretch()
            .child(render_master_pane(
                view,
                resolved_target.as_ref(),
                hairline,
                cx,
            ))
            .child(detail_pane)
            .into_any_element()
    };

    let footer = render_active_chain_footer(view, resolved_target.as_ref(), subview, hairline, cx);

    v_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(topbar)
        .child(body)
        .child(footer)
        .into_any_element()
}

fn render_master_pane(
    view: &MainView,
    resolved_target: Option<&ProfileInspectTarget>,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let refreshing = view.is_pending(&["profiles"]);
    let mut rows = v_flex().w_full();

    if view.state.profiles.is_empty() {
        rows = rows.child(if refreshing {
            div()
                .p_3()
                .child(super::skeleton_rows(3))
                .into_any_element()
        } else {
            div()
                .px_4()
                .py_6()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(tr(lang, "profiles.empty.title"))
                .into_any_element()
        });
    } else {
        for profile in &view.state.profiles {
            let id = profile.id.clone();
            let is_active = view.state.selected_profile.as_ref() == Some(&id);
            let is_inspected =
                matches!(resolved_target, Some(ProfileInspectTarget::Profile(sel)) if sel == &id);
            let remote = matches!(profile.source, ProfileSource::Remote { .. });
            let source_label = tr(
                lang,
                if remote {
                    "profiles.source.remote"
                } else {
                    "profiles.source.local"
                },
            );
            let script_on = view
                .profiles_page
                .script_enabled
                .get(&Some(id.clone()))
                .copied()
                .unwrap_or(false);
            let updated_text = format::updated_at(lang, profile.updated_at);
            let selector = format!("profile-row-{}", id.as_str());

            rows = rows.child(
                div()
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector.clone())
                    .relative()
                    .w_full()
                    .px(px(14.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(hairline.opacity(0.55))
                    .cursor_pointer()
                    .when(is_inspected, |row| row.bg(cx.theme().list_active))
                    .when(!is_inspected, |row| {
                        row.hover(|style| style.bg(cx.theme().list_hover))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_profile_inspect(id.clone(), cx);
                    }))
                    .when(is_inspected, |row| {
                        row.child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(px(3.))
                                .bg(cx.theme().primary),
                        )
                    })
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap_1()
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_sm()
                                            .when(is_inspected, |title| title.font_semibold())
                                            .when(!is_inspected, |title| title.font_medium())
                                            .truncate()
                                            .text_color(if is_inspected {
                                                cx.theme().accent_foreground
                                            } else {
                                                cx.theme().foreground.opacity(0.9)
                                            })
                                            .child(profile.name.clone()),
                                    )
                                    .when(is_active, |line| {
                                        line.child(compact_active_badge(
                                            tr(lang, "profiles.in_use"),
                                            cx,
                                        ))
                                    }),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .gap_1p5()
                                    .flex_wrap()
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .font_features(appearance::tabular_nums())
                                    .child(source_label)
                                    .child("·")
                                    .child(updated_text)
                                    .when(script_on, |meta| meta.child(tag_pill("JS", true, cx)))
                                    .when(profile.consecutive_failures > 0, |meta| {
                                        meta.child(
                                            div().text_color(cx.theme().warning).child(format!(
                                                "!{}",
                                                profile.consecutive_failures
                                            )),
                                        )
                                    }),
                            ),
                    ),
            );
        }
    }

    let merge_status = status_label_and_color(lang, global_merge_active(view), cx);
    let global_script_status = status_label_and_color(
        lang,
        view.profiles_page.script_enabled.get(&None).copied() == Some(true),
        cx,
    );
    let merge_selected = matches!(resolved_target, Some(ProfileInspectTarget::GlobalMerge));
    let script_selected = matches!(resolved_target, Some(ProfileInspectTarget::GlobalScript));
    let runtime_selected = matches!(resolved_target, Some(ProfileInspectTarget::RuntimeConfig));
    let on_open_merge = cx.listener(|this, _, window, cx| this.open_inline_merge(window, cx));
    let on_open_global_script =
        cx.listener(|this, _, window, cx| this.open_inline_script(None, window, cx));
    let on_open_runtime = cx.listener(|this, _, window, cx| this.open_inline_runtime(window, cx));

    v_flex()
        .debug_selector(|| "profiles-master-pane".into())
        .w(px(MASTER_PANE_WIDTH))
        .flex_shrink_0()
        .h_full()
        .min_h_0()
        .border_r_1()
        .border_color(hairline)
        .child(
            master_section_header(
                "profiles-list-header",
                tr(lang, "profiles.section.list"),
                cx,
            )
            .border_b_1()
            .border_color(cx.theme().border),
        )
        .child(
            v_flex()
                .id("profiles-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .child(rows),
        )
        .child(
            v_flex()
                .debug_selector(|| "profiles-global-section".into())
                .w_full()
                .flex_shrink_0()
                .border_t_1()
                .border_color(hairline)
                .child(master_section_header(
                    "profiles-global-header",
                    tr(lang, "profiles.section.global"),
                    cx,
                ))
                .child(global_nav_row(
                    "profiles-nav-merge",
                    IconName::Settings2,
                    tr(lang, "profiles.global_merge"),
                    merge_status.0,
                    merge_status.1,
                    merge_selected,
                    hairline,
                    on_open_merge,
                    cx,
                ))
                .child(global_nav_row(
                    "profiles-nav-global-script",
                    IconName::SquareTerminal,
                    tr(lang, "profiles.global_script"),
                    global_script_status.0,
                    global_script_status.1,
                    script_selected,
                    hairline,
                    on_open_global_script,
                    cx,
                ))
                .child(global_nav_row(
                    "profiles-nav-runtime",
                    IconName::FileText,
                    tr(lang, "profiles.runtime_config"),
                    tr(lang, "profiles.readonly"),
                    cx.theme().muted_foreground,
                    runtime_selected,
                    hairline,
                    on_open_runtime,
                    cx,
                )),
        )
        .into_any_element()
}

fn master_section_header(selector: &'static str, label: &'static str, cx: &App) -> Div {
    h_flex()
        .debug_selector(move || selector.into())
        .w_full()
        .h(px(32.))
        .flex_shrink_0()
        .items_center()
        .px(px(14.))
        .text_size(px(11.))
        .font_medium()
        .text_color(cx.theme().muted_foreground)
        .child(label)
}

#[allow(clippy::too_many_arguments)]
fn global_nav_row(
    id: &'static str,
    icon: IconName,
    label: &'static str,
    status_text: &'static str,
    status_color: Hsla,
    selected: bool,
    hairline: Hsla,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .relative()
        .w_full()
        .px(px(14.))
        .py(px(9.))
        .border_t_1()
        .border_color(hairline.opacity(0.45))
        .cursor_pointer()
        .when(selected, |row| row.bg(cx.theme().list_active))
        .when(!selected, |row| {
            row.hover(|style| style.bg(cx.theme().list_hover))
        })
        .on_click(on_click)
        .when(selected, |row| {
            row.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(3.))
                    .bg(cx.theme().primary),
            )
        })
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .child(Icon::new(icon).size(px(14.)).flex_shrink_0().text_color(
                            if selected {
                                cx.theme().primary
                            } else {
                                cx.theme().muted_foreground
                            },
                        ))
                        .child(
                            div()
                                .text_sm()
                                .when(selected, |title| title.font_semibold())
                                .when(!selected, |title| title.font_medium())
                                .text_color(if selected {
                                    cx.theme().accent_foreground
                                } else {
                                    cx.theme().foreground.opacity(0.9)
                                })
                                .truncate()
                                .child(label),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(11.))
                        .text_color(status_color)
                        .child(status_text),
                ),
        )
}

fn render_narrow_selector(
    view: &MainView,
    resolved_target: Option<&ProfileInspectTarget>,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let merge_selected = matches!(resolved_target, Some(ProfileInspectTarget::GlobalMerge));
    let script_selected = matches!(resolved_target, Some(ProfileInspectTarget::GlobalScript));
    let runtime_selected = matches!(resolved_target, Some(ProfileInspectTarget::RuntimeConfig));

    let mut strip = h_flex()
        .id("profiles-narrow-strip")
        .debug_selector(|| "profiles-master-pane".into())
        .w_full()
        .flex_shrink_0()
        .overflow_x_scroll()
        .px(px(16.))
        .py(px(8.))
        .gap_1p5()
        .items_center()
        .border_b_1()
        .border_color(hairline)
        .bg(cx.theme().group_box.opacity(0.65));

    for profile in &view.state.profiles {
        let id = profile.id.clone();
        let is_active = view.state.selected_profile.as_ref() == Some(&id);
        let is_inspected =
            matches!(resolved_target, Some(ProfileInspectTarget::Profile(sel)) if sel == &id);
        let selector = format!("profile-row-{}", id.as_str());
        let on_select =
            cx.listener(move |this, _, _, cx| this.select_profile_inspect(id.clone(), cx));
        strip = strip.child(narrow_chip(
            selector,
            profile.name.clone(),
            is_active,
            is_inspected,
            on_select,
            cx,
        ));
    }

    if !view.state.profiles.is_empty() {
        strip = strip.child(div().w(px(1.)).h(px(18.)).flex_shrink_0().bg(hairline));
    }

    let on_open_merge = cx.listener(|this, _, window, cx| this.open_inline_merge(window, cx));
    let on_open_global_script =
        cx.listener(|this, _, window, cx| this.open_inline_script(None, window, cx));
    let on_open_runtime = cx.listener(|this, _, window, cx| this.open_inline_runtime(window, cx));

    strip = strip
        .child(narrow_chip(
            "profiles-nav-merge".to_owned(),
            tr(lang, "profiles.global_merge").to_owned(),
            global_merge_active(view),
            merge_selected,
            on_open_merge,
            cx,
        ))
        .child(narrow_chip(
            "profiles-nav-global-script".to_owned(),
            tr(lang, "profiles.global_script").to_owned(),
            view.profiles_page.script_enabled.get(&None).copied() == Some(true),
            script_selected,
            on_open_global_script,
            cx,
        ))
        .child(narrow_chip(
            "profiles-nav-runtime".to_owned(),
            tr(lang, "profiles.runtime_config").to_owned(),
            false,
            runtime_selected,
            on_open_runtime,
            cx,
        ));

    strip.into_any_element()
}

fn narrow_chip(
    id: String,
    label: String,
    active_dot: bool,
    selected: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let selector = id.clone();
    h_flex()
        .id(SharedString::from(id))
        .debug_selector(move || selector.clone())
        .flex_shrink_0()
        .h(px(28.))
        .px_2p5()
        .gap_1p5()
        .items_center()
        .rounded(px(6.))
        .border_1()
        .cursor_pointer()
        .text_xs()
        .when(selected, |chip| {
            chip.bg(cx.theme().list_active)
                .border_color(cx.theme().list_active_border)
                .text_color(cx.theme().accent_foreground)
                .font_medium()
        })
        .when(!selected, |chip| {
            chip.bg(cx.theme().background)
                .border_color(cx.theme().border)
                .text_color(cx.theme().foreground)
                .hover(|style| style.bg(cx.theme().list_hover))
        })
        .on_click(on_click)
        .when(active_dot, |chip| {
            chip.child(div().size(px(6.)).rounded_full().bg(cx.theme().success))
        })
        .child(label)
}

fn render_detail_pane(
    view: &MainView,
    resolved_target: Option<&ProfileInspectTarget>,
    subview: ProfileDetailSubview,
    detail_width: f32,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let refreshing = view.is_pending(&["profiles"]);

    let inner = match resolved_target {
        Some(ProfileInspectTarget::GlobalMerge) => sheets::render_inline_merge(view, hairline, cx),
        Some(ProfileInspectTarget::GlobalScript) => {
            scripts::render_inline_script(view, None, detail_width, hairline, cx)
        }
        Some(ProfileInspectTarget::RuntimeConfig) => {
            sheets::render_inline_runtime(view, hairline, cx)
        }
        Some(ProfileInspectTarget::Profile(id)) => {
            if let Some((profile_index, profile)) = view
                .state
                .profiles
                .iter()
                .enumerate()
                .find(|(_, profile)| &profile.id == id)
            {
                match subview {
                    ProfileDetailSubview::Overview => {
                        render_profile_overview(view, profile_index, profile, hairline, cx)
                    }
                    ProfileDetailSubview::Yaml => {
                        sheets::render_inline_yaml(view, id, hairline, cx)
                    }
                    ProfileDetailSubview::Script => {
                        scripts::render_inline_script(view, Some(id), detail_width, hairline, cx)
                    }
                    ProfileDetailSubview::Merged => {
                        sheets::render_inline_merged(view, id, hairline, cx)
                    }
                }
            } else {
                render_empty_detail(lang, refreshing, cx)
            }
        }
        None => render_empty_detail(lang, refreshing, cx),
    };

    v_flex()
        .debug_selector(|| "profiles-detail-pane".into())
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .child(inner)
        .into_any_element()
}

fn render_empty_detail(lang: Lang, refreshing: bool, cx: &mut Context<MainView>) -> AnyElement {
    v_flex()
        .debug_selector(|| "profiles-empty-state".into())
        .flex_1()
        .min_h_0()
        .items_center()
        .justify_center()
        .p_6()
        .child(if refreshing {
            super::skeleton_rows(3).into_any_element()
        } else {
            super::EmptyState::new(
                IconName::File,
                tr(lang, "profiles.empty.title"),
                tr(lang, "profiles.empty.desc"),
            )
            .action(
                Button::new("empty-import")
                    .debug_selector(|| "empty-import".into())
                    .label(tr(lang, "profiles.import"))
                    .small()
                    .h(px(metrics::COMPACT_CONTROL))
                    .primary()
                    .on_click(
                        cx.listener(|this, _, window, cx| this.open_import_dialog(window, cx)),
                    ),
            )
            .into_any_element()
        })
        .into_any_element()
}

fn render_profile_overview(
    view: &MainView,
    profile_index: usize,
    profile: &Profile,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let id = profile.id.clone();
    let is_active = view.state.selected_profile.as_ref() == Some(&id);
    let remote = matches!(profile.source, ProfileSource::Remote { .. });
    let source_badge = tr(
        lang,
        if remote {
            "profiles.source.remote_sub"
        } else {
            "profiles.source.local_cfg"
        },
    );
    let mono = cx.theme().mono_font_family.clone();
    let can_up = profile_index > 0;
    let can_down = profile_index + 1 < view.state.profiles.len();
    let write_pending = view.is_pending(&["profile_write"]);

    let nameplate = v_flex()
        .debug_selector(|| "profiles-overview-nameplate".into())
        .w_full()
        .flex_shrink_0()
        .px(px(20.))
        .py(px(16.))
        .gap_3()
        .bg(cx.theme().group_box)
        .border_b_1()
        .border_color(hairline)
        .child(
            h_flex()
                .w_full()
                .gap_4()
                .items_center()
                .justify_between()
                .flex_wrap()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w(px(200.))
                        .items_center()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            div()
                                .text_lg()
                                .font_semibold()
                                .truncate()
                                .child(profile.name.clone()),
                        )
                        .when(is_active, |row| {
                            row.child(status_pill(
                                cx.theme().success,
                                tr(lang, "profiles.in_use"),
                                cx,
                            ))
                        })
                        .child(tag_pill(source_badge, is_active, cx)),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_2()
                        .items_center()
                        .flex_wrap()
                        .when(!is_active, |row| {
                            let select_id = id.clone();
                            row.child(
                                Button::new(format!("select-profile-{}", id.as_str()))
                                    .debug_selector(|| "select-profile-current".into())
                                    .label(tr(lang, "profiles.set_current"))
                                    .small()
                                    .h(px(metrics::COMPACT_CONTROL))
                                    .primary()
                                    .loading(write_pending)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.dispatch(
                                            UiAction::SelectProfile(select_id.clone()),
                                            cx,
                                        )
                                    })),
                            )
                        })
                        .when(remote, |row| {
                            let update_id = id.clone();
                            row.child(
                                Button::new(format!("update-profile-{}", id.as_str()))
                                    .debug_selector(|| "update-profile-now".into())
                                    .label(tr(lang, "common.update_now"))
                                    .small()
                                    .h(px(metrics::COMPACT_CONTROL))
                                    .outline()
                                    .loading(write_pending)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.dispatch(
                                            UiAction::UpdateRemoteProfile(update_id.clone()),
                                            cx,
                                        )
                                    })),
                            )
                        })
                        .child({
                            let details_profile = profile.clone();
                            Button::new("edit-profile-details")
                                .debug_selector(|| "edit-profile-details".into())
                                .label(tr(lang, "profiles.edit_details"))
                                .small()
                                .h(px(metrics::COMPACT_CONTROL))
                                .outline()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_profile_details(details_profile.clone(), window, cx);
                                }))
                        })
                        .when(can_up || can_down, |row| {
                            let entity = cx.entity().downgrade();
                            let move_id = id.clone();
                            row.child(
                                Button::new(format!("profile-order-{}", id.as_str()))
                                    .icon(IconName::Ellipsis)
                                    .small()
                                    .h(px(metrics::COMPACT_CONTROL))
                                    .ghost()
                                    .accessibility_label(tr(lang, "common.more"))
                                    .tooltip(tr(lang, "common.more"))
                                    .dropdown_menu(move |menu, _, _| {
                                        let up_entity = entity.clone();
                                        let up_id = move_id.clone();
                                        let down_entity = entity.clone();
                                        let down_id = move_id.clone();
                                        menu.when(can_up, |menu| {
                                            menu.item(
                                                PopupMenuItem::new(tr(lang, "profiles.move_up"))
                                                    .on_click(move |_, _, cx| {
                                                        let _ = up_entity.update(cx, |this, cx| {
                                                            this.dispatch(
                                                                UiAction::MoveProfile {
                                                                    id: up_id.clone(),
                                                                    up: true,
                                                                },
                                                                cx,
                                                            )
                                                        });
                                                    }),
                                            )
                                        })
                                        .when(
                                            can_down,
                                            |menu| {
                                                menu.item(
                                                    PopupMenuItem::new(tr(
                                                        lang,
                                                        "profiles.move_down",
                                                    ))
                                                    .on_click(move |_, _, cx| {
                                                        let _ =
                                                            down_entity.update(cx, |this, cx| {
                                                                this.dispatch(
                                                                    UiAction::MoveProfile {
                                                                        id: down_id.clone(),
                                                                        up: false,
                                                                    },
                                                                    cx,
                                                                )
                                                            });
                                                    }),
                                                )
                                            },
                                        )
                                    }),
                            )
                        }),
                ),
        )
        .when(
            profile.consecutive_failures > 0 || profile.last_error.is_some(),
            |panel| {
                let mut notice = String::new();
                if profile.consecutive_failures > 0 {
                    notice.push_str(&format!(
                        "{} {}",
                        tr(lang, "profiles.policy.failures"),
                        profile.consecutive_failures
                    ));
                }
                if let Some(error) = &profile.last_error {
                    if !notice.is_empty() {
                        notice.push_str(" · ");
                    }
                    notice.push_str(format_profile_last_error(lang, error));
                }
                panel.child(div().text_xs().text_color(cx.theme().warning).child(notice))
            },
        );

    let script_state = view
        .profiles_page
        .script_enabled
        .get(&Some(id.clone()))
        .copied();
    let script_desc = match script_state {
        Some(true) => format!(
            "{} · {}",
            tr(lang, "profiles.status.enabled"),
            tr(lang, "profiles.action.script_edit")
        ),
        Some(false) => format!(
            "{} · {}",
            tr(lang, "profiles.status.disabled"),
            tr(lang, "profiles.action.script_edit")
        ),
        None => tr(lang, "profiles.action.yaml_desc").to_owned(),
    };
    let script_desc_color = if script_state == Some(true) {
        cx.theme().success
    } else {
        cx.theme().muted_foreground
    };

    let yaml_id = id.clone();
    let script_id = id.clone();
    let merged_id = id.clone();
    let on_open_yaml = cx.listener(move |this, _, window, cx| {
        this.open_inline_yaml(yaml_id.clone(), window, cx);
    });
    let on_open_script = cx.listener(move |this, _, window, cx| {
        this.open_inline_script(Some(script_id.clone()), window, cx);
    });
    let on_open_merged = cx.listener(move |this, _, window, cx| {
        this.open_inline_merged(merged_id.clone(), window, cx);
    });
    let action_band = h_flex()
        .debug_selector(|| "profiles-action-band".into())
        .w_full()
        .flex_shrink_0()
        .items_stretch()
        .border_b_1()
        .border_color(hairline)
        .child(action_cell(
            "profile-action-yaml",
            IconName::FileText,
            tr(lang, "profiles.action.yaml_title"),
            tr(lang, "profiles.action.yaml_desc").to_owned(),
            cx.theme().muted_foreground,
            true,
            hairline,
            on_open_yaml,
            cx,
        ))
        .child(action_cell(
            "profile-action-script",
            IconName::SquareTerminal,
            tr(lang, "profiles.action.script_title"),
            script_desc,
            script_desc_color,
            true,
            hairline,
            on_open_script,
            cx,
        ))
        .child(action_cell(
            "profile-action-merged",
            IconName::Eye,
            tr(lang, "profiles.action.merged_title"),
            tr(lang, "profiles.action.merged_desc").to_owned(),
            cx.theme().muted_foreground,
            false,
            hairline,
            on_open_merged,
            cx,
        ));

    let (source_element, source_action) = match &profile.source {
        ProfileSource::Remote { url } => {
            let source_display = match &profile.user_agent {
                Some(ua) if !ua.trim().is_empty() => format!("{url} (UA: {ua})"),
                _ => url.clone(),
            };
            let source_tip = source_display.clone();
            let copy_url = url.clone();
            let value = div()
                .id(SharedString::from(format!(
                    "profile-source-{}",
                    id.as_str()
                )))
                .debug_selector(|| "profile-source-value".into())
                .min_w_0()
                .max_w(px(210.))
                .text_sm()
                .truncate()
                .text_right()
                .text_color(cx.theme().muted_foreground)
                .tooltip(move |window, cx| Tooltip::new(source_tip.clone()).build(window, cx))
                .child(source_display)
                .into_any_element();
            let copy_button = Button::new(format!("copy-profile-source-{}", id.as_str()))
                .debug_selector(|| "copy-profile-source".into())
                .icon(IconName::Copy)
                .small()
                .w(px(metrics::COMPACT_CONTROL))
                .h(px(metrics::COMPACT_CONTROL))
                .outline()
                .accessibility_label(tr(lang, "common.copy"))
                .tooltip(tr(lang, "common.copy"))
                .on_click(move |_, window, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_url.clone()));
                    window.push_notification(Notification::success(tr(lang, "common.copied")), cx);
                })
                .into_any_element();
            (value, Some(copy_button))
        }
        ProfileSource::Local => (
            div()
                .debug_selector(|| "profile-source-value".into())
                .min_w_0()
                .truncate()
                .text_right()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(tr(lang, "profiles.source.local_cfg"))
                .into_any_element(),
            None,
        ),
    };
    let updated_value = format::updated_at(lang, profile.updated_at);
    let next_update_value = profile
        .next_update_at
        .filter(|&next| {
            remote && matches!(profile.update_policy, UpdatePolicy::Interval { .. }) && next > 0
        })
        .map(|next| format::updated_at(lang, next));
    let interval_value = match profile.update_policy {
        UpdatePolicy::Manual => tr(lang, "profiles.policy.manual").to_owned(),
        UpdatePolicy::Interval { seconds } => format::interval(lang, seconds),
    };
    let scale_value = if is_active {
        i18n::fmt(
            lang,
            "profiles.prop.scale_active",
            &[
                ("groups", &view.state.proxies.groups.len().to_string()),
                ("rules", &view.state.rules.len().to_string()),
                ("providers", &view.state.providers.len().to_string()),
            ],
        )
    } else if let Some((_, yaml)) = view
        .state
        .profile_yaml
        .as_ref()
        .filter(|(cached_id, _)| cached_id == &id)
    {
        i18n::fmt(
            lang,
            "profiles.prop.scale_yaml",
            &[
                ("lines", &yaml.lines().count().to_string()),
                ("bytes", &format::bytes(yaml.len() as u64)),
            ],
        )
    } else {
        tr(lang, "profiles.prop.scale_inactive").to_owned()
    };

    let interval_id = id.clone();
    let interval_name = profile.name.clone();
    let delete_id = id.clone();
    let delete_name = profile.name.clone();

    let properties = v_flex()
        .debug_selector(|| "profiles-property-list".into())
        .w_full()
        .px(px(20.))
        .py(px(8.))
        .child(property_row(
            "profile-prop-id",
            tr(lang, "profiles.prop.id"),
            div()
                .min_w_0()
                .truncate()
                .text_right()
                .text_xs()
                .font_family(mono)
                .text_color(cx.theme().muted_foreground)
                .child(id.as_str().to_owned())
                .into_any_element(),
            None,
            hairline,
            cx,
        ))
        .child(property_row(
            "profile-prop-source",
            tr(lang, "profiles.prop.source"),
            source_element,
            source_action,
            hairline,
            cx,
        ))
        .child(property_row(
            "profile-prop-updated",
            tr(lang, "profiles.updated_at"),
            div()
                .min_w_0()
                .truncate()
                .text_right()
                .text_sm()
                .font_features(appearance::tabular_nums())
                .text_color(cx.theme().muted_foreground)
                .child(updated_value)
                .into_any_element(),
            None,
            hairline,
            cx,
        ))
        .when_some(next_update_value, |list, next_value| {
            list.child(property_row(
                "profile-prop-next-update",
                tr(lang, "profiles.next_update"),
                div()
                    .min_w_0()
                    .truncate()
                    .text_right()
                    .text_sm()
                    .font_features(appearance::tabular_nums())
                    .text_color(cx.theme().muted_foreground)
                    .child(next_value)
                    .into_any_element(),
                None,
                hairline,
                cx,
            ))
        })
        .child(property_row(
            "profile-prop-interval",
            tr(lang, "profiles.prop.interval"),
            div()
                .min_w_0()
                .truncate()
                .text_right()
                .text_sm()
                .font_features(appearance::tabular_nums())
                .text_color(cx.theme().muted_foreground)
                .child(interval_value)
                .into_any_element(),
            remote.then(|| {
                Button::new("profile-set-interval")
                    .debug_selector(|| "profile-set-interval".into())
                    .label(tr(lang, "profiles.prop.change_interval"))
                    .xsmall()
                    .outline()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_interval_dialog(
                            interval_id.clone(),
                            interval_name.clone(),
                            window,
                            cx,
                        );
                    }))
                    .into_any_element()
            }),
            hairline,
            cx,
        ))
        .child(property_row(
            "profile-prop-scale",
            tr(lang, "profiles.prop.scale"),
            div()
                .min_w_0()
                .truncate()
                .text_right()
                .text_sm()
                .font_features(appearance::tabular_nums())
                .text_color(cx.theme().muted_foreground)
                .child(scale_value)
                .into_any_element(),
            None,
            hairline,
            cx,
        ))
        .child(
            h_flex()
                .w_full()
                .py(px(14.))
                .gap_4()
                .items_center()
                .justify_between()
                .flex_wrap()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(180.))
                        .gap(px(2.))
                        .child(
                            div()
                                .text_sm()
                                .font_medium()
                                .text_color(cx.theme().danger)
                                .child(tr(lang, "profiles.prop.danger")),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(
                                    lang,
                                    if is_active {
                                        "profiles.delete_active_guard"
                                    } else {
                                        "profiles.delete_hint"
                                    },
                                )),
                        ),
                )
                .child(
                    Button::new(format!("delete-profile-{}", id.as_str()))
                        .debug_selector(|| "delete-profile-button".into())
                        .label(tr(lang, "common.delete"))
                        .small()
                        .h(px(metrics::COMPACT_CONTROL))
                        .danger()
                        .disabled(is_active)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.confirm_delete_profile(
                                delete_id.clone(),
                                delete_name.clone(),
                                window,
                                cx,
                            );
                        })),
                ),
        );

    v_flex()
        .id("profiles-detail-body")
        .debug_selector(|| "profiles-overview".into())
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scrollbar()
        .child(nameplate)
        .child(action_band)
        .child(properties)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn action_cell(
    id: &'static str,
    icon: IconName,
    title: &'static str,
    subtitle: String,
    subtitle_color: Hsla,
    right_border: bool,
    hairline: Hsla,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .flex_1()
        .min_w_0()
        .px(px(16.))
        .py(px(14.))
        .when(right_border, |cell| {
            cell.border_r_1().border_color(hairline)
        })
        .cursor_pointer()
        .hover(|style| style.bg(cx.theme().list_hover))
        .on_click(on_click)
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap_1()
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            h_flex()
                                .min_w_0()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    Icon::new(icon)
                                        .size(px(14.))
                                        .flex_shrink_0()
                                        .text_color(cx.theme().primary),
                                )
                                .child(div().text_sm().font_medium().truncate().child(title)),
                        )
                        .child(
                            Icon::new(IconName::ChevronRight)
                                .size(px(13.))
                                .flex_shrink_0()
                                .text_color(cx.theme().muted_foreground),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .truncate()
                        .text_color(subtitle_color)
                        .child(subtitle),
                ),
        )
}

fn property_row(
    selector: &'static str,
    label: &'static str,
    value: AnyElement,
    action: Option<AnyElement>,
    hairline: Hsla,
    cx: &App,
) -> impl IntoElement {
    h_flex()
        .debug_selector(move || selector.into())
        .w_full()
        .min_h(px(48.))
        .py(px(14.))
        .gap_4()
        .items_center()
        .justify_between()
        .border_b_1()
        .border_color(hairline.opacity(0.65))
        .child(
            div()
                .min_w(px(120.))
                .flex_shrink_0()
                .text_sm()
                .font_medium()
                .text_color(cx.theme().foreground)
                .child(label),
        )
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .justify_end()
                .gap_2()
                .child(value)
                .when_some(action, |row, button| row.child(button)),
        )
}

fn render_active_chain_footer(
    view: &MainView,
    resolved_target: Option<&ProfileInspectTarget>,
    subview: ProfileDetailSubview,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let active_profile = view
        .state
        .selected_profile
        .as_ref()
        .and_then(|id| view.state.profiles.iter().find(|p| &p.id == id));
    let active_id = active_profile.map(|profile| profile.id.clone());
    let active_name = active_profile
        .map(|profile| profile.name.clone())
        .unwrap_or_else(|| tr(lang, "profiles.chain.no_profile").to_owned());
    let profile_script_state = active_id.as_ref().and_then(|id| {
        view.profiles_page
            .script_enabled
            .get(&Some(id.clone()))
            .copied()
    });
    let profile_script_label = match profile_script_state {
        Some(false) => tr(lang, "profiles.chain.no_profile_script"),
        _ => tr(lang, "profiles.script"),
    };
    let global_script_enabled = view.profiles_page.script_enabled.get(&None).copied() == Some(true);
    let viewing_global_script = matches!(resolved_target, Some(ProfileInspectTarget::GlobalScript));
    let show_global_script_node = global_script_enabled || viewing_global_script;

    let viewing_active_overview = active_id.as_ref().is_some_and(|id| {
        matches!(resolved_target, Some(ProfileInspectTarget::Profile(sel)) if sel == id)
            && subview == ProfileDetailSubview::Overview
    });
    let viewing_merge = matches!(resolved_target, Some(ProfileInspectTarget::GlobalMerge));
    let viewing_active_script = active_id.as_ref().is_some_and(|id| {
        matches!(resolved_target, Some(ProfileInspectTarget::Profile(sel)) if sel == id)
            && subview == ProfileDetailSubview::Script
    });
    let viewing_runtime = matches!(resolved_target, Some(ProfileInspectTarget::RuntimeConfig));

    let (core_label, core_color) = match view.state.core_status {
        CoreStatus::Running => (tr(lang, "profiles.chain.core_loaded"), cx.theme().success),
        CoreStatus::Offline => (
            tr(lang, "profiles.chain.core_offline"),
            cx.theme().muted_foreground,
        ),
        CoreStatus::Unknown => (
            tr(lang, "profiles.chain.core_unknown"),
            cx.theme().muted_foreground,
        ),
    };

    let profile_click_id = active_id.clone();
    let script_click_id = active_id.clone();
    let on_chain_profile = cx.listener(move |this, _, _, cx| {
        if let Some(id) = profile_click_id.clone() {
            this.select_profile_inspect(id, cx);
        }
    });
    let on_chain_merge = cx.listener(|this, _, window, cx| this.open_inline_merge(window, cx));
    let on_chain_profile_script = cx.listener(move |this, _, window, cx| {
        if let Some(id) = script_click_id.clone() {
            this.open_inline_script(Some(id), window, cx);
        }
    });
    let on_chain_global_script =
        cx.listener(|this, _, window, cx| this.open_inline_script(None, window, cx));
    let on_chain_runtime = cx.listener(|this, _, window, cx| this.open_inline_runtime(window, cx));

    h_flex()
        .debug_selector(|| "profiles-active-chain".into())
        .w_full()
        .flex_shrink_0()
        .px(px(metrics::PAGE_INSET))
        .py(px(8.))
        .gap_3()
        .items_center()
        .justify_between()
        .flex_wrap()
        .border_t_1()
        .border_color(hairline)
        .rounded_b(px(metrics::CONTENT_RADIUS - 1.))
        .bg(cx.theme().group_box.opacity(0.65))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_1p5()
                .flex_wrap()
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(11.))
                        .font_medium()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(lang, "profiles.chain.label")),
                )
                .child(chain_node(
                    "chain-node-profile",
                    active_name,
                    active_id.is_some(),
                    viewing_active_overview,
                    active_id.is_some(),
                    on_chain_profile,
                    cx,
                ))
                .child(chain_arrow(cx))
                .child(chain_node(
                    "chain-node-merge",
                    tr(lang, "profiles.global_merge").to_owned(),
                    global_merge_active(view),
                    viewing_merge,
                    true,
                    on_chain_merge,
                    cx,
                ))
                .when(show_global_script_node, |row| {
                    row.child(chain_arrow(cx)).child(chain_node(
                        "chain-node-global-script",
                        tr(lang, "profiles.global_script").to_owned(),
                        global_script_enabled,
                        viewing_global_script,
                        true,
                        on_chain_global_script,
                        cx,
                    ))
                })
                .child(chain_arrow(cx))
                .child(chain_node(
                    "chain-node-profile-script",
                    profile_script_label.to_owned(),
                    profile_script_state == Some(true),
                    viewing_active_script,
                    active_id.is_some(),
                    on_chain_profile_script,
                    cx,
                ))
                .child(chain_arrow(cx))
                .child(chain_node(
                    "chain-node-runtime",
                    tr(lang, "profiles.runtime_config").to_owned(),
                    false,
                    viewing_runtime,
                    true,
                    on_chain_runtime,
                    cx,
                )),
        )
        .child(status_pill(core_color, core_label, cx))
        .into_any_element()
}

fn chain_arrow(cx: &App) -> impl IntoElement {
    Icon::new(IconName::ArrowRight)
        .size(px(11.))
        .flex_shrink_0()
        .text_color(cx.theme().muted_foreground.opacity(0.75))
}

fn chain_node(
    id: &'static str,
    label: String,
    active_dot: bool,
    highlighted: bool,
    enabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    h_flex()
        .id(id)
        .debug_selector(move || id.into())
        .flex_shrink_0()
        .h(px(24.))
        .px_2()
        .gap_1p5()
        .items_center()
        .rounded(px(5.))
        .border_1()
        .text_size(px(11.))
        .when(highlighted, |node| {
            node.bg(cx.theme().accent)
                .border_color(cx.theme().list_active_border)
                .text_color(cx.theme().accent_foreground)
                .font_medium()
        })
        .when(!highlighted, |node| {
            node.bg(cx.theme().background)
                .border_color(cx.theme().border)
                .text_color(if enabled {
                    cx.theme().foreground
                } else {
                    cx.theme().muted_foreground
                })
        })
        .when(enabled, |node| {
            node.cursor_pointer()
                .when(!highlighted, |node| {
                    node.hover(|style| style.bg(cx.theme().list_hover))
                })
                .on_click(on_click)
        })
        .when(active_dot, |node| {
            node.child(div().size(px(6.)).rounded_full().bg(cx.theme().success))
        })
        .child(label)
}

fn compact_active_badge(label: &'static str, cx: &App) -> impl IntoElement {
    let dark = cx.theme().is_dark();
    let color = cx.theme().success;
    h_flex()
        .flex_shrink_0()
        .gap_1()
        .px(px(6.))
        .h(px(18.))
        .items_center()
        .rounded_full()
        .bg(color.opacity(if dark { 0.14 } else { 0.09 }))
        .border_1()
        .border_color(color.opacity(if dark { 0.32 } else { 0.24 }))
        .text_size(px(10.))
        .font_medium()
        .text_color(color)
        .child(div().size(px(5.)).rounded_full().bg(color))
        .child(label)
}
