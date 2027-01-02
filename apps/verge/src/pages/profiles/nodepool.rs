//! Full-width dense Node Pool table, Import Node dialog, Composed Profile dialog, and Node Detail dialog.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::appearance::{self, metrics};
use crate::domain::{IpProviderKind, IpProviderSettings, NodePoolColumnVisibility};
use crate::format;
use crate::i18n::{self, Lang, tr};
use crate::mcp::backend::{McpIpFamilyObservation, McpNodePoolEntry, McpNodeReference};
use crate::pages::filters::contains_ignore_case;
use crate::ui::{CoreStatus, Page, UiAction};
use crate::view::MainView;
use cell_ui::palette as c;
use cell_ui::prelude::{Look, Rounding, TwExt as _, TwSurfaceExt as _, ink, ink_alpha};
use cell_ui::tokens::{icon as I, radius, role::line, space, style};
use cell_ui::{
    Align as CellAlign, Badge as CellBadge, BadgeVariant as CellBadgeVariant, Button as CellButton,
    ButtonVariant as CellButtonVariant, Empty as CellEmpty, EmptySize as CellEmptySize,
    Icon as CellIcon, Input as CellInput, Menu as CellMenu, MenuItem as CellMenuItem,
    Placement as CellPlacement, SearchField as CellSearchField, SegmentItem as CellSegmentItem,
    Segmented as CellSegmented, Side as CellSide, Switch as CellSwitch,
    SwitchSize as CellSwitchSize,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    form::{field, v_form},
    h_flex,
    input::{Editor, EditorState, InputEvent, InputState, Textarea, TextareaState},
    notification::Notification,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

pub(crate) const DELAY_COL_WIDTH: f32 = 66.;
pub(crate) const ID_COL_WIDTH: f32 = 80.;
pub(crate) const SOURCE_COL_WIDTH: f32 = 144.;
const ACTIONS_COL_WIDTH: f32 = 84.;
const ROUTE_COMPARISON_MAX_TARGETS: usize = 24;
const DELAY_TEST_URL: &str = "https://www.gstatic.com/generate_204";
const DELAY_TEST_TIMEOUT_MS: u32 = 5_000;
const PROBE_DEFAULT_TIMEOUT_SECS: u64 = 15;

enum NodeColumn {
    Id,
    Name,
    Protocol,
    Source,
    Exit,
    References,
    Delay,
}

#[derive(Clone, Copy)]
struct TableLayout {
    compact: bool,
    id: Option<f32>,
    name: bool,
    protocol: Option<f32>,
    source: Option<f32>,
    exit: Option<f32>,
    refs: Option<f32>,
    delay: bool,
    gap: f32,
}

impl MainView {
    fn node_pool_columns(&self) -> NodePoolColumnVisibility {
        self.state
            .application_settings
            .as_ref()
            .map_or(self.profiles_page.node_pool.local_columns, |snapshot| {
                snapshot.settings.node_pool_columns
            })
    }

    fn set_node_pool_columns(&mut self, columns: NodePoolColumnVisibility, cx: &mut Context<Self>) {
        if self.node_pool_columns() == columns {
            return;
        }
        let Some(snapshot) = self.state.application_settings.as_mut() else {
            // Keep the menu usable before the initial settings snapshot arrives.
            self.profiles_page.node_pool.local_columns = columns;
            cx.notify();
            return;
        };
        snapshot.settings.node_pool_columns = columns;
        let settings = snapshot.settings.clone();
        self.dispatch(UiAction::UpdateSettings(settings), cx);
    }
}

impl NodePoolColumnVisibility {
    fn table_layout(&self, width: f32) -> TableLayout {
        let compact = width < 960.;
        let dense = compact && self.id && self.protocol && self.source && self.exit;
        TableLayout {
            compact,
            id: self.id.then_some(if compact { 66. } else { ID_COL_WIDTH }),
            name: self.name,
            protocol: self.protocol.then_some(if compact { 76. } else { 92. }),
            source: self.source.then_some(if dense {
                84.
            } else if compact {
                112.
            } else {
                SOURCE_COL_WIDTH
            }),
            exit: self.exit.then_some(if dense {
                140.
            } else if compact {
                176.
            } else if self.references {
                184.
            } else {
                220.
            }),
            refs: self.references.then_some(if compact { 60. } else { 80. }),
            delay: self.delay,
            gap: if dense && self.references {
                4.
            } else if compact {
                6.
            } else {
                10.
            },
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

    fn from_origin(origin: &str) -> Option<Self> {
        match origin {
            "manual" => Some(Self::Manual),
            "subscription" => Some(Self::Subscription),
            "provider" => Some(Self::Provider),
            _ => None,
        }
    }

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

#[derive(Default)]
pub struct NodePoolState {
    local_columns: NodePoolColumnVisibility,
    delay_batch: Option<DelayBatch>,
    pub source_filter: NodeSourceFilter,
    /// Selected non-provider `node_ref` entries.
    pub selected_refs: HashSet<String>,
    filtered: RefCell<Option<FilteredNodes>>,
    pub(super) pipeline_pool: super::pipeline_editor::PipelinePoolCache,
    pending_dialog: Option<(u64, WeakEntity<DialogSubmission>)>,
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
pub(super) struct DialogSubmission {
    pub(super) pending: bool,
    pub(super) error: Option<String>,
}

impl MainView {
    pub(super) fn submit_node_dialog(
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

    pub(super) fn retry_composition(
        &mut self,
        action: UiAction,
        confirmed: bool,
        cx: &mut Context<Self>,
    ) {
        let inner = match &action {
            UiAction::ApplyWithPendingRules(inner) => inner.as_ref(),
            action => action,
        };
        if !matches!(inner, UiAction::ComposeProfile { .. }) {
            if confirmed {
                self.dispatch_confirmed(action, cx);
            } else {
                self.dispatch(action, cx);
            }
            return;
        }
        let Some((_, owner)) = self.profiles_page.node_pool.pending_dialog.take() else {
            return;
        };
        if let Some(submit) = owner.upgrade()
            && let Some(id) = if confirmed {
                self.dispatch_confirmed_request(action, cx)
            } else {
                self.dispatch_sheet_request(action, cx)
            }
        {
            submit.update(cx, |state, cx| {
                state.pending = true;
                state.error = None;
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
            if !matches!(result, Err(error) if error.code == crate::domain::ErrorCode::RuleSetsUnavailable)
            {
                *pending = None;
            }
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
                            .type_style(style::NOTE)
                            .text_color(cx.theme().muted_foreground)
                            .child(tr(lang, "profiles.nodepool.import.hint")),
                    )
                    .child(
                        v_form()
                            .columns(2)
                            .gap_x_n(space::_12)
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
                                                    .font_family(mono)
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
                                            .child(CellInput::new(&name)),
                                    ),
                            )
                            .child(
                                field()
                                    .label(tr(lang, "profiles.nodepool.import.tags_label"))
                                    .child(
                                        div()
                                            .debug_selector(|| "nodepool-import-tags".into())
                                            .child(CellInput::new(&tags)),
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

pub(crate) fn open_compose_profile_dialog(
    view: &mut MainView,
    window: &mut Window,
    cx: &mut Context<MainView>,
) {
    super::composer::open(view, None, window, cx);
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
            .or_else(|| {
                node.metrics
                    .as_ref()
                    .filter(|m| !m.revision_stale)
                    .and_then(|m| m.delay_ms)
            })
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
        let (origin_label, origin_variant) = match node.origin.as_str() {
            "manual" => (
                tr(lang, "profiles.nodepool.origin.manual"),
                CellBadgeVariant::Tinted,
            ),
            "provider" => (
                tr(lang, "profiles.nodepool.origin.provider"),
                CellBadgeVariant::Warning,
            ),
            _ => (
                tr(lang, "profiles.nodepool.origin.subscription"),
                CellBadgeVariant::Secondary,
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
        let edit_node = node.clone();
        let view_secrets = view_entity.clone();
        let yaml_for_copy = redacted_yaml.clone();

        let mut identity_rows: Vec<AnyElement> = vec![
            detail_meta_row(
                tr(lang, "profiles.nodepool.detail.source"),
                crate::cell_bridge::fade_text(
                    source_display,
                    style::LABEL,
                    false,
                    ink(c::FOREGROUND, cx),
                    cx,
                )
                .into_any_element(),
                cx,
            )
            .into_any_element(),
            detail_meta_row(
                tr(lang, "profiles.nodepool.detail.node_id"),
                h_flex()
                    .min_w_0()
                    .items_center()
                    .gap_n(space::_6)
                    .child(crate::cell_bridge::fade_text_tail(
                        short_id.clone(),
                        style::LABEL,
                        true,
                        ink(c::FOREGROUND, cx),
                        cx,
                    ))
                    .child(
                        div()
                            .id("nodepool-detail-copy-id-wrap")
                            .flex_none()
                            .tooltip(move |window, cx| {
                                Tooltip::new(tr(lang, "profiles.nodepool.detail.copy_id"))
                                    .build(window, cx)
                            })
                            .child(
                                CellButton::new("nodepool-detail-copy-id")
                                    .variant(CellButtonVariant::Icon)
                                    .icon(CellIcon::Copy)
                                    .icon_size(I::SM)
                                    .on_click(move |_, window, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_id_value.clone(),
                                        ));
                                        window.push_notification(
                                            Notification::success(tr(lang, "common.copied")),
                                            cx,
                                        );
                                    }),
                            ),
                    )
                    .into_any_element(),
                cx,
            )
            .into_any_element(),
            detail_meta_row(
                tr(lang, "profiles.nodepool.detail.node_ref"),
                h_flex()
                    .min_w_0()
                    .items_center()
                    .gap_n(space::_6)
                    .child(crate::cell_bridge::fade_text_tail(
                        node.node_ref.clone(),
                        style::LABEL,
                        true,
                        ink(c::MUTED_FOREGROUND, cx),
                        cx,
                    ))
                    .child(
                        div()
                            .id("nodepool-detail-copy-ref-wrap")
                            .flex_none()
                            .tooltip(move |window, cx| {
                                Tooltip::new(tr(lang, "common.copy")).build(window, cx)
                            })
                            .child(
                                CellButton::new("nodepool-detail-copy-ref")
                                    .variant(CellButtonVariant::Icon)
                                    .icon(CellIcon::Copy)
                                    .icon_size(I::SM)
                                    .on_click(move |_, window, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_ref_value.clone(),
                                        ));
                                        window.push_notification(
                                            Notification::success(tr(lang, "common.copied")),
                                            cx,
                                        );
                                    }),
                            ),
                    )
                    .into_any_element(),
                cx,
            )
            .into_any_element(),
            detail_meta_row(
                tr(lang, "profiles.nodepool.detail.protocol"),
                div()
                    .font_family(mono.clone())
                    .type_style(style::LABEL)
                    .text_color(cx.theme().foreground)
                    .child(node.protocol.to_ascii_uppercase())
                    .into_any_element(),
                cx,
            )
            .into_any_element(),
        ];

        if let Some(addr) = &address {
            identity_rows.push(
                detail_meta_row(
                    tr(lang, "profiles.nodepool.detail.address"),
                    crate::cell_bridge::fade_text_tail(
                        addr.clone(),
                        style::LABEL.tabular(),
                        true,
                        ink(c::FOREGROUND, cx),
                        cx,
                    )
                    .into_any_element(),
                    cx,
                )
                .into_any_element(),
            );
        }

        if let Some(fp) = &node.content_fp {
            identity_rows.push(
                detail_meta_row(
                    tr(lang, "profiles.nodepool.detail.content_fp"),
                    crate::cell_bridge::fade_text_tail(
                        fp.clone(),
                        style::LABEL,
                        true,
                        ink(c::MUTED_FOREGROUND, cx),
                        cx,
                    )
                    .into_any_element(),
                    cx,
                )
                .into_any_element(),
            );
        }

        if let Some(ts) = node.updated_at {
            let formatted = format::updated_at(lang, ts);
            if !formatted.is_empty() {
                identity_rows.push(
                    detail_meta_row(
                        tr(lang, "profiles.nodepool.detail.updated_at"),
                        div()
                            .type_style(style::LABEL.tabular())
                            .text_color(cx.theme().muted_foreground)
                            .child(formatted)
                            .into_any_element(),
                        cx,
                    )
                    .into_any_element(),
                );
            }
        }
        let identity_card = crate::cell_bridge::cell_list_group(
            Some(SharedString::from(tr(
                lang,
                "profiles.nodepool.detail.section_identity",
            ))),
            None,
            identity_rows,
            cx,
        );

        let metrics_rows: Vec<AnyElement> = if readonly {
            vec![
                div()
                    .w_full()
                    .px_n(space::_20)
                    .py_n(space::_12)
                    .type_style(style::NOTE)
                    .text_color(cx.theme().muted_foreground)
                    .child(tr(
                        lang,
                        "profiles.nodepool.detail.metrics_provider_readonly",
                    ))
                    .into_any_element(),
            ]
        } else if let Some(metrics) = &node.metrics {
            let mut rows: Vec<AnyElement> = Vec::new();
            if let Some(v4) = &metrics.ipv4 {
                rows.push(
                    div()
                        .w_full()
                        .px_n(space::_20)
                        .py_n(space::_12)
                        .child(render_detail_observation("IPv4", v4, lang, &mono, cx))
                        .into_any_element(),
                );
            }
            if let Some(v6) = &metrics.ipv6 {
                rows.push(
                    div()
                        .w_full()
                        .px_n(space::_20)
                        .py_n(space::_12)
                        .child(render_detail_observation("IPv6", v6, lang, &mono, cx))
                        .into_any_element(),
                );
            }
            if let Some(delay_ms) = metrics.delay_ms.filter(|&ms| ms > 0) {
                rows.push(
                    detail_meta_row(
                        "Delay",
                        div()
                            .font_family(mono.clone())
                            .type_style(style::LABEL.tabular())
                            .text_color(appearance::delay_color(delay_ms, cx))
                            .child(format!("{delay_ms} ms"))
                            .into_any_element(),
                        cx,
                    )
                    .into_any_element(),
                );
            }
            if !metrics.dialers.is_empty() {
                let chain_label: String = metrics
                    .dialers
                    .iter()
                    .map(|id| {
                        id.chars()
                            .take(crate::config::nodes::NODE_ID_LEN)
                            .collect::<String>()
                    })
                    .collect::<Vec<_>>()
                    .join(" → ");
                rows.push(
                    detail_meta_row(
                        "Dialers",
                        crate::cell_bridge::fade_text_tail(
                            chain_label,
                            style::CAPTION,
                            true,
                            ink(c::FOREGROUND, cx),
                            cx,
                        )
                        .into_any_element(),
                        cx,
                    )
                    .into_any_element(),
                );
            }
            let probed_str = format::updated_at(lang, metrics.probed_at);
            if !probed_str.is_empty() || metrics.revision_stale {
                rows.push(
                    h_flex()
                        .w_full()
                        .px_n(space::_20)
                        .py_n(space::_10)
                        .items_center()
                        .justify_between()
                        .gap_n(space::_8)
                        .child(
                            div()
                                .type_style(style::CAPTION.tabular())
                                .text_color(cx.theme().muted_foreground)
                                .child(probed_str),
                        )
                        .when(metrics.revision_stale, |row| {
                            row.child(
                                CellBadge::new(tr(lang, "profiles.nodepool.metrics_stale"))
                                    .variant(CellBadgeVariant::Warning),
                            )
                        })
                        .into_any_element(),
                );
            }
            rows
        } else {
            vec![
                div()
                    .w_full()
                    .px_n(space::_20)
                    .py_n(space::_12)
                    .type_style(style::NOTE)
                    .text_color(cx.theme().muted_foreground)
                    .child(tr(lang, "profiles.nodepool.detail.metrics_none"))
                    .into_any_element(),
            ]
        };
        let metrics_section = crate::cell_bridge::cell_list_group(
            Some(SharedString::from(tr(
                lang,
                "profiles.nodepool.detail.section_metrics",
            ))),
            None,
            metrics_rows,
            cx,
        );

        let ref_rows: Vec<AnyElement> = if node.references.is_empty() {
            vec![
                div()
                    .w_full()
                    .px_n(space::_20)
                    .py_n(space::_12)
                    .type_style(style::NOTE)
                    .text_color(cx.theme().muted_foreground)
                    .child(tr(lang, "profiles.nodepool.unreferenced"))
                    .into_any_element(),
            ]
        } else {
            node.references
                .iter()
                .map(|r| {
                    let scope = r.profile_name.as_deref().unwrap_or(r.scope.as_str());
                    h_flex()
                        .w_full()
                        .px_n(space::_20)
                        .py_n(space::_12)
                        .items_center()
                        .justify_between()
                        .gap_n(space::_12)
                        .child(
                            crate::cell_bridge::fade_text(
                                format!("{scope} · {}", r.step_name),
                                style::LABEL,
                                false,
                                ink(c::FOREGROUND, cx),
                                cx,
                            )
                            .flex_1(),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_family(mono.clone())
                                .type_style(style::CAPTION)
                                .text_color(cx.theme().muted_foreground)
                                .child(r.step_id.clone()),
                        )
                        .into_any_element()
                })
                .collect()
        };
        let references_section = crate::cell_bridge::cell_list_group(
            Some(SharedString::from(tr(
                lang,
                "profiles.nodepool.detail.section_references",
            ))),
            None,
            ref_rows,
            cx,
        );

        let yaml_section = if readonly {
            crate::cell_bridge::cell_list_group(
                Some(SharedString::from(tr(
                    lang,
                    "profiles.nodepool.detail.section_yaml",
                ))),
                None,
                vec![
                    div()
                        .debug_selector(|| "nodepool-detail-provider-notice".into())
                        .w_full()
                        .px_n(space::_20)
                        .py_n(space::_12)
                        .type_style(style::NOTE)
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(lang, "profiles.nodepool.detail.provider_no_yaml"))
                        .into_any_element(),
                ],
                cx,
            )
            .into_any_element()
        } else {
            v_flex()
                .w_full()
                .gap_n(space::_10)
                .child(
                    h_flex()
                        .w_full()
                        .px_n(space::_4)
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap_n(space::_8)
                        .child(
                            h_flex()
                                .items_center()
                                .gap_n(space::_6)
                                .child(detail_section_label(
                                    tr(lang, "profiles.nodepool.detail.section_yaml"),
                                    cx,
                                ))
                                .child(
                                    CellBadge::new(tr(
                                        lang,
                                        "profiles.nodepool.detail.redacted_badge",
                                    ))
                                    .variant(CellBadgeVariant::Secondary),
                                ),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_n(space::_6)
                                .when_some(yaml_for_copy, |row, yaml_text| {
                                    row.child(
                                        div()
                                            .flex_none()
                                            .debug_selector(|| "nodepool-detail-copy-yaml".into())
                                            .child(
                                                CellButton::new("nodepool-detail-copy-yaml")
                                                    .variant(CellButtonVariant::Ghost)
                                                    .leading(CellIcon::Copy)
                                                    .label(tr(
                                                        lang,
                                                        "profiles.nodepool.detail.copy_yaml",
                                                    ))
                                                    .on_click(move |_, window, cx| {
                                                        cx.write_to_clipboard(
                                                            ClipboardItem::new_string(
                                                                yaml_text.clone(),
                                                            ),
                                                        );
                                                        window.push_notification(
                                                            Notification::success(tr(
                                                                lang,
                                                                "common.copied",
                                                            )),
                                                            cx,
                                                        );
                                                    }),
                                            ),
                                    )
                                })
                                .child(
                                    div()
                                        .flex_none()
                                        .debug_selector(|| "nodepool-detail-show-secrets".into())
                                        .child(
                                            CellButton::new("nodepool-detail-show-secrets")
                                                .variant(CellButtonVariant::Secondary)
                                                .leading(CellIcon::Eye)
                                                .label(tr(
                                                    lang,
                                                    "profiles.nodepool.detail.show_secrets",
                                                ))
                                                .on_click(move |_, window, cx| {
                                                    view_secrets.update(cx, |this, cx| {
                                                        this.request_node_yaml(
                                                            edit_node.clone(),
                                                            window,
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        ),
                                ),
                        ),
                )
                .child(if let Some(editor) = &yaml_editor {
                    div()
                        .debug_selector(|| "nodepool-detail-yaml".into())
                        .w_full()
                        .h(px(220.))
                        .overflow_hidden()
                        .font_family(mono.clone())
                        .type_style(style::LABEL)
                        .child(Editor::new(editor).bordered(false).readonly(true).h_full())
                        .squircle_look(
                            radius::CARD,
                            Look::new()
                                .fill(ink(c::CARD, cx))
                                .border(line::HAIRLINE, ink(c::HAIRLINE_SUBTLE, cx))
                                .clip(),
                        )
                        .into_any_element()
                } else {
                    crate::cell_bridge::cell_list_group(
                        None,
                        None,
                        vec![
                            div()
                                .debug_selector(|| "nodepool-detail-yaml-empty".into())
                                .w_full()
                                .px_n(space::_20)
                                .py_n(space::_12)
                                .type_style(style::NOTE)
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(lang, "profiles.nodepool.detail.yaml_unavailable"))
                                .into_any_element(),
                        ],
                        cx,
                    )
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
                    .gap_n(space::_16)
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap_n(space::_6)
                            .flex_wrap()
                            .child(CellBadge::new(origin_label).variant(origin_variant))
                            .child(
                                CellBadge::new(node.protocol.to_ascii_uppercase())
                                    .variant(CellBadgeVariant::Secondary),
                            )
                            .when(node.hidden, |row| {
                                row.child(
                                    CellBadge::new(tr(lang, "profiles.nodepool.hidden_badge"))
                                        .variant(CellBadgeVariant::Secondary),
                                )
                            })
                            .when_some(live_delay.filter(|ms| *ms > 0), |row, ms| {
                                row.child(
                                    div()
                                        .font_features(appearance::tabular_nums())
                                        .child(
                                            CellBadge::new(format!("{ms} ms")).variant(
                                                crate::cell_bridge::delay_badge_variant(ms),
                                            ),
                                        ),
                                )
                            })
                            .children(node.tags.iter().map(|tag| {
                                CellBadge::new(tag.clone()).variant(CellBadgeVariant::Secondary)
                            })),
                    )
                    .child(identity_card)
                    .child(metrics_section)
                    .child(references_section)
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
                            .type_style(style::CAPTION)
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
        .type_style(style::LABEL)
        .text_color(cx.theme().foreground)
        .child(label)
}

fn detail_meta_row(label: &'static str, value: AnyElement, cx: &App) -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .px_n(space::_20)
        .py_n(space::_12)
        .items_center()
        .justify_between()
        .gap_n(space::_12)
        .flex_wrap()
        .child(
            div()
                .flex_shrink_0()
                .type_style(style::LABEL)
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
        .gap_n(space::_2)
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap_1p5()
                .flex_wrap()
                .child(CellBadge::new(family).variant(CellBadgeVariant::Secondary))
                .child(
                    div()
                        .font_family(mono.clone())
                        .type_style(style::LABEL.tabular())
                        .text_color(cx.theme().foreground)
                        .child(obs.ip.clone()),
                )
                .when(!location.is_empty(), |row| {
                    row.child(CellBadge::new(location).variant(CellBadgeVariant::Secondary))
                })
                .when_some(obs.ip_type.as_deref(), |row, kind| {
                    row.child(render_ip_type_pill(kind, lang, cx))
                }),
        )
        .when(!meta_parts.is_empty(), |col| {
            col.child(
                div()
                    .type_style(style::CAPTION)
                    .text_color(cx.theme().muted_foreground)
                    .child(meta_parts.join(" · ")),
            )
        })
}

/// Encapsulated node-pool delay cache & addressing key.
/// Canonical node reference used for delay testing (`manual:<id>`,
/// `sub:<profile_id>:<id>`, or `provider:<profile_id>:<provider>:<name>`).
pub(crate) fn node_delay_ref(node: &McpNodePoolEntry) -> String {
    node.node_ref.clone()
}

// Snapshot the targets on click. A request acknowledgement only means "started";
// the daemon streams results in smaller groups, including per-node failures.
struct DelayBatch {
    total: usize,
    queued: std::vec::IntoIter<String>,
    current: Vec<String>,
}

impl NodePoolState {
    pub(super) fn delay_progress(&self) -> Option<(usize, usize)> {
        self.delay_batch.as_ref().map(|batch| {
            (
                batch.total - batch.queued.len() - batch.current.len(),
                batch.total,
            )
        })
    }

    pub(crate) fn clear_delay_batch(&mut self) {
        self.delay_batch = None;
    }
}

impl MainView {
    pub(crate) fn pump_node_delay_batch(&mut self, cx: &mut Context<Self>) {
        let Some(batch) = self.profiles_page.node_pool.delay_batch.as_mut() else {
            return;
        };
        batch
            .current
            .retain(|key| self.state.node_delay_pending.contains(key));
        if !batch.current.is_empty() {
            return;
        }
        batch.current.extend(
            batch
                .queued
                .by_ref()
                .take(crate::domain::MAX_NODE_DELAY_BATCH),
        );
        if batch.current.is_empty() {
            self.profiles_page.node_pool.clear_delay_batch();
            return;
        }
        let action = UiAction::TestNodeDelay {
            node_refs: batch.current.clone(),
            url: DELAY_TEST_URL.into(),
            timeout_ms: DELAY_TEST_TIMEOUT_MS,
        };
        if self.dispatch_sheet_request(action, cx).is_none() {
            self.profiles_page.node_pool.clear_delay_batch();
        }
    }
}

pub(crate) fn trigger_batch_delay_test(
    view: &mut MainView,
    window: &mut Window,
    cx: &mut Context<MainView>,
) {
    let lang = view.lang();
    let core_online = view.state.core_status != CoreStatus::Offline;
    let pool = &view.profiles_page.node_pool;
    if pool.delay_batch.is_some() {
        return;
    }
    let filter = pool.source_filter;
    let include_hidden = view.state.nodes_include_hidden;
    let selected_refs = &pool.selected_refs;
    let filtered = pool.filtered.borrow();
    let query = filtered
        .as_ref()
        .and_then(|rows| rows.query.as_deref())
        .unwrap_or_default();

    let mut targets: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut skipped_offline_provider = false;

    let use_selection = selected_refs.iter().any(|key| {
        filtered
            .as_ref()
            .is_some_and(|rows| rows.selectable.contains_key(key.as_str()))
    });
    for node in &view.state.nodes {
        if !include_hidden && node.hidden {
            continue;
        }
        let included = if use_selection {
            selected_refs.contains(&node.node_ref)
        } else {
            matches_source_filter(&node.origin, filter) && matches_normalized_search(node, query)
        };
        if !included {
            continue;
        }
        if is_provider_readonly(node) && !core_online {
            skipped_offline_provider = true;
            continue;
        }
        let delay_ref = node_delay_ref(node);
        if !delay_ref.trim().is_empty() && seen.insert(delay_ref.clone()) {
            targets.push(delay_ref);
        }
    }

    drop(filtered);
    if targets.is_empty() {
        let notice = if skipped_offline_provider {
            Notification::warning(tr(lang, "profiles.nodepool.core_offline_notice"))
        } else {
            Notification::info(tr(lang, "profiles.nodepool.batch_delay_empty"))
        };
        window.push_notification(notice, cx);
        return;
    }

    view.profiles_page.node_pool.delay_batch = Some(DelayBatch {
        total: targets.len(),
        queued: targets.into_iter(),
        current: Vec::new(),
    });
    view.pump_node_delay_batch(cx);
}

fn is_provider_readonly(node: &McpNodePoolEntry) -> bool {
    node.origin == "provider"
}

pub(crate) fn matches_source_filter(origin: &str, filter: NodeSourceFilter) -> bool {
    filter == NodeSourceFilter::All || NodeSourceFilter::from_origin(origin) == Some(filter)
}

pub(crate) fn format_node_short_id(node: &McpNodePoolEntry) -> String {
    if let Some(id) = node
        .node_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return id.chars().take(crate::config::nodes::NODE_ID_LEN).collect();
    }
    if let Some(id) = node.node_ref.strip_prefix("manual:") {
        let trimmed = id.trim();
        if !trimmed.is_empty() {
            return trimmed
                .chars()
                .take(crate::config::nodes::NODE_ID_LEN)
                .collect();
        }
    }
    if let Some(rest) = node.node_ref.strip_prefix("sub:")
        && let Some((_, id)) = rest.split_once(':')
    {
        let trimmed = id.trim();
        if !trimmed.is_empty() {
            return trimmed
                .chars()
                .take(crate::config::nodes::NODE_ID_LEN)
                .collect();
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SubscriptionPillColors {
    pub(crate) bg: Hsla,
    pub(crate) border: Hsla,
    pub(crate) fg: Hsla,
}

#[derive(Clone, Copy)]
struct SubscriptionSwatch {
    light_fg: u32,
    light_bg: u32,
    light_border: u32,
    dark_fg: u32,
    dark_bg: u32,
    dark_border: u32,
}

/// Curated low-saturation tinted hues aligned with Verge's restrained desktop palette.
/// Each slot maintains >= 4.5:1 WCAG AA text contrast in both Light and Dark themes.
const SUBSCRIPTION_PALETTE: &[SubscriptionSwatch] = &[
    // Violet
    SubscriptionSwatch {
        light_fg: 0x5c4282,
        light_bg: 0xf3eff9,
        light_border: 0xd9cde9,
        dark_fg: 0xcfbbe8,
        dark_bg: 0x262033,
        dark_border: 0x45395c,
    },
    // Indigo
    SubscriptionSwatch {
        light_fg: 0x454c8a,
        light_bg: 0xf0f1fa,
        light_border: 0xd1d4eb,
        dark_fg: 0xb5baf0,
        dark_bg: 0x202236,
        dark_border: 0x393d63,
    },
    // Steel Blue
    SubscriptionSwatch {
        light_fg: 0x2f588f,
        light_bg: 0xeef3fa,
        light_border: 0xcad8eb,
        dark_fg: 0xa2bfe8,
        dark_bg: 0x1d2636,
        dark_border: 0x334563,
    },
    // Sky
    SubscriptionSwatch {
        light_fg: 0x22607d,
        light_bg: 0xedf5f9,
        light_border: 0xc4dce8,
        dark_fg: 0x91c6de,
        dark_bg: 0x1a2832,
        dark_border: 0x2e495c,
    },
    // Teal
    SubscriptionSwatch {
        light_fg: 0x226662,
        light_bg: 0xedf6f5,
        light_border: 0xc3dedc,
        dark_fg: 0x8bc9c4,
        dark_bg: 0x192a2b,
        dark_border: 0x2d4d4d,
    },
    // Sage
    SubscriptionSwatch {
        light_fg: 0x2d6647,
        light_bg: 0xeef6f1,
        light_border: 0xc5decb,
        dark_fg: 0x92cca9,
        dark_bg: 0x1b2b23,
        dark_border: 0x304f40,
    },
    // Amber
    SubscriptionSwatch {
        light_fg: 0x805121,
        light_bg: 0xfaf3eb,
        light_border: 0xe6d2ba,
        dark_fg: 0xdbb582,
        dark_bg: 0x2e241a,
        dark_border: 0x54402a,
    },
    // Terracotta
    SubscriptionSwatch {
        light_fg: 0x8c4435,
        light_bg: 0xfaf1ee,
        light_border: 0xe8ccc4,
        dark_fg: 0xe3a496,
        dark_bg: 0x30201e,
        dark_border: 0x593834,
    },
    // Rose
    SubscriptionSwatch {
        light_fg: 0x8a3d5a,
        light_bg: 0xf9f0f4,
        light_border: 0xe6cad6,
        dark_fg: 0xe0a2b9,
        dark_bg: 0x301f27,
        dark_border: 0x573645,
    },
];

pub(crate) const SUBSCRIPTION_PALETTE_LEN: usize = SUBSCRIPTION_PALETTE.len();

const FNV1A_32_OFFSET_BASIS: u32 = 0x811c_9dc5;
const FNV1A_32_PRIME: u32 = 0x0100_0193;

/// Deterministic FNV-1a 32-bit hash for stable per-subscription badge color assignment.
pub(crate) fn subscription_hash(key: &str) -> u32 {
    let mut hash = FNV1A_32_OFFSET_BASIS;
    for &byte in key.as_bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(FNV1A_32_PRIME);
    }
    hash
}

pub(crate) fn subscription_palette_index(key: &str) -> usize {
    (subscription_hash(key) as usize) % SUBSCRIPTION_PALETTE_LEN
}

pub(crate) fn subscription_palette_slot(index: usize, dark: bool) -> SubscriptionPillColors {
    let swatch = SUBSCRIPTION_PALETTE[index % SUBSCRIPTION_PALETTE_LEN];
    if dark {
        SubscriptionPillColors {
            bg: rgb(swatch.dark_bg).into(),
            border: rgb(swatch.dark_border).into(),
            fg: rgb(swatch.dark_fg).into(),
        }
    } else {
        SubscriptionPillColors {
            bg: rgb(swatch.light_bg).into(),
            border: rgb(swatch.light_border).into(),
            fg: rgb(swatch.light_fg).into(),
        }
    }
}

pub(crate) fn subscription_pill_colors(key: &str, dark: bool) -> SubscriptionPillColors {
    subscription_palette_slot(subscription_palette_index(key), dark)
}

pub(crate) fn subscription_color_key(node: &McpNodePoolEntry) -> Option<&str> {
    if node.origin != "subscription" {
        return None;
    }
    node.profile_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            node.profile_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum NodeSourceBadgeKind {
    Manual,
    Provider,
    Subscription { color_key: String },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct NodeSourceCellDisplay {
    pub(crate) kind: NodeSourceBadgeKind,
    pub(crate) label: String,
    pub(crate) tooltip: Option<String>,
}

/// Returns the compact 8-character pool ID for the table's ID column, or `None` for read-only
/// provider entries without a pool ID (rendered as muted `—`).
pub(crate) fn format_node_table_id(node: &McpNodePoolEntry) -> Option<String> {
    if is_provider_readonly(node) {
        return node
            .node_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|id| id.chars().take(crate::config::nodes::NODE_ID_LEN).collect());
    }
    if let Some(id) = node
        .node_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(id.chars().take(crate::config::nodes::NODE_ID_LEN).collect());
    }
    if let Some(id) = node.node_ref.strip_prefix("manual:") {
        let trimmed = id.trim();
        if !trimmed.is_empty() {
            return Some(
                trimmed
                    .chars()
                    .take(crate::config::nodes::NODE_ID_LEN)
                    .collect(),
            );
        }
    }
    if let Some(rest) = node.node_ref.strip_prefix("sub:")
        && let Some((_, id)) = rest.split_once(':')
    {
        let raw = id.trim();
        let trimmed = raw.strip_prefix("sha256:").unwrap_or(raw);
        if !trimmed.is_empty() {
            return Some(
                trimmed
                    .chars()
                    .take(crate::config::nodes::NODE_ID_LEN)
                    .collect(),
            );
        }
    }
    None
}

pub(crate) fn format_source_cell_display(
    node: &McpNodePoolEntry,
    lang: Lang,
) -> NodeSourceCellDisplay {
    match node.origin.as_str() {
        "manual" => NodeSourceCellDisplay {
            kind: NodeSourceBadgeKind::Manual,
            label: tr(lang, "profiles.nodepool.origin.manual").to_owned(),
            tooltip: None,
        },
        "provider" => {
            let origin_word = tr(lang, "profiles.nodepool.origin.provider");
            let primary_provider = node
                .provider
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or_else(|| format_node_source(node));
            let label = match primary_provider {
                Some(ref name) => format!("{origin_word} · {name}"),
                None => origin_word.to_owned(),
            };
            let tooltip = format_node_source(node)
                .map(|detail| {
                    i18n::fmt(
                        lang,
                        "profiles.nodepool.source_provider_tip",
                        &[("name", &detail)],
                    )
                })
                .or_else(|| Some(origin_word.to_owned()));
            NodeSourceCellDisplay {
                kind: NodeSourceBadgeKind::Provider,
                label,
                tooltip,
            }
        }
        _ => {
            let sub_name = format_node_source(node);
            let label = sub_name
                .clone()
                .unwrap_or_else(|| tr(lang, "profiles.nodepool.origin.subscription").to_owned());
            let color_key = subscription_color_key(node)
                .unwrap_or(label.as_str())
                .to_owned();
            let tooltip = Some(match sub_name {
                Some(ref name) => i18n::fmt(
                    lang,
                    "profiles.nodepool.source_subscription_tip",
                    &[("name", name)],
                ),
                None => tr(lang, "profiles.nodepool.origin.subscription").to_owned(),
            });
            NodeSourceCellDisplay {
                kind: NodeSourceBadgeKind::Subscription { color_key },
                label,
                tooltip,
            }
        }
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

#[cfg(test)]
pub(crate) fn matches_search(node: &McpNodePoolEntry, query: &str) -> bool {
    matches_normalized_search(node, &query.trim().to_lowercase())
}

fn matches_normalized_search(node: &McpNodePoolEntry, query: &str) -> bool {
    // The displayed short ID is always a substring of node_id or node_ref.
    query.is_empty()
        || contains_ignore_case(&node.name, query)
        || contains_ignore_case(&node.protocol, query)
        || contains_ignore_case(&node.node_ref, query)
        || [
            node.node_id.as_deref(),
            node.display_name.as_deref(),
            node.profile_id.as_deref(),
            node.profile_name.as_deref(),
            node.provider.as_deref(),
            node.content_fp.as_deref(),
            node.endpoint_fp.as_deref(),
        ]
        .into_iter()
        .flatten()
        .any(|value| contains_ignore_case(value, query))
        || node.tags.iter().any(|tag| contains_ignore_case(tag, query))
        || node.metrics.as_ref().is_some_and(|metrics| {
            [metrics.ipv4.as_ref(), metrics.ipv6.as_ref()]
                .into_iter()
                .flatten()
                .any(|obs| observation_matches_query(obs, query))
        })
}

fn observation_matches_query(obs: &McpIpFamilyObservation, query: &str) -> bool {
    contains_ignore_case(&obs.ip, query)
        || [
            obs.asn.as_deref(),
            obs.org.as_deref(),
            obs.country.as_deref(),
            obs.country_code.as_deref(),
            obs.city.as_deref(),
            obs.ip_type.as_deref(),
        ]
        .into_iter()
        .flatten()
        .any(|value| contains_ignore_case(value, query))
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

// ListNodes replaces the whole Vec. A write can advance the revision before
// the new list arrives, and a hidden-node refetch can reuse that revision.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct NodeListKey {
    revision: u64,
    address: usize,
    len: usize,
}

impl NodeListKey {
    pub(super) fn new(nodes: &[McpNodePoolEntry], revision: u64) -> Self {
        Self {
            revision,
            address: nodes.as_ptr() as usize,
            len: nodes.len(),
        }
    }
}

#[derive(Default)]
pub(super) struct SourceRows {
    pub(super) indices: Vec<usize>,
    visible_selectable: Vec<Rc<str>>,
}

struct FilteredNodes {
    list: NodeListKey,
    include_hidden: bool,
    query: Option<String>,
    hidden_count: usize,
    selectable: HashMap<Rc<str>, usize>,
    // Each tab's count is its indices.len(), including read-only providers.
    by_source: [Rc<SourceRows>; NodeSourceFilter::ALL.len()],
}

impl FilteredNodes {
    fn new(nodes: &[McpNodePoolEntry], list: NodeListKey, include_hidden: bool) -> Self {
        let mut hidden_count = 0;
        let mut selectable = HashMap::new();
        for node in nodes {
            if node.hidden {
                hidden_count += 1;
                if !include_hidden {
                    continue;
                }
            }
            // Selection spans all sources, including rows hidden by search.
            if !is_provider_readonly(node) {
                *selectable
                    .entry(Rc::<str>::from(node.node_ref.as_str()))
                    .or_default() += 1;
            }
        }
        Self {
            list,
            include_hidden,
            query: None,
            hidden_count,
            selectable,
            by_source: Default::default(),
        }
    }

    fn search(&mut self, nodes: &[McpNodePoolEntry], query: &str) {
        let query = query.trim().to_lowercase();
        if self.query.as_ref() == Some(&query) {
            return;
        }
        let mut by_source = NodeSourceFilter::ALL.map(|_| SourceRows::default());
        for (index, node) in nodes.iter().enumerate() {
            if (!self.include_hidden && node.hidden) || !matches_normalized_search(node, &query) {
                continue;
            }
            let reference = if is_provider_readonly(node) {
                None
            } else {
                self.selectable.get_key_value(node.node_ref.as_str())
            };
            let source = NodeSourceFilter::from_origin(&node.origin);
            for tab in [Some(NodeSourceFilter::All), source].into_iter().flatten() {
                let rows = &mut by_source[tab as usize];
                rows.indices.push(index);
                if let Some((reference, _)) = reference {
                    rows.visible_selectable.push(reference.clone());
                }
            }
        }
        self.by_source = by_source.map(Rc::new);
        self.query = Some(query);
    }
}

impl NodePoolState {
    pub(super) fn filtered_nodes(
        &self,
        nodes: &[McpNodePoolEntry],
        revision: u64,
        include_hidden: bool,
        query: &str,
    ) -> (Rc<SourceRows>, usize, usize) {
        let list = NodeListKey::new(nodes, revision);
        let mut cache = self.filtered.borrow_mut();
        if cache
            .as_ref()
            .is_some_and(|hit| hit.list != list || hit.include_hidden != include_hidden)
        {
            *cache = None;
        }
        let filtered = cache.get_or_insert_with(|| FilteredNodes::new(nodes, list, include_hidden));
        filtered.search(nodes, query);
        let selected_count = self
            .selected_refs
            .iter()
            .filter_map(|r| filtered.selectable.get(r.as_str()))
            .sum();
        (
            filtered.by_source[self.source_filter as usize].clone(),
            filtered.hidden_count,
            selected_count,
        )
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
    let layout = view.node_pool_columns().table_layout(content_width);

    let inputs = window.use_keyed_state("profiles-nodepool-inputs", cx, |window, cx| {
        NodePoolInputs::new(lang, window, cx)
    });
    if inputs.read(cx).lang != lang {
        inputs.update(cx, |state, cx| {
            state.sync_placeholders(lang, window, cx);
        });
    }

    let search_input = inputs.read(cx).search.clone();
    let pool = &view.profiles_page.node_pool;
    let source_filter = pool.source_filter;
    let include_hidden = view.state.nodes_include_hidden;
    let search_query = search_input.read(cx).value();
    let (filtered, hidden_count, selected_non_provider_count) = pool.filtered_nodes(
        &view.state.nodes,
        view.state.nodes_revision,
        include_hidden,
        &search_query,
    );
    let hidden_count = hidden_count + view.state.nodes_hidden_filtered_count;
    let all_visible_selected = !filtered.visible_selectable.is_empty()
        && filtered.visible_selectable.len() <= selected_non_provider_count
        && filtered
            .visible_selectable
            .iter()
            .all(|r| pool.selected_refs.contains(r.as_ref()));

    let filter_toolbar = render_filter_toolbar(
        view,
        &search_input,
        source_filter,
        include_hidden,
        hidden_count,
        layout,
        hairline,
        window,
        cx,
    );

    let selection_bar = (selected_non_provider_count > 0)
        .then(|| render_selection_bar(view, selected_non_provider_count, hairline, cx));

    let table_header = render_table_header(
        lang,
        all_visible_selected,
        filtered.clone(),
        layout,
        hairline,
        cx,
    );

    let table_body = render_table_body(
        view,
        &filtered.indices,
        &search_input,
        !search_query.trim().is_empty() || source_filter != NodeSourceFilter::All,
        layout,
        hairline,
        window,
        cx,
    );

    v_flex()
        .debug_selector(|| "profiles-nodepool-view".into())
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_hidden()
        .child(filter_toolbar)
        .when_some(selection_bar, |root, bar| root.child(bar))
        .child(table_header)
        .child(table_body)
        .when(!view.state.route_comparison.is_empty(), |panel| {
            panel.child(render_route_comparison(view, hairline, cx))
        })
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
    window: &mut Window,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let control_height = px(metrics::TOOLBAR_CONTROL_HEIGHT);
    let search_width = if layout.compact { px(156.) } else { px(220.) };
    let provider_name = active_ip_provider_display(&view.state.ip_provider_settings, lang);
    let provider_tip = tr(lang, "profiles.nodepool.ip_source_tip");

    let entity = cx.entity().downgrade();
    let current = view.node_pool_columns();
    let is_default = current == NodePoolColumnVisibility::default();
    let columns_tip = tr(lang, "profiles.nodepool.columns");
    let columns = crate::cell_bridge::cell_dropdown(
        "nodepool-columns-dd",
        CellPlacement::new(CellSide::Below, CellAlign::End).gap(space::_6),
        window,
        cx,
        move |is_open, toggle| {
            div()
                .id("nodepool-columns-wrap")
                .flex_none()
                .debug_selector(|| "nodepool-columns".into())
                .tooltip(move |window, cx| Tooltip::new(columns_tip).build(window, cx))
                .child(
                    CellButton::new("nodepool-columns")
                        .variant(CellButtonVariant::Icon)
                        .icon(CellIcon::Table)
                        .pressed(is_open)
                        .on_click(move |ev, window, cx| toggle(ev, window, cx)),
                )
                .into_any_element()
        },
        move |dismiss| {
            let mut menu = CellMenu::new("nodepool-columns-menu").width(204.);
            for (ix, (column, key)) in [
                (NodeColumn::Id, "profiles.nodepool.col.id"),
                (NodeColumn::Name, "profiles.nodepool.col.name"),
                (NodeColumn::Protocol, "profiles.nodepool.col.protocol"),
                (NodeColumn::Source, "profiles.nodepool.col.source"),
                (NodeColumn::Exit, "profiles.nodepool.col.exit"),
                (NodeColumn::References, "profiles.nodepool.col.references"),
                (NodeColumn::Delay, "profiles.nodepool.col.delay"),
            ]
            .into_iter()
            .enumerate()
            {
                let mut next = current;
                let field = match column {
                    NodeColumn::Id => &mut next.id,
                    NodeColumn::Name => &mut next.name,
                    NodeColumn::Protocol => &mut next.protocol,
                    NodeColumn::Source => &mut next.source,
                    NodeColumn::Exit => &mut next.exit,
                    NodeColumn::References => &mut next.references,
                    NodeColumn::Delay => &mut next.delay,
                };
                let checked = *field;
                *field = !checked;
                let target = entity.clone();
                let item_dismiss = dismiss.clone();
                menu = menu.item(
                    CellMenuItem::new(("nodepool-col-item", ix), tr(lang, key))
                        .active(checked)
                        .trailing(checked.then_some(CellIcon::Check))
                        .on_click(move |_, window, cx| {
                            item_dismiss(window, cx);
                            let _ = target
                                .update(cx, |view, cx| view.set_node_pool_columns(next, cx));
                        }),
                );
            }
            let target = entity.clone();
            menu.item(
                CellMenuItem::new(
                    "nodepool-col-reset",
                    tr(lang, "profiles.nodepool.columns_reset"),
                )
                .icon(CellIcon::Undo)
                .disabled(is_default)
                .on_click(move |_, window, cx| {
                    dismiss(window, cx);
                    let _ = target.update(cx, |view, cx| {
                        view.set_node_pool_columns(NodePoolColumnVisibility::default(), cx);
                    });
                }),
            )
        },
    );

    let seg_entity = cx.entity().downgrade();
    let source_items: Vec<CellSegmentItem> = NodeSourceFilter::ALL
        .iter()
        .map(|tab| CellSegmentItem::new(tab.id(), tr(lang, tab.label_key())))
        .collect();
    let source_tabs = div()
        .relative()
        .flex_none()
        .w(px(296.))
        .debug_selector(|| "nodepool-source-tabs".into())
        .child(
            CellSegmented::new("nodepool-source-tabs", source_items, source_filter.id())
                .full_width()
                .glass(true)
                .on_change(move |value, _, cx| {
                    if let Some(tab) = NodeSourceFilter::ALL
                        .into_iter()
                        .find(|t| t.id() == value.as_ref())
                    {
                        let _ = seg_entity.update(cx, |this, cx| {
                            if this.profiles_page.node_pool.source_filter != tab {
                                this.profiles_page.node_pool.source_filter = tab;
                                cx.notify();
                            }
                        });
                    }
                }),
        )
        .child(
            h_flex()
                .absolute()
                .inset_0()
                .children(NodeSourceFilter::ALL.map(|tab| {
                    let id = tab.id();
                    div()
                        .flex_1()
                        .h_full()
                        .debug_selector(move || id.into())
                })),
        );

    let hidden_label = i18n::fmt(
        lang,
        if layout.compact {
            "profiles.nodepool.hidden_short"
        } else {
            "profiles.nodepool.show_hidden"
        },
        &[("count", &hidden_count.to_string())],
    );

    let hidden_entity = cx.entity().downgrade();
    let toggle_hidden_switch = h_flex()
        .id("nodepool-toggle-hidden-wrap")
        .debug_selector(|| "nodepool-toggle-hidden".into())
        .h(control_height)
        .gap_n(space::_8)
        .items_center()
        .flex_shrink_0()
        .child(
            CellSwitch::new("nodepool-toggle-hidden-switch", include_hidden)
                .size(CellSwitchSize::Small)
                .on_change(move |next, _, cx| {
                    let _ = hidden_entity.update(cx, |this, cx| {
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
                    });
                }),
        )
        .child(
            div()
                .type_style(style::LABEL)
                .fg(cx)
                .child(hidden_label),
        );

    let compose_btn = if layout.compact {
        let tip = tr(lang, "profiles.nodepool.compose.button");
        div()
            .id("nodepool-open-compose-wrap")
            .flex_none()
            .debug_selector(|| "nodepool-open-compose".into())
            .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
            .child(
                CellButton::new("nodepool-open-compose")
                    .variant(CellButtonVariant::Icon)
                    .icon(CellIcon::FileText)
                    .on_click(cx.listener(|this, _, window, cx| {
                        open_compose_profile_dialog(this, window, cx);
                    })),
            )
            .into_any_element()
    } else {
        div()
            .flex_none()
            .debug_selector(|| "nodepool-open-compose".into())
            .child(
                CellButton::new("nodepool-open-compose")
                    .variant(CellButtonVariant::Ghost)
                    .leading(CellIcon::FileText)
                    .label(tr(lang, "profiles.nodepool.compose.button"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        open_compose_profile_dialog(this, window, cx);
                    })),
            )
            .into_any_element()
    };

    let ip_provider_pill = {
        let tip = format!("{provider_name} — {provider_tip}");
        let btn = CellButton::new("nodepool-ip-provider-indicator");
        let btn = if layout.compact {
            btn.variant(CellButtonVariant::Icon).icon(CellIcon::Globe)
        } else {
            btn.variant(CellButtonVariant::Ghost)
                .leading(CellIcon::Globe)
                .label(provider_name)
        };
        div()
            .id("nodepool-ip-provider-indicator-wrap")
            .flex_none()
            .debug_selector(|| "nodepool-ip-provider-indicator".into())
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .child(btn.on_click(cx.listener(|this, _, _, cx| {
                this.navigate(Page::Test, cx);
            })))
    };

    h_flex()
        .debug_selector(|| "nodepool-filter-toolbar".into())
        .w_full()
        .flex_shrink_0()
        .px_n(space::_20)
        .py_n(space::_8)
        .gap_n(space::_8)
        .items_center()
        .justify_between()
        .flex_wrap()
        .bg_card(cx)
        .border_b_1()
        .border_color(hairline)
        .child(
            h_flex()
                .items_center()
                .gap_n(space::_8)
                .flex_wrap()
                .child(
                    div()
                        .id("nodepool-search-wrap")
                        .debug_selector(|| "nodepool-search".into())
                        .tooltip(move |window, cx| {
                            Tooltip::new(tr(lang, "profiles.nodepool.search_hint"))
                                .build(window, cx)
                        })
                        .w(search_width)
                        .flex_shrink_0()
                        .child(CellSearchField::new(search_input)),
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
                .child(ip_provider_pill)
                .child(columns),
        )
        .into_any_element()
}

fn open_route_comparison(view: &mut MainView, window: &mut Window, cx: &mut Context<MainView>) {
    let lang = view.lang();
    let owner = cx.entity();
    let choices: Vec<_> = view
        .state
        .nodes
        .iter()
        .filter(|node| {
            view.profiles_page
                .node_pool
                .selected_refs
                .contains(&node.node_ref)
        })
        .filter_map(|node| Some((node.node_id.clone()?, effective_node_name(node).to_owned())))
        .collect();
    if choices.len() > ROUTE_COMPARISON_MAX_TARGETS {
        window.push_notification(Notification::warning(tr(lang, "profiles.routes.limit")), cx);
        return;
    }
    window.open_dialog(cx, move |dialog, _, cx| {
        dialog
            .title(tr(lang, "profiles.routes.pick_exit"))
            .child(
                div()
                    .type_style(style::BODY)
                    .text_color(cx.theme().muted_foreground)
                    .child(tr(lang, "profiles.routes.hint")),
            )
            .child(
                super::FrostedScroll::max_height(
                    "nodepool-route-exit-scroll",
                    px(318.),
                    ink(c::BACKGROUND, cx),
                    super::FrostedEdgeMode::ListRims,
                )
                .scrollbar(true)
                .gap_n(space::_4)
                .children(choices.iter().enumerate().map(|(index, (id, name))| {
                        let owner = owner.clone();
                        let exit = id.clone();
                        let relays: Vec<_> = choices
                            .iter()
                            .filter(|(other, _)| other != id)
                            .map(|(other, _)| other.clone())
                            .collect();
                        Button::new(("compare-exit", index))
                            .debug_selector(move || format!("compare-exit-{index}"))
                            .w_full()
                            .outline()
                            .label(format!("{name} · {id}"))
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                owner.update(cx, |view, cx| {
                                    view.state.route_comparison.clear();
                                    view.dispatch(
                                        UiAction::CompareNodeRoutes {
                                            node_id: exit.clone(),
                                            relays: relays.clone(),
                                        },
                                        cx,
                                    );
                                });
                            })
                    })),
            )
    });
}

fn render_route_comparison(
    view: &MainView,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let mono = cx.theme().mono_font_family.clone();
    let rows = &view.state.route_comparison;
    let name = |id: &str| {
        view.state
            .nodes
            .iter()
            .find(|node| node.node_id.as_deref() == Some(id))
            .map(|node| format!("{} · {id}", effective_node_name(node)))
            .unwrap_or_else(|| id.to_owned())
    };
    let exit = name(&rows[0].node_id);
    let unavailable = tr(lang, "profiles.routes.failed");
    v_flex()
        .id("nodepool-route-comparison")
        .debug_selector(|| "nodepool-route-comparison".into())
        .absolute()
        .top(px(12.))
        .left(px(metrics::PAGE_INSET))
        .right(px(metrics::PAGE_INSET))
        .occlude()
        .squircle_look(
            radius::CARD,
            Look::new()
                .fill(ink(c::CARD, cx))
                .border(line::HAIRLINE, ink(c::HAIRLINE_SUBTLE, cx))
                .clip(),
        )
        .shadow(appearance::panel_shadows(cx))
        .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
        .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
        .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_up(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .child(
            h_flex()
                .w_full()
                .px_n(space::_20)
                .py_n(space::_12)
                .gap_n(space::_8)
                .justify_between()
                .items_center()
                .border_b_1()
                .border_color(hairline)
                .child(
                    crate::cell_bridge::fade_text(
                        format!("{} · {exit}", tr(lang, "profiles.routes.compare")),
                        style::BASE,
                        false,
                        ink(c::FOREGROUND, cx),
                        cx,
                    )
                    .flex_1(),
                )
                .child(
                    div()
                        .flex_none()
                        .debug_selector(|| "dismiss-comparison".into())
                        .child(
                            CellButton::new("dismiss-comparison")
                                .variant(CellButtonVariant::Ghost)
                                .leading(CellIcon::Close)
                                .label(tr(lang, "common.close"))
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.state.route_comparison.clear();
                                    cx.notify();
                                })),
                        ),
                ),
        )
        .child(
            super::FrostedScroll::max_height(
                "nodepool-route-comparison-scroll",
                px(220.),
                ink(c::CARD, cx),
                super::FrostedEdgeMode::ListRims,
            )
            .scrollbar(true)
            .px_n(space::_20)
            .py_n(space::_12)
            .gap_n(space::_8)
            .children(rows.iter().map(|row| {
                    let relay = row
                        .dialers
                        .first()
                        .map(|id| name(id))
                        .unwrap_or_else(|| tr(lang, "profiles.routes.no_relay").to_owned());
                    let delay = row
                        .delay_ms
                        .map(|ms| format!("{ms} ms"))
                        .unwrap_or_else(|| unavailable.to_owned());
                    let ip_lines: Vec<String> = [row.ipv4.as_ref(), row.ipv6.as_ref()]
                        .into_iter()
                        .flatten()
                        .map(|ip| {
                            format!("{} {}", ip.ip, ip.asn.as_deref().unwrap_or_default())
                                .trim()
                                .to_owned()
                        })
                        .collect();
                    h_flex()
                        .w_full()
                        .type_style(style::LABEL)
                        .gap_3()
                        .items_start()
                        .child(div().flex_1().min_w_0().child(relay))
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_features(appearance::tabular_nums())
                                .child(delay),
                        )
                        .child(if ip_lines.is_empty() {
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(mono.clone())
                                .text_color(cx.theme().muted_foreground)
                                .child(unavailable.to_owned())
                                .into_any_element()
                        } else {
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_n(space::_2)
                                .children(ip_lines.into_iter().map(|line| {
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .font_family(mono.clone())
                                        .text_color(cx.theme().muted_foreground)
                                        .child(line)
                                }))
                                .into_any_element()
                        })
                })),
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
        .px_n(space::_20)
        .py_n(space::_8)
        .gap_n(space::_12)
        .items_center()
        .justify_between()
        .bg(ink_alpha(c::ACCENT, if dark { 0.55 } else { 0.65 }, cx))
        .border_b_1()
        .border_color(hairline)
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(3.))
                .bg(ink(c::PRIMARY, cx)),
        )
        .child(
            h_flex()
                .items_center()
                .gap_n(space::_8)
                .child(
                    div()
                        .type_style(style::LABEL.tabular())
                        .fg(cx)
                        .child(count_text),
                )
                .child(
                    div()
                        .flex_none()
                        .debug_selector(|| "nodepool-clear-selection".into())
                        .child(
                            CellButton::new("nodepool-clear-selection")
                                .variant(CellButtonVariant::Ghost)
                                .label(tr(lang, "profiles.nodepool.clear_selection"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.profiles_page.node_pool.selected_refs.clear();
                                    cx.notify();
                                })),
                        ),
                ),
        )
        .child(
            h_flex()
                .items_center()
                .gap_n(space::_8)
                .when(selected_count >= 2, |bar| {
                    bar.child(
                        div()
                            .flex_none()
                            .debug_selector(|| "compare-node-routes".into())
                            .child(
                                CellButton::new("compare-node-routes")
                                    .variant(CellButtonVariant::Secondary)
                                    .label(tr(lang, "profiles.routes.compare"))
                                    .disabled(probing)
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        open_route_comparison(view, window, cx)
                                    })),
                            ),
                    )
                })
                .child(
                    div()
                        .flex_none()
                        .debug_selector(|| "nodepool-probe-selected".into())
                        .child({
                            let btn = CellButton::new("nodepool-probe-selected")
                                .variant(CellButtonVariant::Secondary)
                                .disabled(probing)
                                .label(tr(lang, "profiles.nodepool.probe_selected"))
                                .on_click(cx.listener(|this, _, _, cx| {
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
                                        node_refs.push(node.node_ref.clone());
                                    }
                                    if !node_refs.is_empty() {
                                        this.dispatch(
                                            UiAction::ProbeNodeIp {
                                                node_ids: Vec::new(),
                                                node_refs,
                                                timeout_secs: Some(PROBE_DEFAULT_TIMEOUT_SECS),
                                            },
                                            cx,
                                        );
                                    }
                                }));
                            if probing {
                                btn.icon_slot(cell_ui::motion::spinner(
                                    "nodepool-probe-selected-spin",
                                    I::MD,
                                    ink(c::GLYPH, cx),
                                ))
                            } else {
                                btn.leading(CellIcon::Globe)
                            }
                        }),
                )
                .child(
                    div()
                        .flex_none()
                        .debug_selector(|| "nodepool-compose-selected".into())
                        .child(
                            CellButton::new("nodepool-compose-selected")
                                .variant(CellButtonVariant::Primary)
                                .label(tr(lang, "profiles.nodepool.compose_selected"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    open_compose_profile_dialog(this, window, cx);
                                })),
                        ),
                ),
        )
        .into_any_element()
}

fn render_table_header(
    lang: Lang,
    all_visible_selected: bool,
    filtered: Rc<SourceRows>,
    layout: TableLayout,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let disabled = filtered.visible_selectable.is_empty();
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
        .type_style(style::CAPTION)
        .text_color(cx.theme().muted_foreground)
        .child(
            h_flex()
                .w(px(20.))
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
                            for node_ref in &filtered.visible_selectable {
                                this.profiles_page
                                    .node_pool
                                    .selected_refs
                                    .remove(node_ref.as_ref());
                            }
                        } else {
                            for node_ref in &filtered.visible_selectable {
                                this.profiles_page
                                    .node_pool
                                    .selected_refs
                                    .insert(node_ref.to_string());
                            }
                        }
                        cx.notify();
                    }),
                    cx,
                )),
        )
        .when_some(layout.id, |row, width| {
            row.child(
                div()
                    .debug_selector(|| "nodepool-col-header-id".into())
                    .w(px(width))
                    .flex_shrink_0()
                    .child(crate::cell_bridge::fade_text(
                        tr(lang, "profiles.nodepool.col.id"),
                        style::CAPTION,
                        false,
                        ink(c::MUTED_FOREGROUND, cx),
                        cx,
                    )),
            )
        })
        .when(layout.name, |row| {
            row.child(
                div()
                    .debug_selector(|| "nodepool-col-header-name".into())
                    .flex_1()
                    .min_w_0()
                    .child(crate::cell_bridge::fade_text(
                        tr(lang, "profiles.nodepool.col.name"),
                        style::CAPTION,
                        false,
                        ink(c::MUTED_FOREGROUND, cx),
                        cx,
                    )),
            )
        })
        .when_some(layout.protocol, |row, width| {
            row.child(
                div()
                    .debug_selector(|| "nodepool-col-header-protocol".into())
                    .w(px(width))
                    .flex_shrink_0()
                    .child(crate::cell_bridge::fade_text(
                        tr(lang, "profiles.nodepool.col.protocol"),
                        style::CAPTION,
                        false,
                        ink(c::MUTED_FOREGROUND, cx),
                        cx,
                    )),
            )
        })
        .when_some(layout.source, |row, width| {
            row.child(
                div()
                    .debug_selector(|| "nodepool-col-header-source".into())
                    .w(px(width))
                    .flex_shrink_0()
                    .child(crate::cell_bridge::fade_text(
                        tr(lang, "profiles.nodepool.col.source"),
                        style::CAPTION,
                        false,
                        ink(c::MUTED_FOREGROUND, cx),
                        cx,
                    )),
            )
        })
        .when_some(layout.exit, |row, width| {
            row.child(
                div()
                    .debug_selector(|| "nodepool-col-header-exit".into())
                    .w(px(width))
                    .flex_shrink_0()
                    .child(crate::cell_bridge::fade_text(
                        tr(lang, "profiles.nodepool.col.exit"),
                        style::CAPTION,
                        false,
                        ink(c::MUTED_FOREGROUND, cx),
                        cx,
                    )),
            )
        })
        .when_some(layout.refs, |row, width| {
            row.child(
                div()
                    .debug_selector(|| "nodepool-col-header-references".into())
                    .w(px(width))
                    .flex_shrink_0()
                    .child(crate::cell_bridge::fade_text(
                        tr(lang, "profiles.nodepool.col.references"),
                        style::CAPTION,
                        false,
                        ink(c::MUTED_FOREGROUND, cx),
                        cx,
                    )),
            )
        })
        .when(!layout.name, |row| row.child(div().flex_1()))
        .when(layout.delay, |row| {
            row.child(
                h_flex()
                    .debug_selector(|| "nodepool-col-header-delay".into())
                    .w(px(DELAY_COL_WIDTH))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .justify_end()
                    .pr_n(space::_4)
                    .child(
                        div()
                            .debug_selector(|| "nodepool-delay-heading".into())
                            .whitespace_nowrap()
                            .child(tr(lang, "profiles.nodepool.col.delay")),
                    ),
            )
        })
        .child(
            h_flex()
                .debug_selector(|| "nodepool-col-header-actions".into())
                .w(px(ACTIONS_COL_WIDTH))
                .flex_shrink_0()
                .overflow_hidden()
                .justify_end()
                .child(
                    div()
                        .whitespace_nowrap()
                        .child(tr(lang, "profiles.nodepool.col.actions")),
                ),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_table_body(
    view: &MainView,
    filtered_nodes: &[usize],
    search_input: &Entity<InputState>,
    has_active_filter: bool,
    layout: TableLayout,
    hairline: Hsla,
    window: &mut Window,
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
            .py_n(space::_16)
            .child(crate::pages::skeleton_rows(5))
            .into_any_element();
    }

    if filtered_nodes.is_empty() {
        let empty = if view.state.nodes.is_empty() || !has_active_filter {
            v_flex()
                .items_center()
                .gap_n(space::_12)
                .child(
                    CellEmpty::new(tr(lang, "profiles.nodepool.empty_title"))
                        .size(CellEmptySize::Small)
                        .icon(CellIcon::Network)
                        .description(tr(lang, "profiles.nodepool.empty_desc")),
                )
                .child(
                    div()
                        .flex_none()
                        .debug_selector(|| "nodepool-empty-import".into())
                        .child(
                            CellButton::new("nodepool-empty-import")
                                .variant(CellButtonVariant::Primary)
                                .leading(CellIcon::Plus)
                                .label(tr(lang, "profiles.nodepool.import.button"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    open_import_node_dialog(this, window, cx);
                                })),
                        ),
                )
                .into_any_element()
        } else {
            let clear_search = search_input.clone();
            v_flex()
                .items_center()
                .gap_n(space::_12)
                .child(
                    CellEmpty::new(tr(lang, "profiles.nodepool.empty_filtered_title"))
                        .size(CellEmptySize::Small)
                        .icon(CellIcon::Search)
                        .description(tr(lang, "profiles.nodepool.empty_filtered_desc")),
                )
                .child(
                    div()
                        .flex_none()
                        .debug_selector(|| "nodepool-clear-filters".into())
                        .child(
                            CellButton::new("nodepool-clear-filters")
                                .variant(CellButtonVariant::Secondary)
                                .label(tr(lang, "profiles.nodepool.clear_filters"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.profiles_page.node_pool.source_filter =
                                        NodeSourceFilter::All;
                                    clear_search.update(cx, |s, cx| s.set_value("", window, cx));
                                    cx.notify();
                                })),
                        ),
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
            .py_n(space::_16)
            .child(empty)
            .into_any_element();
    }

    let mut rows = v_flex().w_full();
    for (idx, &index) in filtered_nodes.iter().enumerate() {
        if idx > 0 {
            rows = rows.child(crate::cell_bridge::cell_list_divider(cx));
        }
        let node = &view.state.nodes[index];
        rows = rows.child(render_node_row(idx, node, view, layout, hairline, window, cx));
    }

    super::FrostedScroll::vertical(
        "nodepool-table-scroll",
        ink(c::BACKGROUND, cx),
        super::FrostedEdgeMode::ListRims,
    )
    .scrollbar(true)
    .child(rows)
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_node_row(
    idx: usize,
    node: &McpNodePoolEntry,
    view: &MainView,
    layout: TableLayout,
    hairline: Hsla,
    window: &mut Window,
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
    let menu_node = Rc::new(node.clone());
    let detail_node = menu_node.clone();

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

    let _ = hairline;
    h_flex()
        .id(SharedString::from(row_selector.clone()))
        .debug_selector(move || row_selector)
        .relative()
        .w_full()
        .px_n(space::_20)
        .py_n(space::_10)
        .gap(px(layout.gap))
        .items_center()
        .cursor_pointer()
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
            open_node_detail_dialog(this, (*detail_node).clone(), window, cx);
        }))
        .child(
            h_flex()
                .id(SharedString::from(format!("nodepool-check-cell-{idx}")))
                .w(px(20.))
                .flex_shrink_0()
                .items_center()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(checkbox),
        )
        .when_some(layout.id, |row, width| {
            row.child(render_id_column(idx, node, width, &mono, cx))
        })
        .when(layout.name, |row| {
            row.child(render_name_column(idx, node, lang, cx))
        })
        .when_some(layout.protocol, |row, width| {
            let protocol = node.protocol.trim().to_ascii_uppercase();
            let label = if protocol.is_empty() {
                "—".to_owned()
            } else {
                protocol
            };
            let tip_label = label.clone();
            row.child(
                div()
                    .id(("nodepool-protocol", idx))
                    .debug_selector(move || format!("nodepool-protocol-{idx}"))
                    .w(px(width))
                    .flex_shrink_0()
                    .tooltip(move |window, cx| Tooltip::new(tip_label.clone()).build(window, cx))
                    .child(crate::cell_bridge::fade_text(
                        label,
                        style::CAPTION,
                        true,
                        ink(c::MUTED_FOREGROUND, cx),
                        cx,
                    )),
            )
        })
        .when_some(layout.source, |row, width| {
            row.child(render_source_column(idx, node, width, lang, cx))
        })
        .when_some(layout.exit, |row, width| {
            row.child(render_exit_column(idx, node, view, width, &mono, cx))
        })
        .when_some(layout.refs, |row, width| {
            row.child(render_references_column(
                idx,
                &node.references,
                width,
                lang,
                cx,
            ))
        })
        .when(!layout.name, |row| row.child(div().flex_1()))
        .when(layout.delay, |row| {
            row.child(
                div()
                    .id(SharedString::from(format!("nodepool-delay-cell-{idx}")))
                    .debug_selector(move || format!("nodepool-delay-cell-{idx}"))
                    .w(px(DELAY_COL_WIDTH))
                    .flex_shrink_0()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(render_delay_column(idx, node, view, cx)),
            )
        })
        .child(render_actions_column(idx, menu_node, view, window, cx))
        .into_any_element()
}

fn render_id_column(
    idx: usize,
    node: &McpNodePoolEntry,
    col_width: f32,
    mono: &SharedString,
    cx: &App,
) -> AnyElement {
    let dark = cx.theme().is_dark();
    let full_ref_tip = node.node_ref.clone();
    let badge = if let Some(short_id) = format_node_table_id(node) {
        div()
            .id(SharedString::from(format!("nodepool-id-{idx}")))
            .debug_selector(move || format!("nodepool-id-{idx}"))
            .max_w_full()
            .px_n(space::_6)
            .py_n(space::_2)
            .rounded(px(4.))
            .bg(cx.theme().muted.opacity(if dark { 0.72 } else { 0.75 }))
            .tooltip(move |window, cx| Tooltip::new(full_ref_tip.clone()).build(window, cx))
            .child(crate::cell_bridge::fade_text_tail(
                short_id,
                style::CAPTION.tabular(),
                true,
                ink(c::MUTED_FOREGROUND, cx),
                cx,
            ))
    } else {
        div()
            .id(SharedString::from(format!("nodepool-id-{idx}")))
            .debug_selector(move || format!("nodepool-id-{idx}"))
            .whitespace_nowrap()
            .font_family(mono.clone())
            .type_style(style::LABEL.tabular())
            .text_color(cx.theme().muted_foreground)
            .tooltip(move |window, cx| Tooltip::new(full_ref_tip.clone()).build(window, cx))
            .child("—")
    };

    h_flex()
        .debug_selector(move || format!("nodepool-id-cell-{idx}"))
        .w(px(col_width))
        .flex_shrink_0()
        .overflow_hidden()
        .items_center()
        .child(badge)
        .into_any_element()
}

fn render_name_column(idx: usize, node: &McpNodePoolEntry, lang: Lang, cx: &App) -> AnyElement {
    let dark = cx.theme().is_dark();
    let name = effective_node_name(node).to_owned();
    let name_fg = if node.hidden {
        ink(c::MUTED_FOREGROUND, cx)
    } else {
        ink(c::FOREGROUND, cx)
    };
    v_flex()
        .debug_selector(move || format!("nodepool-name-cell-{idx}"))
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .gap_n(space::_2)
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
                        .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
                        .child(crate::cell_bridge::fade_text(
                            effective_node_name(node).to_owned(),
                            style::CHAT,
                            false,
                            name_fg,
                            cx,
                        )),
                )
                .when(node.hidden, |line| {
                    line.child(
                        CellBadge::new(tr(lang, "profiles.nodepool.hidden_badge"))
                            .variant(CellBadgeVariant::Secondary),
                    )
                }),
        )
        .when(!node.tags.is_empty(), |column| {
            column.child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .items_center()
                    .gap_1p5()
                    .children(node.tags.iter().take(2).enumerate().map(|(tag_idx, tag)| {
                        let tag_tip = tag.clone();
                        div()
                            .id(SharedString::from(format!("nodepool-tag-{idx}-{tag_idx}")))
                            .debug_selector(move || format!("nodepool-tag-{idx}-{tag_idx}"))
                            .min_w_0()
                            .px_n(space::_6)
                            .py_n(space::_2)
                            .rounded(px(5.))
                            .bg(ink_alpha(c::MUTED, if dark { 0.85 } else { 0.72 }, cx))
                            .tooltip(move |window, cx| {
                                Tooltip::new(tag_tip.clone()).build(window, cx)
                            })
                            .child(crate::cell_bridge::fade_text(
                                tag.clone(),
                                style::CAPTION,
                                false,
                                ink(c::MUTED_FOREGROUND, cx),
                                cx,
                            ))
                    })),
            )
        })
        .into_any_element()
}

fn render_source_column(
    idx: usize,
    node: &McpNodePoolEntry,
    col_width: f32,
    lang: Lang,
    cx: &App,
) -> AnyElement {
    let dark = cx.theme().is_dark();
    let display = format_source_cell_display(node, lang);
    let label = display.label;
    let tooltip = display.tooltip;

    let pill = match display.kind {
        NodeSourceBadgeKind::Manual => h_flex()
            .id(SharedString::from(format!("nodepool-source-{idx}")))
            .debug_selector(move || format!("nodepool-source-{idx}"))
            .max_w_full()
            .min_w_0()
            .overflow_hidden()
            .items_center()
            .px_n(space::_6)
            .h(px(22.))
            .rounded(px(5.))
            .bg(cx.theme().muted.opacity(if dark { 0.85 } else { 0.8 }))
            .border_1()
            .border_color(cx.theme().border.opacity(if dark { 0.85 } else { 0.8 }))
            .child(crate::cell_bridge::fade_text(
                label,
                style::CAPTION,
                false,
                ink(c::MUTED_FOREGROUND, cx),
                cx,
            )),
        NodeSourceBadgeKind::Provider => h_flex()
            .id(SharedString::from(format!("nodepool-source-{idx}")))
            .debug_selector(move || format!("nodepool-source-{idx}"))
            .max_w_full()
            .min_w_0()
            .overflow_hidden()
            .items_center()
            .px_n(space::_6)
            .h(px(22.))
            .rounded(px(5.))
            .bg(transparent_black())
            .border_1()
            .border_color(cx.theme().border)
            .when_some(tooltip, |pill, tip| {
                pill.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            })
            .child(crate::cell_bridge::fade_text(
                label,
                style::CAPTION,
                false,
                ink(c::MUTED_FOREGROUND, cx),
                cx,
            )),
        NodeSourceBadgeKind::Subscription { color_key } => {
            let colors = subscription_pill_colors(&color_key, dark);
            h_flex()
                .id(SharedString::from(format!("nodepool-source-{idx}")))
                .debug_selector(move || format!("nodepool-source-{idx}"))
                .max_w_full()
                .min_w_0()
                .overflow_hidden()
                .items_center()
                .gap_n(space::_4)
                .px_n(space::_6)
                .h(px(22.))
                .rounded(px(5.))
                .bg(colors.bg)
                .border_1()
                .border_color(colors.border)
                .when_some(tooltip, |pill, tip| {
                    pill.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                })
                .child(
                    div()
                        .size(px(5.))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(colors.fg),
                )
                .child(crate::cell_bridge::fade_text(
                    label,
                    style::CAPTION,
                    false,
                    colors.fg,
                    cx,
                ))
        }
    };

    h_flex()
        .debug_selector(move || format!("nodepool-source-cell-{idx}"))
        .w(px(col_width))
        .flex_shrink_0()
        .overflow_hidden()
        .items_center()
        .child(pill)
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
    let _ = mono;
    let lang = view.lang();

    if is_provider_readonly(node) {
        let full_label = tr(lang, "profiles.nodepool.provider_readonly").to_owned();
        let visible_label = if col_width < 200. {
            tr(lang, "profiles.nodepool.provider_readonly_compact")
        } else {
            tr(lang, "profiles.nodepool.provider_readonly")
        };
        return div()
            .id(SharedString::from(format!("nodepool-exit-readonly-{idx}")))
            .debug_selector(move || format!("nodepool-exit-cell-{idx}"))
            .w(px(col_width))
            .flex_shrink_0()
            .overflow_hidden()
            .tooltip(move |window, cx| Tooltip::new(full_label.clone()).build(window, cx))
            .child(crate::cell_bridge::fade_text(
                visible_label,
                style::LABEL,
                false,
                ink(c::MUTED_FOREGROUND, cx),
                cx,
            ))
            .into_any_element();
    }

    let probe_error = view
        .state
        .node_probe_errors
        .get(&node.node_ref)
        .filter(|msg| !msg.trim().is_empty())
        .cloned();

    if let Some(metrics) = &node.metrics
        && let Some(primary) = metrics.ipv4.as_ref().or(metrics.ipv6.as_ref())
    {
        let country = primary
            .country_code
            .as_deref()
            .or(primary.country.as_deref());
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
        let meta_line = meta_parts.join(" ");
        let tip = [
            primary.ip.clone(),
            country.unwrap_or_default().to_owned(),
            meta_line.clone(),
            format::updated_at(lang, metrics.probed_at),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
        return v_flex()
            .id(("nodepool-exit", idx))
            .debug_selector(move || format!("nodepool-exit-cell-{idx}"))
            .w(px(col_width))
            .flex_shrink_0()
            .overflow_hidden()
            .gap_n(space::_2)
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .debug_selector(move || format!("nodepool-ip-{idx}"))
                            .min_w_0()
                            .child(crate::cell_bridge::fade_text_tail(
                                primary.ip.clone(),
                                style::NOTE.tabular(),
                                true,
                                ink(c::FOREGROUND, cx),
                                cx,
                            )),
                    )
                    .when_some(country, |row, country| {
                        row.child(
                            div()
                                .max_w(px(36.))
                                .flex_shrink_0()
                                .child(crate::cell_bridge::fade_text(
                                    country.to_owned(),
                                    style::CAPTION,
                                    false,
                                    ink(c::MUTED_FOREGROUND, cx),
                                    cx,
                                )),
                        )
                    }),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .h(px(16.))
                    .items_center()
                    .gap_1()
                    .when_some(primary.ip_type.as_deref(), |row, kind| {
                        row.child(
                            render_ip_type_pill(kind, lang, cx)
                                .py_0()
                                .type_style(style::CAPTION.in_line(14.)),
                        )
                    })
                    .child(
                        crate::cell_bridge::fade_text(
                            meta_line,
                            style::CAPTION.tabular(),
                            false,
                            ink(c::MUTED_FOREGROUND, cx),
                            cx,
                        )
                        .flex_1(),
                    )
                    .when(metrics.revision_stale, |row| {
                        row.child(
                            div()
                                .id(("nodepool-stale", idx))
                                .debug_selector(move || format!("nodepool-stale-{idx}"))
                                .flex_shrink_0()
                                .tooltip(move |window, cx| {
                                    Tooltip::new(tr(lang, "profiles.nodepool.metrics_stale"))
                                        .build(window, cx)
                                })
                                .child(CellIcon::Clock.el(12., ink(c::WARNING, cx))),
                        )
                    })
                    .when_some(probe_error, |row, err| {
                        row.child(render_probe_error_indicator(idx, err, cx))
                    }),
            )
            .into_any_element();
    }

    h_flex()
        .debug_selector(move || format!("nodepool-exit-cell-{idx}"))
        .w(px(col_width))
        .flex_shrink_0()
        .overflow_hidden()
        .items_center()
        .gap_2()
        .child(if let Some(err) = probe_error {
            render_probe_error_indicator(idx, err, cx)
        } else {
            div()
                .type_style(style::LABEL)
                .text_color(cx.theme().muted_foreground)
                .child("—")
                .into_any_element()
        })
        .into_any_element()
}

fn render_probe_error_indicator(idx: usize, err: String, cx: &App) -> AnyElement {
    h_flex()
        .id(SharedString::from(format!("nodepool-probe-error-{idx}")))
        .debug_selector(move || format!("nodepool-probe-error-{idx}"))
        .flex_shrink_0()
        .items_center()
        .tooltip(move |window, cx| Tooltip::new(err.clone()).build(window, cx))
        .child(CellIcon::TriangleAlert.el(12., ink(c::DESTRUCTIVE, cx)))
        .into_any_element()
}

fn render_ip_type_pill(ip_type: &str, lang: Lang, _cx: &App) -> Div {
    let normalized = ip_type.trim().to_ascii_lowercase();
    let (label, variant) = match normalized.as_str() {
        "residential" => (
            tr(lang, "profiles.nodepool.ip_type.residential").to_owned(),
            CellBadgeVariant::Success,
        ),
        "datacenter" | "hosting" => (
            tr(lang, "profiles.nodepool.ip_type.datacenter").to_owned(),
            CellBadgeVariant::Danger,
        ),
        "isp" => (
            tr(lang, "profiles.nodepool.ip_type.isp").to_owned(),
            CellBadgeVariant::Info,
        ),
        "mobile" => (
            tr(lang, "profiles.nodepool.ip_type.mobile").to_owned(),
            CellBadgeVariant::Warning,
        ),
        _ => (ip_type.to_owned(), CellBadgeVariant::Secondary),
    };
    div()
        .flex_shrink_0()
        .child(CellBadge::new(label).variant(variant))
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
            .debug_selector(move || format!("nodepool-refs-cell-{idx}"))
            .w(px(col_width))
            .flex_shrink_0()
            .overflow_hidden()
            .child(crate::cell_bridge::fade_text(
                tr(lang, "profiles.nodepool.unreferenced"),
                style::LABEL,
                false,
                ink(c::MUTED_FOREGROUND, cx),
                cx,
            ))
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
        .debug_selector(move || format!("nodepool-refs-cell-{idx}"))
        .w(px(col_width))
        .flex_shrink_0()
        .min_w_0()
        .overflow_hidden()
        .items_center()
        .gap_1()
        .tooltip(move |window, cx| Tooltip::new(tooltip_text.clone()).build(window, cx))
        .child(crate::cell_bridge::fade_text(
            primary_label,
            style::LABEL,
            false,
            ink(c::FOREGROUND, cx),
            cx,
        ))
        .when(extra > 0, |row| {
            row.child(
                div()
                    .font_features(appearance::tabular_nums())
                    .child(CellBadge::new(format!("+{extra}")).variant(CellBadgeVariant::Tinted)),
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
            .or_else(|| {
                node.metrics
                    .as_ref()
                    .filter(|m| !m.revision_stale)
                    .and_then(|m| m.delay_ms)
            })
    };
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

    delay_button(Button::new(("nodepool-delay", idx)), node, view, cx)
        .debug_selector(move || format!("nodepool-delay-{idx}"))
        .ghost()
        .xsmall()
        .w(px(DELAY_COL_WIDTH))
        .h(px(24.))
        .px_n(space::_4)
        .justify_end()
        .flex_shrink_0()
        .when_some(error_tip, |b, tip| b.tooltip(tip))
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_end()
                .gap_n(space::_4)
                .when(pending, |row| {
                    row.child(
                        div()
                            .debug_selector(move || format!("nodepool-delay-loading-{idx}"))
                            .size(px(12.))
                            .child(cell_ui::motion::spinner(
                                ("nodepool-delay-spin", idx),
                                12.,
                                ink(c::GLYPH, cx),
                            )),
                    )
                })
                .when(is_error && !pending, |row| {
                    row.child(CellIcon::TriangleAlert.el(12., ink(c::DESTRUCTIVE, cx)))
                })
                .when(!is_error && !pending, |row| {
                    row.child(
                        div()
                            .debug_selector(move || format!("nodepool-delay-value-{idx}"))
                            .type_style(style::LABEL.tabular())
                            .text_color(color)
                            .whitespace_nowrap()
                            .child(label),
                    )
                }),
        )
        .into_any_element()
}

fn delay_button(
    button: Button,
    node: &McpNodePoolEntry,
    view: &MainView,
    cx: &Context<MainView>,
) -> Button {
    let delay_ref = node_delay_ref(node);
    let pending = view.state.node_delay_pending.contains(&delay_ref);
    let offline = is_provider_readonly(node) && view.state.core_status == CoreStatus::Offline;
    let label = tr(
        view.lang(),
        if pending {
            "proxies.testing"
        } else {
            "proxies.test_delay"
        },
    );
    button
        .accessibility_label(label)
        .tooltip(if offline {
            tr(view.lang(), "profiles.nodepool.core_offline_notice")
        } else {
            label
        })
        .disabled(pending || offline)
        // When the value column is hidden, the gauge is the only feedback.
        .loading(pending && !view.node_pool_columns().delay)
        .when(!pending && !offline, |b| b.cursor_pointer())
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
}

fn render_actions_column(
    idx: usize,
    menu_node: Rc<McpNodePoolEntry>,
    view: &MainView,
    window: &mut Window,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let node_ref = menu_node.node_ref.clone();
    let probe_label = tr(lang, "profiles.nodepool.probe_row");
    let revision = view.state.nodes_revision;
    let entity = cx.entity().downgrade();
    let more_tip = tr(lang, "common.more");
    let more_node = menu_node.clone();
    let more_menu = crate::cell_bridge::cell_dropdown(
        ("nodepool-more-dd", idx),
        CellPlacement::new(CellSide::Below, CellAlign::End).gap(space::_6),
        window,
        cx,
        move |is_open, toggle| {
            div()
                .id(("nodepool-more-wrap", idx))
                .flex_none()
                .debug_selector(move || format!("nodepool-more-{idx}"))
                .tooltip(move |window, cx| Tooltip::new(more_tip).build(window, cx))
                .child(
                    CellButton::new(("nodepool-more", idx))
                        .variant(CellButtonVariant::Icon)
                        .icon(CellIcon::More)
                        .icon_size(I::SM)
                        .pressed(is_open)
                        .on_click(move |ev, window, cx| toggle(ev, window, cx)),
                )
                .into_any_element()
        },
        move |dismiss| node_actions_menu(idx, &more_node, revision, lang, entity.clone(), dismiss),
    );
    let node = menu_node.as_ref();
    let icon_button = |id: &'static str| {
        Button::new((id, idx))
            .debug_selector(move || format!("{id}-{idx}"))
            .ghost()
            .xsmall()
            .w(px(24.))
            .h(px(24.))
            .flex_shrink_0()
    };

    h_flex()
        .id(("nodepool-actions-cell", idx))
        .debug_selector(move || format!("nodepool-actions-cell-{idx}"))
        .w(px(ACTIONS_COL_WIDTH))
        .flex_shrink_0()
        .items_center()
        .justify_end()
        .gap_1p5()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(delay_button(
            icon_button("nodepool-test-row").child(CellIcon::Gauge.el(I::SM, ink(c::GLYPH, cx))),
            node,
            view,
            cx,
        ))
        .child(if is_provider_readonly(node) {
            icon_button("nodepool-probe-readonly")
                .child(CellIcon::Globe.el(I::SM, ink_alpha(c::GLYPH, 0.45, cx)))
                .accessibility_label(probe_label)
                .tooltip(tr(lang, "profiles.nodepool.provider_readonly_tip"))
                .disabled(true)
        } else {
            icon_button("nodepool-probe-row")
                .child(CellIcon::Globe.el(I::SM, ink(c::GLYPH, cx)))
                .accessibility_label(probe_label)
                .tooltip(probe_label)
                .disabled(view.state.node_probe_pending)
                .when(!view.state.node_probe_pending, |b| b.cursor_pointer())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.dispatch(
                        UiAction::ProbeNodeIp {
                            node_ids: Vec::new(),
                            node_refs: vec![node_ref.clone()],
                            timeout_secs: Some(PROBE_DEFAULT_TIMEOUT_SECS),
                        },
                        cx,
                    );
                }))
        })
        .child(more_menu)
        .into_any_element()
}

fn node_actions_menu(
    idx: usize,
    node: &McpNodePoolEntry,
    revision: u64,
    lang: Lang,
    entity: WeakEntity<MainView>,
    dismiss: Rc<dyn Fn(&mut Window, &mut App)>,
) -> CellMenu {
    let details = node.clone();
    let target = entity.clone();
    let detail_dismiss = dismiss.clone();
    let mut menu = CellMenu::new(("nodepool-more-menu", idx)).width(216.).item(
        CellMenuItem::new(
            ("node-act-detail", idx),
            tr(lang, "profiles.nodepool.detail.title"),
        )
        .icon(CellIcon::Info)
        .on_click(move |_, window, cx| {
            detail_dismiss(window, cx);
            let _ = target.update(cx, |view, cx| {
                open_node_detail_dialog(view, details.clone(), window, cx)
            });
        }),
    );
    if !is_provider_readonly(node) {
        let edit = node.clone();
        let target = entity.clone();
        let edit_dismiss = dismiss.clone();
        menu = menu.item(
            CellMenuItem::new(
                ("node-act-edit", idx),
                tr(lang, "profiles.nodepool.detail.show_secrets"),
            )
            .icon(CellIcon::Pen)
            .on_click(move |_, window, cx| {
                edit_dismiss(window, cx);
                let _ = target.update(cx, |view, cx| {
                    view.request_node_yaml(edit.clone(), window, cx)
                });
            }),
        );
    }
    for (copy_ix, (key, value)) in [
        ("profiles.nodepool.detail.copy_id", node.node_id.clone()),
        ("profiles.nodepool.copy_ref", Some(node.node_ref.clone())),
        (
            "profiles.nodepool.detail.copy_yaml",
            (!is_provider_readonly(node))
                .then(|| format_node_redacted_yaml(node))
                .flatten(),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        if let Some(value) = value {
            let copy_dismiss = dismiss.clone();
            menu = menu.item(
                CellMenuItem::new(
                    SharedString::from(format!("node-act-copy-{idx}-{copy_ix}")),
                    tr(lang, key),
                )
                .icon(CellIcon::Copy)
                .on_click(move |_, window, cx| {
                    copy_dismiss(window, cx);
                    cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                    window.push_notification(
                        Notification::success(tr(lang, "common.copied")),
                        cx,
                    );
                }),
            );
        }
    }
    let manual_id = node.node_id.clone().filter(|_| node.origin == "manual");
    let hide_id = manual_id.clone();
    let node_ref = node.node_ref.clone();
    let hidden = !node.hidden;
    let target = entity.clone();
    let hide_dismiss = dismiss.clone();
    menu = menu.item(
        CellMenuItem::new(
            ("node-act-hide", idx),
            tr(
                lang,
                if hidden {
                    "profiles.nodepool.hide"
                } else {
                    "profiles.nodepool.restore"
                },
            ),
        )
        .icon(if hidden {
            CellIcon::EyeOff
        } else {
            CellIcon::Eye
        })
        .on_click(move |_, window, cx| {
            hide_dismiss(window, cx);
            let _ = target.update(cx, |view, cx| {
                if hidden {
                    view.profiles_page.node_pool.selected_refs.remove(&node_ref);
                }
                view.dispatch(
                    UiAction::SetNodeHidden {
                        node_id: hide_id.clone(),
                        node_ref: hide_id.is_none().then(|| node_ref.clone()),
                        hidden,
                        expected_revision: Some(revision),
                        include_hidden: view.state.nodes_include_hidden,
                    },
                    cx,
                );
            });
        }),
    );
    if let Some(id) = manual_id {
        let referenced = !node.references.is_empty();
        menu = menu.item(
            CellMenuItem::new(
                ("node-act-del", idx),
                tr(
                    lang,
                    if referenced {
                        "profiles.nodepool.delete_referenced_tip"
                    } else {
                        "common.delete"
                    },
                ),
            )
            .icon(CellIcon::Trash)
            .destructive(!referenced)
            .disabled(referenced)
            .on_click(move |_, window, cx| {
                dismiss(window, cx);
                let _ = entity.update(cx, |view, cx| {
                    view.dispatch(
                        UiAction::DeleteManualNode {
                            node_id: id.clone(),
                            expected_revision: Some(revision),
                            include_hidden: view.state.nodes_include_hidden,
                        },
                        cx,
                    );
                });
            }),
        );
    }
    menu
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
    h_flex()
        .id(id.into())
        .debug_selector(move || debug_id)
        .size(px(16.))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .when(checked && !disabled, |box_el| {
            box_el
                .bg(ink(c::PRIMARY, cx))
                .border_color(ink(c::PRIMARY, cx))
                .child(CellIcon::Check.el(11., ink(c::PRIMARY_FOREGROUND, cx)))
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
