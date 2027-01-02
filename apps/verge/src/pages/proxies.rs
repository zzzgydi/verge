mod model;
pub(crate) mod rail;
mod rows;
#[cfg(test)]
mod tests;
mod tools;

use super::components::{PageHeader, full_bleed_topbar, mode_selector};
use crate::{
    appearance::{self, metrics},
    cell_bridge,
    domain::{
        AppError, ProfileId, ProxySnapshot, RunMode, TailscaleOutboundMode, TailscaleSettings,
        TailscaleStatus, tailscale_outbound_mode,
    },
    i18n::{Lang, fmt, tr},
    ui::{UiAction, UiState},
    view::MainView,
};
use cell_ui::palette as c;
use cell_ui::prelude::{
    Badge, BadgeVariant, Button as CellButton, ButtonVariant, ControlSize, Empty, EmptySize,
    Icon as CellIcon, SearchField, TwExt as _, TwSurfaceExt as _, ink,
};
use cell_ui::tokens::{icon as I, space, style};
use cell_ui::{motion, skin, tip};
use gpui_kit::component::{
    VirtualListScrollHandle, h_flex,
    input::{InputEvent, InputState},
    scroll::Scrollbar,
    v_flex, v_virtual_list,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use model::NodeRow;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    rc::Rc,
    sync::Arc,
};

fn resolve_leaf_in<'a>(
    snapshot: &'a ProxySnapshot,
    groups: &HashMap<String, usize>,
    start: &'a str,
) -> &'a str {
    let mut current = start;
    let mut visited = [start; 8];
    for depth in 0..visited.len() {
        visited[depth] = current;
        let next = snapshot
            .proxies
            .get(current)
            .and_then(|detail| detail.selected.as_deref())
            .or_else(|| {
                groups
                    .get(current)
                    .and_then(|&i| snapshot.groups[i].selected.as_deref())
            });
        let Some(next) = next else {
            break;
        };
        if visited[..=depth].contains(&next) {
            break;
        }
        current = next;
    }
    current
}

pub(super) const TOOLBAR_ICON_SIZE: f32 = I::SM;
/// Shared left inset for the middle-pane group header, filter bar, and node cell content so the
/// group heading, filter input, and left-column node labels align on one vertical spine.
pub(super) const MIDDLE_PANE_LEFT_INSET: f32 = metrics::ITEM_INSET + 2.0;
/// Shared right inset matching the topbar (`FULL_BLEED_HEADER_PX`) so `test-all-groups`,
/// `test-group`, and the rightmost node delay share one right edge.
pub(super) const MIDDLE_PANE_RIGHT_INSET: f32 = metrics::FULL_BLEED_HEADER_PX;
const NODE_LIST_SCROLLBAR_GUTTER: f32 = 10.0;
pub(super) const NODE_CELL_RIGHT_INSET: f32 = MIDDLE_PANE_RIGHT_INSET - NODE_LIST_SCROLLBAR_GUTTER;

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
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) testable: usize,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fast: usize,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) failed: usize,
    pub(super) queued: usize,
    pub(super) fastest: Option<(String, u32)>,
}

/// Retained page state. Only visible cards are constructed by the virtual list.
pub struct ProxyPage {
    actions: WeakEntity<MainView>,
    snapshot: Arc<ProxySnapshot>,
    mode: Option<RunMode>,
    profile: Option<ProfileId>,
    revision: u64,
    topology_revision: u64,
    group_indices: HashMap<String, usize>,
    resolved_leaves: HashMap<String, String>,
    group_summary: Option<(usize, GroupStats, rail::GroupSpectrumSummary)>,
    core_status: crate::ui::CoreStatus,
    disconnected: bool,
    loading: bool,
    lang: Lang,
    selected_group: Option<String>,
    pre_search_group: Option<String>,
    pub(super) located_node: Option<(String, String)>,
    located_task: Option<Task<()>>,
    pub search: Entity<InputState>,
    query: String,
    pub scroll: VirtualListScrollHandle,
    nav_scroll: ScrollHandle,
    strip_scroll: ScrollHandle,
    rows: Rc<Vec<NodeRow>>,
    sizes: Rc<Vec<Size<Pixels>>>,
    content_width: f32,
    columns: usize,
    filters_expanded: bool,
    pub(crate) rail_overlay: rail::ProxyRailOverlay,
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr(Lang::En, "proxies.search_global"))
        });
        let subscription = cx.subscribe(&search, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let next = input.read(cx).value().to_string();
                this.apply_global_query(next);
                cx.notify();
            }
        });
        let bounds = cx.observe_window_bounds(window, |this, window, cx| {
            let est_content = Self::estimate_content_width(window);
            let est_cols = Self::estimate_columns(est_content, this.mode);
            if (est_content - this.content_width).abs() > 1.0 || est_cols != this.columns {
                this.content_width = est_content;
                this.columns = est_cols;
                this.rebuild();
                cx.notify();
            }
        });
        let initial_content = Self::estimate_content_width(window);
        Self {
            actions,
            snapshot: Arc::default(),
            mode: None,
            profile: None,
            revision: 0,
            topology_revision: 0,
            group_indices: HashMap::new(),
            resolved_leaves: HashMap::new(),
            group_summary: None,
            core_status: crate::ui::CoreStatus::Unknown,
            disconnected: false,
            loading: false,
            lang: Lang::En,
            selected_group: None,
            pre_search_group: None,
            located_node: None,
            located_task: None,
            search,
            query: String::new(),
            scroll: VirtualListScrollHandle::new(),
            nav_scroll: ScrollHandle::new(),
            strip_scroll: ScrollHandle::new(),
            rows: Rc::default(),
            sizes: Rc::default(),
            content_width: initial_content,
            columns: Self::estimate_columns(initial_content, None),
            filters_expanded: false,
            rail_overlay: rail::ProxyRailOverlay::default(),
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
            prepare_task: None,
            test_queue: VecDeque::new(),
            test_queued: HashSet::new(),
            test_reserved: HashSet::new(),
            batch_targets: HashSet::new(),
            _subscriptions: vec![subscription, bounds],
        }
    }

    fn estimate_content_width(window: &Window) -> f32 {
        (f32::from(window.viewport_size().width)
            - metrics::SIDEBAR_EXPANDED_WIDTH
            - metrics::WINDOW_INSET)
            .max(320.0)
    }

    fn estimate_columns(content_width: f32, mode: Option<RunMode>) -> usize {
        let nav_width = if mode == Some(RunMode::Global)
            || content_width < metrics::PROXIES_NARROW_BREAKPOINT
        {
            0.0
        } else if content_width < metrics::PROXIES_COMPACT_BREAKPOINT {
            metrics::PROXIES_GROUP_RAIL_COMPACT_WIDTH
        } else {
            metrics::PROXIES_GROUP_RAIL_WIDTH
        };
        let matrix_width = (content_width - nav_width).max(0.0);
        model::columns_for_matrix_width(matrix_width)
    }

    pub fn has_active_overlay(&self) -> bool {
        self.rail_overlay.is_active()
    }

    pub fn dismiss_overlay(&mut self) -> bool {
        self.rail_overlay.dismiss()
    }

    pub(super) fn is_located(&self, group: &str, proxy: &str) -> bool {
        self.located_node
            .as_ref()
            .is_some_and(|(g, p)| g == group && p == proxy)
    }

    fn apply_global_query(&mut self, next: String) {
        let was_empty = self.query.trim().is_empty();
        let now_empty = next.trim().is_empty();
        if was_empty && !now_empty && self.pre_search_group.is_none() {
            self.pre_search_group = self.selected_group.clone().or_else(|| {
                self.visible_rule_groups()
                    .first()
                    .map(|&ix| self.snapshot.groups[ix].name.clone())
            });
        }
        self.query = next;
        if !was_empty
            && now_empty
            && let Some(previous) = self.pre_search_group.take()
        {
            self.selected_group = Some(previous);
        }
        self.sync_selected_group();
        self.rebuild();
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    fn sync_selected_group(&mut self) {
        if self.mode == Some(RunMode::Direct) || self.mode == Some(RunMode::Global) {
            return;
        }
        if self.query.trim().is_empty() {
            let visible = self.visible_rule_groups();
            let valid = self.selected_group.as_deref().is_some_and(|name| {
                visible
                    .iter()
                    .any(|&ix| self.snapshot.groups[ix].name == name)
            });
            if !valid {
                self.selected_group = visible
                    .first()
                    .map(|&ix| self.snapshot.groups[ix].name.clone());
            }
        } else {
            let matches = model::matching_rule_groups(&self.snapshot, &self.query);
            let valid = self.selected_group.as_deref().is_some_and(|name| {
                matches
                    .iter()
                    .any(|&(ix, _)| self.snapshot.groups[ix].name == name)
            });
            if !valid {
                self.selected_group = matches
                    .first()
                    .map(|&(ix, _)| self.snapshot.groups[ix].name.clone());
            }
        }
    }

    pub(super) fn active_group_index(&self) -> Option<usize> {
        match self.mode {
            Some(RunMode::Direct) => None,
            Some(RunMode::Global) => self
                .snapshot
                .groups
                .iter()
                .position(|group| group.name == "GLOBAL"),
            _ => {
                if self.query.trim().is_empty() {
                    let visible = self.visible_rule_groups();
                    self.selected_group
                        .as_deref()
                        .and_then(|name| {
                            visible
                                .iter()
                                .copied()
                                .find(|&ix| self.snapshot.groups[ix].name == name)
                        })
                        .or_else(|| visible.first().copied())
                } else {
                    let matches = model::matching_rule_groups(&self.snapshot, &self.query);
                    self.selected_group
                        .as_deref()
                        .and_then(|name| {
                            matches
                                .iter()
                                .map(|&(ix, _)| ix)
                                .find(|&ix| self.snapshot.groups[ix].name == name)
                        })
                        .or_else(|| matches.first().map(|&(ix, _)| ix))
                }
            }
        }
    }

    pub(super) fn select_group(&mut self, group_index: usize, cx: &mut Context<Self>) {
        let Some(group) = self.snapshot.groups.get(group_index) else {
            return;
        };
        self.selected_group = Some(group.name.clone());
        self.pre_search_group = None;
        self.cursor = None;
        self.located_node = None;
        self.located_task = None;
        self.rebuild();
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn keyboard_nodes(&self) -> impl Iterator<Item = (usize, usize, usize)> + '_ {
        self.rows.iter().enumerate().flat_map(move |(row, entry)| {
            let group = entry.group;
            entry
                .members
                .iter()
                .copied()
                .filter(move |&member| {
                    let group_entry = &self.snapshot.groups[group];
                    matches!(
                        group_entry.kind.as_str(),
                        "Selector" | "URLTest" | "Fallback"
                    ) && self
                        .snapshot
                        .proxies
                        .contains_key(&group_entry.members[member])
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

    fn index_topology(&mut self) {
        self.group_indices.clear();
        for (i, group) in self.snapshot.groups.iter().enumerate() {
            self.group_indices.entry(group.name.clone()).or_insert(i);
        }
        self.resolved_leaves.clear();
        let selected = self
            .snapshot
            .proxies
            .iter()
            .filter(|(_, details)| details.selected.is_some())
            .map(|(name, _)| name);
        for name in self.group_indices.keys().chain(selected) {
            let leaf = resolve_leaf_in(&self.snapshot, &self.group_indices, name);
            if leaf != name {
                self.resolved_leaves.insert(name.clone(), leaf.to_owned());
            }
        }
    }

    fn resolved_leaf<'a>(&'a self, name: &'a str) -> &'a str {
        self.resolved_leaves.get(name).map_or(name, String::as_str)
    }

    pub fn sync(&mut self, state: &UiState, lang: Lang, cx: &mut Context<Self>) {
        let snapshot_changed = !Arc::ptr_eq(&self.snapshot, &state.proxies);
        let topology_changed = self.topology_revision != state.proxy_topology_revision
            || (snapshot_changed && self.snapshot.groups != state.proxies.groups);
        let delay_changed = self.revision != state.proxy_revision
            || snapshot_changed
            || self.delay_errors.len() != state.delay_errors.len();
        let layout_changed =
            topology_changed || self.mode != state.mode || self.profile != state.selected_profile;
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
            || delay_changed
            || self.lang != lang
            || self.pending != state.delay_pending;
        if !changed {
            return;
        }
        if layout_changed
            || delay_changed
            || tailscale_changed
            || disconnected
            || state.core_status == crate::ui::CoreStatus::Offline
        {
            self.group_summary = None;
        }
        if layout_changed {
            self.cursor = None;
        }
        if self.profile != state.selected_profile {
            self.selected_group = None;
            self.pre_search_group = None;
            self.located_node = None;
            self.located_task = None;
            self.rail_overlay.dismiss();
            self.group_filters.clear();
            self.group_searches.clear();
            self.group_subscriptions.clear();
            self.test_queue.clear();
            self.test_queued.clear();
            self.batch_targets.clear();
        }
        if self.mode != state.mode || self.profile != state.selected_profile {
            self.scroll.set_offset(point(px(0.), px(0.)));
        }
        if self.mode != state.mode {
            self.columns = Self::estimate_columns(self.content_width, state.mode);
        }
        if self.mode != state.mode || disconnected {
            self.located_node = None;
            self.located_task = None;
            self.rail_overlay.dismiss();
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
        if topology_changed {
            self.topology_revision = state.proxy_topology_revision;
            self.index_topology();
            self.group_searches
                .retain(|name, _| self.group_indices.contains_key(name));
            self.group_subscriptions
                .retain(|name, _| self.group_searches.contains_key(name));
            self.group_filters
                .retain(|name, _| self.group_searches.contains_key(name));
        }
        if topology_changed || tailscale_changed {
            let snapshot = &self.snapshot;
            let tailscale = self.tailscale_settings.as_ref();
            let leaves = &self.resolved_leaves;
            let is_testable = |name: &String| {
                let leaf = leaves.get(name).unwrap_or(name);
                snapshot.proxies.contains_key(name)
                    && snapshot.proxies.get(leaf).is_none_or(|detail| {
                        tailscale_outbound_mode(leaf, detail, tailscale)
                            != TailscaleOutboundMode::TailnetOnly
                    })
            };
            self.test_queue.retain(is_testable);
            self.test_queued.retain(is_testable);
            self.batch_targets.retain(is_testable);
            self.test_reserved.retain(is_testable);
        }
        self.mode = state.mode;
        self.profile = state.selected_profile.clone();
        self.revision = state.proxy_revision;
        self.lang = lang;
        if delay_changed {
            self.delays.clone_from(&state.delays);
            self.delay_errors.clone_from(&state.delay_errors);
        }
        self.test_reserved
            .retain(|name| !state.delay_pending.contains(name));
        self.pending.clone_from(&state.delay_pending);
        self.pending.extend(self.test_reserved.iter().cloned());
        if layout_changed {
            self.sync_selected_group();
        }
        let active_name = match self.mode {
            Some(RunMode::Global) => Some("GLOBAL"),
            Some(RunMode::Direct) => None,
            _ => self.selected_group.as_deref(),
        };
        let filter_changed = (delay_changed || tailscale_changed)
            && active_name
                .and_then(|name| self.group_filters.get(name))
                .is_some_and(|f| {
                    f.sort == 2 || f.available_only || (snapshot_changed && f.udp_only)
                });
        if layout_changed || filter_changed {
            self.rebuild();
        }
        if !self.test_queue.is_empty() && !self.tests_blocked() {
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
        let leaf = self.resolved_leaf(name);
        self.tailscale_mode(leaf) == TailscaleOutboundMode::TailnetOnly
    }

    pub(super) fn is_delay_testable(&self, name: &str) -> bool {
        self.snapshot.proxies.contains_key(name) && !self.is_tailnet_only(name)
    }

    fn rebuild(&mut self) {
        let Some(group_index) = self.active_group_index() else {
            self.rows = Rc::default();
            self.sizes = Rc::default();
            return;
        };
        let members = model::group_members_for_global_query(
            &self.snapshot,
            group_index,
            self.mode,
            &self.query,
        );
        let filtered = self.filter_members_for_group(group_index, members);
        let rows = model::chunk_members(group_index, &filtered, self.columns);
        self.rows = Rc::new(rows);
        self.rebuild_sizes();
    }

    fn rebuild_sizes(&mut self) {
        self.sizes = Rc::new(
            self.rows
                .iter()
                .map(|row| size(px(0.), px(row.height())))
                .collect(),
        );
    }

    fn locate(&mut self, group: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(selected) = self
            .snapshot
            .groups
            .get(group)
            .and_then(|g| g.selected.clone())
        else {
            return;
        };
        let name = self.snapshot.groups[group].name.clone();
        if self.mode != Some(RunMode::Global) {
            self.selected_group = Some(name.clone());
            self.pre_search_group = None;
        }
        self.group_filters.remove(&name);
        if let Some(input) = self.group_searches.get(&name) {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.query.clear();
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.rebuild();
        if let Some(ix) = model::selected_row(&self.snapshot, &self.rows, group) {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Center);
        }
        self.located_node = Some((name.clone(), selected.clone()));
        if cx.reduce_motion() {
            self.located_task = None;
        } else {
            self.located_task = Some(cx.spawn(async move |page, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(1200))
                    .await;
                let _ = page.update(cx, |this, cx| {
                    if this
                        .located_node
                        .as_ref()
                        .is_some_and(|(g, p)| g == &name && p == &selected)
                    {
                        this.located_node = None;
                        this.located_task = None;
                        cx.notify();
                    }
                });
            }));
        }
        cx.notify();
    }

    fn clear_active_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(group_index) = self.active_group_index() {
            let name = self.snapshot.groups[group_index].name.clone();
            self.group_filters.remove(&name);
            if let Some(input) = self.group_searches.get(&name) {
                input.update(cx, |input, cx| input.set_value("", window, cx));
            }
        }
        self.rebuild();
        if self.rows.is_empty() && !self.query.trim().is_empty() {
            self.apply_global_query(String::new());
            self.search
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.scroll.set_offset(point(px(0.), px(0.)));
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
        let current = self.resolved_leaf(start);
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
                if appearance::delay_tier(ms) == appearance::DelayTier::Low {
                    stats.fast += 1;
                }
                if has_detail && stats.fastest.as_ref().is_none_or(|(_, best)| ms < *best) {
                    stats.fastest = Some((member.clone(), ms));
                }
            }
        }
        stats
    }

    pub(super) fn visible_rule_groups(&self) -> Vec<usize> {
        model::visible_rule_groups(&self.snapshot)
    }

    pub(super) fn group_index_by_name(&self, name: &str) -> Option<usize> {
        self.group_indices.get(name).copied().filter(|&index| {
            let group = &self.snapshot.groups[index];
            group.name != "GLOBAL"
                && !self
                    .snapshot
                    .proxies
                    .get(&group.name)
                    .is_some_and(|p| p.hidden)
        })
    }

    pub(super) fn jump_to_group(
        &mut self,
        group_index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.mode, Some(RunMode::Global | RunMode::Direct)) {
            return;
        }
        if !self.query.trim().is_empty() {
            let matches = model::matching_rule_groups(&self.snapshot, &self.query);
            if !matches.iter().any(|&(ix, _)| ix == group_index) {
                self.query.clear();
                self.pre_search_group = None;
                self.search
                    .update(cx, |input, cx| input.set_value("", window, cx));
            }
        }
        self.select_group(group_index, cx);
    }

    pub(super) fn test_all_visible_groups(&mut self, cx: &mut Context<Self>) {
        if self.tests_blocked() {
            return;
        }
        self.prune_finished_batch();
        let groups = if self.mode == Some(RunMode::Global) {
            self.snapshot
                .groups
                .iter()
                .position(|group| group.name == "GLOBAL")
                .into_iter()
                .collect()
        } else {
            self.visible_rule_groups()
        };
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
        // Every queued name belongs to the batch. Only the small in-flight set
        // can also contain independently dispatched tests.
        let remaining = self.test_queued.len()
            + self
                .pending
                .iter()
                .filter(|name| {
                    self.batch_targets.contains(*name) && !self.test_queued.contains(*name)
                })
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
        self.group_summary = None;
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
        self.group_summary = None;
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let global = self.mode == Some(RunMode::Global);
        let direct = self.mode == Some(RunMode::Direct);
        let active_group = self.active_group_index();

        if direct
            || active_group.is_none()
            || !window.is_window_active()
            || gpui_kit::component::WindowExt::has_active_sheet(window, cx)
        {
            self.rail_overlay.dismiss();
        } else {
            self.rail_overlay.begin_frame(window, cx);
        }

        let entity_for_content = cx.entity().downgrade();
        let current_content_width = self.content_width;
        let measure_content = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let width = f32::from(bounds.size.width);
                if width <= 1.0 || (width - current_content_width).abs() < 2.0 {
                    return;
                }
                window.on_next_frame(move |_, cx| {
                    let _ = entity_for_content.update(cx, |page, cx| {
                        if (page.content_width - width).abs() >= 2.0 {
                            page.content_width = width;
                            cx.notify();
                        }
                    });
                });
            },
        )
        .absolute()
        .size_full();

        let entity_for_matrix = cx.entity().downgrade();
        let current_columns = self.columns;
        let measure_matrix = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let width = f32::from(bounds.size.width);
                if width <= 1.0 {
                    return;
                }
                let columns = model::columns_for_matrix_width(width);
                if current_columns == columns {
                    return;
                }
                window.on_next_frame(move |_, cx| {
                    let _ = entity_for_matrix.update(cx, |page, cx| {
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

        let hairline = skin::hairline(cx);
        let body = if direct {
            v_flex()
                .debug_selector(|| "proxies-direct-empty".into())
                .flex_1()
                .size_full()
                .min_w_0()
                .min_h_0()
                .items_center()
                .justify_center()
                .px_n(metrics::PAGE_INSET)
                .child(
                    Empty::new(tr(self.lang, "proxies.direct.title"))
                        .size(EmptySize::Medium)
                        .icon(CellIcon::Globe)
                        .description(tr(self.lang, "proxies.direct.desc")),
                )
                .child(
                    div()
                        .debug_selector(|| "direct-switch-rule".into())
                        .flex_shrink_0()
                        .child(
                            CellButton::new("direct-switch-rule")
                                .variant(ButtonVariant::Primary)
                                .size(ControlSize::Small)
                                .label(tr(self.lang, "proxies.switch_to_rule"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.dispatch(UiAction::SetMode(RunMode::Rule), cx)
                                })),
                        ),
                )
                .into_any_element()
        } else if self.snapshot.groups.is_empty()
            || (!global && self.visible_rule_groups().is_empty())
            || (global && active_group.is_none())
        {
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
                .flex_1()
                .size_full()
                .items_center()
                .justify_center()
                .px_n(metrics::PAGE_INSET)
                .child(
                    Empty::new(tr(self.lang, title))
                        .size(EmptySize::Medium)
                        .icon(CellIcon::Globe)
                        .description(tr(self.lang, description)),
                )
                .when(self.profile.is_none(), |body| {
                    body.child(
                        div()
                            .debug_selector(|| "proxy-open-profiles".into())
                            .flex_shrink_0()
                            .child(
                                CellButton::new("proxy-open-profiles")
                                    .variant(ButtonVariant::Primary)
                                    .size(ControlSize::Small)
                                    .label(tr(self.lang, "proxies.empty.action"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dispatch(
                                            UiAction::Navigate(crate::ui::Page::Profiles),
                                            cx,
                                        )
                                    })),
                            ),
                    )
                })
                .into_any_element()
        } else {
            let nav_entries = if !global {
                model::matching_rule_groups(&self.snapshot, &self.query)
            } else {
                Vec::new()
            };
            let narrow_nav = !global && self.content_width < metrics::PROXIES_NARROW_BREAKPOINT;
            let compact_nav = !global && self.content_width < metrics::PROXIES_COMPACT_BREAKPOINT;

            let middle_pane = if let Some(group_index) = active_group {
                let command_band = tools::render(group_index, self, hairline, window, cx);
                let matrix_body = if self.rows.is_empty() {
                    v_flex()
                        .debug_selector(|| "proxies-empty-filtered".into())
                        .flex_1()
                        .size_full()
                        .items_center()
                        .justify_center()
                        .py_n(space::_32)
                        .child(
                            Empty::new(tr(self.lang, "proxies.no_node_match"))
                                .size(EmptySize::Small)
                                .icon(CellIcon::Search)
                                .description(tr(self.lang, "proxies.no_node_match_desc")),
                        )
                        .child(
                            div()
                                .debug_selector(|| "proxies-clear-filters".into())
                                .flex_shrink_0()
                                .child(
                                    CellButton::new("proxies-clear-filters")
                                        .variant(ButtonVariant::Secondary)
                                        .size(ControlSize::Small)
                                        .label(tr(self.lang, "proxies.clear_filters"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.clear_active_filters(window, cx);
                                        })),
                                ),
                        )
                        .into_any_element()
                } else {
                    let rows = self.rows.clone();
                    let list_viewport = ScrollRims::matrix(
                        v_virtual_list(
                            cx.entity(),
                            "proxy-list",
                            self.sizes.clone(),
                            move |this, range, window, cx| {
                                let hairline = skin::hairline(cx);
                                let cursor = this.keyboard_cursor();
                                range
                                    .filter_map(|ix| rows.get(ix))
                                    .map(|row| {
                                        rows::render_node_row(
                                            row, this, cursor, hairline, window, cx,
                                        )
                                    })
                                    .collect()
                            },
                        )
                        .pt_n(space::_8)
                        .pb_n(space::_12)
                        .pl_n(MIDDLE_PANE_LEFT_INSET - space::_4)
                        .pr_n(NODE_CELL_RIGHT_INSET.max(space::_8))
                        .track_scroll(&self.scroll),
                        self.scroll.base_handle().clone(),
                        ink(c::BACKGROUND, cx),
                    );
                    div()
                        .debug_selector(|| "proxy-list".into())
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_hidden()
                        .child(list_viewport)
                        .child(Scrollbar::vertical(&self.scroll))
                        .into_any_element()
                };
                v_flex()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .min_h_0()
                    .bg_canvas(cx)
                    .child(measure_matrix)
                    .child(command_band)
                    .child(matrix_body)
                    .into_any_element()
            } else {
                v_flex()
                    .debug_selector(|| "proxies-no-group-match".into())
                    .flex_1()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .py_n(space::_32)
                    .child(
                        Empty::new(tr(self.lang, "proxies.no_group_match"))
                            .size(EmptySize::Small)
                            .icon(CellIcon::Search)
                            .description(tr(self.lang, "proxies.no_match.desc")),
                    )
                    .child(
                        div()
                            .debug_selector(|| "proxies-clear-filters".into())
                            .flex_shrink_0()
                            .child(
                                CellButton::new("proxies-clear-filters")
                                    .variant(ButtonVariant::Secondary)
                                    .size(ControlSize::Small)
                                    .label(tr(self.lang, "proxies.clear_filters"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.clear_active_filters(window, cx);
                                    })),
                            ),
                    )
                    .into_any_element()
            };

            if global {
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(middle_pane)
                    .into_any_element()
            } else if narrow_nav {
                let strip = ScrollRims::horizontal(
                    h_flex()
                        .id("proxy-group-strip")
                        .debug_selector(|| "proxy-group-strip".into())
                        .flex_shrink_0()
                        .w_full()
                        .pxy(metrics::PAGE_INSET, space::_8)
                        .gap_n(space::_6)
                        .bg_pane(cx)
                        .border_b_1()
                        .border_color(ink(c::HAIRLINE_SUBTLE, cx))
                        .overflow_x_scroll()
                        .track_scroll(&self.strip_scroll)
                        .children(nav_entries.iter().map(|&(ix, _)| {
                            let active = active_group == Some(ix);
                            rows::render_group_strip_pill(ix, active, self, cx)
                        })),
                    self.strip_scroll.clone(),
                    ink(c::PANE, cx),
                );
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .flex_shrink_0()
                            .overflow_hidden()
                            .child(strip),
                    )
                    .child(h_flex().flex_1().min_h_0().w_full().child(middle_pane))
                    .into_any_element()
            } else {
                let nav_width = if compact_nav {
                    metrics::PROXIES_GROUP_RAIL_COMPACT_WIDTH
                } else {
                    metrics::PROXIES_GROUP_RAIL_WIDTH
                };
                let nav_viewport = ScrollRims::vertical(
                    v_flex()
                        .id("proxy-group-nav-scroll")
                        .size_full()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.nav_scroll)
                        .child(
                            v_flex()
                                .w_full()
                                .px_n(space::_8)
                                .pt_n(space::_4)
                                .pb_n(space::_12)
                                .gap_n(space::_2)
                                .children(nav_entries.iter().map(|&(ix, _)| {
                                    let active = active_group == Some(ix);
                                    rows::render_group_nav_row(
                                        ix,
                                        active,
                                        compact_nav,
                                        self,
                                        hairline,
                                        cx,
                                    )
                                })),
                        ),
                    self.nav_scroll.clone(),
                    ink(c::PANE, cx),
                );
                let left_nav =
                    v_flex()
                        .debug_selector(|| "proxy-group-nav".into())
                        .w_n(nav_width)
                        .flex_shrink_0()
                        .h_full()
                        .min_h_0()
                        .bg_pane(cx)
                        .border_r_1()
                        .border_color(ink(c::HAIRLINE_SUBTLE, cx))
                        .child(
                            h_flex()
                                .debug_selector(|| "proxy-group-nav-header".into())
                                .w_full()
                                .flex_shrink_0()
                                .pl_n(space::_16)
                                .pr_n(if compact_nav { space::_12 } else { space::_14 })
                                .ptb(space::_12, space::_8)
                                .items_center()
                                .justify_between()
                                .gap_n(space::_8)
                                .child(
                                    div()
                                        .debug_selector(|| "proxy-group-nav-header-title".into())
                                        .type_style(style::LABEL)
                                        .muted_fg(cx)
                                        .child(tr(self.lang, "proxies.section.groups")),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .child(
                                            Badge::new(nav_entries.len().to_string())
                                                .variant(BadgeVariant::Secondary),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .relative()
                                .flex_1()
                                .min_h_0()
                                .w_full()
                                .overflow_hidden()
                                .child(nav_viewport)
                                .child(Scrollbar::vertical(&self.nav_scroll)),
                        );
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(left_nav)
                    .child(middle_pane)
                    .into_any_element()
            }
        };

        v_flex()
            .relative()
            .flex_1()
            .size_full()
            .min_h_0()
            .child(measure_content)
            .child(body)
    }
}

#[derive(IntoElement)]
struct SharedBatchActionButton {
    lang: Lang,
    build: Box<dyn FnOnce(Pixels) -> AnyElement>,
}

impl RenderOnce for SharedBatchActionButton {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let width = tools::trailing_action_width(self.lang, window);
        (self.build)(width)
    }
}

pub fn render(view: &MainView, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let hairline = skin::hairline(cx);
    let direct = view.state.mode == Some(RunMode::Direct);
    let global = view.state.mode == Some(RunMode::Global);
    let page = view.proxy_page.read(cx);
    let search = page.search.clone();
    let batch_progress = page.batch_progress();
    let queued_total = page.queued_test_count();
    let tests_blocked = page.tests_blocked();
    let has_testable_groups = if global {
        page.snapshot.groups.iter().any(|g| g.name == "GLOBAL")
    } else {
        !page.visible_rule_groups().is_empty()
    };
    let compact_search = page.content_width < metrics::PROXIES_COMPACT_BREAKPOINT;
    let show_batch_btn = batch_progress.is_some() || (!direct && has_testable_groups);

    let batch_action = show_batch_btn.then(|| {
        if let Some((done, total)) = batch_progress {
            if queued_total > 0 {
                let on_click =
                    cx.listener(|this, _: &ClickEvent, _, cx| this.cancel_all_node_tests(cx));
                let label: SharedString = fmt(
                    lang,
                    "proxies.testing_progress",
                    &[("done", &done.to_string()), ("total", &total.to_string())],
                )
                .into();
                SharedBatchActionButton {
                    lang,
                    build: Box::new(move |width| {
                        div()
                            .debug_selector(|| "stop-all-tests".into())
                            .flex()
                            .flex_shrink_0()
                            .min_w(width)
                            .justify_end()
                            .child(
                                CellButton::new("stop-all-tests")
                                    .variant(ButtonVariant::Danger)
                                    .size(ControlSize::Small)
                                    .leading(CellIcon::ToolKill)
                                    .icon_size(I::SM)
                                    .label(label)
                                    .on_click(on_click),
                            )
                            .into_any_element()
                    }),
                }
                .into_any_element()
            } else {
                let label: SharedString = format!("{done}/{total}").into();
                SharedBatchActionButton {
                    lang,
                    build: Box::new(move |width| {
                        div()
                            .debug_selector(|| "batch-finishing".into())
                            .flex()
                            .flex_shrink_0()
                            .min_w(width)
                            .justify_end()
                            .child(
                                CellButton::new("batch-finishing")
                                    .variant(ButtonVariant::Secondary)
                                    .size(ControlSize::Small)
                                    .leading(CellIcon::Bolt)
                                    .icon_size(I::SM)
                                    .disabled(true)
                                    .label(label),
                            )
                            .into_any_element()
                    }),
                }
                .into_any_element()
            }
        } else {
            let on_click = cx.listener(|this, _: &ClickEvent, _, cx| {
                this.proxy_page
                    .update(cx, |page, cx| page.test_all_visible_groups(cx));
                cx.notify();
            });
            SharedBatchActionButton {
                lang,
                build: Box::new(move |width| {
                    div()
                        .debug_selector(|| "test-all-groups".into())
                        .flex()
                        .flex_shrink_0()
                        .min_w(width)
                        .justify_end()
                        .child(
                            CellButton::new("test-all-groups")
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Small)
                                .leading(CellIcon::Bolt)
                                .icon_size(I::SM)
                                .disabled(tests_blocked)
                                .label(tr(lang, "proxies.test_all_groups"))
                                .on_click(on_click),
                        )
                        .into_any_element()
                }),
            }
            .into_any_element()
        }
    });

    let title_suffix = h_flex()
        .min_w_0()
        .items_center()
        .gap_n(space::_10)
        .child(mode_selector(view, cx))
        .when(!direct, |bar| {
            bar.child(
                div()
                    .debug_selector(|| "proxies-global-search".into())
                    .w_n(if compact_search { 156. } else { 216. })
                    .min_w_n(120.)
                    .flex_shrink(1.)
                    .child(SearchField::new(&search)),
            )
        });
    let refresh_loading = view.is_pending(&["proxy_groups"]);
    let refresh_button = div()
        .id("refresh-proxies-wrap")
        .debug_selector(|| "refresh-proxies".into())
        .flex_shrink_0()
        .tooltip(tip(tr(lang, "common.refresh")))
        .child(if refresh_loading {
            CellButton::new("refresh-proxies")
                .variant(ButtonVariant::Icon)
                .disabled(true)
                .icon_slot(motion::spin(
                    CellIcon::RotateCw.el(I::MD, ink(c::GLYPH, cx)),
                    "refresh-proxies-spin",
                ))
        } else {
            CellButton::new("refresh-proxies")
                .variant(ButtonVariant::Icon)
                .icon(CellIcon::RotateCw)
                .icon_size(I::MD)
                .on_click(
                    cx.listener(|this, _, _, cx| this.dispatch(UiAction::RefreshProxies, cx)),
                )
        });
    let mut header = PageHeader::new(tr(lang, "proxies.title"))
        .title_suffix(title_suffix)
        .child(refresh_button);
    if let Some(btn) = batch_action {
        header = header.child(btn);
    }

    let topbar = full_bleed_topbar("proxies-topbar", hairline).child(header);

    v_flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(topbar)
        .child(view.proxy_page.clone())
        .into_any_element()
}

/// Outer-viewport progressive blur rim wrapper mirroring `cell_ui::ScrollBody`'s post-prepaint
/// `Edged` pass so `list_rims`, `top_frost`, and `icon_rims_x` track live scroll offsets in the
/// same frame with zero per-row overhead and zero interference with `VirtualListScrollHandle`.
enum ScrollRimsKind {
    Vertical(Hsla),
    Matrix(Hsla),
    Horizontal(Hsla),
}

struct ScrollRims {
    child: AnyElement,
    handle: ScrollHandle,
    kind: ScrollRimsKind,
}

impl ScrollRims {
    fn vertical(child: impl IntoElement, handle: ScrollHandle, tone: Hsla) -> Self {
        Self {
            child: child.into_any_element(),
            handle,
            kind: ScrollRimsKind::Vertical(tone),
        }
    }

    fn matrix(child: impl IntoElement, handle: ScrollHandle, tone: Hsla) -> Self {
        Self {
            child: child.into_any_element(),
            handle,
            kind: ScrollRimsKind::Matrix(tone),
        }
    }

    fn horizontal(child: impl IntoElement, handle: ScrollHandle, tone: Hsla) -> Self {
        Self {
            child: child.into_any_element(),
            handle,
            kind: ScrollRimsKind::Horizontal(tone),
        }
    }

    fn edges(&self) -> (f32, f32) {
        let offset = self.handle.offset();
        let max_offset = self.handle.max_offset();
        match self.kind {
            ScrollRimsKind::Horizontal(_) => {
                let scrolled = (-f32::from(offset.x)).max(0.);
                let max = f32::from(max_offset.x).max(0.);
                (scrolled, (max - scrolled).max(0.))
            }
            ScrollRimsKind::Vertical(_) | ScrollRimsKind::Matrix(_) => {
                let scrolled = (-f32::from(offset.y)).max(0.);
                let max = f32::from(max_offset.y).max(0.);
                (scrolled, (max - scrolled).max(0.))
            }
        }
    }
}

impl IntoElement for ScrollRims {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for ScrollRims {
    type RequestLayoutState = ();
    type PrepaintState = Option<AnyElement>;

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
    ) -> Option<AnyElement> {
        self.child.prepaint(window, cx);
        let (scrolled, rest) = self.edges();
        if scrolled <= 0.5 && rest <= 0.5 {
            return None;
        }
        let edge = match self.kind {
            ScrollRimsKind::Vertical(tone) => cell_bridge::list_rims(tone, scrolled, rest, cx),
            ScrollRimsKind::Matrix(tone) => div()
                .absolute()
                .inset_0()
                .when(scrolled > 0.5, |d| {
                    d.child(cell_bridge::top_frost(tone, scrolled, cx))
                })
                .when(rest > 0.5, |d| {
                    d.child(cell_bridge::list_rims(tone, 0., rest, cx))
                }),
            ScrollRimsKind::Horizontal(tone) => {
                cell_bridge::icon_rims_x(tone, scrolled, rest, cx)
            }
        };
        let mut overlay = div().size_full().child(edge).into_any_element();
        overlay.prepaint_as_root(
            bounds.origin,
            bounds.size.map(AvailableSpace::Definite),
            window,
            cx,
        );
        Some(overlay)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        overlay: &mut Option<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        if let Some(overlay) = overlay {
            overlay.paint(window, cx);
        }
    }
}
