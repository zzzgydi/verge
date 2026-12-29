//! Full-width dense Node Pool table, Import Node dialog, Composed Profile dialog, and Node Detail dialog.

use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use crate::appearance::{self, metrics};
use crate::domain::{
    ComposedDynamicSource, ComposedFixedNode, ComposedRecipe, ComposedRuleSuite, IpProviderKind,
    IpProviderSettings,
};
use crate::format;
use crate::i18n::{self, Lang, tr};
use crate::mcp::backend::{McpIpFamilyObservation, McpNodePoolEntry, McpNodeReference};
use crate::pages::components::tag_pill;
use crate::ui::{CoreStatus, Page, UiAction};
use crate::view::MainView;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Side, Sizable as _,
    StyledExt as _, WindowExt as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    form::{field, v_form},
    h_flex,
    input::{Editor, EditorState, Input, InputEvent, InputState, Textarea, TextareaState},
    notification::Notification,
    scroll::ScrollableElement as _,
    switch::Switch,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

pub(crate) const DELAY_COL_WIDTH: f32 = 66.;
const CHECKBOX_COL_WIDTH: f32 = 24.;
const EXIT_COL_WIDTH: f32 = 240.;
const REFS_COL_WIDTH: f32 = 128.;
const ACTIONS_COL_WIDTH: f32 = 104.;
const COMPACT_TABLE_BREAKPOINT: f32 = 880.;
const BATCH_DELAY_MAX_TARGETS: usize = 24;
const DELAY_TEST_URL: &str = "https://www.gstatic.com/generate_204";
const DELAY_TEST_TIMEOUT_MS: u32 = 5_000;
const PROBE_DEFAULT_TIMEOUT_SECS: u64 = 15;
const COMPOSE_PROTOCOL_CHOICES: [&str; 6] =
    ["vless", "ss", "socks5", "trojan", "vmess", "hysteria2"];

#[derive(Clone, Copy)]
struct TableLayout {
    compact: bool,
    checkbox: f32,
    name_min: f32,
    exit: f32,
    refs: f32,
    actions: f32,
    gap: f32,
}

fn table_layout_for_width(content_width: f32) -> TableLayout {
    if content_width < COMPACT_TABLE_BREAKPOINT {
        TableLayout {
            compact: true,
            checkbox: 20.,
            name_min: 140.,
            exit: 176.,
            refs: 96.,
            actions: 92.,
            gap: 8.,
        }
    } else {
        TableLayout {
            compact: false,
            checkbox: CHECKBOX_COL_WIDTH,
            name_min: 160.,
            exit: EXIT_COL_WIDTH,
            refs: REFS_COL_WIDTH,
            actions: ACTIONS_COL_WIDTH,
            gap: 12.,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum NodeSourceFilter {
    #[default]
    All,
    Manual,
    Subscription,
    Provider,
}

impl NodeSourceFilter {
    const ALL: [Self; 4] = [Self::All, Self::Manual, Self::Subscription, Self::Provider];

    fn id(self) -> &'static str {
        match self {
            Self::All => "nodepool-filter-all",
            Self::Manual => "nodepool-filter-manual",
            Self::Subscription => "nodepool-filter-subscription",
            Self::Provider => "nodepool-filter-provider",
        }
    }

    fn label_key(self) -> &'static str {
        match self {
            Self::All => "profiles.nodepool.filter.all",
            Self::Manual => "profiles.nodepool.filter.manual",
            Self::Subscription => "profiles.nodepool.filter.subscription",
            Self::Provider => "profiles.nodepool.filter.provider",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ComposedRulePreset {
    AiDev,
    #[default]
    CnDirectGlobal,
    MinimalDirect,
}

impl ComposedRulePreset {
    const ALL: [Self; 3] = [Self::AiDev, Self::CnDirectGlobal, Self::MinimalDirect];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::AiDev => "ai_dev_proxy",
            Self::CnDirectGlobal => "cn_direct_global_proxy",
            Self::MinimalDirect => "minimal_direct_proxy",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::AiDev => "nodepool-compose-preset-ai",
            Self::CnDirectGlobal => "nodepool-compose-preset-cn",
            Self::MinimalDirect => "nodepool-compose-preset-minimal",
        }
    }

    fn label_key(self) -> &'static str {
        match self {
            Self::AiDev => "profiles.nodepool.compose.preset_ai_dev",
            Self::CnDirectGlobal => "profiles.nodepool.compose.preset_cn_direct",
            Self::MinimalDirect => "profiles.nodepool.compose.preset_minimal",
        }
    }
}

#[derive(Default)]
pub struct NodePoolState {
    pub source_filter: NodeSourceFilter,
    /// Selected non-provider `node_ref` entries.
    pub selected_refs: HashSet<String>,
    pending_dialog: Option<(u64, WeakEntity<DialogSubmission>)>,
    /// Protocol filters for dynamic sources (empty means all protocols).
    pub compose_protocols: HashSet<String>,
    pub compose_preset: ComposedRulePreset,
}

struct NodePoolInputs {
    search: Entity<InputState>,
    lang: Lang,
    _subscriptions: Vec<Subscription>,
}

impl NodePoolInputs {
    fn new(lang: Lang, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "profiles.nodepool.search_placeholder"))
        });
        let search_sub = cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            search,
            lang,
            _subscriptions: vec![search_sub],
        }
    }

    fn sync_placeholders(&mut self, lang: Lang, window: &mut Window, cx: &mut App) {
        if self.lang == lang {
            return;
        }
        self.lang = lang;
        self.search.update(cx, |s, cx| {
            s.set_placeholder(tr(lang, "profiles.nodepool.search_placeholder"), window, cx);
        });
    }
}

#[derive(Default)]
struct DialogSubmission {
    pending: bool,
    error: Option<String>,
}

impl MainView {
    fn submit_node_dialog(
        &mut self,
        action: UiAction,
        state: &Entity<DialogSubmission>,
        cx: &mut Context<Self>,
    ) {
        if state.read(cx).pending {
            return;
        }
        let request_id = self.dispatch_sheet_request(action, cx);
        if let Some(id) = request_id {
            self.profiles_page.node_pool.pending_dialog = Some((id, state.downgrade()));
        }
        state.update(cx, |state, cx| {
            state.pending = request_id.is_some();
            state.error = self.state.last_error.as_ref().map(|e| e.message.clone());
            cx.notify();
        });
    }

    pub(super) fn confirm_composition(&mut self, action: UiAction, cx: &mut Context<Self>) {
        if matches!(action, UiAction::RegenerateComposedProfile { .. }) {
            self.dispatch_confirmed(action, cx);
            return;
        }
        let Some((_, owner)) = self.profiles_page.node_pool.pending_dialog.take() else {
            return;
        };
        if let Some(submit) = owner.upgrade()
            && let Some(id) = self.dispatch_confirmed_request(action, cx)
        {
            submit.update(cx, |state, cx| {
                state.pending = true;
                cx.notify();
            });
            self.profiles_page.node_pool.pending_dialog = Some((id, owner));
        }
    }

    pub(super) fn finish_node_dialog(
        &mut self,
        envelope: &crate::ui::UiResponseEnvelope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pending = &mut self.profiles_page.node_pool.pending_dialog;
        if let Some((id, _)) = pending
            && Some(*id) == envelope.request_id
            && let crate::ui::UiResponse::Profile { result, .. } = &envelope.response
            && let Some((_, weak)) = pending.as_ref()
            && let Some(submit) = weak.upgrade()
        {
            if matches!(result, Ok(reply) if matches!(reply.output, crate::domain::AppCommandOutput::CompositionReview { .. }))
            {
                submit.update(cx, |state, cx| {
                    state.pending = false;
                    cx.notify();
                });
                return;
            }
            *pending = None;
            match result {
                Ok(_) => window.close_dialog(cx),
                Err(error) => submit.update(cx, |state, cx| {
                    state.pending = false;
                    state.error = Some(error.message.clone());
                    cx.notify();
                }),
            }
        }
    }
}

struct ImportNodeDialogState {
    content: Entity<TextareaState>,
    name: Entity<InputState>,
    tags: Entity<InputState>,
    submission: Entity<DialogSubmission>,
}

struct ComposeProfileDialogState {
    name: Entity<InputState>,
    include_regex: Entity<InputState>,
    exclude_regex: Entity<InputState>,
    fixed_node_ids: Vec<String>,
    selected_names: BTreeMap<String, Vec<String>>,
    source_profile_ids: HashSet<String>,
    protocols: HashSet<String>,
    preset: ComposedRulePreset,
    manual_nodes: Vec<(String, String)>,
    source_profiles: Vec<(String, String, bool)>,
    submission: Entity<DialogSubmission>,
}

pub(crate) fn open_import_node_dialog(
    view: &mut MainView,
    window: &mut Window,
    cx: &mut Context<MainView>,
) {
    let lang = view.lang();
    let view_entity = cx.entity();
    let dialog_state = cx.new(|cx| ImportNodeDialogState {
        content: cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(tr(lang, "profiles.nodepool.import.content_placeholder"))
                .rows(6)
        }),
        name: cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "profiles.nodepool.import.name_placeholder"))
        }),
        tags: cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "profiles.nodepool.import.tags_placeholder"))
        }),
        submission: cx.new(|_| DialogSubmission::default()),
    });
    let submission = dialog_state.read(cx).submission.clone();
    let observation = Rc::new((
        cx.observe(&dialog_state, |_, _, cx| cx.notify()),
        cx.observe(&submission, |_, _, cx| cx.notify()),
    ));
    let initial_focus = Cell::new(true);

    window.open_dialog(cx, move |dialog, window, cx| {
        let _observation = &observation;
        let mono = cx.theme().mono_font_family.clone();
        let (content, name, tags, error) = {
            let state = dialog_state.read(cx);
            (
                state.content.clone(),
                state.name.clone(),
                state.tags.clone(),
                state.submission.read(cx).error.clone(),
            )
        };
        if initial_focus.replace(false) {
            content.focus_handle(cx).focus(window, cx);
        }

        let submit_state = dialog_state.clone();
        let submit_view = view_entity.clone();

        dialog
            .title(tr(lang, "profiles.nodepool.import.title"))
            .width(rems(36.).to_pixels(window.rem_size()))
            .child(
                v_flex()
                    .debug_selector(|| "nodepool-import-dialog".into())
                    .w_full()
                    .gap_3()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr(lang, "profiles.nodepool.import.hint")),
                    )
                    .child(
                        v_form()
                            .columns(2)
                            .gap_x(px(12.))
                            .child(
                                field()
                                    .col_span(2)
                                    .label(tr(lang, "profiles.nodepool.import.content_label"))
                                    .required(true)
                                    .child(
                                        div()
                                            .debug_selector(|| "nodepool-import-content".into())
                                            .w_full()
                                            .child(
                                                Textarea::new(&content)
                                                    .font_family(mono.clone())
                                                    .h(px(140.)),
                                            ),
                                    ),
                            )
                            .child(
                                field()
                                    .label(tr(lang, "profiles.nodepool.import.name_label"))
                                    .child(
                                        div()
                                            .debug_selector(|| "nodepool-import-name".into())
                                            .child(Input::new(&name).small()),
                                    ),
                            )
                            .child(
                                field()
                                    .label(tr(lang, "profiles.nodepool.import.tags_label"))
                                    .child(
                                        div()
                                            .debug_selector(|| "nodepool-import-tags".into())
                                            .child(Input::new(&tags).small()),
                                    ),
                            ),
                    ),
            )
            .on_ok(|_, _, _| false)
            .footer(
                v_flex()
                    .w_full()
                    .gap_2()
                    .when_some(error, |footer, message| {
                        footer.child(
                            div()
                                .debug_selector(|| "nodepool-dialog-error".into())
                                .child(Alert::error("nodepool-import-error", message)),
                        )
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("nodepool-import-cancel")
                                    .debug_selector(|| "nodepool-import-cancel".into())
                                    .outline()
                                    .cursor_pointer()
                                    .label(tr(lang, "common.cancel"))
                                    .on_click(|_, window, cx| {
                                        window.close_dialog(cx);
                                    }),
                            )
                            .child(
                                Button::new("nodepool-import-submit")
                                    .debug_selector(|| "nodepool-import-submit".into())
                                    .loading(submission.read(cx).pending)
                                    .disabled(submission.read(cx).pending)
                                    .primary()
                                    .cursor_pointer()
                                    .label(tr(lang, "profiles.nodepool.import.submit"))
                                    .on_click(move |_, _, cx| {
                                        let (raw, name_raw, tags_raw) = {
                                            let state = submit_state.read(cx);
                                            (
                                                state.content.read(cx).value().to_string(),
                                                state.name.read(cx).value().trim().to_owned(),
                                                state.tags.read(cx).value().to_string(),
                                            )
                                        };
                                        let (uri, yaml) = split_import_input(&raw);
                                        if uri.is_none() && yaml.is_none() {
                                            submit_state.read(cx).submission.clone().update(
                                                cx,
                                                |state, cx| {
                                                    state.error = Some(
                                                        tr(
                                                            lang,
                                                            "profiles.nodepool.import.error_empty",
                                                        )
                                                        .to_owned(),
                                                    );
                                                    cx.notify();
                                                },
                                            );
                                            return;
                                        }
                                        let display_name =
                                            (!name_raw.is_empty()).then_some(name_raw);
                                        let tags = parse_tags_csv(&tags_raw);

                                        submit_view.update(cx, |this, cx| {
                                            let submission =
                                                submit_state.read(cx).submission.clone();
                                            this.submit_node_dialog(
                                                UiAction::UpsertManualNode {
                                                    node_id: None,
                                                    display_name,
                                                    tags: Some(tags),
                                                    uri,
                                                    yaml,
                                                    proxy: None,
                                                    expected_revision: None,
                                                    include_hidden: this.state.nodes_include_hidden,
                                                },
                                                &submission,
                                                cx,
                                            );
                                        });
                                    }),
                            ),
                    ),
            )
    });
}

fn submit_compose_dialog(
    state_entity: &Entity<ComposeProfileDialogState>,
    view_entity: &Entity<MainView>,
    lang: Lang,
    cx: &mut App,
) -> bool {
    let (name, include_raw, exclude_raw, fixed_node_ids, source_profile_ids, protocols_set, preset) = {
        let state = state_entity.read(cx);
        (
            state.name.read(cx).value().trim().to_owned(),
            state.include_regex.read(cx).value().trim().to_owned(),
            state.exclude_regex.read(cx).value().trim().to_owned(),
            state.fixed_node_ids.clone(),
            state.source_profile_ids.clone(),
            state.protocols.clone(),
            state.preset,
        )
    };

    if name.is_empty() {
        state_entity
            .read(cx)
            .submission
            .clone()
            .update(cx, |state, cx| {
                state.error =
                    Some(tr(lang, "profiles.nodepool.compose.error_empty_name").to_owned());
                cx.notify();
            });
        return false;
    }

    let fixed_nodes: Vec<ComposedFixedNode> = fixed_node_ids
        .iter()
        .map(|node_id| ComposedFixedNode {
            node_id: node_id.clone(),
            alias: None,
        })
        .collect();

    let include_regex = (!include_raw.is_empty()).then_some(include_raw);
    let exclude_regex = (!exclude_raw.is_empty()).then_some(exclude_raw);
    let mut protocols: Vec<String> = protocols_set.iter().cloned().collect();
    protocols.sort();

    let mut source_ids: Vec<String> = source_profile_ids.iter().cloned().collect();
    source_ids.sort();

    let mut dynamic_sources: Vec<ComposedDynamicSource> = source_ids
        .into_iter()
        .map(|profile_id| ComposedDynamicSource {
            profile_id,
            selected_names: None,
            include_regex: include_regex.clone(),
            exclude_regex: exclude_regex.clone(),
            protocols: protocols.clone(),
        })
        .collect();

    for (profile_id, names) in &state_entity.read(cx).selected_names {
        if !source_profile_ids.contains(profile_id) {
            dynamic_sources.push(ComposedDynamicSource {
                profile_id: profile_id.clone(),
                selected_names: Some(names.clone()),
                ..Default::default()
            });
        }
    }

    if fixed_nodes.is_empty() && dynamic_sources.is_empty() {
        state_entity
            .read(cx)
            .submission
            .clone()
            .update(cx, |state, cx| {
                state.error =
                    Some(tr(lang, "profiles.nodepool.compose.error_no_sources").to_owned());
                cx.notify();
            });
        return false;
    }

    let recipe = ComposedRecipe {
        fixed_nodes,
        dynamic_sources,
        groups: Vec::new(),
        rule_suite: ComposedRuleSuite {
            preset: preset.as_str().to_owned(),
            custom_rules: Vec::new(),
        },
    };

    view_entity.update(cx, |this, cx| {
        this.profiles_page.node_pool.compose_protocols = protocols_set;
        this.profiles_page.node_pool.compose_preset = preset;
        let submission = state_entity.read(cx).submission.clone();
        this.submit_node_dialog(UiAction::ComposeProfile { name, recipe }, &submission, cx);
    });
    false
}

pub(crate) fn open_compose_profile_dialog(
    view: &mut MainView,
    window: &mut Window,
    cx: &mut Context<MainView>,
) {
    let lang = view.lang();
    let selected_refs = view.profiles_page.node_pool.selected_refs.clone();
    let mut fixed_ids = Vec::new();
    let mut selected_names: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for node in &view.state.nodes {
        if !selected_refs.contains(&node.node_ref) {
            continue;
        }
        if node.origin == "manual"
            && let Some(id) = &node.node_id
            && !fixed_ids.contains(id)
        {
            fixed_ids.push(id.clone());
        } else if node.origin == "subscription"
            && let Some(profile_id) = &node.profile_id
        {
            selected_names
                .entry(profile_id.clone())
                .or_default()
                .push(node.name.clone());
        }
    }

    let manual_nodes: Vec<(String, String)> = view
        .state
        .nodes
        .iter()
        .filter(|n| n.origin == "manual")
        .filter_map(|n| n.node_id.clone().map(|id| (id, n.name.clone())))
        .collect();

    let source_profiles: Vec<(String, String, bool)> = view
        .state
        .profiles
        .iter()
        .filter(|p| !p.is_composed())
        .map(|p| {
            let remote = matches!(p.source, crate::domain::ProfileSource::Remote { .. });
            (p.id.as_str().to_owned(), p.name.clone(), remote)
        })
        .collect();

    let initial_protocols = view.profiles_page.node_pool.compose_protocols.clone();
    let initial_preset = view.profiles_page.node_pool.compose_preset;
    let view_entity = cx.entity();

    let dialog_state = cx.new(|cx| ComposeProfileDialogState {
        name: cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "profiles.nodepool.compose.name_placeholder"))
        }),
        include_regex: cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "profiles.nodepool.compose.include_placeholder"))
        }),
        exclude_regex: cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "profiles.nodepool.compose.exclude_placeholder"))
        }),
        fixed_node_ids: fixed_ids,
        source_profile_ids: HashSet::new(),
        selected_names,
        protocols: initial_protocols,
        preset: initial_preset,
        manual_nodes,
        source_profiles,
        submission: cx.new(|_| DialogSubmission::default()),
    });
    let submission = dialog_state.read(cx).submission.clone();
    let observation = Rc::new((
        cx.observe(&dialog_state, |_, _, cx| cx.notify()),
        cx.observe(&submission, |_, _, cx| cx.notify()),
    ));
    let initial_focus = Cell::new(true);

    window.open_dialog(cx, move |dialog, window, cx| {
        let _observation = &observation;
        let control_height = px(metrics::TOOLBAR_CONTROL_HEIGHT);
        let (
            name_input,
            include_input,
            exclude_input,
            fixed_node_ids,
            source_profile_ids,
            protocols,
            active_preset,
            manual_nodes,
            source_profiles,
            error,
        ) = {
            let state = dialog_state.read(cx);
            (
                state.name.clone(),
                state.include_regex.clone(),
                state.exclude_regex.clone(),
                state.fixed_node_ids.clone(),
                state.source_profile_ids.clone(),
                state.protocols.clone(),
                state.preset,
                state.manual_nodes.clone(),
                state.source_profiles.clone(),
                state.submission.read(cx).error.clone(),
            )
        };
        if initial_focus.replace(false) {
            name_input.focus_handle(cx).focus(window, cx);
        }

        let exact_sources = dialog_state
            .read(cx)
            .selected_names
            .iter()
            .filter(|(id, _)| !source_profile_ids.contains(*id))
            .map(|(id, names)| {
                let label = source_profiles
                    .iter()
                    .find(|(pid, _, _)| pid == id)
                    .map(|(_, name, _)| name)
                    .unwrap_or(id);
                format!("{label}  /  {}", names.join(", "))
            })
            .collect::<Vec<_>>();
        let fixed_label = i18n::fmt(
            lang,
            "profiles.nodepool.compose.fixed_nodes",
            &[("count", &fixed_node_ids.len().to_string())],
        );

        let state_ok = dialog_state.clone();
        let view_ok = view_entity.clone();
        let state_submit = dialog_state.clone();
        let view_submit = view_entity.clone();

        dialog
            .title(tr(lang, "profiles.nodepool.compose.title"))
            .width(rems(38.).to_pixels(window.rem_size()))
            .child(
                v_flex()
                    .debug_selector(|| "nodepool-compose-dialog".into())
                    .w_full()
                    .gap_3()
                    .child(
                        v_form()
                            .columns(1)
                            .child(
                                field()
                                    .label(tr(lang, "profiles.nodepool.compose.name_label"))
                                    .required(true)
                                    .child(
                                        div()
                                            .debug_selector(|| "nodepool-compose-name".into())
                                            .child(Input::new(&name_input).small()),
                                    ),
                            )
                            .child(
                                field()
                                    .label(tr(lang, "profiles.nodepool.compose.rule_suite"))
                                    .child(h_flex().gap_1p5().flex_wrap().children(
                                        ComposedRulePreset::ALL.map(|preset| {
                                            let selected = active_preset == preset;
                                            let id = preset.id();
                                            let state_preset = dialog_state.clone();
                                            Button::new(id)
                                                .debug_selector(move || id.into())
                                                .xsmall()
                                                .h(control_height)
                                                .px(px(9.))
                                                .text_size(px(11.5))
                                                .outline()
                                                .cursor_pointer()
                                                .label(tr(lang, preset.label_key()))
                                                .when(selected, |b| {
                                                    b.bg(cx.theme().accent)
                                                        .border_color(cx.theme().list_active_border)
                                                        .text_color(cx.theme().accent_foreground)
                                                        .font_medium()
                                                })
                                                .on_click(move |_, _, cx| {
                                                    state_preset.update(cx, |state, cx| {
                                                        state.preset = preset;
                                                        cx.notify();
                                                    });
                                                })
                                        }),
                                    )),
                            ),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1p5()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_medium()
                                            .font_features(appearance::tabular_nums())
                                            .text_color(cx.theme().foreground)
                                            .child(fixed_label),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(cx.theme().muted_foreground)
                                            .child(tr(
                                                lang,
                                                "profiles.nodepool.compose.add_nodes_hint",
                                            )),
                                    ),
                            )
                            .child(if manual_nodes.is_empty() {
                                div()
                                    .w_full()
                                    .px_2p5()
                                    .py_2()
                                    .rounded(px(8.))
                                    .bg(appearance::well_background(cx))
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(tr(lang, "profiles.nodepool.compose.empty_manual"))
                                    .into_any_element()
                            } else {
                                div()
                                    .w_full()
                                    .rounded(px(8.))
                                    .bg(appearance::well_background(cx))
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .id("nodepool-compose-fixed-well")
                                            .w_full()
                                            .max_h(px(120.))
                                            .p_2()
                                            .overflow_y_scrollbar()
                                            .child(
                                                h_flex().w_full().gap_1p5().flex_wrap().children(
                                                    manual_nodes.into_iter().map(
                                                        |(node_id, node_name)| {
                                                            let selected =
                                                                fixed_node_ids.contains(&node_id);
                                                            let toggle_id = node_id.clone();
                                                            let state_fixed = dialog_state.clone();
                                                            let btn_id = format!(
                                                                "nodepool-compose-fixed-{node_id}"
                                                            );
                                                            Button::new(SharedString::from(btn_id))
                                                                .xsmall()
                                                                .h(px(24.))
                                                                .px(px(8.))
                                                                .outline()
                                                                .cursor_pointer()
                                                                .label(node_name)
                                                                .when(selected, |b| {
                                                                    b.bg(cx.theme().accent)
                                                                        .border_color(
                                                                            cx.theme()
                                                                                .list_active_border,
                                                                        )
                                                                        .text_color(
                                                                            cx.theme()
                                                                                .accent_foreground,
                                                                        )
                                                                        .font_medium()
                                                                })
                                                                .on_click(move |_, _, cx| {
                                                                    state_fixed.update(
                                                                        cx,
                                                                        |state, cx| {
                                                                            if let Some(pos) = state
                                                                                .fixed_node_ids
                                                                                .iter()
                                                                                .position(|id| {
                                                                                    id == &toggle_id
                                                                                })
                                                                            {
                                                                                state
                                                                                    .fixed_node_ids
                                                                                    .remove(pos);
                                                                            } else {
                                                                                state
                                                                                    .fixed_node_ids
                                                                                    .push(
                                                                                        toggle_id
                                                                                            .clone(
                                                                                            ),
                                                                                    );
                                                                            }
                                                                            state
                                                                                .submission
                                                                                .update(
                                                                                    cx,
                                                                                    |state, _| {
                                                                                        state
                                                                                            .error =
                                                                                            None
                                                                                    },
                                                                                );
                                                                            cx.notify();
                                                                        },
                                                                    );
                                                                })
                                                        },
                                                    ),
                                                ),
                                            ),
                                    )
                                    .into_any_element()
                            }),
                    )
                    .when(!exact_sources.is_empty(), |body| {
                        body.child(
                            v_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_medium()
                                        .child(tr(lang, "profiles.compose.selection")),
                                )
                                .children(exact_sources.into_iter().map(|line| {
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(line)
                                })),
                        )
                    })
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(cx.theme().foreground)
                                    .child(tr(lang, "profiles.nodepool.compose.dynamic_sources")),
                            )
                            .child(if source_profiles.is_empty() {
                                div()
                                    .w_full()
                                    .px_2p5()
                                    .py_2()
                                    .rounded(px(8.))
                                    .bg(appearance::well_background(cx))
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(tr(lang, "profiles.nodepool.compose.empty_profiles"))
                                    .into_any_element()
                            } else {
                                div()
                                    .w_full()
                                    .rounded(px(8.))
                                    .bg(appearance::well_background(cx))
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .id("nodepool-compose-sources-well")
                                            .w_full()
                                            .max_h(px(120.))
                                            .p_2()
                                            .overflow_y_scrollbar()
                                            .child(
                                                h_flex().w_full().gap_1p5().flex_wrap().children(
                                                    source_profiles.into_iter().map(
                                                        |(pid, pname, remote)| {
                                                            let selected =
                                                                source_profile_ids.contains(&pid);
                                                            let toggle_pid = pid.clone();
                                                            let state_src = dialog_state.clone();
                                                            let kind_tag = tr(
                                                                lang,
                                                                if remote {
                                                                    "profiles.source.remote"
                                                                } else {
                                                                    "profiles.source.local"
                                                                },
                                                            );
                                                            Button::new(SharedString::from(
                                                                format!(
                                                                    "nodepool-compose-src-{pid}"
                                                                ),
                                                            ))
                                                            .xsmall()
                                                            .h(px(24.))
                                                            .px(px(8.))
                                                            .outline()
                                                            .cursor_pointer()
                                                            .label(format!("{pname} · {kind_tag}"))
                                                            .when(selected, |b| {
                                                                b.bg(cx.theme().accent)
                                                                    .border_color(
                                                                        cx.theme()
                                                                            .list_active_border,
                                                                    )
                                                                    .text_color(
                                                                        cx.theme()
                                                                            .accent_foreground,
                                                                    )
                                                                    .font_medium()
                                                            })
                                                            .on_click(move |_, _, cx| {
                                                                state_src.update(
                                                                    cx,
                                                                    |state, cx| {
                                                                        if !state
                                                                            .source_profile_ids
                                                                            .remove(&toggle_pid)
                                                                        {
                                                                            state
                                                                                .source_profile_ids
                                                                                .insert(
                                                                                    toggle_pid
                                                                                        .clone(),
                                                                                );
                                                                        }
                                                                        state.submission.update(
                                                                            cx,
                                                                            |state, _| {
                                                                                state.error = None
                                                                            },
                                                                        );
                                                                        cx.notify();
                                                                    },
                                                                );
                                                            })
                                                        },
                                                    ),
                                                ),
                                            ),
                                    )
                                    .into_any_element()
                            })
                            .child(
                                h_flex()
                                    .w_full()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .debug_selector(|| "nodepool-compose-include".into())
                                            .flex_1()
                                            .min_w_0()
                                            .child(gpui_kit::Styled::h(
                                                Input::new(&include_input).small(),
                                                control_height,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .debug_selector(|| "nodepool-compose-exclude".into())
                                            .flex_1()
                                            .min_w_0()
                                            .child(gpui_kit::Styled::h(
                                                Input::new(&exclude_input).small(),
                                                control_height,
                                            )),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .gap_1()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(cx.theme().muted_foreground)
                                            .child(tr(lang, "profiles.nodepool.compose.protocols")),
                                    )
                                    .children(COMPOSE_PROTOCOL_CHOICES.map(|proto| {
                                        let selected = protocols.contains(proto);
                                        let state_proto = dialog_state.clone();
                                        Button::new(SharedString::from(format!(
                                            "nodepool-compose-proto-{proto}"
                                        )))
                                        .xsmall()
                                        .h(px(22.))
                                        .px(px(6.))
                                        .outline()
                                        .cursor_pointer()
                                        .label(proto.to_ascii_uppercase())
                                        .when(selected, |b| {
                                            b.bg(cx.theme().accent)
                                                .border_color(cx.theme().list_active_border)
                                                .text_color(cx.theme().accent_foreground)
                                                .font_medium()
                                        })
                                        .on_click(
                                            move |_, _, cx| {
                                                state_proto.update(cx, |state, cx| {
                                                    if !state.protocols.remove(proto) {
                                                        state.protocols.insert(proto.to_owned());
                                                    }
                                                    cx.notify();
                                                });
                                            },
                                        )
                                    })),
                            ),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .gap(px(3.))
                            .pl(px(8.))
                            .border_l_2()
                            .border_color(cx.theme().border)
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(cx.theme().foreground)
                                    .child(tr(lang, "profiles.nodepool.compose.dns_note")),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(tr(lang, "profiles.nodepool.compose.quote")),
                            ),
                    ),
            )
            .on_ok(move |_, _, cx| submit_compose_dialog(&state_ok, &view_ok, lang, cx))
            .footer(
                v_flex()
                    .w_full()
                    .gap_2()
                    .when_some(error, |footer, message| {
                        footer.child(
                            div()
                                .debug_selector(|| "nodepool-dialog-error".into())
                                .child(Alert::error("nodepool-compose-error", message)),
                        )
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("nodepool-compose-cancel")
                                    .debug_selector(|| "nodepool-compose-cancel".into())
                                    .outline()
                                    .cursor_pointer()
                                    .label(tr(lang, "common.cancel"))
                                    .on_click(|_, window, cx| {
                                        window.close_dialog(cx);
                                    }),
                            )
                            .child(
                                Button::new("nodepool-compose-submit")
                                    .debug_selector(|| "nodepool-compose-submit".into())
                                    .loading(submission.read(cx).pending)
                                    .disabled(submission.read(cx).pending)
                                    .primary()
                                    .cursor_pointer()
                                    .label(tr(lang, "profiles.nodepool.compose.submit"))
                                    .on_click(move |_, _, cx| {
                                        submit_compose_dialog(
                                            &state_submit,
                                            &view_submit,
                                            lang,
                                            cx,
                                        );
                                    }),
                            ),
                    ),
            )
    });
}

pub(crate) fn open_node_detail_dialog(
    view: &mut MainView,
    node: McpNodePoolEntry,
    window: &mut Window,
    cx: &mut Context<MainView>,
) {
    let lang = view.lang();
    let view_entity = cx.entity();
    let readonly = is_provider_readonly(&node);
    let delay_ref = node_delay_ref(&node);
    let live_delay = if view.state.node_delay_errors.contains_key(&delay_ref) {
        None
    } else {
        view.state
            .node_delays
            .get(&delay_ref)
            .copied()
            .or(node.delay_ms)
    };
    let redacted_yaml = (!readonly)
        .then(|| format_node_redacted_yaml(&node))
        .flatten();
    let yaml_editor = redacted_yaml.as_ref().map(|yaml| {
        cx.new(|cx| {
            EditorState::new(window, cx)
                .language("yaml")
                .default_value(yaml.clone())
        })
    });
    let title = format!(
        "{} — {}",
        tr(lang, "profiles.nodepool.detail.title"),
        effective_node_name(&node)
    );
    let address = extract_node_address(&node);
    let source_detail = format_node_source(&node);
    let short_id = format_node_short_id(&node);

    window.open_dialog(cx, move |dialog, window, cx| {
        let mono = cx.theme().mono_font_family.clone();
        let border = cx.theme().border;
        let well_bg = appearance::well_background(cx);
        let (origin_label, origin_color) = match node.origin.as_str() {
            "manual" => (
                tr(lang, "profiles.nodepool.origin.manual"),
                cx.theme().primary,
            ),
            "provider" => (
                tr(lang, "profiles.nodepool.origin.provider"),
                cx.theme().warning,
            ),
            _ => (
                tr(lang, "profiles.nodepool.origin.subscription"),
                cx.theme().muted_foreground,
            ),
        };
        let source_display = match &source_detail {
            Some(detail) => format!("{origin_label} · {detail}"),
            None => origin_label.to_owned(),
        };
        let copy_id_value = node
            .node_id
            .clone()
            .unwrap_or_else(|| node.node_ref.clone());
        let copy_ref_value = node.node_ref.clone();
        let secrets_ref = node.node_ref.clone();
        let secrets_name = node.name.clone();
        let view_secrets = view_entity.clone();
        let yaml_for_copy = redacted_yaml.clone();

        let mut identity_card = v_flex()
            .w_full()
            .rounded(px(8.))
            .bg(well_bg)
            .border_1()
            .border_color(border)
            .px_3()
            .py_2()
            .gap_1p5()
            .child(detail_meta_row(
                tr(lang, "profiles.nodepool.detail.source"),
                div()
                    .text_xs()
                    .text_color(cx.theme().foreground)
                    .child(source_display)
                    .into_any_element(),
                cx,
            ))
            .child(detail_meta_row(
                tr(lang, "profiles.nodepool.detail.node_id"),
                h_flex()
                    .min_w_0()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(mono.clone())
                            .text_xs()
                            .text_color(cx.theme().foreground)
                            .child(short_id.clone()),
                    )
                    .child(
                        Button::new("nodepool-detail-copy-id")
                            .ghost()
                            .xsmall()
                            .w(px(22.))
                            .h(px(22.))
                            .icon(IconName::Copy)
                            .tooltip(tr(lang, "profiles.nodepool.detail.copy_id"))
                            .accessibility_label(tr(lang, "profiles.nodepool.detail.copy_id"))
                            .cursor_pointer()
                            .on_click(move |_, window, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    copy_id_value.clone(),
                                ));
                                window.push_notification(
                                    Notification::success(tr(lang, "common.copied")),
                                    cx,
                                );
                            }),
                    )
                    .into_any_element(),
                cx,
            ))
            .child(detail_meta_row(
                tr(lang, "profiles.nodepool.detail.node_ref"),
                h_flex()
                    .min_w_0()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(mono.clone())
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(node.node_ref.clone()),
                    )
                    .child(
                        Button::new("nodepool-detail-copy-ref")
                            .ghost()
                            .xsmall()
                            .w(px(22.))
                            .h(px(22.))
                            .icon(IconName::Copy)
                            .tooltip(tr(lang, "common.copy"))
                            .accessibility_label(tr(lang, "common.copy"))
                            .cursor_pointer()
                            .on_click(move |_, window, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    copy_ref_value.clone(),
                                ));
                                window.push_notification(
                                    Notification::success(tr(lang, "common.copied")),
                                    cx,
                                );
                            }),
                    )
                    .into_any_element(),
                cx,
            ))
            .child(detail_meta_row(
                tr(lang, "profiles.nodepool.detail.protocol"),
                div()
                    .font_family(mono.clone())
                    .text_xs()
                    .text_color(cx.theme().foreground)
                    .child(node.protocol.to_ascii_uppercase())
                    .into_any_element(),
                cx,
            ));

        if let Some(addr) = &address {
            identity_card = identity_card.child(detail_meta_row(
                tr(lang, "profiles.nodepool.detail.address"),
                div()
                    .font_family(mono.clone())
                    .font_features(appearance::tabular_nums())
                    .text_xs()
                    .text_color(cx.theme().foreground)
                    .child(addr.clone())
                    .into_any_element(),
                cx,
            ));
        }

        if let Some(fp) = &node.content_fp {
            identity_card = identity_card.child(detail_meta_row(
                tr(lang, "profiles.nodepool.detail.content_fp"),
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(mono.clone())
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(fp.clone())
                    .into_any_element(),
                cx,
            ));
        }

        if let Some(ts) = node.updated_at {
            let formatted = format::updated_at(lang, ts);
            if !formatted.is_empty() {
                identity_card = identity_card.child(detail_meta_row(
                    tr(lang, "profiles.nodepool.detail.updated_at"),
                    div()
                        .font_features(appearance::tabular_nums())
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(formatted)
                        .into_any_element(),
                    cx,
                ));
            }
        }

        let telemetry_section = if readonly {
            div()
                .w_full()
                .px_3()
                .py_2()
                .rounded(px(8.))
                .bg(well_bg)
                .border_1()
                .border_color(border)
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(tr(
                    lang,
                    "profiles.nodepool.detail.telemetry_provider_readonly",
                ))
                .into_any_element()
        } else if let Some(tel) = &node.telemetry {
            let mut box_el = v_flex()
                .w_full()
                .px_3()
                .py_2()
                .rounded(px(8.))
                .bg(well_bg)
                .border_1()
                .border_color(border)
                .gap_1p5();
            if let Some(v4) = &tel.ipv4 {
                box_el = box_el.child(render_detail_observation("IPv4", v4, lang, &mono, cx));
            }
            if let Some(v6) = &tel.ipv6 {
                box_el = box_el.child(render_detail_observation("IPv6", v6, lang, &mono, cx));
            }
            let probed_str = format::updated_at(lang, tel.probed_at);
            if !probed_str.is_empty() || tel.revision_stale {
                box_el = box_el.child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_features(appearance::tabular_nums())
                                .text_color(cx.theme().muted_foreground)
                                .child(probed_str),
                        )
                        .when(tel.revision_stale, |row| {
                            row.child(semantic_badge(
                                tr(lang, "profiles.nodepool.telemetry_stale"),
                                cx.theme().warning,
                                cx,
                            ))
                        }),
                );
            }
            box_el.into_any_element()
        } else {
            div()
                .w_full()
                .px_3()
                .py_2()
                .rounded(px(8.))
                .bg(well_bg)
                .border_1()
                .border_color(border)
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(tr(lang, "profiles.nodepool.detail.telemetry_none"))
                .into_any_element()
        };

        let references_section = if node.references.is_empty() {
            div()
                .w_full()
                .px_3()
                .py_2()
                .rounded(px(8.))
                .bg(well_bg)
                .border_1()
                .border_color(border)
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(tr(lang, "profiles.nodepool.unreferenced"))
                .into_any_element()
        } else {
            v_flex()
                .w_full()
                .px_3()
                .py_2()
                .rounded(px(8.))
                .bg(well_bg)
                .border_1()
                .border_color(border)
                .gap_1()
                .children(node.references.iter().map(|r| {
                    let scope = r.profile_name.as_deref().unwrap_or(r.scope.as_str());
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(cx.theme().foreground)
                                .child(format!("{scope} · {}", r.step_name)),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_family(mono.clone())
                                .text_size(px(11.))
                                .text_color(cx.theme().muted_foreground)
                                .child(r.step_id.clone()),
                        )
                }))
                .into_any_element()
        };

        let yaml_section = if readonly {
            v_flex()
                .w_full()
                .gap_1p5()
                .child(detail_section_label(
                    tr(lang, "profiles.nodepool.detail.section_yaml"),
                    cx,
                ))
                .child(
                    div()
                        .debug_selector(|| "nodepool-detail-provider-notice".into())
                        .w_full()
                        .px_3()
                        .py_2()
                        .rounded(px(8.))
                        .bg(well_bg)
                        .border_1()
                        .border_color(border)
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(lang, "profiles.nodepool.detail.provider_no_yaml")),
                )
                .into_any_element()
        } else {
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
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(detail_section_label(
                                    tr(lang, "profiles.nodepool.detail.section_yaml"),
                                    cx,
                                ))
                                .child(semantic_badge(
                                    tr(lang, "profiles.nodepool.detail.redacted_badge"),
                                    cx.theme().muted_foreground,
                                    cx,
                                )),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .when_some(yaml_for_copy, |row, yaml_text| {
                                    row.child(
                                        Button::new("nodepool-detail-copy-yaml")
                                            .debug_selector(|| "nodepool-detail-copy-yaml".into())
                                            .ghost()
                                            .xsmall()
                                            .h(px(24.))
                                            .px(px(8.))
                                            .icon(IconName::Copy)
                                            .label(tr(lang, "profiles.nodepool.detail.copy_yaml"))
                                            .cursor_pointer()
                                            .on_click(move |_, window, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    yaml_text.clone(),
                                                ));
                                                window.push_notification(
                                                    Notification::success(tr(
                                                        lang,
                                                        "common.copied",
                                                    )),
                                                    cx,
                                                );
                                            }),
                                    )
                                })
                                .child(
                                    Button::new("nodepool-detail-show-secrets")
                                        .debug_selector(|| "nodepool-detail-show-secrets".into())
                                        .outline()
                                        .xsmall()
                                        .h(px(24.))
                                        .px(px(8.))
                                        .icon(IconName::Eye)
                                        .label(tr(lang, "profiles.nodepool.detail.show_secrets"))
                                        .cursor_pointer()
                                        .on_click(move |_, window, cx| {
                                            view_secrets.update(cx, |this, cx| {
                                                this.request_node_yaml(
                                                    secrets_ref.clone(),
                                                    secrets_name.clone(),
                                                    window,
                                                    cx,
                                                );
                                            });
                                        }),
                                ),
                        ),
                )
                .child(if let Some(editor) = &yaml_editor {
                    div()
                        .debug_selector(|| "nodepool-detail-yaml".into())
                        .w_full()
                        .h(px(220.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(border)
                        .overflow_hidden()
                        .font_family(mono.clone())
                        .text_xs()
                        .child(Editor::new(editor).readonly(true).h_full())
                        .into_any_element()
                } else {
                    div()
                        .debug_selector(|| "nodepool-detail-yaml-empty".into())
                        .w_full()
                        .px_3()
                        .py_2()
                        .rounded(px(8.))
                        .bg(well_bg)
                        .border_1()
                        .border_color(border)
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(lang, "profiles.nodepool.detail.yaml_unavailable"))
                        .into_any_element()
                })
                .into_any_element()
        };

        dialog
            .title(title.clone())
            .width(rems(38.).to_pixels(window.rem_size()))
            .child(
                v_flex()
                    .debug_selector(|| "nodepool-detail-dialog".into())
                    .w_full()
                    .gap_3()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap_1p5()
                            .flex_wrap()
                            .child(semantic_badge(origin_label, origin_color, cx))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(px(4.))
                                    .bg(cx.theme().muted.opacity(0.8))
                                    .font_family(mono.clone())
                                    .text_size(px(10.5))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(node.protocol.to_ascii_uppercase()),
                            )
                            .when(node.hidden, |row| {
                                row.child(tag_pill(
                                    tr(lang, "profiles.nodepool.hidden_badge"),
                                    false,
                                    cx,
                                ))
                            })
                            .when_some(live_delay.filter(|ms| *ms > 0), |row, ms| {
                                row.child(
                                    semantic_badge(
                                        format!("{ms} ms"),
                                        appearance::delay_color(ms, cx),
                                        cx,
                                    )
                                    .font_features(appearance::tabular_nums()),
                                )
                            })
                            .children(node.tags.iter().map(|tag| tag_pill(tag.clone(), false, cx))),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1p5()
                            .child(detail_section_label(
                                tr(lang, "profiles.nodepool.detail.section_identity"),
                                cx,
                            ))
                            .child(identity_card),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1p5()
                            .child(detail_section_label(
                                tr(lang, "profiles.nodepool.detail.section_telemetry"),
                                cx,
                            ))
                            .child(telemetry_section),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1p5()
                            .child(detail_section_label(
                                tr(lang, "profiles.nodepool.detail.section_references"),
                                cx,
                            ))
                            .child(references_section),
                    )
                    .child(yaml_section),
            )
            .on_ok(|_, _, _| false)
            .footer(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(if readonly {
                        div().into_any_element()
                    } else {
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(11.))
                            .text_color(cx.theme().muted_foreground)
                            .child(tr(lang, "profiles.nodepool.detail.redacted_note"))
                            .into_any_element()
                    })
                    .child(
                        Button::new("nodepool-detail-close")
                            .debug_selector(|| "nodepool-detail-close".into())
                            .outline()
                            .cursor_pointer()
                            .label(tr(lang, "common.close"))
                            .on_click(|_, window, cx| {
                                window.close_dialog(cx);
                            }),
                    ),
            )
    });
}

fn detail_section_label(label: &'static str, cx: &App) -> Div {
    div()
        .text_xs()
        .font_semibold()
        .text_color(cx.theme().foreground)
        .child(label)
}

fn detail_meta_row(label: &'static str, value: AnyElement, cx: &App) -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .flex_shrink_0()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(h_flex().flex_1().min_w_0().justify_end().child(value))
}

fn render_detail_observation(
    family: &'static str,
    obs: &McpIpFamilyObservation,
    lang: Lang,
    mono: &SharedString,
    cx: &App,
) -> Div {
    let location = [
        obs.country_code.as_deref().or(obs.country.as_deref()),
        obs.city.as_deref(),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");

    let mut meta_parts = Vec::new();
    if let Some(asn) = obs.asn.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        meta_parts.push(asn.to_owned());
    }
    if let Some(org) = obs.org.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        meta_parts.push(org.to_owned());
    }
    if !obs.provider_id.trim().is_empty() {
        meta_parts.push(i18n::fmt(
            lang,
            "profiles.nodepool.detail.probed_via",
            &[("provider", obs.provider_id.trim())],
        ));
    }

    v_flex()
        .w_full()
        .gap(px(2.))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap_1p5()
                .flex_wrap()
                .child(tag_pill(family, false, cx))
                .child(
                    div()
                        .font_family(mono.clone())
                        .font_features(appearance::tabular_nums())
                        .text_xs()
                        .text_color(cx.theme().foreground)
                        .child(obs.ip.clone()),
                )
                .when(!location.is_empty(), |row| {
                    row.child(tag_pill(location, false, cx))
                })
                .when_some(obs.ip_type.as_deref(), |row, kind| {
                    row.child(render_ip_type_pill(kind, lang, cx))
                }),
        )
        .when(!meta_parts.is_empty(), |col| {
            col.child(
                div()
                    .text_size(px(11.))
                    .text_color(cx.theme().muted_foreground)
                    .child(meta_parts.join(" · ")),
            )
        })
}

/// Encapsulated node-pool delay cache & addressing key.
/// Static subscriptions temporarily use `sub:<profile_id>:<name>` for precise
/// addressing; manual (`manual:<node_id>`) and provider
/// (`provider:<profile_id>:<provider>:<name>`) use `node.node_ref`.
pub(crate) fn node_delay_ref(node: &McpNodePoolEntry) -> String {
    if node.origin == "subscription"
        && let Some(profile_id) = node
            .profile_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        && !node.name.trim().is_empty()
    {
        return crate::domain::format_subscription_delay_ref(profile_id, node.name.trim());
    }
    node.node_ref.clone()
}

pub(crate) fn trigger_batch_delay_test(
    view: &mut MainView,
    window: &mut Window,
    cx: &mut Context<MainView>,
) {
    let lang = view.lang();
    let core_online = view.state.core_status != CoreStatus::Offline;
    let filter = view.profiles_page.node_pool.source_filter;
    let include_hidden = view.state.nodes_include_hidden;
    let selected_refs = &view.profiles_page.node_pool.selected_refs;

    let mut targets: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut skipped_offline_provider = false;

    let use_selection = !selected_refs.is_empty();
    for node in &view.state.nodes {
        if use_selection {
            if !selected_refs.contains(&node.node_ref) {
                continue;
            }
        } else {
            if !include_hidden && node.hidden {
                continue;
            }
            if !matches_source_filter(&node.origin, filter) {
                continue;
            }
        }
        if is_provider_readonly(node) && !core_online {
            skipped_offline_provider = true;
            continue;
        }
        let delay_ref = node_delay_ref(node);
        if !delay_ref.trim().is_empty() && seen.insert(delay_ref.clone()) {
            targets.push(delay_ref);
            if targets.len() >= BATCH_DELAY_MAX_TARGETS {
                break;
            }
        }
    }

    if targets.is_empty() {
        let notice = if skipped_offline_provider && !core_online {
            Notification::warning(tr(lang, "profiles.nodepool.core_offline_notice"))
        } else {
            Notification::info(tr(lang, "profiles.nodepool.batch_delay_empty"))
        };
        window.push_notification(notice, cx);
        return;
    }

    let count = targets.len();
    view.dispatch(
        UiAction::TestNodeDelay {
            node_refs: targets,
            url: DELAY_TEST_URL.into(),
            timeout_ms: DELAY_TEST_TIMEOUT_MS,
        },
        cx,
    );
    window.push_notification(
        Notification::info(i18n::fmt(
            lang,
            "profiles.nodepool.batch_delay_started",
            &[("count", &count.to_string())],
        )),
        cx,
    );
}

fn is_provider_readonly(node: &McpNodePoolEntry) -> bool {
    node.origin == "provider"
}

pub(crate) fn matches_source_filter(origin: &str, filter: NodeSourceFilter) -> bool {
    match filter {
        NodeSourceFilter::All => true,
        NodeSourceFilter::Manual => origin == "manual",
        NodeSourceFilter::Subscription => origin == "subscription",
        NodeSourceFilter::Provider => origin == "provider",
    }
}

pub(crate) fn format_node_short_id(node: &McpNodePoolEntry) -> String {
    if node.origin == "manual" {
        if let Some(id) = node
            .node_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return id.to_owned();
        }
    } else if node.origin == "subscription" {
        let raw_hash = node
            .content_fp
            .as_deref()
            .and_then(|fp| fp.rsplit(':').next())
            .or_else(|| node.node_ref.rsplit(':').next())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(hash) = raw_hash {
            let short: String = hash.chars().take(8).collect();
            return format!("#{short}");
        }
    }
    node.node_ref.clone()
}

pub(crate) fn format_node_source(node: &McpNodePoolEntry) -> Option<String> {
    fn non_empty(opt: Option<&str>) -> Option<&str> {
        opt.map(str::trim).filter(|s| !s.is_empty())
    }
    if node.origin == "provider" {
        let provider = non_empty(node.provider.as_deref());
        let profile = non_empty(node.profile_name.as_deref())
            .or_else(|| non_empty(node.profile_id.as_deref()));
        match (provider, profile) {
            (Some(prov), Some(prof)) if prov != prof => Some(format!("{prov} · {prof}")),
            (Some(prov), _) => Some(prov.to_owned()),
            (None, Some(prof)) => Some(prof.to_owned()),
            (None, None) => None,
        }
    } else if node.origin == "subscription" {
        non_empty(node.profile_name.as_deref())
            .or_else(|| non_empty(node.profile_id.as_deref()))
            .map(str::to_owned)
    } else {
        None
    }
}

pub(crate) fn extract_node_address(node: &McpNodePoolEntry) -> Option<String> {
    if let Some(map) = node.proxy.as_ref().and_then(|v| v.as_object())
        && let Some(server) = map
            .get("server")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        let port = map.get("port").and_then(|v| {
            v.as_u64().map(|p| p.to_string()).or_else(|| {
                v.as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            })
        });
        return Some(match port {
            Some(port) if server.contains(':') && !server.starts_with('[') => {
                format!("[{server}]:{port}")
            }
            Some(port) => format!("{server}:{port}"),
            None => server.to_owned(),
        });
    }
    node.endpoint_fp
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|fp| fp.split_once(':').map(|(_, rest)| rest.trim()))
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub(crate) fn format_node_redacted_yaml(node: &McpNodePoolEntry) -> Option<String> {
    let proxy = node.proxy.as_ref()?;
    serde_yaml::to_string(proxy)
        .ok()
        .map(|s| s.trim_end().to_owned())
        .filter(|s| !s.is_empty())
}

pub(crate) fn matches_search(node: &McpNodePoolEntry, query: &str) -> bool {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return true;
    }
    if node.name.to_ascii_lowercase().contains(&q)
        || node.protocol.to_ascii_lowercase().contains(&q)
        || node.node_ref.to_ascii_lowercase().contains(&q)
        || format_node_short_id(node).to_ascii_lowercase().contains(&q)
        || node
            .node_id
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase().contains(&q))
        || node
            .display_name
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase().contains(&q))
        || node
            .profile_id
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase().contains(&q))
        || node
            .profile_name
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase().contains(&q))
        || node
            .provider
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase().contains(&q))
        || node
            .content_fp
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase().contains(&q))
        || node
            .endpoint_fp
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase().contains(&q))
        || node
            .tags
            .iter()
            .any(|tag| tag.to_ascii_lowercase().contains(&q))
    {
        return true;
    }
    if let Some(tel) = &node.telemetry {
        for obs in [tel.ipv4.as_ref(), tel.ipv6.as_ref()].into_iter().flatten() {
            if observation_matches_query(obs, &q) {
                return true;
            }
        }
    }
    false
}

fn observation_matches_query(obs: &McpIpFamilyObservation, query: &str) -> bool {
    obs.ip.to_ascii_lowercase().contains(query)
        || obs
            .asn
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase().contains(query))
        || obs
            .org
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase().contains(query))
        || obs
            .country
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase().contains(query))
        || obs
            .country_code
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase().contains(query))
        || obs
            .city
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase().contains(query))
        || obs
            .ip_type
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase().contains(query))
}

pub(crate) fn split_import_input(raw: &str) -> (Option<String>, Option<String>) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (None, None);
    }
    let before_fragment = trimmed.split('#').next().unwrap_or(trimmed);
    let looks_like_uri = !trimmed.contains('\n')
        && !trimmed.starts_with('-')
        && before_fragment.contains("://")
        && !before_fragment.contains(": ");
    if looks_like_uri {
        (Some(trimmed.to_owned()), None)
    } else {
        (None, Some(raw.to_owned()))
    }
}

pub(crate) fn effective_node_name(node: &McpNodePoolEntry) -> &str {
    if let Some(display) = node
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        display
    } else if !node.name.trim().is_empty() {
        node.name.trim()
    } else {
        node.node_id.as_deref().unwrap_or(node.node_ref.as_str())
    }
}

pub(crate) fn parse_tags_csv(raw: &str) -> Vec<String> {
    let mut tags = Vec::new();
    let mut seen = HashSet::new();
    for piece in raw.split([',', '，']) {
        let trimmed = piece.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_owned()) {
            tags.push(trimmed.to_owned());
        }
    }
    tags
}

fn active_ip_provider_display(settings: &IpProviderSettings, lang: Lang) -> String {
    match settings.active {
        IpProviderKind::Auto => tr(lang, "test.ip_provider.preset.auto").to_owned(),
        IpProviderKind::Cloudflare => tr(lang, "test.ip_provider.preset.cloudflare").to_owned(),
        IpProviderKind::IpSb => tr(lang, "test.ip_provider.preset.ip_sb").to_owned(),
        IpProviderKind::IpInfo => tr(lang, "test.ip_provider.preset.ip_info").to_owned(),
        IpProviderKind::IpApiCo => tr(lang, "test.ip_provider.preset.ip_api_co").to_owned(),
        IpProviderKind::Ipify => tr(lang, "test.ip_provider.preset.ipify").to_owned(),
        IpProviderKind::Custom => {
            let name = settings.custom.name.trim();
            if name.is_empty() {
                tr(lang, "test.ip_provider.preset.custom").to_owned()
            } else {
                name.to_owned()
            }
        }
    }
}

pub fn render_node_pool(
    view: &MainView,
    window: &mut Window,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let sidebar_width = if view.sidebar_collapsed() {
        metrics::SIDEBAR_COLLAPSED_WIDTH
    } else {
        metrics::SIDEBAR_EXPANDED_WIDTH
    };
    let chrome_inset = metrics::WINDOW_INSET + 2.;
    let content_width =
        (f32::from(window.bounds().size.width) - sidebar_width - chrome_inset).max(0.);
    let layout = table_layout_for_width(content_width);

    let inputs = window.use_keyed_state("profiles-nodepool-inputs", cx, |window, cx| {
        NodePoolInputs::new(lang, window, cx)
    });
    if inputs.read(cx).lang != lang {
        inputs.update(cx, |state, cx| {
            state.sync_placeholders(lang, window, cx);
        });
    }

    let search_input = inputs.read(cx).search.clone();
    let search_query = search_input.read(cx).value().to_string();
    let source_filter = view.profiles_page.node_pool.source_filter;
    let include_hidden = view.state.nodes_include_hidden;
    let hidden_count = view.state.nodes.iter().filter(|n| n.hidden).count()
        + view.state.nodes_hidden_filtered_count;

    let filtered_nodes: Vec<&McpNodePoolEntry> = view
        .state
        .nodes
        .iter()
        .filter(|node| include_hidden || !node.hidden)
        .filter(|node| matches_source_filter(&node.origin, source_filter))
        .filter(|node| matches_search(node, &search_query))
        .collect();

    let visible_selectable_refs: Vec<String> = filtered_nodes
        .iter()
        .filter(|n| !is_provider_readonly(n))
        .map(|n| n.node_ref.clone())
        .collect();

    let selected_non_provider_count = view
        .state
        .nodes
        .iter()
        .filter(|n| {
            (include_hidden || !n.hidden)
                && !is_provider_readonly(n)
                && view
                    .profiles_page
                    .node_pool
                    .selected_refs
                    .contains(&n.node_ref)
        })
        .count();

    let all_visible_selected = !visible_selectable_refs.is_empty()
        && visible_selectable_refs
            .iter()
            .all(|r| view.profiles_page.node_pool.selected_refs.contains(r));

    let filter_toolbar = render_filter_toolbar(
        view,
        &search_input,
        source_filter,
        include_hidden,
        hidden_count,
        layout,
        hairline,
        cx,
    );

    let probe_failed_banner = view
        .state
        .node_probe_failed_batch_count
        .map(|failed_count| {
            let count_str = failed_count.to_string();
            h_flex()
                .debug_selector(|| "nodepool-probe-failed-notice".into())
                .w_full()
                .flex_shrink_0()
                .px(px(metrics::PAGE_INSET))
                .py(px(6.))
                .gap_2()
                .items_center()
                .justify_between()
                .bg(cx.theme().warning.opacity(0.08))
                .border_b_1()
                .border_color(hairline)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(cx.theme().warning)
                        .child(i18n::fmt(
                            lang,
                            "profiles.nodepool.probe_all_failed",
                            &[("count", count_str.as_str())],
                        )),
                )
                .child(
                    Button::new("nodepool-dismiss-probe-failed")
                        .debug_selector(|| "nodepool-dismiss-probe-failed".into())
                        .ghost()
                        .xsmall()
                        .w(px(22.))
                        .h(px(22.))
                        .icon(IconName::Close)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state.node_probe_failed_batch_count = None;
                            cx.notify();
                        })),
                )
                .into_any_element()
        });

    let selection_bar = (selected_non_provider_count > 0)
        .then(|| render_selection_bar(view, selected_non_provider_count, hairline, cx));

    let table_header = render_table_header(
        lang,
        all_visible_selected,
        visible_selectable_refs,
        layout,
        hairline,
        cx,
    );

    let table_body = render_table_body(
        view,
        &filtered_nodes,
        &search_input,
        !search_query.trim().is_empty() || source_filter != NodeSourceFilter::All,
        layout,
        hairline,
        cx,
    );

    v_flex()
        .debug_selector(|| "profiles-nodepool-view".into())
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_hidden()
        .when_some(probe_failed_banner, |root, banner| root.child(banner))
        .child(filter_toolbar)
        .when_some(selection_bar, |root, bar| root.child(bar))
        .child(table_header)
        .child(table_body)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_filter_toolbar(
    view: &MainView,
    search_input: &Entity<InputState>,
    source_filter: NodeSourceFilter,
    include_hidden: bool,
    hidden_count: usize,
    layout: TableLayout,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let control_height = px(metrics::TOOLBAR_CONTROL_HEIGHT);
    let search_width = if layout.compact { px(164.) } else { px(220.) };
    let provider_name = active_ip_provider_display(&view.state.ip_provider_settings, lang);
    let provider_tip = tr(lang, "profiles.nodepool.ip_source_tip");

    let source_tabs = h_flex()
        .id("nodepool-source-tabs")
        .debug_selector(|| "nodepool-source-tabs".into())
        .h(control_height)
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(8.))
        .bg(cx.theme().muted)
        .border_1()
        .border_color(cx.theme().border)
        .children(NodeSourceFilter::ALL.map(|tab| {
            let active = source_filter == tab;
            let id = tab.id();
            Button::new(id)
                .debug_selector(move || id.into())
                .ghost()
                .xsmall()
                .label(tr(lang, tab.label_key()))
                .h_full()
                .px_2()
                .text_size(px(12.))
                .rounded(px(6.))
                .border_1()
                .border_color(transparent_black())
                .selected(active)
                .cursor_pointer()
                .when(!active, |btn| btn.text_color(cx.theme().muted_foreground))
                .when(active, |btn| {
                    btn.bg(cx.theme().group_box)
                        .text_color(cx.theme().accent_foreground)
                        .border_color(cx.theme().list_active_border.opacity(0.75))
                        .shadow(appearance::elevated_pill_shadows(cx))
                        .font_medium()
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.profiles_page.node_pool.source_filter != tab {
                        this.profiles_page.node_pool.source_filter = tab;
                        cx.notify();
                    }
                }))
        }));

    let hidden_label = i18n::fmt(
        lang,
        "profiles.nodepool.show_hidden",
        &[("count", &hidden_count.to_string())],
    );

    let toggle_hidden_switch = h_flex()
        .id("nodepool-toggle-hidden-wrap")
        .debug_selector(|| "nodepool-toggle-hidden".into())
        .h(control_height)
        .items_center()
        .flex_shrink_0()
        .child(
            Switch::new("nodepool-toggle-hidden-switch")
                .small()
                .label_side(Side::Right)
                .label(hidden_label)
                .checked(include_hidden)
                .cursor_pointer()
                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                    let next = *checked;
                    this.state.nodes_include_hidden = next;
                    this.dispatch(
                        UiAction::ListNodes {
                            source: "all".into(),
                            include_hidden: next,
                            profile_id: None,
                        },
                        cx,
                    );
                    cx.notify();
                })),
        );

    let compose_btn = Button::new("nodepool-open-compose")
        .debug_selector(|| "nodepool-open-compose".into())
        .small()
        .h(control_height)
        .px(px(10.))
        .text_size(px(12.))
        .outline()
        .cursor_pointer()
        .icon(IconName::FileText)
        .label(tr(lang, "profiles.nodepool.compose.button"))
        .on_click(cx.listener(|this, _, window, cx| {
            open_compose_profile_dialog(this, window, cx);
        }));

    let ip_provider_pill = Button::new("nodepool-ip-provider-indicator")
        .debug_selector(|| "nodepool-ip-provider-indicator".into())
        .small()
        .h(control_height)
        .px(px(9.))
        .text_size(px(12.))
        .ghost()
        .cursor_pointer()
        .tooltip(provider_tip)
        .child(
            h_flex()
                .items_center()
                .gap(px(5.))
                .child(
                    Icon::new(IconName::Globe)
                        .size(px(13.))
                        .text_color(cx.theme().muted_foreground),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(cx.theme().foreground)
                        .child(format!("{provider_name} ▾")),
                ),
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.navigate(Page::Test, cx);
        }));

    h_flex()
        .debug_selector(|| "nodepool-filter-toolbar".into())
        .w_full()
        .flex_shrink_0()
        .px(px(metrics::PAGE_INSET))
        .py(px(8.))
        .gap_2()
        .items_center()
        .justify_between()
        .flex_wrap()
        .bg(cx.theme().background)
        .border_b_1()
        .border_color(hairline)
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(
                    div()
                        .debug_selector(|| "nodepool-search".into())
                        .w(search_width)
                        .h(control_height)
                        .flex_shrink_0()
                        .child(gpui_kit::Styled::h(
                            Input::new(search_input)
                                .small()
                                .cleanable(true)
                                .prefix(Icon::new(IconName::Search).size(px(13.))),
                            control_height,
                        )),
                )
                .child(source_tabs)
                .child(toggle_hidden_switch),
        )
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .flex_shrink_0()
                .child(compose_btn)
                .child(ip_provider_pill),
        )
        .into_any_element()
}

fn render_selection_bar(
    view: &MainView,
    selected_count: usize,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let dark = cx.theme().is_dark();
    let probing = view.state.node_probe_pending;
    let control_height = px(metrics::TOOLBAR_CONTROL_HEIGHT);

    let count_text = i18n::fmt(
        lang,
        "profiles.nodepool.selected_count",
        &[("count", &selected_count.to_string())],
    );

    h_flex()
        .debug_selector(|| "nodepool-selection-bar".into())
        .relative()
        .w_full()
        .flex_shrink_0()
        .px(px(metrics::PAGE_INSET))
        .py(px(7.))
        .gap_3()
        .items_center()
        .justify_between()
        .bg(cx.theme().accent.opacity(if dark { 0.45 } else { 0.55 }))
        .border_b_1()
        .border_color(hairline)
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(3.))
                .bg(cx.theme().primary),
        )
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_size(px(12.))
                        .font_semibold()
                        .font_features(appearance::tabular_nums())
                        .text_color(cx.theme().accent_foreground)
                        .child(count_text),
                )
                .child(
                    Button::new("nodepool-clear-selection")
                        .debug_selector(|| "nodepool-clear-selection".into())
                        .ghost()
                        .xsmall()
                        .cursor_pointer()
                        .label(tr(lang, "profiles.nodepool.clear_selection"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.profiles_page.node_pool.selected_refs.clear();
                            cx.notify();
                        })),
                ),
        )
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .child(
                    Button::new("nodepool-probe-selected")
                        .debug_selector(|| "nodepool-probe-selected".into())
                        .small()
                        .h(control_height)
                        .px(px(10.))
                        .text_size(px(12.))
                        .outline()
                        .loading(probing)
                        .disabled(probing)
                        .when(!probing, |b| b.cursor_pointer())
                        .icon(IconName::Globe)
                        .label(tr(lang, "profiles.nodepool.probe_selected"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let mut node_ids = Vec::new();
                            let mut node_refs = Vec::new();
                            for node in &this.state.nodes {
                                if is_provider_readonly(node)
                                    || !this
                                        .profiles_page
                                        .node_pool
                                        .selected_refs
                                        .contains(&node.node_ref)
                                {
                                    continue;
                                }
                                if let Some(id) = &node.node_id {
                                    node_ids.push(id.clone());
                                } else {
                                    node_refs.push(node.node_ref.clone());
                                }
                            }
                            if !node_ids.is_empty() || !node_refs.is_empty() {
                                this.dispatch(
                                    UiAction::ProbeNodeIp {
                                        node_ids,
                                        node_refs,
                                        timeout_secs: Some(PROBE_DEFAULT_TIMEOUT_SECS),
                                    },
                                    cx,
                                );
                            }
                        })),
                )
                .child(
                    Button::new("nodepool-compose-selected")
                        .debug_selector(|| "nodepool-compose-selected".into())
                        .small()
                        .h(control_height)
                        .px(px(10.))
                        .text_size(px(12.))
                        .primary()
                        .cursor_pointer()
                        .label(tr(lang, "profiles.nodepool.compose_selected"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            open_compose_profile_dialog(this, window, cx);
                        })),
                ),
        )
        .into_any_element()
}

fn render_table_header(
    lang: Lang,
    all_visible_selected: bool,
    visible_selectable_refs: Vec<String>,
    layout: TableLayout,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let disabled = visible_selectable_refs.is_empty();
    let select_all_tip = tr(lang, "profiles.nodepool.select_all").to_owned();

    h_flex()
        .debug_selector(|| "nodepool-table-header".into())
        .w_full()
        .h(px(32.))
        .flex_shrink_0()
        .px(px(metrics::PAGE_INSET))
        .gap(px(layout.gap))
        .items_center()
        .bg(cx.theme().table_head)
        .border_b_1()
        .border_color(hairline)
        .text_size(px(11.))
        .font_medium()
        .text_color(cx.theme().muted_foreground)
        .child(
            h_flex()
                .w(px(layout.checkbox))
                .flex_shrink_0()
                .items_center()
                .child(render_checkbox(
                    "nodepool-select-all",
                    "nodepool-select-all".to_owned(),
                    all_visible_selected,
                    disabled,
                    Some(select_all_tip),
                    cx.listener(move |this, _, _, cx| {
                        if all_visible_selected {
                            for node_ref in &visible_selectable_refs {
                                this.profiles_page.node_pool.selected_refs.remove(node_ref);
                            }
                        } else {
                            for node_ref in &visible_selectable_refs {
                                this.profiles_page
                                    .node_pool
                                    .selected_refs
                                    .insert(node_ref.clone());
                            }
                        }
                        cx.notify();
                    }),
                    cx,
                )),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(layout.name_min))
                .child(tr(lang, "profiles.nodepool.col.name")),
        )
        .child(
            div()
                .w(px(layout.exit))
                .flex_shrink_0()
                .child(tr(lang, "profiles.nodepool.col.exit")),
        )
        .child(
            div()
                .w(px(layout.refs))
                .flex_shrink_0()
                .child(tr(lang, "profiles.nodepool.col.references")),
        )
        .child(
            h_flex()
                .w(px(DELAY_COL_WIDTH))
                .flex_shrink_0()
                .justify_end()
                .child(tr(lang, "profiles.nodepool.col.delay")),
        )
        .child(
            h_flex()
                .w(px(layout.actions))
                .flex_shrink_0()
                .justify_end()
                .child(tr(lang, "profiles.nodepool.col.actions")),
        )
        .into_any_element()
}

fn render_table_body(
    view: &MainView,
    filtered_nodes: &[&McpNodePoolEntry],
    search_input: &Entity<InputState>,
    has_active_filter: bool,
    layout: TableLayout,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();

    if view.state.nodes_loading && view.state.nodes.is_empty() {
        return div()
            .debug_selector(|| "nodepool-loading".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .px(px(metrics::PAGE_INSET))
            .py(px(16.))
            .child(crate::pages::skeleton_rows(5))
            .into_any_element();
    }

    if filtered_nodes.is_empty() {
        let empty = if view.state.nodes.is_empty() || !has_active_filter {
            crate::pages::EmptyState::new(
                IconName::Network,
                tr(lang, "profiles.nodepool.empty_title"),
                tr(lang, "profiles.nodepool.empty_desc"),
            )
            .action(
                Button::new("nodepool-empty-import")
                    .debug_selector(|| "nodepool-empty-import".into())
                    .small()
                    .h(px(metrics::COMPACT_CONTROL))
                    .primary()
                    .cursor_pointer()
                    .icon(IconName::Plus)
                    .label(tr(lang, "profiles.nodepool.import.button"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        open_import_node_dialog(this, window, cx);
                    })),
            )
            .into_any_element()
        } else {
            let clear_search = search_input.clone();
            crate::pages::EmptyState::new(
                IconName::Search,
                tr(lang, "profiles.nodepool.empty_filtered_title"),
                tr(lang, "profiles.nodepool.empty_filtered_desc"),
            )
            .action(
                Button::new("nodepool-clear-filters")
                    .debug_selector(|| "nodepool-clear-filters".into())
                    .small()
                    .h(px(metrics::COMPACT_CONTROL))
                    .outline()
                    .cursor_pointer()
                    .label(tr(lang, "profiles.nodepool.clear_filters"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.profiles_page.node_pool.source_filter = NodeSourceFilter::All;
                        clear_search.update(cx, |s, cx| s.set_value("", window, cx));
                        cx.notify();
                    })),
            )
            .into_any_element()
        };

        return v_flex()
            .debug_selector(|| "nodepool-empty-state".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .items_center()
            .justify_center()
            .px(px(metrics::PAGE_INSET))
            .py(px(16.))
            .child(empty)
            .into_any_element();
    }

    let mut rows = v_flex().w_full();
    for (idx, node) in filtered_nodes.iter().enumerate() {
        rows = rows.child(render_node_row(idx, node, view, layout, hairline, cx));
    }

    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_hidden()
        .child(
            v_flex()
                .id("nodepool-table-scroll")
                .size_full()
                .overflow_y_scrollbar()
                .child(rows),
        )
        .into_any_element()
}

fn render_node_row(
    idx: usize,
    node: &McpNodePoolEntry,
    view: &MainView,
    layout: TableLayout,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let mono = cx.theme().mono_font_family.clone();
    let readonly = is_provider_readonly(node);
    let selected = !readonly
        && view
            .profiles_page
            .node_pool
            .selected_refs
            .contains(&node.node_ref);
    let node_ref_toggle = node.node_ref.clone();
    let row_selector = format!("nodepool-row-{idx}");
    let detail_node = node.clone();

    let (origin_label, origin_color) = match node.origin.as_str() {
        "manual" => (
            tr(lang, "profiles.nodepool.origin.manual"),
            cx.theme().primary,
        ),
        "provider" => (
            tr(lang, "profiles.nodepool.origin.provider"),
            cx.theme().warning,
        ),
        _ => (
            tr(lang, "profiles.nodepool.origin.subscription"),
            cx.theme().muted_foreground,
        ),
    };

    let secondary_source = format_node_source(node);
    let short_id = format_node_short_id(node);
    let full_ref_tip = node.node_ref.clone();

    let checkbox = render_checkbox(
        SharedString::from(format!("nodepool-check-{idx}")),
        format!("nodepool-check-{idx}"),
        selected,
        readonly,
        readonly.then(|| tr(lang, "profiles.nodepool.provider_readonly_tip").to_owned()),
        cx.listener(move |this, _, _, cx| {
            let set = &mut this.profiles_page.node_pool.selected_refs;
            if !set.remove(&node_ref_toggle) {
                set.insert(node_ref_toggle.clone());
            }
            cx.notify();
        }),
        cx,
    );

    let name_col = v_flex()
        .flex_1()
        .min_w(px(layout.name_min))
        .overflow_hidden()
        .gap(px(4.))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .id(SharedString::from(format!("nodepool-name-{idx}")))
                        .debug_selector(move || format!("nodepool-name-{idx}"))
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .font_medium()
                        .text_color(if node.hidden {
                            cx.theme().muted_foreground
                        } else {
                            cx.theme().foreground
                        })
                        .child(effective_node_name(node).to_owned()),
                )
                .when(node.hidden, |line| {
                    line.child(tag_pill(
                        tr(lang, "profiles.nodepool.hidden_badge"),
                        false,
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
                .child(semantic_badge(origin_label, origin_color, cx))
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(5.))
                        .py(px(1.))
                        .rounded(px(4.))
                        .bg(cx.theme().muted.opacity(0.8))
                        .font_family(mono.clone())
                        .text_size(px(10.5))
                        .text_color(cx.theme().muted_foreground)
                        .child(node.protocol.to_ascii_uppercase()),
                )
                .when_some(secondary_source, |row, source| {
                    row.child(
                        div()
                            .debug_selector(move || format!("nodepool-source-{idx}"))
                            .min_w_0()
                            .max_w(px(if layout.compact { 120. } else { 180. }))
                            .truncate()
                            .text_size(px(11.))
                            .text_color(cx.theme().muted_foreground)
                            .child(source),
                    )
                })
                .child(
                    div()
                        .id(SharedString::from(format!("nodepool-id-{idx}")))
                        .debug_selector(move || format!("nodepool-id-{idx}"))
                        .min_w_0()
                        .max_w(px(if layout.compact { 112. } else { 160. }))
                        .truncate()
                        .px(px(5.))
                        .py(px(1.))
                        .rounded(px(4.))
                        .bg(cx.theme().muted.opacity(0.55))
                        .font_family(mono.clone())
                        .text_size(px(10.5))
                        .text_color(cx.theme().muted_foreground)
                        .tooltip(move |window, cx| {
                            Tooltip::new(full_ref_tip.clone()).build(window, cx)
                        })
                        .child(short_id),
                )
                .children(
                    node.tags
                        .iter()
                        .take(2)
                        .map(|tag| tag_pill(tag.clone(), false, cx)),
                ),
        );

    let exit_col = render_exit_column(idx, node, view, layout.exit, &mono, cx);
    let refs_col = render_references_column(idx, &node.references, layout.refs, lang, cx);
    let delay_col = render_delay_column(idx, node, view, cx);
    let actions_col = render_actions_column(idx, node, view, layout.actions, cx);

    h_flex()
        .id(SharedString::from(row_selector.clone()))
        .debug_selector(move || row_selector.clone())
        .relative()
        .w_full()
        .px(px(metrics::PAGE_INSET))
        .py(px(9.))
        .gap(px(layout.gap))
        .items_center()
        .cursor_pointer()
        .border_b_1()
        .border_color(hairline.opacity(0.65))
        .when(selected, |row| row.bg(cx.theme().list_active))
        .when(!selected, |row| {
            row.bg(cx.theme().background)
                .hover(|style| style.bg(cx.theme().list_hover))
        })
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
        .on_click(cx.listener(move |this, _, window, cx| {
            open_node_detail_dialog(this, detail_node.clone(), window, cx);
        }))
        .child(
            h_flex()
                .id(SharedString::from(format!("nodepool-check-cell-{idx}")))
                .w(px(layout.checkbox))
                .flex_shrink_0()
                .items_center()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(checkbox),
        )
        .child(name_col)
        .child(exit_col)
        .child(refs_col)
        .child(
            div()
                .id(SharedString::from(format!("nodepool-delay-cell-{idx}")))
                .w(px(DELAY_COL_WIDTH))
                .flex_shrink_0()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(delay_col),
        )
        .child(actions_col)
        .into_any_element()
}

fn render_exit_column(
    idx: usize,
    node: &McpNodePoolEntry,
    view: &MainView,
    col_width: f32,
    mono: &SharedString,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();

    if is_provider_readonly(node) {
        return div()
            .w(px(col_width))
            .flex_shrink_0()
            .truncate()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(tr(lang, "profiles.nodepool.provider_readonly"))
            .into_any_element();
    }

    if let Some(tel) = &node.telemetry
        && let Some(primary) = tel.ipv4.as_ref().or(tel.ipv6.as_ref())
    {
        let country_tag = primary
            .country_code
            .as_deref()
            .or(primary.country.as_deref())
            .map(str::to_owned);
        let ip_type_pill = primary
            .ip_type
            .as_deref()
            .map(|kind| render_ip_type_pill(kind, lang, cx));
        let secondary_v6 = (tel.ipv4.is_some() && tel.ipv6.is_some())
            .then(|| tel.ipv6.as_ref().map(|obs| obs.ip.clone()))
            .flatten();

        let mut meta_parts = Vec::new();
        if let Some(asn) = &primary.asn
            && !asn.trim().is_empty()
        {
            meta_parts.push(asn.clone());
        }
        if let Some(org) = &primary.org
            && !org.trim().is_empty()
        {
            meta_parts.push(org.clone());
        }
        let cached_at = format::updated_at(lang, tel.probed_at);
        if !cached_at.is_empty() {
            meta_parts.push(cached_at);
        }
        let meta_line = meta_parts.join(" · ");

        return v_flex()
            .w(px(col_width))
            .flex_shrink_0()
            .min_w_0()
            .overflow_hidden()
            .gap(px(3.))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(mono.clone())
                            .font_features(appearance::tabular_nums())
                            .text_size(px(11.5))
                            .text_color(cx.theme().foreground)
                            .child(primary.ip.clone()),
                    )
                    .when_some(country_tag, |row, country| {
                        row.child(tag_pill(country, false, cx))
                    })
                    .when_some(ip_type_pill, |row, pill| row.child(pill))
                    .when_some(secondary_v6, |row, v6_ip| {
                        row.child(
                            div()
                                .id(SharedString::from(format!("nodepool-v6-{idx}")))
                                .tooltip(move |window, cx| {
                                    Tooltip::new(format!("IPv6: {v6_ip}")).build(window, cx)
                                })
                                .child(tag_pill("IPv6", false, cx)),
                        )
                    }),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.))
                            .font_features(appearance::tabular_nums())
                            .text_color(cx.theme().muted_foreground)
                            .child(meta_line),
                    )
                    .when(tel.revision_stale, |row| {
                        row.child(
                            semantic_badge(
                                tr(lang, "profiles.nodepool.telemetry_stale"),
                                cx.theme().warning,
                                cx,
                            )
                            .debug_selector(move || format!("nodepool-stale-{idx}")),
                        )
                    }),
            )
            .into_any_element();
    }

    let probing = view.state.node_probe_pending;
    let node_id = node.node_id.clone();
    let node_ref = node.node_ref.clone();

    h_flex()
        .w(px(col_width))
        .flex_shrink_0()
        .items_center()
        .gap_2()
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child("—"),
        )
        .child(
            div()
                .id(SharedString::from(format!("nodepool-probe-cell-{idx}")))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    Button::new(SharedString::from(format!("nodepool-probe-row-{idx}")))
                        .debug_selector(move || format!("nodepool-probe-row-{idx}"))
                        .ghost()
                        .xsmall()
                        .h(px(22.))
                        .px(px(6.))
                        .disabled(probing)
                        .when(!probing, |b| b.cursor_pointer())
                        .label(tr(lang, "profiles.nodepool.probe_row"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let (node_ids, node_refs) = if let Some(id) = &node_id {
                                (vec![id.clone()], Vec::new())
                            } else {
                                (Vec::new(), vec![node_ref.clone()])
                            };
                            this.dispatch(
                                UiAction::ProbeNodeIp {
                                    node_ids,
                                    node_refs,
                                    timeout_secs: Some(PROBE_DEFAULT_TIMEOUT_SECS),
                                },
                                cx,
                            );
                        })),
                ),
        )
        .into_any_element()
}

fn render_ip_type_pill(ip_type: &str, lang: Lang, cx: &App) -> Div {
    let normalized = ip_type.trim().to_ascii_lowercase();
    let (label, color) = match normalized.as_str() {
        "residential" => (
            tr(lang, "profiles.nodepool.ip_type.residential").to_owned(),
            cx.theme().success,
        ),
        "datacenter" | "hosting" => (
            tr(lang, "profiles.nodepool.ip_type.datacenter").to_owned(),
            cx.theme().danger,
        ),
        "isp" => (
            tr(lang, "profiles.nodepool.ip_type.isp").to_owned(),
            cx.theme().chart_2,
        ),
        "mobile" => (
            tr(lang, "profiles.nodepool.ip_type.mobile").to_owned(),
            cx.theme().warning,
        ),
        _ => (ip_type.to_owned(), cx.theme().muted_foreground),
    };
    semantic_badge(label, color, cx)
}

fn render_references_column(
    idx: usize,
    references: &[McpNodeReference],
    col_width: f32,
    lang: Lang,
    cx: &App,
) -> AnyElement {
    if references.is_empty() {
        return div()
            .w(px(col_width))
            .flex_shrink_0()
            .truncate()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(tr(lang, "profiles.nodepool.unreferenced"))
            .into_any_element();
    }

    let first = &references[0];
    let target = if !first.step_name.trim().is_empty() {
        first.step_name.as_str()
    } else if let Some(profile_name) = first.profile_name.as_deref() {
        profile_name
    } else {
        first.scope.as_str()
    };
    let primary_label = i18n::fmt(lang, "profiles.nodepool.ref_prefix", &[("target", target)]);
    let extra = references.len().saturating_sub(1);
    let tooltip_text = references
        .iter()
        .map(|r| {
            let scope = r.profile_name.as_deref().unwrap_or(r.scope.as_str());
            format!("{scope}: {}", r.step_name)
        })
        .collect::<Vec<_>>()
        .join("\n");

    h_flex()
        .id(SharedString::from(format!("nodepool-refs-{idx}")))
        .w(px(col_width))
        .flex_shrink_0()
        .min_w_0()
        .overflow_hidden()
        .items_center()
        .gap_1()
        .tooltip(move |window, cx| Tooltip::new(tooltip_text.clone()).build(window, cx))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_xs()
                .text_color(cx.theme().foreground)
                .child(primary_label),
        )
        .when(extra > 0, |row| {
            row.child(
                tag_pill(format!("+{extra}"), true, cx).font_features(appearance::tabular_nums()),
            )
        })
        .into_any_element()
}

fn render_delay_column(
    idx: usize,
    node: &McpNodePoolEntry,
    view: &MainView,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let delay_ref = node_delay_ref(node);
    let pending = view.state.node_delay_pending.contains(&delay_ref);
    let error = view.state.node_delay_errors.get(&delay_ref);
    let delay = if error.is_some() {
        None
    } else {
        view.state
            .node_delays
            .get(&delay_ref)
            .copied()
            .or(node.delay_ms)
    };
    let is_provider = is_provider_readonly(node);
    let can_test = !pending && (!is_provider || view.state.core_status != CoreStatus::Offline);
    let error_tip = error.map(|e| e.message.clone());

    let (label, color, is_error) = if let Some(ms) = delay {
        if ms == 0 {
            ("—".to_owned(), cx.theme().danger, true)
        } else {
            (format!("{ms} ms"), appearance::delay_color(ms, cx), false)
        }
    } else if error.is_some() {
        ("—".to_owned(), cx.theme().danger, true)
    } else {
        ("—".to_owned(), appearance::delay_neutral(cx), false)
    };

    Button::new(SharedString::from(format!("nodepool-delay-{idx}")))
        .debug_selector(move || format!("nodepool-delay-{idx}"))
        .ghost()
        .xsmall()
        .w(px(DELAY_COL_WIDTH))
        .h(px(24.))
        .px(px(4.))
        .justify_end()
        .flex_shrink_0()
        .loading(pending)
        .disabled(!can_test)
        .when(can_test, |b| b.cursor_pointer())
        .when_some(error_tip, |b, tip| b.tooltip(tip))
        .child(
            h_flex()
                .items_center()
                .justify_end()
                .gap(px(3.))
                .when(is_error && !pending, |row| {
                    row.child(
                        Icon::new(IconName::TriangleAlert)
                            .size(px(12.))
                            .text_color(cx.theme().danger),
                    )
                })
                .when(!is_error && !pending, |row| {
                    row.child(
                        div()
                            .font_features(appearance::tabular_nums())
                            .text_size(px(12.))
                            .font_semibold()
                            .text_color(color)
                            .whitespace_nowrap()
                            .child(label),
                    )
                }),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.dispatch(
                UiAction::TestNodeDelay {
                    node_refs: vec![delay_ref.clone()],
                    url: DELAY_TEST_URL.into(),
                    timeout_ms: DELAY_TEST_TIMEOUT_MS,
                },
                cx,
            );
        }))
        .into_any_element()
}

fn render_actions_column(
    idx: usize,
    node: &McpNodePoolEntry,
    view: &MainView,
    col_width: f32,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let expected_revision = Some(view.state.nodes_revision);
    let next_hidden = !node.hidden;
    let hide_node_id = node.node_id.clone();
    let hide_clear_ref = node.node_ref.clone();
    let hide_node_ref = if node.node_id.is_some() {
        None
    } else {
        Some(node.node_ref.clone())
    };
    let hide_label = tr(
        lang,
        if node.hidden {
            "profiles.nodepool.restore"
        } else {
            "profiles.nodepool.hide"
        },
    );
    let hide_icon = if node.hidden {
        IconName::Eye
    } else {
        IconName::EyeOff
    };

    let is_manual = node.origin == "manual" && node.node_id.is_some();
    let has_references = !node.references.is_empty();
    let delete_id = node.node_id.clone();
    let delete_tip = if has_references {
        tr(lang, "profiles.nodepool.delete_referenced_tip")
    } else {
        tr(lang, "common.delete")
    };

    h_flex()
        .id(SharedString::from(format!("nodepool-actions-cell-{idx}")))
        .w(px(col_width))
        .flex_shrink_0()
        .items_center()
        .justify_end()
        .gap_1()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(
            Button::new(SharedString::from(format!("nodepool-hide-{idx}")))
                .debug_selector(move || format!("nodepool-hide-{idx}"))
                .ghost()
                .xsmall()
                .h(px(24.))
                .px(px(6.))
                .cursor_pointer()
                .icon(hide_icon)
                .label(hide_label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if next_hidden {
                        this.profiles_page
                            .node_pool
                            .selected_refs
                            .remove(&hide_clear_ref);
                    }
                    this.dispatch(
                        UiAction::SetNodeHidden {
                            node_id: hide_node_id.clone(),
                            node_ref: hide_node_ref.clone(),
                            hidden: next_hidden,
                            expected_revision,
                            include_hidden: this.state.nodes_include_hidden,
                        },
                        cx,
                    );
                })),
        )
        .when(is_manual, |row| {
            row.child(
                Button::new(SharedString::from(format!("nodepool-delete-{idx}")))
                    .debug_selector(move || format!("nodepool-delete-{idx}"))
                    .ghost()
                    .xsmall()
                    .w(px(24.))
                    .h(px(24.))
                    .icon(gpui_kit::assets::IconName::Trash)
                    .tooltip(delete_tip)
                    .accessibility_label(delete_tip)
                    .disabled(has_references)
                    .when(!has_references, |b| {
                        b.cursor_pointer().text_color(cx.theme().danger)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(id) = &delete_id {
                            this.dispatch(
                                UiAction::DeleteManualNode {
                                    node_id: id.clone(),
                                    expected_revision,
                                    include_hidden: this.state.nodes_include_hidden,
                                },
                                cx,
                            );
                        }
                    })),
            )
        })
        .into_any_element()
}

fn render_checkbox(
    id: impl Into<SharedString>,
    debug_id: String,
    checked: bool,
    disabled: bool,
    tooltip: Option<String>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let check_ink = appearance::contrasting_swatch_ink(cx.theme().primary);
    h_flex()
        .id(id.into())
        .debug_selector(move || debug_id.clone())
        .size(px(16.))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .when(checked && !disabled, |box_el| {
            box_el
                .bg(cx.theme().primary)
                .border_color(cx.theme().primary)
                .child(
                    Icon::new(IconName::Check)
                        .size(px(11.))
                        .text_color(check_ink),
                )
        })
        .when(!checked || disabled, |box_el| {
            box_el
                .bg(cx.theme().background)
                .border_color(cx.theme().border)
        })
        .when(disabled, |box_el| box_el.opacity(0.4))
        .when(!disabled, |box_el| {
            box_el
                .cursor_pointer()
                .hover(|s| s.border_color(cx.theme().primary))
                .on_click(on_click)
        })
        .when_some(tooltip, |box_el, tip| {
            box_el.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        })
        .into_any_element()
}

fn semantic_badge(label: impl Into<SharedString>, color: Hsla, cx: &App) -> Div {
    let dark = cx.theme().is_dark();
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(5.))
        .text_size(px(10.5))
        .line_height(px(15.))
        .font_medium()
        .bg(color.opacity(if dark { 0.16 } else { 0.10 }))
        .border_1()
        .border_color(color.opacity(if dark { 0.34 } else { 0.24 }))
        .text_color(color)
        .child(label.into())
}
