use super::components::{PageHeader, tag_pill};
use super::filters::{self, Choice};
use crate::appearance::{self, metrics};
use crate::ui::Page;
use crate::{domain::ProviderKind, i18n::tr, ui::UiAction, view::MainView};
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    scroll::Scrollbar,
    tooltip::Tooltip,
    v_flex, v_virtual_list,
};
use gpui_kit::*;
use std::{borrow::Cow, rc::Rc};

const ROW_HEIGHT: f32 = 36.;
#[derive(Clone, Copy)]
enum RuleRow {
    Providers,
    Provider(usize),
    Rules,
    Columns,
    Rule(usize),
}
impl RuleRow {
    fn height(self) -> Pixels {
        px(match self {
            Self::Providers | Self::Rules => 48.,
            Self::Provider(_) => 64.,
            _ => ROW_HEIGHT,
        })
    }
}

#[derive(Default)]
pub struct RuleLayout {
    key: Option<(u64, usize, usize, filters::RuleFilter)>,
    choices_key: Option<(u64, usize)>,
    rows: Rc<Vec<RuleRow>>,
    sizes: Rc<Vec<Size<Pixels>>>,
    kind_options: Vec<(String, String)>,
    target_options: Vec<(String, String)>,
    rule_count: usize,
    provider_count: usize,
}
impl RuleLayout {
    fn sync(&mut self, state: &crate::ui::UiState, filter: &filters::RuleFilter) {
        let choices_key = (state.rules_revision, state.rules.len());
        if self.choices_key != Some(choices_key) {
            self.kind_options =
                filters::choices(state.rules.iter().map(|r| Cow::Borrowed(r.kind.as_str())));
            self.target_options =
                filters::choices(state.rules.iter().map(|r| Cow::Borrowed(r.proxy.as_str())));
            self.choices_key = Some(choices_key);
        }
        let key = (
            state.rules_revision,
            state.rules.len(),
            state.providers.len(),
            filter.clone(),
        );
        if self.key.as_ref() == Some(&key) {
            return;
        }
        let prepared = filter.prepare();
        let rules: Vec<_> = state
            .rules
            .iter()
            .enumerate()
            .filter(|(_, r)| prepared.matches(r))
            .map(|(i, _)| i)
            .collect();
        let providers: Vec<_> = state
            .providers
            .iter()
            .enumerate()
            .filter(|(_, p)| prepared.matches_provider(p))
            .map(|(i, _)| i)
            .collect();
        self.rule_count = rules.len();
        self.provider_count = providers.len();
        let mut rows = Vec::new();
        if !providers.is_empty() {
            rows.push(RuleRow::Providers);
            rows.extend(providers.into_iter().map(RuleRow::Provider));
        }
        if !rules.is_empty() {
            rows.extend([RuleRow::Rules, RuleRow::Columns]);
            rows.extend(rules.into_iter().map(RuleRow::Rule));
        }
        self.sizes = Rc::new(rows.iter().map(|row| size(px(0.), row.height())).collect());
        self.rows = Rc::new(rows);
        self.key = Some(key);
    }
}

pub fn render(view: &mut MainView, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let refreshing = view.is_pending(&["rules", "providers"]);
    view.rule_layout.sync(&view.state, &view.filters.rules);
    let rule_count = view.rule_layout.rule_count;
    let provider_count = view.rule_layout.provider_count;
    let rows = view.rule_layout.rows.clone();
    let empty = rows.is_empty();
    let sizes = view.rule_layout.sizes.clone();
    let list = v_virtual_list(
        cx.entity(),
        "rule-list",
        sizes,
        move |this, range, _, cx| {
            range
                .map(|ix| {
                    let row = rows[ix];
                    let base = h_flex()
                        .h(row.height())
                        .w_full()
                        .px_3()
                        .gap_3()
                        .overflow_hidden();
                    match row {
                        RuleRow::Providers | RuleRow::Rules => {
                            base.font_semibold()
                                .text_sm()
                                .font_features(appearance::tabular_nums())
                                .child(if matches!(row, RuleRow::Providers) {
                                    h_flex().gap_2().child(tr(lang, "rules.providers")).child(
                                        tag_pill(
                                            format!(
                                                "{provider_count} / {}",
                                                this.state.providers.len()
                                            ),
                                            false,
                                            cx,
                                        ),
                                    )
                                } else {
                                    h_flex().gap_2().child(tr(lang, "rules.section")).child(
                                        tag_pill(
                                            format!("{rule_count} / {}", this.state.rules.len()),
                                            false,
                                            cx,
                                        ),
                                    )
                                })
                                .into_any_element()
                        }
                        RuleRow::Provider(ix) => {
                            let provider = &this.state.providers[ix];
                            let name = provider.name.clone();
                            let kind = provider.kind;
                            div()
                                .h(row.height())
                                .px_3()
                                .pb_2()
                                .child(
                                    base.h(px(56.))
                                        .rounded(px(8.))
                                        .bg(appearance::well_background(cx))
                                        .border_1()
                                        .border_color(cx.theme().border.opacity(0.8))
                                        .justify_between()
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_sm()
                                                        .font_medium()
                                                        .truncate()
                                                        .child(name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_features(appearance::tabular_nums())
                                                        .text_color(cx.theme().muted_foreground)
                                                        .truncate()
                                                        .child(format!(
                                                            "{} · {} · {} · {}",
                                                            match kind {
                                                                ProviderKind::Rule => tr(
                                                                    lang,
                                                                    "rules.provider_kind.rule"
                                                                ),
                                                                ProviderKind::Proxy => tr(
                                                                    lang,
                                                                    "rules.provider_kind.proxy"
                                                                ),
                                                            },
                                                            provider.vehicle,
                                                            provider.item_count,
                                                            crate::format::provider_updated_at(
                                                                lang,
                                                                &provider.updated_at
                                                            )
                                                        )),
                                                ),
                                        )
                                        .child(
                                            Button::new(format!("update-provider-{kind:?}-{name}"))
                                                .label(tr(lang, "rules.update"))
                                                .small()
                                                .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                                                .outline()
                                                .loading(this.is_pending(&["provider_write"]))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.dispatch(
                                                        UiAction::UpdateProvider {
                                                            kind,
                                                            name: name.clone(),
                                                        },
                                                        cx,
                                                    )
                                                })),
                                        ),
                                )
                                .into_any_element()
                        }
                        RuleRow::Columns => base
                            .text_xs()
                            .font_medium()
                            .text_color(cx.theme().muted_foreground)
                            .bg(appearance::well_background(cx))
                            .border_y_1()
                            .border_color(cx.theme().border.opacity(0.8))
                            .child(div().w(px(160.)).child(tr(lang, "rules.column.type")))
                            .child(div().flex_1().child(tr(lang, "rules.column.match")))
                            .child(div().w(px(150.)).child(tr(lang, "rules.column.target")))
                            .child(div().w(px(28.)))
                            .into_any_element(),
                        RuleRow::Rule(ix) => {
                            let rule = &this.state.rules[ix];
                            let payload = if rule.size > 0 {
                                format!("{} ({})", rule.payload, rule.size)
                            } else {
                                rule.payload.clone()
                            };
                            let target = rule.proxy.clone();
                            let kind = rule.kind.clone();
                            let full_rule =
                                format!("{}, {}, {}", rule.kind, rule.payload, rule.proxy);
                            base.debug_selector(move || format!("rule-row-{ix}"))
                                .text_sm()
                                .border_b_1()
                                .border_color(cx.theme().border.opacity(0.45))
                                .hover(|row| row.bg(cx.theme().list_hover))
                                .child(
                                    div()
                                        .id(("rule-kind", ix))
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(kind.clone()).build(window, cx)
                                        })
                                        .w(px(160.))
                                        .flex_shrink_0()
                                        .overflow_hidden()
                                        .flex()
                                        .items_center()
                                        .child(tag_pill(rule.kind.clone(), false, cx)),
                                )
                                .child(
                                    div()
                                        .id(("rule-payload", ix))
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(payload.clone()).build(window, cx)
                                        })
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(cx.theme().mono_font_family.clone())
                                        .child(if rule.size > 0 {
                                            format!("{} ({})", rule.payload, rule.size)
                                        } else {
                                            rule.payload.clone()
                                        }),
                                )
                                .child(
                                    div()
                                        .id(("rule-target", ix))
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(target.clone()).build(window, cx)
                                        })
                                        .w(px(150.))
                                        .flex_shrink_0()
                                        .truncate()
                                        .text_xs()
                                        .font_medium()
                                        .child(rule.proxy.clone()),
                                )
                                .child(
                                    Button::new(("copy-rule", ix))
                                        .small()
                                        .ghost()
                                        .w(px(28.))
                                        .h(px(28.))
                                        .icon(gpui_kit::component::IconName::Copy)
                                        .tooltip(tr(lang, "common.copy"))
                                        .accessibility_label(format!(
                                            "{}: {}",
                                            tr(lang, "common.copy"),
                                            full_rule
                                        ))
                                        .on_click(move |_, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                full_rule.clone(),
                                            ))
                                        }),
                                )
                                .into_any_element()
                        }
                    }
                })
                .collect()
        },
    )
    .track_scroll(&view.rule_scroll);
    v_flex()
        .flex_1()
        .min_h_0()
        .gap_4()
        .child(
            PageHeader::new(tr(lang, "rules.title"))
                .child(filters::count(rule_count, view.state.rules.len(), cx))
                .child(crate::kubai_icons::attach_kubai_button_icon(
                    Button::new("refresh-rules")
                        .debug_selector(|| "refresh-rules".into())
                        .accessibility_label(tr(lang, "common.refresh"))
                        .tooltip(tr(lang, "common.refresh"))
                        .small()
                        .w(px(crate::appearance::metrics::COMPACT_CONTROL))
                        .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                        .ghost()
                        .on_click(
                            cx.listener(|this, _, _, cx| this.dispatch(UiAction::RefreshRules, cx)),
                        ),
                    view.kubai_icons.clone(),
                    crate::kubai_icons::KubaiIconSlot::Toolbar(
                        crate::kubai_icons::ToolbarIconSlot::RulesRefresh,
                    ),
                    crate::kubai_icons::KubaiLineIcon::RotateCw,
                    px(14.),
                    None,
                    false,
                    refreshing,
                )),
        )
        .child(toolbar(view, cx))
        .child(if empty {
            if refreshing && view.state.rules.is_empty() && view.state.providers.is_empty() {
                super::skeleton_rows(5).into_any_element()
            } else {
                super::EmptyState::new(
                    gpui_kit::component::IconName::BookOpen,
                    tr(
                        lang,
                        if view.filters.active(Page::Rules) {
                            "filters.empty"
                        } else {
                            "rules.empty.title"
                        },
                    ),
                    tr(
                        lang,
                        if view.filters.active(Page::Rules) {
                            "filters.empty.desc"
                        } else {
                            "rules.empty.desc"
                        },
                    ),
                )
                .into_any_element()
            }
        } else {
            div()
                .debug_selector(|| "rule-list".into())
                .relative()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .bg(cx.theme().group_box)
                .border_1()
                .border_color(cx.theme().border)
                .rounded(px(metrics::PANEL_RADIUS))
                .shadow(appearance::panel_shadows(cx))
                .child(list)
                .child(Scrollbar::vertical(&view.rule_scroll))
                .into_any_element()
        })
        .into_any_element()
}

fn toolbar(view: &MainView, cx: &mut Context<MainView>) -> impl IntoElement {
    h_flex()
        .debug_selector(|| "rules-filters".into())
        .gap_2()
        .h_8()
        .child(filters::search(&view.filters.rule_search, "rules-search"))
        .child(filters::choice(
            view,
            Choice {
                id: "rules-type",
                label: "rules.column.type",
                page: Page::Rules,
                selected: view.filters.rules.kind.clone(),
                options: view.rule_layout.kind_options.clone(),
                set: |v, value| v.filters.rules.kind = value,
            },
            cx,
        ))
        .child(filters::choice(
            view,
            Choice {
                id: "rules-target",
                label: "rules.column.target",
                page: Page::Rules,
                selected: view.filters.rules.target.clone(),
                options: view.rule_layout.target_options.clone(),
                set: |v, value| v.filters.rules.target = value,
            },
            cx,
        ))
        .child(filters::clear_button(view, Page::Rules, cx))
}
