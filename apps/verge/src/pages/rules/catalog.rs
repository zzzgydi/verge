//! Rule set catalog rows, runtime status projection, and GPUI Kit detail/editor/delete dialogs.

use std::cell::Cell;
use std::rc::Rc;

use crate::appearance::metrics;
use crate::cell_bridge;
use crate::domain::{ProviderKind, ProviderSummary, RuleSet};
use crate::format;
use crate::i18n::{self, Lang, tr};
use crate::pages::{filters, selectable_text};
use crate::ui::{CoreStatus, UiAction, UiResponse, UiResponseEnvelope};
use crate::view::MainView;
use cell_ui::palette as c;
use cell_ui::theme::{ink, ink_alpha};
use cell_ui::tokens::{icon as I, radius, role::line, space, style};
use cell_ui::{
    Badge, BadgeVariant, Button as CellButton, ButtonVariant, Icon as CellIcon, Input as CellInput,
    Look, Rounding, ScrollBody, SurfaceExt as _, TwExt as _, motion, typeface,
};
use gpui_kit::component::{
    WindowExt as _,
    alert::Alert,
    form::{field, v_form},
    h_flex,
    input::{InputState, Textarea, TextareaState},
    notification::Notification,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use super::{provider_updated_label, target_badge};

pub(super) const RULESET_ROW_HEIGHT: f32 = 56.;
pub(super) const COL_SOURCE_WIDTH: f32 = 64.;
pub(super) const COL_STATUS_WIDTH: f32 = 88.;
pub(super) const COL_COUNT_WIDTH: f32 = 68.;
pub(super) const COL_UPDATED_WIDTH: f32 = 124.;
pub(super) const COL_ACTIONS_WIDTH: f32 = 156.;

const BEHAVIOR_CHOICES: [&str; 3] = ["domain", "ipcidr", "classical"];
const REMOTE_FORMAT_CHOICES: [&str; 3] = ["yaml", "text", "mrs"];
const INLINE_FORMAT_CHOICES: [&str; 2] = ["yaml", "text"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RuleSetSource {
    Http,
    File,
    Inline,
}

impl RuleSetSource {
    const ALL: [Self; 3] = [Self::Http, Self::File, Self::Inline];

    pub(super) fn from_str_lossy(value: &str) -> Self {
        if value.eq_ignore_ascii_case("file") {
            Self::File
        } else if value.eq_ignore_ascii_case("inline") {
            Self::Inline
        } else {
            Self::Http
        }
    }

    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::File => "file",
            Self::Inline => "inline",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Http => "HTTP",
            Self::File => "File",
            Self::Inline => "Inline",
        }
    }

    fn debug_id(self) -> &'static str {
        match self {
            Self::Http => "ruleset-source-http",
            Self::File => "ruleset-source-file",
            Self::Inline => "ruleset-source-inline",
        }
    }
}

#[derive(Default)]
pub(super) struct DialogSubmission {
    pub(super) pending: bool,
    pub(super) error: Option<String>,
}

#[derive(Clone, Debug)]
pub(super) struct RuleSetDraftInput {
    pub(super) is_edit: bool,
    pub(super) id: String,
    pub(super) name: String,
    pub(super) category: String,
    pub(super) source: RuleSetSource,
    pub(super) behavior: String,
    pub(super) format: String,
    pub(super) url: String,
    pub(super) path: String,
    pub(super) payload: String,
    pub(super) interval: String,
}

pub(super) fn display_name(rule_set: &RuleSet) -> &str {
    let trimmed = rule_set.name.trim();
    if trimmed.is_empty() {
        &rule_set.id
    } else {
        trimmed
    }
}

/// Only reports a rule set as loaded in runtime when Mihomo is actively running and exposes a
/// matching `ProviderKind::Rule` provider with `provider.name == rule_set.id`.
pub(super) fn resolve_runtime_provider<'a>(
    core_status: CoreStatus,
    providers: &'a [ProviderSummary],
    rule_set_id: &str,
) -> Option<&'a ProviderSummary> {
    if core_status != CoreStatus::Running {
        return None;
    }
    providers
        .iter()
        .find(|provider| provider.kind == ProviderKind::Rule && provider.name == rule_set_id)
}

pub(super) fn matches_rule_set_query(
    rule_set: &RuleSet,
    references: &[String],
    query: &str,
) -> bool {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return true;
    }
    trimmed.split_whitespace().all(|term| {
        let lower = term.to_lowercase();
        filters::contains_ignore_case(&rule_set.id, &lower)
            || filters::contains_ignore_case(&rule_set.name, &lower)
            || filters::contains_ignore_case(&rule_set.category, &lower)
            || filters::contains_ignore_case(&rule_set.source, &lower)
            || filters::contains_ignore_case(&rule_set.behavior, &lower)
            || filters::contains_ignore_case(&rule_set.format, &lower)
            || rule_set
                .url
                .as_deref()
                .is_some_and(|url| filters::contains_ignore_case(url, &lower))
            || rule_set
                .path
                .as_deref()
                .is_some_and(|path| filters::contains_ignore_case(path, &lower))
            || references
                .iter()
                .any(|profile| filters::contains_ignore_case(profile, &lower))
    })
}

pub(super) fn build_rule_set(
    input: &RuleSetDraftInput,
    existing_ids: &[&str],
) -> Result<RuleSet, &'static str> {
    let id = input.id.trim().to_owned();
    if id.is_empty() {
        return Err("rules.ruleset.error.empty_id");
    }
    if id.contains("..")
        || !id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
    {
        return Err("rules.ruleset.error.invalid_id");
    }
    if !input.is_edit && existing_ids.iter().any(|existing| *existing == id) {
        return Err("rules.ruleset.error.duplicate_id");
    }

    let name = input.name.trim().to_owned();
    if name.is_empty() {
        return Err("rules.ruleset.error.empty_name");
    }

    let category = {
        let trimmed = input.category.trim();
        if trimmed.is_empty() {
            "custom".to_owned()
        } else {
            trimmed.to_owned()
        }
    };

    let behavior = {
        let trimmed = input.behavior.trim();
        if trimmed.is_empty() {
            "classical".to_owned()
        } else {
            trimmed.to_owned()
        }
    };

    let mut format = {
        let trimmed = input.format.trim();
        if trimmed.is_empty() {
            "yaml".to_owned()
        } else {
            trimmed.to_owned()
        }
    };

    let parse_interval = |raw: &str| -> Result<Option<u64>, &'static str> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let secs = trimmed
            .parse::<u64>()
            .map_err(|_| "rules.ruleset.error.invalid_interval")?;
        if secs == 0 {
            return Err("rules.ruleset.error.invalid_interval");
        }
        Ok(Some(secs))
    };

    let (url, path, payload, interval) = match input.source {
        RuleSetSource::Http => {
            let trimmed = input.url.trim();
            let valid_http = trimmed
                .strip_prefix("https://")
                .or_else(|| trimmed.strip_prefix("http://"))
                .is_some_and(|rest| !rest.is_empty() && !rest.chars().any(char::is_whitespace));
            if !valid_http {
                return Err("rules.ruleset.error.invalid_url");
            }
            (
                Some(trimmed.to_owned()),
                None,
                Vec::new(),
                parse_interval(&input.interval)?,
            )
        }
        RuleSetSource::File => {
            let trimmed = input.path.trim();
            if trimmed.is_empty() {
                return Err("rules.ruleset.error.empty_path");
            }
            (
                None,
                Some(trimmed.to_owned()),
                Vec::new(),
                parse_interval(&input.interval)?,
            )
        }
        RuleSetSource::Inline => {
            if format.eq_ignore_ascii_case("mrs") {
                format = "yaml".to_owned();
            }
            let lines: Vec<String> = input
                .payload
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect();
            if lines.is_empty() {
                return Err("rules.ruleset.error.empty_payload");
            }
            (None, None, lines, None)
        }
    };

    Ok(RuleSet {
        id,
        name,
        category,
        source: input.source.as_str().to_owned(),
        behavior,
        format,
        url,
        path,
        payload,
        interval,
        builtin: false,
    })
}

pub(super) struct RuleSetRowContext<'a> {
    pub(super) index: usize,
    pub(super) rule_set: &'a RuleSet,
    pub(super) runtime: Option<&'a ProviderSummary>,
    pub(super) references: &'a [String],
    pub(super) core_status: CoreStatus,
    pub(super) updating: bool,
    pub(super) disconnected: bool,
    pub(super) lang: Lang,
}

pub(super) fn render_rule_set_row(
    row: RuleSetRowContext<'_>,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = row.lang;
    let ix = row.index;
    let rs = row.rule_set;
    let title = display_name(rs).to_owned();
    let title_tip = if title != rs.id {
        format!("{title} ({})", rs.id)
    } else {
        title.clone()
    };
    let source = RuleSetSource::from_str_lossy(&rs.source);
    let source_loc = match source {
        RuleSetSource::Http => rs.url.as_deref().map(str::trim).filter(|s| !s.is_empty()),
        RuleSetSource::File => rs.path.as_deref().map(str::trim).filter(|s| !s.is_empty()),
        RuleSetSource::Inline => None,
    }
    .map(str::to_owned);
    let source_tip = match source {
        RuleSetSource::Http => rs.url.clone().unwrap_or_else(|| "HTTP".into()),
        RuleSetSource::File => rs.path.clone().unwrap_or_else(|| "File".into()),
        RuleSetSource::Inline => i18n::fmt(
            lang,
            "rules.ruleset.detail.payload",
            &[("count", &rs.payload.len().to_string())],
        ),
    };

    let runtime_loaded = row.runtime.is_some();
    let (status_label, status_tone, status_tip) = if runtime_loaded {
        (
            tr(lang, "rules.ruleset.status.loaded"),
            c::SUCCESS,
            tr(lang, "rules.ruleset.status.loaded"),
        )
    } else if row.core_status != CoreStatus::Running {
        (
            tr(lang, "rules.ruleset.status.unloaded"),
            c::MUTED_FOREGROUND,
            tr(lang, "rules.ruleset.core_offline_hint"),
        )
    } else {
        (
            tr(lang, "rules.ruleset.status.unloaded"),
            c::MUTED_FOREGROUND,
            tr(lang, "rules.ruleset.status.unloaded_profile_hint"),
        )
    };

    let (count_text, count_muted, count_tip) = if let Some(provider) = row.runtime {
        (provider.item_count.to_string(), false, None)
    } else if source == RuleSetSource::Inline {
        let n = rs.payload.len();
        (
            n.to_string(),
            true,
            Some(i18n::fmt(
                lang,
                "rules.ruleset.inline_count_hint",
                &[("count", &n.to_string())],
            )),
        )
    } else {
        ("—".into(), true, None)
    };

    let updated_text = row.runtime.map_or_else(
        || "—".into(),
        |provider| provider_updated_label(lang, provider),
    );

    let updatable_in_runtime = row.runtime.is_some_and(ProviderSummary::is_updatable);
    let update_disabled = !updatable_in_runtime || row.updating || row.disconnected;
    let update_tip = if !runtime_loaded {
        status_tip
    } else if source == RuleSetSource::Inline || !updatable_in_runtime {
        tr(lang, "rules.ruleset.inline_no_update")
    } else {
        tr(lang, "rules.update")
    };

    let mut meta_parts = vec![rs.id.clone()];
    if !rs.behavior.trim().is_empty() {
        meta_parts.push(rs.behavior.clone());
    }
    if !rs.format.trim().is_empty() {
        meta_parts.push(rs.format.clone());
    }
    let meta_summary = meta_parts.join(" · ");

    let ref_count = row.references.len();
    let refs_tip = (!row.references.is_empty()).then(|| row.references.join(", "));
    let refs_label = (ref_count > 0).then(|| {
        i18n::fmt(
            lang,
            "rules.ruleset.refs_short",
            &[("count", &ref_count.to_string())],
        )
    });

    let detail_id = rs.id.clone();
    let detail_btn_id = rs.id.clone();
    let update_id = rs.id.clone();
    let edit_id = rs.id.clone();
    let delete_id = rs.id.clone();
    let is_builtin = rs.builtin;
    let category = rs.category.trim().to_owned();
    let detail_entity = cx.entity().downgrade();
    let update_entity = cx.entity().downgrade();
    let edit_entity = cx.entity().downgrade();
    let delete_entity = cx.entity().downgrade();
    let show_update_spin = updatable_in_runtime && row.updating;
    let detail_tip = tr(lang, "rules.ruleset.view_detail");
    let edit_tip = tr(lang, "rules.ruleset.edit");
    let delete_tip = tr(lang, "rules.ruleset.delete");
    let trash_color = if row.disconnected {
        ink(c::GLYPH, cx)
    } else {
        ink(c::DESTRUCTIVE, cx)
    };

    h_flex()
        .debug_selector(move || format!("ruleset-row-{ix}"))
        .relative()
        .h_n(RULESET_ROW_HEIGHT)
        .w_full()
        .px_n(metrics::PAGE_INSET)
        .gap_n(space::_8)
        .items_center()
        .overflow_hidden()
        .type_style(style::CHAT)
        .hover(|el| el.bg(ink_alpha(c::ACCENT, 0.72, cx)))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_n(space::_2)
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap_n(space::_6)
                        .child(
                            div()
                                .id(("ruleset-name", ix))
                                .tooltip(move |window, cx| {
                                    Tooltip::new(title_tip.clone()).build(window, cx)
                                })
                                .min_w_0()
                                .flex_shrink(1.)
                                .cursor_pointer()
                                .hover(|el| el.opacity(0.75))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    open_rule_set_detail_by_id(this, &detail_id, window, cx);
                                }))
                                .child(cell_bridge::fade_text(
                                    title,
                                    style::BASE,
                                    false,
                                    ink(c::FOREGROUND, cx),
                                    cx,
                                )),
                        )
                        .child(
                            Badge::new(tr(
                                lang,
                                if is_builtin {
                                    "rules.ruleset.badge.builtin"
                                } else {
                                    "rules.ruleset.badge.custom"
                                },
                            ))
                            .variant(if is_builtin {
                                BadgeVariant::Secondary
                            } else {
                                BadgeVariant::Tinted
                            }),
                        )
                        .when(!category.is_empty(), |el| {
                            el.child(Badge::new(category).variant(BadgeVariant::Secondary))
                        }),
                )
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap_n(space::_6)
                        .type_style(style::CAPTION)
                        .muted_fg(cx)
                        .child(
                            cell_bridge::fade_text(
                                meta_summary,
                                style::CAPTION,
                                true,
                                ink(c::MUTED_FOREGROUND, cx),
                                cx,
                            )
                            .flex_shrink(1.),
                        )
                        .when_some(source_loc, |el, loc| {
                            let tip = loc.clone();
                            el.child(div().flex_shrink_0().child("·")).child(
                                div()
                                    .id(("ruleset-loc", ix))
                                    .flex_1()
                                    .min_w_0()
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(tip.clone()).build(window, cx)
                                    })
                                    .child(
                                        cell_bridge::fade_text_tail(
                                            loc,
                                            style::CAPTION,
                                            true,
                                            ink(c::MUTED_FOREGROUND, cx),
                                            cx,
                                        )
                                        .w_full(),
                                    ),
                            )
                        })
                        .when_some(refs_label, |el, label| {
                            let tip = refs_tip.unwrap_or_default();
                            el.child(
                                div()
                                    .id(("ruleset-refs", ix))
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .type_style(style::CAPTION.tabular())
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(tip.clone()).build(window, cx)
                                    })
                                    .child(format!("· {label}")),
                            )
                        }),
                ),
        )
        .child(
            div()
                .id(("ruleset-source", ix))
                .w_n(COL_SOURCE_WIDTH)
                .flex_shrink_0()
                .overflow_hidden()
                .tooltip(move |window, cx| Tooltip::new(source_tip.clone()).build(window, cx))
                .child(cell_bridge::fade_text(
                    source.label(),
                    style::CAPTION,
                    true,
                    ink(c::MUTED_FOREGROUND, cx),
                    cx,
                )),
        )
        .child(
            div()
                .id(("ruleset-status", ix))
                .debug_selector(move || format!("ruleset-status-{ix}"))
                .w_n(COL_STATUS_WIDTH)
                .flex_shrink_0()
                .flex()
                .items_center()
                .tooltip(move |window, cx| Tooltip::new(status_tip).build(window, cx))
                .child(target_badge(status_label, status_tone, cx)),
        )
        .child(
            div()
                .id(("ruleset-count", ix))
                .w_n(COL_COUNT_WIDTH)
                .flex_shrink_0()
                .text_right()
                .type_style(style::CAPTION.tabular())
                .when(count_muted, |el| el.muted_fg(cx))
                .when_some(count_tip, |el, tip| {
                    el.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                })
                .child(count_text),
        )
        .child(
            div()
                .w_n(COL_UPDATED_WIDTH)
                .flex_shrink_0()
                .child(cell_bridge::fade_text(
                    updated_text,
                    style::CAPTION.tabular(),
                    false,
                    ink(c::MUTED_FOREGROUND, cx),
                    cx,
                )),
        )
        .child(
            h_flex()
                .w_n(COL_ACTIONS_WIDTH)
                .flex_shrink_0()
                .items_center()
                .justify_end()
                .gap_n(space::_4)
                .child(
                    div()
                        .id(("ruleset-detail-wrap", ix))
                        .debug_selector(move || format!("ruleset-detail-{ix}"))
                        .flex_none()
                        .tooltip(move |window, cx| Tooltip::new(detail_tip).build(window, cx))
                        .child(
                            CellButton::new(("ruleset-detail", ix))
                                .variant(ButtonVariant::Icon)
                                .icon(CellIcon::Eye)
                                .icon_size(I::MD)
                                .on_click(move |_, window, cx| {
                                    let _ = detail_entity.update(cx, |this, cx| {
                                        open_rule_set_detail_by_id(
                                            this,
                                            &detail_btn_id,
                                            window,
                                            cx,
                                        );
                                    });
                                }),
                        ),
                )
                .child({
                    let btn = CellButton::new(("ruleset-update", ix))
                        .variant(ButtonVariant::Icon)
                        .disabled(update_disabled)
                        .on_click(move |_, _, cx| {
                            let _ = update_entity.update(cx, |this, cx| {
                                this.dispatch(
                                    UiAction::UpdateProvider {
                                        kind: ProviderKind::Rule,
                                        name: update_id.clone(),
                                    },
                                    cx,
                                );
                            });
                        });
                    let btn = if show_update_spin {
                        btn.icon_slot(motion::spinner(
                            ("ruleset-update-spin", ix),
                            I::MD,
                            ink(c::GLYPH, cx),
                        ))
                    } else {
                        btn.icon(CellIcon::RotateCw).icon_size(I::MD)
                    };
                    div()
                        .id(("ruleset-update-wrap", ix))
                        .debug_selector(move || format!("ruleset-update-{ix}"))
                        .flex_none()
                        .tooltip(move |window, cx| Tooltip::new(update_tip).build(window, cx))
                        .child(btn)
                })
                .when(!is_builtin, |actions| {
                    actions
                        .child(
                            div()
                                .id(("ruleset-edit-wrap", ix))
                                .debug_selector(move || format!("ruleset-edit-{ix}"))
                                .flex_none()
                                .tooltip(move |window, cx| Tooltip::new(edit_tip).build(window, cx))
                                .child(
                                    CellButton::new(("ruleset-edit", ix))
                                        .variant(ButtonVariant::Icon)
                                        .icon(CellIcon::Sliders)
                                        .icon_size(I::MD)
                                        .disabled(row.disconnected)
                                        .on_click(move |_, window, cx| {
                                            let _ = edit_entity.update(cx, |this, cx| {
                                                open_rule_set_editor_by_id(
                                                    this, &edit_id, window, cx,
                                                );
                                            });
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .id(("ruleset-delete-wrap", ix))
                                .debug_selector(move || format!("ruleset-delete-{ix}"))
                                .flex_none()
                                .tooltip(move |window, cx| {
                                    Tooltip::new(delete_tip).build(window, cx)
                                })
                                .child(
                                    CellButton::new(("ruleset-delete", ix))
                                        .variant(ButtonVariant::Icon)
                                        .icon_slot(CellIcon::Trash.el(I::MD, trash_color))
                                        .disabled(row.disconnected)
                                        .on_click(move |_, window, cx| {
                                            let _ = delete_entity.update(cx, |this, cx| {
                                                open_delete_rule_set_by_id(
                                                    this, &delete_id, window, cx,
                                                );
                                            });
                                        }),
                                ),
                        )
                }),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .child(cell_bridge::cell_list_divider(cx)),
        )
        .into_any_element()
}

pub(super) fn open_rule_set_detail_by_id(
    view: &mut MainView,
    id: &str,
    window: &mut Window,
    cx: &mut Context<MainView>,
) {
    let Some(rule_set) = view.state.rule_sets.iter().find(|rs| rs.id == id).cloned() else {
        return;
    };
    let runtime =
        resolve_runtime_provider(view.state.core_status, &view.state.providers, id).cloned();
    let references = view
        .state
        .rule_set_references
        .get(id)
        .cloned()
        .unwrap_or_default();
    open_rule_set_detail_dialog(view, rule_set, runtime, references, window, cx);
}

pub(super) fn open_rule_set_editor_by_id(
    view: &mut MainView,
    id: &str,
    window: &mut Window,
    cx: &mut Context<MainView>,
) {
    let Some(rule_set) = view.state.rule_sets.iter().find(|rs| rs.id == id).cloned() else {
        return;
    };
    if rule_set.builtin {
        return;
    }
    open_rule_set_editor_dialog(view, Some(rule_set), window, cx);
}

pub(super) fn open_delete_rule_set_by_id(
    view: &mut MainView,
    id: &str,
    window: &mut Window,
    cx: &mut Context<MainView>,
) {
    let Some(rule_set) = view.state.rule_sets.iter().find(|rs| rs.id == id).cloned() else {
        return;
    };
    if rule_set.builtin {
        return;
    }
    let references = view
        .state
        .rule_set_references
        .get(id)
        .cloned()
        .unwrap_or_default();
    open_delete_rule_set_dialog(view, rule_set, references, window, cx);
}

fn detail_kv_row(label: &'static str, value: AnyElement, cx: &App) -> AnyElement {
    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_n(space::_12)
        .px_n(space::_20)
        .py_n(space::_8)
        .child(
            div()
                .flex_shrink_0()
                .type_style(style::CAPTION)
                .muted_fg(cx)
                .child(label),
        )
        .child(div().min_w_0().flex_1().flex().justify_end().child(value))
        .into_any_element()
}

fn open_rule_set_detail_dialog(
    view: &MainView,
    rule_set: RuleSet,
    runtime: Option<ProviderSummary>,
    references: Vec<String>,
    window: &mut Window,
    cx: &mut Context<MainView>,
) {
    let lang = view.lang();
    let core_status = view.state.core_status;
    let disconnected = view.state.connection_notice.is_some();
    let view_entity = cx.entity();
    let title = format!(
        "{} · {}",
        tr(lang, "rules.ruleset.detail.title"),
        display_name(&rule_set)
    );

    window.open_dialog(cx, move |dialog, window, cx| {
        let dialog_bg = ink(c::BACKGROUND, cx);
        let card_bg = ink(c::CARD, cx);

        let source = RuleSetSource::from_str_lossy(&rule_set.source);
        let runtime_loaded = runtime.is_some();
        let (status_label, status_tone) = if runtime_loaded {
            (tr(lang, "rules.ruleset.status.loaded"), c::SUCCESS)
        } else {
            (
                tr(lang, "rules.ruleset.status.unloaded"),
                c::MUTED_FOREGROUND,
            )
        };
        let count_display = if let Some(provider) = &runtime {
            provider.item_count.to_string()
        } else if source == RuleSetSource::Inline {
            i18n::fmt(
                lang,
                "rules.ruleset.inline_count_hint",
                &[("count", &rule_set.payload.len().to_string())],
            )
        } else {
            "—".into()
        };
        let updated_display = runtime.as_ref().map_or_else(
            || "—".into(),
            |provider| provider_updated_label(lang, provider),
        );
        let interval_display = rule_set
            .interval
            .filter(|&secs| secs > 0 && source != RuleSetSource::Inline)
            .map_or_else(|| "—".into(), |secs| format::interval(lang, secs));

        let id_copy = rule_set.id.clone();
        let copy_tip = tr(lang, "common.copy");
        let id_value = h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .justify_end()
            .gap_n(space::_4)
            .child(
                div().min_w_0().flex_shrink(1.).child(
                    cell_bridge::fade_text_tail(
                        rule_set.id.clone(),
                        style::CAPTION.tabular(),
                        true,
                        ink(c::FOREGROUND, cx),
                        cx,
                    ),
                ),
            )
            .child(
                div()
                    .id("ruleset-detail-copy-id-wrap")
                    .flex_none()
                    .tooltip(move |window, cx| Tooltip::new(copy_tip).build(window, cx))
                    .child(
                        CellButton::new("ruleset-detail-copy-id")
                            .variant(ButtonVariant::Icon)
                            .icon(CellIcon::Copy)
                            .icon_size(I::SM)
                            .on_click(move |_, window, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(id_copy.clone()));
                                window.push_notification(
                                    Notification::success(tr(lang, "common.copied")),
                                    cx,
                                );
                            }),
                    ),
            )
            .into_any_element();

        let mono_text = |value: String| {
            cell_bridge::fade_text_tail(value, style::CAPTION, true, ink(c::FOREGROUND, cx), cx)
                .into_any_element()
        };
        let plain_text = |value: String| {
            cell_bridge::fade_text(
                value,
                style::CAPTION.tabular(),
                false,
                ink(c::FOREGROUND, cx),
                cx,
            )
            .into_any_element()
        };

        let meta_group = cell_bridge::cell_list_group(
            Some(tr(lang, "rules.ruleset.detail.section_meta").into()),
            None,
            vec![
                detail_kv_row(tr(lang, "rules.ruleset.detail.id"), id_value, cx),
                detail_kv_row(
                    tr(lang, "rules.ruleset.detail.category"),
                    plain_text(if rule_set.category.trim().is_empty() {
                        "—".into()
                    } else {
                        rule_set.category.clone()
                    }),
                    cx,
                ),
                detail_kv_row(
                    tr(lang, "rules.ruleset.detail.behavior"),
                    mono_text(if rule_set.behavior.trim().is_empty() {
                        "—".into()
                    } else {
                        rule_set.behavior.clone()
                    }),
                    cx,
                ),
                detail_kv_row(
                    tr(lang, "rules.ruleset.detail.format"),
                    mono_text(if rule_set.format.trim().is_empty() {
                        "—".into()
                    } else {
                        rule_set.format.clone()
                    }),
                    cx,
                ),
                detail_kv_row(
                    tr(lang, "rules.ruleset.detail.interval"),
                    plain_text(interval_display),
                    cx,
                ),
                detail_kv_row(
                    tr(lang, "rules.ruleset.column.count"),
                    plain_text(count_display),
                    cx,
                ),
                detail_kv_row(
                    tr(lang, "rules.ruleset.column.updated"),
                    plain_text(updated_display),
                    cx,
                ),
            ],
            cx,
        );

        let source_section = match source {
            RuleSetSource::Http => {
                let url = rule_set.url.clone().unwrap_or_default();
                let copy_url = url.clone();
                let display = if url.is_empty() { "—".into() } else { url };
                let action = (!copy_url.is_empty()).then(|| {
                    CellButton::new("ruleset-detail-copy-source")
                        .variant(ButtonVariant::Ghost)
                        .leading(CellIcon::Copy)
                        .icon_size(I::SM)
                        .label(tr(lang, "common.copy"))
                        .on_click(move |_, window, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_url.clone()));
                            window.push_notification(
                                Notification::success(tr(lang, "common.copied")),
                                cx,
                            );
                        })
                        .into_any_element()
                });
                cell_bridge::cell_list_group(
                    Some(tr(lang, "rules.ruleset.detail.url").into()),
                    action,
                    vec![
                        div()
                            .w_full()
                            .px_n(space::_20)
                            .py_n(space::_12)
                            .type_style(style::CAPTION)
                            .mono()
                            .child(selectable_text(
                                format!("ruleset-detail-url-{}", rule_set.id),
                                display,
                            ))
                            .into_any_element(),
                    ],
                    cx,
                )
                .into_any_element()
            }
            RuleSetSource::File => {
                let path = rule_set.path.clone().unwrap_or_default();
                let copy_path = path.clone();
                let display = if path.is_empty() { "—".into() } else { path };
                let action = (!copy_path.is_empty()).then(|| {
                    CellButton::new("ruleset-detail-copy-source")
                        .variant(ButtonVariant::Ghost)
                        .leading(CellIcon::Copy)
                        .icon_size(I::SM)
                        .label(tr(lang, "common.copy"))
                        .on_click(move |_, window, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_path.clone()));
                            window.push_notification(
                                Notification::success(tr(lang, "common.copied")),
                                cx,
                            );
                        })
                        .into_any_element()
                });
                cell_bridge::cell_list_group(
                    Some(tr(lang, "rules.ruleset.detail.path").into()),
                    action,
                    vec![
                        div()
                            .w_full()
                            .px_n(space::_20)
                            .py_n(space::_12)
                            .type_style(style::CAPTION)
                            .mono()
                            .child(selectable_text(
                                format!("ruleset-detail-path-{}", rule_set.id),
                                display,
                            ))
                            .into_any_element(),
                    ],
                    cx,
                )
                .into_any_element()
            }
            RuleSetSource::Inline => {
                let payload_text = rule_set.payload.join("\n");
                let copy_payload = payload_text.clone();
                let heading = i18n::fmt(
                    lang,
                    "rules.ruleset.detail.payload",
                    &[("count", &rule_set.payload.len().to_string())],
                );
                let action = (!copy_payload.is_empty()).then(|| {
                    CellButton::new("ruleset-detail-copy-source")
                        .variant(ButtonVariant::Ghost)
                        .leading(CellIcon::Copy)
                        .icon_size(I::SM)
                        .label(tr(lang, "common.copy"))
                        .on_click(move |_, window, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_payload.clone()));
                            window.push_notification(
                                Notification::success(tr(lang, "common.copied")),
                                cx,
                            );
                        })
                        .into_any_element()
                });
                cell_bridge::cell_list_group(
                    Some(heading.into()),
                    action,
                    vec![
                        div()
                            .w_full()
                            .max_h_n(180.)
                            .child(
                                ScrollBody::new(SharedString::from(format!(
                                    "ruleset-detail-payload-scroll-{}",
                                    rule_set.id
                                )))
                                .rims(card_bg)
                                .bar()
                                .max_h_n(180.)
                                .w_full()
                                .child(
                                    div()
                                        .w_full()
                                        .px_n(space::_20)
                                        .py_n(space::_12)
                                        .type_style(style::CAPTION)
                                        .mono()
                                        .child(selectable_text(
                                            format!("ruleset-detail-payload-{}", rule_set.id),
                                            if payload_text.is_empty() {
                                                "—".into()
                                            } else {
                                                payload_text
                                            },
                                        )),
                                ),
                            )
                            .into_any_element(),
                    ],
                    cx,
                )
                .into_any_element()
            }
        };

        let refs_content = if references.is_empty() {
            div()
                .w_full()
                .px_n(space::_20)
                .py_n(space::_12)
                .type_style(style::CAPTION)
                .muted_fg(cx)
                .child(tr(lang, "rules.ruleset.refs_none"))
                .into_any_element()
        } else {
            h_flex()
                .w_full()
                .px_n(space::_20)
                .py_n(space::_12)
                .flex_wrap()
                .gap_n(space::_6)
                .children(
                    references
                        .iter()
                        .map(|name| Badge::new(name.clone()).variant(BadgeVariant::Secondary)),
                )
                .into_any_element()
        };
        let refs_group = cell_bridge::cell_list_group(
            Some(tr(lang, "rules.ruleset.detail.section_references").into()),
            None,
            vec![refs_content],
            cx,
        );

        let can_update =
            runtime.as_ref().is_some_and(ProviderSummary::is_updatable) && !disconnected;
        let update_name = rule_set.id.clone();
        let update_view = view_entity.clone();
        let edit_rs = rule_set.clone();
        let edit_view = view_entity.clone();
        let delete_rs = rule_set.clone();
        let delete_refs = references.clone();
        let delete_view = view_entity.clone();

        dialog
            .title(title.clone())
            .width(rems(36.).to_pixels(window.rem_size()))
            .child(
                div()
                    .debug_selector(|| "ruleset-detail-dialog".into())
                    .w_full()
                    .max_h_n(460.)
                    .child(
                        ScrollBody::new(SharedString::from(format!(
                            "ruleset-detail-scroll-{}",
                            rule_set.id
                        )))
                        .rims(dialog_bg)
                        .bar()
                        .w_full()
                        .max_h_n(460.)
                        .child(
                            v_flex()
                                .w_full()
                                .gap_n(space::_16)
                                .pb_n(space::_8)
                                .child(
                                    h_flex()
                                        .w_full()
                                        .items_center()
                                        .gap_n(space::_6)
                                        .flex_wrap()
                                        .child(
                                            Badge::new(tr(
                                                lang,
                                                if rule_set.builtin {
                                                    "rules.ruleset.badge.builtin"
                                                } else {
                                                    "rules.ruleset.badge.custom"
                                                },
                                            ))
                                            .variant(if rule_set.builtin {
                                                BadgeVariant::Secondary
                                            } else {
                                                BadgeVariant::Tinted
                                            }),
                                        )
                                        .child(
                                            Badge::new(source.label()).variant(BadgeVariant::Info),
                                        )
                                        .child(target_badge(status_label, status_tone, cx)),
                                )
                                .when(
                                    !runtime_loaded && core_status != CoreStatus::Running,
                                    |col| {
                                        col.child(
                                            div()
                                                .type_style(style::CAPTION)
                                                .muted_fg(cx)
                                                .child(tr(lang, "rules.ruleset.core_offline_hint")),
                                        )
                                    },
                                )
                                .when(rule_set.builtin, |col| {
                                    col.child(
                                        div()
                                            .type_style(style::CAPTION)
                                            .muted_fg(cx)
                                            .child(tr(lang, "rules.ruleset.detail.builtin_readonly")),
                                    )
                                })
                                .child(meta_group)
                                .child(source_section)
                                .child(refs_group),
                        ),
                    ),
            )
            .on_ok(|_, _, _| false)
            .footer(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_n(space::_8)
                    .child(
                        h_flex()
                            .items_center()
                            .gap_n(space::_8)
                            .when(can_update, |left| {
                                left.child(
                                    div()
                                        .debug_selector(|| "ruleset-detail-update".into())
                                        .flex_none()
                                        .child(
                                            CellButton::new("ruleset-detail-update")
                                                .variant(ButtonVariant::Secondary)
                                                .leading(CellIcon::RotateCw)
                                                .icon_size(I::SM)
                                                .label(tr(lang, "rules.update"))
                                                .on_click(move |_, _, cx| {
                                                    update_view.update(cx, |this, cx| {
                                                        this.dispatch(
                                                            UiAction::UpdateProvider {
                                                                kind: ProviderKind::Rule,
                                                                name: update_name.clone(),
                                                            },
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        ),
                                )
                            })
                            .when(!rule_set.builtin, |left| {
                                left.child(
                                    div()
                                        .debug_selector(|| "ruleset-detail-edit".into())
                                        .flex_none()
                                        .child(
                                            CellButton::new("ruleset-detail-edit")
                                                .variant(ButtonVariant::Secondary)
                                                .disabled(disconnected)
                                                .label(tr(lang, "rules.ruleset.edit"))
                                                .on_click(move |_, window, cx| {
                                                    window.close_dialog(cx);
                                                    let rs = edit_rs.clone();
                                                    edit_view.update(cx, |this, cx| {
                                                        open_rule_set_editor_dialog(
                                                            this,
                                                            Some(rs),
                                                            window,
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        ),
                                )
                                .child(
                                    div()
                                        .debug_selector(|| "ruleset-detail-delete".into())
                                        .flex_none()
                                        .child(
                                            CellButton::new("ruleset-detail-delete")
                                                .variant(ButtonVariant::Danger)
                                                .disabled(disconnected)
                                                .label(tr(lang, "rules.ruleset.delete"))
                                                .on_click(move |_, window, cx| {
                                                    window.close_dialog(cx);
                                                    let rs = delete_rs.clone();
                                                    let refs = delete_refs.clone();
                                                    delete_view.update(cx, |this, cx| {
                                                        open_delete_rule_set_dialog(
                                                            this, rs, refs, window, cx,
                                                        );
                                                    });
                                                }),
                                        ),
                                )
                            }),
                    )
                    .child(
                        div()
                            .debug_selector(|| "ruleset-detail-close".into())
                            .flex_none()
                            .child(
                                CellButton::new("ruleset-detail-close")
                                    .variant(ButtonVariant::Secondary)
                                    .label(tr(lang, "common.close"))
                                    .on_click(|_, window, cx| {
                                        window.close_dialog(cx);
                                    }),
                            ),
                    ),
            )
    });
}

struct RuleSetEditorState {
    is_edit: bool,
    fixed_id: String,
    id: Entity<InputState>,
    name: Entity<InputState>,
    category: Entity<InputState>,
    source: RuleSetSource,
    behavior: String,
    format: String,
    url: Entity<InputState>,
    path: Entity<InputState>,
    payload: Entity<TextareaState>,
    interval: Entity<InputState>,
    submission: Entity<DialogSubmission>,
}

pub(super) fn open_rule_set_editor_dialog(
    view: &mut MainView,
    existing: Option<RuleSet>,
    window: &mut Window,
    cx: &mut Context<MainView>,
) {
    if existing.as_ref().is_some_and(|rs| rs.builtin) {
        return;
    }
    let lang = view.lang();
    let is_edit = existing.is_some();
    let initial = existing.unwrap_or_else(|| RuleSet {
        id: String::new(),
        name: String::new(),
        category: "custom".into(),
        source: "http".into(),
        behavior: "classical".into(),
        format: "yaml".into(),
        url: None,
        path: None,
        payload: Vec::new(),
        interval: Some(86_400),
        builtin: false,
    });
    let initial_source = RuleSetSource::from_str_lossy(&initial.source);
    let initial_behavior = if initial.behavior.trim().is_empty() {
        "classical".into()
    } else {
        initial.behavior.clone()
    };
    let initial_format = if initial.format.trim().is_empty() {
        "yaml".into()
    } else {
        initial.format.clone()
    };
    let initial_interval = initial
        .interval
        .filter(|&secs| secs > 0)
        .map(|secs| secs.to_string())
        .unwrap_or_default();
    let initial_payload = initial.payload.join("\n");
    let fixed_id = initial.id.clone();

    let dialog_state = cx.new(|cx| RuleSetEditorState {
        is_edit,
        fixed_id,
        id: cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(initial.id.clone())
                .placeholder(tr(lang, "rules.ruleset.editor.id_placeholder"))
        }),
        name: cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(initial.name.clone())
                .placeholder(tr(lang, "rules.ruleset.editor.name_placeholder"))
        }),
        category: cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(initial.category.clone())
                .placeholder(tr(lang, "rules.ruleset.editor.category_placeholder"))
        }),
        source: initial_source,
        behavior: initial_behavior,
        format: initial_format,
        url: cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(initial.url.clone().unwrap_or_default())
                .placeholder(tr(lang, "rules.ruleset.editor.url_placeholder"))
        }),
        path: cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(initial.path.clone().unwrap_or_default())
                .placeholder(tr(lang, "rules.ruleset.editor.path_placeholder"))
        }),
        payload: cx.new(|cx| {
            TextareaState::new(window, cx)
                .default_value(initial_payload)
                .placeholder(tr(lang, "rules.ruleset.editor.payload_placeholder"))
                .rows(6)
        }),
        interval: cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(initial_interval)
                .placeholder(tr(lang, "rules.ruleset.editor.interval_placeholder"))
        }),
        submission: cx.new(|_| DialogSubmission::default()),
    });

    let submission = dialog_state.read(cx).submission.clone();
    let observation = Rc::new((
        cx.observe(&dialog_state, |_, _, cx| cx.notify()),
        cx.observe(&submission, |_, _, cx| cx.notify()),
    ));
    let initial_focus = Cell::new(true);
    let view_entity = cx.entity();
    let title = tr(
        lang,
        if is_edit {
            "rules.ruleset.editor.edit_title"
        } else {
            "rules.ruleset.editor.add_title"
        },
    );

    window.open_dialog(cx, move |dialog, window, cx| {
        let _observation = &observation;
        let mono = SharedString::new_static(typeface::MONO);
        let (
            id_input,
            name_input,
            category_input,
            source,
            behavior,
            format_val,
            url_input,
            path_input,
            payload_input,
            interval_input,
            fixed_id,
            pending,
            error,
        ) = {
            let state = dialog_state.read(cx);
            let sub = state.submission.read(cx);
            (
                state.id.clone(),
                state.name.clone(),
                state.category.clone(),
                state.source,
                state.behavior.clone(),
                state.format.clone(),
                state.url.clone(),
                state.path.clone(),
                state.payload.clone(),
                state.interval.clone(),
                state.fixed_id.clone(),
                sub.pending,
                sub.error.clone(),
            )
        };

        if initial_focus.replace(false) {
            if is_edit {
                name_input.focus_handle(cx).focus(window, cx);
            } else {
                id_input.focus_handle(cx).focus(window, cx);
            }
        }

        let source_buttons = h_flex()
            .gap_n(space::_6)
            .flex_wrap()
            .children(RuleSetSource::ALL.map(|option| {
                let state_ref = dialog_state.clone();
                let active = source == option;
                let debug_id = option.debug_id();
                div()
                    .debug_selector(move || debug_id.into())
                    .flex_none()
                    .child(
                        CellButton::new(debug_id)
                            .variant(if active {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Secondary
                            })
                            .label(option.label())
                            .on_click(move |_, _, cx| {
                                state_ref.update(cx, |s, cx| {
                                    s.source = option;
                                    if option == RuleSetSource::Inline
                                        && s.format.eq_ignore_ascii_case("mrs")
                                    {
                                        s.format = "yaml".into();
                                    }
                                    s.submission.update(cx, |sub, cx| {
                                        sub.error = None;
                                        cx.notify();
                                    });
                                    cx.notify();
                                });
                            }),
                    )
            }));

        let behavior_buttons = h_flex()
            .gap_n(space::_6)
            .flex_wrap()
            .children(BEHAVIOR_CHOICES.map(|choice| {
                let state_ref = dialog_state.clone();
                let active = behavior.eq_ignore_ascii_case(choice);
                let debug = format!("ruleset-behavior-{choice}");
                let btn_id = debug.clone();
                div()
                    .debug_selector(move || debug.clone())
                    .flex_none()
                    .child(
                        CellButton::new(btn_id)
                            .variant(if active {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Secondary
                            })
                            .label(choice)
                            .on_click(move |_, _, cx| {
                                state_ref.update(cx, |s, cx| {
                                    s.behavior = choice.into();
                                    cx.notify();
                                });
                            }),
                    )
            }));

        let format_choices: &[&str] = if source == RuleSetSource::Inline {
            &INLINE_FORMAT_CHOICES
        } else {
            &REMOTE_FORMAT_CHOICES
        };
        let format_buttons =
            h_flex()
                .gap_n(space::_6)
                .flex_wrap()
                .children(format_choices.iter().copied().map(|choice| {
                    let state_ref = dialog_state.clone();
                    let active = format_val.eq_ignore_ascii_case(choice);
                    let debug = format!("ruleset-format-{choice}");
                    let btn_id = debug.clone();
                    div()
                        .debug_selector(move || debug.clone())
                        .flex_none()
                        .child(
                            CellButton::new(btn_id)
                                .variant(if active {
                                    ButtonVariant::Primary
                                } else {
                                    ButtonVariant::Secondary
                                })
                                .label(choice)
                                .on_click(move |_, _, cx| {
                                    state_ref.update(cx, |s, cx| {
                                        s.format = choice.into();
                                        cx.notify();
                                    });
                                }),
                        )
                }));

        let id_field = if is_edit {
            field()
                .label(tr(lang, "rules.ruleset.editor.id_label"))
                .child(
                    div()
                        .debug_selector(|| "ruleset-editor-id".into())
                        .h_n(metrics::TOOLBAR_CONTROL_HEIGHT)
                        .px_n(space::_10)
                        .flex()
                        .items_center()
                        .min_w_0()
                        .child(cell_bridge::fade_text_tail(
                            fixed_id,
                            style::CAPTION,
                            true,
                            ink(c::MUTED_FOREGROUND, cx),
                            cx,
                        ))
                        .surface(
                            Rounding::squircle(radius::MD),
                            Look::new()
                                .fill(ink(c::CARD, cx))
                                .border(line::HAIRLINE, ink(c::HAIRLINE_SUBTLE, cx)),
                        ),
                )
        } else {
            field()
                .label(tr(lang, "rules.ruleset.editor.id_label"))
                .description(tr(lang, "rules.ruleset.editor.id_hint"))
                .required(true)
                .child(
                    div()
                        .debug_selector(|| "ruleset-editor-id".into())
                        .child(CellInput::new(&id_input)),
                )
        };

        let mut form = v_form()
            .columns(2)
            .gap_x(px(space::_12))
            .child(id_field)
            .child(
                field()
                    .label(tr(lang, "rules.ruleset.editor.name_label"))
                    .required(true)
                    .child(
                        div()
                            .debug_selector(|| "ruleset-editor-name".into())
                            .child(CellInput::new(&name_input)),
                    ),
            )
            .child(
                field()
                    .label(tr(lang, "rules.ruleset.editor.category_label"))
                    .child(
                        div()
                            .debug_selector(|| "ruleset-editor-category".into())
                            .child(CellInput::new(&category_input)),
                    ),
            )
            .child(
                field()
                    .label(tr(lang, "rules.ruleset.editor.source_label"))
                    .child(source_buttons),
            )
            .child(
                field()
                    .label(tr(lang, "rules.ruleset.editor.behavior_label"))
                    .child(behavior_buttons),
            )
            .child(
                field()
                    .label(tr(lang, "rules.ruleset.editor.format_label"))
                    .child(format_buttons),
            );

        form = match source {
            RuleSetSource::Http => form
                .child(
                    field()
                        .col_span(2)
                        .label(tr(lang, "rules.ruleset.editor.url_label"))
                        .required(true)
                        .child(
                            div()
                                .debug_selector(|| "ruleset-editor-url".into())
                                .child(CellInput::new(&url_input)),
                        ),
                )
                .child(
                    field()
                        .col_span(2)
                        .label(tr(lang, "rules.ruleset.editor.interval_label"))
                        .child(
                            div()
                                .debug_selector(|| "ruleset-editor-interval".into())
                                .child(CellInput::new(&interval_input)),
                        ),
                ),
            RuleSetSource::File => form
                .child(
                    field()
                        .col_span(2)
                        .label(tr(lang, "rules.ruleset.editor.path_label"))
                        .required(true)
                        .child(
                            div()
                                .debug_selector(|| "ruleset-editor-path".into())
                                .child(CellInput::new(&path_input)),
                        ),
                )
                .child(
                    field()
                        .col_span(2)
                        .label(tr(lang, "rules.ruleset.editor.interval_label"))
                        .child(
                            div()
                                .debug_selector(|| "ruleset-editor-interval".into())
                                .child(CellInput::new(&interval_input)),
                        ),
                ),
            RuleSetSource::Inline => form.child(
                field()
                    .col_span(2)
                    .label(tr(lang, "rules.ruleset.editor.payload_label"))
                    .required(true)
                    .child(
                        div()
                            .debug_selector(|| "ruleset-editor-payload".into())
                            .w_full()
                            .child(Textarea::new(&payload_input).font_family(mono).h(px(140.))),
                    ),
            ),
        };

        let cancel_view = view_entity.clone();
        let submit_state = dialog_state.clone();
        let submit_view = view_entity.clone();

        dialog
            .title(title)
            .width(rems(36.).to_pixels(window.rem_size()))
            .child(
                v_flex()
                    .debug_selector(|| "ruleset-editor-dialog".into())
                    .w_full()
                    .gap_3()
                    .child(form),
            )
            .on_ok(|_, _, _| false)
            .footer(
                v_flex()
                    .w_full()
                    .gap_2()
                    .when_some(error, |footer, message| {
                        footer.child(
                            div()
                                .debug_selector(|| "ruleset-editor-error".into())
                                .child(Alert::error("ruleset-editor-alert", message)),
                        )
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .justify_end()
                            .gap_n(space::_8)
                            .child(
                                div()
                                    .debug_selector(|| "ruleset-editor-cancel".into())
                                    .flex_none()
                                    .child(
                                        CellButton::new("ruleset-editor-cancel")
                                            .variant(ButtonVariant::Secondary)
                                            .label(tr(lang, "common.cancel"))
                                            .on_click(move |_, window, cx| {
                                                cancel_view.update(cx, |this, _| {
                                                    this.rule_layout.pending_dialog = None;
                                                });
                                                window.close_dialog(cx);
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "ruleset-editor-submit".into())
                                    .flex_none()
                                    .child(
                                        CellButton::new("ruleset-editor-submit")
                                            .variant(ButtonVariant::Primary)
                                            .disabled(pending)
                                            .when(pending, |btn| {
                                                btn.icon_slot(motion::spinner(
                                                    "ruleset-editor-submit-spin",
                                                    I::SM,
                                                    ink(c::PRIMARY_FOREGROUND, cx),
                                                ))
                                            })
                                            .label(tr(
                                                lang,
                                                if is_edit {
                                                    "rules.ruleset.editor.submit_save"
                                                } else {
                                                    "rules.ruleset.editor.submit_add"
                                                },
                                            ))
                                            .on_click(move |_, _, cx| {
                                        let (draft, sub_entity) = {
                                            let state = submit_state.read(cx);
                                            let id = if state.is_edit {
                                                state.fixed_id.clone()
                                            } else {
                                                state.id.read(cx).value().to_string()
                                            };
                                            (
                                                RuleSetDraftInput {
                                                    is_edit: state.is_edit,
                                                    id,
                                                    name: state.name.read(cx).value().to_string(),
                                                    category: state
                                                        .category
                                                        .read(cx)
                                                        .value()
                                                        .to_string(),
                                                    source: state.source,
                                                    behavior: state.behavior.clone(),
                                                    format: state.format.clone(),
                                                    url: state.url.read(cx).value().to_string(),
                                                    path: state.path.read(cx).value().to_string(),
                                                    payload: state
                                                        .payload
                                                        .read(cx)
                                                        .value()
                                                        .to_string(),
                                                    interval: state
                                                        .interval
                                                        .read(cx)
                                                        .value()
                                                        .to_string(),
                                                },
                                                state.submission.clone(),
                                            )
                                        };
                                        submit_view.update(cx, |this, cx| {
                                            let existing_ids: Vec<&str> = this
                                                .state
                                                .rule_sets
                                                .iter()
                                                .map(|rs| rs.id.as_str())
                                                .collect();
                                            match build_rule_set(&draft, &existing_ids) {
                                                Ok(rule_set) => {
                                                    this.submit_ruleset_dialog(
                                                        UiAction::SaveRuleSet(Box::new(rule_set)),
                                                        &sub_entity,
                                                        false,
                                                        cx,
                                                    );
                                                }
                                                Err(err_key) => {
                                                    sub_entity.update(cx, |sub, cx| {
                                                        sub.error = Some(tr(lang, err_key).into());
                                                        cx.notify();
                                                    });
                                                }
                                            }
                                        });
                                    }),
                                    ),
                            ),
                    ),
            )
    });
}

fn open_delete_rule_set_dialog(
    view: &mut MainView,
    rule_set: RuleSet,
    references: Vec<String>,
    window: &mut Window,
    cx: &mut Context<MainView>,
) {
    if rule_set.builtin {
        return;
    }
    let lang = view.lang();
    let name = display_name(&rule_set).to_owned();
    let id = rule_set.id;
    let submission = cx.new(|_| DialogSubmission::default());
    let observation = Rc::new(cx.observe(&submission, |_, _, cx| cx.notify()));
    let view_entity = cx.entity();
    let title = i18n::fmt(lang, "rules.ruleset.delete.title", &[("name", &name)]);
    let desc = i18n::fmt(
        lang,
        "rules.ruleset.delete.desc",
        &[("name", &name), ("id", &id)],
    );
    let ref_warning = (!references.is_empty()).then(|| {
        let joined = references.join(", ");
        i18n::fmt(
            lang,
            "rules.ruleset.delete.referenced_warning",
            &[("profiles", &joined)],
        )
    });

    window.open_dialog(cx, move |dialog, _, cx| {
        let _observation = &observation;
        let (pending, error) = {
            let sub = submission.read(cx);
            (sub.pending, sub.error.clone())
        };
        let cancel_view = view_entity.clone();
        let confirm_view = view_entity.clone();
        let confirm_sub = submission.clone();
        let delete_id = id.clone();

        dialog
            .title(title.clone())
            .width(px(440.))
            .child(
                v_flex()
                    .debug_selector(|| "ruleset-delete-dialog".into())
                    .w_full()
                    .gap_n(space::_12)
                    .child(div().type_style(style::BASE).fg(cx).child(desc.clone()))
                    .when_some(ref_warning.clone(), |col, warning| {
                        col.child(Alert::warning("ruleset-delete-ref-warning", warning))
                    }),
            )
            .on_ok(|_, _, _| false)
            .footer(
                v_flex()
                    .w_full()
                    .gap_n(space::_8)
                    .when_some(error, |footer, message| {
                        footer.child(
                            div()
                                .debug_selector(|| "ruleset-delete-error".into())
                                .child(Alert::error("ruleset-delete-alert", message)),
                        )
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .justify_end()
                            .gap_n(space::_8)
                            .child(
                                div()
                                    .debug_selector(|| "ruleset-delete-cancel".into())
                                    .flex_none()
                                    .child(
                                        CellButton::new("ruleset-delete-cancel")
                                            .variant(ButtonVariant::Secondary)
                                            .label(tr(lang, "common.cancel"))
                                            .on_click(move |_, window, cx| {
                                                cancel_view.update(cx, |this, _| {
                                                    this.rule_layout.pending_dialog = None;
                                                });
                                                window.close_dialog(cx);
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "ruleset-delete-confirm".into())
                                    .flex_none()
                                    .child(
                                        CellButton::new("ruleset-delete-confirm")
                                            .variant(ButtonVariant::Danger)
                                            .disabled(pending)
                                            .when(pending, |btn| {
                                                btn.icon_slot(motion::spinner(
                                                    "ruleset-delete-confirm-spin",
                                                    I::SM,
                                                    ink(c::INVERSE, cx),
                                                ))
                                            })
                                            .label(tr(lang, "rules.ruleset.delete"))
                                            .on_click(move |_, _, cx| {
                                                confirm_view.update(cx, |this, cx| {
                                                    this.submit_ruleset_dialog(
                                                        UiAction::DeleteRuleSet(delete_id.clone()),
                                                        &confirm_sub,
                                                        true,
                                                        cx,
                                                    );
                                                });
                                            }),
                                    ),
                            ),
                    ),
            )
    });
}

impl MainView {
    fn submit_ruleset_dialog(
        &mut self,
        action: UiAction,
        state: &Entity<DialogSubmission>,
        destructive: bool,
        cx: &mut Context<Self>,
    ) {
        if state.read(cx).pending {
            return;
        }
        let request_id = if destructive {
            self.dispatch_confirmed_request(action, cx)
        } else {
            self.dispatch_sheet_request(action, cx)
        };
        if let Some(id) = request_id {
            self.rule_layout.pending_dialog = Some((id, state.downgrade()));
        }
        state.update(cx, |sub, cx| {
            sub.pending = request_id.is_some();
            sub.error = if request_id.is_some() {
                None
            } else {
                self.state.last_error.as_ref().map(|e| e.message.clone())
            };
            cx.notify();
        });
    }

    /// Completes an in-flight RuleSet add/edit/delete dialog submission when its daemon response arrives.
    pub(crate) fn ruleset_dialog_response(
        &mut self,
        envelope: &UiResponseEnvelope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pending = &mut self.rule_layout.pending_dialog;
        if let Some((id, _)) = pending
            && Some(*id) == envelope.request_id
            && let UiResponse::Profile { result, .. } = &envelope.response
        {
            let owner = pending.take().and_then(|(_, weak)| weak.upgrade());
            match result {
                Ok(_) => window.close_dialog(cx),
                Err(error) => {
                    if let Some(submit) = owner {
                        submit.update(cx, |sub, cx| {
                            sub.pending = false;
                            sub.error = Some(error.message.clone());
                            cx.notify();
                        });
                    }
                }
            }
        }
    }
}
