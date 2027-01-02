use std::{
    borrow::Cow,
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::Instant,
};

use crate::appearance::metrics;
use crate::cell_bridge::{
    cell_dropdown, cell_list_group, cell_menu_pill_trigger, fade_text,
};
use crate::domain::{Connection, ConnectionPinCandidates, ConnectionSnapshot, ProxySnapshot};
use crate::ui::UiAction;
use cell_ui::{
    Align, Badge, BadgeVariant, Button as CellButton, ButtonVariant, Empty, Icon as CellIcon,
    LampState, Look, Menu, MenuItem, Placement, ScrollBody, SearchField, SegmentItem, Segmented,
    Shown, Side,
    TwExt as _, TwSurfaceExt as _, motion as cell_motion, palette as c, popup, skin,
    theme::{ink, ink_alpha, is_dark},
    tip,
    tokens::{
        icon as I, radius,
        role::{control, line},
        space, style,
    },
};
#[cfg(test)]
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::{
    Sizable as _, WindowExt as _,
    dialog::DialogButtonProps,
    h_flex,
    table::{Column, ColumnSort, DataTable, TableDelegate, TableState},
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use crate::{
    format,
    i18n::{self, Lang, tr},
    view::MainView,
};

use super::components::{PageHeader, full_bleed_topbar};
use super::filters::{self, ConnectionFilter, ConnectionOutboundFilter};
use crate::ui::Page;

mod cards;
mod inspector;
pub(crate) mod pin;

use cards::{
    CardListItem, card_sizes, chain_pill, connection_chain_label, connection_rule,
    connection_target, outbound_kind, render_cards,
};
pub use inspector::InspectorPanelState;

const MAX_CLOSED_CONNECTIONS: usize = 200;

/// 列名对应的 i18n key（与 columns 的声明顺序一致）。
const COLUMN_KEYS: [&str; 9] = [
    "connections.col.process",
    "connections.col.target",
    "connections.col.rule",
    "connections.col.chains",
    "connections.col.upload",
    "connections.col.download",
    "connections.col.upload_rate",
    "connections.col.download_rate",
    "connections.col.actions",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConnectionTab {
    #[default]
    Active,
    Closed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConnectionLayout {
    #[default]
    Radar,
    Stream,
    Table,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RadarGroupBy {
    #[default]
    Host,
    Chain,
    Process,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConnectionGroupBy {
    #[default]
    None,
    Host,
    Chain,
    Process,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConnectionOutboundKind {
    #[default]
    Proxy,
    Direct,
    Tailscale,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionSelection {
    Group(String),
    Connection(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConnectionSortKey {
    #[default]
    Default,
    LiveRate,
    TotalTraffic,
    Process,
    Rule,
    Chains,
    UploadRate,
    DownloadRate,
    Upload,
    Download,
    Start,
    Target,
}

impl ConnectionSortKey {
    const ALL: [Self; 12] = [
        Self::LiveRate,
        Self::TotalTraffic,
        Self::Target,
        Self::Process,
        Self::Rule,
        Self::Chains,
        Self::UploadRate,
        Self::DownloadRate,
        Self::Upload,
        Self::Download,
        Self::Start,
        Self::Default,
    ];

    fn label_key(self) -> &'static str {
        match self {
            Self::Default => "connections.sort.default",
            Self::LiveRate => "connections.sort.live_rate",
            Self::TotalTraffic => "connections.sort.total_traffic",
            Self::Process => "connections.col.process",
            Self::Rule => "connections.col.rule",
            Self::Chains => "connections.col.chains",
            Self::DownloadRate => "connections.sort.download_rate",
            Self::UploadRate => "connections.sort.upload_rate",
            Self::Download => "connections.sort.download",
            Self::Upload => "connections.sort.upload",
            Self::Start => "connections.sort.start",
            Self::Target => "connections.sort.target",
        }
    }

    fn table_column(self) -> Option<usize> {
        match self {
            Self::Process => Some(0),
            Self::Target => Some(1),
            Self::Rule => Some(2),
            Self::Chains => Some(3),
            Self::Upload => Some(4),
            Self::Download => Some(5),
            Self::UploadRate => Some(6),
            Self::DownloadRate => Some(7),
            Self::Default | Self::LiveRate | Self::TotalTraffic | Self::Start => None,
        }
    }

    fn from_table_column(col: usize) -> Option<Self> {
        match col {
            0 => Some(Self::Process),
            1 => Some(Self::Target),
            2 => Some(Self::Rule),
            3 => Some(Self::Chains),
            4 => Some(Self::Upload),
            5 => Some(Self::Download),
            6 => Some(Self::UploadRate),
            7 => Some(Self::DownloadRate),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ClosedConnection {
    pub connection: Connection,
    pub closed_at: i64,
}

#[derive(Debug)]
pub struct ConnectionGroup {
    pub key: String,
    pub title: SharedString,
    pub subtitle: SharedString,
    pub outbound: ConnectionOutboundKind,
    pub processes: Vec<SharedString>,
    pub chains: Vec<SharedString>,
    pub rules: Vec<SharedString>,
    pub representative_entry: Option<usize>,
    pub can_pin: bool,
    pub active_ids: Vec<String>,
    pub items: Vec<usize>,
    pub upload: u64,
    pub download: u64,
    pub upload_rate: u64,
    pub download_rate: u64,
    pub share_ratio: f32,
}

pub(crate) fn available_content_width(view: &MainView, window: &Window) -> f32 {
    let sidebar = if view.sidebar_collapsed() {
        metrics::SIDEBAR_COLLAPSED_WIDTH
    } else {
        metrics::SIDEBAR_EXPANDED_WIDTH
    };
    (f32::from(window.viewport_size().width) - sidebar - metrics::WINDOW_INSET).max(320.0)
}

/// 连接表共享不可变快照；按钮通过弱实体句柄即时派发 typed action。
pub struct ConnectionsDelegate {
    pub snapshot: Option<Arc<ConnectionSnapshot>>,
    pending_snapshot: Option<Option<Arc<ConnectionSnapshot>>>,
    pub proxies: Arc<ProxySnapshot>,
    pub closed: Vec<ClosedConnection>,
    pub filter: ConnectionFilter,
    pub tab: ConnectionTab,
    pub layout: ConnectionLayout,
    pub radar_group_by: RadarGroupBy,
    pub stream_group_by: ConnectionGroupBy,
    pub paused: bool,
    pub sort_key: ConnectionSortKey,
    pub sort_desc: bool,
    pub rows: Vec<usize>,
    pub selected: Option<ConnectionSelection>,
    pub(crate) card_groups: Vec<Rc<ConnectionGroup>>,
    pub(crate) card_items: Rc<Vec<CardListItem>>,
    pub(crate) card_sizes: Rc<Vec<Size<Pixels>>>,
    pub(crate) expanded_groups: HashSet<String>,
    columns: Vec<Column>,
    actions: WeakEntity<MainView>,
    language: Lang,
    sampled_at: Option<Instant>,
    rates: Vec<(u64, u64)>,
    network_choices: Vec<(String, String)>,
    outbound_counts: (usize, usize, usize),
    sort: Option<(usize, ColumnSort)>,
    last_clicked_connection: Option<String>,
    last_click_switched_to: Option<String>,
    suppress_double_click_sheet: Cell<bool>,
    row_menu: Option<(usize, Point<Pixels>)>,
}

impl ConnectionsDelegate {
    pub fn new(actions: WeakEntity<MainView>) -> Self {
        // 创建时使用英文；设置响应到达后同步列名。
        let language = Lang::En;
        Self {
            snapshot: None,
            pending_snapshot: None,
            proxies: Arc::default(),
            closed: Vec::new(),
            filter: Default::default(),
            tab: ConnectionTab::Active,
            layout: ConnectionLayout::Radar,
            radar_group_by: RadarGroupBy::Host,
            stream_group_by: ConnectionGroupBy::None,
            paused: false,
            sort_key: ConnectionSortKey::Default,
            sort_desc: true,
            rows: Vec::new(),
            selected: None,
            card_groups: Vec::new(),
            card_items: Rc::new(Vec::new()),
            card_sizes: Rc::new(Vec::new()),
            expanded_groups: HashSet::new(),
            // Retain readable widths; the table scrolls horizontally in smaller windows.
            columns: vec![
                Column::new("process", tr(language, COLUMN_KEYS[0]))
                    .width(104.)
                    .sortable(),
                Column::new("target", tr(language, COLUMN_KEYS[1]))
                    .width(260.)
                    .sortable(),
                Column::new("rule", tr(language, COLUMN_KEYS[2]))
                    .width(156.)
                    .sortable(),
                Column::new("chains", tr(language, COLUMN_KEYS[3]))
                    .width(148.)
                    .sortable(),
                Column::new("upload", tr(language, COLUMN_KEYS[4]))
                    .width(74.)
                    .text_right()
                    .sortable(),
                Column::new("download", tr(language, COLUMN_KEYS[5]))
                    .width(74.)
                    .text_right()
                    .sortable(),
                Column::new("upload_rate", tr(language, COLUMN_KEYS[6]))
                    .width(84.)
                    .text_right()
                    .sortable(),
                Column::new("download_rate", tr(language, COLUMN_KEYS[7]))
                    .width(84.)
                    .text_right()
                    .sortable(),
                Column::new("actions", tr(language, COLUMN_KEYS[8])).width(56.),
            ],
            actions,
            language,
            sampled_at: None,
            rates: Vec::new(),
            network_choices: Vec::new(),
            outbound_counts: (0, 0, 0),
            sort: None,
            last_clicked_connection: None,
            last_click_switched_to: None,
            suppress_double_click_sheet: Cell::new(false),
            row_menu: None,
        }
    }

    pub fn effective_group_by(&self) -> ConnectionGroupBy {
        match self.layout {
            ConnectionLayout::Radar => match self.radar_group_by {
                RadarGroupBy::Host => ConnectionGroupBy::Host,
                RadarGroupBy::Chain => ConnectionGroupBy::Chain,
                RadarGroupBy::Process => ConnectionGroupBy::Process,
            },
            ConnectionLayout::Stream => self.stream_group_by,
            ConnectionLayout::Table => ConnectionGroupBy::None,
        }
    }

    pub fn sync(
        &mut self,
        snapshot: Option<Arc<ConnectionSnapshot>>,
        proxies: Arc<ProxySnapshot>,
        filter: ConnectionFilter,
    ) -> bool {
        self.sync_at(snapshot, proxies, filter, Instant::now())
    }

    fn sync_at(
        &mut self,
        snapshot: Option<Arc<ConnectionSnapshot>>,
        proxies: Arc<ProxySnapshot>,
        filter: ConnectionFilter,
        now: Instant,
    ) -> bool {
        let proxies_changed = !Arc::ptr_eq(&self.proxies, &proxies);
        if proxies_changed {
            self.proxies = proxies;
        }
        if self.paused {
            self.pending_snapshot = Some(snapshot);
            if self.filter == filter && !proxies_changed {
                return false;
            }
            self.filter = filter;
            self.rebuild_rows();
            return true;
        }
        self.apply_snapshot(snapshot, filter, proxies_changed, now)
    }

    fn apply_snapshot(
        &mut self,
        snapshot: Option<Arc<ConnectionSnapshot>>,
        filter: ConnectionFilter,
        proxies_changed: bool,
        now: Instant,
    ) -> bool {
        let same = match (&self.snapshot, &snapshot) {
            (Some(old), Some(new)) => Arc::ptr_eq(old, new),
            (None, None) => true,
            _ => false,
        };
        if same && self.filter == filter && !proxies_changed {
            return false;
        }
        if !same {
            let elapsed = self
                .sampled_at
                .map(|at| now.saturating_duration_since(at).as_secs_f64())
                .unwrap_or(0.);
            if let (Some(old_snapshot), Some(new_snapshot)) =
                (self.snapshot.as_ref(), snapshot.as_ref())
            {
                record_closed_connections(&mut self.closed, old_snapshot, new_snapshot);
            }
            if let Some(new_snapshot) = snapshot.as_ref() {
                let conns = new_snapshot.connections.as_slice();
                self.rates.clear();
                if elapsed > 0.
                    && elapsed <= 10.
                    && let Some(old_snapshot) = self.snapshot.as_ref()
                    && !old_snapshot.connections.is_empty()
                {
                    let inv_elapsed = 1.0 / elapsed;
                    let previous: HashMap<&str, &Connection> = old_snapshot
                        .connections
                        .iter()
                        .map(|r| (r.id.as_str(), r))
                        .collect();
                    self.rates.extend(conns.iter().map(|r| {
                        previous
                            .get(r.id.as_str())
                            .filter(|old| old.start == r.start)
                            .map_or((0, 0), |old| {
                                (
                                    (r.upload.saturating_sub(old.upload) as f64 * inv_elapsed)
                                        as u64,
                                    (r.download.saturating_sub(old.download) as f64 * inv_elapsed)
                                        as u64,
                                )
                            })
                    }));
                } else {
                    self.rates.resize(conns.len(), (0, 0));
                }
            } else {
                self.rates.clear();
            }
            self.sampled_at = snapshot.as_ref().map(|_| now);
        }
        self.snapshot = snapshot;
        self.filter = filter;
        if !same {
            self.rebuild_choices();
        }
        self.rebuild_rows();
        true
    }

    fn rebuild_choices(&mut self) {
        let conns: Vec<&Connection> = match self.tab {
            ConnectionTab::Active => self
                .snapshot
                .as_ref()
                .map(|s| s.connections.iter().collect())
                .unwrap_or_default(),
            ConnectionTab::Closed => self.closed.iter().map(|c| &c.connection).collect(),
        };
        if conns.is_empty() {
            self.network_choices.clear();
            return;
        }
        self.network_choices = filters::choices(conns.iter().filter_map(|r| {
            if r.network.is_empty() {
                None
            } else if r.network.eq_ignore_ascii_case("tcp") {
                Some(Cow::Borrowed("TCP"))
            } else if r.network.eq_ignore_ascii_case("udp") {
                Some(Cow::Borrowed("UDP"))
            } else {
                Some(Cow::Owned(r.network.to_ascii_uppercase()))
            }
        }));
    }

    fn rebuild_rows(&mut self) {
        self.outbound_counts = self.count_outbounds();
        let prepared = self.filter.prepare_with_proxies(Some(&self.proxies));
        self.rows = match self.tab {
            ConnectionTab::Active => self.snapshot.as_ref().map_or_else(Vec::new, |s| {
                s.connections
                    .iter()
                    .enumerate()
                    .filter(|(_, row)| prepared.matches(row))
                    .map(|(i, _)| i)
                    .collect()
            }),
            ConnectionTab::Closed => self
                .closed
                .iter()
                .enumerate()
                .filter(|(_, row)| prepared.matches(&row.connection))
                .map(|(i, _)| i)
                .collect(),
        };
        self.sort_rows();
        self.rebuild_card_items();
    }

    fn rebuild_card_items(&mut self) {
        self.card_groups.clear();
        let mut items = Vec::new();
        let group_by = self.effective_group_by();
        let is_radar = self.layout == ConnectionLayout::Radar;
        match group_by {
            ConnectionGroupBy::None => {
                items.reserve(self.rows.len());
                for (list_ix, &entry_ix) in self.rows.iter().enumerate() {
                    items.push(CardListItem::Single { list_ix, entry_ix });
                }
            }
            ConnectionGroupBy::Host | ConnectionGroupBy::Chain | ConnectionGroupBy::Process => {
                struct GroupAccum {
                    group: ConnectionGroup,
                    proxy_count: usize,
                    direct_count: usize,
                    tailscale_count: usize,
                    processes: HashSet<String>,
                    chains: HashSet<String>,
                    hosts: HashSet<String>,
                    rules: HashSet<String>,
                }
                let mut accums: Vec<GroupAccum> = Vec::new();
                let mut index_by_key: HashMap<String, usize> = HashMap::new();
                for &entry_ix in &self.rows {
                    let Some((conn, (up_rate, down_rate), _)) = self.entry(entry_ix) else {
                        continue;
                    };
                    let host = connection_target(conn);
                    let chain = connection_chain_label(self.language, conn);
                    let process_display = if conn.process.is_empty() {
                        tr(self.language, "connections.unknown_process").to_owned()
                    } else {
                        conn.process.clone()
                    };
                    let (key, title) = match group_by {
                        ConnectionGroupBy::Host => (host.clone(), host.clone()),
                        ConnectionGroupBy::Chain => (chain.clone(), chain.clone()),
                        ConnectionGroupBy::Process => {
                            let key = if conn.process.is_empty() {
                                "__unknown__".to_owned()
                            } else {
                                conn.process.clone()
                            };
                            (key, process_display)
                        }
                        ConnectionGroupBy::None => unreachable!(),
                    };
                    let group_ix = if let Some(&existing) = index_by_key.get(&key) {
                        existing
                    } else {
                        let next_ix = accums.len();
                        index_by_key.insert(key.clone(), next_ix);
                        accums.push(GroupAccum {
                            group: ConnectionGroup {
                                key,
                                title: title.into(),
                                subtitle: SharedString::default(),
                                outbound: ConnectionOutboundKind::Proxy,
                                processes: Vec::new(),
                                chains: Vec::new(),
                                rules: Vec::new(),
                                representative_entry: None,
                                can_pin: false,
                                active_ids: Vec::new(),
                                items: Vec::new(),
                                upload: 0,
                                download: 0,
                                upload_rate: 0,
                                download_rate: 0,
                                share_ratio: 0.0,
                            },
                            proxy_count: 0,
                            direct_count: 0,
                            tailscale_count: 0,
                            processes: HashSet::new(),
                            chains: HashSet::new(),
                            hosts: HashSet::new(),
                            rules: HashSet::new(),
                        });
                        next_ix
                    };
                    let acc = &mut accums[group_ix];
                    acc.group.items.push(entry_ix);
                    if self.tab == ConnectionTab::Active {
                        acc.group.active_ids.push(conn.id.clone());
                    }
                    acc.group.upload = acc.group.upload.saturating_add(conn.upload);
                    acc.group.download = acc.group.download.saturating_add(conn.download);
                    acc.group.upload_rate = acc.group.upload_rate.saturating_add(up_rate);
                    acc.group.download_rate = acc.group.download_rate.saturating_add(down_rate);
                    match outbound_kind(conn, Some(&self.proxies)) {
                        ConnectionOutboundKind::Proxy => acc.proxy_count += 1,
                        ConnectionOutboundKind::Direct => acc.direct_count += 1,
                        ConnectionOutboundKind::Tailscale => acc.tailscale_count += 1,
                    }
                    if !conn.process.is_empty() {
                        acc.processes.insert(conn.process.clone());
                    }
                    if !chain.is_empty() {
                        acc.chains.insert(chain);
                    }
                    if !host.is_empty() {
                        acc.hosts.insert(host);
                    }
                    let rule = connection_rule(conn);
                    if !rule.is_empty() {
                        acc.rules.insert(rule);
                    }
                    let conn_can_pin = !ConnectionPinCandidates::from_connection(conn).is_empty();
                    if conn_can_pin && !acc.group.can_pin {
                        acc.group.representative_entry = Some(entry_ix);
                        acc.group.can_pin = true;
                    } else if acc.group.representative_entry.is_none() {
                        acc.group.representative_entry = Some(entry_ix);
                    }
                }
                let total_live_rate: u64 = accums.iter().fold(0u64, |sum, acc| {
                    sum.saturating_add(acc.group.upload_rate)
                        .saturating_add(acc.group.download_rate)
                });
                let total_bytes: u64 = accums.iter().fold(0u64, |sum, acc| {
                    sum.saturating_add(acc.group.upload)
                        .saturating_add(acc.group.download)
                });
                self.card_groups = accums
                    .into_iter()
                    .map(|mut acc| {
                        acc.group.outbound = if acc.tailscale_count >= acc.proxy_count
                            && acc.tailscale_count >= acc.direct_count
                            && acc.tailscale_count > 0
                        {
                            ConnectionOutboundKind::Tailscale
                        } else if acc.proxy_count >= acc.direct_count && acc.proxy_count > 0 {
                            ConnectionOutboundKind::Proxy
                        } else {
                            ConnectionOutboundKind::Direct
                        };
                        let sorted = |values: HashSet<String>| {
                            let mut labels: Vec<_> =
                                values.into_iter().map(SharedString::from).collect();
                            labels.sort_unstable();
                            labels
                        };
                        let processes = sorted(acc.processes);
                        let chains = sorted(acc.chains);
                        let hosts = sorted(acc.hosts);
                        let mut rules = sorted(acc.rules);
                        rules.truncate(8);

                        let summary_list = |list: &[SharedString]| -> SharedString {
                            match list.len() {
                                0 => SharedString::default(),
                                1 => list[0].clone(),
                                n => format!("{} +{}", list[0], n - 1).into(),
                            }
                        };
                        let mut sub_parts = Vec::new();
                        match group_by {
                            ConnectionGroupBy::Host => {
                                let c = summary_list(&chains);
                                if !c.is_empty() {
                                    sub_parts.push(c);
                                }
                                let p = summary_list(&processes);
                                if !p.is_empty() {
                                    sub_parts.push(p);
                                }
                            }
                            ConnectionGroupBy::Chain => {
                                let h = summary_list(&hosts);
                                if !h.is_empty() {
                                    sub_parts.push(h);
                                }
                                let p = summary_list(&processes);
                                if !p.is_empty() {
                                    sub_parts.push(p);
                                }
                            }
                            ConnectionGroupBy::Process => {
                                let c = summary_list(&chains);
                                if !c.is_empty() {
                                    sub_parts.push(c);
                                }
                                let h = summary_list(&hosts);
                                if !h.is_empty() {
                                    sub_parts.push(h);
                                }
                            }
                            ConnectionGroupBy::None => {}
                        }
                        acc.group.subtitle = sub_parts.join(" · ").into();
                        acc.group.processes = processes;
                        acc.group.chains = chains;
                        acc.group.rules = rules;
                        acc.group.share_ratio = if total_live_rate > 0 {
                            (acc.group
                                .upload_rate
                                .saturating_add(acc.group.download_rate)
                                as f32
                                / total_live_rate as f32)
                                .clamp(0.0, 1.0)
                        } else if total_bytes > 0 {
                            (acc.group.upload.saturating_add(acc.group.download) as f32
                                / total_bytes as f32)
                                .clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        Rc::new(acc.group)
                    })
                    .collect();
                self.sort_groups();
                for (group_ix, group) in self.card_groups.iter().enumerate() {
                    items.push(CardListItem::GroupHeader {
                        group_ix,
                        radar: is_radar,
                    });
                    if self.expanded_groups.contains(&group.key) {
                        let last_ix = group.items.len().saturating_sub(1);
                        for (child_ix, &entry_ix) in group.items.iter().enumerate() {
                            items.push(CardListItem::GroupChild {
                                entry_ix,
                                is_last: child_ix == last_ix,
                            });
                        }
                    }
                }
            }
        }
        self.card_sizes = card_sizes(&items);
        self.card_items = Rc::new(items);
        self.sync_selection();
    }

    fn sync_selection(&mut self) {
        if self.rows.is_empty() {
            self.selected = None;
            self.last_clicked_connection = None;
            self.last_click_switched_to = None;
            return;
        }
        let has_groups = self.effective_group_by() != ConnectionGroupBy::None;
        let valid = match self.selected.as_ref() {
            Some(ConnectionSelection::Group(key)) => {
                has_groups && self.card_groups.iter().any(|g| &g.key == key)
            }
            Some(ConnectionSelection::Connection(id)) => self.find_visible_connection(id).is_some(),
            None => false,
        };
        if valid {
            return;
        }
        self.last_clicked_connection = None;
        self.last_click_switched_to = None;
        self.selected = if has_groups {
            self.card_groups
                .first()
                .map(|g| ConnectionSelection::Group(g.key.clone()))
        } else {
            self.rows
                .first()
                .and_then(|&ix| self.entry(ix))
                .map(|(conn, _, _)| ConnectionSelection::Connection(conn.id.clone()))
        };
    }

    pub(crate) fn find_visible_connection(
        &self,
        id: &str,
    ) -> Option<(&Connection, (u64, u64), Option<i64>)> {
        for &entry_ix in &self.rows {
            if let Some((conn, rate, closed_at)) = self.entry(entry_ix)
                && conn.id == id
            {
                return Some((conn, rate, closed_at));
            }
        }
        None
    }

    pub fn select_connection(&mut self, id: &str) -> bool {
        if self.find_visible_connection(id).is_none() {
            return false;
        }
        let next = Some(ConnectionSelection::Connection(id.to_owned()));
        if self.selected == next {
            return false;
        }
        self.selected = next;
        true
    }

    pub fn select_group(&mut self, key: &str) -> bool {
        if !self.card_groups.iter().any(|g| g.key == key) {
            return false;
        }
        let next = Some(ConnectionSelection::Group(key.to_owned()));
        if self.selected == next {
            return false;
        }
        self.selected = next;
        self.last_clicked_connection = None;
        self.last_click_switched_to = None;
        true
    }

    pub fn select_table_row(&mut self, row_ix: usize) -> bool {
        let Some(&entry_ix) = self.rows.get(row_ix) else {
            return false;
        };
        let Some((conn, _, _)) = self.entry(entry_ix) else {
            return false;
        };
        let id = conn.id.clone();
        self.select_connection(&id)
    }

    pub fn selected_table_row(&self) -> Option<usize> {
        let Some(ConnectionSelection::Connection(id)) = self.selected.as_ref() else {
            return None;
        };
        self.rows.iter().position(|&entry_ix| {
            self.entry(entry_ix)
                .is_some_and(|(conn, _, _)| conn.id == *id)
        })
    }

    pub fn table_row_connection(&self, row_ix: usize) -> Option<(Connection, bool, Option<i64>)> {
        if self.suppress_double_click_sheet.take() {
            return None;
        }
        let &entry_ix = self.rows.get(row_ix)?;
        let (conn, _, closed_at) = self.entry(entry_ix)?;
        Some((conn.clone(), self.tab == ConnectionTab::Active, closed_at))
    }

    pub fn selected_connection_for_sheet(&self) -> Option<(Connection, bool, Option<i64>)> {
        let is_active = self.tab == ConnectionTab::Active;
        match self.selected.as_ref() {
            Some(ConnectionSelection::Connection(id)) => self
                .find_visible_connection(id)
                .map(|(conn, _, closed_at)| (conn.clone(), is_active, closed_at)),
            Some(ConnectionSelection::Group(key)) => self
                .card_groups
                .iter()
                .find(|g| &g.key == key)
                .and_then(|g| g.representative_entry)
                .and_then(|ix| self.entry(ix))
                .map(|(conn, _, closed_at)| (conn.clone(), is_active, closed_at)),
            None => self
                .rows
                .first()
                .and_then(|&ix| self.entry(ix))
                .map(|(conn, _, closed_at)| (conn.clone(), is_active, closed_at)),
        }
    }

    fn sort_groups(&mut self) {
        let desc = self.sort_desc;
        match self.sort_key {
            ConnectionSortKey::LiveRate => self.card_groups.sort_by(|a, b| {
                let ord = (a.upload_rate + a.download_rate).cmp(&(b.upload_rate + b.download_rate));
                (if desc { ord.reverse() } else { ord })
                    .then((b.upload + b.download).cmp(&(a.upload + a.download)))
                    .then(a.title.cmp(&b.title))
            }),
            ConnectionSortKey::TotalTraffic => self.card_groups.sort_by(|a, b| {
                let ord = (a.upload + a.download).cmp(&(b.upload + b.download));
                (if desc { ord.reverse() } else { ord }).then(a.title.cmp(&b.title))
            }),
            ConnectionSortKey::DownloadRate => self.card_groups.sort_by(|a, b| {
                let ord = a.download_rate.cmp(&b.download_rate);
                (if desc { ord.reverse() } else { ord }).then(a.title.cmp(&b.title))
            }),
            ConnectionSortKey::UploadRate => self.card_groups.sort_by(|a, b| {
                let ord = a.upload_rate.cmp(&b.upload_rate);
                (if desc { ord.reverse() } else { ord }).then(a.title.cmp(&b.title))
            }),
            ConnectionSortKey::Download => self.card_groups.sort_by(|a, b| {
                let ord = a.download.cmp(&b.download);
                (if desc { ord.reverse() } else { ord }).then(a.title.cmp(&b.title))
            }),
            ConnectionSortKey::Upload => self.card_groups.sort_by(|a, b| {
                let ord = a.upload.cmp(&b.upload);
                (if desc { ord.reverse() } else { ord }).then(a.title.cmp(&b.title))
            }),
            ConnectionSortKey::Target => self.card_groups.sort_by(|a, b| {
                let ord = a.title.cmp(&b.title);
                if desc { ord.reverse() } else { ord }
            }),
            ConnectionSortKey::Process => self.card_groups.sort_by(|a, b| {
                let ord = a.processes.first().cmp(&b.processes.first());
                (if desc { ord.reverse() } else { ord }).then(a.title.cmp(&b.title))
            }),
            ConnectionSortKey::Rule => self.card_groups.sort_by(|a, b| {
                let ord = a.rules.first().cmp(&b.rules.first());
                (if desc { ord.reverse() } else { ord }).then(a.title.cmp(&b.title))
            }),
            ConnectionSortKey::Chains => self.card_groups.sort_by(|a, b| {
                let ord = a.chains.first().cmp(&b.chains.first());
                (if desc { ord.reverse() } else { ord }).then(a.title.cmp(&b.title))
            }),
            ConnectionSortKey::Default | ConnectionSortKey::Start => {
                self.card_groups.sort_by(|a, b| {
                    (b.upload_rate + b.download_rate)
                        .cmp(&(a.upload_rate + a.download_rate))
                        .then(b.items.len().cmp(&a.items.len()))
                        .then((b.upload + b.download).cmp(&(a.upload + a.download)))
                        .then(a.title.cmp(&b.title))
                });
            }
        }
    }

    pub(crate) fn entry(&self, entry_ix: usize) -> Option<(&Connection, (u64, u64), Option<i64>)> {
        match self.tab {
            ConnectionTab::Active => {
                let conn = self.snapshot.as_ref()?.connections.get(entry_ix)?;
                let rate = self.rates.get(entry_ix).copied().unwrap_or_default();
                Some((conn, rate, None))
            }
            ConnectionTab::Closed => {
                let item = self.closed.get(entry_ix)?;
                Some((&item.connection, (0, 0), Some(item.closed_at)))
            }
        }
    }

    pub fn total_count_for_tab(&self) -> usize {
        match self.tab {
            ConnectionTab::Active => self.snapshot.as_ref().map_or(0, |s| s.connections.len()),
            ConnectionTab::Closed => self.closed.len(),
        }
    }

    pub fn outbound_counts(&self) -> (usize, usize, usize) {
        self.outbound_counts
    }

    fn count_outbounds(&self) -> (usize, usize, usize) {
        let mut proxy = 0usize;
        let mut direct = 0usize;
        let mut tailscale = 0usize;
        let proxies = Some(self.proxies.as_ref());
        let mut tally = |conn: &Connection| match outbound_kind(conn, proxies) {
            ConnectionOutboundKind::Proxy => proxy += 1,
            ConnectionOutboundKind::Direct => direct += 1,
            ConnectionOutboundKind::Tailscale => tailscale += 1,
        };
        match self.tab {
            ConnectionTab::Active => {
                if let Some(snapshot) = self.snapshot.as_ref() {
                    for conn in &snapshot.connections {
                        tally(conn);
                    }
                }
            }
            ConnectionTab::Closed => {
                for item in &self.closed {
                    tally(&item.connection);
                }
            }
        }
        (proxy, direct, tailscale)
    }

    pub fn total_traffic_for_tab(&self) -> (u64, u64) {
        match self.tab {
            ConnectionTab::Active => self
                .snapshot
                .as_ref()
                .map_or((0, 0), |s| (s.upload_total, s.download_total)),
            ConnectionTab::Closed => self.closed.iter().fold((0u64, 0u64), |acc, item| {
                (
                    acc.0.saturating_add(item.connection.upload),
                    acc.1.saturating_add(item.connection.download),
                )
            }),
        }
    }

    pub fn set_tab(&mut self, tab: ConnectionTab) -> bool {
        if self.tab == tab {
            return false;
        }
        self.tab = tab;
        self.row_menu = None;
        self.rebuild_choices();
        self.rebuild_rows();
        true
    }

    pub fn set_layout(&mut self, layout: ConnectionLayout) -> bool {
        if self.layout == layout {
            return false;
        }
        self.layout = layout;
        self.row_menu = None;
        self.rebuild_card_items();
        true
    }

    pub fn set_radar_group_by(&mut self, group_by: RadarGroupBy) -> bool {
        if self.radar_group_by == group_by && self.layout == ConnectionLayout::Radar {
            return false;
        }
        self.radar_group_by = group_by;
        self.layout = ConnectionLayout::Radar;
        self.expanded_groups.clear();
        self.rebuild_card_items();
        true
    }

    pub fn set_group_by(&mut self, group_by: ConnectionGroupBy) -> bool {
        match group_by {
            ConnectionGroupBy::None => {
                let changed = self.layout != ConnectionLayout::Stream
                    || self.stream_group_by != ConnectionGroupBy::None;
                if !changed {
                    return false;
                }
                self.layout = ConnectionLayout::Stream;
                self.stream_group_by = ConnectionGroupBy::None;
                self.rebuild_card_items();
                true
            }
            ConnectionGroupBy::Process => self.set_radar_group_by(RadarGroupBy::Process),
            ConnectionGroupBy::Host | ConnectionGroupBy::Chain => {
                if self.layout == ConnectionLayout::Radar {
                    let target = if group_by == ConnectionGroupBy::Host {
                        RadarGroupBy::Host
                    } else {
                        RadarGroupBy::Chain
                    };
                    self.set_radar_group_by(target)
                } else {
                    if self.stream_group_by == group_by && self.layout == ConnectionLayout::Stream {
                        return false;
                    }
                    self.layout = ConnectionLayout::Stream;
                    self.stream_group_by = group_by;
                    self.expanded_groups.clear();
                    self.rebuild_card_items();
                    true
                }
            }
        }
    }

    pub fn toggle_pause(&mut self) {
        self.paused = !self.paused;
        if !self.paused
            && let Some(pending) = self.pending_snapshot.take()
        {
            let filter = self.filter.clone();
            self.apply_snapshot(pending, filter, false, Instant::now());
        }
    }

    pub fn clear_closed(&mut self) {
        self.closed.clear();
        if self.tab == ConnectionTab::Closed {
            self.rebuild_choices();
            self.rebuild_rows();
        }
    }

    #[cfg(test)]
    pub fn closed_count(&self) -> usize {
        self.closed.len()
    }

    #[cfg(test)]
    pub fn closed_entry_at(&self, index: usize) -> Option<&ClosedConnection> {
        self.closed.get(index)
    }

    pub fn seed_closed(&mut self, connections: &[crate::domain::ClosedConnectionEntry]) -> bool {
        if connections.is_empty() {
            return false;
        }
        let mut existing_ids: HashSet<String> = self
            .closed
            .iter()
            .map(|item| item.connection.id.clone())
            .collect();
        let now = chrono::Utc::now().timestamp();
        let mut added = false;
        for entry in connections {
            if existing_ids.insert(entry.connection.id.clone()) {
                self.closed.push(ClosedConnection {
                    connection: entry.connection.clone(),
                    closed_at: entry.closed_at.unwrap_or(now),
                });
                added = true;
            }
        }
        if !added {
            return false;
        }
        self.closed.truncate(MAX_CLOSED_CONNECTIONS);
        if self.tab == ConnectionTab::Closed {
            self.rebuild_choices();
            self.rebuild_rows();
        }
        true
    }

    pub fn toggle_group(&mut self, key: &str) {
        if !self.expanded_groups.remove(key) {
            self.expanded_groups.insert(key.to_owned());
        }
        self.rebuild_card_items();
    }

    pub fn all_groups_expanded(&self) -> bool {
        !self.card_groups.is_empty()
            && self
                .card_groups
                .iter()
                .all(|group| self.expanded_groups.contains(&group.key))
    }

    pub fn set_all_groups_expanded(&mut self, expand: bool) {
        if expand {
            for group in &self.card_groups {
                self.expanded_groups.insert(group.key.clone());
            }
        } else {
            self.expanded_groups.clear();
        }
        self.rebuild_card_items();
    }

    pub fn set_sort_key(&mut self, key: ConnectionSortKey) {
        self.sort_key = key;
        if key == ConnectionSortKey::Default {
            self.sort = None;
            self.sync_column_sort_indicators(None);
        } else if let Some(col) = key.table_column() {
            let dir = if self.sort_desc {
                ColumnSort::Descending
            } else {
                ColumnSort::Ascending
            };
            self.sort = Some((col, dir));
            self.sync_column_sort_indicators(Some((col, dir)));
        } else {
            self.sort = None;
            self.sync_column_sort_indicators(None);
        }
        self.rebuild_rows();
    }

    pub fn toggle_sort_direction(&mut self) {
        if self.sort_key == ConnectionSortKey::Default {
            return;
        }
        self.sort_desc = !self.sort_desc;
        if let Some((col, _)) = self.sort {
            let dir = if self.sort_desc {
                ColumnSort::Descending
            } else {
                ColumnSort::Ascending
            };
            self.sort = Some((col, dir));
            self.sync_column_sort_indicators(Some((col, dir)));
        }
        self.rebuild_rows();
    }

    fn sync_column_sort_indicators(&mut self, active: Option<(usize, ColumnSort)>) {
        for (ix, col) in self
            .columns
            .iter_mut()
            .enumerate()
            .filter(|(_, col)| col.sort.is_some())
        {
            col.sort = Some(match active {
                Some((target, dir)) if target == ix => dir,
                _ => ColumnSort::Default,
            });
        }
    }

    #[cfg(test)]
    fn rate_of(&self, id: &str) -> (u64, u64) {
        self.snapshot
            .as_ref()
            .and_then(|s| s.connections.iter().position(|r| r.id == id))
            .and_then(|ix| self.rates.get(ix).copied())
            .unwrap_or_default()
    }

    pub fn retain_widths(&mut self, widths: &[Pixels]) {
        for (column, width) in self.columns.iter_mut().zip(widths) {
            column.width = *width;
        }
    }

    fn sort_rows(&mut self) {
        if self.sort.is_none() && self.sort_key == ConnectionSortKey::Default {
            return;
        }
        let rates = &self.rates;
        let snapshot = self.snapshot.as_ref();
        let closed = &self.closed;
        let tab = self.tab;
        let sort_col = self.sort;
        let sort_key = self.sort_key;
        let sort_desc = self.sort_desc;
        let conn_at = |ix: usize| -> Option<&Connection> {
            match tab {
                ConnectionTab::Active => snapshot?.connections.get(ix),
                ConnectionTab::Closed => closed.get(ix).map(|c| &c.connection),
            }
        };
        let rate_at = |ix: usize| -> (u64, u64) {
            if tab == ConnectionTab::Active {
                rates.get(ix).copied().unwrap_or_default()
            } else {
                (0, 0)
            }
        };
        self.rows.sort_by(|&a, &b| {
            let (Some(ca), Some(cb)) = (conn_at(a), conn_at(b)) else {
                return std::cmp::Ordering::Equal;
            };
            let (order, descending) = if let Some((column, direction)) = sort_col {
                let ord = match column {
                    0 => ca.process.cmp(&cb.process),
                    1 => ca
                        .host
                        .cmp(&cb.host)
                        .then(ca.destination.cmp(&cb.destination)),
                    2 => ca
                        .rule
                        .cmp(&cb.rule)
                        .then(ca.rule_payload.cmp(&cb.rule_payload)),
                    3 => ca.chains.cmp(&cb.chains),
                    4 => ca.upload.cmp(&cb.upload),
                    5 => ca.download.cmp(&cb.download),
                    6 => rate_at(a).0.cmp(&rate_at(b).0),
                    7 => rate_at(a).1.cmp(&rate_at(b).1),
                    _ => std::cmp::Ordering::Equal,
                };
                (ord, direction == ColumnSort::Descending)
            } else {
                let ord = match sort_key {
                    ConnectionSortKey::LiveRate => {
                        let ra = rate_at(a);
                        let rb = rate_at(b);
                        (ra.0.saturating_add(ra.1))
                            .cmp(&(rb.0.saturating_add(rb.1)))
                            .then(
                                (ca.upload.saturating_add(ca.download))
                                    .cmp(&(cb.upload.saturating_add(cb.download))),
                            )
                    }
                    ConnectionSortKey::TotalTraffic => (ca.upload.saturating_add(ca.download))
                        .cmp(&(cb.upload.saturating_add(cb.download))),
                    ConnectionSortKey::Process => ca.process.cmp(&cb.process),
                    ConnectionSortKey::Rule => ca
                        .rule
                        .cmp(&cb.rule)
                        .then(ca.rule_payload.cmp(&cb.rule_payload)),
                    ConnectionSortKey::Chains => ca.chains.cmp(&cb.chains),
                    ConnectionSortKey::Start => ca.start.cmp(&cb.start),
                    ConnectionSortKey::Target => connection_target(ca).cmp(&connection_target(cb)),
                    ConnectionSortKey::Upload => ca.upload.cmp(&cb.upload),
                    ConnectionSortKey::Download => ca.download.cmp(&cb.download),
                    ConnectionSortKey::UploadRate => rate_at(a).0.cmp(&rate_at(b).0),
                    ConnectionSortKey::DownloadRate => rate_at(a).1.cmp(&rate_at(b).1),
                    ConnectionSortKey::Default => std::cmp::Ordering::Equal,
                };
                (ord, sort_desc)
            };
            (if descending { order.reverse() } else { order }).then(ca.id.cmp(&cb.id))
        });
    }

    /// 语言切换后重设列名；返回是否有变化（调用方据此 refresh 表格）。
    pub fn set_language(&mut self, language: Lang) -> bool {
        if self.language == language {
            return false;
        }
        self.language = language;
        for (column, key) in self.columns.iter_mut().zip(COLUMN_KEYS) {
            column.name = tr(language, key).into();
        }
        self.rebuild_card_items();
        true
    }
}

impl TableDelegate for ConnectionsDelegate {
    fn columns_count(&self, _cx: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _cx: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, col_ix: usize, _cx: &App) -> Column {
        self.columns[col_ix].clone()
    }

    fn render_th(
        &mut self,
        col_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        div()
            .debug_selector(move || format!("connection-header-{col_ix}"))
            .size_full()
            .flex()
            .items_center()
            .when((4..=7).contains(&col_ix), |el| el.justify_end())
            .type_style(style::CAPTION)
            .muted_fg(cx)
            .child(self.columns[col_ix].name.clone())
    }

    fn perform_sort(
        &mut self,
        col_ix: usize,
        sort: ColumnSort,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        self.sort = (sort != ColumnSort::Default).then_some((col_ix, sort));
        if sort == ColumnSort::Default {
            self.sort_key = ConnectionSortKey::Default;
        } else {
            self.sort_desc = sort == ColumnSort::Descending;
            if let Some(key) = ConnectionSortKey::from_table_column(col_ix) {
                self.sort_key = key;
            }
        }
        self.sync_column_sort_indicators(self.sort);
        self.rows.sort_unstable();
        self.sort_rows();
        self.rebuild_card_items();
        let actions = self.actions.clone();
        let table_handle = cx.entity().downgrade();
        cx.defer(move |cx| {
            let _ = table_handle.update(cx, |table, cx| {
                sync_table_selected_row(table, cx);
            });
            let _ = actions.update(cx, |_, cx| cx.notify());
        });
        cx.notify();
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let Some(&entry_ix) = self.rows.get(row_ix) else {
            return div().into_any_element();
        };
        let Some((connection, (up_rate, down_rate), _)) = self.entry(entry_ix) else {
            return div().into_any_element();
        };
        let is_active = self.tab == ConnectionTab::Active;
        let text = |content: String| {
            fade_text(content, style::LABEL, false, ink(c::FOREGROUND, cx), cx)
                .w_full()
                .into_any_element()
        };
        match col_ix {
            0 => text(if connection.process.is_empty() {
                tr(self.language, "connections.unknown_process").into()
            } else {
                connection.process.clone()
            }),
            1 => {
                let target = connection_target(connection);
                div()
                    .id(SharedString::from(format!("conn-target-{}", connection.id)))
                    .w_full()
                    .min_w_0()
                    .cursor_pointer()
                    .hover(|style| style.opacity(0.75))
                    .tooltip(tip(target.clone()))
                    .child(fade_text(target, style::LABEL, false, ink(c::PRIMARY, cx), cx).w_full())
                    .into_any_element()
            }
            2 => text(if connection.rule_payload.is_empty() {
                connection.rule.clone()
            } else {
                format!("{} {}", connection.rule, connection.rule_payload)
            }),
            3 => text(connection_chain_label(self.language, connection)),
            4 => div()
                .type_style(style::LABEL.tabular())
                .mono()
                .muted_fg(cx)
                .child(format::bytes(connection.upload))
                .into_any_element(),
            5 => div()
                .type_style(style::LABEL.tabular())
                .mono()
                .muted_fg(cx)
                .child(format::bytes(connection.download))
                .into_any_element(),
            6 | 7 => {
                if !is_active {
                    return div()
                        .type_style(style::LABEL)
                        .muted_fg(cx)
                        .child("—")
                        .into_any_element();
                }
                let value = if col_ix == 6 { up_rate } else { down_rate };
                let active_tone = if col_ix == 6 {
                    c::INFO
                } else {
                    c::PRIMARY
                };
                div()
                    .type_style(style::LABEL.tabular())
                    .mono()
                    .when(value > 0, |el| el.tone_fg(active_tone, cx))
                    .when(value == 0, |el| el.muted_fg(cx))
                    .child(format::rate(value))
                    .into_any_element()
            }
            8 => {
                if !is_active {
                    return div().into_any_element();
                }
                let id = connection.id.clone();
                let actions = self.actions.clone();
                div()
                    .debug_selector(move || format!("close-connection-{row_ix}"))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(
                        div()
                            .id(SharedString::from(format!("close-conn-{}", connection.id)))
                            .fixed_box()
                            .h_n(22.)
                            .px_n(space::_8)
                            .centered()
                            .cursor_pointer()
                            .type_style(style::CAPTION)
                            .destructive_fg(cx)
                            .child(tr(self.language, "connections.close"))
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                let _ = actions.update(cx, |view, cx| {
                                    view.dispatch(UiAction::CloseConnection(id.clone()), cx)
                                });
                            })
                            .capsule_look(
                                Look::new()
                                    .hover(ink_alpha(c::DESTRUCTIVE, 0.12, cx))
                                    .press(ink_alpha(c::DESTRUCTIVE, 0.18, cx)),
                            ),
                    )
                    .into_any_element()
            }
            _ => div().into_any_element(),
        }
    }

    fn render_tr(
        &mut self,
        row_ix: usize,
        _window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> Stateful<Div> {
        let actions = self.actions.clone();
        let right_actions = actions.clone();
        let table_handle = cx.entity().downgrade();
        div()
            .id(("row", row_ix))
            .debug_selector(move || format!("connection-table-row-{row_ix}"))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Right, move |ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let pos = ev.position;
                let _ = table_handle.update(cx, |table, cx| {
                    table.set_right_clicked_row(None, cx);
                    table.delegate_mut().row_menu = Some((row_ix, pos));
                    cx.notify();
                });
                let _ = right_actions.update(cx, |_, cx| cx.notify());
            })
            .on_click(move |event: &ClickEvent, window, cx| {
                let _ = actions.update(cx, |view, cx| {
                    view.handle_table_row_click(row_ix, event.click_count(), window, cx);
                });
            })
    }
}

pub fn render(view: &MainView, window: &mut Window, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let hairline = ink(c::HAIRLINE_SUBTLE, cx);
    let content_width = available_content_width(view, window);
    let narrow = content_width < metrics::CONNECTIONS_NARROW_BREAKPOINT;
    let compact_topbar = content_width < 1040.0;
    let compact_filters = narrow || content_width < 1060.0;

    let (
        tab,
        layout,
        radar_group_by,
        stream_group_by,
        paused,
        sort_key,
        sort_desc,
        active_count,
        closed_count,
        filtered_count,
        total_for_tab,
        total_traffic,
        outbound_counts,
        all_expanded,
        has_groups,
        waiting_active,
        network_options,
    ) = {
        let table = view.connections_table.read(cx);
        let d = table.delegate();
        (
            d.tab,
            d.layout,
            d.radar_group_by,
            d.stream_group_by,
            d.paused,
            d.sort_key,
            d.sort_desc,
            d.snapshot.as_ref().map_or(0, |s| s.connection_count),
            d.closed.len(),
            d.rows.len(),
            d.total_count_for_tab(),
            d.total_traffic_for_tab(),
            d.outbound_counts(),
            d.all_groups_expanded(),
            !d.card_groups.is_empty(),
            d.snapshot.is_none(),
            d.network_choices.clone(),
        )
    };

    let list_empty = filtered_count == 0 || (tab == ConnectionTab::Active && waiting_active);
    let inspector_progress = if narrow || list_empty {
        0.0
    } else {
        view.connections_inspector.progress()
    };
    let inspector_open = !narrow && !list_empty && view.connections_inspector.is_effectively_open();

    let header_action = if tab == ConnectionTab::Active {
        let close_all_disabled = view.state.connection_notice.is_some()
            || view.is_pending(&["connections_write"])
            || active_count == 0;
        let dark = is_dark(cx);
        div()
            .id("close-all-connections")
            .debug_selector(|| "close-all-connections".into())
            .fixed_box()
            .h_n(metrics::COMPACT_CONTROL)
            .px_n(space::_10)
            .centered()
            .gap_n(space::_6)
            .type_style(style::LABEL)
            .text_color(ink(c::DESTRUCTIVE, cx))
            .when(close_all_disabled, |el| el.opacity(0.45).cursor_not_allowed())
            .when(!close_all_disabled, |el| {
                el.cursor_pointer().on_click(cx.listener(|view, _, window, cx| {
                    view.confirm_close_all_connections(window, cx)
                }))
            })
            .child(tr(lang, "connections.close_all"))
            .capsule_look(
                Look::new()
                    .fill(ink_alpha(c::DESTRUCTIVE, if dark { 0.14 } else { 0.08 }, cx))
                    .border(
                        line::HAIRLINE,
                        ink_alpha(c::DESTRUCTIVE, if dark { 0.34 } else { 0.24 }, cx),
                    )
                    .hover(ink_alpha(c::DESTRUCTIVE, if dark { 0.20 } else { 0.14 }, cx))
                    .press(ink_alpha(c::DESTRUCTIVE, if dark { 0.26 } else { 0.18 }, cx)),
            )
            .into_any_element()
    } else {
        let disabled = closed_count == 0;
        div()
            .id("clear-closed-connections")
            .debug_selector(|| "clear-closed-connections".into())
            .fixed_box()
            .h_n(metrics::COMPACT_CONTROL)
            .px_n(space::_10)
            .centered()
            .gap_n(space::_6)
            .type_style(style::LABEL)
            .fg(cx)
            .when(disabled, |el| el.opacity(0.45).cursor_not_allowed())
            .when(!disabled, |el| {
                el.cursor_pointer().on_click(
                    cx.listener(|view, _, _, cx| view.clear_closed_connections(cx)),
                )
            })
            .child(CellIcon::Trash.el(I::SM, ink(c::GLYPH, cx)))
            .child(tr(lang, "connections.clear_closed"))
            .capsule_look(if disabled {
                Look::new()
                    .fill(ink(c::MUTED, cx))
                    .border(line::HAIRLINE, ink(c::HAIRLINE, cx))
            } else {
                Look::new()
                    .fill(ink(c::CARD, cx))
                    .border(line::HAIRLINE, ink(c::HAIRLINE_STRONG, cx))
                    .hover(ink(c::ACCENT, cx))
                    .press(ink(c::ACCENT_PRESSED, cx))
            })
            .into_any_element()
    };

    let search_width = if narrow {
        220.
    } else if compact_topbar {
        252.
    } else {
        268.
    };
    let title_suffix = h_flex()
        .min_w_0()
        .items_center()
        .gap_n(space::_8)
        .child(tab_switcher(tab, active_count, closed_count, lang, cx))
        .child(
            div()
                .debug_selector(|| "connections-search".into())
                .w_n(search_width)
                .min_w_n(120.)
                .h_n(control::SMALL)
                .flex_shrink(1.)
                .child(SearchField::new(&view.filters.connection_search)),
        );

    let topbar = full_bleed_topbar("connections-topbar", hairline).child(
        PageHeader::new(tr(lang, "connections.title"))
            .title_suffix(title_suffix)
            .child(layout_switcher(layout, compact_topbar, lang, cx))
            .child(pause_button(paused, compact_topbar, lang, cx))
            .child(header_action),
    );

    let summary_band = render_summary_strip(
        paused,
        total_for_tab,
        total_traffic,
        outbound_counts,
        lang,
        hairline,
        cx,
    );

    let secondary_band = render_secondary_toolbar(
        view,
        layout,
        radar_group_by,
        stream_group_by,
        sort_key,
        sort_desc,
        filtered_count,
        all_expanded,
        has_groups,
        network_options,
        inspector_open,
        narrow,
        compact_filters,
        lang,
        hairline,
        window,
        cx,
    );

    let main_list = if tab == ConnectionTab::Active && waiting_active {
        div()
            .flex_1()
            .min_h_0()
            .p_n(metrics::PAGE_INSET)
            .child(super::skeleton_rows(6))
            .into_any_element()
    } else if filtered_count == 0 && view.filters.active(Page::Connections) {
        v_flex()
            .flex_1()
            .size_full()
            .items_center()
            .justify_center()
            .child(
                Empty::new(tr(lang, "filters.empty"))
                    .icon(CellIcon::Search)
                    .description(tr(lang, "filters.empty.desc")),
            )
            .into_any_element()
    } else if filtered_count == 0 {
        v_flex()
            .flex_1()
            .size_full()
            .items_center()
            .justify_center()
            .child(
                Empty::new(tr(
                    lang,
                    if tab == ConnectionTab::Active {
                        "connections.empty.title"
                    } else {
                        "connections.closed_empty.title"
                    },
                ))
                .icon(CellIcon::Network)
                .description(tr(
                    lang,
                    if tab == ConnectionTab::Active {
                        "connections.empty.desc"
                    } else {
                        "connections.closed_empty.desc"
                    },
                )),
            )
            .into_any_element()
    } else if layout == ConnectionLayout::Table {
        let row_menu_data = {
            let table = view.connections_table.read(cx);
            let d = table.delegate();
            d.row_menu.and_then(|(row_ix, pos)| {
                let &entry_ix = d.rows.get(row_ix)?;
                let (connection, _, closed_at) = d.entry(entry_ix)?;
                Some((
                    connection.clone(),
                    d.tab == ConnectionTab::Active,
                    closed_at,
                    !ConnectionPinCandidates::from_connection(connection).is_empty(),
                    pos,
                ))
            })
        };
        let row_menu_shown = Shown::reveal(
            "connections-table-ctx-menu",
            row_menu_data.is_some(),
            cell_motion::transition::MENU,
            window,
            cx,
        );
        let row_menu_popup = row_menu_shown.and_then(|shown| {
            row_menu_data.map(|(connection, is_active, closed_at, can_pin, pos)| {
                let table_close = view.connections_table.downgrade();
                let view_close = cx.entity().downgrade();
                let close_menu: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |_, cx| {
                    let _ = table_close.update(cx, |table, cx| {
                        table.delegate_mut().row_menu = None;
                        cx.notify();
                    });
                    let _ = view_close.update(cx, |_, cx| cx.notify());
                });

                let mut menu = Menu::new("connections-table-ctx-menu").width(196.);

                let details_conn = connection.clone();
                let details_view = cx.entity().downgrade();
                let close_details = close_menu.clone();
                menu = menu.item(
                    MenuItem::new("conn-ctx-details", tr(lang, "connections.details"))
                        .icon(CellIcon::Inspect)
                        .on_click(move |_, window, cx| {
                            close_details(window, cx);
                            let _ = details_view.update(cx, |view, cx| {
                                view.open_connection_details_with_status(
                                    details_conn.clone(),
                                    is_active,
                                    closed_at,
                                    window,
                                    cx,
                                );
                            });
                        }),
                );

                let target = connection_target(&connection);
                let close_copy = close_menu.clone();
                menu = menu.item(
                    MenuItem::new("conn-ctx-copy", tr(lang, "connections.copy_target"))
                        .icon(CellIcon::Copy)
                        .on_click(move |_, window, cx| {
                            close_copy(window, cx);
                            cx.write_to_clipboard(ClipboardItem::new_string(target.clone()));
                        }),
                );

                if can_pin {
                    let pin_conn = connection.clone();
                    let pin_view = cx.entity().downgrade();
                    let close_pin = close_menu.clone();
                    menu = menu.item(
                        MenuItem::new("conn-ctx-pin", tr(lang, "connections.pin_route"))
                            .icon(CellIcon::Pin)
                            .on_click(move |_, window, cx| {
                                close_pin(window, cx);
                                let _ = pin_view.update(cx, |view, cx| {
                                    view.open_pin_route_dialog(pin_conn.clone(), window, cx);
                                });
                            }),
                    );
                }

                if is_active {
                    let close_id = connection.id.clone();
                    let close_view = cx.entity().downgrade();
                    let close_action = close_menu.clone();
                    menu = menu.item(
                        MenuItem::new("conn-ctx-close", tr(lang, "connections.close_menu"))
                            .icon(CellIcon::Close)
                            .destructive(true)
                            .on_click(move |_, window, cx| {
                                close_action(window, cx);
                                let _ = close_view.update(cx, |view, cx| {
                                    view.dispatch(UiAction::CloseConnection(close_id.clone()), cx);
                                });
                            }),
                    );
                }

                popup(
                    Placement::new(Side::Below, Align::Start),
                    Some(pos),
                    shown,
                    menu,
                    move |_: &MouseDownEvent, window, cx| close_menu(window, cx),
                    window,
                    cx,
                )
            })
        });

        div()
            .debug_selector(|| "connections-table-view".into())
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .bg_canvas(cx)
            .child(
                DataTable::new(&view.connections_table)
                    .small()
                    .bordered(false)
                    .stripe(true),
            )
            .children(row_menu_popup)
            .into_any_element()
    } else {
        render_cards(view, cx)
    };

    let inspector = inspector::render_inspector(view, inspector_progress, cx);

    v_flex()
        .debug_selector(|| "connections-page".into())
        .flex_1()
        .min_h_0()
        .w_full()
        .bg_canvas(cx)
        .child(topbar)
        .child(summary_band)
        .child(secondary_band)
        .child(
            h_flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .min_h_0()
                        .child(main_list),
                )
                .when_some(inspector, |row, panel| row.child(panel)),
        )
        .into_any_element()
}

const SUMMARY_STRIP_HEIGHT: f32 = 68.;
const SUMMARY_LABEL_ROW_HEIGHT: f32 = 22.;
const SUMMARY_VALUE_ROW_MIN_HEIGHT: f32 = 22.;
/// Optical left inset for the segmented filter bar: compensates for the outer pill frame's
/// 1px border + 2px padding so the first pill edge aligns with the 20px PAGE_INSET spine.
const FILTER_BAR_LEFT_INSET: f32 = metrics::PAGE_INSET - 3.;

fn render_summary_strip(
    paused: bool,
    total_for_tab: usize,
    total_traffic: (u64, u64),
    outbound_counts: (usize, usize, usize),
    lang: Lang,
    hairline: Hsla,
    cx: &App,
) -> Div {
    let (up_total, down_total) = total_traffic;
    let (proxy_count, direct_count, tailscale_count) = outbound_counts;
    let total_tip = i18n::fmt_connections_summary(
        lang,
        total_for_tab,
        &format::bytes(up_total),
        &format::bytes(down_total),
    );

    h_flex()
        .debug_selector(|| "connections-summary-strip".into())
        .w_full()
        .h_n(SUMMARY_STRIP_HEIGHT)
        .items_stretch()
        .shrink0()
        .bg_card(cx)
        .border_b_1()
        .border_color(hairline)
        .child(
            v_flex()
                .id("connections-summary-total")
                .debug_selector(|| "connections-summary-total".into())
                .flex_1()
                .min_w_0()
                .h_full()
                .justify_center()
                .gap_n(space::_4)
                .pxy(metrics::PAGE_INSET, 9.)
                .border_r_1()
                .border_color(hairline)
                .tooltip(tip(total_tip))
                .child(
                    h_flex()
                        .debug_selector(|| "connections-summary-total-label".into())
                        .h_n(SUMMARY_LABEL_ROW_HEIGHT)
                        .shrink0()
                        .items_center()
                        .gap_n(space::_6)
                        .child(
                            div()
                                .type_style(style::CAPTION)
                                .muted_fg(cx)
                                .child(tr(lang, "connections.summary.total")),
                        )
                        .when(paused, |row| {
                            row.child(
                                Badge::new(tr(lang, "connections.paused"))
                                    .variant(BadgeVariant::Warning)
                                    .icon(CellIcon::Pause),
                            )
                        }),
                )
                .child(
                    h_flex()
                        .debug_selector(|| "connections-summary-total-value".into())
                        .min_w_0()
                        .min_h_n(SUMMARY_VALUE_ROW_MIN_HEIGHT)
                        .items_baseline()
                        .gap_n(space::_10)
                        .child(
                            div()
                                .shrink0()
                                .type_style(style::PROSE.tabular().in_line(22.))
                                .mono()
                                .fg(cx)
                                .child(format::bytes(up_total.saturating_add(down_total))),
                        )
                        .child(
                            h_flex()
                                .min_w_0()
                                .gap_n(space::_6)
                                .type_style(style::CAPTION.tabular())
                                .mono()
                                .child(
                                    div()
                                        .shrink0()
                                        .tone_fg(c::INFO, cx)
                                        .child(format!("↑ {}", format::bytes(up_total))),
                                )
                                .child(div().whisper_fg(cx).child("·"))
                                .child(
                                    fade_text(
                                        format!("↓ {}", format::bytes(down_total)),
                                        style::CAPTION.tabular(),
                                        true,
                                        ink(c::PRIMARY, cx),
                                        cx,
                                    ),
                                ),
                        ),
                ),
        )
        .child(
            v_flex()
                .debug_selector(|| "connections-summary-outbound".into())
                .flex_1()
                .min_w_0()
                .h_full()
                .justify_center()
                .gap_n(space::_4)
                .pxy(metrics::PAGE_INSET, 9.)
                .child(
                    h_flex()
                        .debug_selector(|| "connections-summary-outbound-label".into())
                        .h_n(SUMMARY_LABEL_ROW_HEIGHT)
                        .shrink0()
                        .items_center()
                        .child(
                            div()
                                .type_style(style::CAPTION)
                                .muted_fg(cx)
                                .child(tr(lang, "connections.summary.outbound")),
                        ),
                )
                .child(
                    h_flex()
                        .debug_selector(|| "connections-summary-outbound-value".into())
                        .min_h_n(SUMMARY_VALUE_ROW_MIN_HEIGHT)
                        .items_center()
                        .flex_wrap()
                        .gap_x_n(space::_14)
                        .gap_y_n(space::_4)
                        .child(outbound_split_chip(
                            "connections-summary-outbound-proxy",
                            c::PRIMARY,
                            tr(lang, "connections.outbound.proxy"),
                            proxy_count,
                            cx,
                        ))
                        .child(outbound_split_chip(
                            "connections-summary-outbound-direct",
                            c::SUCCESS,
                            tr(lang, "connections.outbound.direct"),
                            direct_count,
                            cx,
                        ))
                        .child(outbound_split_chip(
                            "connections-summary-outbound-tailscale",
                            c::WARNING,
                            tr(lang, "connections.outbound.tailscale"),
                            tailscale_count,
                            cx,
                        )),
                ),
        )
}

fn outbound_split_chip(
    debug_id: &'static str,
    tone: cell_ui::Tone,
    label: &str,
    count: usize,
    cx: &App,
) -> Div {
    h_flex()
        .debug_selector(move || debug_id.into())
        .shrink0()
        .items_center()
        .gap_n(space::_6)
        .child(div().sq(6.).round_full().bg_tone(tone, cx))
        .child(
            div()
                .type_style(style::CAPTION)
                .muted_fg(cx)
                .child(label.to_owned()),
        )
        .child(
            div()
                .type_style(style::PROSE.tabular().in_line(22.))
                .mono()
                .fg(cx)
                .child(count.to_string()),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_secondary_toolbar(
    view: &MainView,
    layout: ConnectionLayout,
    radar_group_by: RadarGroupBy,
    stream_group_by: ConnectionGroupBy,
    sort_key: ConnectionSortKey,
    sort_desc: bool,
    filtered_count: usize,
    all_expanded: bool,
    has_groups: bool,
    network_options: Vec<(String, String)>,
    inspector_open: bool,
    narrow: bool,
    compact_filters: bool,
    lang: Lang,
    hairline: Hsla,
    window: &mut Window,
    cx: &mut Context<MainView>,
) -> Div {
    let filter = &view.filters.connections;
    let network_selected = filter.network.clone();
    let outbound = filter.outbound;
    let show_expand = match layout {
        ConnectionLayout::Radar => has_groups,
        ConnectionLayout::Stream => stream_group_by != ConnectionGroupBy::None && has_groups,
        ConnectionLayout::Table => false,
    };

    h_flex()
        .debug_selector(|| "connections-filters".into())
        .w_full()
        .min_h_n(48.)
        .shrink0()
        .pl_n(FILTER_BAR_LEFT_INSET)
        .pr_n(metrics::PAGE_INSET)
        .py_n(space::_6)
        .gap_x_n(space::_8)
        .gap_y_n(space::_6)
        .flex_wrap()
        .items_center()
        .justify_between()
        .bg_card(cx)
        .border_b_1()
        .border_color(hairline)
        .child(
            h_flex()
                .min_w_0()
                .gap_n(space::_6)
                .items_center()
                .child(outbound_filter_pills(outbound, lang, cx))
                .child(network_filter_dropdown(
                    network_selected,
                    network_options,
                    lang,
                    window,
                    cx,
                )),
        )
        .child(
            h_flex()
                .shrink0()
                .gap_n(space::_6)
                .items_center()
                .when(layout == ConnectionLayout::Radar, |el| {
                    el.child(radar_group_switcher(radar_group_by, lang, cx))
                })
                .when(layout == ConnectionLayout::Stream, |el| {
                    el.child(stream_group_switcher(stream_group_by, lang, cx))
                })
                .when(show_expand, |el| {
                    el.child(expand_all_button(all_expanded, lang, cx))
                })
                .child(sort_controls(sort_key, sort_desc, lang, window, cx))
                .child(inspector_toggle_button(
                    inspector_open,
                    compact_filters,
                    narrow,
                    filtered_count == 0,
                    lang,
                    cx,
                )),
        )
}

#[derive(IntoElement)]
struct MenuPillTrigger {
    id: ElementId,
    label: SharedString,
    leading_icon: Option<CellIcon>,
    active: bool,
    is_open: bool,
    on_click: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>,
    tooltip_text: Option<SharedString>,
}

impl RenderOnce for MenuPillTrigger {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let wrap_id = ElementId::NamedChild(Arc::new(self.id.clone()), "tip".into());
        let trigger = cell_menu_pill_trigger(
            self.id,
            self.label,
            self.leading_icon,
            self.active,
            self.is_open,
            self.on_click,
            cx,
        );
        if let Some(tip_text) = self.tooltip_text {
            div()
                .id(wrap_id)
                .flex_none()
                .tooltip(tip(tip_text))
                .child(trigger)
                .into_any_element()
        } else {
            trigger
        }
    }
}

fn network_filter_dropdown(
    selected: Option<String>,
    mut options: Vec<(String, String)>,
    lang: Lang,
    window: &mut Window,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    if let Some(current) = selected.as_ref()
        && !options.iter().any(|(value, _)| value == current)
    {
        options.push((current.clone(), current.clone()));
    }
    let current_label = selected
        .as_ref()
        .and_then(|v| options.iter().find(|(key, _)| key == v))
        .map_or_else(|| tr(lang, "filters.all"), |(_, label)| label.as_str());
    let trigger_label: SharedString =
        format!("{}: {current_label}", tr(lang, "connections.network")).into();
    let active = selected.is_some();
    let view_handle = cx.entity().downgrade();

    div()
        .debug_selector(|| "connections-network".into())
        .flex_none()
        .child(cell_dropdown(
            "connections-network-menu",
            Placement::new(Side::Below, Align::Start).gap(space::_6),
            window,
            cx,
            {
                let label = trigger_label.clone();
                let tip_text = trigger_label;
                move |is_open, toggle| {
                    MenuPillTrigger {
                        id: "connections-network-trigger".into(),
                        label,
                        leading_icon: Some(CellIcon::Filter),
                        active,
                        is_open,
                        on_click: toggle,
                        tooltip_text: Some(tip_text),
                    }
                    .into_any_element()
                }
            },
            move |dismiss| {
                let mut menu = Menu::new("connections-network-popup").width(180.);
                let all_on = selected.is_none();
                let dismiss_all = dismiss.clone();
                let view_all = view_handle.clone();
                menu = menu.item(
                    MenuItem::new("connections-network-all", tr(lang, "filters.all"))
                        .active(all_on)
                        .trailing(all_on.then_some(CellIcon::Check))
                        .on_click(move |_, window, cx| {
                            dismiss_all(window, cx);
                            let _ = view_all.update(cx, |view, cx| {
                                view.filters.connections.network = None;
                                view.sync_connections(cx);
                                cx.notify();
                            });
                        }),
                );
                for (ix, (value, label)) in options.into_iter().enumerate() {
                    let on = selected.as_deref() == Some(value.as_str());
                    let dismiss_item = dismiss.clone();
                    let view_item = view_handle.clone();
                    menu = menu.item(
                        MenuItem::new(("connections-network-opt", ix), label)
                            .active(on)
                            .trailing(on.then_some(CellIcon::Check))
                            .on_click(move |_, window, cx| {
                                dismiss_item(window, cx);
                                let _ = view_item.update(cx, |view, cx| {
                                    view.filters.connections.network = Some(value.clone());
                                    view.sync_connections(cx);
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            },
        ))
}

fn compact_toolbar_button_look(active: bool, disabled: bool, cx: &App) -> Look {
    if disabled {
        Look::new()
            .fill(ink(c::MUTED, cx))
            .border(line::HAIRLINE, ink(c::HAIRLINE, cx))
    } else if active {
        Look::new()
            .fill(ink(c::SIDEBAR_SELECTED, cx))
            .border(line::HAIRLINE, ink(c::HAIRLINE_STRONG, cx))
            .shadows(skin::selected(cx))
    } else {
        Look::new()
            .fill(ink(c::CARD, cx))
            .border(line::HAIRLINE, ink(c::HAIRLINE_STRONG, cx))
            .hover(ink(c::ACCENT, cx))
            .press(ink(c::ACCENT_PRESSED, cx))
    }
}

fn outbound_filter_pills(
    current: ConnectionOutboundFilter,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    const OUTBOUND_FILTER_WIDTH: f32 = 300.;
    let items = vec![
        SegmentItem::new("all", tr(lang, "connections.outbound.all")),
        SegmentItem::new("proxy", tr(lang, "connections.outbound.proxy")),
        SegmentItem::new("direct", tr(lang, "connections.outbound.direct")),
        SegmentItem::new("tailscale", tr(lang, "connections.outbound.tailscale")),
    ];
    let selected = match current {
        ConnectionOutboundFilter::All => "all",
        ConnectionOutboundFilter::Proxy => "proxy",
        ConnectionOutboundFilter::Direct => "direct",
        ConnectionOutboundFilter::Tailscale => "tailscale",
    };
    let view_handle = cx.entity().downgrade();
    div()
        .id("connections-outbound-filter")
        .debug_selector(|| "connections-outbound-filter".into())
        .relative()
        .w_n(OUTBOUND_FILTER_WIDTH)
        .flex_none()
        .child(
            Segmented::new("connections-outbound-segmented", items, selected)
                .glass(true)
                .full_width()
                .on_change(move |value, _, cx| {
                    let next = match value.as_ref() {
                        "proxy" => ConnectionOutboundFilter::Proxy,
                        "direct" => ConnectionOutboundFilter::Direct,
                        "tailscale" => ConnectionOutboundFilter::Tailscale,
                        _ => ConnectionOutboundFilter::All,
                    };
                    let _ = view_handle.update(cx, |view, cx| {
                        view.set_connections_outbound_filter(next, cx);
                    });
                }),
        )
        .child(
            h_flex()
                .absolute()
                .inset_0()
                .px_n(space::_4)
                .gap_n(space::_2)
                .children(
                    [
                        "connections-outbound-all",
                        "connections-outbound-proxy",
                        "connections-outbound-direct",
                        "connections-outbound-tailscale",
                    ]
                    .into_iter()
                    .map(|id| {
                        div()
                            .flex_1()
                            .h_full()
                            .debug_selector(move || id.into())
                    }),
                ),
        )
}

fn tab_switcher(
    current: ConnectionTab,
    active_count: usize,
    closed_count: usize,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    let active_item = SegmentItem::new("active", tr(lang, "connections.tab.active"))
        .lamp(if active_count > 0 {
            LampState::Running
        } else {
            LampState::Done
        })
        .plain_count(active_count as u64);

    let closed_item = SegmentItem::new("closed", tr(lang, "connections.tab.closed"))
        .lamp(LampState::Done)
        .plain_count(closed_count as u64);

    let selected = match current {
        ConnectionTab::Active => "active",
        ConnectionTab::Closed => "closed",
    };
    let view_handle = cx.entity().downgrade();
    Segmented::new("connections-tab-group", vec![active_item, closed_item], selected)
        .glass(true)
        .tone(ink(c::CARD, cx))
        .on_change(move |value, _, cx| {
            let tab = if value.as_ref() == "closed" {
                ConnectionTab::Closed
            } else {
                ConnectionTab::Active
            };
            let _ = view_handle.update(cx, |view, cx| {
                view.set_connections_tab(tab, cx);
            });
        })
}

fn pause_button(
    paused: bool,
    compact: bool,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    let label = tr(
        lang,
        if paused {
            "connections.resume"
        } else {
            "connections.pause"
        },
    );
    let icon = if paused {
        CellIcon::Play
    } else {
        CellIcon::Pause
    };
    let dark = is_dark(cx);
    let look = if paused {
        Look::new()
            .fill(ink_alpha(c::WARNING, if dark { 0.16 } else { 0.10 }, cx))
            .border(
                line::HAIRLINE,
                ink_alpha(c::WARNING, if dark { 0.36 } else { 0.26 }, cx),
            )
            .hover(ink_alpha(c::WARNING, if dark { 0.22 } else { 0.14 }, cx))
            .press(ink_alpha(c::WARNING, if dark { 0.28 } else { 0.18 }, cx))
    } else {
        compact_toolbar_button_look(false, false, cx)
    };
    let fg = if paused {
        ink(c::WARNING, cx)
    } else {
        ink(c::FOREGROUND, cx)
    };
    div()
        .id("connections-pause-toggle")
        .debug_selector(|| "connections-pause-toggle".into())
        .fixed_box()
        .h_n(metrics::COMPACT_CONTROL)
        .when(compact, |el| el.w_n(metrics::COMPACT_CONTROL))
        .when(!compact, |el| el.px_n(space::_10))
        .centered()
        .gap_n(space::_6)
        .cursor_pointer()
        .tooltip(tip(label))
        .type_style(style::LABEL)
        .text_color(fg)
        .child(icon.el(I::SM, if paused { fg } else { ink(c::GLYPH, cx) }))
        .when(!compact, |el| el.child(label))
        .on_click(cx.listener(|view, _, _, cx| {
            view.toggle_connections_pause(cx);
        }))
        .capsule_look(look)
}

fn layout_switcher(
    current: ConnectionLayout,
    compact: bool,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    let items = vec![
        SegmentItem::new("radar", tr(lang, "connections.view.radar")).icon(CellIcon::Layers),
        SegmentItem::new("stream", tr(lang, "connections.view.stream")).icon(CellIcon::LayoutList),
        SegmentItem::new("table", tr(lang, "connections.view.table")).icon(CellIcon::Table),
    ];
    let selected = match current {
        ConnectionLayout::Radar => "radar",
        ConnectionLayout::Stream => "stream",
        ConnectionLayout::Table => "table",
    };
    let view_handle = cx.entity().downgrade();
    let bar_w = if compact { 120. } else { 276. };
    div()
        .relative()
        .fixed_box()
        .w_n(bar_w)
        .child(
            Segmented::new("connections-layout-group", items, selected)
                .full_width()
                .icon_only(compact)
                .tone(ink(c::CARD, cx))
                .on_change(move |value, _, cx| {
                    let layout = match value.as_ref() {
                        "stream" => ConnectionLayout::Stream,
                        "table" => ConnectionLayout::Table,
                        _ => ConnectionLayout::Radar,
                    };
                    let _ = view_handle.update(cx, |view, cx| {
                        view.set_connections_layout(layout, cx);
                    });
                }),
        )
        .child(
            h_flex()
                .absolute()
                .inset_0()
                .gap_n(space::_6)
                .children(
                    [
                        "connections-view-radar",
                        "connections-view-stream",
                        "connections-view-table",
                    ]
                    .into_iter()
                    .map(|id| {
                        div()
                            .flex_1()
                            .h_full()
                            .debug_selector(move || id.into())
                    }),
                ),
        )
}

fn radar_group_switcher(
    current: RadarGroupBy,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    const RADAR_GROUP_WIDTH: f32 = 276.;
    let items = vec![
        SegmentItem::new("host", tr(lang, "connections.group.host")),
        SegmentItem::new("chain", tr(lang, "connections.group.chain")),
        SegmentItem::new("process", tr(lang, "connections.group.process")),
    ];
    let selected = match current {
        RadarGroupBy::Host => "host",
        RadarGroupBy::Chain => "chain",
        RadarGroupBy::Process => "process",
    };
    let view_handle = cx.entity().downgrade();
    div()
        .id("connections-radar-group-switcher")
        .debug_selector(|| "connections-radar-group-switcher".into())
        .relative()
        .w_n(RADAR_GROUP_WIDTH)
        .flex_none()
        .child(
            Segmented::new("connections-radar-group-segmented", items, selected)
                .glass(true)
                .full_width()
                .on_change(move |value, _, cx| {
                    let mode = match value.as_ref() {
                        "chain" => RadarGroupBy::Chain,
                        "process" => RadarGroupBy::Process,
                        _ => RadarGroupBy::Host,
                    };
                    let _ = view_handle.update(cx, |view, cx| {
                        view.set_connections_radar_group_by(mode, cx);
                    });
                }),
        )
        .child(
            h_flex()
                .absolute()
                .inset_0()
                .px_n(space::_4)
                .gap_n(space::_2)
                .children(
                    [
                        "connections-radar-host",
                        "connections-radar-chain",
                        "connections-radar-process",
                    ]
                    .into_iter()
                    .map(|id| {
                        div()
                            .flex_1()
                            .h_full()
                            .debug_selector(move || id.into())
                    }),
                ),
        )
}

fn stream_group_switcher(
    current: ConnectionGroupBy,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    const STREAM_GROUP_WIDTH: f32 = 258.;
    let items = vec![
        SegmentItem::new("none", tr(lang, "connections.group.none")),
        SegmentItem::new("host", tr(lang, "connections.group.host")),
        SegmentItem::new("chain", tr(lang, "connections.group.chain")),
    ];
    let selected = match current {
        ConnectionGroupBy::Host => "host",
        ConnectionGroupBy::Chain => "chain",
        ConnectionGroupBy::None | ConnectionGroupBy::Process => "none",
    };
    let view_handle = cx.entity().downgrade();
    div()
        .id("connections-group-switcher")
        .debug_selector(|| "connections-group-switcher".into())
        .relative()
        .w_n(STREAM_GROUP_WIDTH)
        .flex_none()
        .child(
            Segmented::new("connections-stream-group-segmented", items, selected)
                .glass(true)
                .full_width()
                .on_change(move |value, _, cx| {
                    let mode = match value.as_ref() {
                        "host" => ConnectionGroupBy::Host,
                        "chain" => ConnectionGroupBy::Chain,
                        _ => ConnectionGroupBy::None,
                    };
                    let _ = view_handle.update(cx, |view, cx| {
                        view.set_connections_group_by(mode, cx);
                    });
                }),
        )
        .child(
            h_flex()
                .absolute()
                .inset_0()
                .px_n(space::_4)
                .gap_n(space::_2)
                .children(
                    [
                        "connections-group-none",
                        "connections-group-host",
                        "connections-group-chain",
                    ]
                    .into_iter()
                    .map(|id| {
                        div()
                            .flex_1()
                            .h_full()
                            .debug_selector(move || id.into())
                    }),
                ),
        )
}

fn inspector_toggle_button(
    open: bool,
    icon_only: bool,
    narrow: bool,
    empty: bool,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    let icon = if open {
        CellIcon::SidebarRightClose
    } else {
        CellIcon::SidebarRightOpen
    };
    let tip_text = if narrow {
        tr(lang, "connections.details")
    } else if open {
        tr(lang, "connections.inspector.hide")
    } else {
        tr(lang, "connections.inspector.show")
    };
    let disabled = empty;
    div()
        .id("connections-inspector-toggle")
        .debug_selector(|| "connections-inspector-toggle".into())
        .fixed_box()
        .h_n(control::SMALL)
        .when(icon_only, |el| el.w_n(control::SMALL))
        .when(!icon_only, |el| el.px_n(space::_10))
        .centered()
        .gap_n(space::_6)
        .tooltip(tip(tip_text))
        .type_style(style::LABEL)
        .text_color(if open {
            ink(c::FOREGROUND, cx)
        } else {
            ink(c::MUTED_FOREGROUND, cx)
        })
        .when(disabled, |el| el.opacity(0.45).cursor_not_allowed())
        .when(!disabled, |el| {
            el.cursor_pointer().on_click(cx.listener(|view, _, window, cx| {
                view.toggle_connections_inspector(window, cx);
            }))
        })
        .child(icon.el(I::SM, if open { ink(c::FOREGROUND, cx) } else { ink(c::GLYPH, cx) }))
        .when(!icon_only, |el| el.child(tr(lang, "connections.inspector.toggle")))
        .squircle_look(radius::CONTROL, compact_toolbar_button_look(open, disabled, cx))
}

fn expand_all_button(
    all_expanded: bool,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    let tip_text = tr(
        lang,
        if all_expanded {
            "connections.collapse_all"
        } else {
            "connections.expand_all"
        },
    );
    let icon = if all_expanded {
        CellIcon::ChevronsDownUp
    } else {
        CellIcon::ChevronsUpDown
    };
    div()
        .id("connections-expand-all")
        .debug_selector(|| "connections-expand-all".into())
        .sq(control::SMALL)
        .centered()
        .cursor_pointer()
        .tooltip(tip(tip_text))
        .child(icon.el(I::SM, ink(c::GLYPH, cx)))
        .on_click(cx.listener(move |view, _, _, cx| {
            view.set_all_connection_groups_expanded(!all_expanded, cx);
        }))
        .squircle_look(radius::CONTROL, compact_toolbar_button_look(false, false, cx))
}

fn sort_controls(
    current: ConnectionSortKey,
    descending: bool,
    lang: Lang,
    window: &mut Window,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    let view_handle = cx.entity().downgrade();
    let label: SharedString = tr(lang, current.label_key()).into();
    let tip_text: SharedString = tr(lang, "connections.sort.label").into();
    let active = current != ConnectionSortKey::Default;

    let sort_dropdown = div()
        .debug_selector(|| "connections-sort".into())
        .flex_none()
        .child(cell_dropdown(
            "connections-sort-dd",
            Placement::new(Side::Below, Align::End).gap(space::_6),
            window,
            cx,
            move |is_open, toggle| {
                MenuPillTrigger {
                    id: "connections-sort-trigger".into(),
                    label,
                    leading_icon: Some(CellIcon::ArrowUpDown),
                    active,
                    is_open,
                    on_click: toggle,
                    tooltip_text: Some(tip_text),
                }
                .into_any_element()
            },
            move |dismiss| {
                let mut menu = Menu::new("connections-sort-menu").width(180.);
                for (ix, option) in ConnectionSortKey::ALL.into_iter().enumerate() {
                    let on = current == option;
                    let dismiss_item = dismiss.clone();
                    let handle = view_handle.clone();
                    menu = menu.item(
                        MenuItem::new(("connections-sort-item", ix), tr(lang, option.label_key()))
                            .active(on)
                            .trailing(on.then_some(CellIcon::Check))
                            .on_click(move |_, window, cx| {
                                dismiss_item(window, cx);
                                let _ = handle.update(cx, |view, cx| {
                                    view.set_connections_sort(option, cx);
                                });
                            }),
                    );
                }
                menu
            },
        ));

    h_flex()
        .gap_n(space::_4)
        .items_center()
        .child(sort_dropdown)
        .when(active, |el| {
            let dir_icon = if descending {
                CellIcon::ArrowDown
            } else {
                CellIcon::ArrowUp
            };
            el.child(
                div()
                    .id("connections-sort-dir")
                    .debug_selector(|| "connections-sort-dir".into())
                    .sq(control::SMALL)
                    .centered()
                    .cursor_pointer()
                    .child(dir_icon.el(I::SM, ink(c::GLYPH, cx)))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.toggle_connections_sort_direction(cx);
                    }))
                    .squircle_look(radius::CONTROL, compact_toolbar_button_look(false, false, cx)),
            )
        })
}

pub(crate) fn sync_table_selected_row(
    table: &mut TableState<ConnectionsDelegate>,
    cx: &mut Context<TableState<ConnectionsDelegate>>,
) {
    let desired = table.delegate().selected_table_row();
    if table.selected_row() == desired {
        return;
    }
    match desired {
        Some(row_ix) => table.set_selected_row(row_ix, cx),
        None => table.clear_selection(cx),
    }
}

impl MainView {
    pub fn set_connections_tab(&mut self, tab: ConnectionTab, cx: &mut Context<Self>) {
        let changed = self.connections_table.update(cx, |table, cx| {
            let changed = table.delegate_mut().set_tab(tab);
            if changed {
                table.delegate_mut().last_clicked_connection = None;
                table.delegate_mut().last_click_switched_to = None;
                sync_table_selected_row(table, cx);
                table.scroll_to_row(0, cx);
                cx.notify();
            }
            changed
        });
        if changed {
            self.connections_scroll
                .scroll_to_item(0, ScrollStrategy::Top);
            cx.notify();
        }
    }

    pub fn set_connections_layout(&mut self, layout: ConnectionLayout, cx: &mut Context<Self>) {
        let changed = self.connections_table.update(cx, |table, cx| {
            let changed = table.delegate_mut().set_layout(layout);
            if changed {
                table.delegate_mut().last_clicked_connection = None;
                table.delegate_mut().last_click_switched_to = None;
                sync_table_selected_row(table, cx);
                cx.notify();
            }
            changed
        });
        if changed {
            self.connections_scroll
                .scroll_to_item(0, ScrollStrategy::Top);
            cx.notify();
        }
    }

    pub fn set_connections_radar_group_by(
        &mut self,
        group_by: RadarGroupBy,
        cx: &mut Context<Self>,
    ) {
        let changed = self.connections_table.update(cx, |table, cx| {
            let changed = table.delegate_mut().set_radar_group_by(group_by);
            if changed {
                table.delegate_mut().last_clicked_connection = None;
                table.delegate_mut().last_click_switched_to = None;
                cx.notify();
            }
            changed
        });
        if changed {
            self.connections_scroll
                .scroll_to_item(0, ScrollStrategy::Top);
            cx.notify();
        }
    }

    pub fn set_connections_group_by(
        &mut self,
        group_by: ConnectionGroupBy,
        cx: &mut Context<Self>,
    ) {
        let changed = self.connections_table.update(cx, |table, cx| {
            let changed = table.delegate_mut().set_group_by(group_by);
            if changed {
                table.delegate_mut().last_clicked_connection = None;
                table.delegate_mut().last_click_switched_to = None;
                cx.notify();
            }
            changed
        });
        if changed {
            self.connections_scroll
                .scroll_to_item(0, ScrollStrategy::Top);
            cx.notify();
        }
    }

    pub fn set_connections_outbound_filter(
        &mut self,
        outbound: ConnectionOutboundFilter,
        cx: &mut Context<Self>,
    ) {
        if self.filters.connections.outbound == outbound {
            return;
        }
        self.filters.connections.outbound = outbound;
        self.sync_connections(cx);
        cx.notify();
    }

    #[cfg(test)]
    pub fn select_connection(&mut self, id: &str, cx: &mut Context<Self>) {
        let changed = self.connections_table.update(cx, |table, cx| {
            let changed = table.delegate_mut().select_connection(id);
            table.delegate_mut().last_clicked_connection = None;
            table.delegate_mut().last_click_switched_to = None;
            sync_table_selected_row(table, cx);
            if changed {
                cx.notify();
            }
            changed
        });
        if changed {
            cx.notify();
        }
    }

    pub(crate) fn handle_connection_row_click(
        &mut self,
        id: &str,
        click_count: usize,
        detail: (Connection, bool, Option<i64>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let narrow = available_content_width(self, window) < metrics::CONNECTIONS_NARROW_BREAKPOINT;
        let (was_selected, is_same_connection_double_click, switched_on_first_click) =
            self.connections_table.update(cx, |table, cx| {
                let delegate = table.delegate_mut();
                let was_selected = matches!(
                    delegate.selected.as_ref(),
                    Some(ConnectionSelection::Connection(current)) if current == id
                );
                let is_same_connection_double_click =
                    click_count == 2 && delegate.last_clicked_connection.as_deref() == Some(id);
                let changed = delegate.select_connection(id);
                let switched_on_first_click = if is_same_connection_double_click {
                    delegate.last_clicked_connection = None;
                    delegate.last_click_switched_to.take().as_deref() == Some(id)
                } else {
                    delegate.last_clicked_connection = Some(id.to_owned());
                    delegate.last_click_switched_to = changed.then(|| id.to_owned());
                    false
                };
                sync_table_selected_row(table, cx);
                if changed {
                    cx.notify();
                }
                (
                    was_selected,
                    is_same_connection_double_click,
                    switched_on_first_click,
                )
            });
        if narrow {
            if !is_same_connection_double_click || !window.has_active_sheet(cx) {
                self.open_connection_details_with_status(detail.0, detail.1, detail.2, window, cx);
            }
            cx.notify();
            return;
        }
        if is_same_connection_double_click {
            let open = self.connections_inspector.is_effectively_open();
            let reduce_motion = cx.reduce_motion();
            if !open || (was_selected && !switched_on_first_click) {
                self.connections_inspector.toggle(false, reduce_motion);
            }
        }
        cx.notify();
    }

    fn handle_table_row_click(
        &mut self,
        row_ix: usize,
        click_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let detail = self.connections_table.update(cx, |table, _| {
            let delegate = table.delegate();
            let &entry_ix = delegate.rows.get(row_ix)?;
            let (conn, _, closed_at) = delegate.entry(entry_ix)?;
            if click_count == 2 {
                delegate.suppress_double_click_sheet.set(true);
            }
            Some((
                conn.id.clone(),
                conn.clone(),
                delegate.tab == ConnectionTab::Active,
                closed_at,
            ))
        });
        let Some((id, conn, is_active, closed_at)) = detail else {
            return;
        };
        self.handle_connection_row_click(
            &id,
            click_count,
            (conn, is_active, closed_at),
            window,
            cx,
        );
    }

    pub fn select_and_toggle_connection_group(&mut self, key: &str, cx: &mut Context<Self>) {
        self.connections_table.update(cx, |table, cx| {
            table.delegate_mut().select_group(key);
            table.delegate_mut().toggle_group(key);
            cx.notify();
        });
        cx.notify();
    }

    pub fn toggle_connections_inspector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.connections_table.read(cx).delegate().rows.is_empty() {
            return;
        }
        let narrow = available_content_width(self, window) < metrics::CONNECTIONS_NARROW_BREAKPOINT;
        if narrow {
            let selected = self
                .connections_table
                .read(cx)
                .delegate()
                .selected_connection_for_sheet();
            if let Some((conn, is_active, closed_at)) = selected {
                self.open_connection_details_with_status(conn, is_active, closed_at, window, cx);
            }
            return;
        }
        let reduce_motion = cx.reduce_motion();
        self.connections_inspector.toggle(narrow, reduce_motion);
        cx.notify();
    }

    pub fn toggle_connections_pause(&mut self, cx: &mut Context<Self>) {
        self.connections_table.update(cx, |table, cx| {
            table.delegate_mut().toggle_pause();
            sync_table_selected_row(table, cx);
            cx.notify();
        });
        cx.notify();
    }

    pub fn clear_closed_connections(&mut self, cx: &mut Context<Self>) {
        self.state.closed_connections.clear();
        self.connections_table.update(cx, |table, cx| {
            table.delegate_mut().clear_closed();
            sync_table_selected_row(table, cx);
            cx.notify();
        });
        cx.notify();
    }

    pub fn set_all_connection_groups_expanded(&mut self, expand: bool, cx: &mut Context<Self>) {
        self.connections_table.update(cx, |table, cx| {
            table.delegate_mut().set_all_groups_expanded(expand);
            cx.notify();
        });
        cx.notify();
    }

    pub fn set_connections_sort(&mut self, key: ConnectionSortKey, cx: &mut Context<Self>) {
        self.connections_table.update(cx, |table, cx| {
            table.delegate_mut().set_sort_key(key);
            table.refresh(cx);
            sync_table_selected_row(table, cx);
            cx.notify();
        });
        cx.notify();
    }

    pub fn toggle_connections_sort_direction(&mut self, cx: &mut Context<Self>) {
        self.connections_table.update(cx, |table, cx| {
            table.delegate_mut().toggle_sort_direction();
            table.refresh(cx);
            sync_table_selected_row(table, cx);
            cx.notify();
        });
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn open_connection_details(
        &mut self,
        connection: Connection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_connection_details_with_status(connection, true, None, window, cx);
    }

    pub(crate) fn open_connection_details_with_status(
        &mut self,
        connection: Connection,
        is_active: bool,
        closed_at: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang();
        let target_copy = connection_target(&connection);
        let rule_copy = connection_rule(&connection);
        let close_id = connection.id.clone();
        let pin_connection = connection.clone();
        let can_pin = !ConnectionPinCandidates::from_connection(&connection).is_empty();
        let view_entity = cx.entity();
        let duration = match closed_at {
            Some(end) => format::elapsed_between(&connection.start, end),
            None => format::elapsed_since(&connection.start),
        };
        let route_nodes: Vec<String> = if connection.chains.is_empty() {
            vec![tr(lang, "connections.direct").into()]
        } else {
            connection.chains.iter().rev().cloned().collect()
        };
        let outbound = outbound_kind(&connection, Some(self.state.proxies.as_ref()));

        // Capture the selected row: live snapshots must not change the detail being inspected.
        let rows = vec![
            ("Host", connection.host),
            (tr(lang, "connections.col.target"), connection.destination),
            (tr(lang, "connections.source"), connection.source),
            (
                tr(lang, "connections.network"),
                connection.network.to_ascii_uppercase(),
            ),
            (
                tr(lang, "connections.col.process"),
                if connection.process.is_empty() {
                    tr(lang, "connections.unknown_process").into()
                } else {
                    connection.process
                },
            ),
            (
                tr(lang, "connections.col.rule"),
                if connection.rule_payload.is_empty() {
                    connection.rule
                } else {
                    format!("{} {}", connection.rule, connection.rule_payload)
                },
            ),
            (
                tr(lang, "connections.col.chains"),
                connection.chains.join(" → "),
            ),
            (
                tr(lang, "connections.col.upload"),
                format::bytes(connection.upload),
            ),
            (
                tr(lang, "connections.col.download"),
                format::bytes(connection.download),
            ),
            (
                tr(lang, "connections.duration"),
                duration.unwrap_or_else(|| "—".into()),
            ),
            (tr(lang, "connections.started"), connection.start),
            ("ID", connection.id),
        ];
        window.open_sheet(cx, move |sheet, _, cx| {
            let target_for_btn = target_copy.clone();
            let rule_for_btn = rule_copy.clone();
            let close_id = close_id.clone();
            let pin_connection = pin_connection.clone();
            let view_for_pin = view_entity.clone();
            let view_entity = view_entity.clone();
            let sheet_bg = ink(c::BACKGROUND, cx);
            let route_card = cell_list_group(
                Some(tr(lang, "connections.route").into()),
                None,
                vec![
                    h_flex()
                        .w_full()
                        .px_n(space::_20)
                        .py_n(space::_12)
                        .gap_n(space::_6)
                        .flex_wrap()
                        .items_center()
                        .children(route_nodes.iter().enumerate().flat_map(|(ix, node)| {
                            let mut parts: Vec<AnyElement> = Vec::new();
                            if ix > 0 {
                                parts.push(
                                    CellIcon::ArrowRight
                                        .el(I::XS, ink(c::GLYPH, cx))
                                        .into_any_element(),
                                );
                            }
                            let is_last = ix + 1 == route_nodes.len();
                            parts.push(if is_last {
                                chain_pill(
                                    SharedString::from(format!("detail-route-{ix}")),
                                    node.clone(),
                                    outbound,
                                    cx,
                                )
                                .into_any_element()
                            } else {
                                Badge::new(node.clone())
                                    .variant(BadgeVariant::Secondary)
                                    .into_any_element()
                            });
                            parts
                        }))
                        .into_any_element(),
                ],
                cx,
            );
            let detail_group = cell_list_group(
                None,
                None,
                rows.iter()
                    .map(|(label, value)| {
                        v_flex()
                            .w_full()
                            .px_n(space::_20)
                            .py_n(space::_10)
                            .gap_n(space::_2)
                            .child(
                                div()
                                    .type_style(style::CAPTION)
                                    .muted_fg(cx)
                                    .child(*label),
                            )
                            .child(super::selectable_text(
                                SharedString::from(format!("connection-detail-{label}")),
                                if value.trim().is_empty() {
                                    "—".into()
                                } else {
                                    value.clone()
                                },
                            ))
                            .into_any_element()
                    })
                    .collect(),
                cx,
            );
            sheet
                .title(tr(lang, "connections.details"))
                .size(rems(30.))
                .child(
                    ScrollBody::new("connection-details-scroll")
                        .rims(sheet_bg)
                        .bar()
                        .flex_1()
                        .min_h_0()
                        .child(
                            v_flex()
                                .w_full()
                                .gap_n(space::_16)
                                .pb_n(space::_16)
                                .child(
                                    h_flex()
                                        .gap_n(space::_8)
                                        .flex_wrap()
                                        .when(!target_for_btn.is_empty(), |el| {
                                            el.child(
                                                CellButton::new("detail-copy-target")
                                                    .variant(ButtonVariant::Secondary)
                                                    .leading(CellIcon::Copy)
                                                    .label(tr(lang, "connections.copy_target"))
                                                    .on_click(move |_, _, cx| {
                                                        cx.write_to_clipboard(
                                                            ClipboardItem::new_string(
                                                                target_for_btn.clone(),
                                                            ),
                                                        );
                                                    }),
                                            )
                                        })
                                        .when(!rule_for_btn.is_empty(), |el| {
                                            el.child(
                                                CellButton::new("detail-copy-rule")
                                                    .variant(ButtonVariant::Secondary)
                                                    .leading(CellIcon::Copy)
                                                    .label(tr(lang, "connections.copy_rule"))
                                                    .on_click(move |_, _, cx| {
                                                        cx.write_to_clipboard(
                                                            ClipboardItem::new_string(
                                                                rule_for_btn.clone(),
                                                            ),
                                                        );
                                                    }),
                                            )
                                        })
                                        .when(can_pin, |el| {
                                            el.child(
                                                div()
                                                    .debug_selector(|| "detail-pin-route".into())
                                                    .child(
                                                        CellButton::new("detail-pin-route")
                                                            .variant(ButtonVariant::Primary)
                                                            .leading(CellIcon::Plus)
                                                            .label(tr(
                                                                lang,
                                                                "connections.pin_route",
                                                            ))
                                                            .on_click(move |_, window, cx| {
                                                                let conn = pin_connection.clone();
                                                                window.close_sheet(cx);
                                                                view_for_pin.update(
                                                                    cx,
                                                                    |view, cx| {
                                                                        view.open_pin_route_dialog(
                                                                            conn, window, cx,
                                                                        );
                                                                    },
                                                                );
                                                            }),
                                                    ),
                                            )
                                        })
                                        .when(is_active && !close_id.is_empty(), |el| {
                                            el.child(
                                                CellButton::new("detail-close-connection")
                                                    .variant(ButtonVariant::Danger)
                                                    .leading(CellIcon::Close)
                                                    .label(tr(lang, "connections.close_menu"))
                                                    .on_click(move |_, window, cx| {
                                                        view_entity.update(cx, |view, cx| {
                                                            view.dispatch(
                                                                UiAction::CloseConnection(
                                                                    close_id.clone(),
                                                                ),
                                                                cx,
                                                            );
                                                        });
                                                        window.close_sheet(cx);
                                                    }),
                                            )
                                        }),
                                )
                                .child(route_card)
                                .child(detail_group),
                        ),
                )
        });
    }

    pub(crate) fn confirm_close_all_connections(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang();
        let view = cx.entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let view = view.clone();
            alert
                .confirm()
                .title(tr(lang, "connections.close_all"))
                .description(tr(lang, "connections.close_all.desc"))
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(tr(lang, "connections.close_all"))
                        .cancel_text(tr(lang, "common.cancel"))
                        .show_cancel(true),
                )
                .on_ok(move |_, _, cx| {
                    view.update(cx, |view, cx| {
                        view.clear_pending_close_connections();
                        view.dispatch_confirmed(UiAction::CloseAllConnections, cx)
                    });
                    true
                })
        });
    }
}

#[cfg(test)]
mod tests;

fn record_closed_connections(
    closed: &mut Vec<ClosedConnection>,
    old_snapshot: &ConnectionSnapshot,
    new_snapshot: &ConnectionSnapshot,
) {
    let active_ids: HashSet<&str> = new_snapshot
        .connections
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    let now = chrono::Utc::now().timestamp();
    let mut newly_closed = Vec::new();
    for conn in &old_snapshot.connections {
        if !active_ids.contains(conn.id.as_str()) {
            newly_closed.push(ClosedConnection {
                connection: conn.clone(),
                closed_at: now,
            });
        }
    }
    if newly_closed.is_empty() {
        return;
    }
    let new_ids: HashSet<String> = newly_closed
        .iter()
        .map(|item| item.connection.id.clone())
        .collect();
    closed.retain(|existing| !new_ids.contains(&existing.connection.id));
    newly_closed.append(closed);
    newly_closed.truncate(MAX_CLOSED_CONNECTIONS);
    *closed = newly_closed;
}
