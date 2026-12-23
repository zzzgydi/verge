//! Local display filters. No filter changes subscriptions or backend data.
use std::{borrow::Cow, cmp::Ordering, collections::HashSet};

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
};
use gpui_kit::*;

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
    let height = px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT);
    div()
        .debug_selector(move || id.into())
        .flex_1()
        .min_w(px(110.))
        .h(height)
        .child(gpui_kit::Styled::h(
            Input::new(input).small().cleanable(true),
            height,
        ))
}

pub fn count(visible: usize, total: usize, cx: &Context<MainView>) -> impl IntoElement {
    div()
        .px_2()
        .py(px(2.))
        .rounded(px(6.))
        .bg(cx.theme().muted)
        .border_1()
        .border_color(cx.theme().border.opacity(0.75))
        .text_xs()
        .font_medium()
        .font_features(crate::appearance::tabular_nums())
        .text_color(cx.theme().muted_foreground)
        .child(format!("{visible} / {total}"))
}

pub fn clear_button(view: &MainView, page: Page, cx: &mut Context<MainView>) -> Button {
    let id = match page {
        Page::Rules => "clear-rules-filter",
        Page::Connections => "clear-connections-filter",
        _ => "clear-log-filter",
    };
    Button::new(id)
        .debug_selector(move || id.into())
        .small()
        .h(px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT))
        .ghost()
        .label(tr(view.lang(), "filters.clear"))
        .disabled(!view.filters.active(page))
        .on_click(cx.listener(move |view, _, window, cx| clear(view, page, window, cx)))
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
    let value = choice
        .selected
        .as_ref()
        .and_then(|v| choice.options.iter().find(|(key, _)| key == v))
        .map_or(tr(lang, "filters.all"), |(_, label)| label.as_str());
    let label = if choice.page == Page::Logs {
        crate::i18n::fmt_logs_filter(lang, value)
    } else {
        format!("{}: {value}", tr(lang, choice.label))
    };
    let entity = cx.entity().downgrade();
    let id = choice.id;
    Button::new(id)
        .debug_selector(move || id.into())
        .small()
        .h(px(crate::appearance::metrics::TOOLBAR_CONTROL_HEIGHT))
        .outline()
        .max_w(px(145.))
        .dropdown_caret(true)
        .tooltip(label.clone())
        .label(label)
        .dropdown_menu(move |menu, _, _| {
            let options = std::iter::once((None, tr(lang, "filters.all").to_owned())).chain(
                choice
                    .options
                    .iter()
                    .map(|(v, label)| (Some(v.clone()), label.clone())),
            );
            options.fold(
                menu.scrollable(true).max_h(px(300.)),
                |menu, (value, label)| {
                    let entity = entity.clone();
                    menu.item(
                        PopupMenuItem::new(label)
                            .checked(value == choice.selected)
                            .on_click(move |_, _, cx| {
                                let _ = entity.update(cx, |view, cx| {
                                    (choice.set)(view, value.clone());
                                    changed(view, choice.page, cx);
                                });
                            }),
                    )
                },
            )
        })
}
