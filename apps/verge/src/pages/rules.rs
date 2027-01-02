mod catalog;

use super::components::{PageHeader, full_bleed_topbar};
use super::filters;
use crate::appearance::metrics;
use crate::cell_bridge;
use crate::domain::{ProviderKind, ProviderSummary, RuleEntry, TAILSCALE_PROXY};
use crate::i18n::{self, Lang, tr};
use crate::tap::TAP_PROXY_NAME;
use crate::ui::{CoreStatus, Page, UiAction, UiState};
use crate::view::MainView;
use cell_ui::palette as c;
use cell_ui::theme::{self as cell_theme, ink, ink_alpha};
use cell_ui::tokens::{icon as I, radius, role::line, space, style};
use cell_ui::{
    Align, Badge, BadgeVariant, Button as CellButton, ButtonVariant, Empty, EmptySize,
    Icon as CellIcon, Look, Menu, MenuItem, Placement, Rounding, SegmentItem, Segmented, Side,
    SurfaceExt as _, Tone, TwExt as _, motion,
};
use gpui_kit::component::{
    VirtualListScrollHandle, WindowExt as _, h_flex, notification::Notification,
    scroll::Scrollbar, tooltip::Tooltip, v_flex, v_virtual_list,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::{borrow::Cow, collections::HashSet, rc::Rc};

const RULE_ROW_HEIGHT: f32 = 42.;
const PROVIDER_ROW_HEIGHT: f32 = 48.;
const SPECTRUM_BAR_HEIGHT: f32 = 8.;
const SPECTRUM_SEGMENT_JOINT_RADIUS: f32 = 1.;
const RULE_LIST_BOTTOM_PAD: f32 = space::_12;
const RULES_SEARCH_WIDTH: f32 = 140.;
const PROVIDERS_SEARCH_WIDTH: f32 = 196.;
const RULES_KIND_FILTER_WIDTH: f32 = 118.;
const RULES_TARGET_FILTER_WIDTH: f32 = 144.;
const SPECTRUM_MIN_WIDTH: f32 = 148.;
const RULES_TAB_GROUP_WIDTH_EN: f32 = 280.;
const RULES_TAB_GROUP_WIDTH_DEFAULT: f32 = 224.;
const RULES_ORIGIN_GROUP_WIDTH: f32 = 240.;
const RULE_COPY_COL_WIDTH: f32 = 36.;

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

    fn tone(self) -> Tone {
        match self {
            Self::Proxy => c::PRIMARY,
            Self::Direct => c::SUCCESS,
            Self::Tailscale => c::INFO,
            Self::Tap => c::MUTED_FOREGROUND,
            Self::Reject => c::DESTRUCTIVE,
            Self::Pass => c::WARNING,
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

#[derive(Default)]
struct ProviderCatalog {
    unmatched: Vec<usize>,
    loaded: usize,
    rules: usize,
    updatable: usize,
}

impl ProviderCatalog {
    fn from_state(state: &UiState) -> Self {
        let ids: HashSet<_> = state.rule_sets.iter().map(|rs| rs.id.as_str()).collect();
        let mut loaded = HashSet::new();
        let mut catalog = Self::default();
        for (ix, provider) in state.providers.iter().enumerate() {
            catalog.updatable += usize::from(is_provider_updatable(provider));
            if provider.kind == ProviderKind::Rule {
                catalog.rules += 1;
                if ids.contains(provider.name.as_str()) {
                    loaded.insert(provider.name.as_str());
                    continue;
                }
            }
            catalog.unmatched.push(ix);
        }
        catalog.loaded = loaded.len();
        catalog
    }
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
    filters::RuleFilter,
    RulesTab,
    Option<TargetCategory>,
    RuleSetOriginFilter,
);

#[derive(Default)]
pub struct RuleLayout {
    key: Option<RuleLayoutKey>,
    choices_key: Option<(u64, usize)>,
    catalog_key: Option<(u64, usize, u64, usize)>,
    catalog: ProviderCatalog,
    active_tab: RulesTab,
    category_filter: Option<TargetCategory>,
    origin_filter: RuleSetOriginFilter,
    pending_dialog: Option<(u64, WeakEntity<catalog::DialogSubmission>)>,
    rows: Rc<Vec<RuleRow>>,
    sizes: Rc<Vec<Size<Pixels>>>,
    kind_options: Rc<Vec<(String, String)>>,
    target_options: Rc<Vec<(String, String)>>,
    spectrum: Vec<SpectrumSegment>,
}

impl RuleLayout {
    fn sync(&mut self, state: &UiState, filter: &filters::RuleFilter) {
        let choices_key = (state.rules_revision, state.rules.len());
        if self.choices_key != Some(choices_key) {
            self.kind_options = Rc::new(filters::choices(
                state.rules.iter().map(|r| Cow::Borrowed(r.kind.as_str())),
            ));
            self.target_options = Rc::new(filters::choices(
                state.rules.iter().map(|r| Cow::Borrowed(r.proxy.as_str())),
            ));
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
        let catalog_key = (
            state.rule_sets_revision,
            state.rule_sets.len(),
            state.providers_revision,
            state.providers.len(),
        );
        if self.catalog_key != Some(catalog_key) {
            self.catalog = ProviderCatalog::from_state(state);
            self.catalog_key = Some(catalog_key);
            if self.active_tab == RulesTab::RuleSets {
                self.key = None;
            }
        }
        let key = (
            state.rules_revision,
            state.rules.len(),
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
                    rows.extend(
                        self.catalog
                            .unmatched
                            .iter()
                            .copied()
                            .filter(|&ix| {
                                matches_provider_query(&state.providers[ix], &filter.query)
                            })
                            .map(RuleRow::Provider),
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

struct VirtualListRims {
    child: AnyElement,
    handle: VirtualListScrollHandle,
    tone: Hsla,
}

impl IntoElement for VirtualListRims {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for VirtualListRims {
    type RequestLayoutState = ();
    type PrepaintState = AnyElement;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.child.prepaint(window, cx);
        let base = self.handle.base_handle();
        let scrolled = (-f32::from(base.offset().y)).max(0.);
        let rest = (f32::from(base.max_offset().y) - scrolled).max(0.);
        let mut overlay = div()
            .size_full()
            .child(cell_bridge::top_frost(self.tone, scrolled, cx))
            .child(cell_bridge::list_rims(self.tone, 0., rest, cx))
            .into_any_element();
        overlay.prepaint_as_root(
            bounds.origin,
            bounds.size.map(AvailableSpace::Definite),
            window,
            cx,
        );
        overlay
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        overlay: &mut AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        overlay.paint(window, cx);
    }
}

pub fn render(view: &mut MainView, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let hairline = ink(c::HAIRLINE_SUBTLE, cx);
    let card_tone = ink(c::CARD, cx);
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
        let rimmed_list = VirtualListRims {
            child: div()
                .size_full()
                .pb(px(RULE_LIST_BOTTOM_PAD))
                .child(list)
                .into_any_element(),
            handle: view.rule_scroll.clone(),
            tone: card_tone,
        };
        div()
            .debug_selector(|| "rule-list".into())
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .bg_card(cx)
            .child(rimmed_list)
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
    let lang = view.lang();
    let current = view.rule_layout.active_tab;
    let is_rules_tab = current == RulesTab::Rules;
    let total_rules = view.state.rules.len();
    let total_rule_sets = view.state.rule_sets.len();
    let total_catalog = total_rule_sets + view.rule_layout.catalog.unmatched.len();
    let total_providers = view.state.providers.len();
    let core_running = view.state.core_status == CoreStatus::Running;

    let tab_value = match current {
        RulesTab::Rules => "rules",
        RulesTab::RuleSets => "providers",
    };
    let tab_items = vec![
        SegmentItem::new(
            "rules",
            format!("{} ({total_rules})", tr(lang, "rules.tab.rules")),
        ),
        SegmentItem::new(
            "providers",
            format!("{} ({total_catalog})", tr(lang, "rules.tab.providers")),
        ),
    ];
    let tab_entity = cx.entity().downgrade();
    let tab_group_width = match lang {
        Lang::En => RULES_TAB_GROUP_WIDTH_EN,
        _ => RULES_TAB_GROUP_WIDTH_DEFAULT,
    };

    // Equal-width Cell Segmented rail with transparent pass-through debug selector overlay
    // so existing tests locating `rules-tab-rules` / `rules-tab-providers` keep exact bounds.
    let tabs = div()
        .id("rules-tab-group")
        .debug_selector(|| "rules-tab-group".into())
        .relative()
        .w_n(tab_group_width)
        .flex_none()
        .child(
            Segmented::new("rules-tab-segmented", tab_items, tab_value)
                .glass(true)
                .full_width()
                .on_change(move |value, _, cx| {
                    let next = if value.as_ref() == "providers" {
                        RulesTab::RuleSets
                    } else {
                        RulesTab::Rules
                    };
                    let _ = tab_entity.update(cx, |this, cx| {
                        if this.rule_layout.active_tab != next {
                            this.rule_layout.active_tab = next;
                            this.rule_scroll.set_offset(point(px(0.), px(0.)));
                            if next == RulesTab::RuleSets && this.state.connection_notice.is_none() {
                                this.dispatch(UiAction::ListRuleSets, cx);
                            }
                            cx.notify();
                        }
                    });
                }),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .debug_selector(|| "rules-tab-rules".into()),
                )
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .debug_selector(|| "rules-tab-providers".into()),
                ),
        );

    let title_suffix = h_flex()
        .debug_selector(|| "rules-tab-band".into())
        .items_center()
        .child(tabs);

    let refresh_tip = tr(lang, "common.refresh");
    let refresh_entity = cx.entity().downgrade();
    let refresh_button = {
        let btn = CellButton::new("refresh-rules")
            .variant(ButtonVariant::Icon)
            .on_click(move |_, _, cx| {
                let _ = refresh_entity.update(cx, |this, cx| {
                    if this.rule_layout.active_tab == RulesTab::RuleSets {
                        this.dispatch(UiAction::ListRuleSets, cx);
                    }
                    this.dispatch(UiAction::RefreshRules, cx);
                });
            });
        if refreshing {
            btn.icon_slot(motion::spin(
                CellIcon::RotateCw.el(I::MD, ink(c::GLYPH, cx)),
                "rules-refresh-spin",
            ))
        } else {
            btn.icon(CellIcon::RotateCw).icon_size(I::MD)
        }
    };
    let refresh_btn = div()
        .id("refresh-rules-wrap")
        .debug_selector(|| "refresh-rules".into())
        .flex_none()
        .tooltip(move |window, cx| Tooltip::new(refresh_tip).build(window, cx))
        .child(refresh_button);

    let mut header = PageHeader::new(tr(lang, "rules.title")).title_suffix(title_suffix);
    if !is_rules_tab {
        if total_rule_sets > 0 {
            let loaded_count = if core_running {
                view.rule_layout.catalog.loaded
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
                    .type_style(style::CAPTION.tabular())
                    .muted_fg(cx)
                    .child(summary),
            );
        } else if total_providers > 0 {
            let rule_providers = view.rule_layout.catalog.rules;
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
                    .type_style(style::CAPTION.tabular())
                    .muted_fg(cx)
                    .child(summary),
            );
        }
    }
    header = header.child(refresh_btn);
    if is_rules_tab {
        let probe_entity = cx.entity().downgrade();
        let route_probe_btn = div()
            .debug_selector(|| "rules-route-probe".into())
            .flex_none()
            .child(
                CellButton::new("rules-route-probe")
                    .variant(ButtonVariant::Secondary)
                    .leading(CellIcon::Search)
                    .icon_size(I::SM)
                    .label(tr(lang, "rules.route_probe"))
                    .on_click(move |_, _, cx| {
                        let _ = probe_entity.update(cx, |this, cx| {
                            this.open_route_probe_page(cx);
                        });
                    }),
            );
        header = header.child(route_probe_btn);
    } else {
        if total_catalog > 0 {
            let updatable_count = view.rule_layout.catalog.updatable;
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
            let update_entity = cx.entity().downgrade();
            let show_spin = updating && core_running && updatable_count > 0;
            let update_inner = CellButton::new("update-all-providers")
                .variant(ButtonVariant::Secondary)
                .label(tr(lang, "rules.update_all"))
                .disabled(update_all_disabled)
                .when(show_spin, |btn| {
                    btn.icon_slot(motion::spinner(
                        "update-all-providers-spin",
                        I::SM,
                        ink(c::FOREGROUND, cx),
                    ))
                })
                .on_click(move |_, _, cx| {
                    let _ = update_entity.update(cx, |this, cx| {
                        this.update_all_providers(cx);
                    });
                });
            let update_all_btn = div()
                .id("update-all-providers-wrap")
                .debug_selector(|| "update-all-providers".into())
                .flex_none()
                .when_some(disabled_hint, |el, hint| {
                    el.tooltip(move |window, cx| Tooltip::new(hint).build(window, cx))
                })
                .child(update_inner);
            header = header.child(update_all_btn);
        }

        let disconnected = view.state.connection_notice.is_some();
        let add_entity = cx.entity().downgrade();
        let add_btn = div()
            .debug_selector(|| "add-rule-set".into())
            .flex_none()
            .child(
                CellButton::new("add-rule-set")
                    .variant(ButtonVariant::Primary)
                    .leading(CellIcon::Plus)
                    .icon_size(I::SM)
                    .label(tr(lang, "rules.ruleset.add"))
                    .disabled(disconnected)
                    .on_click(move |_, window, cx| {
                        let _ = add_entity.update(cx, |this, cx| {
                            catalog::open_rule_set_editor_dialog(this, None, window, cx);
                        });
                    }),
            );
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
    options: Rc<Vec<(String, String)>>,
    set: fn(&mut MainView, Option<String>),
}

#[derive(IntoElement)]
struct RuleChoice {
    id: &'static str,
    lang: Lang,
    label_key: &'static str,
    width: f32,
    selected: Option<String>,
    fallback_display: Option<String>,
    options: Rc<Vec<(String, String)>>,
    entity: WeakEntity<MainView>,
    set: fn(&mut MainView, Option<String>),
}

impl RenderOnce for RuleChoice {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // filters::choices uses the value itself as the display label.
        let value = self
            .selected
            .as_deref()
            .or(self.fallback_display.as_deref())
            .unwrap_or_else(|| tr(self.lang, "filters.all"));
        let label = format!("{}: {value}", tr(self.lang, self.label_key));
        let tip = label.clone();
        let active = self.selected.is_some() || self.fallback_display.is_some();
        let all_checked = !active;
        let id = self.id;
        let base_id = std::sync::Arc::new(ElementId::from(id));
        let child_id = |name: &'static str| ElementId::NamedChild(base_id.clone(), name.into());
        let lang = self.lang;
        let width = self.width;
        let selected = self.selected;
        let fallback_display = self.fallback_display;
        let options = self.options;
        let entity = self.entity;
        let set = self.set;

        let dropdown = cell_bridge::cell_dropdown(
            id,
            Placement::new(Side::Below, Align::Start).gap(space::_6),
            window,
            cx,
            |is_open, toggle| {
                div()
                    .id(child_id("tip"))
                    .flex_none()
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .child(cell_bridge::CellMenuPillTrigger::new(
                        child_id("trigger"),
                        label,
                        None,
                        active,
                        is_open,
                        toggle,
                    ))
                    .into_any_element()
            },
            |dismiss| {
                let mut menu = Menu::new(child_id("menu")).width(width.max(180.));
                let dismiss_all = dismiss.clone();
                let entity_all = entity.clone();
                menu = menu.item(
                    MenuItem::new(child_id("all"), tr(lang, "filters.all"))
                        .active(all_checked)
                        .trailing(all_checked.then_some(CellIcon::Check))
                        .on_click(move |_, window, cx| {
                            dismiss_all(window, cx);
                            let _ = entity_all.update(cx, |view, cx| {
                                set(view, None);
                                view.rule_scroll.set_offset(point(px(0.), px(0.)));
                                cx.notify();
                            });
                        }),
                );
                if selected.is_none()
                    && let Some(active_category) = &fallback_display
                {
                    let dismiss_cat = dismiss.clone();
                    menu = menu.item(
                        MenuItem::new(child_id("active-category"), active_category.clone())
                            .active(true)
                            .trailing(Some(CellIcon::Check))
                            .on_click(move |_, window, cx| {
                                dismiss_cat(window, cx);
                            }),
                    );
                }
                let missing = selected
                    .as_ref()
                    .filter(|sel| !options.iter().any(|(val, _)| val == *sel))
                    .map(|val| (val.clone(), val.clone()));
                for (ix, (val, text)) in options.iter().chain(missing.iter()).enumerate() {
                    let checked = selected.as_deref() == Some(val.as_str());
                    let val = val.clone();
                    let entity = entity.clone();
                    let dismiss = dismiss.clone();
                    menu = menu.item(
                        MenuItem::new(
                            ElementId::NamedInteger(format!("{id}-opt").into(), ix as u64),
                            text.clone(),
                        )
                        .active(checked)
                        .trailing(checked.then_some(CellIcon::Check))
                        .on_click(move |_, window, cx| {
                            dismiss(window, cx);
                            let _ = entity.update(cx, |view, cx| {
                                set(view, Some(val.clone()));
                                view.rule_scroll.set_offset(point(px(0.), px(0.)));
                                cx.notify();
                            });
                        }),
                    );
                }
                menu
            },
        );

        div()
            .debug_selector(move || id.into())
            .w(px(width))
            .flex_shrink_0()
            .flex()
            .items_center()
            .child(dropdown)
    }
}

fn render_rule_choice(
    lang: Lang,
    spec: RuleChoiceSpec,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    RuleChoice {
        id: spec.id,
        lang,
        label_key: spec.label_key,
        width: spec.width,
        selected: spec.selected,
        fallback_display: spec.fallback_display,
        options: spec.options,
        entity: cx.entity().downgrade(),
        set: spec.set,
    }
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
        let origin_value = match current_origin {
            RuleSetOriginFilter::All => "all",
            RuleSetOriginFilter::Builtin => "builtin",
            RuleSetOriginFilter::Custom => "custom",
        };
        let origin_items: Vec<SegmentItem> = RuleSetOriginFilter::ALL
            .into_iter()
            .map(|origin| {
                let value = match origin {
                    RuleSetOriginFilter::All => "all",
                    RuleSetOriginFilter::Builtin => "builtin",
                    RuleSetOriginFilter::Custom => "custom",
                };
                SegmentItem::new(value, tr(lang, origin.label_key()))
            })
            .collect();
        let origin_entity = cx.entity().downgrade();
        let origin_pills = div()
            .id("rules-origin-filter")
            .relative()
            .w_n(RULES_ORIGIN_GROUP_WIDTH)
            .flex_none()
            .child(
                Segmented::new("rules-origin-segmented", origin_items, origin_value)
                    .glass(true)
                    .full_width()
                    .on_change(move |value, _, cx| {
                        let origin = match value.as_ref() {
                            "builtin" => RuleSetOriginFilter::Builtin,
                            "custom" => RuleSetOriginFilter::Custom,
                            _ => RuleSetOriginFilter::All,
                        };
                        let _ = origin_entity.update(cx, |this, cx| {
                            if this.rule_layout.origin_filter != origin {
                                this.rule_layout.origin_filter = origin;
                                this.rule_scroll.set_offset(point(px(0.), px(0.)));
                                cx.notify();
                            }
                        });
                    }),
            )
            .child(
                div().absolute().inset_0().flex().children(
                    RuleSetOriginFilter::ALL.into_iter().map(|origin| {
                        let id = origin.debug_id();
                        div().flex_1().h_full().debug_selector(move || id.into())
                    }),
                ),
            );
        filter_controls = filter_controls.child(origin_pills);
    }

    let mut band = h_flex()
        .debug_selector(|| "rules-toolbar-band".into())
        .w_full()
        .flex_shrink_0()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_x_n(space::_12)
        .gap_y_n(space::_8)
        .px_n(metrics::PAGE_INSET)
        .py_n(space::_10)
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
                .type_style(style::CAPTION)
                .muted_fg(cx)
                .child(tr(lang, "rules.ruleset.core_offline_banner")),
        );
    }
    band
}

fn render_spectrum_inline(view: &MainView, cx: &mut Context<MainView>) -> impl IntoElement {
    let lang = view.lang();
    let dark = cell_theme::is_dark(cx);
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
            let tone = category.tone();
            let color = ink(tone, cx);
            let active = is_segment_active(view, category);
            let dimmed = has_target_filter && !active;
            let label = tr(lang, category.label_key());
            let tooltip = segment_tooltip(lang, segment, total_rules);
            let single_target = segment.single_target.clone();
            let seg_key = category.key();
            let chip_look = if active {
                Look::new()
                    .fill(ink_alpha(tone, if dark { 0.18 } else { 0.10 }, cx))
                    .border(
                        line::HAIRLINE,
                        ink_alpha(tone, if dark { 0.48 } else { 0.36 }, cx),
                    )
            } else {
                Look::new().hover(ink(c::ACCENT, cx))
            };

            h_flex()
                .id(("rules-spectrum-legend", index))
                .debug_selector(move || format!("rules-spectrum-legend-{seg_key}"))
                .flex_shrink_0()
                .items_center()
                .gap_n(3.)
                .px_n(space::_4)
                .py_n(1.5)
                .cursor_pointer()
                .role(Role::Button)
                .aria_label(tooltip.clone())
                .type_style(style::CAPTION.tabular())
                .whitespace_nowrap()
                .text_color(if active {
                    color
                } else if dimmed {
                    ink_alpha(c::MUTED_FOREGROUND, 0.58, cx)
                } else {
                    ink(c::MUTED_FOREGROUND, cx)
                })
                .when(!active, |chip| chip.hover(|s| s.text_color(ink(c::FOREGROUND, cx))))
                .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    toggle_spectrum_segment(this, category, single_target.clone(), cx);
                }))
                .child(div().sq(6.).round_full().bg(if dimmed {
                    ink_alpha(tone, 0.4, cx)
                } else {
                    color
                }))
                .child(label)
                .when(active, |chip| {
                    chip.child(
                        div()
                            .debug_selector(move || {
                                format!("rules-spectrum-legend-count-{seg_key}")
                            })
                            .type_style(style::CAPTION.tabular())
                            .text_color(color)
                            .child(segment.count.to_string()),
                    )
                })
                .surface(Rounding::squircle(radius::MD), chip_look)
        })
        .collect();

    let bar_segments: Vec<_> = segments
        .iter()
        .enumerate()
        .map(|(index, segment)| {
            let category = segment.category;
            let tone = category.tone();
            let color = ink(tone, cx);
            let active = is_segment_active(view, category);
            let dimmed = has_target_filter && !active;
            let radii = horizontal_segment_radii(index, seg_count, bar_radius);
            let tooltip = segment_tooltip(lang, segment, total_rules);
            let single_target = segment.single_target.clone();
            let seg_key = category.key();
            let fill = if dimmed {
                linear_gradient(
                    90.,
                    linear_color_stop(ink_alpha(tone, if dark { 0.30 } else { 0.24 }, cx), 0.),
                    linear_color_stop(ink_alpha(tone, if dark { 0.24 } else { 0.20 }, cx), 1.),
                )
            } else {
                linear_gradient(
                    90.,
                    linear_color_stop(color, 0.),
                    linear_color_stop(ink_alpha(tone, if dark { 0.86 } else { 0.82 }, cx), 1.),
                )
            };

            div()
                .id(("rules-spectrum-seg", index))
                .debug_selector(move || format!("rules-spectrum-segment-{seg_key}"))
                .h_full()
                .flex_grow(segment.count as f32)
                .min_w_n(radii.min_extent)
                .rounded_l(px(radii.start))
                .rounded_r(px(radii.end))
                .bg(fill)
                .cursor_pointer()
                .role(Role::Button)
                .aria_label(tooltip.clone())
                .when(dimmed, |seg| {
                    seg.hover(|s| s.bg(ink_alpha(tone, if dark { 0.65 } else { 0.55 }, cx)))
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
        .min_w_n(SPECTRUM_MIN_WIDTH)
        .gap_n(5.)
        .child(
            h_flex()
                .debug_selector(|| "rules-spectrum-legend".into())
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap_x_n(space::_2)
                .gap_y_n(space::_2)
                .children(legend_items),
        )
        .child(
            h_flex()
                .debug_selector(|| "rules-spectrum-bar".into())
                .w_full()
                .h_n(SPECTRUM_BAR_HEIGHT)
                .gap_n(1.5)
                .children(bar_segments)
                .surface(
                    Rounding::squircle(radius::MD),
                    Look::new()
                        .fill(ink(c::MUTED, cx))
                        .border(line::HAIRLINE, ink(c::HAIRLINE_SUBTLE, cx))
                        .clip(),
                ),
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
        .h_n(30.)
        .flex_shrink_0()
        .px_n(metrics::PAGE_INSET)
        .gap_n(space::_12)
        .items_center()
        .bg_pane(cx)
        .border_b_1()
        .border_color(hairline)
        .type_style(style::CAPTION)
        .muted_fg(cx);

    match active_tab {
        RulesTab::Rules => base
            .child(div().w_n(52.).flex_shrink_0().child("#"))
            .child(
                div()
                    .w_n(148.)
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
                    .w_n(160.)
                    .flex_shrink_0()
                    .child(tr(lang, "rules.column.target")),
            )
            .child(div().w_n(RULE_COPY_COL_WIDTH).flex_shrink_0())
            .into_any_element(),
        RulesTab::RuleSets => h_flex()
            .w_full()
            .h_n(30.)
            .flex_shrink_0()
            .px_n(metrics::PAGE_INSET)
            .gap_n(space::_8)
            .items_center()
            .bg_pane(cx)
            .border_b_1()
            .border_color(hairline)
            .type_style(style::CAPTION)
            .muted_fg(cx)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(tr(lang, "rules.ruleset.column.name")),
            )
            .child(
                div()
                    .w_n(catalog::COL_SOURCE_WIDTH)
                    .flex_shrink_0()
                    .child(tr(lang, "rules.ruleset.column.source")),
            )
            .child(
                div()
                    .w_n(catalog::COL_STATUS_WIDTH)
                    .flex_shrink_0()
                    .child(tr(lang, "rules.ruleset.column.status")),
            )
            .child(
                div()
                    .w_n(catalog::COL_COUNT_WIDTH)
                    .flex_shrink_0()
                    .text_right()
                    .child(tr(lang, "rules.ruleset.column.count")),
            )
            .child(
                div()
                    .w_n(catalog::COL_UPDATED_WIDTH)
                    .flex_shrink_0()
                    .child(tr(lang, "rules.ruleset.column.updated")),
            )
            .child(
                div()
                    .w_n(catalog::COL_ACTIONS_WIDTH)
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
    let payload_color = if payload_empty {
        ink(c::MUTED_FOREGROUND, cx)
    } else {
        ink(c::FOREGROUND, cx)
    };
    let payload_tip = payload_display.clone();
    let target_tip = rule.proxy.clone();
    let target_tone = classify_target(&rule.proxy).tone();
    let full_rule = format!("{}, {}, {}", rule.kind, rule.payload, rule.proxy);
    let copy_tip = tr(lang, "common.copy");

    h_flex()
        .debug_selector(move || format!("rule-row-{rule_ix}"))
        .relative()
        .h_n(RULE_ROW_HEIGHT)
        .w_full()
        .px_n(metrics::PAGE_INSET)
        .gap_n(space::_12)
        .items_center()
        .overflow_hidden()
        .type_style(style::CHAT)
        .hover(|row| row.bg(ink_alpha(c::ACCENT, 0.72, cx)))
        .child(
            div()
                .w_n(52.)
                .flex_shrink_0()
                .type_style(style::CAPTION.tabular())
                .mono()
                .muted_fg(cx)
                .child(order_label),
        )
        .child(
            div()
                .id(("rule-kind", rule_ix))
                .tooltip(move |window, cx| Tooltip::new(kind_tip.clone()).build(window, cx))
                .w_n(148.)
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
                .child(
                    cell_bridge::fade_text(
                        payload_display,
                        style::NOTE.tabular(),
                        true,
                        payload_color,
                        cx,
                    )
                    .w_full(),
                ),
        )
        .child(
            div()
                .id(("rule-target", rule_ix))
                .tooltip(move |window, cx| Tooltip::new(target_tip.clone()).build(window, cx))
                .w_n(160.)
                .flex_shrink_0()
                .overflow_hidden()
                .flex()
                .items_center()
                .child(target_badge(&rule.proxy, target_tone, cx)),
        )
        .child(
            div()
                .id(("copy-rule-wrap", rule_ix))
                .w_n(RULE_COPY_COL_WIDTH)
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .tooltip(move |window, cx| Tooltip::new(copy_tip).build(window, cx))
                .child(
                    CellButton::new(("copy-rule", rule_ix))
                        .variant(ButtonVariant::Icon)
                        .icon(CellIcon::Copy)
                        .icon_size(I::SM)
                        .on_click(move |_, window, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(full_rule.clone()));
                            window.push_notification(
                                Notification::success(tr(lang, "common.copied")),
                                cx,
                            );
                        }),
                ),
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

fn render_provider_row(
    provider_ix: usize,
    provider: &ProviderSummary,
    core_running: bool,
    updating: bool,
    disabled: bool,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let name = provider.name.clone();
    let name_tip = name.clone();
    let kind = provider.kind;
    let (kind_label, kind_variant) = match kind {
        ProviderKind::Rule => (tr(lang, "rules.provider_kind.rule"), BadgeVariant::Tinted),
        ProviderKind::Proxy => (tr(lang, "rules.provider_kind.proxy"), BadgeVariant::Info),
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
    let (status_label, status_tone) = if core_running {
        (tr(lang, "rules.ruleset.status.loaded"), c::SUCCESS)
    } else {
        (
            tr(lang, "rules.ruleset.status.unloaded"),
            c::MUTED_FOREGROUND,
        )
    };
    let update_entity = cx.entity().downgrade();
    let show_spin = core_running && updatable && updating;
    let btn_id = format!("update-provider-{kind:?}-{name}");
    let spin_id = format!("update-provider-spin-{kind:?}-{name}");

    h_flex()
        .debug_selector(move || format!("provider-row-{provider_ix}"))
        .relative()
        .h_n(PROVIDER_ROW_HEIGHT)
        .w_full()
        .px_n(metrics::PAGE_INSET)
        .gap_n(space::_8)
        .items_center()
        .overflow_hidden()
        .type_style(style::CHAT)
        .hover(|row| row.bg(ink_alpha(c::ACCENT, 0.72, cx)))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_n(space::_8)
                .child(
                    div()
                        .id(("provider-name", provider_ix))
                        .tooltip(move |window, cx| Tooltip::new(name_tip.clone()).build(window, cx))
                        .min_w_0()
                        .flex_shrink(1.)
                        .child(cell_bridge::fade_text(
                            name.clone(),
                            style::BASE,
                            false,
                            ink(c::FOREGROUND, cx),
                            cx,
                        )),
                )
                .child(Badge::new(kind_label).variant(kind_variant)),
        )
        .child(
            div()
                .w_n(catalog::COL_SOURCE_WIDTH)
                .flex_shrink_0()
                .child(cell_bridge::fade_text(
                    vehicle,
                    style::CAPTION,
                    true,
                    ink(c::MUTED_FOREGROUND, cx),
                    cx,
                )),
        )
        .child(
            div()
                .w_n(catalog::COL_STATUS_WIDTH)
                .flex_shrink_0()
                .flex()
                .items_center()
                .child(target_badge(status_label, status_tone, cx)),
        )
        .child(
            div()
                .w_n(catalog::COL_COUNT_WIDTH)
                .flex_shrink_0()
                .text_right()
                .type_style(style::CAPTION.tabular())
                .when(!core_running, |el| el.muted_fg(cx))
                .child(item_count),
        )
        .child(
            div()
                .w_n(catalog::COL_UPDATED_WIDTH)
                .flex_shrink_0()
                .child(cell_bridge::fade_text(
                    updated,
                    style::CAPTION.tabular(),
                    false,
                    ink(c::MUTED_FOREGROUND, cx),
                    cx,
                )),
        )
        .child(
            div()
                .id(("update-provider-wrap", provider_ix))
                .w_n(catalog::COL_ACTIONS_WIDTH)
                .flex_shrink_0()
                .flex()
                .justify_end()
                .when(!updatable, |el| {
                    el.tooltip(move |window, cx| {
                        Tooltip::new(tr(lang, "rules.provider.bundled_hint")).build(window, cx)
                    })
                })
                .child(
                    CellButton::new(btn_id)
                        .variant(ButtonVariant::Secondary)
                        .label(tr(lang, "rules.update"))
                        .disabled(!updatable || disabled)
                        .when(show_spin, |btn| {
                            btn.icon_slot(motion::spinner(
                                spin_id,
                                I::SM,
                                ink(c::FOREGROUND, cx),
                            ))
                        })
                        .on_click(move |_, _, cx| {
                            let _ = update_entity.update(cx, |this, cx| {
                                this.dispatch(
                                    UiAction::UpdateProvider {
                                        kind,
                                        name: name.clone(),
                                    },
                                    cx,
                                );
                            });
                        }),
                ),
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

fn fade_pill(label: String, fg: Hsla, bg: Hsla, dot: bool, cx: &App) -> AnyElement {
    let pad_l = if dot { space::_6 } else { space::_8 };
    h_flex()
        .max_w_full()
        .min_w_0()
        .overflow_hidden()
        .items_center()
        .gap_n(space::_4)
        .py_n(space::_2)
        .pl_n(pad_l)
        .pr_n(space::_8)
        .when(dot, |row| {
            row.child(div().size(px(6.)).flex_none().rounded_full().bg(fg))
        })
        .child(cell_bridge::fade_text(label, style::CAPTION, false, fg, cx))
        .surface(Rounding::capsule(), Look::new().fill(bg))
        .into_any_element()
}

fn rule_kind_badge(kind: &str, accented: bool, cx: &App) -> AnyElement {
    let wash = if cell_theme::is_dark(cx) { 0.16 } else { 0.11 };
    let (fg, bg) = if accented {
        (ink(c::PRIMARY, cx), ink_alpha(c::PRIMARY, wash, cx))
    } else {
        (ink(c::MUTED_FOREGROUND, cx), ink(c::MUTED, cx))
    };
    fade_pill(kind.to_owned(), fg, bg, false, cx)
}

pub(super) fn target_badge(label: &str, tone: Tone, cx: &App) -> AnyElement {
    let wash = if cell_theme::is_dark(cx) { 0.16 } else { 0.11 };
    let (fg, bg, dot) = if tone == c::SUCCESS {
        (ink(c::SUCCESS, cx), ink_alpha(c::SUCCESS, wash, cx), true)
    } else if tone == c::INFO {
        (ink(c::INFO, cx), ink_alpha(c::INFO, wash, cx), true)
    } else if tone == c::WARNING {
        (ink(c::WARNING, cx), ink_alpha(c::WARNING, wash, cx), true)
    } else if tone == c::DESTRUCTIVE {
        (
            ink(c::DESTRUCTIVE_TEXT, cx),
            ink_alpha(c::DESTRUCTIVE, wash, cx),
            false,
        )
    } else if tone == c::PRIMARY {
        (ink(c::PRIMARY, cx), ink_alpha(c::PRIMARY, wash, cx), false)
    } else {
        (ink(c::MUTED_FOREGROUND, cx), ink(c::MUTED, cx), false)
    };
    fade_pill(label.to_owned(), fg, bg, dot, cx)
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
                    .p_n(metrics::PAGE_INSET)
                    .child(super::skeleton_rows(6))
                    .into_any_element();
            }
            let filtered =
                view.filters.active(Page::Rules) || view.rule_layout.category_filter.is_some();
            let empty = Empty::new(tr(
                lang,
                if filtered {
                    "filters.empty"
                } else {
                    "rules.empty.title"
                },
            ))
            .size(EmptySize::Medium)
            .icon(CellIcon::BookOpen)
            .description(tr(
                lang,
                if filtered {
                    "filters.empty.desc"
                } else {
                    "rules.empty.desc"
                },
            ));
            let clear_entity = cx.entity().downgrade();
            v_flex()
                .w_full()
                .items_center()
                .justify_center()
                .child(empty)
                .when(filtered, |col| {
                    col.child(
                        div()
                            .debug_selector(|| "empty-clear-rules-filter".into())
                            .pb_n(space::_24)
                            .child(
                                CellButton::new("empty-clear-rules-filter")
                                    .variant(ButtonVariant::Secondary)
                                    .label(tr(lang, "filters.clear"))
                                    .on_click(move |_, window, cx| {
                                        let _ = clear_entity.update(cx, |this, cx| {
                                            this.rule_layout.category_filter = None;
                                            filters::clear(this, Page::Rules, window, cx);
                                        });
                                    }),
                            ),
                    )
                })
                .into_any_element()
        }
        RulesTab::RuleSets => {
            if refreshing && view.state.rule_sets.is_empty() && view.state.providers.is_empty() {
                return div()
                    .p_n(metrics::PAGE_INSET)
                    .child(super::skeleton_rows(4))
                    .into_any_element();
            }
            let filtered = !view.filters.rules.query.trim().is_empty()
                || view.rule_layout.origin_filter != RuleSetOriginFilter::All;
            let empty = Empty::new(tr(
                lang,
                if filtered {
                    "filters.empty"
                } else {
                    "rules.ruleset.empty.title"
                },
            ))
            .size(EmptySize::Medium)
            .icon(CellIcon::Globe)
            .description(tr(
                lang,
                if filtered {
                    "filters.empty.desc"
                } else {
                    "rules.ruleset.empty.desc"
                },
            ));
            let clear_entity = cx.entity().downgrade();
            let add_entity = cx.entity().downgrade();
            let connected = view.state.connection_notice.is_none();
            v_flex()
                .w_full()
                .items_center()
                .justify_center()
                .child(empty)
                .when(filtered, |col| {
                    col.child(
                        div()
                            .debug_selector(|| "empty-clear-provider-filter".into())
                            .pb_n(space::_24)
                            .child(
                                CellButton::new("empty-clear-provider-filter")
                                    .variant(ButtonVariant::Secondary)
                                    .label(tr(lang, "filters.clear"))
                                    .on_click(move |_, window, cx| {
                                        let _ = clear_entity.update(cx, |this, cx| {
                                            this.rule_layout.category_filter = None;
                                            this.rule_layout.origin_filter =
                                                RuleSetOriginFilter::All;
                                            filters::clear(this, Page::Rules, window, cx);
                                        });
                                    }),
                            ),
                    )
                })
                .when(!filtered && connected, |col| {
                    col.child(
                        div()
                            .debug_selector(|| "empty-add-rule-set".into())
                            .pb_n(space::_24)
                            .child(
                                CellButton::new("empty-add-rule-set")
                                    .variant(ButtonVariant::Primary)
                                    .leading(CellIcon::Plus)
                                    .icon_size(I::SM)
                                    .label(tr(lang, "rules.ruleset.add"))
                                    .on_click(move |_, window, cx| {
                                        let _ = add_entity.update(cx, |this, cx| {
                                            catalog::open_rule_set_editor_dialog(
                                                this, None, window, cx,
                                            );
                                        });
                                    }),
                            ),
                    )
                })
                .into_any_element()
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
    fn provider_changes_refresh_catalog_and_reuse_rule_choices() {
        let mut state = UiState::default();
        state.rule_sets.push(crate::domain::RuleSet {
            id: "local".into(),
            ..Default::default()
        });
        state.providers.push(ProviderSummary {
            name: "local".into(),
            kind: ProviderKind::Rule,
            vehicle: "HTTP".into(),
            updated_at: String::new(),
            item_count: 1,
        });
        let filter = filters::RuleFilter::default();
        let mut layout = RuleLayout::default();
        layout.sync(&state, &filter);
        let options = layout.kind_options.clone();
        assert!(layout.catalog.unmatched.is_empty());
        assert_eq!(layout.catalog.loaded, 1);
        state.providers[0].name = "other".into();
        state.providers_revision += 1;
        layout.sync(&state, &filter);
        assert_eq!(layout.catalog.unmatched, vec![0]);
        assert_eq!(layout.catalog.loaded, 0);
        assert!(Rc::ptr_eq(&layout.kind_options, &options));
        state.rule_sets[0].id = "other".into();
        state.rule_sets_revision += 1;
        layout.sync(&state, &filter);
        assert!(layout.catalog.unmatched.is_empty());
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
                ]
                .into();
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
                std::sync::Arc::make_mut(&mut v.state.rules).push(rule("MATCH", "", "PASS"));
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
                ]
                .into();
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
