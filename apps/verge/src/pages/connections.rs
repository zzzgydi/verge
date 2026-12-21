use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::Instant,
};

use crate::appearance::{self, metrics};
use crate::domain::{Connection, ConnectionSnapshot};
use crate::ui::UiAction;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
    StyledExt as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    dialog::DialogButtonProps,
    h_flex,
    menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
    scroll::ScrollableElement as _,
    table::{Column, ColumnSort, DataTable, TableDelegate, TableState},
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use crate::{
    format,
    i18n::{self, Lang, tr},
    view::MainView,
};

use super::components::{PageHeader, status_pill, tag_pill};
use super::filters::{self, Choice, ConnectionFilter};
use super::muted;
use crate::ui::Page;

mod cards;
mod pin;
use cards::{
    CardListItem, card_sizes, chain_pill, connection_chain_label, connection_rule,
    connection_target, is_direct_chain, live_rate_group, render_cards,
};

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
    Cards,
    Table,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConnectionGroupBy {
    #[default]
    None,
    Host,
    Chain,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConnectionSortKey {
    #[default]
    Default,
    DownloadRate,
    UploadRate,
    Download,
    Upload,
    Start,
    Target,
}

impl ConnectionSortKey {
    const ALL: [Self; 7] = [
        Self::Default,
        Self::DownloadRate,
        Self::UploadRate,
        Self::Download,
        Self::Upload,
        Self::Start,
        Self::Target,
    ];

    fn label_key(self) -> &'static str {
        match self {
            Self::Default => "connections.sort.default",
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
            Self::Target => Some(1),
            Self::Upload => Some(4),
            Self::Download => Some(5),
            Self::UploadRate => Some(6),
            Self::DownloadRate => Some(7),
            Self::Default | Self::Start => None,
        }
    }

    fn from_table_column(col: usize) -> Option<Self> {
        match col {
            1 => Some(Self::Target),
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

#[derive(Clone, Debug)]
pub struct ConnectionGroup {
    pub key: String,
    pub title: String,
    pub subtitle: String,
    pub active_ids: Vec<String>,
    pub items: Vec<usize>,
    pub upload: u64,
    pub download: u64,
    pub upload_rate: u64,
    pub download_rate: u64,
}

/// 连接表共享不可变快照；按钮通过弱实体句柄即时派发 typed action。
pub struct ConnectionsDelegate {
    pub snapshot: Option<Arc<ConnectionSnapshot>>,
    pending_snapshot: Option<Option<Arc<ConnectionSnapshot>>>,
    pub closed: Vec<ClosedConnection>,
    pub filter: ConnectionFilter,
    pub tab: ConnectionTab,
    pub layout: ConnectionLayout,
    pub group_by: ConnectionGroupBy,
    pub paused: bool,
    pub sort_key: ConnectionSortKey,
    pub sort_desc: bool,
    pub rows: Vec<usize>,
    pub(crate) card_groups: Vec<ConnectionGroup>,
    pub(crate) card_items: Rc<Vec<CardListItem>>,
    pub(crate) card_sizes: Rc<Vec<Size<Pixels>>>,
    pub(crate) expanded_groups: HashSet<String>,
    columns: Vec<Column>,
    actions: WeakEntity<MainView>,
    language: Lang,
    sampled_at: Option<Instant>,
    rates: Vec<(u64, u64)>,
    network_choices: Vec<(String, String)>,
    process_choices: Vec<(String, String)>,
    chain_choices: Vec<(String, String)>,
    sort: Option<(usize, ColumnSort)>,
}

impl ConnectionsDelegate {
    pub fn new(actions: WeakEntity<MainView>) -> Self {
        // 创建时使用英文；设置响应到达后同步列名。
        let language = Lang::En;
        Self {
            snapshot: None,
            pending_snapshot: None,
            closed: Vec::new(),
            filter: Default::default(),
            tab: ConnectionTab::Active,
            layout: ConnectionLayout::Cards,
            group_by: ConnectionGroupBy::None,
            paused: false,
            sort_key: ConnectionSortKey::Default,
            sort_desc: true,
            rows: Vec::new(),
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
            process_choices: Vec::new(),
            chain_choices: Vec::new(),
            sort: None,
        }
    }

    pub fn sync(
        &mut self,
        snapshot: Option<Arc<ConnectionSnapshot>>,
        filter: ConnectionFilter,
    ) -> bool {
        self.sync_at(snapshot, filter, Instant::now())
    }

    fn sync_at(
        &mut self,
        snapshot: Option<Arc<ConnectionSnapshot>>,
        filter: ConnectionFilter,
        now: Instant,
    ) -> bool {
        if self.paused {
            self.pending_snapshot = Some(snapshot);
            if self.filter == filter {
                return false;
            }
            self.filter = filter;
            self.rebuild_rows();
            return true;
        }
        self.apply_snapshot(snapshot, filter, now)
    }

    fn apply_snapshot(
        &mut self,
        snapshot: Option<Arc<ConnectionSnapshot>>,
        filter: ConnectionFilter,
        now: Instant,
    ) -> bool {
        let same = match (&self.snapshot, &snapshot) {
            (Some(old), Some(new)) => Arc::ptr_eq(old, new),
            (None, None) => true,
            _ => false,
        };
        if same && self.filter == filter {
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
            self.process_choices.clear();
            self.chain_choices.clear();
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
        self.process_choices =
            filters::choices(conns.iter().map(|r| Cow::Borrowed(r.process.as_str())));
        self.chain_choices = filters::choices(conns.iter().flat_map(|r| {
            r.chains
                .is_empty()
                .then_some(Cow::Borrowed("DIRECT"))
                .into_iter()
                .chain(r.chains.iter().map(|c| Cow::Borrowed(c.as_str())))
        }));
    }

    fn rebuild_rows(&mut self) {
        let prepared = self.filter.prepare();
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
        match self.group_by {
            ConnectionGroupBy::None => {
                items.reserve(self.rows.len());
                for (list_ix, &entry_ix) in self.rows.iter().enumerate() {
                    items.push(CardListItem::Single { list_ix, entry_ix });
                }
            }
            ConnectionGroupBy::Host | ConnectionGroupBy::Chain => {
                let mut groups: Vec<ConnectionGroup> = Vec::new();
                let mut index_by_key: HashMap<String, usize> = HashMap::new();
                let mut distinct_subtitles: Vec<HashSet<String>> = Vec::new();
                for &entry_ix in &self.rows {
                    let Some((conn, (up_rate, down_rate), _)) = self.entry(entry_ix) else {
                        continue;
                    };
                    let (key, title, sub_part) = match self.group_by {
                        ConnectionGroupBy::Host => {
                            let host = connection_target(conn);
                            let chain = connection_chain_label(self.language, conn);
                            (host.clone(), host, chain)
                        }
                        ConnectionGroupBy::Chain => {
                            let chain = connection_chain_label(self.language, conn);
                            let host = connection_target(conn);
                            (chain.clone(), chain, host)
                        }
                        ConnectionGroupBy::None => unreachable!(),
                    };
                    let group_ix = if let Some(&existing) = index_by_key.get(&key) {
                        existing
                    } else {
                        let next_ix = groups.len();
                        index_by_key.insert(key.clone(), next_ix);
                        groups.push(ConnectionGroup {
                            key,
                            title,
                            subtitle: String::new(),
                            active_ids: Vec::new(),
                            items: Vec::new(),
                            upload: 0,
                            download: 0,
                            upload_rate: 0,
                            download_rate: 0,
                        });
                        distinct_subtitles.push(HashSet::new());
                        next_ix
                    };
                    let group = &mut groups[group_ix];
                    group.items.push(entry_ix);
                    if self.tab == ConnectionTab::Active {
                        group.active_ids.push(conn.id.clone());
                    }
                    group.upload = group.upload.saturating_add(conn.upload);
                    group.download = group.download.saturating_add(conn.download);
                    group.upload_rate = group.upload_rate.saturating_add(up_rate);
                    group.download_rate = group.download_rate.saturating_add(down_rate);
                    if !sub_part.is_empty() {
                        distinct_subtitles[group_ix].insert(sub_part);
                    }
                }
                for (group, subs) in groups.iter_mut().zip(distinct_subtitles) {
                    let mut list: Vec<String> = subs.into_iter().collect();
                    list.sort();
                    group.subtitle = match list.len() {
                        0 => String::new(),
                        1 => list.swap_remove(0),
                        n => format!("{} +{}", list[0], n - 1),
                    };
                }
                self.card_groups = groups;
                self.sort_groups();
                for (group_ix, group) in self.card_groups.iter().enumerate() {
                    items.push(CardListItem::GroupHeader(group_ix));
                    if self.expanded_groups.contains(&group.key) {
                        for &entry_ix in &group.items {
                            items.push(CardListItem::GroupChild { entry_ix });
                        }
                    }
                }
            }
        }
        self.card_sizes = card_sizes(&items);
        self.card_items = Rc::new(items);
    }

    fn sort_groups(&mut self) {
        let desc = self.sort_desc;
        match self.sort_key {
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

    pub fn aggregate_rates(&self) -> (u64, u64) {
        self.rates.iter().fold((0u64, 0u64), |acc, &(up, down)| {
            (acc.0.saturating_add(up), acc.1.saturating_add(down))
        })
    }

    pub fn set_tab(&mut self, tab: ConnectionTab) -> bool {
        if self.tab == tab {
            return false;
        }
        self.tab = tab;
        self.rebuild_choices();
        self.rebuild_rows();
        true
    }

    pub fn set_layout(&mut self, layout: ConnectionLayout) -> bool {
        if self.layout == layout {
            return false;
        }
        self.layout = layout;
        true
    }

    pub fn set_group_by(&mut self, group_by: ConnectionGroupBy) -> bool {
        if self.group_by == group_by {
            return false;
        }
        self.group_by = group_by;
        self.rebuild_card_items();
        true
    }

    pub fn toggle_pause(&mut self) {
        self.paused = !self.paused;
        if !self.paused
            && let Some(pending) = self.pending_snapshot.take()
        {
            let filter = self.filter.clone();
            self.apply_snapshot(pending, filter, Instant::now());
        }
    }

    pub fn clear_closed(&mut self) {
        self.closed.clear();
        if self.tab == ConnectionTab::Closed {
            self.rebuild_choices();
            self.rebuild_rows();
        }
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
            .text_xs()
            .font_medium()
            .text_color(cx.theme().muted_foreground)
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
        let Some((connection, (up_rate, down_rate), closed_at)) = self.entry(entry_ix) else {
            return div().into_any_element();
        };
        let is_active = self.tab == ConnectionTab::Active;
        let text = |content: String| {
            div()
                .text_sm()
                .overflow_x_hidden()
                .truncate()
                .child(content)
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
                // 截断的目标悬停可见完整内容。
                div()
                    .id(SharedString::from(format!("conn-target-{}", connection.id)))
                    .text_sm()
                    .overflow_x_hidden()
                    .truncate()
                    .text_color(cx.theme().link)
                    .hover(|style| style.underline())
                    .child(target.clone())
                    .tooltip(move |window, cx| Tooltip::new(target.clone()).build(window, cx))
                    .on_mouse_down(MouseButton::Left, {
                        let actions = self.actions.clone();
                        let connection = connection.clone();
                        move |_, window, cx| {
                            let _ = actions.update(cx, |view, cx| {
                                view.open_connection_details_with_status(
                                    connection.clone(),
                                    is_active,
                                    closed_at,
                                    window,
                                    cx,
                                )
                            });
                        }
                    })
                    .into_any_element()
            }
            2 => text(if connection.rule_payload.is_empty() {
                connection.rule.clone()
            } else {
                format!("{} {}", connection.rule, connection.rule_payload)
            }),
            3 => text(connection_chain_label(self.language, connection)),
            4 => div()
                .text_sm()
                .font_features(appearance::tabular_nums())
                .text_color(cx.theme().muted_foreground)
                .child(format::bytes(connection.upload))
                .into_any_element(),
            5 => div()
                .text_sm()
                .font_features(appearance::tabular_nums())
                .text_color(cx.theme().muted_foreground)
                .child(format::bytes(connection.download))
                .into_any_element(),
            6 | 7 => {
                if !is_active {
                    return div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("—")
                        .into_any_element();
                }
                let value = if col_ix == 6 { up_rate } else { down_rate };
                let active_color = if col_ix == 6 {
                    cx.theme().chart_2
                } else {
                    cx.theme().chart_1
                };
                div()
                    .text_sm()
                    .font_features(appearance::tabular_nums())
                    .when(value > 0, |el| el.font_medium().text_color(active_color))
                    .when(value == 0, |el| el.text_color(cx.theme().muted_foreground))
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
                    .child(
                        Button::new(SharedString::from(format!("close-conn-{}", connection.id)))
                            .label(tr(self.language, "connections.close"))
                            .xsmall()
                            .ghost()
                            .on_click(move |_, _, cx| {
                                let _ = actions.update(cx, |view, cx| {
                                    view.dispatch(UiAction::CloseConnection(id.clone()), cx)
                                });
                            }),
                    )
                    .into_any_element()
            }
            _ => div().into_any_element(),
        }
    }

    fn context_menu(
        &mut self,
        row_ix: usize,
        menu: PopupMenu,
        _window: &mut Window,
        _cx: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let Some(&entry_ix) = self.rows.get(row_ix) else {
            return menu;
        };
        let Some((connection, _, closed_at)) = self.entry(entry_ix) else {
            return menu;
        };
        let is_active = self.tab == ConnectionTab::Active;
        let id = connection.id.clone();
        let actions = self.actions.clone();
        let details = connection.clone();
        let details_actions = self.actions.clone();
        let target = connection_target(connection);
        let pin_conn = connection.clone();
        let pin_actions = self.actions.clone();
        let can_pin =
            !crate::domain::ConnectionPinCandidates::from_connection(connection).is_empty();
        let menu = menu
            .item(
                PopupMenuItem::new(tr(self.language, "connections.details")).on_click(
                    move |_, window, cx| {
                        let _ = details_actions.update(cx, |view, cx| {
                            view.open_connection_details_with_status(
                                details.clone(),
                                is_active,
                                closed_at,
                                window,
                                cx,
                            )
                        });
                    },
                ),
            )
            .item(
                PopupMenuItem::new(tr(self.language, "connections.copy_target")).on_click(
                    move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(target.clone()));
                    },
                ),
            );
        let menu = if can_pin {
            menu.item(
                PopupMenuItem::new(tr(self.language, "connections.pin_route")).on_click(
                    move |_, window, cx| {
                        let _ = pin_actions.update(cx, |view, cx| {
                            view.open_pin_route_dialog(pin_conn.clone(), window, cx)
                        });
                    },
                ),
            )
        } else {
            menu
        };
        if is_active {
            menu.item(
                PopupMenuItem::new(tr(self.language, "connections.close_menu")).on_click(
                    move |_, _, cx| {
                        let _ = actions.update(cx, |view, cx| {
                            view.dispatch(UiAction::CloseConnection(id.clone()), cx)
                        });
                    },
                ),
            )
        } else {
            menu
        }
    }
}

pub fn render(view: &MainView, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let (
        tab,
        layout,
        group_by,
        paused,
        sort_key,
        sort_desc,
        active_count,
        closed_count,
        filtered_count,
        total_for_tab,
        agg_rates,
        all_expanded,
        has_groups,
        summary,
        waiting_active,
    ) = {
        let table = view.connections_table.read(cx);
        let d = table.delegate();
        let summary = match d.tab {
            ConnectionTab::Active => d.snapshot.as_ref().map_or_else(
                || tr(lang, "connections.waiting").to_owned(),
                |connections| {
                    i18n::fmt_connections_summary(
                        lang,
                        connections.connection_count,
                        &format::bytes(connections.upload_total),
                        &format::bytes(connections.download_total),
                    )
                },
            ),
            ConnectionTab::Closed => {
                let (up, down) = d.closed.iter().fold((0u64, 0u64), |acc, item| {
                    (
                        acc.0.saturating_add(item.connection.upload),
                        acc.1.saturating_add(item.connection.download),
                    )
                });
                i18n::fmt_connections_summary(
                    lang,
                    d.closed.len(),
                    &format::bytes(up),
                    &format::bytes(down),
                )
            }
        };
        (
            d.tab,
            d.layout,
            d.group_by,
            d.paused,
            d.sort_key,
            d.sort_desc,
            d.snapshot.as_ref().map_or(0, |s| s.connection_count),
            d.closed.len(),
            d.rows.len(),
            d.total_count_for_tab(),
            d.aggregate_rates(),
            d.all_groups_expanded(),
            !d.card_groups.is_empty(),
            summary,
            d.snapshot.is_none(),
        )
    };

    let header_action = if tab == ConnectionTab::Active {
        Button::new("close-all-connections")
            .label(tr(lang, "connections.close_all"))
            .small()
            .outline()
            .text_color(cx.theme().danger)
            .disabled(
                view.state.connection_notice.is_some()
                    || view.is_pending(&["connections_write"])
                    || active_count == 0,
            )
            .on_click(
                cx.listener(|view, _, window, cx| view.confirm_close_all_connections(window, cx)),
            )
            .into_any_element()
    } else {
        crate::kubai_icons::attach_kubai_button_icon(
            Button::new("clear-closed-connections")
                .debug_selector(|| "clear-closed-connections".into())
                .small()
                .outline()
                .on_click(cx.listener(|view, _, _, cx| view.clear_closed_connections(cx))),
            view.kubai_icons.clone(),
            crate::kubai_icons::KubaiIconSlot::Toolbar(
                crate::kubai_icons::ToolbarIconSlot::ConnectionsClearClosed,
            ),
            crate::kubai_icons::KubaiLineIcon::Trash,
            px(14.),
            Some(tr(lang, "connections.clear_closed").into()),
            closed_count == 0,
            false,
        )
        .into_any_element()
    };

    v_flex()
        .flex_1()
        .min_h_0()
        .gap_3()
        .child(
            PageHeader::new(tr(lang, "connections.title"))
                .child(tab_switcher(tab, active_count, closed_count, lang, cx))
                .child(pause_button(view.kubai_icons.clone(), paused, lang, cx))
                .child(layout_switcher(view.kubai_icons.clone(), layout, lang, cx))
                .child(header_action),
        )
        .child(
            h_flex()
                .justify_between()
                .gap_3()
                .items_center()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .gap_2()
                        .items_center()
                        .child(
                            muted(summary, cx)
                                .truncate()
                                .font_features(appearance::tabular_nums()),
                        )
                        .when(
                            tab == ConnectionTab::Active && (agg_rates.0 > 0 || agg_rates.1 > 0),
                            |el| el.child(live_rate_group(agg_rates.0, agg_rates.1, cx)),
                        )
                        .when(paused, |el| {
                            el.child(status_pill(
                                cx.theme().warning,
                                tr(lang, "connections.paused"),
                                cx,
                            ))
                        }),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .gap_2()
                        .items_center()
                        .when(layout == ConnectionLayout::Cards, |el| {
                            el.child(group_switcher(group_by, lang, cx)).when(
                                group_by != ConnectionGroupBy::None && has_groups,
                                |el| {
                                    el.child(expand_all_button(
                                        view.kubai_icons.clone(),
                                        all_expanded,
                                        lang,
                                        cx,
                                    ))
                                },
                            )
                        })
                        .child(sort_controls(
                            view.kubai_icons.clone(),
                            sort_key,
                            sort_desc,
                            lang,
                            cx,
                        ))
                        .child(filters::count(filtered_count, total_for_tab, cx)),
                ),
        )
        .child(toolbar(view, cx))
        .when_some(
            pin::render_pinned_rule_banner(view, lang, cx),
            |el, banner| el.child(banner),
        )
        .child(if tab == ConnectionTab::Active && waiting_active {
            super::skeleton_rows(6).into_any_element()
        } else if filtered_count == 0 && view.filters.active(Page::Connections) {
            super::EmptyState::new(
                gpui_kit::component::IconName::Search,
                tr(lang, "filters.empty"),
                tr(lang, "filters.empty.desc"),
            )
            .into_any_element()
        } else if filtered_count == 0 {
            super::EmptyState::new(
                IconName::Network,
                tr(
                    lang,
                    if tab == ConnectionTab::Active {
                        "connections.empty.title"
                    } else {
                        "connections.closed_empty.title"
                    },
                ),
                tr(
                    lang,
                    if tab == ConnectionTab::Active {
                        "connections.empty.desc"
                    } else {
                        "connections.closed_empty.desc"
                    },
                ),
            )
            .into_any_element()
        } else if layout == ConnectionLayout::Cards {
            render_cards(view, cx)
        } else {
            div()
                .flex_1()
                .min_h_0()
                .bg(cx.theme().group_box)
                .border_1()
                .border_color(cx.theme().border)
                .rounded(px(metrics::PANEL_RADIUS))
                .shadow(appearance::panel_shadows(cx))
                .overflow_hidden()
                .child(
                    DataTable::new(&view.connections_table)
                        .small()
                        .bordered(false)
                        .stripe(true),
                )
                .into_any_element()
        })
        .into_any_element()
}

fn tab_switcher(
    current: ConnectionTab,
    active_count: usize,
    closed_count: usize,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    const TABS: [ConnectionTab; 2] = [ConnectionTab::Active, ConnectionTab::Closed];
    h_flex()
        .id("connections-tab-group")
        .h(px(metrics::COMPACT_CONTROL))
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(8.))
        .bg(cx.theme().muted)
        .border_1()
        .border_color(cx.theme().border)
        .children(TABS.map(|tab| {
            let active = current == tab;
            let (id, label) = match tab {
                ConnectionTab::Active => (
                    "connections-tab-active",
                    format!("{} {active_count}", tr(lang, "connections.tab.active")),
                ),
                ConnectionTab::Closed => (
                    "connections-tab-closed",
                    format!("{} {closed_count}", tr(lang, "connections.tab.closed")),
                ),
            };
            Button::new(id)
                .debug_selector(move || id.into())
                .ghost()
                .xsmall()
                .label(label)
                .h_full()
                .px_2p5()
                .rounded(px(6.))
                .border_1()
                .border_color(gpui_kit::transparent_black())
                .selected(active)
                .when(active, |button| {
                    button
                        .bg(cx.theme().group_box)
                        .text_color(cx.theme().accent_foreground)
                        .border_color(cx.theme().list_active_border.opacity(0.75))
                        .shadow(appearance::elevated_pill_shadows(cx))
                        .font_medium()
                })
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.set_connections_tab(tab, cx);
                }))
        }))
}

fn pause_button(
    icons: Entity<crate::kubai_icons::KubaiIcons>,
    paused: bool,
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
    let slot = crate::kubai_icons::KubaiIconSlot::Toolbar(
        crate::kubai_icons::ToolbarIconSlot::ConnectionsPauseToggle,
    );
    let icon = if paused {
        crate::kubai_icons::KubaiLineIcon::Play
    } else {
        crate::kubai_icons::KubaiLineIcon::Pause
    };
    let next_icon = if paused {
        crate::kubai_icons::KubaiLineIcon::Pause
    } else {
        crate::kubai_icons::KubaiLineIcon::Play
    };
    crate::kubai_icons::attach_kubai_button_icon(
        Button::new("connections-pause-toggle")
            .debug_selector(|| "connections-pause-toggle".into())
            .small()
            .h(px(metrics::COMPACT_CONTROL))
            .outline()
            .when(paused, |btn| btn.text_color(cx.theme().warning))
            .on_click(cx.listener(move |view, _, _, cx| {
                view.kubai_icons.update(cx, |state, cx| {
                    state.trigger_play(slot, next_icon, cx);
                });
                view.toggle_connections_pause(cx);
            })),
        icons,
        slot,
        icon,
        px(14.),
        Some(label.into()),
        false,
        false,
    )
}

fn layout_switcher(
    icons: Entity<crate::kubai_icons::KubaiIcons>,
    current: ConnectionLayout,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    const LAYOUTS: [ConnectionLayout; 2] = [ConnectionLayout::Cards, ConnectionLayout::Table];
    h_flex()
        .id("connections-layout-group")
        .h(px(metrics::COMPACT_CONTROL))
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(8.))
        .bg(cx.theme().muted)
        .border_1()
        .border_color(cx.theme().border)
        .children(LAYOUTS.map(|layout| {
            let active = current == layout;
            let (id, slot, icon, tip) = match layout {
                ConnectionLayout::Cards => (
                    "connections-view-cards",
                    crate::kubai_icons::KubaiIconSlot::Toolbar(
                        crate::kubai_icons::ToolbarIconSlot::ConnectionsViewCards,
                    ),
                    crate::kubai_icons::KubaiLineIcon::LayoutList,
                    tr(lang, "connections.view.cards"),
                ),
                ConnectionLayout::Table => (
                    "connections-view-table",
                    crate::kubai_icons::KubaiIconSlot::Toolbar(
                        crate::kubai_icons::ToolbarIconSlot::ConnectionsViewTable,
                    ),
                    crate::kubai_icons::KubaiLineIcon::Table,
                    tr(lang, "connections.view.table"),
                ),
            };
            crate::kubai_icons::attach_kubai_button_icon(
                Button::new(id)
                    .debug_selector(move || id.into())
                    .ghost()
                    .xsmall()
                    .tooltip(tip)
                    .accessibility_label(tip)
                    .h_full()
                    .w(px(28.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(gpui_kit::transparent_black())
                    .selected(active)
                    .when(active, |button| {
                        button
                            .bg(cx.theme().group_box)
                            .text_color(cx.theme().accent_foreground)
                            .border_color(cx.theme().list_active_border.opacity(0.75))
                            .shadow(appearance::elevated_pill_shadows(cx))
                    })
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.set_connections_layout(layout, cx);
                    })),
                icons.clone(),
                slot,
                icon,
                px(12.),
                None,
                false,
                false,
            )
            .h_full()
        }))
}

fn group_switcher(
    current: ConnectionGroupBy,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    const GROUPS: [ConnectionGroupBy; 3] = [
        ConnectionGroupBy::None,
        ConnectionGroupBy::Host,
        ConnectionGroupBy::Chain,
    ];
    h_flex()
        .id("connections-group-switcher")
        .h(px(26.))
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(7.))
        .bg(cx.theme().muted)
        .border_1()
        .border_color(cx.theme().border)
        .children(GROUPS.map(|mode| {
            let active = current == mode;
            let (id, label_key) = match mode {
                ConnectionGroupBy::None => ("connections-group-none", "connections.group.none"),
                ConnectionGroupBy::Host => ("connections-group-host", "connections.group.host"),
                ConnectionGroupBy::Chain => ("connections-group-chain", "connections.group.chain"),
            };
            Button::new(id)
                .debug_selector(move || id.into())
                .ghost()
                .xsmall()
                .label(tr(lang, label_key))
                .h_full()
                .px_2()
                .rounded(px(5.))
                .border_1()
                .border_color(gpui_kit::transparent_black())
                .selected(active)
                .when(active, |button| {
                    button
                        .bg(cx.theme().group_box)
                        .text_color(cx.theme().accent_foreground)
                        .border_color(cx.theme().list_active_border.opacity(0.75))
                        .shadow(appearance::elevated_pill_shadows(cx))
                        .font_medium()
                })
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.set_connections_group_by(mode, cx);
                }))
        }))
}

fn expand_all_button(
    icons: Entity<crate::kubai_icons::KubaiIcons>,
    all_expanded: bool,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    let tip = tr(
        lang,
        if all_expanded {
            "connections.collapse_all"
        } else {
            "connections.expand_all"
        },
    );
    let slot = crate::kubai_icons::KubaiIconSlot::Toolbar(
        crate::kubai_icons::ToolbarIconSlot::ConnectionsExpandAll,
    );
    let icon = if all_expanded {
        crate::kubai_icons::KubaiLineIcon::ChevronsDownUp
    } else {
        crate::kubai_icons::KubaiLineIcon::ChevronsUpDown
    };
    let next_icon = if all_expanded {
        crate::kubai_icons::KubaiLineIcon::ChevronsUpDown
    } else {
        crate::kubai_icons::KubaiLineIcon::ChevronsDownUp
    };
    crate::kubai_icons::attach_kubai_button_icon(
        Button::new("connections-expand-all")
            .debug_selector(|| "connections-expand-all".into())
            .xsmall()
            .outline()
            .h(px(26.))
            .w(px(26.))
            .tooltip(tip)
            .accessibility_label(tip)
            .on_click(cx.listener(move |view, _, _, cx| {
                view.kubai_icons.update(cx, |state, cx| {
                    state.trigger_play(slot, next_icon, cx);
                });
                view.set_all_connection_groups_expanded(!all_expanded, cx);
            })),
        icons,
        slot,
        icon,
        px(12.),
        None,
        false,
        false,
    )
}

fn sort_controls(
    icons: Entity<crate::kubai_icons::KubaiIcons>,
    current: ConnectionSortKey,
    descending: bool,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    let view_handle = cx.entity().downgrade();
    h_flex()
        .gap_1()
        .items_center()
        .child(crate::kubai_icons::kubai_hover_wrap(
            crate::kubai_icons::kubai_button_content(
                Button::new("connections-sort")
                    .debug_selector(|| "connections-sort".into())
                    .xsmall()
                    .outline()
                    .h(px(26.))
                    .tooltip(tr(lang, "connections.sort.label")),
                icons.clone(),
                crate::kubai_icons::KubaiIconSlot::Toolbar(
                    crate::kubai_icons::ToolbarIconSlot::ConnectionsSort,
                ),
                crate::kubai_icons::KubaiLineIcon::ArrowUpDown,
                px(12.),
                Some(tr(lang, current.label_key()).into()),
                false,
                false,
            )
            .dropdown_menu(move |mut menu, _, _| {
                for option in ConnectionSortKey::ALL {
                    let handle = view_handle.clone();
                    menu = menu.item(
                        PopupMenuItem::new(tr(lang, option.label_key()))
                            .checked(current == option)
                            .on_click(move |_, _, cx| {
                                let _ = handle.update(cx, |view, cx| {
                                    view.set_connections_sort(option, cx);
                                });
                            }),
                    );
                }
                menu
            }),
            icons,
            crate::kubai_icons::KubaiIconSlot::Toolbar(
                crate::kubai_icons::ToolbarIconSlot::ConnectionsSort,
            ),
            crate::kubai_icons::KubaiLineIcon::ArrowUpDown,
            true,
        ))
        .when(current != ConnectionSortKey::Default, |el| {
            el.child(
                Button::new("connections-sort-dir")
                    .debug_selector(|| "connections-sort-dir".into())
                    .xsmall()
                    .outline()
                    .h(px(26.))
                    .w(px(26.))
                    .icon(if descending {
                        IconName::ArrowDown
                    } else {
                        IconName::ArrowUp
                    })
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.toggle_connections_sort_direction(cx);
                    })),
            )
        })
}

fn toolbar(view: &MainView, cx: &mut Context<MainView>) -> impl IntoElement {
    let filter = &view.filters.connections;
    let delegate = view.connections_table.read(cx).delegate();
    let network_options = delegate.network_choices.clone();
    let mut processes = delegate.process_choices.clone();
    let chain_options = delegate.chain_choices.clone();
    for (value, label) in &mut processes {
        if value.is_empty() {
            *label = tr(view.lang(), "connections.unknown_process").into();
        }
    }
    h_flex()
        .debug_selector(|| "connections-filters".into())
        .gap_2()
        .h_8()
        .child(filters::search(
            &view.filters.connection_search,
            "connections-search",
        ))
        .child(filters::choice(
            view,
            Choice {
                id: "connections-network",
                label: "connections.network",
                page: Page::Connections,
                selected: filter.network.clone(),
                options: network_options,
                set: |v, value| v.filters.connections.network = value,
            },
            cx,
        ))
        .child(filters::choice(
            view,
            Choice {
                id: "connections-process",
                label: "connections.col.process",
                page: Page::Connections,
                selected: filter.process.clone(),
                options: processes,
                set: |v, value| v.filters.connections.process = value,
            },
            cx,
        ))
        .child(filters::choice(
            view,
            Choice {
                id: "connections-chain",
                label: "connections.col.chains",
                page: Page::Connections,
                selected: filter.chain.clone(),
                options: chain_options,
                set: |v, value| v.filters.connections.chain = value,
            },
            cx,
        ))
        .child(filters::clear_button(view, Page::Connections, cx))
}

impl MainView {
    pub fn set_connections_tab(&mut self, tab: ConnectionTab, cx: &mut Context<Self>) {
        let changed = self.connections_table.update(cx, |table, cx| {
            let changed = table.delegate_mut().set_tab(tab);
            if changed {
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
                cx.notify();
            }
            changed
        });
        if changed {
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

    pub fn toggle_connections_pause(&mut self, cx: &mut Context<Self>) {
        self.connections_table.update(cx, |table, cx| {
            table.delegate_mut().toggle_pause();
            cx.notify();
        });
        cx.notify();
    }

    pub fn clear_closed_connections(&mut self, cx: &mut Context<Self>) {
        self.connections_table.update(cx, |table, cx| {
            table.delegate_mut().clear_closed();
            cx.notify();
        });
        cx.notify();
    }

    pub fn toggle_connection_group(&mut self, key: &str, cx: &mut Context<Self>) {
        self.connections_table.update(cx, |table, cx| {
            table.delegate_mut().toggle_group(key);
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
            cx.notify();
        });
        cx.notify();
    }

    pub fn toggle_connections_sort_direction(&mut self, cx: &mut Context<Self>) {
        self.connections_table.update(cx, |table, cx| {
            table.delegate_mut().toggle_sort_direction();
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
        let can_pin =
            !crate::domain::ConnectionPinCandidates::from_connection(&connection).is_empty();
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
        let direct = is_direct_chain(&connection);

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
            let sheet_icons = view_entity.read(cx).kubai_icons.clone();
            let view_entity = view_entity.clone();
            sheet
                .title(tr(lang, "connections.details"))
                .size(rems(30.))
                .child(
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .gap_3p5()
                        .overflow_y_scrollbar()
                        .child(
                            h_flex()
                                .gap_2()
                                .flex_wrap()
                                .when(!target_for_btn.is_empty(), |el| {
                                    el.child(
                                        crate::kubai_icons::attach_kubai_button_icon(
                                            Button::new("detail-copy-target")
                                                .small()
                                                .outline()
                                                .on_click(move |_, _, cx| {
                                                    cx.write_to_clipboard(
                                                        ClipboardItem::new_string(
                                                            target_for_btn.clone(),
                                                        ),
                                                    );
                                                }),
                                            sheet_icons.clone(),
                                            crate::kubai_icons::KubaiIconSlot::Toolbar(
                                                crate::kubai_icons::ToolbarIconSlot::ConnectionsDetailCopyTarget,
                                            ),
                                            crate::kubai_icons::KubaiLineIcon::Copy,
                                            px(14.),
                                            Some(tr(lang, "connections.copy_target").into()),
                                            false,
                                            false,
                                        ),
                                    )
                                })
                                .when(!rule_for_btn.is_empty(), |el| {
                                    el.child(
                                        crate::kubai_icons::attach_kubai_button_icon(
                                            Button::new("detail-copy-rule")
                                                .small()
                                                .outline()
                                                .on_click(move |_, _, cx| {
                                                    cx.write_to_clipboard(
                                                        ClipboardItem::new_string(
                                                            rule_for_btn.clone(),
                                                        ),
                                                    );
                                                }),
                                            sheet_icons.clone(),
                                            crate::kubai_icons::KubaiIconSlot::Toolbar(
                                                crate::kubai_icons::ToolbarIconSlot::ConnectionsDetailCopyRule,
                                            ),
                                            crate::kubai_icons::KubaiLineIcon::Copy,
                                            px(14.),
                                            Some(tr(lang, "connections.copy_rule").into()),
                                            false,
                                            false,
                                        ),
                                    )
                                })
                                .when(can_pin, |el| {
                                    el.child(
                                        crate::kubai_icons::attach_kubai_button_icon(
                                            Button::new("detail-pin-route")
                                                .debug_selector(|| "detail-pin-route".into())
                                                .small()
                                                .outline()
                                                .on_click(move |_, window, cx| {
                                                    let conn = pin_connection.clone();
                                                    window.close_sheet(cx);
                                                    view_for_pin.update(cx, |view, cx| {
                                                        view.open_pin_route_dialog(
                                                            conn, window, cx,
                                                        );
                                                    });
                                                }),
                                            sheet_icons.clone(),
                                            crate::kubai_icons::KubaiIconSlot::Toolbar(
                                                crate::kubai_icons::ToolbarIconSlot::ConnectionsDetailPinRoute,
                                            ),
                                            crate::kubai_icons::KubaiLineIcon::Plus,
                                            px(14.),
                                            Some(tr(lang, "connections.pin_route").into()),
                                            false,
                                            false,
                                        ),
                                    )
                                })
                                .when(is_active && !close_id.is_empty(), |el| {
                                    el.child(
                                        crate::kubai_icons::attach_kubai_button_icon(
                                            Button::new("detail-close-connection")
                                                .small()
                                                .outline()
                                                .text_color(cx.theme().danger)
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
                                            sheet_icons.clone(),
                                            crate::kubai_icons::KubaiIconSlot::Toolbar(
                                                crate::kubai_icons::ToolbarIconSlot::ConnectionsDetailClose,
                                            ),
                                            crate::kubai_icons::KubaiLineIcon::X,
                                            px(14.),
                                            Some(tr(lang, "connections.close_menu").into()),
                                            false,
                                            false,
                                        ),
                                    )
                                }),
                        )
                        .child(
                            v_flex()
                                .gap_1p5()
                                .p_2p5()
                                .rounded(px(8.))
                                .bg(appearance::well_background(cx))
                                .border_1()
                                .border_color(cx.theme().border.opacity(0.75))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tr(lang, "connections.route")),
                                )
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .flex_wrap()
                                        .items_center()
                                        .children(route_nodes.iter().enumerate().flat_map(
                                            |(ix, node)| {
                                                let mut parts: Vec<AnyElement> = Vec::new();
                                                if ix > 0 {
                                                    parts.push(
                                                        Icon::new(IconName::ArrowRight)
                                                            .size(px(12.))
                                                            .text_color(cx.theme().muted_foreground)
                                                            .into_any_element(),
                                                    );
                                                }
                                                let is_last = ix + 1 == route_nodes.len();
                                                parts.push(if is_last {
                                                    chain_pill(
                                                        SharedString::from(format!(
                                                            "detail-route-{ix}"
                                                        )),
                                                        node.clone(),
                                                        direct,
                                                        cx,
                                                    )
                                                    .into_any_element()
                                                } else {
                                                    tag_pill(node.clone(), false, cx)
                                                        .into_any_element()
                                                });
                                                parts
                                            },
                                        )),
                                ),
                        )
                        .children(rows.iter().map(|(label, value)| {
                            v_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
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
                        })),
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
