mod actions;
mod batch;
pub(crate) mod composer;
mod details;
pub(crate) mod nodepool;
pub(crate) mod pipeline_editor;
pub(crate) mod scripts;
mod sheets;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::fmt::Write as _;

use super::components::{PageHeader, full_bleed_topbar, status_pill, tag_pill};
use crate::appearance::{self, metrics};
use crate::pages::mitm::{MitmTab, routing::format_tap_dsl_rules};
use crate::tap::{TAP_PROXY_NAME, TAP_RETURN_LISTENER_NAME, TapUpstreamMode};
use crate::{
    domain::{
        Profile, ProfileId, ProfileSource, TAILSCALE_PROXY, TailscaleSettings, TapScopeMode,
        TapSessionStatus, UpdatePolicy,
    },
    format,
    i18n::{self, Lang, tr},
    ui::{CoreStatus, Page, UiAction},
    view::{MainView, SheetState},
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
    StyledExt as _, WindowExt as _,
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
const ACTION_BAND_SINGLE_ROW_MIN_WIDTH: f32 = 480.;

#[derive(Default)]
pub(crate) struct ImportDialogState {
    pub local: bool,
    pub pending: Option<u64>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProfileInspectTarget {
    Profile(ProfileId),
    GlobalMerge,
    GlobalScript,
    SystemInject,
    RuntimeConfig,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ProfilesSubTab {
    #[default]
    Config,
    NodePool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ProfileDetailSubview {
    #[default]
    Overview,
    Yaml,
    Merge,
    Script,
    Merged,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum ProfileDraftKey {
    Yaml(ProfileId),
    ProfileMerge(ProfileId),
    GlobalMerge,
    Script(Option<ProfileId>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileEditorDraft {
    pub content: String,
    pub baseline: String,
    pub revision: u64,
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
    pub sub_tab: ProfilesSubTab,
    pub(crate) batch: batch::SubscriptionBatch,
    pub node_pool: nodepool::NodePoolState,
    node_yaml_dialog: Option<WeakEntity<sheets::NodeYamlDialogState>>,
    pub target: Option<ProfileInspectTarget>,
    pub subview: ProfileDetailSubview,
    pub script_enabled: HashMap<Option<ProfileId>, bool>,
    pub drafts: HashMap<ProfileDraftKey, ProfileEditorDraft>,
    pub(crate) yaml_loaded_baseline: Option<(ProfileId, String)>,
    pub(crate) merge_loaded_baseline: Option<(Option<ProfileId>, String)>,
    pub(crate) yaml_dirty: bool,
    pub(crate) merge_dirty: bool,
    pub(crate) yaml_token: RopeSnapshotToken,
    pub(crate) merge_token: RopeSnapshotToken,
    pub(crate) merge_revision: u64,
    pub(crate) profile_merge_save_revisions: HashMap<u64, u64>,
    pub(crate) pipeline_editor_revisions: HashMap<Option<ProfileId>, String>,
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
        let next_token = RopeSnapshotToken::from_editor(editor);
        if next_token != self.profiles_page.merge_token {
            self.profiles_page.merge_token = next_token;
            self.profiles_page.merge_revision = self.profiles_page.merge_revision.wrapping_add(1);
        }
        let sheet = self.sheet_state.read(cx);
        let loading = sheet.pending_merge || sheet.pending_profile_merge.is_some();
        self.profiles_page.merge_dirty = !loading
            && self
                .profiles_page
                .merge_loaded_baseline
                .as_ref()
                .is_some_and(|(_, baseline)| editor_differs_from_baseline(editor, baseline));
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
                            revision: 0,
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
                self.profiles_page.drafts.insert(
                    key,
                    ProfileEditorDraft {
                        content,
                        baseline,
                        revision: 0,
                    },
                );
            } else {
                self.profiles_page.drafts.remove(&key);
            }
        }
        if matches!(
            self.profiles_page.target,
            Some(ProfileInspectTarget::GlobalMerge)
        ) && !self.sheet_state.read(cx).pending_merge
            && let Some((None, baseline)) = self.profiles_page.merge_loaded_baseline.clone()
        {
            let key = ProfileDraftKey::GlobalMerge;
            let editor = self.merge_editor.read(cx);
            if editor_differs_from_baseline(editor, &baseline) {
                let content = editor.value().to_string();
                let revision = self.profiles_page.merge_revision;
                self.profiles_page.drafts.insert(
                    key,
                    ProfileEditorDraft {
                        content,
                        baseline,
                        revision,
                    },
                );
            } else {
                self.profiles_page.drafts.remove(&key);
            }
        }
        if matches!(
            (&self.profiles_page.target, self.profiles_page.subview),
            (
                Some(ProfileInspectTarget::Profile(_)),
                ProfileDetailSubview::Merge
            )
        ) && self.sheet_state.read(cx).pending_profile_merge.is_none()
            && let Some((Some(id), baseline)) = self.profiles_page.merge_loaded_baseline.clone()
        {
            let key = ProfileDraftKey::ProfileMerge(id);
            let editor = self.merge_editor.read(cx);
            if editor_differs_from_baseline(editor, &baseline) {
                let content = editor.value().to_string();
                let revision = self.profiles_page.merge_revision;
                self.profiles_page.drafts.insert(
                    key,
                    ProfileEditorDraft {
                        content,
                        baseline,
                        revision,
                    },
                );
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
        self.profiles_page.merge_dirty
            && self
                .profiles_page
                .merge_loaded_baseline
                .as_ref()
                .is_some_and(|(scope, _)| scope.is_none())
    }

    pub(crate) fn is_inline_profile_merge_dirty(&self, id: &ProfileId, cx: &App) -> bool {
        if self.sheet_state.read(cx).pending_profile_merge.is_some() {
            return false;
        }
        self.profiles_page.merge_dirty
            && self
                .profiles_page
                .merge_loaded_baseline
                .as_ref()
                .is_some_and(|(scope, _)| scope.as_ref() == Some(id))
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
            ProfileDraftKey::ProfileMerge(id) => {
                self.reset_inline_merge_baseline();
                self.reload_inline_profile_merge(id, window, cx);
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

    /// 打开只读的「系统注入」DSL 详情视图（Tailscale / MitM Tap 运行时置顶注入）。
    pub fn open_inline_system_inject(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.profiles_page.target,
            Some(ProfileInspectTarget::SystemInject)
        ) {
            return;
        }
        self.clear_inline_profile_editors(cx);
        self.profiles_page.target = Some(ProfileInspectTarget::SystemInject);
        self.profiles_page.subview = ProfileDetailSubview::Overview;
        cx.notify();
    }

    /// 切换配置页顶栏 `[ 配置 | 节点池 ]` 分段标签，进入节点池时自动拉取最新节点清单。
    pub fn set_profiles_sub_tab(&mut self, tab: ProfilesSubTab, cx: &mut Context<Self>) {
        if self.profiles_page.sub_tab == tab {
            return;
        }
        if tab == ProfilesSubTab::NodePool {
            self.stash_active_editor_draft(cx);
        }
        self.profiles_page.sub_tab = tab;
        if tab == ProfilesSubTab::NodePool {
            self.dispatch(UiAction::ListRuleSets, cx);
            let include_hidden = self.state.nodes_include_hidden;
            self.dispatch(
                UiAction::ListNodes {
                    source: "all".into(),
                    include_hidden,
                    profile_id: None,
                },
                cx,
            );
        }
        cx.notify();
    }
}

pub(super) fn global_merge_enabled(view: &MainView) -> Option<bool> {
    view.state.merge_config_enabled()
}

pub(super) fn profile_merge_enabled(view: &MainView, id: &ProfileId) -> Option<bool> {
    view.state.profile_merge_enabled(id)
}

fn global_merge_active(view: &MainView) -> bool {
    global_merge_enabled(view) == Some(true)
}

fn resolve_inspect_target(view: &MainView) -> (Option<ProfileInspectTarget>, ProfileDetailSubview) {
    match &view.profiles_page.target {
        Some(
            target @ (ProfileInspectTarget::GlobalMerge
            | ProfileInspectTarget::GlobalScript
            | ProfileInspectTarget::SystemInject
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
    let sub_tab = view.profiles_page.sub_tab;

    let subtab_switcher = h_flex()
        .id("profiles-subtab-group")
        .debug_selector(|| "profiles-subtab-group".into())
        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(8.))
        .bg(cx.theme().muted)
        .border_1()
        .border_color(cx.theme().border)
        .children(
            [ProfilesSubTab::Config, ProfilesSubTab::NodePool].map(|tab| {
                let active = sub_tab == tab;
                let (id, label) = match tab {
                    ProfilesSubTab::Config => {
                        ("profiles-subtab-config", tr(lang, "profiles.subtab.config"))
                    }
                    ProfilesSubTab::NodePool => (
                        "profiles-subtab-nodepool",
                        tr(lang, "profiles.subtab.nodepool"),
                    ),
                };
                Button::new(id)
                    .debug_selector(move || id.into())
                    .ghost()
                    .xsmall()
                    .label(label)
                    .h_full()
                    .px_2p5()
                    .text_size(px(12.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(transparent_black())
                    .selected(active)
                    .cursor_pointer()
                    .when(!active, |button| {
                        button.text_color(cx.theme().muted_foreground)
                    })
                    .when(active, |button| {
                        button
                            .bg(cx.theme().group_box)
                            .text_color(cx.theme().accent_foreground)
                            .border_color(cx.theme().list_active_border.opacity(0.75))
                            .shadow(appearance::elevated_pill_shadows(cx))
                            .font_medium()
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_profiles_sub_tab(tab, cx);
                    }))
            }),
        );

    let header = PageHeader::new(tr(lang, "profiles.title")).title_suffix(subtab_switcher);
    let topbar = match sub_tab {
        ProfilesSubTab::Config => {
            let refreshing = view.is_pending(&["profiles"]);
            let batch = &view.profiles_page.batch;
            let enabled = !batch.running()
                && !view.is_pending(&["profile_write"])
                && view.state.connection_notice.is_none()
                && view
                    .state
                    .profiles
                    .iter()
                    .any(|p| matches!(p.source, ProfileSource::Remote { .. }));
            full_bleed_topbar("profiles-topbar", hairline).child(
                header
                    .child(
                        Button::new("update-all-subscriptions")
                            .debug_selector(|| "update-all-subscriptions".into())
                            .small()
                            .outline()
                            .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                            .px(px(10.))
                            .text_size(px(12.))
                            .label(batch.button_label(lang))
                            .disabled(!enabled)
                            .when(enabled, |b| b.cursor_pointer())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.update_all_subscriptions(window, cx);
                            })),
                    )
                    .child(crate::kubai_icons::attach_kubai_button_icon(
                        Button::new("refresh-profiles")
                            .debug_selector(|| "refresh-profiles".into())
                            .accessibility_label(tr(lang, "common.refresh"))
                            .tooltip(tr(lang, "common.refresh"))
                            .small()
                            .w(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                            .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                            .ghost()
                            .when(!refreshing, |b| b.cursor_pointer())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dispatch(UiAction::RefreshProfiles, cx)
                            })),
                        view.kubai_icons.clone(),
                        crate::kubai_icons::KubaiIconSlot::Toolbar(
                            crate::kubai_icons::ToolbarIconSlot::ProfilesRefresh,
                        ),
                        crate::kubai_icons::KubaiLineIcon::RotateCw,
                        px(14.),
                        None,
                        false,
                        refreshing,
                    ))
                    .child(crate::kubai_icons::attach_kubai_button_icon(
                        Button::new("open-import-dialog")
                            .debug_selector(|| "open-import-dialog".into())
                            .small()
                            .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                            .px(px(10.))
                            .text_size(px(12.))
                            .primary()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_import_dialog(window, cx)
                            })),
                        view.kubai_icons.clone(),
                        crate::kubai_icons::KubaiIconSlot::Toolbar(
                            crate::kubai_icons::ToolbarIconSlot::ProfilesImport,
                        ),
                        crate::kubai_icons::KubaiLineIcon::Plus,
                        px(14.),
                        Some(tr(lang, "profiles.import").into()),
                        false,
                        false,
                    )),
            )
        }
        ProfilesSubTab::NodePool => {
            let loading = view.state.nodes_loading;
            let progress = view.profiles_page.node_pool.delay_progress();
            full_bleed_topbar("profiles-topbar", hairline).child(
                header
                    .child(crate::kubai_icons::attach_kubai_button_icon(
                        Button::new("refresh-nodepool")
                            .debug_selector(|| "refresh-nodepool".into())
                            .accessibility_label(tr(lang, "common.refresh"))
                            .tooltip(tr(lang, "common.refresh"))
                            .small()
                            .w(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                            .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                            .ghost()
                            .when(!loading, |b| b.cursor_pointer())
                            .on_click(cx.listener(|this, _, _, cx| {
                                let include_hidden = this.state.nodes_include_hidden;
                                this.dispatch(
                                    UiAction::ListNodes {
                                        source: "all".into(),
                                        include_hidden,
                                        profile_id: None,
                                    },
                                    cx,
                                );
                            })),
                        view.kubai_icons.clone(),
                        crate::kubai_icons::KubaiIconSlot::Toolbar(
                            crate::kubai_icons::ToolbarIconSlot::ProfilesRefresh,
                        ),
                        crate::kubai_icons::KubaiLineIcon::RotateCw,
                        px(14.),
                        None,
                        false,
                        loading,
                    ))
                    .child(
                        Button::new("nodepool-batch-delay")
                            .debug_selector(|| "nodepool-batch-delay".into())
                            .small()
                            .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                            .px(px(10.))
                            .text_size(px(12.))
                            .outline()
                            .disabled(progress.is_some())
                            .when(progress.is_none(), |b| b.cursor_pointer())
                            .font_features(appearance::tabular_nums())
                            .label(match progress {
                                Some((done, total)) => {
                                    format!("{} {done}/{total}", tr(lang, "proxies.testing"))
                                }
                                None => tr(lang, "profiles.nodepool.batch_delay").to_owned(),
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                nodepool::trigger_batch_delay_test(this, window, cx);
                            })),
                    )
                    .child(crate::kubai_icons::attach_kubai_button_icon(
                        Button::new("nodepool-toggle-import")
                            .debug_selector(|| "nodepool-toggle-import".into())
                            .small()
                            .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                            .px(px(10.))
                            .text_size(px(12.))
                            .primary()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                nodepool::open_import_node_dialog(this, window, cx);
                            })),
                        view.kubai_icons.clone(),
                        crate::kubai_icons::KubaiIconSlot::Toolbar(
                            crate::kubai_icons::ToolbarIconSlot::ProfilesImport,
                        ),
                        crate::kubai_icons::KubaiLineIcon::Plus,
                        px(14.),
                        Some(tr(lang, "profiles.nodepool.import.button").into()),
                        false,
                        false,
                    )),
            )
        }
    };

    if sub_tab == ProfilesSubTab::NodePool {
        return v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(topbar)
            .child(nodepool::render_node_pool(view, window, hairline, cx))
            .into_any_element();
    }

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

fn subscription_time_left(lang: Lang, expires_at: i64, now: i64) -> String {
    let seconds = expires_at.saturating_sub(now);
    match seconds {
        ..=0 => tr(lang, "profiles.subscription.expired").into(),
        1..86400 => tr(lang, "profiles.subscription.under_day").into(),
        86400..172800 => tr(lang, "profiles.subscription.one_day").into(),
        _ => i18n::fmt(
            lang,
            "profiles.subscription.days",
            &[("days", &(seconds / 86400).to_string())],
        ),
    }
}

fn subscription_summary(profile: &Profile, lang: Lang, compact: bool, cx: &App) -> Option<Div> {
    let usage = profile.subscription;
    if !matches!(profile.source, ProfileSource::Remote { .. }) || usage.is_empty() {
        return None;
    }
    let now = chrono::Utc::now().timestamp();
    let quota = usage.total_bytes.filter(|&n| n > 0);
    let metered = usage.used_bytes.zip(quota);
    let summary = match (usage.used_bytes, quota) {
        (Some(used), Some(total)) => {
            let amounts = format!("{} / {}", format::bytes(used), format::bytes(total));
            Some(if compact {
                amounts
            } else {
                i18n::fmt(lang, "profiles.subscription.used", &[("amount", &amounts)])
            })
        }
        (Some(used), None) => Some(i18n::fmt(
            lang,
            "profiles.subscription.used",
            &[("amount", &format::bytes(used))],
        )),
        (None, Some(total)) => Some(i18n::fmt(
            lang,
            "profiles.subscription.total",
            &[("amount", &format::bytes(total))],
        )),
        (None, None) => None,
    };
    let expiry = usage.expires_at.map(|ts| {
        let label = subscription_time_left(lang, ts, now);
        let text = if compact {
            label
        } else {
            i18n::fmt(
                lang,
                "profiles.subscription.expiry",
                &[
                    ("date", &format::updated_at(lang, ts)),
                    ("remaining", &label),
                ],
            )
        };
        div()
            .when(ts <= now, |d| d.text_color(cx.theme().warning))
            .child(text)
    });
    let key = if compact {
        format!("profile-usage-{}", profile.id.as_str())
    } else {
        "profile-usage-detail".into()
    };
    let mut line = h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_x_2()
        .gap_y_1()
        .when_some(summary, |row, text| row.child(text));
    let mut detail = None;
    if compact {
        line = line.when_some(expiry, |row, item| row.child(item));
    } else {
        line = line.when_some(metered, |row, (used, total)| {
            row.child(i18n::fmt(
                lang,
                "profiles.subscription.remaining",
                &[("amount", &format::bytes(total.saturating_sub(used)))],
            ))
        });
        detail = expiry;
    }
    Some(
        v_flex()
            .debug_selector(move || key)
            .w_full()
            .min_w_0()
            .gap_1()
            .text_size(px(if compact { 11. } else { 12. }))
            .text_color(cx.theme().muted_foreground)
            .font_features(appearance::tabular_nums())
            .when(
                compact || usage.used_bytes.is_some() || quota.is_some(),
                |panel| panel.child(line),
            )
            .when_some(metered, |panel, (used, total)| {
                let ratio = (used as f64 / total as f64).min(1.0) as f32;
                let color = if used >= total {
                    cx.theme().warning
                } else {
                    cx.theme().primary
                };
                panel.child(
                    div()
                        .w_full()
                        .h(px(if compact { 3. } else { 5. }))
                        .rounded_full()
                        .bg(cx.theme().border)
                        .child(div().h_full().w(relative(ratio)).rounded_full().bg(color)),
                )
            })
            .when_some(detail, |panel, item| panel.child(item)),
    )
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
                .px(px(metrics::PAGE_INSET))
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
            let is_composed = profile.is_composed();
            let source_label = tr(
                lang,
                if is_composed {
                    "profiles.composed_badge"
                } else if remote {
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
                    .debug_selector(move || selector)
                    .relative()
                    .w_full()
                    .px(px(metrics::PAGE_INSET))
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
                                    .when_some(
                                        view.profiles_page.batch.label(&profile.id, lang),
                                        |meta, status| meta.child(tag_pill(status, false, cx)),
                                    )
                                    .when(script_on, |meta| meta.child(tag_pill("JS", true, cx)))
                                    .when(profile.consecutive_failures > 0, |meta| {
                                        meta.child(
                                            div().text_color(cx.theme().warning).child(format!(
                                                "!{}",
                                                profile.consecutive_failures
                                            )),
                                        )
                                    }),
                            )
                            .when_some(
                                subscription_summary(profile, lang, true, cx),
                                |row, usage| row.child(usage),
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
    let system_inject_selected =
        matches!(resolved_target, Some(ProfileInspectTarget::SystemInject));
    let runtime_selected = matches!(resolved_target, Some(ProfileInspectTarget::RuntimeConfig));
    let ts_enabled = view
        .state
        .tailscale_settings()
        .is_some_and(|settings| settings.enabled);
    let tap_running = view.state.tap_status.running;
    let (system_inject_status_text, system_inject_active) =
        system_inject_badge_summary(lang, ts_enabled, tap_running);
    let system_inject_status_color = if system_inject_active {
        cx.theme().success
    } else {
        cx.theme().muted_foreground
    };
    let on_open_merge = cx.listener(|this, _, window, cx| this.open_inline_merge(window, cx));
    let on_open_global_script =
        cx.listener(|this, _, window, cx| this.open_inline_script(None, window, cx));
    let on_open_system_inject = cx.listener(|this, _, _, cx| this.open_inline_system_inject(cx));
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
            .gap_1p5()
            .child(
                tag_pill(view.state.profiles.len().to_string(), false, cx)
                    .debug_selector(|| "profiles-list-count".into())
                    .font_features(appearance::tabular_nums()),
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
                    "profiles-nav-system-inject",
                    IconName::Network,
                    tr(lang, "profiles.system_inject.node"),
                    system_inject_status_text,
                    system_inject_status_color,
                    system_inject_selected,
                    hairline,
                    on_open_system_inject,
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
        .px(px(metrics::PAGE_INSET))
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
    status_text: impl Into<SharedString>,
    status_color: Hsla,
    selected: bool,
    hairline: Hsla,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let status_text = status_text.into();
    div()
        .id(id)
        .debug_selector(move || id.into())
        .relative()
        .w_full()
        .px(px(metrics::PAGE_INSET))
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
    let system_inject_selected =
        matches!(resolved_target, Some(ProfileInspectTarget::SystemInject));
    let runtime_selected = matches!(resolved_target, Some(ProfileInspectTarget::RuntimeConfig));
    let ts_enabled = view
        .state
        .tailscale_settings()
        .is_some_and(|settings| settings.enabled);
    let system_inject_active = ts_enabled || view.state.tap_status.running;

    let mut strip = h_flex()
        .id("profiles-narrow-strip")
        .debug_selector(|| "profiles-master-pane".into())
        .w_full()
        .flex_shrink_0()
        .overflow_x_scroll()
        .px(px(metrics::PAGE_INSET))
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
            match view.profiles_page.batch.label(&profile.id, lang) {
                Some(status) => format!("{} ({status})", profile.name),
                None => profile.name.clone(),
            },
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
    let on_open_system_inject = cx.listener(|this, _, _, cx| this.open_inline_system_inject(cx));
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
            "profiles-nav-system-inject".to_owned(),
            tr(lang, "profiles.system_inject.node").to_owned(),
            system_inject_active,
            system_inject_selected,
            on_open_system_inject,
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
        .debug_selector(move || selector)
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
        Some(ProfileInspectTarget::SystemInject) => render_inline_system_inject(view, hairline, cx),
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
                    ProfileDetailSubview::Overview => render_profile_overview(
                        view,
                        profile_index,
                        profile,
                        detail_width,
                        hairline,
                        cx,
                    ),
                    ProfileDetailSubview::Yaml => {
                        sheets::render_inline_yaml(view, id, hairline, cx)
                    }
                    ProfileDetailSubview::Merge => {
                        sheets::render_inline_profile_merge(view, id, hairline, cx)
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
        .px(px(metrics::PAGE_INSET))
        .py(px(16.))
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
                    .cursor_pointer()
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
    detail_width: f32,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let id = profile.id.clone();
    let is_active = view.state.selected_profile.as_ref() == Some(&id);
    let remote = matches!(profile.source, ProfileSource::Remote { .. });
    let is_composed = profile.is_composed();
    let mono = cx.theme().mono_font_family.clone();
    let can_up = profile_index > 0;
    let can_down = profile_index + 1 < view.state.profiles.len();
    let write_pending = view.is_pending(&["profile_write"]);

    let name_tip = profile.name.clone();
    let select_id = id.clone();
    let apply = tr(lang, "profiles.action.apply_changes");
    let select = if is_active {
        Button::new("apply-profile-changes")
            .debug_selector(|| "apply-profile-changes".into())
            .icon(IconName::Play)
            .w(px(metrics::TOOLBAR_CONTROL_HEIGHT))
            .ghost()
            .accessibility_label(apply)
            .tooltip(apply)
    } else {
        Button::new(format!("select-profile-{}", id.as_str()))
            .debug_selector(|| "select-profile-current".into())
            .label(tr(lang, "profiles.set_current"))
            .primary()
    }
    .small()
    .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
    .loading(write_pending)
    .when(!write_pending, |b| b.cursor_pointer())
    .on_click(cx.listener(move |this, _, _, cx| {
        this.dispatch(UiAction::SelectProfile(select_id.clone()), cx);
    }));

    let entity = cx.entity().downgrade();
    let menu_id = id.clone();
    let more = Button::new(format!("profile-order-{}", id.as_str()))
        .debug_selector(|| "profile-order-menu".into())
        .icon(IconName::Ellipsis)
        .small()
        .w(px(metrics::TOOLBAR_CONTROL_HEIGHT))
        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
        .ghost()
        .cursor_pointer()
        .accessibility_label(tr(lang, "common.more"))
        .tooltip(tr(lang, "common.more"))
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let edit_entity = entity.clone();
            let edit_id = menu_id.clone();
            let mut menu = menu.item(
                PopupMenuItem::new(tr(lang, "profiles.edit_details")).on_click(
                    move |_, window, cx| {
                        let _ = edit_entity.update(cx, |this, cx| {
                            if let Some(profile) =
                                this.state.profiles.iter().find(|p| p.id == edit_id)
                            {
                                this.open_profile_details(profile.clone(), window, cx);
                            }
                        });
                    },
                ),
            );
            if can_up || can_down {
                menu = menu.separator();
            }
            for (enabled, up, label) in [
                (can_up, true, "profiles.move_up"),
                (can_down, false, "profiles.move_down"),
            ] {
                if enabled {
                    let entity = entity.clone();
                    let id = menu_id.clone();
                    menu = menu.item(PopupMenuItem::new(tr(lang, label)).on_click(
                        move |_, _, cx| {
                            let _ = entity.update(cx, |this, cx| {
                                this.dispatch(UiAction::MoveProfile { id: id.clone(), up }, cx);
                            });
                        },
                    ));
                }
            }
            menu
        });

    let nameplate = v_flex()
        .debug_selector(|| "profiles-overview-nameplate".into())
        .w_full()
        .flex_shrink_0()
        .px(px(metrics::PAGE_INSET))
        .py(px(14.))
        .gap_3()
        .bg(cx.theme().group_box)
        .border_b_1()
        .border_color(hairline)
        .child(
            h_flex()
                .w_full()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .id("profile-overview-name")
                        .flex_1()
                        .min_w_0()
                        .text_lg()
                        .font_semibold()
                        .truncate()
                        .tooltip(move |window, cx| Tooltip::new(name_tip.clone()).build(window, cx))
                        .child(profile.name.clone()),
                )
                .child(select)
                .child(more),
        )
        .when_some(
            subscription_summary(profile, lang, false, cx),
            |panel, usage| panel.child(usage),
        )
        .when(
            profile.consecutive_failures > 0 || profile.last_error.is_some(),
            |panel| {
                let mut notice = String::new();
                if profile.consecutive_failures > 0 {
                    write!(
                        notice,
                        "{} {}",
                        tr(lang, "profiles.policy.failures"),
                        profile.consecutive_failures
                    )
                    .unwrap();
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

    let profile_merge_state = view.state.profile_merge_enabled(&id);
    let profile_merge_desc = format!(
        "YAML · {}",
        tr(
            lang,
            if profile_merge_state == Some(true) {
                "profiles.status.enabled"
            } else {
                "profiles.status.disabled"
            },
        )
    );
    let profile_merge_desc_color = if profile_merge_state == Some(true) {
        cx.theme().success
    } else {
        cx.theme().muted_foreground
    };

    let script_state = view
        .profiles_page
        .script_enabled
        .get(&Some(id.clone()))
        .copied();
    let script_desc = format!(
        "JS · {}",
        tr(
            lang,
            if script_state == Some(true) {
                "profiles.status.enabled"
            } else {
                "profiles.status.disabled"
            },
        )
    );
    let script_desc_color = if script_state == Some(true) {
        cx.theme().success
    } else {
        cx.theme().muted_foreground
    };

    let yaml_id = id.clone();
    let merge_id = id.clone();
    let script_id = id.clone();
    let merged_id = id.clone();
    let on_open_yaml = cx.listener(move |this, _, window, cx| {
        this.open_inline_yaml(yaml_id.clone(), window, cx);
    });
    let on_open_profile_merge = cx.listener(move |this, _, window, cx| {
        this.open_inline_profile_merge(merge_id.clone(), window, cx);
    });
    let on_open_script = cx.listener(move |this, _, window, cx| {
        this.open_inline_script(Some(script_id.clone()), window, cx);
    });
    let on_open_merged = cx.listener(move |this, _, window, cx| {
        this.open_inline_merged(merged_id.clone(), window, cx);
    });
    let yaml_tile = action_cell(
        "profile-action-yaml",
        IconName::FileText,
        tr(lang, "profiles.action.yaml_title"),
        tr(lang, "profiles.action.yaml_desc").to_owned(),
        cx.theme().muted_foreground,
        on_open_yaml,
        cx,
    )
    .pl(px(metrics::PAGE_INSET));
    let merge_tile = action_cell(
        "profile-action-merge",
        IconName::Settings2,
        tr(lang, "profiles.action.merge_title"),
        profile_merge_desc,
        profile_merge_desc_color,
        on_open_profile_merge,
        cx,
    );
    let script_tile = action_cell(
        "profile-action-script",
        IconName::SquareTerminal,
        tr(lang, "profiles.action.script_title"),
        script_desc,
        script_desc_color,
        on_open_script,
        cx,
    );
    let merged_tile = action_cell(
        "profile-action-merged",
        IconName::Eye,
        tr(lang, "profiles.action.merged_title"),
        tr(lang, "profiles.action.merged_desc").to_owned(),
        cx.theme().muted_foreground,
        on_open_merged,
        cx,
    )
    .pr(px(metrics::PAGE_INSET));
    let action_band = if detail_width >= ACTION_BAND_SINGLE_ROW_MIN_WIDTH {
        h_flex()
            .debug_selector(|| "profiles-action-band".into())
            .w_full()
            .flex_shrink_0()
            .items_stretch()
            .border_b_1()
            .border_color(hairline)
            .child(yaml_tile.border_r_1().border_color(hairline))
            .child(merge_tile.border_r_1().border_color(hairline))
            .child(script_tile.border_r_1().border_color(hairline))
            .child(merged_tile)
            .into_any_element()
    } else {
        v_flex()
            .debug_selector(|| "profiles-action-band".into())
            .w_full()
            .flex_shrink_0()
            .border_b_1()
            .border_color(hairline)
            .child(
                h_flex()
                    .w_full()
                    .items_stretch()
                    .border_b_1()
                    .border_color(hairline)
                    .child(yaml_tile.border_r_1().border_color(hairline))
                    .child(merge_tile.pr(px(metrics::PAGE_INSET))),
            )
            .child(
                h_flex()
                    .w_full()
                    .items_stretch()
                    .child(
                        script_tile
                            .pl(px(metrics::PAGE_INSET))
                            .border_r_1()
                            .border_color(hairline),
                    )
                    .child(merged_tile),
            )
            .into_any_element()
    };

    let source_button = |key: &'static str, icon: IconName, label: &'static str| {
        Button::new(key)
            .debug_selector(move || key.into())
            .icon(icon)
            .small()
            .w(px(metrics::COMPACT_CONTROL))
            .h(px(metrics::COMPACT_CONTROL))
            .ghost()
            .cursor_pointer()
            .accessibility_label(label)
            .tooltip(label)
    };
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
            let copy_button = source_button(
                "copy-profile-source",
                IconName::Copy,
                tr(lang, "common.copy"),
            )
            .on_click(move |_, window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copy_url.clone()));
                window.push_notification(Notification::success(tr(lang, "common.copied")), cx);
            })
            .into_any_element();
            let update_id = id.clone();
            let update = source_button(
                "update-profile-now",
                IconName::RefreshCw,
                tr(lang, "common.update_now"),
            )
            .loading(write_pending && !view.profiles_page.batch.running())
            .disabled(write_pending || view.profiles_page.batch.running())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.dispatch(UiAction::UpdateRemoteProfile(update_id.clone()), cx);
            }));
            (
                value,
                Some(
                    h_flex()
                        .flex_shrink_0()
                        .gap_1()
                        .child(copy_button)
                        .child(update)
                        .into_any_element(),
                ),
            )
        }
        ProfileSource::Local | ProfileSource::Composed => (
            div()
                .debug_selector(|| "profile-source-value".into())
                .min_w_0()
                .truncate()
                .text_right()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(tr(
                    lang,
                    if is_composed {
                        "profiles.composed_badge"
                    } else {
                        "profiles.source.local_cfg"
                    },
                ))
                .into_any_element(),
            is_composed.then(|| {
                let edit_id = id.clone();
                let regen_id = id.clone();
                h_flex()
                    .flex_shrink_0()
                    .gap_1()
                    .child(
                        source_button(
                            "edit-composition",
                            IconName::Settings2,
                            tr(lang, "profiles.action.edit_composition"),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dispatch(UiAction::EditComposition(edit_id.clone()), cx);
                        })),
                    )
                    .child(
                        source_button(
                            "regenerate-profile-now",
                            IconName::RefreshCw,
                            tr(lang, "profiles.action.regenerate"),
                        )
                        .loading(write_pending)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dispatch(
                                UiAction::RegenerateComposedProfile {
                                    id: regen_id.clone(),
                                },
                                cx,
                            );
                        })),
                    )
                    .into_any_element()
            }),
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
        .px(px(metrics::PAGE_INSET))
        .py(px(6.))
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
                    .cursor_pointer()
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
                        .when(!is_active, |b| b.cursor_pointer())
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

fn action_cell(
    id: &'static str,
    icon: IconName,
    title: &'static str,
    subtitle: String,
    subtitle_color: Hsla,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .flex_1()
        .min_w_0()
        .px(px(14.))
        .py(px(12.))
        .cursor_pointer()
        .hover(|style| style.bg(cx.theme().list_hover))
        .on_click(on_click)
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(px(3.))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    Icon::new(icon)
                                        .size(px(13.))
                                        .flex_shrink_0()
                                        .text_color(cx.theme().primary),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(12.5))
                                        .line_height(px(17.))
                                        .font_medium()
                                        .truncate()
                                        .child(title),
                                ),
                        )
                        .child(
                            Icon::new(IconName::ChevronRight)
                                .size(px(12.))
                                .flex_shrink_0()
                                .text_color(cx.theme().muted_foreground),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .line_height(px(15.))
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
        .h(px(48.))
        .flex_shrink_0()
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
    let global_merge_is_active = global_merge_active(view);
    let profile_merge_active = active_id
        .as_ref()
        .is_some_and(|id| profile_merge_enabled(view, id) == Some(true));
    let global_script_enabled = view.profiles_page.script_enabled.get(&None).copied() == Some(true);
    let profile_script_active = active_id.as_ref().is_some_and(|id| {
        view.profiles_page
            .script_enabled
            .get(&Some(id.clone()))
            .copied()
            == Some(true)
    });

    let viewing_active_overview = active_id.as_ref().is_some_and(|id| {
        matches!(resolved_target, Some(ProfileInspectTarget::Profile(sel)) if sel == id)
            && subview == ProfileDetailSubview::Overview
    });
    let viewing_merge = matches!(resolved_target, Some(ProfileInspectTarget::GlobalMerge));
    let viewing_active_profile_merge = active_id.as_ref().is_some_and(|id| {
        matches!(resolved_target, Some(ProfileInspectTarget::Profile(sel)) if sel == id)
            && subview == ProfileDetailSubview::Merge
    });
    let viewing_global_script = matches!(resolved_target, Some(ProfileInspectTarget::GlobalScript));
    let viewing_active_script = active_id.as_ref().is_some_and(|id| {
        matches!(resolved_target, Some(ProfileInspectTarget::Profile(sel)) if sel == id)
            && subview == ProfileDetailSubview::Script
    });
    let viewing_system_inject = matches!(resolved_target, Some(ProfileInspectTarget::SystemInject));
    let viewing_runtime = matches!(resolved_target, Some(ProfileInspectTarget::RuntimeConfig));
    let ts_enabled = view
        .state
        .tailscale_settings()
        .is_some_and(|settings| settings.enabled);
    let tap_running = view.state.tap_status.running;
    let system_inject_active = ts_enabled || tap_running;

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
    let profile_merge_click_id = active_id.clone();
    let script_click_id = active_id.clone();
    let on_chain_profile = cx.listener(move |this, _, _, cx| {
        if let Some(id) = profile_click_id.clone() {
            this.select_profile_inspect(id, cx);
        }
    });
    let on_chain_merge = cx.listener(|this, _, window, cx| this.open_inline_merge(window, cx));
    let on_chain_profile_merge = cx.listener(move |this, _, window, cx| {
        if let Some(id) = profile_merge_click_id.clone() {
            this.open_inline_profile_merge(id, window, cx);
        }
    });
    let on_chain_global_script =
        cx.listener(|this, _, window, cx| this.open_inline_script(None, window, cx));
    let on_chain_profile_script = cx.listener(move |this, _, window, cx| {
        if let Some(id) = script_click_id.clone() {
            this.open_inline_script(Some(id), window, cx);
        }
    });
    let on_chain_system_inject = cx.listener(|this, _, _, cx| this.open_inline_system_inject(cx));
    let on_chain_runtime = cx.listener(|this, _, window, cx| this.open_inline_runtime(window, cx));

    h_flex()
        .debug_selector(|| "profiles-active-chain".into())
        .w_full()
        .flex_shrink_0()
        .px(px(metrics::PAGE_INSET))
        .py(px(8.))
        .gap_1p5()
        .items_center()
        .justify_between()
        .border_t_1()
        .border_color(hairline)
        .rounded_b(px(metrics::CONTENT_RADIUS - 1.))
        .bg(cx.theme().group_box.opacity(0.65))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .items_center()
                .gap(px(2.))
                .child(chain_node_with_bounds(
                    "chain-node-profile",
                    active_name.clone(),
                    active_id.is_some(),
                    active_id.is_none(),
                    viewing_active_overview,
                    active_id.is_some(),
                    Some(px(ACTIVE_CHAIN_PROFILE_MAX_WIDTH)),
                    active_id.is_some().then_some(active_name),
                    on_chain_profile,
                    cx,
                ))
                .child(chain_arrow(cx))
                .child(chain_node(
                    "chain-node-merge",
                    active_chain_merge_label(lang).to_owned(),
                    global_merge_is_active,
                    !global_merge_is_active,
                    viewing_merge,
                    true,
                    on_chain_merge,
                    cx,
                ))
                .child(chain_arrow(cx))
                .child(chain_node(
                    "chain-node-profile-merge",
                    active_chain_profile_merge_label(lang).to_owned(),
                    profile_merge_active,
                    !profile_merge_active,
                    viewing_active_profile_merge,
                    active_id.is_some(),
                    on_chain_profile_merge,
                    cx,
                ))
                .child(chain_arrow(cx))
                .child(chain_node(
                    "chain-node-global-script",
                    active_chain_global_script_label(lang).to_owned(),
                    global_script_enabled,
                    !global_script_enabled,
                    viewing_global_script,
                    true,
                    on_chain_global_script,
                    cx,
                ))
                .child(chain_arrow(cx))
                .child(chain_node(
                    "chain-node-profile-script",
                    active_chain_profile_script_label(lang).to_owned(),
                    profile_script_active,
                    !profile_script_active,
                    viewing_active_script,
                    active_id.is_some(),
                    on_chain_profile_script,
                    cx,
                ))
                .child(chain_arrow(cx))
                .child(chain_node(
                    "chain-node-system-inject",
                    active_chain_system_inject_label(lang).to_owned(),
                    system_inject_active,
                    !system_inject_active,
                    viewing_system_inject,
                    true,
                    on_chain_system_inject,
                    cx,
                ))
                .child(chain_arrow(cx))
                .child(chain_node(
                    "chain-node-runtime",
                    active_chain_runtime_label(lang).to_owned(),
                    false,
                    false,
                    viewing_runtime,
                    true,
                    on_chain_runtime,
                    cx,
                )),
        )
        .child(
            status_pill(core_color, core_label, cx)
                .debug_selector(|| "chain-core-status".into())
                .px_2()
                .whitespace_nowrap(),
        )
        .into_any_element()
}

fn chain_arrow(cx: &App) -> impl IntoElement {
    Icon::new(IconName::ArrowRight)
        .size(px(9.))
        .flex_shrink_0()
        .text_color(cx.theme().muted_foreground.opacity(0.75))
}

pub(crate) const ACTIVE_CHAIN_PROFILE_MAX_WIDTH: f32 = 120.;

pub(crate) fn active_chain_merge_label(lang: Lang) -> &'static str {
    tr(lang, "profiles.chain.merge")
}

pub(crate) fn active_chain_profile_merge_label(lang: Lang) -> &'static str {
    tr(lang, "profiles.chain.profile_merge")
}

pub(crate) fn active_chain_global_script_label(lang: Lang) -> &'static str {
    tr(lang, "profiles.chain.global_script")
}

pub(crate) fn active_chain_profile_script_label(lang: Lang) -> &'static str {
    tr(lang, "profiles.chain.profile_script")
}

pub(crate) fn active_chain_system_inject_label(lang: Lang) -> &'static str {
    tr(lang, "profiles.chain.system_inject")
}

pub(crate) fn active_chain_runtime_label(lang: Lang) -> &'static str {
    tr(lang, "profiles.chain.runtime")
}

#[allow(clippy::too_many_arguments)]
fn chain_node(
    id: &'static str,
    label: String,
    active_dot: bool,
    muted: bool,
    highlighted: bool,
    enabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    chain_node_with_bounds(
        id,
        label,
        active_dot,
        muted,
        highlighted,
        enabled,
        None,
        None,
        on_click,
        cx,
    )
}

#[allow(clippy::too_many_arguments)]
fn chain_node_with_bounds(
    id: &'static str,
    label: String,
    active_dot: bool,
    muted: bool,
    highlighted: bool,
    enabled: bool,
    max_width: Option<Pixels>,
    tooltip: Option<String>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    h_flex()
        .id(id)
        .debug_selector(move || id.into())
        .when_some(max_width, |node, width| {
            node.flex_shrink(1.)
                .min_w(px(48.))
                .max_w(width)
                .overflow_hidden()
        })
        .when(max_width.is_none(), |node| node.flex_shrink_0())
        .h(px(24.))
        .px(px(5.))
        .gap(px(3.))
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
                .text_color(if enabled && !muted {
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
        .when_some(tooltip, |node, tip| {
            node.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        })
        .when(active_dot, |node| {
            node.child(
                div()
                    .debug_selector(move || format!("{id}-active-dot"))
                    .flex_shrink_0()
                    .size(px(6.))
                    .rounded_full()
                    .bg(cx.theme().success),
            )
        })
        .child(if max_width.is_some() {
            div().min_w_0().overflow_hidden().truncate().child(label)
        } else {
            div().whitespace_nowrap().child(label)
        })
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

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SystemInjectDslLine {
    pub directive: &'static str,
    pub body: String,
}

impl SystemInjectDslLine {
    #[cfg(test)]
    pub(crate) fn display_line(&self) -> String {
        format!("{} {}", self.directive, self.body)
    }
}

pub(crate) fn system_inject_badge_summary(
    lang: Lang,
    ts_enabled: bool,
    tap_running: bool,
) -> (String, bool) {
    match (ts_enabled, tap_running) {
        (true, true) => ("Tailscale + Tap".to_owned(), true),
        (true, false) => ("Tailscale".to_owned(), true),
        (false, true) => ("Tap".to_owned(), true),
        (false, false) => (
            tr(lang, "profiles.system_inject.inactive_short").to_owned(),
            false,
        ),
    }
}

pub(crate) fn format_tailscale_inject_dsl(
    settings: &TailscaleSettings,
) -> Vec<SystemInjectDslLine> {
    if !settings.enabled {
        return Vec::new();
    }
    let mut lines = Vec::new();
    let outbound_meta = match settings.exit_node {
        Some(ip) => format!(
            "{TAILSCALE_PROXY} (tailscale, hostname={}, exit-node={ip})",
            settings.hostname
        ),
        None => format!(
            "{TAILSCALE_PROXY} (tailscale, hostname={})",
            settings.hostname
        ),
    };
    lines.push(SystemInjectDslLine {
        directive: "OUTBOUND",
        body: outbound_meta,
    });
    if settings.magic_dns {
        lines.push(SystemInjectDslLine {
            directive: "DOMAIN-SUFFIX",
            body: format!("ts.net -> {TAILSCALE_PROXY}"),
        });
        lines.push(SystemInjectDslLine {
            directive: "DNS",
            body: format!("+.ts.net -> tailscale://{TAILSCALE_PROXY}"),
        });
    }
    if settings.route_ips {
        lines.push(SystemInjectDslLine {
            directive: "IP-CIDR",
            body: format!("100.64.0.0/10 -> {TAILSCALE_PROXY}"),
        });
        lines.push(SystemInjectDslLine {
            directive: "IP-CIDR6",
            body: format!("fd7a:115c:a1e0::/48 -> {TAILSCALE_PROXY}"),
        });
    }
    for subnet in &settings.subnets {
        let directive = if subnet.addr().is_ipv4() {
            "IP-CIDR"
        } else {
            "IP-CIDR6"
        };
        lines.push(SystemInjectDslLine {
            directive,
            body: format!("{subnet} -> {TAILSCALE_PROXY}"),
        });
    }
    lines
}

pub(crate) fn format_tap_inject_dsl(status: &TapSessionStatus) -> Vec<SystemInjectDslLine> {
    let config = status.active_config().normalized();
    let mut lines = Vec::new();
    let proxy_endpoint = status
        .proxy_addr
        .as_deref()
        .filter(|addr| !addr.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| "127.0.0.1:auto".to_owned());
    let return_endpoint = status
        .return_port
        .map(|port| format!("127.0.0.1:{port}"))
        .unwrap_or_else(|| "127.0.0.1:auto".to_owned());

    lines.push(SystemInjectDslLine {
        directive: "LISTENER",
        body: format!("{TAP_RETURN_LISTENER_NAME} ({return_endpoint})"),
    });
    lines.push(SystemInjectDslLine {
        directive: "OUTBOUND",
        body: format!("{TAP_PROXY_NAME} ({proxy_endpoint})"),
    });
    let upstream_label = match config.upstream_mode {
        TapUpstreamMode::MihomoLoopback => "mihomo-loopback",
        TapUpstreamMode::Direct => "direct",
    };
    lines.push(SystemInjectDslLine {
        directive: "UPSTREAM",
        body: format!("-> {upstream_label}"),
    });
    for rule in format_tap_dsl_rules(&config) {
        lines.push(SystemInjectDslLine {
            directive: "RULE #1",
            body: rule.display_line(),
        });
    }
    lines
}

fn render_inline_system_inject(
    view: &MainView,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let mono = cx.theme().mono_font_family.clone();
    let ts_settings = view.state.tailscale_settings().cloned().unwrap_or_default();
    let ts_enabled = ts_settings.enabled;
    let ts_lines = format_tailscale_inject_dsl(&ts_settings);

    let tap_status = &view.state.tap_status;
    let tap_running = tap_status.running;
    let tap_config = tap_status.active_config().normalized();
    let tap_configured = tap_config.scope_mode == TapScopeMode::AllHttp
        || !tap_config.domains.is_empty()
        || !tap_config.processes.is_empty();
    let tap_lines = if tap_running || tap_configured {
        format_tap_inject_dsl(tap_status)
    } else {
        Vec::new()
    };

    let readonly_notice = tr(lang, "profiles.system_inject.readonly_notice").to_owned();

    let ts_status_label = tr(
        lang,
        if ts_enabled {
            "profiles.system_inject.status_active"
        } else {
            "profiles.system_inject.status_inactive"
        },
    );
    let ts_status_color = if ts_enabled {
        cx.theme().success
    } else {
        cx.theme().muted_foreground
    };

    let (tap_status_label, tap_status_color) = if tap_running {
        (
            tr(lang, "profiles.system_inject.status_active"),
            cx.theme().success,
        )
    } else if tap_configured {
        (
            tr(lang, "profiles.system_inject.status_standby"),
            cx.theme().chart_2,
        )
    } else {
        (
            tr(lang, "profiles.system_inject.status_inactive"),
            cx.theme().muted_foreground,
        )
    };

    v_flex()
        .debug_selector(|| "profiles-inline-system-inject".into())
        .flex_1()
        .min_h_0()
        .w_full()
        .child(
            h_flex()
                .debug_selector(|| "system-inject-header".into())
                .w_full()
                .flex_shrink_0()
                .px(px(20.))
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
                                .child(tr(lang, "profiles.system_inject.title")),
                        )
                        .child(tag_pill(tr(lang, "profiles.readonly"), false, cx))
                        .child(
                            h_flex()
                                .id("system-inject-info-trigger")
                                .debug_selector(|| "system-inject-info-trigger".into())
                                .justify_center()
                                .size(px(20.))
                                .rounded(px(5.))
                                .text_color(cx.theme().muted_foreground)
                                .hover(|style| {
                                    style
                                        .bg(cx.theme().list_hover)
                                        .text_color(cx.theme().foreground)
                                })
                                .tooltip(move |window, cx| {
                                    Tooltip::new(readonly_notice.clone()).build(window, cx)
                                })
                                .child(Icon::new(IconName::Info).size(px(13.))),
                        ),
                ),
        )
        .child(
            div()
                .id("profiles-system-inject-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .child(
                    v_flex()
                        .w_full()
                        .child(render_system_inject_section(
                            "system-inject-card-tailscale",
                            tr(lang, "profiles.system_inject.tailscale_title"),
                            ts_status_label,
                            ts_status_color,
                            None,
                            &ts_lines,
                            tr(lang, "profiles.system_inject.tailscale_inactive_desc"),
                            Button::new("system-inject-open-tailscale")
                                .debug_selector(|| "system-inject-open-tailscale".into())
                                .outline()
                                .xsmall()
                                .cursor_pointer()
                                .icon(IconName::Settings2)
                                .label(tr(lang, "profiles.system_inject.open_tailscale"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.navigate_to_settings_category(
                                        crate::pages::settings::SettingsCategory::Network,
                                        cx,
                                    );
                                }))
                                .into_any_element(),
                            &mono,
                            cx,
                        ))
                        .child(render_system_inject_section(
                            "system-inject-card-tap",
                            tr(lang, "profiles.system_inject.tap_title"),
                            tap_status_label,
                            tap_status_color,
                            (!tap_running && tap_configured)
                                .then(|| tr(lang, "profiles.system_inject.tap_standby_note")),
                            &tap_lines,
                            tr(lang, "profiles.system_inject.tap_inactive_desc"),
                            Button::new("system-inject-open-mitm")
                                .debug_selector(|| "system-inject-open-mitm".into())
                                .outline()
                                .xsmall()
                                .cursor_pointer()
                                .icon(IconName::Inspector)
                                .label(tr(lang, "profiles.system_inject.open_mitm"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.mitm_page.update(cx, |page, cx| {
                                        page.active_tab = MitmTab::Routing;
                                        cx.notify();
                                    });
                                    this.navigate(Page::Mitm, cx);
                                }))
                                .into_any_element(),
                            &mono,
                            cx,
                        )),
                ),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_system_inject_section(
    selector: &'static str,
    title: &'static str,
    status_label: &'static str,
    status_color: Hsla,
    standby_note: Option<&'static str>,
    lines: &[SystemInjectDslLine],
    empty_desc: &'static str,
    action: AnyElement,
    mono: &SharedString,
    cx: &App,
) -> impl IntoElement {
    let border = cx.theme().border;
    let row_border = border.opacity(0.65);

    v_flex()
        .debug_selector(move || selector.into())
        .w_full()
        .child(
            h_flex()
                .w_full()
                .px(px(20.))
                .py(px(10.))
                .gap_3()
                .items_center()
                .justify_between()
                .bg(cx.theme().table_head)
                .border_b_1()
                .border_color(border)
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(13.5))
                                .line_height(px(20.))
                                .font_semibold()
                                .text_color(cx.theme().foreground)
                                .child(title),
                        )
                        .child(status_pill(status_color, status_label, cx)),
                )
                .child(action),
        )
        .when_some(standby_note, |section, note| {
            section.child(
                div()
                    .w_full()
                    .px(px(20.))
                    .py(px(9.))
                    .bg(appearance::well_background(cx))
                    .border_b_1()
                    .border_color(row_border)
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(note),
            )
        })
        .child(if lines.is_empty() {
            div()
                .w_full()
                .px(px(20.))
                .py(px(14.))
                .bg(cx.theme().background)
                .border_b_1()
                .border_color(row_border)
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(empty_desc)
                .into_any_element()
        } else {
            let mut rows = v_flex().w_full();
            let mut seen: HashMap<(&'static str, &str), usize> = HashMap::new();
            for line in lines {
                let directive_color = match line.directive {
                    "LISTENER" => cx.theme().success,
                    "OUTBOUND" => cx.theme().primary,
                    "UPSTREAM" => cx.theme().chart_2,
                    "RULE #1" => cx.theme().warning,
                    _ => cx.theme().chart_2,
                };
                let occ = *seen
                    .entry((line.directive, line.body.as_str()))
                    .and_modify(|count| *count += 1)
                    .or_insert(0);
                let text_id = SharedString::from(format!(
                    "{selector}-line-{}-{}-{occ}",
                    line.directive, line.body
                ));
                rows = rows.child(
                    h_flex()
                        .w_full()
                        .px(px(20.))
                        .py(px(10.))
                        .gap_3()
                        .items_center()
                        .bg(cx.theme().background)
                        .border_b_1()
                        .border_color(row_border)
                        .child(
                            div()
                                .flex_shrink_0()
                                .px(px(6.))
                                .py(px(1.))
                                .rounded(px(4.))
                                .bg(directive_color.opacity(if cx.theme().is_dark() {
                                    0.16
                                } else {
                                    0.11
                                }))
                                .font_family(mono.clone())
                                .text_size(px(10.5))
                                .font_semibold()
                                .text_color(directive_color)
                                .child(line.directive),
                        )
                        .child(
                            div().flex_1().min_w_0().child(
                                crate::pages::selectable_text(text_id, line.body.clone())
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .text_color(cx.theme().foreground),
                            ),
                        ),
                );
            }
            rows.into_any_element()
        })
}
