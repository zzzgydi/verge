//! Rule set catalog rows, runtime status projection, and GPUI Kit detail/editor/delete dialogs.

use std::cell::Cell;
use std::rc::Rc;

use crate::appearance::{self, metrics};
use crate::domain::{ProviderKind, ProviderSummary, RuleSet};
use crate::format;
use crate::i18n::{self, Lang, tr};
use crate::pages::components::tag_pill;
use crate::pages::{filters, selectable_text};
use crate::ui::{CoreStatus, UiAction, UiResponse, UiResponseEnvelope};
use crate::view::MainView;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _, StyledExt as _,
    WindowExt as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    form::{field, v_form},
    h_flex,
    input::{Input, InputState, Textarea, TextareaState},
    notification::Notification,
    scroll::ScrollableElement as _,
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
pub(super) const COL_ACTIONS_WIDTH: f32 = 112.;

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
    let dark = cx.theme().is_dark();
    let row_border = cx.theme().border.opacity(if dark { 0.45 } else { 0.55 });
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
    let (status_label, status_color, status_tip) = if runtime_loaded {
        (
            tr(lang, "rules.ruleset.status.loaded"),
            cx.theme().success,
            tr(lang, "rules.ruleset.status.loaded"),
        )
    } else if row.core_status != CoreStatus::Running {
        (
            tr(lang, "rules.ruleset.status.unloaded"),
            cx.theme().muted_foreground,
            tr(lang, "rules.ruleset.core_offline_hint"),
        )
    } else {
        (
            tr(lang, "rules.ruleset.status.unloaded"),
            cx.theme().muted_foreground,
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

    h_flex()
        .debug_selector(move || format!("ruleset-row-{ix}"))
        .h(px(RULESET_ROW_HEIGHT))
        .w_full()
        .px(px(metrics::PAGE_INSET))
        .gap_2()
        .items_center()
        .overflow_hidden()
        .text_sm()
        .border_b_1()
        .border_color(row_border)
        .hover(|el| el.bg(cx.theme().list_hover))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .id(("ruleset-name", ix))
                                .tooltip(move |window, cx| {
                                    Tooltip::new(title_tip.clone()).build(window, cx)
                                })
                                .min_w_0()
                                .truncate()
                                .font_medium()
                                .cursor_pointer()
                                .hover(|el| el.text_color(cx.theme().primary))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    open_rule_set_detail_by_id(this, &detail_id, window, cx);
                                }))
                                .child(title),
                        )
                        .child(tag_pill(
                            tr(
                                lang,
                                if is_builtin {
                                    "rules.ruleset.badge.builtin"
                                } else {
                                    "rules.ruleset.badge.custom"
                                },
                            ),
                            !is_builtin,
                            cx,
                        ))
                        .when(!category.is_empty(), |el| {
                            el.child(tag_pill(category, false, cx))
                        }),
                )
                .child(
                    h_flex()
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .text_size(px(11.))
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(cx.theme().mono_font_family.clone())
                                .child(meta_summary),
                        )
                        .when_some(refs_label, |el, label| {
                            let tip = refs_tip.unwrap_or_default();
                            el.child(
                                div()
                                    .id(("ruleset-refs", ix))
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .font_features(appearance::tabular_nums())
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
                .w(px(COL_SOURCE_WIDTH))
                .flex_shrink_0()
                .overflow_hidden()
                .tooltip(move |window, cx| Tooltip::new(source_tip.clone()).build(window, cx))
                .child(
                    div()
                        .truncate()
                        .text_xs()
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_color(cx.theme().muted_foreground)
                        .child(source.label()),
                ),
        )
        .child(
            div()
                .id(("ruleset-status", ix))
                .debug_selector(move || format!("ruleset-status-{ix}"))
                .w(px(COL_STATUS_WIDTH))
                .flex_shrink_0()
                .flex()
                .items_center()
                .tooltip(move |window, cx| Tooltip::new(status_tip).build(window, cx))
                .child(target_badge(status_label, status_color, cx)),
        )
        .child(
            div()
                .id(("ruleset-count", ix))
                .w(px(COL_COUNT_WIDTH))
                .flex_shrink_0()
                .text_right()
                .text_xs()
                .font_medium()
                .font_features(appearance::tabular_nums())
                .when(count_muted, |el| el.text_color(cx.theme().muted_foreground))
                .when_some(count_tip, |el, tip| {
                    el.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                })
                .child(count_text),
        )
        .child(
            div()
                .w(px(COL_UPDATED_WIDTH))
                .flex_shrink_0()
                .truncate()
                .text_xs()
                .font_features(appearance::tabular_nums())
                .text_color(cx.theme().muted_foreground)
                .child(updated_text),
        )
        .child(
            h_flex()
                .w(px(COL_ACTIONS_WIDTH))
                .flex_shrink_0()
                .items_center()
                .justify_end()
                .gap_1()
                .child(
                    Button::new(("ruleset-detail", ix))
                        .debug_selector(move || format!("ruleset-detail-{ix}"))
                        .ghost()
                        .xsmall()
                        .w(px(24.))
                        .h(px(24.))
                        .cursor_pointer()
                        .icon(IconName::Eye)
                        .tooltip(tr(lang, "rules.ruleset.view_detail"))
                        .accessibility_label(tr(lang, "rules.ruleset.view_detail"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            open_rule_set_detail_by_id(this, &detail_btn_id, window, cx);
                        })),
                )
                .child(
                    Button::new(("ruleset-update", ix))
                        .debug_selector(move || format!("ruleset-update-{ix}"))
                        .ghost()
                        .xsmall()
                        .w(px(24.))
                        .h(px(24.))
                        .icon(IconName::RotateCw)
                        .tooltip(update_tip)
                        .accessibility_label(tr(lang, "rules.update"))
                        .loading(updatable_in_runtime && row.updating)
                        .disabled(update_disabled)
                        .when(!update_disabled, |btn| btn.cursor_pointer())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dispatch(
                                UiAction::UpdateProvider {
                                    kind: ProviderKind::Rule,
                                    name: update_id.clone(),
                                },
                                cx,
                            );
                        })),
                )
                .when(!is_builtin, |actions| {
                    actions
                        .child(
                            Button::new(("ruleset-edit", ix))
                                .debug_selector(move || format!("ruleset-edit-{ix}"))
                                .ghost()
                                .xsmall()
                                .w(px(24.))
                                .h(px(24.))
                                .icon(IconName::Settings2)
                                .tooltip(tr(lang, "rules.ruleset.edit"))
                                .accessibility_label(tr(lang, "rules.ruleset.edit"))
                                .disabled(row.disconnected)
                                .when(!row.disconnected, |btn| btn.cursor_pointer())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    open_rule_set_editor_by_id(this, &edit_id, window, cx);
                                })),
                        )
                        .child(
                            Button::new(("ruleset-delete", ix))
                                .debug_selector(move || format!("ruleset-delete-{ix}"))
                                .ghost()
                                .xsmall()
                                .w(px(24.))
                                .h(px(24.))
                                .icon(gpui_kit::assets::IconName::Trash)
                                .tooltip(tr(lang, "rules.ruleset.delete"))
                                .accessibility_label(tr(lang, "rules.ruleset.delete"))
                                .disabled(row.disconnected)
                                .when(!row.disconnected, |btn| {
                                    btn.cursor_pointer().text_color(cx.theme().danger)
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    open_delete_rule_set_by_id(this, &delete_id, window, cx);
                                })),
                        )
                }),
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

fn detail_section_label(text: &'static str, cx: &App) -> Div {
    div()
        .text_xs()
        .font_medium()
        .text_color(cx.theme().muted_foreground)
        .child(text)
}

fn detail_kv_row(
    label: &'static str,
    value: AnyElement,
    hairline: Hsla,
    first: bool,
    cx: &App,
) -> Div {
    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_3()
        .px_3()
        .py(px(7.))
        .when(!first, |row| row.border_t_1().border_color(hairline))
        .child(
            div()
                .flex_shrink_0()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(div().min_w_0().child(value))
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
        let dark = cx.theme().is_dark();
        let border = cx.theme().border.opacity(if dark { 0.8 } else { 0.85 });
        let row_hairline = cx.theme().border.opacity(if dark { 0.45 } else { 0.55 });
        let well_bg = cx.theme().muted.opacity(if dark { 0.45 } else { 0.55 });
        let mono = cx.theme().mono_font_family.clone();

        let source = RuleSetSource::from_str_lossy(&rule_set.source);
        let runtime_loaded = runtime.is_some();
        let (status_label, status_color) = if runtime_loaded {
            (tr(lang, "rules.ruleset.status.loaded"), cx.theme().success)
        } else {
            (
                tr(lang, "rules.ruleset.status.unloaded"),
                cx.theme().muted_foreground,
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
        let id_value = h_flex()
            .items_center()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .font_family(mono.clone())
                    .child(rule_set.id.clone()),
            )
            .child(
                Button::new("ruleset-detail-copy-id")
                    .ghost()
                    .xsmall()
                    .w(px(22.))
                    .h(px(22.))
                    .cursor_pointer()
                    .icon(IconName::Copy)
                    .tooltip(tr(lang, "common.copy"))
                    .on_click(move |_, window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(id_copy.clone()));
                        window.push_notification(
                            Notification::success(tr(lang, "common.copied")),
                            cx,
                        );
                    }),
            )
            .into_any_element();

        let mono_text = |value: String| {
            div()
                .text_xs()
                .font_family(mono.clone())
                .text_color(cx.theme().foreground)
                .child(value)
                .into_any_element()
        };
        let plain_text = |value: String| {
            div()
                .text_xs()
                .font_features(appearance::tabular_nums())
                .text_color(cx.theme().foreground)
                .child(value)
                .into_any_element()
        };

        let meta_card = v_flex()
            .w_full()
            .rounded(px(8.))
            .bg(well_bg)
            .border_1()
            .border_color(border)
            .child(detail_kv_row(
                tr(lang, "rules.ruleset.detail.id"),
                id_value,
                row_hairline,
                true,
                cx,
            ))
            .child(detail_kv_row(
                tr(lang, "rules.ruleset.detail.category"),
                plain_text(if rule_set.category.trim().is_empty() {
                    "—".into()
                } else {
                    rule_set.category.clone()
                }),
                row_hairline,
                false,
                cx,
            ))
            .child(detail_kv_row(
                tr(lang, "rules.ruleset.detail.behavior"),
                mono_text(if rule_set.behavior.trim().is_empty() {
                    "—".into()
                } else {
                    rule_set.behavior.clone()
                }),
                row_hairline,
                false,
                cx,
            ))
            .child(detail_kv_row(
                tr(lang, "rules.ruleset.detail.format"),
                mono_text(if rule_set.format.trim().is_empty() {
                    "—".into()
                } else {
                    rule_set.format.clone()
                }),
                row_hairline,
                false,
                cx,
            ))
            .child(detail_kv_row(
                tr(lang, "rules.ruleset.detail.interval"),
                plain_text(interval_display),
                row_hairline,
                false,
                cx,
            ))
            .child(detail_kv_row(
                tr(lang, "rules.ruleset.column.count"),
                plain_text(count_display),
                row_hairline,
                false,
                cx,
            ))
            .child(detail_kv_row(
                tr(lang, "rules.ruleset.column.updated"),
                plain_text(updated_display),
                row_hairline,
                false,
                cx,
            ));

        let source_section = match source {
            RuleSetSource::Http => {
                let url = rule_set.url.clone().unwrap_or_default();
                let copy_url = url.clone();
                let display = if url.is_empty() { "—".into() } else { url };
                v_flex()
                    .w_full()
                    .gap_1p5()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(detail_section_label(
                                tr(lang, "rules.ruleset.detail.url"),
                                cx,
                            ))
                            .when(!copy_url.is_empty(), |row| {
                                row.child(
                                    Button::new("ruleset-detail-copy-source")
                                        .ghost()
                                        .xsmall()
                                        .cursor_pointer()
                                        .icon(IconName::Copy)
                                        .label(tr(lang, "common.copy"))
                                        .on_click(move |_, window, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                copy_url.clone(),
                                            ));
                                            window.push_notification(
                                                Notification::success(tr(lang, "common.copied")),
                                                cx,
                                            );
                                        }),
                                )
                            }),
                    )
                    .child(
                        div()
                            .w_full()
                            .px_3()
                            .py_2()
                            .rounded(px(8.))
                            .bg(well_bg)
                            .border_1()
                            .border_color(border)
                            .font_family(mono.clone())
                            .text_xs()
                            .child(selectable_text(
                                format!("ruleset-detail-url-{}", rule_set.id),
                                display,
                            )),
                    )
                    .into_any_element()
            }
            RuleSetSource::File => {
                let path = rule_set.path.clone().unwrap_or_default();
                let copy_path = path.clone();
                let display = if path.is_empty() { "—".into() } else { path };
                v_flex()
                    .w_full()
                    .gap_1p5()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(detail_section_label(
                                tr(lang, "rules.ruleset.detail.path"),
                                cx,
                            ))
                            .when(!copy_path.is_empty(), |row| {
                                row.child(
                                    Button::new("ruleset-detail-copy-source")
                                        .ghost()
                                        .xsmall()
                                        .cursor_pointer()
                                        .icon(IconName::Copy)
                                        .label(tr(lang, "common.copy"))
                                        .on_click(move |_, window, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                copy_path.clone(),
                                            ));
                                            window.push_notification(
                                                Notification::success(tr(lang, "common.copied")),
                                                cx,
                                            );
                                        }),
                                )
                            }),
                    )
                    .child(
                        div()
                            .w_full()
                            .px_3()
                            .py_2()
                            .rounded(px(8.))
                            .bg(well_bg)
                            .border_1()
                            .border_color(border)
                            .font_family(mono.clone())
                            .text_xs()
                            .child(selectable_text(
                                format!("ruleset-detail-path-{}", rule_set.id),
                                display,
                            )),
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
                v_flex()
                    .w_full()
                    .gap_1p5()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(heading),
                            )
                            .when(!copy_payload.is_empty(), |row| {
                                row.child(
                                    Button::new("ruleset-detail-copy-source")
                                        .ghost()
                                        .xsmall()
                                        .cursor_pointer()
                                        .icon(IconName::Copy)
                                        .label(tr(lang, "common.copy"))
                                        .on_click(move |_, window, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                copy_payload.clone(),
                                            ));
                                            window.push_notification(
                                                Notification::success(tr(lang, "common.copied")),
                                                cx,
                                            );
                                        }),
                                )
                            }),
                    )
                    .child(
                        div()
                            .w_full()
                            .max_h(px(180.))
                            .overflow_y_scrollbar()
                            .px_3()
                            .py_2()
                            .rounded(px(8.))
                            .bg(well_bg)
                            .border_1()
                            .border_color(border)
                            .font_family(mono.clone())
                            .text_xs()
                            .child(selectable_text(
                                format!("ruleset-detail-payload-{}", rule_set.id),
                                if payload_text.is_empty() {
                                    "—".into()
                                } else {
                                    payload_text
                                },
                            )),
                    )
                    .into_any_element()
            }
        };

        let refs_section = if references.is_empty() {
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(tr(lang, "rules.ruleset.refs_none"))
                .into_any_element()
        } else {
            h_flex()
                .w_full()
                .flex_wrap()
                .gap_1p5()
                .children(
                    references
                        .iter()
                        .map(|name| tag_pill(name.clone(), false, cx)),
                )
                .into_any_element()
        };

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
                v_flex()
                    .debug_selector(|| "ruleset-detail-dialog".into())
                    .w_full()
                    .max_h(px(460.))
                    .overflow_y_scrollbar()
                    .gap_3()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap_1p5()
                            .flex_wrap()
                            .child(tag_pill(
                                tr(
                                    lang,
                                    if rule_set.builtin {
                                        "rules.ruleset.badge.builtin"
                                    } else {
                                        "rules.ruleset.badge.custom"
                                    },
                                ),
                                !rule_set.builtin,
                                cx,
                            ))
                            .child(tag_pill(source.label(), false, cx))
                            .child(target_badge(status_label, status_color, cx)),
                    )
                    .when(
                        !runtime_loaded && core_status != CoreStatus::Running,
                        |col| {
                            col.child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(tr(lang, "rules.ruleset.core_offline_hint")),
                            )
                        },
                    )
                    .when(rule_set.builtin, |col| {
                        col.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(lang, "rules.ruleset.detail.builtin_readonly")),
                        )
                    })
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1p5()
                            .child(detail_section_label(
                                tr(lang, "rules.ruleset.detail.section_meta"),
                                cx,
                            ))
                            .child(meta_card),
                    )
                    .child(source_section)
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1p5()
                            .child(detail_section_label(
                                tr(lang, "rules.ruleset.detail.section_references"),
                                cx,
                            ))
                            .child(refs_section),
                    ),
            )
            .on_ok(|_, _, _| false)
            .footer(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .when(can_update, |left| {
                                left.child(
                                    Button::new("ruleset-detail-update")
                                        .debug_selector(|| "ruleset-detail-update".into())
                                        .small()
                                        .outline()
                                        .cursor_pointer()
                                        .icon(IconName::RotateCw)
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
                                )
                            })
                            .when(!rule_set.builtin, |left| {
                                left.child(
                                    Button::new("ruleset-detail-edit")
                                        .debug_selector(|| "ruleset-detail-edit".into())
                                        .small()
                                        .outline()
                                        .disabled(disconnected)
                                        .when(!disconnected, |b| b.cursor_pointer())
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
                                )
                                .child(
                                    Button::new("ruleset-detail-delete")
                                        .debug_selector(|| "ruleset-detail-delete".into())
                                        .small()
                                        .danger()
                                        .disabled(disconnected)
                                        .when(!disconnected, |b| b.cursor_pointer())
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
                                )
                            }),
                    )
                    .child(
                        Button::new("ruleset-detail-close")
                            .debug_selector(|| "ruleset-detail-close".into())
                            .small()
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
        let mono = cx.theme().mono_font_family.clone();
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
            .gap_1p5()
            .flex_wrap()
            .children(RuleSetSource::ALL.map(|option| {
                let state_ref = dialog_state.clone();
                let active = source == option;
                Button::new(option.debug_id())
                    .debug_selector(move || option.debug_id().into())
                    .xsmall()
                    .outline()
                    .cursor_pointer()
                    .selected(active)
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
                    })
            }));

        let behavior_buttons = h_flex()
            .gap_1p5()
            .flex_wrap()
            .children(BEHAVIOR_CHOICES.map(|choice| {
                let state_ref = dialog_state.clone();
                let active = behavior.eq_ignore_ascii_case(choice);
                let debug = format!("ruleset-behavior-{choice}");
                Button::new(debug.clone())
                    .debug_selector(move || debug.clone())
                    .xsmall()
                    .outline()
                    .cursor_pointer()
                    .selected(active)
                    .label(choice)
                    .on_click(move |_, _, cx| {
                        state_ref.update(cx, |s, cx| {
                            s.behavior = choice.into();
                            cx.notify();
                        });
                    })
            }));

        let format_choices: &[&str] = if source == RuleSetSource::Inline {
            &INLINE_FORMAT_CHOICES
        } else {
            &REMOTE_FORMAT_CHOICES
        };
        let format_buttons =
            h_flex()
                .gap_1p5()
                .flex_wrap()
                .children(format_choices.iter().copied().map(|choice| {
                    let state_ref = dialog_state.clone();
                    let active = format_val.eq_ignore_ascii_case(choice);
                    let debug = format!("ruleset-format-{choice}");
                    Button::new(debug.clone())
                        .debug_selector(move || debug.clone())
                        .xsmall()
                        .outline()
                        .cursor_pointer()
                        .selected(active)
                        .label(choice)
                        .on_click(move |_, _, cx| {
                            state_ref.update(cx, |s, cx| {
                                s.format = choice.into();
                                cx.notify();
                            });
                        })
                }));

        let id_field = if is_edit {
            field()
                .label(tr(lang, "rules.ruleset.editor.id_label"))
                .child(
                    div()
                        .debug_selector(|| "ruleset-editor-id".into())
                        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                        .px_2p5()
                        .rounded(px(6.))
                        .bg(cx.theme().muted)
                        .border_1()
                        .border_color(cx.theme().border)
                        .flex()
                        .items_center()
                        .text_xs()
                        .font_family(mono.clone())
                        .text_color(cx.theme().muted_foreground)
                        .child(fixed_id),
                )
        } else {
            field()
                .label(tr(lang, "rules.ruleset.editor.id_label"))
                .description(tr(lang, "rules.ruleset.editor.id_hint"))
                .required(true)
                .child(
                    div()
                        .debug_selector(|| "ruleset-editor-id".into())
                        .child(Input::new(&id_input).small()),
                )
        };

        let mut form = v_form()
            .columns(2)
            .gap_x(px(12.))
            .child(id_field)
            .child(
                field()
                    .label(tr(lang, "rules.ruleset.editor.name_label"))
                    .required(true)
                    .child(
                        div()
                            .debug_selector(|| "ruleset-editor-name".into())
                            .child(Input::new(&name_input).small()),
                    ),
            )
            .child(
                field()
                    .label(tr(lang, "rules.ruleset.editor.category_label"))
                    .child(
                        div()
                            .debug_selector(|| "ruleset-editor-category".into())
                            .child(Input::new(&category_input).small()),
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
                                .child(Input::new(&url_input).small()),
                        ),
                )
                .child(
                    field()
                        .col_span(2)
                        .label(tr(lang, "rules.ruleset.editor.interval_label"))
                        .child(
                            div()
                                .debug_selector(|| "ruleset-editor-interval".into())
                                .child(Input::new(&interval_input).small()),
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
                                .child(Input::new(&path_input).small()),
                        ),
                )
                .child(
                    field()
                        .col_span(2)
                        .label(tr(lang, "rules.ruleset.editor.interval_label"))
                        .child(
                            div()
                                .debug_selector(|| "ruleset-editor-interval".into())
                                .child(Input::new(&interval_input).small()),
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
                            .child(
                                Textarea::new(&payload_input)
                                    .font_family(mono.clone())
                                    .h(px(140.)),
                            ),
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
                            .gap_2()
                            .child(
                                Button::new("ruleset-editor-cancel")
                                    .debug_selector(|| "ruleset-editor-cancel".into())
                                    .small()
                                    .outline()
                                    .cursor_pointer()
                                    .label(tr(lang, "common.cancel"))
                                    .on_click(move |_, window, cx| {
                                        cancel_view.update(cx, |this, _| {
                                            this.rule_layout.pending_dialog = None;
                                        });
                                        window.close_dialog(cx);
                                    }),
                            )
                            .child(
                                Button::new("ruleset-editor-submit")
                                    .debug_selector(|| "ruleset-editor-submit".into())
                                    .small()
                                    .primary()
                                    .loading(pending)
                                    .disabled(pending)
                                    .when(!pending, |b| b.cursor_pointer())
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
    let id = rule_set.id.clone();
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
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().foreground)
                            .child(desc.clone()),
                    )
                    .when_some(ref_warning.clone(), |col, warning| {
                        col.child(Alert::warning("ruleset-delete-ref-warning", warning))
                    }),
            )
            .on_ok(|_, _, _| false)
            .footer(
                v_flex()
                    .w_full()
                    .gap_2()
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
                            .gap_2()
                            .child(
                                Button::new("ruleset-delete-cancel")
                                    .debug_selector(|| "ruleset-delete-cancel".into())
                                    .small()
                                    .outline()
                                    .cursor_pointer()
                                    .label(tr(lang, "common.cancel"))
                                    .on_click(move |_, window, cx| {
                                        cancel_view.update(cx, |this, _| {
                                            this.rule_layout.pending_dialog = None;
                                        });
                                        window.close_dialog(cx);
                                    }),
                            )
                            .child(
                                Button::new("ruleset-delete-confirm")
                                    .debug_selector(|| "ruleset-delete-confirm".into())
                                    .small()
                                    .danger()
                                    .loading(pending)
                                    .disabled(pending)
                                    .when(!pending, |b| b.cursor_pointer())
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
