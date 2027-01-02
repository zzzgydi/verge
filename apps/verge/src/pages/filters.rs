//! Local display filters. No filter changes subscriptions or backend data.
use std::{borrow::Cow, cmp::Ordering, collections::HashSet, rc::Rc, sync::Arc};

use cell_ui::palette as c;
use cell_ui::theme::ink;
use cell_ui::tokens::{icon as I, role, space};
use cell_ui::{
    Align, Icon as CellIcon, Menu, MenuItem, Placement, SearchField, Side, TwExt as _,
    TwSurfaceExt as _, click_row, skin, style,
};
use gpui_kit::component::{
    input::{InputEvent, InputState},
    tooltip::Tooltip,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use crate::cell_bridge;

#[cfg(test)]
use crate::domain::ProviderSummary;
use crate::{
    domain::{Connection, LogEvent, ProxySnapshot, RuleEntry},
    i18n::{Lang, tr},
    ui::Page,
    view::MainView,
};

#[cfg(test)]
mod tests;

pub fn contains_ignore_case(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if needle_lower.is_ascii() {
        let needle = needle_lower.as_bytes();
        let bytes = haystack.as_bytes();
        if needle.len() > bytes.len() {
            return false;
        }
        let first = needle[0];
        let first_upper = first.to_ascii_uppercase();
        let tail = &needle[1..];
        if needle.len() == 1 {
            if bytes.iter().any(|&b| b == first || b == first_upper) {
                return true;
            }
        } else {
            let end = bytes.len() - needle.len();
            let mut ix = 0;
            while ix <= end {
                let b = bytes[ix];
                if (b == first || b == first_upper)
                    && bytes[ix + 1..ix + needle.len()].eq_ignore_ascii_case(tail)
                {
                    return true;
                }
                ix += 1;
            }
        }
        // Only U+212A ('K' -> 'k') and U+017F ('ſ' -> 's') fold non-ASCII to ASCII.
        if haystack.is_ascii() || !needle.iter().any(|&b| b == b'k' || b == b's') {
            return false;
        }
    }
    haystack.to_lowercase().contains(needle_lower)
}

pub fn cmp_ignore_case(left: &str, right: &str) -> Ordering {
    if left.is_ascii() && right.is_ascii() {
        left.bytes()
            .map(|b| b.to_ascii_lowercase())
            .cmp(right.bytes().map(|b| b.to_ascii_lowercase()))
    } else {
        left.to_lowercase().cmp(&right.to_lowercase())
    }
}

/// Pre-split, lowercased terms so multi-row scans allocate once per filter instead of per row.
pub struct QueryTerms(Vec<String>);

impl QueryTerms {
    pub fn new(query: &str) -> Self {
        let mut terms: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        // Evaluate longer (typically more selective) terms first to short-circuit earlier.
        terms.sort_unstable_by_key(|term| std::cmp::Reverse(term.len()));
        terms.dedup();
        Self(terms)
    }

    fn all_in(&self, fields: &[&str]) -> bool {
        self.0
            .iter()
            .all(|term| fields.iter().any(|field| contains_ignore_case(field, term)))
    }

    fn any_in(&self, field: &str) -> bool {
        self.0.iter().any(|term| contains_ignore_case(field, term))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuleFilter {
    pub query: String,
    pub kind: Option<String>,
    pub target: Option<String>,
}
impl RuleFilter {
    pub fn prepare(&self) -> PreparedRuleFilter<'_> {
        PreparedRuleFilter {
            filter: self,
            terms: QueryTerms::new(&self.query),
        }
    }
    #[cfg(test)]
    pub fn matches(&self, rule: &RuleEntry) -> bool {
        self.prepare().matches(rule)
    }
    #[cfg(test)]
    pub fn matches_provider(&self, provider: &ProviderSummary) -> bool {
        self.prepare().matches_provider(provider)
    }
    fn active(&self) -> bool {
        !self.query.trim().is_empty() || self.kind.is_some() || self.target.is_some()
    }
}

pub struct PreparedRuleFilter<'a> {
    filter: &'a RuleFilter,
    terms: QueryTerms,
}
impl PreparedRuleFilter<'_> {
    pub fn matches(&self, rule: &RuleEntry) -> bool {
        self.filter.kind.as_ref().is_none_or(|v| v == &rule.kind)
            && self.filter.target.as_ref().is_none_or(|v| v == &rule.proxy)
            && self.terms.all_in(&[&rule.kind, &rule.payload, &rule.proxy])
    }
    #[cfg(test)]
    pub fn matches_provider(&self, provider: &ProviderSummary) -> bool {
        self.filter.kind.is_none()
            && self.filter.target.is_none()
            && self.terms.all_in(&[&provider.name, &provider.vehicle])
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConnectionOutboundFilter {
    #[default]
    All,
    Proxy,
    Direct,
    Tailscale,
}

pub fn is_tailscale_connection(row: &Connection, proxies: Option<&ProxySnapshot>) -> bool {
    let Some(outbound) = row.chains.first() else {
        return false;
    };
    if let Some(detail) = proxies.and_then(|snapshot| snapshot.proxies.get(outbound)) {
        return crate::domain::is_tailscale_proxy_kind(&detail.kind);
    }
    outbound.eq_ignore_ascii_case(crate::domain::TAILSCALE_PROXY)
}

pub fn is_direct_connection(row: &Connection, proxies: Option<&ProxySnapshot>) -> bool {
    !is_tailscale_connection(row, proxies)
        && (row.chains.is_empty()
            || row
                .chains
                .first()
                .is_some_and(|chain| chain.eq_ignore_ascii_case("direct")))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConnectionFilter {
    pub query: String,
    pub outbound: ConnectionOutboundFilter,
    pub network: Option<String>,
    pub process: Option<String>,
    pub chain: Option<String>,
}
impl ConnectionFilter {
    pub fn prepare_with_proxies<'a>(
        &'a self,
        proxies: Option<&'a ProxySnapshot>,
    ) -> PreparedConnectionFilter<'a> {
        PreparedConnectionFilter {
            filter: self,
            proxies,
            terms: QueryTerms::new(&self.query),
        }
    }
    #[cfg(test)]
    pub fn matches(&self, row: &Connection) -> bool {
        self.prepare_with_proxies(None).matches(row)
    }
    fn active(&self) -> bool {
        !self.query.trim().is_empty()
            || self.outbound != ConnectionOutboundFilter::All
            || self.network.is_some()
            || self.process.is_some()
            || self.chain.is_some()
    }
}

pub struct PreparedConnectionFilter<'a> {
    filter: &'a ConnectionFilter,
    proxies: Option<&'a ProxySnapshot>,
    terms: QueryTerms,
}
impl PreparedConnectionFilter<'_> {
    pub fn matches(&self, row: &Connection) -> bool {
        let outbound_ok = match self.filter.outbound {
            ConnectionOutboundFilter::All => true,
            ConnectionOutboundFilter::Tailscale => is_tailscale_connection(row, self.proxies),
            ConnectionOutboundFilter::Direct => is_direct_connection(row, self.proxies),
            ConnectionOutboundFilter::Proxy => {
                !is_tailscale_connection(row, self.proxies)
                    && !is_direct_connection(row, self.proxies)
            }
        };
        if !outbound_ok {
            return false;
        }
        self.filter
            .network
            .as_ref()
            .is_none_or(|v| row.network.eq_ignore_ascii_case(v))
            && self
                .filter
                .process
                .as_ref()
                .is_none_or(|v| v == &row.process)
            && self
                .filter
                .chain
                .as_ref()
                .is_none_or(|v| row.chains.contains(v) || (row.chains.is_empty() && v == "DIRECT"))
            && self.terms.0.iter().all(|term| {
                [
                    row.process.as_str(),
                    row.host.as_str(),
                    row.destination.as_str(),
                    row.source.as_str(),
                    row.network.as_str(),
                    row.rule.as_str(),
                    row.rule_payload.as_str(),
                ]
                .into_iter()
                .any(|field| contains_ignore_case(field, term))
                    || row
                        .chains
                        .iter()
                        .any(|chain| contains_ignore_case(chain, term))
            })
    }
}

pub fn normalized_level(level: &str) -> Cow<'_, str> {
    if level.eq_ignore_ascii_case("warn") || level.eq_ignore_ascii_case("warning") {
        Cow::Borrowed("warning")
    } else if level.eq_ignore_ascii_case("error") {
        Cow::Borrowed("error")
    } else if level.eq_ignore_ascii_case("info") {
        Cow::Borrowed("info")
    } else if level.eq_ignore_ascii_case("debug") {
        Cow::Borrowed("debug")
    } else if level.eq_ignore_ascii_case("fatal") {
        Cow::Borrowed("fatal")
    } else if level.eq_ignore_ascii_case("panic") {
        Cow::Borrowed("panic")
    } else if level.eq_ignore_ascii_case("trace") {
        Cow::Borrowed("trace")
    } else if !level.bytes().any(|b| b.is_ascii_uppercase()) {
        Cow::Borrowed(level)
    } else {
        Cow::Owned(level.to_ascii_lowercase())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogFilter {
    pub query: String,
    pub exclude: String,
    pub level: Option<String>,
}
impl LogFilter {
    pub fn prepare(&self) -> PreparedLogFilter<'_> {
        PreparedLogFilter {
            filter: self,
            include: QueryTerms::new(&self.query),
            exclude: QueryTerms::new(&self.exclude),
        }
    }
    #[cfg(test)]
    pub fn matches(&self, row: &LogEvent) -> bool {
        self.prepare().matches(row)
    }
    fn active(&self) -> bool {
        !self.query.trim().is_empty() || !self.exclude.trim().is_empty() || self.level.is_some()
    }
}

pub struct PreparedLogFilter<'a> {
    filter: &'a LogFilter,
    include: QueryTerms,
    exclude: QueryTerms,
}
impl PreparedLogFilter<'_> {
    pub fn matches(&self, row: &LogEvent) -> bool {
        let level = normalized_level(&row.level);
        self.filter.level.as_ref().is_none_or(|value| {
            if value == "problems" {
                matches!(level.as_ref(), "warning" | "error" | "fatal" | "panic")
            } else {
                value == level.as_ref()
            }
        }) && self.include.all_in(&[&row.payload])
            && !self.exclude.any_in(&row.payload)
    }
}

pub struct PageFilters {
    pub rules: RuleFilter,
    pub connections: ConnectionFilter,
    pub logs: LogFilter,
    pub rule_search: Entity<InputState>,
    pub connection_search: Entity<InputState>,
    pub log_search: Entity<InputState>,
    pub log_exclude: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}
impl PageFilters {
    pub fn new(window: &mut Window, cx: &mut Context<MainView>) -> Self {
        let inputs = [
            "rules.search",
            "connections.search",
            "logs.search",
            "logs.exclude",
        ]
        .map(|key| cx.new(|cx| InputState::new(window, cx).placeholder(tr(Lang::En, key))));
        let subscriptions = inputs
            .iter()
            .enumerate()
            .map(|(index, input)| {
                cx.subscribe(input, move |view, input, event: &InputEvent, cx| {
                    if !matches!(event, InputEvent::Change) {
                        return;
                    }
                    let query = input.read(cx).value().to_string();
                    let page = match index {
                        0 => {
                            view.filters.rules.query = query;
                            Page::Rules
                        }
                        1 => {
                            view.filters.connections.query = query;
                            Page::Connections
                        }
                        2 => {
                            view.filters.logs.query = query;
                            Page::Logs
                        }
                        _ => {
                            view.filters.logs.exclude = query;
                            Page::Logs
                        }
                    };
                    changed(view, page, cx);
                })
            })
            .collect();
        let [rule_search, connection_search, log_search, log_exclude] = inputs;
        Self {
            rules: Default::default(),
            connections: Default::default(),
            logs: Default::default(),
            rule_search,
            connection_search,
            log_search,
            log_exclude,
            _subscriptions: subscriptions,
        }
    }
    pub fn active(&self, page: Page) -> bool {
        match page {
            Page::Rules => self.rules.active(),
            Page::Connections => self.connections.active(),
            Page::Logs => self.logs.active(),
            _ => false,
        }
    }
}

fn changed(view: &mut MainView, page: Page, cx: &mut Context<MainView>) {
    match page {
        Page::Rules => view.rule_scroll.set_offset(point(px(0.), px(0.))),
        Page::Logs => view.log_scroll.set_offset(point(px(0.), px(0.))),
        Page::Connections => view.sync_connections(cx),
        _ => {}
    }
    cx.notify();
}

pub fn clear(view: &mut MainView, page: Page, window: &mut Window, cx: &mut Context<MainView>) {
    let inputs = match page {
        Page::Rules => {
            view.filters.rules = Default::default();
            vec![view.filters.rule_search.clone()]
        }
        Page::Connections => {
            view.filters.connections = Default::default();
            vec![view.filters.connection_search.clone()]
        }
        Page::Logs => {
            view.filters.logs = Default::default();
            vec![
                view.filters.log_search.clone(),
                view.filters.log_exclude.clone(),
            ]
        }
        _ => vec![],
    };
    for input in inputs {
        input.update(cx, |input, cx| input.set_value("", window, cx));
    }
    changed(view, page, cx);
}

pub fn search(input: &Entity<InputState>, id: &'static str) -> impl IntoElement {
    div()
        .debug_selector(move || id.into())
        .flex_1()
        .min_w(px(110.))
        .child(SearchField::new(input))
}

pub fn choices<'a>(values: impl IntoIterator<Item = Cow<'a, str>>) -> Vec<(String, String)> {
    let mut seen: HashSet<Cow<'a, str>> = HashSet::new();
    for value in values {
        if !seen.contains(&value) {
            seen.insert(value);
        }
    }
    let mut unique: Vec<String> = seen.into_iter().map(Cow::into_owned).collect();
    unique.sort_unstable();
    unique
        .into_iter()
        .map(|value| (value.clone(), value))
        .collect()
}

pub struct Choice {
    pub id: &'static str,
    pub label: &'static str,
    pub page: Page,
    pub selected: Option<String>,
    pub options: Vec<(String, String)>,
    pub set: fn(&mut MainView, Option<String>),
}
#[derive(IntoElement)]
struct ChoiceDropdown {
    id: &'static str,
    lang: Lang,
    label: &'static str,
    page: Page,
    selected: Option<String>,
    options: Vec<(String, String)>,
    entity: WeakEntity<MainView>,
    set: fn(&mut MainView, Option<String>),
}

impl RenderOnce for ChoiceDropdown {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let value = self
            .selected
            .as_ref()
            .and_then(|v| self.options.iter().find(|(key, _)| key == v))
            .map_or_else(|| tr(self.lang, "filters.all"), |(_, label)| label.as_str());
        let label = if self.page == Page::Logs {
            crate::i18n::fmt_logs_filter(self.lang, value)
        } else {
            format!("{}: {value}", tr(self.lang, self.label))
        };
        let tip = label.clone();
        let active = self.selected.is_some();
        let id = self.id;
        let page = self.page;
        let selected = self.selected;
        let entity = self.entity;
        let set = self.set;

        let base_id = Arc::new(ElementId::from(id));
        let child_id = |name: &'static str| ElementId::NamedChild(base_id.clone(), name.into());
        let highlighted: Entity<Option<usize>> =
            window.use_keyed_state(child_id("highlight"), cx, |_, _| None);

        let all_options: Rc<Vec<(Option<String>, String)>> = Rc::new(
            std::iter::once((None, tr(self.lang, "filters.all").to_owned()))
                .chain(
                    self.options
                        .into_iter()
                        .map(|(v, text)| (Some(v), text)),
                )
                .collect(),
        );
        let active_highlight = *highlighted.read(cx);

        let mut is_open_now = false;
        let mut dismiss_for_key: Option<Rc<dyn Fn(&mut Window, &mut App)>> = None;
        let trigger_fg = if active {
            ink(c::FOREGROUND, cx)
        } else {
            ink(c::MUTED_FOREGROUND, cx)
        };
        let trigger_chevron_fg = ink(c::MUTED_FOREGROUND, cx);
        let trigger_ring_fg = ink(c::RING, cx);
        let trigger_base_look = skin::secondary(cx);
        let trigger_fade_label = cell_bridge::fade_text(label, style::LABEL, false, trigger_fg, cx)
            .flex_1()
            .min_w_0();

        let dropdown = cell_bridge::cell_dropdown(
            id,
            Placement::new(Side::Below, Align::Start).gap(space::_6),
            window,
            cx,
            |is_open, toggle| {
                is_open_now = is_open;
                let hl_reset = highlighted.clone();
                let toggle_cb: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)> =
                    Rc::new(move |ev, window, cx| {
                        hl_reset.update(cx, |h, _| *h = None);
                        toggle(ev, window, cx);
                    });
                let mut look = trigger_base_look;
                if is_open || active {
                    look = look.border(role::line::HAIRLINE, trigger_ring_fg);
                }
                let trigger = click_row(child_id("trigger"), space::_6)
                    .h_n(role::control::SMALL)
                    .max_w(px(180.))
                    .min_w_0()
                    .overflow_hidden()
                    .px_n(space::_12)
                    .type_style(style::LABEL)
                    .text_color(trigger_fg)
                    .child(trigger_fade_label)
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(CellIcon::ChevronDown.el(I::XS, trigger_chevron_fg)),
                    )
                    .on_click(move |ev, window, cx| toggle_cb(ev, window, cx))
                    .capsule_look(look);
                div()
                    .id(child_id("tip"))
                    .flex_none()
                    .max_w(px(180.))
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .child(trigger)
                    .into_any_element()
            },
            |dismiss| {
                dismiss_for_key = Some(dismiss.clone());
                let mut menu = Menu::new(child_id("menu")).width(200.);
                for (ix, (val, text)) in all_options.iter().enumerate() {
                    let checked = *val == selected;
                    let is_hl = active_highlight == Some(ix);
                    let val = val.clone();
                    let entity = entity.clone();
                    let dismiss = dismiss.clone();
                    let hl_click = highlighted.clone();
                    menu = menu.item(
                        MenuItem::new(
                            ElementId::NamedInteger(format!("{id}-opt").into(), ix as u64),
                            text.clone(),
                        )
                        .active(checked || is_hl)
                        .trailing(checked.then_some(CellIcon::Check))
                        .on_click(move |_, window, cx| {
                            hl_click.update(cx, |h, _| *h = None);
                            dismiss(window, cx);
                            let _ = entity.update(cx, |view, cx| {
                                (set)(view, val.clone());
                                changed(view, page, cx);
                            });
                        }),
                    );
                }
                menu
            },
        );

        div()
            .debug_selector(move || id.into())
            .flex_shrink_0()
            .max_w(px(180.))
            .when(is_open_now, |d| {
                let options = all_options.clone();
                let highlighted = highlighted.clone();
                let entity = entity.clone();
                let dismiss = dismiss_for_key.clone();
                d.on_key_down(move |ev: &KeyDownEvent, window, cx| {
                    if options.is_empty() {
                        return;
                    }
                    match ev.keystroke.key.as_str() {
                        "down" => {
                            cx.stop_propagation();
                            let len = options.len();
                            highlighted.update(cx, |h, cx| {
                                *h = Some(match *h {
                                    None => 0,
                                    Some(i) => (i + 1) % len,
                                });
                                cx.notify();
                            });
                            window.refresh();
                        }
                        "up" => {
                            cx.stop_propagation();
                            let len = options.len();
                            highlighted.update(cx, |h, cx| {
                                *h = Some(match *h {
                                    None | Some(0) => len - 1,
                                    Some(i) => i - 1,
                                });
                                cx.notify();
                            });
                            window.refresh();
                        }
                        "enter" => {
                            if let Some(ix) = *highlighted.read(cx)
                                && let Some((value, _)) = options.get(ix)
                            {
                                cx.stop_propagation();
                                highlighted.update(cx, |h, _| *h = None);
                                if let Some(dismiss) = &dismiss {
                                    dismiss(window, cx);
                                }
                                let value = value.clone();
                                let _ = entity.update(cx, |view, cx| {
                                    (set)(view, value);
                                    changed(view, page, cx);
                                });
                            }
                        }
                        _ => {}
                    }
                })
            })
            .child(dropdown)
    }
}

pub fn choice(view: &MainView, mut choice: Choice, cx: &mut Context<MainView>) -> impl IntoElement {
    let lang = view.lang();
    // Keep a vanished live value visible until the user explicitly clears it.
    if let Some(selected) = &choice.selected
        && !choice.options.iter().any(|(value, _)| value == selected)
    {
        let label = if choice.id == "connections-process" && selected.is_empty() {
            tr(lang, "connections.unknown_process").to_owned()
        } else {
            selected.clone()
        };
        choice.options.push((selected.clone(), label));
    }
    ChoiceDropdown {
        id: choice.id,
        lang,
        label: choice.label,
        page: choice.page,
        selected: choice.selected,
        options: choice.options,
        entity: cx.entity().downgrade(),
        set: choice.set,
    }
}
