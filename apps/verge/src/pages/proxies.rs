mod model;
mod rows;
#[cfg(test)]
mod tests;
mod tools;

use super::components::{PageHeader, mode_selector, panel};
use crate::{
    appearance::{self, metrics},
    domain::{
        AppError, ProfileId, ProxySnapshot, RunMode, TailscaleOutboundMode, TailscaleSettings,
        TailscaleStatus, tailscale_outbound_mode,
    },
    i18n::{Lang, fmt, tr},
    ui::{UiAction, UiState},
    view::MainView,
};
use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, StyledExt as _, VirtualListScrollHandle,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    scroll::Scrollbar,
    tooltip::Tooltip,
    v_flex, v_virtual_list,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use model::Row;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    rc::Rc,
    sync::Arc,
};

fn resolve_leaf_in<'a>(snapshot: &'a ProxySnapshot, start: &'a str) -> &'a str {
    let mut current = start;
    let mut visited: Vec<&str> = Vec::with_capacity(8);
    for _ in 0..8 {
        visited.push(current);
        let next = snapshot
            .proxies
            .get(current)
            .and_then(|detail| detail.selected.as_deref())
            .or_else(|| {
                snapshot
                    .groups
                    .iter()
                    .find(|group| group.name == current)
                    .and_then(|group| group.selected.as_deref())
            });
        let Some(next) = next else {
            break;
        };
        if visited.contains(&next) {
            break;
        }
        current = next;
    }
    current
}

pub(super) struct ResolvedRoute<'a> {
    pub(super) leaf: String,
    pub(super) chained: bool,
    pub(super) delay: Option<u32>,
    pub(super) error: Option<&'a AppError>,
    pub(super) pending: bool,
    pub(super) tailscale_mode: TailscaleOutboundMode,
}

#[derive(Default)]
pub(super) struct GroupStats {
    pub(super) testable: usize,
    pub(super) fast: usize,
    pub(super) medium: usize,
    pub(super) slow: usize,
    pub(super) failed: usize,
    pub(super) queued: usize,
    pub(super) fastest: Option<(String, u32)>,
}

impl GroupStats {
    pub(super) fn tested(&self) -> usize {
        self.fast + self.medium + self.slow + self.failed
    }
}

/// Retained page state. Only visible cards are constructed by the virtual list.
pub struct ProxyPage {
    actions: WeakEntity<MainView>,
    pub(super) kubai_icons: Entity<crate::kubai_icons::KubaiIcons>,
    snapshot: Arc<ProxySnapshot>,
    mode: Option<RunMode>,
    profile: Option<ProfileId>,
    revision: u64,
    core_status: crate::ui::CoreStatus,
    disconnected: bool,
    loading: bool,
    lang: Lang,
    expanded: HashSet<String>,
    pub search: Entity<InputState>,
    query: String,
    filter_collapsed: HashSet<String>,
    pub scroll: VirtualListScrollHandle,
    rows: Rc<Vec<Row>>,
    sizes: Rc<Vec<Size<Pixels>>>,
    columns: usize,
    node_focus: FocusHandle,
    cursor: Option<(usize, usize)>,
    delays: HashMap<String, u32>,
    delay_errors: HashMap<String, AppError>,
    pending: HashSet<String>,
    tailscale_settings: Option<TailscaleSettings>,
    tailscale_status: TailscaleStatus,
    group_filters: HashMap<String, tools::GroupFilter>,
    group_searches: HashMap<String, Entity<InputState>>,
    group_subscriptions: HashMap<String, Subscription>,
    search_lang: Lang,
    animation: HashMap<String, f32>,
    animation_task: Option<Task<()>>,
    prepare_task: Option<Task<()>>,
    test_queue: VecDeque<String>,
    test_queued: HashSet<String>,
    test_reserved: HashSet<String>,
    batch_targets: HashSet<String>,
    _subscriptions: Vec<Subscription>,
}

impl ProxyPage {
    pub fn new(
        actions: WeakEntity<MainView>,
        kubai_icons: Entity<crate::kubai_icons::KubaiIcons>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr(Lang::En, "proxies.search")));
        let subscription = cx.subscribe(&search, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.query = input.read(cx).value().to_string();
                this.filter_collapsed.clear();
                this.rebuild();
                this.scroll.set_offset(point(px(0.), px(0.)));
                cx.notify();
            }
        });
        let bounds = cx.observe_window_bounds(window, |this, window, cx| {
            let columns = Self::columns(window);
            if columns != this.columns {
                this.columns = columns;
                this.rebuild();
                cx.notify();
            }
        });
        Self {
            actions,
            kubai_icons,
            snapshot: Arc::default(),
            mode: None,
            profile: None,
            revision: 0,
            core_status: crate::ui::CoreStatus::Unknown,
            disconnected: false,
            loading: false,
            lang: Lang::En,
            expanded: HashSet::new(),
            search,
            query: String::new(),
            filter_collapsed: HashSet::new(),
            scroll: VirtualListScrollHandle::new(),
            rows: Rc::default(),
            sizes: Rc::default(),
            columns: Self::columns(window),
            node_focus: cx.focus_handle(),
            cursor: None,
            delays: HashMap::new(),
            delay_errors: HashMap::new(),
            pending: HashSet::new(),
            tailscale_settings: None,
            tailscale_status: TailscaleStatus::default(),
            group_filters: HashMap::new(),
            group_searches: HashMap::new(),
            group_subscriptions: HashMap::new(),
            search_lang: Lang::En,
            animation: HashMap::new(),
            animation_task: None,
            prepare_task: None,
            test_queue: VecDeque::new(),
            test_queued: HashSet::new(),
            test_reserved: HashSet::new(),
            batch_targets: HashSet::new(),
            _subscriptions: vec![subscription, bounds],
        }
    }

    fn keyboard_nodes(&self) -> impl Iterator<Item = (usize, usize, usize)> + '_ {
        self.rows.iter().enumerate().flat_map(move |(row, entry)| {
            let (group, members) = match entry {
                Row::Nodes { group, members } => (*group, members.as_slice()),
                _ => (0, [].as_slice()),
            };
            members
                .iter()
                .copied()
                .filter(move |&member| {
                    let entry = &self.snapshot.groups[group];
                    matches!(entry.kind.as_str(), "Selector" | "URLTest" | "Fallback")
                        && self.snapshot.proxies.contains_key(&entry.members[member])
                })
                .map(move |member| (row, group, member))
        })
    }

    fn keyboard_cursor(&self) -> Option<(usize, usize)> {
        let top = -self.scroll.offset().y;
        let bottom = top + self.scroll.bounds().size.height;
        let mut y = px(0.);
        let mut first = self.rows.len();
        let mut end = self.rows.len();
        for (index, size) in self.sizes.iter().enumerate() {
            if y >= bottom {
                end = index;
                break;
            }
            if y + size.height > top && first == self.rows.len() {
                first = index;
            }
            y += size.height;
        }
        let visible = |row: usize| (first..end).contains(&row);
        let current = self.cursor.and_then(|cursor| {
            self.keyboard_nodes()
                .find(|&(row, group, member)| (group, member) == cursor && visible(row))
        });
        current
            .or_else(|| self.keyboard_nodes().find(|&(row, _, _)| visible(row)))
            .map(|(_, group, member)| (group, member))
    }

    fn move_cursor(
        &mut self,
        group: usize,
        member: usize,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let nodes: Vec<_> = self.keyboard_nodes().collect();
        let Some(index) = nodes
            .iter()
            .position(|(_, g, m)| (*g, *m) == (group, member))
        else {
            return;
        };
        let step = if matches!(key, "up" | "down") {
            self.columns
        } else {
            1
        };
        let next = if matches!(key, "up" | "left") {
            index.saturating_sub(step)
        } else {
            (index + step).min(nodes.len() - 1)
        };
        let (row, group, member) = nodes[next];
        self.cursor = Some((group, member));
        let top = self
            .sizes
            .iter()
            .take(row)
            .map(|size| size.height)
            .sum::<Pixels>();
        let bottom = top + self.sizes[row].height;
        let viewport_top = -self.scroll.offset().y;
        let height = self.scroll.bounds().size.height;
        if top < viewport_top {
            self.scroll.set_offset(point(px(0.), -top));
        } else if bottom > viewport_top + height {
            self.scroll.set_offset(point(px(0.), height - bottom));
        }
        self.node_focus.focus(window, cx);
        cx.notify();
    }

    fn columns(window: &Window) -> usize {
        if window.viewport_size().width >= px(1080.) {
            2
        } else {
            1
        }
    }

    pub fn sync(&mut self, state: &UiState, lang: Lang, cx: &mut Context<Self>) {
        let layout_changed = !Arc::ptr_eq(&self.snapshot, &state.proxies)
            || self.mode != state.mode
            || self.profile != state.selected_profile;
        let loading = state.pending.contains("proxy_groups");
        let disconnected = state.connection_notice.is_some();
        let next_tailscale = state.tailscale_settings();
        let tailscale_changed = self.tailscale_settings.as_ref() != next_tailscale
            || self.tailscale_status != state.tailscale_status;
        let changed = self.core_status != state.core_status
            || self.disconnected != disconnected
            || self.loading != loading
            || layout_changed
            || tailscale_changed
            || self.revision != state.proxy_revision
            || self.lang != lang
            || self.pending != state.delay_pending;
        if !changed {
            return;
        }
        if layout_changed {
            self.cursor = None;
        }
        if self.profile != state.selected_profile {
            self.expanded.clear();
            self.group_filters.clear();
            self.group_searches.clear();
            self.group_subscriptions.clear();
            self.animation.clear();
            self.test_queue.clear();
            self.test_queued.clear();
            self.batch_targets.clear();
        }
        if self.mode != state.mode || self.profile != state.selected_profile {
            self.scroll.set_offset(point(px(0.), px(0.)));
        }
        if self.mode != state.mode || disconnected {
            self.animation.clear();
            self.animation_task = None;
            self.test_queue.clear();
            self.test_queued.clear();
            self.batch_targets.clear();
        } else if state.core_status == crate::ui::CoreStatus::Offline {
            self.test_queue.clear();
            self.test_queued.clear();
            self.batch_targets.clear();
        }
        self.core_status = state.core_status;
        self.disconnected = disconnected;
        self.loading = loading;
        self.snapshot = state.proxies.clone();
        self.tailscale_settings = next_tailscale.cloned();
        self.tailscale_status = state.tailscale_status.clone();
        if layout_changed || self.lang != lang {
            self.prepare_task = Some(cx.spawn(async move |page, cx| {
                let _ = page.update_in(cx, |page, window, cx| {
                    page.ensure_group_searches(window, cx);
                    cx.notify();
                });
            }));
        }
        self.group_searches
            .retain(|name, _| self.snapshot.groups.iter().any(|g| &g.name == name));
        self.group_subscriptions
            .retain(|name, _| self.group_searches.contains_key(name));
        self.group_filters
            .retain(|name, _| self.group_searches.contains_key(name));
        let snapshot = &self.snapshot;
        let tailscale = self.tailscale_settings.as_ref();
        let is_testable = |name: &String| {
            if !snapshot.proxies.contains_key(name) {
                return false;
            }
            let leaf = resolve_leaf_in(snapshot, name);
            snapshot.proxies.get(leaf).is_none_or(|detail| {
                tailscale_outbound_mode(leaf, detail, tailscale)
                    != TailscaleOutboundMode::TailnetOnly
            })
        };
        self.test_queue.retain(is_testable);
        self.test_queued.retain(is_testable);
        self.batch_targets.retain(is_testable);
        self.mode = state.mode;
        self.profile = state.selected_profile.clone();
        self.revision = state.proxy_revision;
        self.lang = lang;
        self.delays.clone_from(&state.delays);
        self.delay_errors.clone_from(&state.delay_errors);
        self.test_reserved
            .retain(|name| !state.delay_pending.contains(name) && is_testable(name));
        self.pending.clone_from(&state.delay_pending);
        self.pending.extend(self.test_reserved.iter().cloned());
        self.prune_finished_batch();
        self.expanded
            .retain(|name| self.snapshot.groups.iter().any(|g| &g.name == name));
        if layout_changed || !self.group_filters.is_empty() {
            self.rebuild();
        }
        if !self.tests_blocked() {
            self.pump_tests(cx);
        }
        self.prune_finished_batch();
        cx.notify();
    }

    pub(super) fn tests_blocked(&self) -> bool {
        self.disconnected || self.core_status == crate::ui::CoreStatus::Offline
    }

    pub(super) fn tailscale_mode(&self, name: &str) -> TailscaleOutboundMode {
        self.snapshot
            .proxies
            .get(name)
            .map_or(TailscaleOutboundMode::NotTailscale, |detail| {
                tailscale_outbound_mode(name, detail, self.tailscale_settings.as_ref())
            })
    }

    pub(super) fn is_tailnet_only(&self, name: &str) -> bool {
        let leaf = resolve_leaf_in(&self.snapshot, name);
        self.tailscale_mode(leaf) == TailscaleOutboundMode::TailnetOnly
    }

    pub(super) fn is_delay_testable(&self, name: &str) -> bool {
        self.snapshot.proxies.contains_key(name) && !self.is_tailnet_only(name)
    }

    fn rebuild(&mut self) {
        let mut visible = self.expanded.clone();
        visible.extend(self.animation.keys().cloned());
        let collapsed = self
            .filter_collapsed
            .iter()
            .filter(|name| !self.animation.contains_key(*name))
            .cloned()
            .collect();
        let rows = model::rows(
            &self.snapshot,
            self.mode,
            &visible,
            &self.query,
            &collapsed,
            self.columns,
        );
        let rows = self.filter_rows(rows);
        self.rows = Rc::new(rows);
        self.rebuild_sizes();
    }

    fn rebuild_sizes(&mut self) {
        self.sizes = Rc::new(
            self.rows
                .iter()
                .map(|row| size(px(0.), px(self.row_height(row))))
                .collect(),
        );
    }

    fn is_expanded(&self, name: &str) -> bool {
        if self.query.trim().is_empty() {
            self.expanded.contains(name)
        } else {
            !self.filter_collapsed.contains(name)
        }
    }

    fn row_height(&self, row: &Row) -> f32 {
        let group = match row {
            Row::Group(_) => return row.height(),
            Row::Toolbar(g) | Row::Nodes { group: g, .. } => *g,
        };
        row.height()
            * self
                .animation
                .get(&self.snapshot.groups[group].name)
                .copied()
                .unwrap_or(1.)
    }

    fn toggle(&mut self, group: usize, cx: &mut Context<Self>) {
        let name = self.snapshot.groups[group].name.clone();
        let was_open = self.is_expanded(&name);
        if !self.query.trim().is_empty() {
            if !self.filter_collapsed.remove(&name) {
                self.filter_collapsed.insert(name.clone());
            }
        } else if !self.expanded.remove(&name) {
            self.expanded.insert(name.clone());
        }
        if !cx.reduce_motion() {
            self.animation
                .entry(name)
                .or_insert(if was_open { 1. } else { 0.01 });
            self.animate(cx);
        }
        self.rebuild();
        cx.notify();
    }

    fn animate(&mut self, cx: &mut Context<Self>) {
        self.animation_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(16))
                    .await;
                let Ok(active) = this.update(cx, |this, cx| {
                    let query_empty = this.query.trim().is_empty();
                    let mut finished = false;
                    this.animation.retain(|name, progress| {
                        let open = if query_empty {
                            this.expanded.contains(name)
                        } else {
                            !this.filter_collapsed.contains(name)
                        };
                        let target = if open { 1. } else { 0. };
                        *progress += (target - *progress).clamp(-0.1, 0.1);
                        if (*progress - target).abs() < 0.001 {
                            finished = true;
                            false
                        } else {
                            true
                        }
                    });
                    if finished {
                        this.rebuild();
                    } else {
                        this.rebuild_sizes();
                    }
                    cx.notify();
                    !this.animation.is_empty()
                }) else {
                    break;
                };
                if !active {
                    break;
                }
            }
        }));
    }

    fn locate(&mut self, group: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.snapshot.groups[group].selected.is_none() {
            return;
        }
        self.animation.clear();
        let name = self.snapshot.groups[group].name.clone();
        self.group_filters.remove(&name);
        if let Some(input) = self.group_searches.get(&name) {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.query.clear();
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.expanded
            .insert(self.snapshot.groups[group].name.clone());
        self.rebuild();
        if let Some(ix) = model::selected_row(&self.snapshot, &self.rows, group) {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Center);
        }
        cx.notify();
    }

    fn dispatch(&self, action: UiAction, cx: &mut Context<Self>) {
        let actions = self.actions.clone();
        cx.defer(move |cx| {
            let _ = actions.update(cx, |view, cx| {
                if let UiAction::Navigate(page) = action {
                    view.navigate(page, cx);
                } else {
                    view.dispatch(action, cx);
                }
            });
        });
    }

    pub(super) fn effective_delay(&self, name: &str) -> Option<u32> {
        if self.is_tailnet_only(name) {
            return None;
        }
        self.delays
            .get(name)
            .copied()
            .or_else(|| self.snapshot.proxies.get(name).and_then(|p| p.delay))
    }

    pub(super) fn resolve_route(&self, start: &str) -> ResolvedRoute<'_> {
        let current = resolve_leaf_in(&self.snapshot, start);
        let tailscale_mode = self.tailscale_mode(current);
        let tailnet_only = tailscale_mode == TailscaleOutboundMode::TailnetOnly;
        let delay = if tailnet_only {
            None
        } else {
            self.effective_delay(current)
        };
        let error = if tailnet_only {
            None
        } else {
            self.delay_errors.get(current)
        };
        let pending = !tailnet_only && self.pending.contains(current);
        ResolvedRoute {
            leaf: current.to_owned(),
            chained: current != start,
            delay,
            error,
            pending,
            tailscale_mode,
        }
    }

    pub(super) fn group_stats(&self, group: usize) -> GroupStats {
        let entry = &self.snapshot.groups[group];
        let mut stats = GroupStats::default();
        for member in &entry.members {
            let has_detail = self.snapshot.proxies.contains_key(member);
            if self.is_tailnet_only(member) {
                continue;
            }
            if has_detail {
                stats.testable += 1;
            }
            if self.test_queued.contains(member) {
                stats.queued += 1;
            }
            let direct_error = self.delay_errors.contains_key(member);
            let direct_delay = self.effective_delay(member);
            if direct_error || direct_delay == Some(0) {
                stats.failed += 1;
            } else if let Some(ms) = direct_delay {
                if ms < 200 {
                    stats.fast += 1;
                } else if ms < 500 {
                    stats.medium += 1;
                } else {
                    stats.slow += 1;
                }
                if has_detail && stats.fastest.as_ref().is_none_or(|(_, best)| ms < *best) {
                    stats.fastest = Some((member.clone(), ms));
                }
            }
        }
        stats
    }

    pub(super) fn visible_rule_groups(&self) -> Vec<usize> {
        self.snapshot
            .groups
            .iter()
            .enumerate()
            .filter_map(|(index, group)| {
                (group.name != "GLOBAL"
                    && !self
                        .snapshot
                        .proxies
                        .get(&group.name)
                        .is_some_and(|p| p.hidden))
                .then_some(index)
            })
            .collect()
    }

    pub(super) fn group_index_by_name(&self, name: &str) -> Option<usize> {
        self.snapshot
            .groups
            .iter()
            .position(|group| group.name == name)
            .filter(|&index| {
                let group = &self.snapshot.groups[index];
                group.name != "GLOBAL"
                    && !self
                        .snapshot
                        .proxies
                        .get(&group.name)
                        .is_some_and(|p| p.hidden)
            })
    }

    pub(super) fn expand_all(&mut self, cx: &mut Context<Self>) {
        self.animation.clear();
        self.animation_task = None;
        self.filter_collapsed.clear();
        for index in self.visible_rule_groups() {
            self.expanded
                .insert(self.snapshot.groups[index].name.clone());
        }
        self.rebuild();
        cx.notify();
    }

    pub(super) fn collapse_all(&mut self, cx: &mut Context<Self>) {
        let opened: Vec<_> = self
            .snapshot
            .groups
            .iter()
            .filter(|g| self.is_expanded(&g.name))
            .map(|g| g.name.clone())
            .collect();
        if !cx.reduce_motion() {
            for name in opened {
                self.animation.entry(name).or_insert(1.);
            }
            self.animate(cx);
        }
        self.expanded.clear();
        self.filter_collapsed
            .extend(self.snapshot.groups.iter().map(|g| g.name.clone()));
        self.rebuild();
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    pub(super) fn jump_to_group(&mut self, group_index: usize, cx: &mut Context<Self>) {
        let Some(group) = self.snapshot.groups.get(group_index) else {
            return;
        };
        let name = group.name.clone();
        self.animation.clear();
        self.animation_task = None;
        self.filter_collapsed.remove(&name);
        self.expanded.insert(name);
        self.rebuild();
        if let Some(row_ix) = self
            .rows
            .iter()
            .position(|row| matches!(row, Row::Group(index) if *index == group_index))
        {
            self.scroll.scroll_to_item(row_ix, ScrollStrategy::Top);
        }
        cx.notify();
    }

    pub(super) fn test_all_visible_groups(&mut self, cx: &mut Context<Self>) {
        if self.tests_blocked() {
            return;
        }
        self.prune_finished_batch();
        let groups = self.visible_rule_groups();
        for group in groups {
            for name in &self.snapshot.groups[group].members {
                if self.is_delay_testable(name)
                    && !self.pending.contains(name)
                    && self.test_queued.insert(name.clone())
                {
                    self.test_queue.push_back(name.clone());
                    self.batch_targets.insert(name.clone());
                }
            }
        }
        self.pump_tests(cx);
        cx.notify();
    }

    pub(crate) fn test_all_nodes(&mut self, cx: &mut Context<Self>) {
        if self.tests_blocked() {
            return;
        }
        self.prune_finished_batch();
        for name in crate::pages::home::nodes::testable_node_names(
            &self.snapshot,
            self.tailscale_settings.as_ref(),
        ) {
            if !self.pending.contains(&name) && self.test_queued.insert(name.clone()) {
                self.test_queue.push_back(name.clone());
                self.batch_targets.insert(name);
            }
        }
        self.pump_tests(cx);
        cx.notify();
    }

    pub(crate) fn batch_progress(&self) -> Option<(usize, usize)> {
        if self.batch_targets.is_empty() {
            return None;
        }
        let remaining = self
            .batch_targets
            .iter()
            .filter(|name| self.test_queued.contains(*name) || self.pending.contains(*name))
            .count();
        (remaining > 0).then(|| {
            let total = self.batch_targets.len();
            (total.saturating_sub(remaining), total)
        })
    }

    pub(crate) fn queued_test_count(&self) -> usize {
        self.test_queue.len()
    }

    pub(super) fn prune_finished_batch(&mut self) {
        if !self.batch_targets.is_empty() && self.batch_progress().is_none() {
            self.batch_targets.clear();
        }
    }

    pub(super) fn cancel_group_tests(&mut self, group: usize, cx: &mut Context<Self>) {
        let Some(entry) = self.snapshot.groups.get(group) else {
            return;
        };
        let members: HashSet<&str> = entry.members.iter().map(String::as_str).collect();
        self.test_queue
            .retain(|name| !members.contains(name.as_str()));
        self.test_queued
            .retain(|name| !members.contains(name.as_str()));
        self.batch_targets
            .retain(|name| !members.contains(name.as_str()));
        self.prune_finished_batch();
        cx.notify();
    }

    pub(crate) fn cancel_all_tests(&mut self, cx: &mut Context<Self>) {
        self.test_queue.clear();
        self.test_queued.clear();
        self.batch_targets.clear();
        cx.notify();
    }

    pub(super) fn pick_fastest(&mut self, group: usize, cx: &mut Context<Self>) {
        let Some(entry) = self.snapshot.groups.get(group) else {
            return;
        };
        if entry.kind != "Selector" {
            return;
        }
        let stats = self.group_stats(group);
        let Some((fastest, _)) = stats.fastest else {
            return;
        };
        if entry.selected.as_deref() == Some(fastest.as_str()) {
            return;
        }
        self.dispatch(
            UiAction::SelectProxy {
                group: entry.name.clone(),
                proxy: fastest,
            },
            cx,
        );
    }
}

impl Render for ProxyPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity().downgrade();
        let current_columns = self.columns;
        let measure_width = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let width = bounds.size.width;
                let columns = if width >= px(780.) { 2 } else { 1 };
                if current_columns == columns {
                    return;
                }
                let entity = entity.clone();
                window.on_next_frame(move |_, cx| {
                    let _ = entity.update(cx, |page, cx| {
                        if page.columns != columns {
                            page.columns = columns;
                            page.rebuild();
                            cx.notify();
                        }
                    });
                });
            },
        )
        .absolute()
        .size_full();
        let global = self.mode == Some(RunMode::Global);
        let direct = self.mode == Some(RunMode::Direct);
        let global_index = self
            .snapshot
            .groups
            .iter()
            .position(|group| group.name == "GLOBAL");
        let visible_groups = if !global && !direct {
            self.visible_rule_groups()
        } else {
            Vec::new()
        };
        let queued_total = self.test_queue.len();
        let batch_progress = self.batch_progress();
        let any_collapsed = visible_groups
            .iter()
            .any(|&ix| !self.is_expanded(&self.snapshot.groups[ix].name));
        let toolbar = h_flex()
            .gap_2()
            .items_center()
            .flex_shrink_0()
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.search)
                        .cleanable(true)
                        .prefix(Icon::new(IconName::Search).size_4()),
                ),
            )
            .when(
                batch_progress.is_some() || (!global && !direct && !visible_groups.is_empty()),
                |this| {
                    let lang = self.lang;
                    let icons = self.kubai_icons.clone();
                    let test_all_slot = crate::kubai_icons::KubaiIconSlot::Toolbar(
                        crate::kubai_icons::ToolbarIconSlot::ProxiesTestAll,
                    );
                    this.child(if let Some((done, total)) = batch_progress {
                        if queued_total > 0 {
                            crate::kubai_icons::attach_kubai_button_icon(
                                Button::new("stop-all-tests")
                                    .debug_selector(|| "stop-all-tests".into())
                                    .small()
                                    .h(px(metrics::CONTROL))
                                    .danger()
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.cancel_all_tests(cx)),
                                    ),
                                icons.clone(),
                                test_all_slot,
                                crate::kubai_icons::KubaiLineIcon::CircleStop,
                                px(14.),
                                Some(
                                    fmt(
                                        lang,
                                        "proxies.testing_progress",
                                        &[
                                            ("done", &done.to_string()),
                                            ("total", &total.to_string()),
                                        ],
                                    )
                                    .into(),
                                ),
                                false,
                                false,
                            )
                        } else {
                            crate::kubai_icons::attach_kubai_button_icon(
                                Button::new("batch-finishing")
                                    .debug_selector(|| "batch-finishing".into())
                                    .small()
                                    .h(px(metrics::CONTROL))
                                    .outline(),
                                icons.clone(),
                                test_all_slot,
                                crate::kubai_icons::KubaiLineIcon::Gauge,
                                px(14.),
                                Some(format!("{done}/{total}").into()),
                                true,
                                false,
                            )
                        }
                    } else {
                        crate::kubai_icons::attach_kubai_button_icon(
                            Button::new("test-all-groups")
                                .debug_selector(|| "test-all-groups".into())
                                .small()
                                .h(px(metrics::CONTROL))
                                .outline()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.test_all_visible_groups(cx);
                                })),
                            icons.clone(),
                            test_all_slot,
                            crate::kubai_icons::KubaiLineIcon::Gauge,
                            px(14.),
                            Some(tr(lang, "proxies.test_all_groups").into()),
                            self.tests_blocked(),
                            false,
                        )
                    })
                },
            )
            .when(!global && !direct && !visible_groups.is_empty(), |this| {
                let lang = self.lang;
                let icons = self.kubai_icons.clone();
                this.child(
                    h_flex()
                        .h(px(metrics::CONTROL))
                        .p(px(2.))
                        .gap(px(2.))
                        .rounded(px(8.))
                        .bg(cx.theme().muted)
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(
                            crate::kubai_icons::attach_kubai_button_icon(
                                Button::new("expand-proxies")
                                    .small()
                                    .debug_selector(|| "expand-proxies".into())
                                    .accessibility_label(tr(lang, "proxies.expand_all"))
                                    .tooltip(tr(lang, "proxies.expand_all"))
                                    .w(px(28.))
                                    .h_full()
                                    .rounded(px(6.))
                                    .ghost()
                                    .on_click(cx.listener(|this, _, _, cx| this.expand_all(cx))),
                                icons.clone(),
                                crate::kubai_icons::KubaiIconSlot::Toolbar(
                                    crate::kubai_icons::ToolbarIconSlot::ProxiesExpandAll,
                                ),
                                crate::kubai_icons::KubaiLineIcon::ChevronsUpDown,
                                px(14.),
                                None,
                                !any_collapsed,
                                false,
                            )
                            .h_full(),
                        )
                        .child(
                            div()
                                .w(px(1.))
                                .h(px(14.))
                                .bg(cx.theme().border.opacity(0.75)),
                        )
                        .child(
                            crate::kubai_icons::attach_kubai_button_icon(
                                Button::new("collapse-proxies")
                                    .small()
                                    .debug_selector(|| "collapse-proxies".into())
                                    .h_full()
                                    .rounded(px(6.))
                                    .ghost()
                                    .on_click(cx.listener(|this, _, _, cx| this.collapse_all(cx))),
                                icons,
                                crate::kubai_icons::KubaiIconSlot::Toolbar(
                                    crate::kubai_icons::ToolbarIconSlot::ProxiesCollapseAll,
                                ),
                                crate::kubai_icons::KubaiLineIcon::ChevronsDownUp,
                                px(14.),
                                Some(tr(lang, "proxies.collapse_all").into()),
                                false,
                                false,
                            )
                            .h_full(),
                        ),
                )
            });
        let global_banner = global_index.filter(|_| global).map(|index| {
            let group = &self.snapshot.groups[index];
            let stats = self.group_stats(index);
            let route = group
                .selected
                .as_deref()
                .map(|selected| self.resolve_route(selected));
            let selected_detail = route
                .as_ref()
                .and_then(|r| self.snapshot.proxies.get(&r.leaf));
            let dot_color = match route.as_ref() {
                Some(route) if route.tailscale_mode == TailscaleOutboundMode::TailnetOnly => {
                    rows::tailnet_status_presentation(
                        &route.leaf,
                        &self.tailscale_status,
                        self.lang,
                        cx,
                    )
                    .dot_color
                }
                Some(route) if route.error.is_some() || route.delay == Some(0) => cx.theme().danger,
                Some(route) => match route.delay {
                    Some(ms) => appearance::delay_color(ms, cx),
                    None => cx.theme().muted_foreground.opacity(0.45),
                },
                None => cx.theme().muted_foreground.opacity(0.45),
            };
            let delay_chip = route.as_ref().map(|route| {
                if route.tailscale_mode == TailscaleOutboundMode::TailnetOnly {
                    let status = rows::tailnet_status_presentation(
                        &route.leaf,
                        &self.tailscale_status,
                        self.lang,
                        cx,
                    );
                    let tooltip = status.tooltip.clone();
                    return h_flex()
                        .id("global-exit-delay")
                        .debug_selector(|| "global-exit-delay".into())
                        .flex_shrink_0()
                        .h(px(26.))
                        .px_2()
                        .gap_1p5()
                        .items_center()
                        .rounded(px(6.))
                        .bg(appearance::well_background(cx))
                        .border_1()
                        .border_color(cx.theme().border.opacity(0.8))
                        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                        .child(
                            div()
                                .size(px(6.))
                                .rounded_full()
                                .flex_shrink_0()
                                .bg(status.dot_color),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_medium()
                                .whitespace_nowrap()
                                .text_color(cx.theme().muted_foreground)
                                .child(status.label),
                        );
                }
                let target = self
                    .snapshot
                    .proxies
                    .contains_key(&route.leaf)
                    .then(|| route.leaf.clone());
                let failure_tooltip = rows::delay_failure_tooltip(
                    route.tailscale_mode,
                    route.error,
                    route.delay,
                    self.lang,
                );
                let (label, color) = if route.pending {
                    (
                        tr(self.lang, "proxies.testing").to_owned(),
                        appearance::delay_neutral(cx),
                    )
                } else if route.error.is_some() || route.delay == Some(0) {
                    (
                        tr(self.lang, "proxies.timeout").to_owned(),
                        cx.theme().danger,
                    )
                } else if let Some(ms) = route.delay {
                    (format!("{ms} ms"), appearance::delay_color(ms, cx))
                } else {
                    (
                        tr(self.lang, "proxies.test_delay").to_owned(),
                        appearance::delay_neutral(cx),
                    )
                };
                let icon = if route.pending {
                    None
                } else if route.error.is_some() || route.delay == Some(0) {
                    Some(gpui_kit::assets::IconName::CircleAlert)
                } else if let Some(ms) = route.delay {
                    Some(if ms < 200 {
                        gpui_kit::assets::IconName::SignalHigh
                    } else if ms < 500 {
                        gpui_kit::assets::IconName::SignalMedium
                    } else {
                        gpui_kit::assets::IconName::SignalLow
                    })
                } else {
                    Some(gpui_kit::assets::IconName::Gauge)
                };
                let pending = route.pending;
                let dark = cx.theme().is_dark();
                h_flex()
                    .id("global-exit-delay")
                    .flex_shrink_0()
                    .h(px(26.))
                    .px_2()
                    .gap_1()
                    .items_center()
                    .rounded(px(6.))
                    .bg(color.opacity(if dark { 0.1 } else { 0.05 }))
                    .border_1()
                    .border_color(color.opacity(0.24))
                    .when_some(failure_tooltip, |chip, tip| {
                        chip.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    })
                    .when(target.is_some(), |chip| {
                        chip.cursor_pointer()
                            .hover(|s| s.bg(color.opacity(if dark { 0.16 } else { 0.1 })))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(proxy) = &target {
                                    this.dispatch(
                                        UiAction::TestDelay {
                                            proxy: proxy.clone(),
                                            url: "https://www.gstatic.com/generate_204".into(),
                                            timeout_ms: 5_000,
                                        },
                                        cx,
                                    );
                                }
                            }))
                    })
                    .when_some(icon.filter(|_| !pending), |chip, icon| {
                        chip.child(Icon::new(icon).size(px(12.)).text_color(color))
                    })
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_semibold()
                            .font_features(appearance::tabular_nums())
                            .text_color(color)
                            .child(label),
                    )
            });
            let healthy = stats.fast + stats.medium + stats.slow;
            h_flex()
                .relative()
                .overflow_hidden()
                .flex_shrink_0()
                .h(px(40.))
                .px_3()
                .gap_2p5()
                .items_center()
                .rounded(px(10.))
                .bg(cx.theme().group_box)
                .border_1()
                .border_color(cx.theme().border)
                .shadow(appearance::panel_shadows(cx))
                .child(
                    div()
                        .absolute()
                        .left(px(0.))
                        .top(px(8.))
                        .bottom(px(8.))
                        .w(px(3.))
                        .rounded_r_full()
                        .bg(cx.theme().primary),
                )
                .child(
                    div()
                        .size(px(7.))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(dot_color),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .font_medium()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(self.lang, "proxies.global_exit")),
                )
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1p5()
                        .items_center()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_semibold()
                                .child(group.selected.clone().unwrap_or_else(|| "—".into())),
                        )
                        .when_some(route.as_ref().filter(|r| r.chained), |row, route| {
                            row.child(
                                Icon::new(gpui_kit::assets::IconName::ArrowRight)
                                    .size(px(12.))
                                    .flex_shrink_0()
                                    .text_color(cx.theme().muted_foreground),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(route.leaf.clone()),
                            )
                        })
                        .when_some(selected_detail, |row, detail| {
                            row.child(super::components::tag_pill(detail.kind.clone(), false, cx))
                        }),
                )
                .when(healthy > 0 || stats.failed > 0, |row| {
                    row.child(
                        h_flex()
                            .flex_shrink_0()
                            .gap_2()
                            .items_center()
                            .text_xs()
                            .font_features(appearance::tabular_nums())
                            .when(healthy > 0, |bar| {
                                bar.child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .text_color(cx.theme().success)
                                        .child(
                                            div()
                                                .size(px(5.))
                                                .rounded_full()
                                                .bg(cx.theme().success),
                                        )
                                        .child(fmt(
                                            self.lang,
                                            "proxies.healthy_count",
                                            &[("ok", &healthy.to_string())],
                                        )),
                                )
                            })
                            .when(stats.failed > 0, |bar| {
                                bar.child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .text_color(cx.theme().danger)
                                        .child(
                                            div().size(px(5.)).rounded_full().bg(cx.theme().danger),
                                        )
                                        .child(fmt(
                                            self.lang,
                                            "proxies.failed_count",
                                            &[("failed", &stats.failed.to_string())],
                                        )),
                                )
                            }),
                    )
                })
                .when_some(delay_chip, |row, chip| row.child(chip))
        });
        let toolbar = if let Some(index) = global_index.filter(|_| global) {
            tools::render(index, self, cx)
        } else {
            toolbar.into_any_element()
        };
        let jump_strip = (!global && !direct && visible_groups.len() >= 2).then(|| {
            let unique_nodes: HashSet<&str> = visible_groups
                .iter()
                .flat_map(|&ix| self.snapshot.groups[ix].members.iter().map(String::as_str))
                .filter(|name| self.is_delay_testable(name))
                .collect();
            let mut healthy_nodes = 0usize;
            let mut failed_nodes = 0usize;
            for &name in &unique_nodes {
                let delay = self.effective_delay(name);
                if self.delay_errors.contains_key(name) || delay == Some(0) {
                    failed_nodes += 1;
                } else if delay.is_some() {
                    healthy_nodes += 1;
                }
            }
            let summary_text = fmt(
                self.lang,
                "proxies.summary_groups",
                &[
                    ("groups", &visible_groups.len().to_string()),
                    ("nodes", &unique_nodes.len().to_string()),
                ],
            );
            let dark = cx.theme().is_dark();
            let pills = h_flex()
                .id("proxy-group-pills")
                .flex_1()
                .min_w_0()
                .gap_1p5()
                .overflow_x_scroll()
                .children(visible_groups.iter().copied().map(|ix| {
                    let group = &self.snapshot.groups[ix];
                    let expanded = self.is_expanded(&group.name);
                    let route = group
                        .selected
                        .as_deref()
                        .map(|selected| self.resolve_route(selected));
                    let (dot_color, ms_label) = match route.as_ref() {
                        Some(route)
                            if route.tailscale_mode == TailscaleOutboundMode::TailnetOnly =>
                        {
                            (
                                rows::tailnet_status_presentation(
                                    &route.leaf,
                                    &self.tailscale_status,
                                    self.lang,
                                    cx,
                                )
                                .dot_color,
                                None,
                            )
                        }
                        Some(route) if route.error.is_some() || route.delay == Some(0) => {
                            (cx.theme().danger, None)
                        }
                        Some(route) => match route.delay {
                            Some(ms) => (appearance::delay_color(ms, cx), Some(format!("{ms}ms"))),
                            None => (cx.theme().muted_foreground.opacity(0.45), None),
                        },
                        None => (cx.theme().muted_foreground.opacity(0.45), None),
                    };
                    h_flex()
                        .id(SharedString::from(format!("jump-group-{ix}")))
                        .flex_shrink_0()
                        .h(px(26.))
                        .px_2()
                        .gap_1p5()
                        .items_center()
                        .rounded(px(6.))
                        .border_1()
                        .cursor_pointer()
                        .when(expanded, |pill| {
                            pill.bg(cx.theme().accent)
                                .border_color(cx.theme().list_active_border.opacity(if dark {
                                    0.7
                                } else {
                                    0.85
                                }))
                                .text_color(cx.theme().accent_foreground)
                        })
                        .when(!expanded, |pill| {
                            pill.bg(appearance::well_background(cx))
                                .border_color(cx.theme().border.opacity(0.75))
                                .text_color(cx.theme().foreground.opacity(0.85))
                                .hover(|s| {
                                    s.bg(cx.theme().list_hover).border_color(cx.theme().border)
                                })
                        })
                        .on_click(cx.listener(move |this, _, _, cx| this.jump_to_group(ix, cx)))
                        .child(
                            div()
                                .size(px(6.))
                                .rounded_full()
                                .flex_shrink_0()
                                .bg(dot_color),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_medium()
                                .whitespace_nowrap()
                                .child(group.name.clone()),
                        )
                        .when_some(ms_label, |pill, ms| {
                            pill.child(
                                div()
                                    .text_size(px(11.))
                                    .font_semibold()
                                    .font_features(appearance::tabular_nums())
                                    .text_color(dot_color)
                                    .whitespace_nowrap()
                                    .child(ms),
                            )
                        })
                }));
            h_flex()
                .flex_shrink_0()
                .gap_3()
                .items_center()
                .min_w_0()
                .child(pills)
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_2()
                        .items_center()
                        .text_xs()
                        .font_features(appearance::tabular_nums())
                        .text_color(cx.theme().muted_foreground)
                        .child(summary_text)
                        .when(healthy_nodes > 0, |bar| {
                            bar.child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .text_color(cx.theme().success)
                                    .child(div().size(px(5.)).rounded_full().bg(cx.theme().success))
                                    .child(fmt(
                                        self.lang,
                                        "proxies.healthy_count",
                                        &[("ok", &healthy_nodes.to_string())],
                                    )),
                            )
                        })
                        .when(failed_nodes > 0, |bar| {
                            bar.child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .text_color(cx.theme().danger)
                                    .child(div().size(px(5.)).rounded_full().bg(cx.theme().danger))
                                    .child(fmt(
                                        self.lang,
                                        "proxies.failed_count",
                                        &[("failed", &failed_nodes.to_string())],
                                    )),
                            )
                        }),
                )
        });
        let body = if direct {
            panel(cx)
                .items_center()
                .justify_center()
                .py_8()
                .gap_4()
                .child(super::EmptyState::new(
                    IconName::Globe,
                    tr(self.lang, "proxies.direct.title"),
                    tr(self.lang, "proxies.direct.desc"),
                ))
                .child(
                    Button::new("direct-switch-rule")
                        .small()
                        .primary()
                        .label(tr(self.lang, "proxies.switch_to_rule"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dispatch(UiAction::SetMode(RunMode::Rule), cx)
                        })),
                )
                .into_any_element()
        } else if self.snapshot.groups.is_empty() {
            let (title, description) = if self.profile.is_none() {
                ("proxies.empty.title", "proxies.empty.desc")
            } else if self.core_status == crate::ui::CoreStatus::Offline {
                ("proxies.offline", "proxies.offline.desc")
            } else if self.loading || self.core_status == crate::ui::CoreStatus::Unknown {
                ("proxies.loading", "proxies.loading.desc")
            } else {
                ("proxies.empty.title", "proxies.empty.active_desc")
            };
            v_flex()
                .gap_3()
                .child(super::EmptyState::new(
                    IconName::Globe,
                    tr(self.lang, title),
                    tr(self.lang, description),
                ))
                .when(self.profile.is_none(), |body| {
                    body.child(
                        Button::new("proxy-open-profiles")
                            .label(tr(self.lang, "proxies.empty.action"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dispatch(UiAction::Navigate(crate::ui::Page::Profiles), cx)
                            })),
                    )
                })
                .into_any_element()
        } else if self.rows.is_empty() {
            super::EmptyState::new(
                IconName::Search,
                tr(self.lang, "proxies.no_match"),
                tr(self.lang, "proxies.no_match.desc"),
            )
            .into_any_element()
        } else {
            let rows = self.rows.clone();
            div()
                .debug_selector(|| "proxy-list".into())
                .relative()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .child(
                    v_virtual_list(
                        cx.entity(),
                        "proxy-list",
                        self.sizes.clone(),
                        move |this, range, _, cx| {
                            range
                                .filter_map(|ix| rows.get(ix))
                                .map(|row| {
                                    div()
                                        .h(px(this.row_height(row)))
                                        .overflow_hidden()
                                        .child(rows::render(row, this, cx))
                                        .into_any_element()
                                })
                                .collect()
                        },
                    )
                    .track_scroll(&self.scroll),
                )
                .child(Scrollbar::vertical(&self.scroll))
                .into_any_element()
        };
        v_flex()
            .relative()
            .size_full()
            .min_h_0()
            .gap_3()
            .child(measure_width)
            .when_some(global_banner, |page, banner| page.child(banner))
            .child(toolbar)
            .when_some(jump_strip, |page, strip| page.child(strip))
            .child(body)
    }
}

pub fn render(view: &MainView, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    v_flex()
        .flex_1()
        .min_h_0()
        .gap_4()
        .child(
            PageHeader::new(tr(lang, "proxies.title")).child(
                h_flex().gap_3().child(mode_selector(view, cx)).child(
                    crate::kubai_icons::attach_kubai_button_icon(
                        Button::new("refresh-proxies")
                            .small()
                            .w(px(crate::appearance::metrics::COMPACT_CONTROL))
                            .h(px(crate::appearance::metrics::COMPACT_CONTROL))
                            .accessibility_label(tr(lang, "common.refresh"))
                            .tooltip(tr(lang, "common.refresh"))
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dispatch(UiAction::RefreshProxies, cx)
                            })),
                        view.kubai_icons.clone(),
                        crate::kubai_icons::KubaiIconSlot::Toolbar(
                            crate::kubai_icons::ToolbarIconSlot::ProxiesRefresh,
                        ),
                        crate::kubai_icons::KubaiLineIcon::RotateCw,
                        px(14.),
                        None,
                        false,
                        view.is_pending(&["proxy_groups"]),
                    ),
                ),
            ),
        )
        .child(view.proxy_page.clone())
        .into_any_element()
}
