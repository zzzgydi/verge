mod catalog;

use super::components::{PageHeader, full_bleed_topbar};
use super::filters;
use crate::appearance::{self, metrics};
use crate::domain::{ProviderKind, ProviderSummary, RuleEntry, TAILSCALE_PROXY};
use crate::i18n::{self, Lang, tr};
use crate::tap::TAP_PROXY_NAME;
use crate::ui::{CoreStatus, Page, UiAction, UiState};
use crate::view::MainView;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
    StyledExt as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    notification::Notification,
    scroll::Scrollbar,
    tooltip::Tooltip,
    v_flex, v_virtual_list,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::{borrow::Cow, collections::HashSet, rc::Rc};

const RULE_ROW_HEIGHT: f32 = 38.;
const PROVIDER_ROW_HEIGHT: f32 = 48.;
const SPECTRUM_BAR_HEIGHT: f32 = 8.;
const SPECTRUM_SEGMENT_JOINT_RADIUS: f32 = 1.;
const RULE_LIST_BOTTOM_PAD: f32 = 12.;
const RULES_SEARCH_WIDTH: f32 = 140.;
const PROVIDERS_SEARCH_WIDTH: f32 = 196.;
const RULES_KIND_FILTER_WIDTH: f32 = 118.;
const RULES_TARGET_FILTER_WIDTH: f32 = 144.;
const SPECTRUM_MIN_WIDTH: f32 = 148.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum RulesTab {
    #[default]
    Rules,
    RuleSets,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum RuleSetOriginFilter {
    #[default]
    All,
    Builtin,
    Custom,
}

impl RuleSetOriginFilter {
    const ALL: [Self; 3] = [Self::All, Self::Builtin, Self::Custom];

    fn debug_id(self) -> &'static str {
        match self {
            Self::All => "rules-origin-all",
            Self::Builtin => "rules-origin-builtin",
            Self::Custom => "rules-origin-custom",
        }
    }

    fn label_key(self) -> &'static str {
        match self {
            Self::All => "rules.ruleset.filter.all",
            Self::Builtin => "rules.ruleset.filter.builtin",
            Self::Custom => "rules.ruleset.filter.custom",
        }
    }

    fn matches(self, builtin: bool) -> bool {
        match self {
            Self::All => true,
            Self::Builtin => builtin,
            Self::Custom => !builtin,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum TargetCategory {
    Proxy,
    Direct,
    Tailscale,
    Tap,
    Reject,
    Pass,
}

impl TargetCategory {
    const ALL: [Self; 6] = [
        Self::Proxy,
        Self::Direct,
        Self::Tailscale,
        Self::Tap,
        Self::Reject,
        Self::Pass,
    ];

    fn key(self) -> &'static str {
        match self {
            Self::Proxy => "proxy",
            Self::Direct => "direct",
            Self::Tailscale => "tailscale",
            Self::Tap => "tap",
            Self::Reject => "reject",
            Self::Pass => "pass",
        }
    }

    fn label_key(self) -> &'static str {
        match self {
            Self::Proxy => "rules.spectrum.proxy",
            Self::Direct => "rules.spectrum.direct",
            Self::Tailscale => "rules.spectrum.tailscale",
            Self::Tap => "rules.spectrum.tap",
            Self::Reject => "rules.spectrum.reject",
            Self::Pass => "rules.spectrum.pass",
        }
    }

    fn color(self, cx: &App) -> Hsla {
        match self {
            Self::Proxy => cx.theme().primary,
            Self::Direct => cx.theme().success,
            Self::Tailscale => cx.theme().chart_2,
            Self::Tap => Hsla::from(rgb(if cx.theme().is_dark() {
                0xfb923c
            } else {
                0xc2410c
            })),
            Self::Reject => cx.theme().danger,
            Self::Pass => cx.theme().warning,
        }
    }
}

fn classify_target(proxy: &str) -> TargetCategory {
    if proxy.eq_ignore_ascii_case("DIRECT") {
        TargetCategory::Direct
    } else if proxy.eq_ignore_ascii_case("REJECT")
        || proxy.eq_ignore_ascii_case("REJECT-DROP")
        || proxy.eq_ignore_ascii_case("REJECT-NO-DROP")
    {
        TargetCategory::Reject
    } else if proxy.eq_ignore_ascii_case("PASS") {
        TargetCategory::Pass
    } else if proxy == TAILSCALE_PROXY || filters::contains_ignore_case(proxy, "tailscale") {
        TargetCategory::Tailscale
    } else if proxy.eq_ignore_ascii_case(TAP_PROXY_NAME) {
        TargetCategory::Tap
    } else {
        TargetCategory::Proxy
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SegmentRadii {
    start: f32,
    end: f32,
    min_extent: f32,
}

fn horizontal_segment_radii(index: usize, count: usize, bar_radius: f32) -> SegmentRadii {
    let is_first = index == 0;
    let is_last = index + 1 == count;
    let joint = SPECTRUM_SEGMENT_JOINT_RADIUS.min(bar_radius);
    let endcap_min = bar_radius * 2.0;
    match (is_first, is_last) {
        (true, true) => SegmentRadii {
            start: bar_radius,
            end: bar_radius,
            min_extent: endcap_min,
        },
        (true, false) => SegmentRadii {
            start: bar_radius,
            end: joint,
            min_extent: endcap_min,
        },
        (false, true) => SegmentRadii {
            start: joint,
            end: bar_radius,
            min_extent: endcap_min,
        },
        (false, false) => SegmentRadii {
            start: joint,
            end: joint,
            min_extent: 6.0,
        },
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SpectrumSegment {
    category: TargetCategory,
    count: usize,
    single_target: Option<String>,
}

fn compute_spectrum(rules: &[RuleEntry]) -> Vec<SpectrumSegment> {
    if rules.is_empty() {
        return Vec::new();
    }
    #[derive(Clone, Copy)]
    enum BucketTarget<'a> {
        Empty,
        Single(&'a str),
        Multiple,
    }
    let mut counts = [0usize; 6];
    let mut targets = [BucketTarget::Empty; 6];

    for rule in rules {
        let bucket = match classify_target(&rule.proxy) {
            TargetCategory::Proxy => 0,
            TargetCategory::Direct => 1,
            TargetCategory::Tailscale => 2,
            TargetCategory::Tap => 3,
            TargetCategory::Reject => 4,
            TargetCategory::Pass => 5,
        };
        counts[bucket] += 1;
        targets[bucket] = match targets[bucket] {
            BucketTarget::Empty => BucketTarget::Single(rule.proxy.as_str()),
            BucketTarget::Single(existing) if existing == rule.proxy.as_str() => {
                BucketTarget::Single(existing)
            }
            _ => BucketTarget::Multiple,
        };
    }

    TargetCategory::ALL
        .into_iter()
        .enumerate()
        .filter_map(|(bucket, category)| {
            let count = counts[bucket];
            if count == 0 {
                return None;
            }
            let single_target = match targets[bucket] {
                BucketTarget::Single(target) => Some(target.to_owned()),
                BucketTarget::Empty | BucketTarget::Multiple => None,
            };
            Some(SpectrumSegment {
                category,
                count,
                single_target,
            })
        })
        .collect()
}

fn matches_provider_query(provider: &ProviderSummary, query: &str) -> bool {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return true;
    }
    trimmed.split_whitespace().all(|term| {
        let lower = term.to_lowercase();
        filters::contains_ignore_case(&provider.name, &lower)
            || filters::contains_ignore_case(&provider.vehicle, &lower)
    })
}

fn is_provider_updatable(provider: &ProviderSummary) -> bool {
    provider.is_updatable()
}

pub(super) fn provider_updated_label(lang: Lang, provider: &ProviderSummary) -> String {
    if is_provider_updatable(provider) {
        crate::format::provider_updated_at(lang, &provider.updated_at)
    } else {
        tr(lang, "rules.provider.bundled").into()
    }
}

fn unmatched_provider_count(state: &UiState) -> usize {
    if state.rule_sets.is_empty() {
        return state.providers.len();
    }
    let ids: HashSet<&str> = state.rule_sets.iter().map(|rs| rs.id.as_str()).collect();
    state
        .providers
        .iter()
        .filter(|provider| {
            !(provider.kind == ProviderKind::Rule && ids.contains(provider.name.as_str()))
        })
        .count()
}

fn catalog_fingerprint(state: &UiState) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    std::mem::discriminant(&state.core_status).hash(&mut hasher);
    state.rule_sets.len().hash(&mut hasher);
    for rs in &state.rule_sets {
        rs.id.hash(&mut hasher);
        rs.name.hash(&mut hasher);
        rs.category.hash(&mut hasher);
        rs.source.hash(&mut hasher);
        rs.behavior.hash(&mut hasher);
        rs.format.hash(&mut hasher);
        rs.url.hash(&mut hasher);
        rs.path.hash(&mut hasher);
        rs.payload.hash(&mut hasher);
        rs.interval.hash(&mut hasher);
        rs.builtin.hash(&mut hasher);
    }
    state.rule_set_references.len().hash(&mut hasher);
    for (id, refs) in &state.rule_set_references {
        id.hash(&mut hasher);
        refs.hash(&mut hasher);
    }
    state.providers.len().hash(&mut hasher);
    for provider in &state.providers {
        provider.name.hash(&mut hasher);
        provider.kind.hash(&mut hasher);
        provider.vehicle.hash(&mut hasher);
        provider.updated_at.hash(&mut hasher);
        provider.item_count.hash(&mut hasher);
    }
    hasher.finish()
}

#[derive(Clone, Copy)]
enum RuleRow {
    Rule(usize),
    RuleSet(usize),
    Provider(usize),
}

impl RuleRow {
    fn height(self) -> Pixels {
        px(match self {
            Self::Rule(_) => RULE_ROW_HEIGHT,
            Self::RuleSet(_) => catalog::RULESET_ROW_HEIGHT,
            Self::Provider(_) => PROVIDER_ROW_HEIGHT,
        })
    }
}

type RuleLayoutKey = (
    u64,
    usize,
    u64,
    filters::RuleFilter,
    RulesTab,
    Option<TargetCategory>,
    RuleSetOriginFilter,
);

#[derive(Default)]
pub struct RuleLayout {
    key: Option<RuleLayoutKey>,
    choices_key: Option<(u64, usize)>,
    active_tab: RulesTab,
    category_filter: Option<TargetCategory>,
    origin_filter: RuleSetOriginFilter,
    pending_dialog: Option<(u64, WeakEntity<catalog::DialogSubmission>)>,
    rows: Rc<Vec<RuleRow>>,
    sizes: Rc<Vec<Size<Pixels>>>,
    kind_options: Vec<(String, String)>,
    target_options: Vec<(String, String)>,
    spectrum: Vec<SpectrumSegment>,
}

impl RuleLayout {
    fn sync(&mut self, state: &UiState, filter: &filters::RuleFilter) {
        let choices_key = (state.rules_revision, state.rules.len());
        if self.choices_key != Some(choices_key) {
            self.kind_options =
                filters::choices(state.rules.iter().map(|r| Cow::Borrowed(r.kind.as_str())));
            self.target_options =
                filters::choices(state.rules.iter().map(|r| Cow::Borrowed(r.proxy.as_str())));
            self.spectrum = compute_spectrum(&state.rules);
            if let Some(active_cat) = self.category_filter
                && !self
                    .spectrum
                    .iter()
                    .any(|segment| segment.category == active_cat)
            {
                self.category_filter = None;
            }
            self.choices_key = Some(choices_key);
        }
        let catalog_fp = if self.active_tab == RulesTab::RuleSets {
            catalog_fingerprint(state)
        } else {
            state.providers.len() as u64
        };
        let key = (
            state.rules_revision,
            state.rules.len(),
            catalog_fp,
            filter.clone(),
            self.active_tab,
            self.category_filter,
            self.origin_filter,
        );
        if self.key.as_ref() == Some(&key) {
            return;
        }
        let rows: Vec<RuleRow> = match self.active_tab {
            RulesTab::Rules => {
                let prepared = filter.prepare();
                let category_filter = self.category_filter;
                state
                    .rules
                    .iter()
                    .enumerate()
                    .filter(|(_, rule)| {
                        prepared.matches(rule)
                            && category_filter
                                .is_none_or(|category| classify_target(&rule.proxy) == category)
                    })
                    .map(|(ix, _)| RuleRow::Rule(ix))
                    .collect()
            }
            RulesTab::RuleSets => {
                let mut rows: Vec<RuleRow> = state
                    .rule_sets
                    .iter()
                    .enumerate()
                    .filter(|(_, rs)| {
                        self.origin_filter.matches(rs.builtin)
                            && catalog::matches_rule_set_query(
                                rs,
                                state
                                    .rule_set_references
                                    .get(&rs.id)
                                    .map_or(&[], Vec::as_slice),
                                &filter.query,
                            )
                    })
                    .map(|(ix, _)| RuleRow::RuleSet(ix))
                    .collect();
                if self.origin_filter == RuleSetOriginFilter::All {
                    let rule_set_ids: HashSet<&str> =
                        state.rule_sets.iter().map(|rs| rs.id.as_str()).collect();
                    rows.extend(
                        state
                            .providers
                            .iter()
                            .enumerate()
                            .filter(|(_, provider)| {
                                !(provider.kind == ProviderKind::Rule
                                    && rule_set_ids.contains(provider.name.as_str()))
                                    && matches_provider_query(provider, &filter.query)
                            })
                            .map(|(ix, _)| RuleRow::Provider(ix)),
                    );
                }
                rows
            }
        };
        self.sizes = Rc::new(rows.iter().map(|row| size(px(0.), row.height())).collect());
        self.rows = Rc::new(rows);
        self.key = Some(key);
    }
}

fn is_segment_active(view: &MainView, category: TargetCategory) -> bool {
    if let Some(active_cat) = view.rule_layout.category_filter {
        active_cat == category
    } else if let Some(target) = view.filters.rules.target.as_deref() {
        classify_target(target) == category
    } else {
        false
    }
}

fn toggle_spectrum_segment(
    view: &mut MainView,
    category: TargetCategory,
    single_target: Option<String>,
    cx: &mut Context<MainView>,
) {
    if is_segment_active(view, category) {
        view.filters.rules.target = None;
        view.rule_layout.category_filter = None;
    } else if let Some(exact) = single_target {
        view.filters.rules.target = Some(exact);
        view.rule_layout.category_filter = None;
    } else {
        view.filters.rules.target = None;
        view.rule_layout.category_filter = Some(category);
    }
    view.rule_scroll.set_offset(point(px(0.), px(0.)));
    cx.notify();
}

fn percent(count: usize, total: usize) -> usize {
    (count * 100 + total / 2).checked_div(total).unwrap_or(0)
}

fn segment_tooltip(lang: Lang, segment: &SpectrumSegment, total: usize) -> String {
    let label = tr(lang, segment.category.label_key());
    let pct = percent(segment.count, total);
    format!("{label} · {} ({pct}%)", segment.count)
}

pub fn render(view: &mut MainView, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let dark = cx.theme().is_dark();
    let hairline = cx.theme().border.opacity(if dark { 0.85 } else { 0.9 });
    let refreshing = view.is_pending(&["rules", "providers", "rule_sets"]);
    view.rule_layout.sync(&view.state, &view.filters.rules);
    let active_tab = view.rule_layout.active_tab;
    let rows = view.rule_layout.rows.clone();
    let empty = rows.is_empty();
    let sizes = view.rule_layout.sizes.clone();
    let show_spectrum = active_tab == RulesTab::Rules && !view.rule_layout.spectrum.is_empty();

    let list = v_virtual_list(
        cx.entity(),
        "rule-list",
        sizes,
        move |this, range, _, cx| {
            range
                .filter_map(|ix| {
                    let row = *rows.get(ix)?;
                    Some(match row {
                        RuleRow::Rule(rule_ix) => {
                            let rule = this.state.rules.get(rule_ix)?;
                            render_rule_row(rule_ix, rule, lang, cx)
                        }
                        RuleRow::RuleSet(ruleset_ix) => {
                            let rule_set = this.state.rule_sets.get(ruleset_ix)?;
                            let runtime = catalog::resolve_runtime_provider(
                                this.state.core_status,
                                &this.state.providers,
                                &rule_set.id,
                            );
                            let references = this
                                .state
                                .rule_set_references
                                .get(&rule_set.id)
                                .map_or(&[][..], Vec::as_slice);
                            let updating = this.is_pending(&["provider_write"])
                                || this.has_pending_provider_updates();
                            catalog::render_rule_set_row(
                                catalog::RuleSetRowContext {
                                    index: ruleset_ix,
                                    rule_set,
                                    runtime,
                                    references,
                                    core_status: this.state.core_status,
                                    updating,
                                    disconnected: this.state.connection_notice.is_some(),
                                    lang,
                                },
                                cx,
                            )
                        }
                        RuleRow::Provider(provider_ix) => {
                            let updating = this.is_pending(&["provider_write"])
                                || this.has_pending_provider_updates();
                            let core_running = this.state.core_status == CoreStatus::Running;
                            let disabled =
                                updating || this.state.connection_notice.is_some() || !core_running;
                            let provider = this.state.providers.get(provider_ix)?;
                            render_provider_row(
                                provider_ix,
                                provider,
                                core_running,
                                updating,
                                disabled,
                                lang,
                                cx,
                            )
                        }
                    })
                })
                .collect()
        },
    )
    .track_scroll(&view.rule_scroll);

    let body = if empty {
        render_empty_or_loading(view, active_tab, refreshing, lang, cx)
    } else {
        div()
            .debug_selector(|| "rule-list".into())
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(div().size_full().pb(px(RULE_LIST_BOTTOM_PAD)).child(list))
            .child(Scrollbar::vertical(&view.rule_scroll))
            .into_any_element()
    };

    let mut page = v_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(render_topbar(view, hairline, refreshing, cx))
        .child(render_rules_toolbar_band(
            view,
            active_tab,
            show_spectrum,
            hairline,
            cx,
        ));
    if !empty {
        page = page.child(render_column_header(active_tab, hairline, lang, cx));
    }
    page.child(body).into_any_element()
}

fn render_topbar(
    view: &MainView,
    hairline: Hsla,
    refreshing: bool,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    const TABS: [RulesTab; 2] = [RulesTab::Rules, RulesTab::RuleSets];
    let lang = view.lang();
    let current = view.rule_layout.active_tab;
    let is_rules_tab = current == RulesTab::Rules;
    let total_rules = view.state.rules.len();
    let total_rule_sets = view.state.rule_sets.len();
    let total_catalog = total_rule_sets + unmatched_provider_count(&view.state);
    let total_providers = view.state.providers.len();
    let core_running = view.state.core_status == CoreStatus::Running;

    let tabs = h_flex()
        .id("rules-tab-group")
        .debug_selector(|| "rules-tab-group".into())
        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(8.))
        .bg(cx.theme().muted)
        .border_1()
        .border_color(cx.theme().border)
        .font_features(appearance::tabular_nums())
        .children(TABS.map(|tab| {
            let active = current == tab;
            let (id, label) = match tab {
                RulesTab::Rules => (
                    "rules-tab-rules",
                    format!("{} ({total_rules})", tr(lang, "rules.tab.rules")),
                ),
                RulesTab::RuleSets => (
                    "rules-tab-providers",
                    format!("{} ({total_catalog})", tr(lang, "rules.tab.providers")),
                ),
            };
            Button::new(id)
                .debug_selector(move || id.into())
                .ghost()
                .cursor_pointer()
                .xsmall()
                .label(label)
                .h_full()
                .px_2p5()
                .rounded(px(6.))
                .border_1()
                .border_color(transparent_black())
                .selected(active)
                .when(active, |button| {
                    button
                        .bg(cx.theme().group_box)
                        .text_color(cx.theme().accent_foreground)
                        .border_color(cx.theme().list_active_border.opacity(0.75))
                        .shadow(appearance::elevated_pill_shadows(cx))
                        .font_medium()
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.rule_layout.active_tab != tab {
                        this.rule_layout.active_tab = tab;
                        this.rule_scroll.set_offset(point(px(0.), px(0.)));
                        if tab == RulesTab::RuleSets && this.state.connection_notice.is_none() {
                            this.dispatch(UiAction::ListRuleSets, cx);
                        }
                        cx.notify();
                    }
                }))
        }));

    let title_suffix = h_flex()
        .debug_selector(|| "rules-tab-band".into())
        .items_center()
        .gap_2()
        .child(tabs);

    let refresh_btn = crate::kubai_icons::attach_kubai_button_icon(
        Button::new("refresh-rules")
            .debug_selector(|| "refresh-rules".into())
            .accessibility_label(tr(lang, "common.refresh"))
            .tooltip(tr(lang, "common.refresh"))
            .small()
            .w(px(metrics::TOOLBAR_CONTROL_HEIGHT))
            .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
            .ghost()
            .on_click(cx.listener(|this, _, _, cx| {
                if this.rule_layout.active_tab == RulesTab::RuleSets {
                    this.dispatch(UiAction::ListRuleSets, cx);
                }
                this.dispatch(UiAction::RefreshRules, cx);
            })),
        view.kubai_icons.clone(),
        crate::kubai_icons::KubaiIconSlot::Toolbar(
            crate::kubai_icons::ToolbarIconSlot::RulesRefresh,
        ),
        crate::kubai_icons::KubaiLineIcon::RotateCw,
        px(14.),
        None,
        false,
        refreshing,
    );

    let mut header = PageHeader::new(tr(lang, "rules.title")).title_suffix(title_suffix);
    if !is_rules_tab {
        if total_rule_sets > 0 {
            let loaded_count = if core_running {
                view.state
                    .rule_sets
                    .iter()
                    .filter(|rs| {
                        catalog::resolve_runtime_provider(
                            view.state.core_status,
                            &view.state.providers,
                            &rs.id,
                        )
                        .is_some()
                    })
                    .count()
            } else {
                0
            };
            let summary = i18n::fmt(
                lang,
                "rules.ruleset.loaded_summary",
                &[
                    ("loaded", &loaded_count.to_string()),
                    ("total", &total_rule_sets.to_string()),
                ],
            );
            header = header.child(
                div()
                    .text_xs()
                    .font_features(appearance::tabular_nums())
                    .text_color(cx.theme().muted_foreground)
                    .child(summary),
            );
        } else if total_providers > 0 {
            let rule_providers = view
                .state
                .providers
                .iter()
                .filter(|provider| provider.kind == ProviderKind::Rule)
                .count();
            let proxy_providers = total_providers.saturating_sub(rule_providers);
            let summary = i18n::fmt(
                lang,
                "rules.provider.summary",
                &[
                    ("rules", &rule_providers.to_string()),
                    ("proxies", &proxy_providers.to_string()),
                ],
            );
            header = header.child(
                div()
                    .text_xs()
                    .font_features(appearance::tabular_nums())
                    .text_color(cx.theme().muted_foreground)
                    .child(summary),
            );
        }
    }
    header = header.child(refresh_btn);
    if is_rules_tab {
        let route_probe_btn = Button::new("rules-route-probe")
            .debug_selector(|| "rules-route-probe".into())
            .small()
            .cursor_pointer()
            .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
            .px_2p5()
            .text_size(px(12.))
            .outline()
            .icon(Icon::new(IconName::Search).size(px(13.)))
            .label(tr(lang, "rules.route_probe"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.open_route_probe_page(cx);
            }));
        header = header.child(route_probe_btn);
    } else {
        if total_catalog > 0 {
            let updatable_count = if core_running {
                view.state
                    .providers
                    .iter()
                    .filter(|provider| is_provider_updatable(provider))
                    .count()
            } else {
                0
            };
            let updating =
                view.is_pending(&["provider_write"]) || view.has_pending_provider_updates();
            let update_all_disabled = !core_running
                || updatable_count == 0
                || updating
                || view.state.connection_notice.is_some();
            let disabled_hint = if !core_running {
                Some(tr(lang, "rules.ruleset.core_offline_hint"))
            } else if total_providers == 0 {
                Some(tr(lang, "rules.ruleset.none_loaded_hint"))
            } else if updatable_count == 0 {
                Some(tr(lang, "rules.update_all_bundled_hint"))
            } else {
                None
            };
            let update_all_btn = Button::new("update-all-providers")
                .debug_selector(|| "update-all-providers".into())
                .small()
                .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                .px_2p5()
                .text_size(px(12.))
                .outline()
                .label(tr(lang, "rules.update_all"))
                .loading(updating && core_running && updatable_count > 0)
                .disabled(update_all_disabled)
                .when(!update_all_disabled, |button| button.cursor_pointer())
                .when_some(disabled_hint, |button, hint| button.tooltip(hint))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.update_all_providers(cx);
                }));
            header = header.child(update_all_btn);
        }

        let disconnected = view.state.connection_notice.is_some();
        let add_btn = Button::new("add-rule-set")
            .debug_selector(|| "add-rule-set".into())
            .small()
            .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
            .px_2p5()
            .text_size(px(12.))
            .primary()
            .icon(Icon::new(IconName::Plus).size(px(13.)))
            .label(tr(lang, "rules.ruleset.add"))
            .disabled(disconnected)
            .when(!disconnected, |button| button.cursor_pointer())
            .on_click(cx.listener(|this, _, window, cx| {
                catalog::open_rule_set_editor_dialog(this, None, window, cx);
            }));
        header = header.child(add_btn);
    }

    full_bleed_topbar("rules-topbar", hairline).child(header)
}

struct RuleChoiceSpec {
    id: &'static str,
    label_key: &'static str,
    width: f32,
    selected: Option<String>,
    fallback_display: Option<String>,
    options: Vec<(String, String)>,
    set: fn(&mut MainView, Option<String>),
}

fn render_rule_choice(
    lang: Lang,
    mut spec: RuleChoiceSpec,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    if let Some(selected) = &spec.selected
        && !spec.options.iter().any(|(value, _)| value == selected)
    {
        spec.options.push((selected.clone(), selected.clone()));
    }
    let value = if let Some(selected) = &spec.selected {
        spec.options
            .iter()
            .find(|(key, _)| key == selected)
            .map_or(selected.as_str(), |(_, text)| text.as_str())
    } else if let Some(fallback) = spec.fallback_display.as_deref() {
        fallback
    } else {
        tr(lang, "filters.all")
    };
    let label = format!("{}: {value}", tr(lang, spec.label_key));
    let entity = cx.entity().downgrade();
    let id = spec.id;
    let set = spec.set;
    let all_checked = spec.selected.is_none() && spec.fallback_display.is_none();
    let selected = spec.selected;
    let fallback_display = spec.fallback_display;
    let options = spec.options;
    Button::new(id)
        .debug_selector(move || id.into())
        .small()
        .cursor_pointer()
        .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
        .w(px(spec.width))
        .flex_shrink_0()
        .outline()
        .dropdown_caret(true)
        .tooltip(label.clone())
        .label(label)
        .dropdown_menu(move |menu, _, _| {
            let mut menu = menu.scrollable(true).max_h(px(300.)).item(
                PopupMenuItem::new(tr(lang, "filters.all"))
                    .checked(all_checked)
                    .on_click({
                        let entity = entity.clone();
                        move |_, _, cx| {
                            let _ = entity.update(cx, |view, cx| {
                                set(view, None);
                                view.rule_scroll.set_offset(point(px(0.), px(0.)));
                                cx.notify();
                            });
                        }
                    }),
            );
            if selected.is_none()
                && let Some(active_category) = &fallback_display
            {
                menu = menu
                    .item(PopupMenuItem::new(active_category.clone()).checked(true))
                    .separator();
            }
            options.iter().fold(menu, |menu, (value, text)| {
                let checked = selected.as_deref() == Some(value.as_str());
                let value = value.clone();
                let entity = entity.clone();
                menu.item(PopupMenuItem::new(text.clone()).checked(checked).on_click(
                    move |_, _, cx| {
                        let _ = entity.update(cx, |view, cx| {
                            set(view, Some(value.clone()));
                            view.rule_scroll.set_offset(point(px(0.), px(0.)));
                            cx.notify();
                        });
                    },
                ))
            })
        })
}

fn render_rules_toolbar_band(
    view: &MainView,
    active_tab: RulesTab,
    show_spectrum: bool,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    let lang = view.lang();
    let is_rules_tab = active_tab == RulesTab::Rules;

    let search_width = if is_rules_tab && show_spectrum {
        RULES_SEARCH_WIDTH
    } else {
        PROVIDERS_SEARCH_WIDTH
    };

    let mut filter_controls = h_flex().flex_wrap().items_center().gap_2().child(
        h_flex()
            .w(px(search_width))
            .flex_shrink_0()
            .child(filters::search(&view.filters.rule_search, "rules-search")),
    );
    if is_rules_tab {
        let target_fallback = view
            .rule_layout
            .category_filter
            .map(|category| tr(lang, category.label_key()).to_owned());
        filter_controls = filter_controls
            .child(render_rule_choice(
                lang,
                RuleChoiceSpec {
                    id: "rules-kind-filter",
                    label_key: "rules.column.type",
                    width: RULES_KIND_FILTER_WIDTH,
                    selected: view.filters.rules.kind.clone(),
                    fallback_display: None,
                    options: view.rule_layout.kind_options.clone(),
                    set: |v, value| v.filters.rules.kind = value,
                },
                cx,
            ))
            .child(render_rule_choice(
                lang,
                RuleChoiceSpec {
                    id: "rules-target-filter",
                    label_key: "rules.column.target",
                    width: RULES_TARGET_FILTER_WIDTH,
                    selected: view.filters.rules.target.clone(),
                    fallback_display: target_fallback,
                    options: view.rule_layout.target_options.clone(),
                    set: |v, value| {
                        v.filters.rules.target = value;
                        v.rule_layout.category_filter = None;
                    },
                },
                cx,
            ));
    } else if !view.state.rule_sets.is_empty() {
        let current_origin = view.rule_layout.origin_filter;
        let origin_pills = h_flex()
            .id("rules-origin-filter")
            .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
            .p(px(2.))
            .gap(px(2.))
            .rounded(px(8.))
            .bg(cx.theme().muted)
            .border_1()
            .border_color(cx.theme().border)
            .children(RuleSetOriginFilter::ALL.map(|origin| {
                let active = current_origin == origin;
                let id = origin.debug_id();
                Button::new(id)
                    .debug_selector(move || id.into())
                    .ghost()
                    .cursor_pointer()
                    .xsmall()
                    .label(tr(lang, origin.label_key()))
                    .h_full()
                    .px_2()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(transparent_black())
                    .selected(active)
                    .when(active, |button| {
                        button
                            .bg(cx.theme().group_box)
                            .text_color(cx.theme().accent_foreground)
                            .border_color(cx.theme().list_active_border.opacity(0.75))
                            .font_medium()
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.rule_layout.origin_filter != origin {
                            this.rule_layout.origin_filter = origin;
                            this.rule_scroll.set_offset(point(px(0.), px(0.)));
                            cx.notify();
                        }
                    }))
            }));
        filter_controls = filter_controls.child(origin_pills);
    }

    let mut band = h_flex()
        .debug_selector(|| "rules-toolbar-band".into())
        .w_full()
        .flex_shrink_0()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_x(px(12.))
        .gap_y(px(8.))
        .px(px(metrics::PAGE_INSET))
        .py(px(10.))
        .border_b_1()
        .border_color(hairline)
        .child(filter_controls);

    if show_spectrum {
        band = band.child(render_spectrum_inline(view, cx));
    } else if !is_rules_tab
        && view.state.core_status != CoreStatus::Running
        && !view.state.rule_sets.is_empty()
    {
        band = band.child(
            div()
                .debug_selector(|| "rules-core-offline-hint".into())
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(tr(lang, "rules.ruleset.core_offline_banner")),
        );
    }
    band
}

fn render_spectrum_inline(view: &MainView, cx: &mut Context<MainView>) -> impl IntoElement {
    let lang = view.lang();
    let dark = cx.theme().is_dark();
    let total_rules = view.state.rules.len();
    let segments = view.rule_layout.spectrum.clone();
    let seg_count = segments.len();
    let has_target_filter =
        view.rule_layout.category_filter.is_some() || view.filters.rules.target.is_some();
    let bar_radius = SPECTRUM_BAR_HEIGHT / 2.0;

    let legend_items: Vec<_> = segments
        .iter()
        .enumerate()
        .map(|(index, segment)| {
            let category = segment.category;
            let color = category.color(cx);
            let active = is_segment_active(view, category);
            let dimmed = has_target_filter && !active;
            let label = tr(lang, category.label_key());
            let tooltip = segment_tooltip(lang, segment, total_rules);
            let single_target = segment.single_target.clone();
            let seg_key = category.key();

            h_flex()
                .id(("rules-spectrum-legend", index))
                .debug_selector(move || format!("rules-spectrum-legend-{seg_key}"))
                .flex_shrink_0()
                .items_center()
                .gap(px(3.))
                .px(px(4.))
                .py(px(1.5))
                .rounded(px(5.))
                .border_1()
                .cursor_pointer()
                .role(Role::Button)
                .aria_label(tooltip.clone())
                .text_xs()
                .whitespace_nowrap()
                .font_features(appearance::tabular_nums())
                .when(active, |chip| {
                    chip.bg(color.opacity(if dark { 0.16 } else { 0.10 }))
                        .border_color(color.opacity(if dark { 0.45 } else { 0.35 }))
                        .text_color(color)
                        .font_medium()
                })
                .when(!active, |chip| {
                    chip.bg(transparent_black())
                        .border_color(transparent_black())
                        .text_color(if dimmed {
                            cx.theme().muted_foreground.opacity(0.6)
                        } else {
                            cx.theme().muted_foreground
                        })
                        .hover(|s| {
                            s.bg(cx.theme().list_hover)
                                .text_color(cx.theme().foreground)
                        })
                })
                .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    toggle_spectrum_segment(this, category, single_target.clone(), cx);
                }))
                .child(
                    div()
                        .size(px(6.))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(if dimmed { color.opacity(0.4) } else { color }),
                )
                .child(label)
                .when(active, |chip| {
                    chip.child(
                        div()
                            .debug_selector(move || {
                                format!("rules-spectrum-legend-count-{seg_key}")
                            })
                            .font_medium()
                            .text_color(color)
                            .child(segment.count.to_string()),
                    )
                })
        })
        .collect();

    let bar_segments: Vec<_> = segments
        .iter()
        .enumerate()
        .map(|(index, segment)| {
            let category = segment.category;
            let color = category.color(cx);
            let active = is_segment_active(view, category);
            let dimmed = has_target_filter && !active;
            let radii = horizontal_segment_radii(index, seg_count, bar_radius);
            let tooltip = segment_tooltip(lang, segment, total_rules);
            let single_target = segment.single_target.clone();
            let seg_key = category.key();
            let fill = if dimmed {
                linear_gradient(
                    90.,
                    linear_color_stop(color.opacity(if dark { 0.30 } else { 0.24 }), 0.),
                    linear_color_stop(color.opacity(if dark { 0.24 } else { 0.20 }), 1.),
                )
            } else {
                linear_gradient(
                    90.,
                    linear_color_stop(color, 0.),
                    linear_color_stop(color.opacity(if dark { 0.85 } else { 0.82 }), 1.),
                )
            };

            div()
                .id(("rules-spectrum-seg", index))
                .debug_selector(move || format!("rules-spectrum-segment-{seg_key}"))
                .h_full()
                .flex_grow(segment.count as f32)
                .min_w(px(radii.min_extent))
                .rounded_l(px(radii.start))
                .rounded_r(px(radii.end))
                .bg(fill)
                .cursor_pointer()
                .role(Role::Button)
                .aria_label(tooltip.clone())
                .when(dimmed, |seg| {
                    seg.hover(|s| s.bg(color.opacity(if dark { 0.65 } else { 0.55 })))
                })
                .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    toggle_spectrum_segment(this, category, single_target.clone(), cx);
                }))
        })
        .collect();

    v_flex()
        .debug_selector(|| "rules-spectrum-band".into())
        .flex_1()
        .min_w(px(SPECTRUM_MIN_WIDTH))
        .gap(px(5.))
        .child(
            h_flex()
                .debug_selector(|| "rules-spectrum-legend".into())
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap_x(px(2.))
                .gap_y(px(2.))
                .children(legend_items),
        )
        .child(
            h_flex()
                .debug_selector(|| "rules-spectrum-bar".into())
                .w_full()
                .h(px(SPECTRUM_BAR_HEIGHT))
                .rounded(px(bar_radius))
                .bg(cx.theme().muted)
                .gap(px(1.5))
                .children(bar_segments),
        )
}

fn render_column_header(
    active_tab: RulesTab,
    hairline: Hsla,
    lang: Lang,
    cx: &Context<MainView>,
) -> AnyElement {
    let base = h_flex()
        .w_full()
        .h(px(30.))
        .flex_shrink_0()
        .px(px(metrics::PAGE_INSET))
        .gap_3()
        .items_center()
        .bg(cx.theme().table_head)
        .border_b_1()
        .border_color(hairline)
        .text_xs()
        .font_medium()
        .text_color(cx.theme().muted_foreground);

    match active_tab {
        RulesTab::Rules => base
            .child(div().w(px(52.)).flex_shrink_0().child("#"))
            .child(
                div()
                    .w(px(148.))
                    .flex_shrink_0()
                    .child(tr(lang, "rules.column.type")),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(tr(lang, "rules.column.match")),
            )
            .child(
                div()
                    .w(px(160.))
                    .flex_shrink_0()
                    .child(tr(lang, "rules.column.target")),
            )
            .child(div().w(px(28.)).flex_shrink_0())
            .into_any_element(),
        RulesTab::RuleSets => h_flex()
            .w_full()
            .h(px(30.))
            .flex_shrink_0()
            .px(px(metrics::PAGE_INSET))
            .gap_2()
            .items_center()
            .bg(cx.theme().table_head)
            .border_b_1()
            .border_color(hairline)
            .text_xs()
            .font_medium()
            .text_color(cx.theme().muted_foreground)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(tr(lang, "rules.ruleset.column.name")),
            )
            .child(
                div()
                    .w(px(catalog::COL_SOURCE_WIDTH))
                    .flex_shrink_0()
                    .child(tr(lang, "rules.ruleset.column.source")),
            )
            .child(
                div()
                    .w(px(catalog::COL_STATUS_WIDTH))
                    .flex_shrink_0()
                    .child(tr(lang, "rules.ruleset.column.status")),
            )
            .child(
                div()
                    .w(px(catalog::COL_COUNT_WIDTH))
                    .flex_shrink_0()
                    .text_right()
                    .child(tr(lang, "rules.ruleset.column.count")),
            )
            .child(
                div()
                    .w(px(catalog::COL_UPDATED_WIDTH))
                    .flex_shrink_0()
                    .child(tr(lang, "rules.ruleset.column.updated")),
            )
            .child(
                div()
                    .w(px(catalog::COL_ACTIONS_WIDTH))
                    .flex_shrink_0()
                    .text_right()
                    .child(tr(lang, "rules.ruleset.column.actions")),
            )
            .into_any_element(),
    }
}

fn render_rule_row(
    rule_ix: usize,
    rule: &RuleEntry,
    lang: Lang,
    cx: &Context<MainView>,
) -> AnyElement {
    let dark = cx.theme().is_dark();
    let row_border = cx.theme().border.opacity(if dark { 0.45 } else { 0.55 });
    let order_label = format!("#{:03}", rule_ix + 1);
    let kind_tip = rule.kind.clone();
    let is_match_rule = rule.kind.eq_ignore_ascii_case("MATCH");
    let payload_display = if rule.size > 0 {
        format!("{} ({})", rule.payload, rule.size)
    } else if rule.payload.is_empty() {
        "—".into()
    } else {
        rule.payload.clone()
    };
    let payload_empty = rule.payload.is_empty() && rule.size == 0;
    let payload_tip = payload_display.clone();
    let target_tip = rule.proxy.clone();
    let target_color = classify_target(&rule.proxy).color(cx);
    let full_rule = format!("{}, {}, {}", rule.kind, rule.payload, rule.proxy);

    h_flex()
        .debug_selector(move || format!("rule-row-{rule_ix}"))
        .h(px(RULE_ROW_HEIGHT))
        .w_full()
        .px(px(metrics::PAGE_INSET))
        .gap_3()
        .items_center()
        .overflow_hidden()
        .text_sm()
        .border_b_1()
        .border_color(row_border)
        .hover(|row| row.bg(cx.theme().list_hover))
        .child(
            div()
                .w(px(52.))
                .flex_shrink_0()
                .text_xs()
                .font_family(cx.theme().mono_font_family.clone())
                .font_features(appearance::tabular_nums())
                .text_color(cx.theme().muted_foreground)
                .child(order_label),
        )
        .child(
            div()
                .id(("rule-kind", rule_ix))
                .tooltip(move |window, cx| Tooltip::new(kind_tip.clone()).build(window, cx))
                .w(px(148.))
                .flex_shrink_0()
                .overflow_hidden()
                .flex()
                .items_center()
                .child(rule_kind_badge(&rule.kind, is_match_rule, cx)),
        )
        .child(
            div()
                .id(("rule-payload", rule_ix))
                .tooltip(move |window, cx| Tooltip::new(payload_tip.clone()).build(window, cx))
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(cx.theme().mono_font_family.clone())
                .when(payload_empty, |el| {
                    el.text_color(cx.theme().muted_foreground)
                })
                .child(payload_display),
        )
        .child(
            div()
                .id(("rule-target", rule_ix))
                .tooltip(move |window, cx| Tooltip::new(target_tip.clone()).build(window, cx))
                .w(px(160.))
                .flex_shrink_0()
                .overflow_hidden()
                .flex()
                .items_center()
                .child(target_badge(&rule.proxy, target_color, cx)),
        )
        .child(
            Button::new(("copy-rule", rule_ix))
                .small()
                .ghost()
                .cursor_pointer()
                .w(px(28.))
                .h(px(28.))
                .icon(IconName::Copy)
                .tooltip(tr(lang, "common.copy"))
                .accessibility_label(format!("{}: {}", tr(lang, "common.copy"), full_rule))
                .on_click(move |_, window, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(full_rule.clone()));
                    window.push_notification(Notification::success(tr(lang, "common.copied")), cx);
                }),
        )
        .into_any_element()
}

fn render_provider_row(
    provider_ix: usize,
    provider: &ProviderSummary,
    core_running: bool,
    updating: bool,
    disabled: bool,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let dark = cx.theme().is_dark();
    let row_border = cx.theme().border.opacity(if dark { 0.45 } else { 0.55 });
    let name = provider.name.clone();
    let name_tip = name.clone();
    let kind = provider.kind;
    let (kind_label, kind_color) = match kind {
        ProviderKind::Rule => (tr(lang, "rules.provider_kind.rule"), cx.theme().primary),
        ProviderKind::Proxy => (tr(lang, "rules.provider_kind.proxy"), cx.theme().chart_2),
    };
    let vehicle = provider.vehicle.clone();
    let item_count = if core_running {
        provider.item_count.to_string()
    } else {
        "—".into()
    };
    let updatable = is_provider_updatable(provider);
    let updated = if core_running {
        provider_updated_label(lang, provider)
    } else {
        "—".into()
    };
    let (status_label, status_color) = if core_running {
        (tr(lang, "rules.ruleset.status.loaded"), cx.theme().success)
    } else {
        (
            tr(lang, "rules.ruleset.status.unloaded"),
            cx.theme().muted_foreground,
        )
    };

    h_flex()
        .debug_selector(move || format!("provider-row-{provider_ix}"))
        .h(px(PROVIDER_ROW_HEIGHT))
        .w_full()
        .px(px(metrics::PAGE_INSET))
        .gap_2()
        .items_center()
        .overflow_hidden()
        .text_sm()
        .border_b_1()
        .border_color(row_border)
        .hover(|row| row.bg(cx.theme().list_hover))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .id(("provider-name", provider_ix))
                        .tooltip(move |window, cx| Tooltip::new(name_tip.clone()).build(window, cx))
                        .min_w_0()
                        .truncate()
                        .font_medium()
                        .child(name.clone()),
                )
                .child(target_badge(kind_label, kind_color, cx)),
        )
        .child(
            div()
                .w(px(catalog::COL_SOURCE_WIDTH))
                .flex_shrink_0()
                .truncate()
                .text_xs()
                .font_family(cx.theme().mono_font_family.clone())
                .text_color(cx.theme().muted_foreground)
                .child(vehicle),
        )
        .child(
            div()
                .w(px(catalog::COL_STATUS_WIDTH))
                .flex_shrink_0()
                .flex()
                .items_center()
                .child(target_badge(status_label, status_color, cx)),
        )
        .child(
            div()
                .w(px(catalog::COL_COUNT_WIDTH))
                .flex_shrink_0()
                .text_right()
                .text_xs()
                .font_medium()
                .font_features(appearance::tabular_nums())
                .when(!core_running, |el| {
                    el.text_color(cx.theme().muted_foreground)
                })
                .child(item_count),
        )
        .child(
            div()
                .w(px(catalog::COL_UPDATED_WIDTH))
                .flex_shrink_0()
                .truncate()
                .text_xs()
                .font_features(appearance::tabular_nums())
                .text_color(cx.theme().muted_foreground)
                .child(updated),
        )
        .child(
            h_flex()
                .w(px(catalog::COL_ACTIONS_WIDTH))
                .flex_shrink_0()
                .justify_end()
                .child(
                    Button::new(format!("update-provider-{kind:?}-{name}"))
                        .label(tr(lang, "rules.update"))
                        .small()
                        .h(px(metrics::COMPACT_CONTROL))
                        .outline()
                        .loading(core_running && updatable && updating)
                        .disabled(!updatable || disabled)
                        .when(updatable && !disabled && !updating, |button| {
                            button.cursor_pointer()
                        })
                        .when(!updatable, |button| {
                            button.tooltip(tr(lang, "rules.provider.bundled_hint"))
                        })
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

fn rule_kind_badge(kind: &str, accented: bool, cx: &App) -> Div {
    let dark = cx.theme().is_dark();
    div()
        .max_w_full()
        .truncate()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(5.))
        .text_size(px(11.))
        .line_height(px(16.))
        .font_family(cx.theme().mono_font_family.clone())
        .font_medium()
        .border_1()
        .when(accented, |badge| {
            badge
                .bg(cx.theme().accent)
                .border_color(
                    cx.theme()
                        .list_active_border
                        .opacity(if dark { 0.55 } else { 0.75 }),
                )
                .text_color(cx.theme().accent_foreground)
        })
        .when(!accented, |badge| {
            badge
                .bg(cx.theme().muted.opacity(if dark { 0.85 } else { 0.7 }))
                .border_color(cx.theme().border.opacity(0.65))
                .text_color(cx.theme().muted_foreground)
        })
        .child(kind.to_owned())
}

pub(super) fn target_badge(label: &str, color: Hsla, cx: &App) -> Div {
    let dark = cx.theme().is_dark();
    h_flex()
        .max_w_full()
        .min_w_0()
        .items_center()
        .gap_1p5()
        .px(px(7.))
        .h(px(22.))
        .rounded(px(5.))
        .bg(color.opacity(if dark { 0.14 } else { 0.08 }))
        .border_1()
        .border_color(color.opacity(if dark { 0.32 } else { 0.22 }))
        .text_xs()
        .font_medium()
        .text_color(color)
        .child(div().size(px(5.)).flex_shrink_0().rounded_full().bg(color))
        .child(div().min_w_0().truncate().child(label.to_owned()))
}

fn render_empty_or_loading(
    view: &MainView,
    active_tab: RulesTab,
    refreshing: bool,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> AnyElement {
    match active_tab {
        RulesTab::Rules => {
            if refreshing && view.state.rules.is_empty() {
                return div()
                    .p(px(metrics::PAGE_INSET))
                    .child(super::skeleton_rows(6))
                    .into_any_element();
            }
            let filtered =
                view.filters.active(Page::Rules) || view.rule_layout.category_filter.is_some();
            let mut empty = super::EmptyState::new(
                IconName::BookOpen,
                tr(
                    lang,
                    if filtered {
                        "filters.empty"
                    } else {
                        "rules.empty.title"
                    },
                ),
                tr(
                    lang,
                    if filtered {
                        "filters.empty.desc"
                    } else {
                        "rules.empty.desc"
                    },
                ),
            );
            if filtered {
                empty = empty.action(
                    Button::new("empty-clear-rules-filter")
                        .small()
                        .outline()
                        .cursor_pointer()
                        .label(tr(lang, "filters.clear"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.rule_layout.category_filter = None;
                            filters::clear(this, Page::Rules, window, cx);
                        })),
                );
            }
            empty.into_any_element()
        }
        RulesTab::RuleSets => {
            if refreshing && view.state.rule_sets.is_empty() && view.state.providers.is_empty() {
                return div()
                    .p(px(metrics::PAGE_INSET))
                    .child(super::skeleton_rows(4))
                    .into_any_element();
            }
            let filtered = !view.filters.rules.query.trim().is_empty()
                || view.rule_layout.origin_filter != RuleSetOriginFilter::All;
            let mut empty = super::EmptyState::new(
                IconName::Globe,
                tr(
                    lang,
                    if filtered {
                        "filters.empty"
                    } else {
                        "rules.ruleset.empty.title"
                    },
                ),
                tr(
                    lang,
                    if filtered {
                        "filters.empty.desc"
                    } else {
                        "rules.ruleset.empty.desc"
                    },
                ),
            );
            if filtered {
                empty = empty.action(
                    Button::new("empty-clear-provider-filter")
                        .small()
                        .outline()
                        .cursor_pointer()
                        .label(tr(lang, "filters.clear"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.rule_layout.category_filter = None;
                            this.rule_layout.origin_filter = RuleSetOriginFilter::All;
                            filters::clear(this, Page::Rules, window, cx);
                        })),
                );
            } else if view.state.connection_notice.is_none() {
                empty = empty.action(
                    Button::new("empty-add-rule-set")
                        .small()
                        .primary()
                        .cursor_pointer()
                        .icon(IconName::Plus)
                        .label(tr(lang, "rules.ruleset.add"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            catalog::open_rule_set_editor_dialog(this, None, window, cx);
                        })),
                );
            }
            empty.into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn rule(kind: &str, payload: &str, proxy: &str) -> RuleEntry {
        RuleEntry {
            kind: kind.into(),
            payload: payload.into(),
            proxy: proxy.into(),
            size: 0,
        }
    }

    #[test]
    fn classifies_targets_and_aggregates_spectrum_segments() {
        let rules = vec![
            rule("DOMAIN-SUFFIX", "openai.com", "AI"),
            rule("DOMAIN-SUFFIX", "github.com", "Proxy"),
            rule("GEOIP", "CN", "DIRECT"),
            rule("DOMAIN-SUFFIX", "ts.net", TAILSCALE_PROXY),
            rule("DOMAIN-SUFFIX", "api.example.com", TAP_PROXY_NAME),
            rule("DOMAIN-SUFFIX", "ads.example", "REJECT"),
            rule("MATCH", "", "Proxy"),
        ];
        assert_eq!(classify_target(TAP_PROXY_NAME), TargetCategory::Tap);
        assert_eq!(classify_target("verge-tap"), TargetCategory::Tap);
        assert_eq!(classify_target("Tapestry"), TargetCategory::Proxy);

        let spectrum = compute_spectrum(&rules);
        assert_eq!(spectrum.len(), 5);
        assert_eq!(spectrum[0].category, TargetCategory::Proxy);
        assert_eq!(spectrum[0].count, 3);
        assert_eq!(spectrum[0].single_target, None);
        assert_eq!(
            segment_tooltip(Lang::ZhCn, &spectrum[0], rules.len()),
            format!("{} · 3 (43%)", tr(Lang::ZhCn, "rules.spectrum.proxy"))
        );
        assert!(
            !segment_tooltip(Lang::En, &spectrum[0], rules.len()).contains('—'),
            "spectrum tooltip must omit proxy group names"
        );

        assert_eq!(spectrum[1].category, TargetCategory::Direct);
        assert_eq!(spectrum[1].count, 1);
        assert_eq!(spectrum[1].single_target.as_deref(), Some("DIRECT"));

        assert_eq!(spectrum[2].category, TargetCategory::Tailscale);
        assert_eq!(spectrum[2].count, 1);
        assert_eq!(spectrum[2].single_target.as_deref(), Some(TAILSCALE_PROXY));

        assert_eq!(spectrum[3].category, TargetCategory::Tap);
        assert_eq!(spectrum[3].count, 1);
        assert_eq!(spectrum[3].single_target.as_deref(), Some(TAP_PROXY_NAME));
        assert_eq!(
            segment_tooltip(Lang::ZhCn, &spectrum[3], rules.len()),
            format!("{} · 1 (14%)", tr(Lang::ZhCn, "rules.spectrum.tap"))
        );
        assert_eq!(
            segment_tooltip(Lang::En, &spectrum[3], rules.len()),
            format!("{} · 1 (14%)", tr(Lang::En, "rules.spectrum.tap"))
        );

        assert_eq!(spectrum[4].category, TargetCategory::Reject);
        assert_eq!(spectrum[4].count, 1);
        assert_eq!(spectrum[4].single_target.as_deref(), Some("REJECT"));
    }

    #[test]
    fn spectrum_segment_radii_stay_concentric_without_overflow_clipping() {
        let radius = SPECTRUM_BAR_HEIGHT / 2.0;
        assert!(radius <= SPECTRUM_BAR_HEIGHT / 2.0);
        let sole = horizontal_segment_radii(0, 1, radius);
        assert_eq!(sole.start, radius);
        assert_eq!(sole.end, radius);
        assert_eq!(sole.min_extent, SPECTRUM_BAR_HEIGHT);

        let first = horizontal_segment_radii(0, 3, radius);
        let middle = horizontal_segment_radii(1, 3, radius);
        let last = horizontal_segment_radii(2, 3, radius);
        assert_eq!(first.start, radius);
        assert_eq!(first.end, SPECTRUM_SEGMENT_JOINT_RADIUS);
        assert_eq!(middle.start, SPECTRUM_SEGMENT_JOINT_RADIUS);
        assert_eq!(middle.end, SPECTRUM_SEGMENT_JOINT_RADIUS);
        assert_eq!(last.start, SPECTRUM_SEGMENT_JOINT_RADIUS);
        assert_eq!(last.end, radius);
    }

    #[test]
    fn provider_query_matches_name_and_vehicle_case_insensitively() {
        let provider = ProviderSummary {
            name: "Apple-CN".into(),
            kind: ProviderKind::Rule,
            vehicle: "HTTP".into(),
            updated_at: String::new(),
            item_count: 120,
        };
        assert!(matches_provider_query(&provider, ""));
        assert!(matches_provider_query(&provider, "apple http"));
        assert!(!matches_provider_query(&provider, "apple file"));
    }

    #[test]
    fn provider_updatability_and_updated_label_distinguish_compatible_from_remote() {
        let http = ProviderSummary {
            name: "Apple-CN".into(),
            kind: ProviderKind::Rule,
            vehicle: "HTTP".into(),
            updated_at: String::new(),
            item_count: 120,
        };
        let file = ProviderSummary {
            name: "Local-Nodes".into(),
            kind: ProviderKind::Proxy,
            vehicle: "File".into(),
            updated_at: "2026-12-23T08:00:00Z".into(),
            item_count: 12,
        };
        let compatible = ProviderSummary {
            name: "Proxy".into(),
            kind: ProviderKind::Proxy,
            vehicle: "Compatible".into(),
            updated_at: String::new(),
            item_count: 10,
        };
        let inline = ProviderSummary {
            name: "Inline-Rules".into(),
            kind: ProviderKind::Rule,
            vehicle: "Inline".into(),
            updated_at: "0001-01-01T00:00:00Z".into(),
            item_count: 5,
        };
        assert!(is_provider_updatable(&http));
        assert!(is_provider_updatable(&file));
        assert!(!is_provider_updatable(&compatible));
        assert!(!is_provider_updatable(&inline));
        assert_eq!(
            provider_updated_label(Lang::ZhCn, &compatible),
            tr(Lang::ZhCn, "rules.provider.bundled")
        );
        assert_eq!(
            provider_updated_label(Lang::En, &inline),
            tr(Lang::En, "rules.provider.bundled")
        );
        assert_eq!(
            provider_updated_label(Lang::ZhCn, &http),
            tr(Lang::ZhCn, "profiles.never_updated")
        );
    }

    #[gpui_kit::test]
    fn toolbar_stays_single_row_with_stable_dropdown_width_when_clicking_spectrum(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::component::Root;
        use std::{cell::RefCell, sync::mpsc};

        cx.update(gpui_kit::init);
        let (tx, _rx) = mpsc::sync_channel(32);
        let holder = Rc::new(RefCell::new(None));
        let slot = holder.clone();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| MainView::new(tx, window, cx));
            view.update(cx, |v, _| {
                v.state.page = Page::Rules;
                v.state.rules = vec![
                    rule("DOMAIN-SUFFIX", "github.com", "Proxy"),
                    rule("DOMAIN-SUFFIX", "openai.com", "AI"),
                    rule("GEOIP", "CN", "DIRECT"),
                    rule("DOMAIN-SUFFIX", "ts.net", TAILSCALE_PROXY),
                    rule("DOMAIN-KEYWORD", "ads", "REJECT"),
                    rule("MATCH", "", "Proxy"),
                ];
            });
            *slot.borrow_mut() = Some(view.clone());
            Root::new(view, window, cx)
        });
        let view = holder.borrow().clone().unwrap();

        for window_size in [
            size(px(960.), px(640.)),
            size(px(1040.), px(700.)),
            size(px(1200.), px(760.)),
        ] {
            cx.simulate_resize(window_size);
            cx.run_until_parked();

            assert!(
                cx.debug_bounds("clear-rules-filter").is_none(),
                "rules toolbar must not render a standalone Clear button"
            );

            let proxy_legend = cx.debug_bounds("rules-spectrum-legend-proxy").unwrap();
            let direct_legend = cx.debug_bounds("rules-spectrum-legend-direct").unwrap();
            let tailscale_legend = cx.debug_bounds("rules-spectrum-legend-tailscale").unwrap();
            let reject_legend = cx.debug_bounds("rules-spectrum-legend-reject").unwrap();
            for legend in [direct_legend, tailscale_legend, reject_legend] {
                assert!(
                    (legend.top() - proxy_legend.top()).abs() <= px(1.)
                        && legend.top() < proxy_legend.bottom()
                        && proxy_legend.top() < legend.bottom(),
                    "all four spectrum legend items must stay on a single row at {window_size:?}: {proxy_legend:?} vs {legend:?}"
                );
            }
            assert!(
                proxy_legend.right() <= direct_legend.left()
                    && direct_legend.right() <= tailscale_legend.left()
                    && tailscale_legend.right() <= reject_legend.left(),
                "legend items must lay out left-to-right on one row at {window_size:?}"
            );
            for (key, selector) in [
                ("proxy", "rules-spectrum-legend-count-proxy"),
                ("direct", "rules-spectrum-legend-count-direct"),
                ("tailscale", "rules-spectrum-legend-count-tailscale"),
                ("reject", "rules-spectrum-legend-count-reject"),
            ] {
                assert!(
                    cx.debug_bounds(selector).is_none(),
                    "spectrum legend count for {key} must stay hidden by default"
                );
            }

            let kind_before = cx.debug_bounds("rules-kind-filter").unwrap();
            let target_before = cx.debug_bounds("rules-target-filter").unwrap();
            let spectrum_before = cx.debug_bounds("rules-spectrum-band").unwrap();
            assert!(
                spectrum_before.top() < target_before.bottom()
                    && target_before.top() < spectrum_before.bottom(),
                "spectrum must stay on the same row as dropdowns at {window_size:?}: {target_before:?} vs {spectrum_before:?}"
            );
            assert!(
                reject_legend.right() <= spectrum_before.right() + px(1.),
                "all four legend items must fit inside spectrum band without clipping at {window_size:?}: {reject_legend:?} vs {spectrum_before:?}"
            );

            let direct_seg = cx.debug_bounds("rules-spectrum-segment-direct").unwrap();
            cx.simulate_click(direct_seg.center(), Modifiers::default());
            cx.run_until_parked();
            let kind_after = cx.debug_bounds("rules-kind-filter").unwrap();
            let target_after = cx.debug_bounds("rules-target-filter").unwrap();
            let spectrum_after = cx.debug_bounds("rules-spectrum-band").unwrap();
            assert_eq!(kind_after.size.width, kind_before.size.width);
            assert_eq!(target_after.size.width, target_before.size.width);
            let tab_band = cx.debug_bounds("rules-tab-band").unwrap();
            let tab_group = cx.debug_bounds("rules-tab-group").unwrap();
            assert!(
                (tab_band.size.width - tab_group.size.width).abs() <= px(1.),
                "rules topbar must not render a filter count pill beside the tab switcher at {window_size:?}: band={tab_band:?}, group={tab_group:?}"
            );
            assert!(
                spectrum_after.top() < target_after.bottom()
                    && target_after.top() < spectrum_after.bottom(),
                "clicking DIRECT must not wrap spectrum onto a second row at {window_size:?}: {target_after:?} vs {spectrum_after:?}"
            );
            assert!(
                cx.debug_bounds("rules-spectrum-legend-count-direct")
                    .is_some(),
                "highlighted direct legend item must display its count"
            );
            for (key, selector) in [
                ("proxy", "rules-spectrum-legend-count-proxy"),
                ("tailscale", "rules-spectrum-legend-count-tailscale"),
                ("reject", "rules-spectrum-legend-count-reject"),
            ] {
                assert!(
                    cx.debug_bounds(selector).is_none(),
                    "unselected {key} legend item must keep its count hidden"
                );
            }
            let proxy_after = cx.debug_bounds("rules-spectrum-legend-proxy").unwrap();
            let reject_after = cx.debug_bounds("rules-spectrum-legend-reject").unwrap();
            let direct_count = cx
                .debug_bounds("rules-spectrum-legend-count-direct")
                .unwrap();
            if window_size.width >= px(1040.) {
                assert!(
                    (reject_after.top() - proxy_after.top()).abs() <= px(1.),
                    "showing active count must stay single row at {window_size:?}"
                );
            }
            assert!(
                reject_after.right() <= spectrum_after.right() + px(1.)
                    && direct_count.right() <= spectrum_after.right() + px(1.),
                "active count and trailing legend item must not clip at {window_size:?}: reject={reject_after:?}, count={direct_count:?}, band={spectrum_after:?}"
            );
            assert_eq!(
                cx.read_entity(&view, |v, _| v.filters.rules.target.clone()),
                Some("DIRECT".to_string())
            );

            let direct_seg = cx.debug_bounds("rules-spectrum-segment-direct").unwrap();
            cx.simulate_click(direct_seg.center(), Modifiers::default());
            cx.run_until_parked();
            assert_eq!(
                cx.read_entity(&view, |v, _| (
                    v.filters.rules.target.clone(),
                    v.rule_layout.category_filter,
                )),
                (None, None)
            );
            assert!(
                cx.debug_bounds("rules-spectrum-legend-count-direct")
                    .is_none(),
                "clearing selection must hide the legend count again"
            );

            let proxy_seg = cx.debug_bounds("rules-spectrum-segment-proxy").unwrap();
            cx.simulate_click(proxy_seg.center(), Modifiers::default());
            cx.run_until_parked();
            let target_proxy = cx.debug_bounds("rules-target-filter").unwrap();
            let spectrum_proxy = cx.debug_bounds("rules-spectrum-band").unwrap();
            assert_eq!(target_proxy.size.width, target_before.size.width);
            assert!(
                spectrum_proxy.top() < target_proxy.bottom()
                    && target_proxy.top() < spectrum_proxy.bottom()
            );
            assert!(
                cx.debug_bounds("rules-spectrum-legend-count-proxy")
                    .is_some(),
                "highlighted proxy legend item must display its count"
            );
            assert_eq!(
                cx.read_entity(&view, |v, _| v.rule_layout.category_filter),
                Some(TargetCategory::Proxy)
            );

            let proxy_seg = cx.debug_bounds("rules-spectrum-segment-proxy").unwrap();
            cx.simulate_click(proxy_seg.center(), Modifiers::default());
            cx.run_until_parked();
            assert_eq!(
                cx.read_entity(&view, |v, _| v.rule_layout.category_filter),
                None
            );
        }

        // Opening the target dropdown while a multi-target category (Proxy) is active shows
        // the active category and allows resetting back to All via the first menu item.
        let proxy_seg = cx.debug_bounds("rules-spectrum-segment-proxy").unwrap();
        cx.simulate_click(proxy_seg.center(), Modifiers::default());
        cx.run_until_parked();
        assert_eq!(
            cx.read_entity(&view, |v, _| (
                v.filters.rules.target.clone(),
                v.rule_layout.category_filter,
            )),
            (None, Some(TargetCategory::Proxy))
        );
        let target_btn = cx.debug_bounds("rules-target-filter").unwrap();
        cx.simulate_click(target_btn.center(), Modifiers::default());
        cx.run_until_parked();
        // Press Down + Enter to select the first menu item ("All").
        cx.simulate_keystrokes("down enter");
        cx.run_until_parked();
        assert_eq!(
            cx.read_entity(&view, |v, _| (
                v.filters.rules.target.clone(),
                v.rule_layout.category_filter,
            )),
            (None, None)
        );

        // At minimum 960px window with expanded sidebar and all 5 categories (including Pass +
        // active count), legend must adapt cleanly without clipping any label or count.
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state.rules.push(rule("MATCH", "", "PASS"));
                v.state.rules_revision += 1;
                cx.notify();
            });
        });
        cx.simulate_resize(size(px(960.), px(640.)));
        cx.run_until_parked();
        let pass_seg = cx.debug_bounds("rules-spectrum-segment-pass").unwrap();
        cx.simulate_click(pass_seg.center(), Modifiers::default());
        cx.run_until_parked();
        let band_960 = cx.debug_bounds("rules-spectrum-band").unwrap();
        let legend_960 = cx.debug_bounds("rules-spectrum-legend").unwrap();
        for selector in [
            "rules-spectrum-legend-proxy",
            "rules-spectrum-legend-direct",
            "rules-spectrum-legend-tailscale",
            "rules-spectrum-legend-reject",
            "rules-spectrum-legend-pass",
            "rules-spectrum-legend-count-pass",
        ] {
            let item = cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("expected {selector} to render at 960px"));
            assert!(
                item.left() >= band_960.left() - px(1.)
                    && item.right() <= band_960.right() + px(1.)
                    && item.bottom() <= legend_960.bottom() + px(1.),
                "{selector} must not be clipped at 960px: item={item:?}, band={band_960:?}, legend={legend_960:?}"
            );
        }
    }

    #[gpui_kit::test]
    fn tap_spectrum_segment_filters_verge_tap_rules_and_populates_target_options(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::component::Root;
        use std::{cell::RefCell, rc::Rc, sync::mpsc};

        cx.update(gpui_kit::init);
        let (tx, _rx) = mpsc::sync_channel(32);
        let holder = Rc::new(RefCell::new(None));
        let slot = holder.clone();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| MainView::new(tx, window, cx));
            *slot.borrow_mut() = Some(view.clone());
            Root::new(view, window, cx)
        });
        let view = holder.borrow().clone().unwrap();
        cx.simulate_resize(size(px(1200.), px(720.)));
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state.page = Page::Rules;
                v.state.rules = vec![
                    rule("DOMAIN-SUFFIX", "github.com", "Proxy"),
                    rule("GEOIP", "CN", "DIRECT"),
                    rule("DOMAIN-SUFFIX", "ts.net", TAILSCALE_PROXY),
                    rule("DOMAIN-SUFFIX", "api.example.com", TAP_PROXY_NAME),
                    rule("DOMAIN-SUFFIX", "ads.example", "REJECT"),
                ];
                v.state.rules_revision = 1;
                cx.notify();
            });
        });
        cx.run_until_parked();

        assert!(cx.debug_bounds("rules-spectrum-legend-tap").is_some());
        assert!(cx.debug_bounds("rules-spectrum-legend-count-tap").is_none());
        assert!(cx.read_entity(&view, |v, _| {
            v.rule_layout
                .target_options
                .iter()
                .any(|(value, _)| value == TAP_PROXY_NAME)
        }));

        let tap_seg = cx.debug_bounds("rules-spectrum-segment-tap").unwrap();
        cx.simulate_click(tap_seg.center(), Modifiers::default());
        cx.run_until_parked();
        assert_eq!(
            cx.read_entity(&view, |v, _| v.filters.rules.target.clone()),
            Some(TAP_PROXY_NAME.to_owned())
        );
        assert!(cx.debug_bounds("rules-spectrum-legend-count-tap").is_some());
        assert_eq!(cx.read_entity(&view, |v, _| v.rule_layout.rows.len()), 1);

        let tap_seg = cx.debug_bounds("rules-spectrum-segment-tap").unwrap();
        cx.simulate_click(tap_seg.center(), Modifiers::default());
        cx.run_until_parked();
        assert_eq!(
            cx.read_entity(&view, |v, _| v.filters.rules.target.clone()),
            None
        );
        assert_eq!(cx.read_entity(&view, |v, _| v.rule_layout.rows.len()), 5);
    }

    #[test]
    fn ruleset_runtime_resolution_requires_running_core() {
        let providers = vec![
            ProviderSummary {
                name: "cn".into(),
                kind: ProviderKind::Rule,
                vehicle: "HTTP".into(),
                updated_at: "2026-12-23T08:00:00Z".into(),
                item_count: 500,
            },
            ProviderSummary {
                name: "proxy-same-id".into(),
                kind: ProviderKind::Proxy,
                vehicle: "HTTP".into(),
                updated_at: "2026-12-23T08:00:00Z".into(),
                item_count: 10,
            },
        ];
        assert!(
            catalog::resolve_runtime_provider(CoreStatus::Offline, &providers, "cn").is_none(),
            "offline core must never report rule sets as loaded"
        );
        assert!(
            catalog::resolve_runtime_provider(CoreStatus::Unknown, &providers, "cn").is_none(),
            "unknown core status must never report rule sets as loaded"
        );
        assert!(
            catalog::resolve_runtime_provider(CoreStatus::Running, &providers, "proxy-same-id")
                .is_none(),
            "proxy providers must not match rule sets"
        );
        let matched = catalog::resolve_runtime_provider(CoreStatus::Running, &providers, "cn")
            .expect("running core must match rule provider by id");
        assert_eq!(matched.item_count, 500);
    }

    #[test]
    fn ruleset_builder_validates_http_file_and_inline_sources() {
        let base = |source: catalog::RuleSetSource| catalog::RuleSetDraftInput {
            is_edit: false,
            id: "my-rules".into(),
            name: "My Rules".into(),
            category: String::new(),
            source,
            behavior: "domain".into(),
            format: "mrs".into(),
            url: "https://example.com/rules.mrs".into(),
            path: "./ruleset/local.yaml".into(),
            payload: "  DOMAIN-SUFFIX,example.com \n\n IP-CIDR,10.0.0.0/8 ".into(),
            interval: "3600".into(),
        };

        let http = catalog::build_rule_set(&base(catalog::RuleSetSource::Http), &[]).unwrap();
        assert_eq!(http.source, "http");
        assert_eq!(http.category, "custom");
        assert_eq!(http.url.as_deref(), Some("https://example.com/rules.mrs"));
        assert_eq!(http.path, None);
        assert!(http.payload.is_empty());
        assert_eq!(http.interval, Some(3600));
        assert!(!http.builtin);

        assert_eq!(
            catalog::build_rule_set(&base(catalog::RuleSetSource::Http), &["my-rules"])
                .unwrap_err(),
            "rules.ruleset.error.duplicate_id"
        );
        let mut bad_url = base(catalog::RuleSetSource::Http);
        bad_url.url = "ftp://example.com/rules.yaml".into();
        assert_eq!(
            catalog::build_rule_set(&bad_url, &[]).unwrap_err(),
            "rules.ruleset.error.invalid_url"
        );

        let file = catalog::build_rule_set(&base(catalog::RuleSetSource::File), &[]).unwrap();
        assert_eq!(file.source, "file");
        assert_eq!(file.url, None);
        assert_eq!(file.path.as_deref(), Some("./ruleset/local.yaml"));

        let inline = catalog::build_rule_set(&base(catalog::RuleSetSource::Inline), &[]).unwrap();
        assert_eq!(inline.source, "inline");
        assert_eq!(inline.format, "yaml");
        assert_eq!(inline.url, None);
        assert_eq!(inline.path, None);
        assert_eq!(inline.interval, None);
        assert_eq!(
            inline.payload,
            vec![
                "DOMAIN-SUFFIX,example.com".to_owned(),
                "IP-CIDR,10.0.0.0/8".to_owned()
            ]
        );

        let mut empty_inline = base(catalog::RuleSetSource::Inline);
        empty_inline.payload = "   \n  ".into();
        assert_eq!(
            catalog::build_rule_set(&empty_inline, &[]).unwrap_err(),
            "rules.ruleset.error.empty_payload"
        );
    }

    #[gpui_kit::test]
    fn ruleset_catalog_tab_honors_offline_state_builtin_readonly_and_dialogs(
        cx: &mut TestAppContext,
    ) {
        use crate::domain::RuleSet;
        use gpui_kit::component::Root;
        use std::{cell::RefCell, sync::mpsc};

        cx.update(gpui_kit::init);
        let (tx, rx) = mpsc::sync_channel(32);
        let holder = Rc::new(RefCell::new(None));
        let slot = holder.clone();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| MainView::new(tx, window, cx));
            view.update(cx, |v, _| {
                v.state.page = Page::Rules;
                v.state.core_status = CoreStatus::Offline;
                v.state.rule_sets = vec![
                    RuleSet {
                        id: "cn".into(),
                        name: "CN Direct".into(),
                        category: "direct".into(),
                        source: "http".into(),
                        behavior: "domain".into(),
                        format: "mrs".into(),
                        url: Some("https://example.com/cn.mrs".into()),
                        interval: Some(86_400),
                        builtin: true,
                        ..Default::default()
                    },
                    RuleSet {
                        id: "custom-inline".into(),
                        name: "Custom Inline".into(),
                        category: "custom".into(),
                        source: "inline".into(),
                        behavior: "classical".into(),
                        format: "yaml".into(),
                        payload: vec!["DOMAIN-SUFFIX,example.org".into()],
                        builtin: false,
                        ..Default::default()
                    },
                ];
                v.state
                    .rule_set_references
                    .insert("custom-inline".into(), vec!["Work Profile".into()]);
                v.state.providers = vec![ProviderSummary {
                    name: "cn".into(),
                    kind: ProviderKind::Rule,
                    vehicle: "HTTP".into(),
                    updated_at: "2026-12-23T08:00:00Z".into(),
                    item_count: 320,
                }];
            });
            *slot.borrow_mut() = Some(view.clone());
            Root::new(view, window, cx)
        });
        let view = holder.borrow().clone().unwrap();
        cx.simulate_resize(size(px(1200.), px(760.)));
        cx.run_until_parked();

        let catalog_tab = cx.debug_bounds("rules-tab-providers").unwrap();
        cx.simulate_click(catalog_tab.center(), Modifiers::default());
        cx.run_until_parked();
        while rx.try_recv().is_ok() {}

        assert!(cx.debug_bounds("ruleset-row-0").is_some());
        assert!(cx.debug_bounds("ruleset-row-1").is_some());
        assert!(cx.debug_bounds("rules-core-offline-hint").is_some());
        // Built-in row is read-only; custom row exposes edit and delete actions.
        assert!(cx.debug_bounds("ruleset-edit-0").is_none());
        assert!(cx.debug_bounds("ruleset-delete-0").is_none());
        assert!(cx.debug_bounds("ruleset-edit-1").is_some());
        assert!(cx.debug_bounds("ruleset-delete-1").is_some());

        // Offline core disables manual update even when stale provider data exists.
        let update_btn = cx.debug_bounds("ruleset-update-0").unwrap();
        cx.simulate_click(update_btn.center(), Modifiers::default());
        cx.run_until_parked();
        assert!(rx.try_recv().is_err());

        // Running core enables UpdateProvider for matched runtime provider.
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state.core_status = CoreStatus::Running;
                cx.notify();
            });
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("rules-core-offline-hint").is_none());
        let update_btn = cx.debug_bounds("ruleset-update-0").unwrap();
        cx.simulate_click(update_btn.center(), Modifiers::default());
        cx.run_until_parked();
        let req = rx.try_recv().expect("expected UpdateProvider dispatch");
        assert_eq!(
            req.request,
            UiAction::UpdateProvider {
                kind: ProviderKind::Rule,
                name: "cn".into(),
            }
            .requests()[0]
        );
        while rx.try_recv().is_ok() {}

        // Detail dialog on built-in rule set stays read-only.
        let detail_btn = cx.debug_bounds("ruleset-detail-0").unwrap();
        cx.simulate_click(detail_btn.center(), Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("ruleset-detail-dialog").is_some());
        assert!(cx.debug_bounds("ruleset-detail-edit").is_none());
        assert!(cx.debug_bounds("ruleset-detail-delete").is_none());
        let close_btn = cx.debug_bounds("ruleset-detail-close").unwrap();
        cx.simulate_click(close_btn.center(), Modifiers::default());
        cx.run_until_parked();

        // Add dialog switches source fields between HTTP, File, and Inline.
        let add_btn = cx.debug_bounds("add-rule-set").unwrap();
        cx.simulate_click(add_btn.center(), Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("ruleset-editor-dialog").is_some());
        assert!(cx.debug_bounds("ruleset-editor-url").is_some());
        let file_btn = cx.debug_bounds("ruleset-source-file").unwrap();
        cx.simulate_click(file_btn.center(), Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("ruleset-editor-path").is_some());
        assert!(cx.debug_bounds("ruleset-editor-url").is_none());
        let inline_btn = cx.debug_bounds("ruleset-source-inline").unwrap();
        cx.simulate_click(inline_btn.center(), Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("ruleset-editor-payload").is_some());
        let cancel_btn = cx.debug_bounds("ruleset-editor-cancel").unwrap();
        cx.simulate_click(cancel_btn.center(), Modifiers::default());
        cx.run_until_parked();

        // Delete dialog on custom rule set dispatches DeleteRuleSet.
        let delete_btn = cx.debug_bounds("ruleset-delete-1").unwrap();
        cx.simulate_click(delete_btn.center(), Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("ruleset-delete-dialog").is_some());
        let confirm_btn = cx.debug_bounds("ruleset-delete-confirm").unwrap();
        cx.simulate_click(confirm_btn.center(), Modifiers::default());
        cx.run_until_parked();
        let delete_req = rx.try_recv().expect("expected DeleteRuleSet dispatch");
        assert_eq!(
            delete_req.request,
            UiAction::DeleteRuleSet("custom-inline".into()).requests()[0]
        );
    }
}
