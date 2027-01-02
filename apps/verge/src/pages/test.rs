use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use cell_ui::palette as c;
use cell_ui::theme::ink;
use cell_ui::tokens::{icon as I, radius, space, style};
use cell_ui::typeface;
use cell_ui::{
    Align, Badge, BadgeVariant, Button as CellButton, ButtonVariant, ControlSize, Empty, EmptySize,
    Icon as CellIcon, Input as CellInput, Menu, MenuItem, Placement, SegmentItem, Segmented, Side,
    TwExt, TwSurfaceExt,
};
use futures::StreamExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, StyledExt as _,
    WindowExt as _,
    button::{Button, ButtonVariants as _},
    dialog::DialogButtonProps,
    form::{field as form_field, v_form as dialog_v_form},
    h_flex,
    input::InputState,
    notification::Notification,
    scroll::ScrollableElement as _,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use super::components::{PageHeader, full_bleed_topbar};
use crate::appearance::{self, metrics};
use crate::cell_bridge::{cell_dropdown, delay_tone};
use crate::domain::{
    BUILTIN_IP_PROVIDERS, Connection, CustomIpFieldMapping, CustomIpProviderConfig,
    CustomIpResponseFormat, IpEndpointInfo, IpProviderKind, IpProviderSettings,
    MAX_CUSTOM_TEST_SITES, MAX_IP_PROVIDER_NAME_BYTES, MAX_IP_PROVIDER_NAME_CHARS,
    MAX_SITE_NAME_BYTES, MultiSourceProbe, NETWORK_TEST_CACHE_TTL_MS, NetworkTestCacheFingerprint,
    NetworkTestCacheFreshness, NetworkTestCacheSnapshot, NetworkTestSite, OutboundIpPair,
    ProfileId, ProxySnapshot, RouteProbeResult, RuleEntry, RunMode, SITE_PROBE_HISTORY_LIMIT,
    SiteProbeResult, SiteRouteKind, active_proxy_node_label, builtin_network_test_sites,
    classify_route, country_flag_emoji, format_endpoint_location, merged_network_test_sites,
    next_custom_site_id, normalize_ip_provider_settings, site_host, site_initial,
    validate_custom_site_input, validate_ip_provider_settings,
};
use crate::i18n::{self, Lang, tr};
use crate::network_test::{
    ERROR_CONNECT_FAILED, ERROR_PROXY_UNAVAILABLE, ERROR_TIMEOUT, LocalNetworkInterface,
    LocalNetworkSnapshot, MULTI_SOURCE_NAMES, SingleSiteProbeSample, resolve_local_proxy_url,
};
use crate::ui::{CoreStatus, Page, UiAction, UiState};
use crate::view::MainView;

const TEST_NARROW_BREAKPOINT: f32 = 820.0;
const OUTBOUND_BAR_HEIGHT: f32 = 36.0;
const IPV4_ROW_HEIGHT: f32 = 96.0;
const IPV6_ROW_HEIGHT: f32 = 68.0;
const MULTI_SOURCE_CELL_HEIGHT: f32 = 56.0;
const ROUTE_PROBE_CONTROL_HEIGHT: f32 = 32.0;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TestTab {
    #[default]
    Overview,
    RouteProbe,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SiteFilter {
    #[default]
    All,
    Proxy,
    Direct,
    Custom,
}

#[derive(Clone)]
pub struct TestProbeContext {
    pub proxy_url: Option<String>,
    pub core_running: bool,
    pub rules: Arc<Vec<RuleEntry>>,
    pub proxies: Arc<ProxySnapshot>,
    pub mode: Option<RunMode>,
}

impl From<&UiState> for TestProbeContext {
    fn from(state: &UiState) -> Self {
        Self {
            proxy_url: resolve_local_proxy_url(state.runtime_settings.as_ref()),
            core_running: state.core_status == CoreStatus::Running,
            rules: Arc::clone(&state.rules),
            proxies: Arc::clone(&state.proxies),
            mode: state.mode,
        }
    }
}

#[derive(Default)]
struct SiteRouteCache {
    key: Option<(u64, u64, Option<RunMode>)>,
    by_url: HashMap<String, (SiteRouteKind, String)>,
}

impl SiteRouteCache {
    fn route(&mut self, state: &UiState, url: &str) -> (SiteRouteKind, String) {
        let key = (
            state.rules_revision,
            state.proxy_topology_revision,
            state.mode,
        );
        if self.key != Some(key) {
            self.by_url.clear();
            self.key = Some(key);
        }
        if let Some(route) = self.by_url.get(url) {
            return route.clone();
        }
        let resolved = classify_route(&state.rules, &state.proxies, state.mode, url);
        let route = (resolved.route_kind, resolved.route_label);
        self.by_url.insert(url.to_owned(), route.clone());
        route
    }
}

pub struct TestPageState {
    pub active_tab: TestTab,
    pub site_filter: SiteFilter,
    pub ip_provider: IpProviderSettings,
    pub custom_sites: Vec<NetworkTestSite>,
    pub site_results: HashMap<String, SiteProbeResult>,
    pub local_network: Option<LocalNetworkSnapshot>,
    pub selected_local_interface: Option<String>,
    pub local_network_loading: bool,
    pub direct_outbound: Option<OutboundIpPair>,
    pub proxy_outbound: Option<OutboundIpPair>,
    pub multi_sources: Vec<MultiSourceProbe>,
    pub direct_probing: bool,
    pub proxy_probing: bool,
    pub multi_probing: bool,
    pub in_flight_multi_sources: HashSet<String>,
    pub batch_sites_probing: bool,
    pub in_flight_sites: HashSet<String>,
    pub hovered_multi_source: Option<String>,
    pub hovered_site_id: Option<String>,
    pub probe_input: Entity<InputState>,
    pub route_probe_result: Option<RouteProbeResult>,
    pub route_probing: bool,
    pub has_initial_probed: bool,
    pub auto_probe_on_enter: bool,
    pub cache_updated_at_ms: Option<i64>,
    pub cache_fingerprint: Option<NetworkTestCacheFingerprint>,
    pub revalidating_in_background: bool,
    pub awaiting_daemon_cache: bool,
    pub cache_checked: bool,
    local_network_gen: u64,
    bulk_gen: u64,
    ip_probe_gen: u64,
    multi_source_gen: HashMap<String, u64>,
    site_gen: HashMap<String, u64>,
    route_gen: u64,
    synced_profile: Option<ProfileId>,
    synced_mode: Option<RunMode>,
    synced_proxy_selections: Vec<(String, Option<String>)>,
    synced_rules_revision: u64,
    synced_topology_revision: u64,
    site_routes: std::cell::RefCell<SiteRouteCache>,
    synced_cache_revision: u64,
    synced_config_revision: u64,
    synced_proxy_url: Option<String>,
    synced_once: bool,
    last_seen_page: Option<Page>,
    in_flight_bulk_fingerprint: Option<NetworkTestCacheFingerprint>,
    in_flight_ip_fingerprint: Option<NetworkTestCacheFingerprint>,
    local_network_task: Option<Task<()>>,
    probe_tasks: Vec<Task<()>>,
    ip_probe_tasks: Vec<Task<()>>,
    single_multi_source_tasks: HashMap<String, Task<()>>,
    single_site_tasks: HashMap<String, Task<()>>,
    route_probe_task: Option<Task<()>>,
}

impl TestPageState {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let custom_sites = Vec::new();
        let ip_provider = IpProviderSettings::default();

        let probe_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr(Lang::En, "test.probe.placeholder"))
        });
        #[cfg_attr(test, allow(unused_mut))]
        let mut state = Self {
            active_tab: TestTab::Overview,
            site_filter: SiteFilter::All,
            ip_provider,
            custom_sites,
            site_results: HashMap::new(),
            local_network: None,
            selected_local_interface: None,
            local_network_loading: false,
            direct_outbound: None,
            proxy_outbound: None,
            multi_sources: Vec::new(),
            direct_probing: false,
            proxy_probing: false,
            multi_probing: false,
            in_flight_multi_sources: HashSet::new(),
            batch_sites_probing: false,
            in_flight_sites: HashSet::new(),
            hovered_multi_source: None,
            hovered_site_id: None,
            probe_input,
            route_probe_result: None,
            route_probing: false,
            has_initial_probed: false,
            auto_probe_on_enter: !cfg!(test),
            cache_updated_at_ms: None,
            cache_fingerprint: None,
            revalidating_in_background: false,
            awaiting_daemon_cache: false,
            cache_checked: false,
            local_network_gen: 0,
            bulk_gen: 0,
            ip_probe_gen: 0,
            multi_source_gen: HashMap::new(),
            site_gen: HashMap::new(),
            route_gen: 0,
            synced_profile: None,
            synced_mode: None,
            synced_proxy_selections: Vec::new(),
            synced_rules_revision: 0,
            synced_topology_revision: 0,
            site_routes: Default::default(),
            synced_cache_revision: 0,
            synced_config_revision: 0,
            synced_proxy_url: None,
            synced_once: false,
            last_seen_page: None,
            in_flight_bulk_fingerprint: None,
            in_flight_ip_fingerprint: None,
            local_network_task: None,
            probe_tasks: Vec::new(),
            ip_probe_tasks: Vec::new(),
            single_multi_source_tasks: HashMap::new(),
            single_site_tasks: HashMap::new(),
            route_probe_task: None,
        };
        #[cfg(not(test))]
        state.start_local_network_probe(cx);
        state
    }

    pub(crate) fn local_network_gen(&self) -> u64 {
        self.local_network_gen
    }

    pub fn start_local_network_probe(&mut self, cx: &mut Context<Self>) {
        self.local_network_gen = self.local_network_gen.wrapping_add(1);
        let expected_gen = self.local_network_gen;
        self.local_network_loading = true;
        self.local_network_task = Some(cx.spawn(async move |this, cx| {
            let snapshot = cx
                .background_executor()
                .spawn(async move { crate::network_test::collect_local_network_info() })
                .await;
            let _ = this.update(cx, |state, cx| {
                if state.apply_local_network_snapshot(expected_gen, snapshot) {
                    cx.notify();
                }
            });
        }));
    }

    pub(crate) fn apply_local_network_snapshot(
        &mut self,
        expected_gen: u64,
        snapshot: LocalNetworkSnapshot,
    ) -> bool {
        if self.local_network_gen != expected_gen {
            return false;
        }
        if let Some(selected) = self.selected_local_interface.as_deref()
            && !snapshot.interfaces.is_empty()
            && !snapshot
                .interfaces
                .iter()
                .any(|iface| iface.name == selected)
        {
            self.selected_local_interface = None;
        }
        self.local_network = Some(snapshot);
        self.local_network_loading = false;
        self.local_network_task = None;
        true
    }

    pub fn should_auto_probe_on_enter(&self) -> bool {
        self.auto_probe_on_enter
            && !self.has_initial_probed
            && !self.is_probing_all()
            && !self.awaiting_daemon_cache
    }

    pub(crate) fn hydrate_from_cache(&mut self, snapshot: &NetworkTestCacheSnapshot) {
        let has_direct = snapshot.direct.ipv4.is_some()
            || snapshot.direct.ipv6.is_some()
            || snapshot.direct.error.is_some();
        let has_proxy = snapshot.proxy.ipv4.is_some()
            || snapshot.proxy.ipv6.is_some()
            || snapshot.proxy.error.is_some();
        self.direct_outbound = has_direct.then(|| snapshot.direct.clone());
        self.proxy_outbound = has_proxy.then(|| snapshot.proxy.clone());
        self.multi_sources = snapshot.multi_source.clone();
        self.site_results.clear();
        for site_res in &snapshot.sites {
            self.site_results
                .insert(site_res.site_id.clone(), site_res.clone());
        }
        self.cache_updated_at_ms = Some(snapshot.updated_at_ms);
        self.cache_fingerprint = Some(snapshot.fingerprint.clone());
    }

    pub(crate) fn build_cache_snapshot(
        &self,
        fingerprint: NetworkTestCacheFingerprint,
        updated_at_ms: i64,
    ) -> NetworkTestCacheSnapshot {
        let mut sites = Vec::new();
        for site in self.all_sites() {
            if let Some(res) = self.site_results.get(&site.id) {
                sites.push(res.clone());
            }
        }
        NetworkTestCacheSnapshot {
            fingerprint,
            updated_at_ms,
            direct: self.direct_outbound.clone().unwrap_or_default(),
            proxy: self.proxy_outbound.clone().unwrap_or_default(),
            multi_source: self.multi_sources.clone(),
            sites,
        }
    }

    pub(crate) fn apply_daemon_cache_snapshot(
        &mut self,
        cached: Option<&NetworkTestCacheSnapshot>,
        live_fingerprint: NetworkTestCacheFingerprint,
        now_ms: i64,
        ui_state: &UiState,
        main_view: WeakEntity<MainView>,
        cx: &mut Context<Self>,
    ) -> NetworkTestCacheFreshness {
        self.awaiting_daemon_cache = false;
        self.cache_checked = true;
        let freshness = NetworkTestCacheSnapshot::evaluate_freshness(
            cached,
            &live_fingerprint,
            now_ms,
            NETWORK_TEST_CACHE_TTL_MS,
        );
        match freshness {
            NetworkTestCacheFreshness::Fresh { .. } => {
                if let Some(snap) = cached {
                    self.hydrate_from_cache(snap);
                }
                self.has_initial_probed = true;
                self.revalidating_in_background = false;
                cx.notify();
            }
            NetworkTestCacheFreshness::StaleWhileRevalidate { .. } => {
                if let Some(snap) = cached {
                    self.hydrate_from_cache(snap);
                }
                self.has_initial_probed = true;
                self.revalidating_in_background = true;
                self.start_full_probe(
                    TestProbeContext::from(ui_state),
                    live_fingerprint,
                    main_view,
                    true,
                    cx,
                );
            }
            NetworkTestCacheFreshness::Empty => {
                self.revalidating_in_background = false;
                self.start_full_probe(
                    TestProbeContext::from(ui_state),
                    live_fingerprint,
                    main_view,
                    false,
                    cx,
                );
            }
        }
        freshness
    }

    fn maybe_commit_full_probe_cache(
        &mut self,
        expected_bulk_gen: u64,
        main_view: &WeakEntity<MainView>,
        cx: &mut Context<Self>,
    ) {
        if self.bulk_gen != expected_bulk_gen || self.is_probing_all() {
            return;
        }
        let Some(fingerprint) = self.in_flight_bulk_fingerprint.take() else {
            return;
        };
        let now_ms = current_unix_ms();
        let snapshot = self.build_cache_snapshot(fingerprint.clone(), now_ms);
        self.cache_updated_at_ms = Some(now_ms);
        self.cache_fingerprint = Some(fingerprint);
        self.revalidating_in_background = false;
        if let Some(view) = main_view.upgrade() {
            let boxed = Box::new(snapshot);
            cx.defer(move |cx| {
                view.update(cx, |view, cx| {
                    view.dispatch(UiAction::SaveNetworkTestCache(boxed), cx);
                });
            });
        }
    }

    fn maybe_commit_ip_probe_cache(
        &mut self,
        expected_ip_gen: u64,
        main_view: &WeakEntity<MainView>,
        cx: &mut Context<Self>,
    ) {
        if self.ip_probe_gen != expected_ip_gen
            || self.direct_probing
            || self.proxy_probing
            || self.is_probing_all()
            || !self.has_initial_probed
        {
            return;
        }
        let Some(fingerprint) = self.in_flight_ip_fingerprint.take() else {
            return;
        };
        let now_ms = current_unix_ms();
        let snapshot = self.build_cache_snapshot(fingerprint.clone(), now_ms);
        self.cache_updated_at_ms = Some(now_ms);
        self.cache_fingerprint = Some(fingerprint);
        if let Some(view) = main_view.upgrade() {
            let boxed = Box::new(snapshot);
            cx.defer(move |cx| {
                view.update(cx, |view, cx| {
                    view.dispatch(UiAction::SaveNetworkTestCache(boxed), cx);
                });
            });
        }
    }

    pub fn is_probing_all(&self) -> bool {
        self.direct_probing || self.proxy_probing || self.multi_probing || self.batch_sites_probing
    }

    pub fn all_sites(&self) -> Vec<NetworkTestSite> {
        merged_network_test_sites(&self.custom_sites)
    }

    pub(crate) fn next_multi_source_gen(&mut self, source_name: &str) -> u64 {
        let entry = self
            .multi_source_gen
            .entry(source_name.to_owned())
            .or_insert(0);
        *entry = entry.wrapping_add(1);
        *entry
    }

    pub(crate) fn apply_multi_source_if_current(
        &mut self,
        probe: MultiSourceProbe,
        expected_gen: u64,
    ) -> bool {
        if self.multi_source_gen.get(&probe.name).copied() != Some(expected_gen) {
            return false;
        }
        self.in_flight_multi_sources.remove(&probe.name);
        let mut by_name: HashMap<String, MultiSourceProbe> = self
            .multi_sources
            .drain(..)
            .map(|item| (item.name.clone(), item))
            .collect();
        by_name.insert(probe.name.clone(), probe);
        let mut ordered = Vec::with_capacity(MULTI_SOURCE_NAMES.len());
        for &name in &MULTI_SOURCE_NAMES {
            if let Some(item) = by_name.remove(name) {
                ordered.push(item);
            } else {
                ordered.push(MultiSourceProbe {
                    name: name.into(),
                    route_tag: String::new(),
                    ..MultiSourceProbe::default()
                });
            }
        }
        ordered.extend(by_name.into_values());
        self.multi_sources = ordered;
        true
    }

    pub(crate) fn next_site_gen(&mut self, site_id: &str) -> u64 {
        let entry = self.site_gen.entry(site_id.to_owned()).or_insert(0);
        *entry = entry.wrapping_add(1);
        *entry
    }

    pub(crate) fn apply_site_sample_if_current(
        &mut self,
        sample: SingleSiteProbeSample,
        expected_site_gen: u64,
    ) -> bool {
        if self.site_gen.get(&sample.site_id).copied() != Some(expected_site_gen) {
            return false;
        }
        self.in_flight_sites.remove(&sample.site_id);
        let entry = self
            .site_results
            .entry(sample.site_id.clone())
            .or_insert_with(|| SiteProbeResult::new(sample.site_id));
        entry.record_probe(
            sample.latency_ms,
            sample.ok,
            sample.error,
            sample.route_kind,
            sample.route_label,
        );
        true
    }

    pub(crate) fn finish_bulk_batch_if_current(
        &mut self,
        bulk_gen: u64,
        batch_site_gens: &[(String, u64)],
    ) -> bool {
        if self.bulk_gen != bulk_gen {
            return false;
        }
        for (site_id, expected_gen) in batch_site_gens {
            if self.site_gen.get(site_id).copied() == Some(*expected_gen) {
                self.in_flight_sites.remove(site_id);
            }
        }
        self.batch_sites_probing = false;
        true
    }

    pub(crate) fn invalidate_in_flight_probes(&mut self) {
        self.bulk_gen = self.bulk_gen.wrapping_add(1);
        self.ip_probe_gen = self.ip_probe_gen.wrapping_add(1);
        self.route_gen = self.route_gen.wrapping_add(1);
        let mut ids: HashSet<String> = self.all_sites().into_iter().map(|site| site.id).collect();
        ids.extend(self.site_gen.keys().cloned());
        ids.extend(self.in_flight_sites.iter().cloned());
        for id in ids {
            self.next_site_gen(&id);
        }
        let mut multi_names: HashSet<String> = MULTI_SOURCE_NAMES
            .iter()
            .map(|&name| name.to_owned())
            .collect();
        multi_names.extend(self.multi_source_gen.keys().cloned());
        multi_names.extend(self.in_flight_multi_sources.iter().cloned());
        for name in multi_names {
            self.next_multi_source_gen(&name);
        }
        self.probe_tasks.clear();
        self.ip_probe_tasks.clear();
        self.single_multi_source_tasks.clear();
        self.single_site_tasks.clear();
        self.route_probe_task = None;
        self.direct_probing = false;
        self.proxy_probing = false;
        self.multi_probing = false;
        self.in_flight_multi_sources.clear();
        self.batch_sites_probing = false;
        self.route_probing = false;
        self.revalidating_in_background = false;
        self.in_flight_bulk_fingerprint = None;
        self.in_flight_ip_fingerprint = None;
        self.in_flight_sites.clear();
    }

    fn refresh_route_labels(&mut self, state: &UiState) {
        if !self.site_results.is_empty() {
            for site in self.all_sites() {
                if let Some(entry) = self.site_results.get_mut(&site.id) {
                    (entry.route_kind, entry.route_label) =
                        self.site_routes.get_mut().route(state, &site.url);
                }
            }
        }
        for source in &mut self.multi_sources {
            let target = match source.name.as_str() {
                "Cloudflare" => "www.cloudflare.com",
                "IPinfo.io" => "ipinfo.io",
                "ip.sb" => "api.ip.sb",
                "DNS" => "cloudflare-dns.com",
                _ => continue,
            };
            let resolved = classify_route(&state.rules, &state.proxies, state.mode, target);
            source.route_tag = resolved
                .route_kind
                .multi_source_tag()
                .unwrap_or_default()
                .to_owned();
        }
    }

    pub fn sync_with_ui_state(
        &mut self,
        ui_state: &UiState,
        main_view: WeakEntity<MainView>,
        cx: &mut Context<Self>,
    ) {
        let proxy_url = resolve_local_proxy_url(ui_state.runtime_settings.as_ref());
        let entered_test_page =
            self.last_seen_page != Some(Page::Test) && ui_state.page == Page::Test;
        self.last_seen_page = Some(ui_state.page);

        let mut changed = false;
        if self.synced_config_revision != ui_state.network_test_config_revision {
            self.synced_config_revision = ui_state.network_test_config_revision;
            if self.custom_sites != ui_state.network_test_sites {
                let valid_ids: HashSet<&str> = ui_state
                    .network_test_sites
                    .iter()
                    .map(|site| site.id.as_str())
                    .collect();
                let builtin_ids: HashSet<String> = builtin_network_test_sites()
                    .into_iter()
                    .map(|site| site.id)
                    .collect();
                self.site_results
                    .retain(|id, _| builtin_ids.contains(id) || valid_ids.contains(id.as_str()));
                self.custom_sites = ui_state.network_test_sites.clone();
                self.site_routes.get_mut().by_url.clear();
                changed = true;
            }
            if self.ip_provider != ui_state.ip_provider_settings {
                self.ip_provider = ui_state.ip_provider_settings.clone();
                changed = true;
            }
        }
        let topology_changed =
            !self.synced_once || self.synced_topology_revision != ui_state.proxy_topology_revision;
        let selection_changed = if topology_changed {
            let selections: Vec<_> = ui_state
                .proxies
                .groups
                .iter()
                .map(|group| (group.name.clone(), group.selected.clone()))
                .collect();
            let different = !self.synced_proxy_selections.is_empty()
                && !selections.is_empty()
                && self.synced_proxy_selections != selections;
            self.synced_proxy_selections = selections;
            self.synced_topology_revision = ui_state.proxy_topology_revision;
            different
        } else {
            false
        };
        let profile_changed = self.synced_profile != ui_state.selected_profile;
        let mode_changed = self.synced_mode != ui_state.mode;
        if selection_changed
            || (profile_changed && self.synced_profile.is_some())
            || (mode_changed && self.synced_mode.is_some())
            || (self.synced_proxy_url.is_some() && self.synced_proxy_url != proxy_url)
        {
            self.invalidate_in_flight_probes();
            changed = true;
        }
        self.synced_proxy_url = proxy_url;
        if topology_changed
            || profile_changed
            || mode_changed
            || self.synced_rules_revision != ui_state.rules_revision
        {
            changed |= self.synced_once;
            self.synced_once = true;
            self.synced_profile = ui_state.selected_profile.clone();
            self.synced_mode = ui_state.mode;
            self.synced_rules_revision = ui_state.rules_revision;
            if profile_changed {
                self.site_routes.get_mut().by_url.clear();
            }
            self.refresh_route_labels(ui_state);
        }

        if self.synced_cache_revision != ui_state.network_test_cache_revision {
            self.synced_cache_revision = ui_state.network_test_cache_revision;
            if self.awaiting_daemon_cache {
                let live_fp = build_live_cache_fingerprint(ui_state, &self.ip_provider);
                let cached = ui_state
                    .network_test_cache
                    .as_ref()
                    .and_then(|opt| opt.as_ref());
                self.apply_daemon_cache_snapshot(
                    cached,
                    live_fp,
                    current_unix_ms(),
                    ui_state,
                    main_view,
                    cx,
                );
                return;
            }
        }

        if entered_test_page && self.auto_probe_on_enter {
            self.start_local_network_probe(cx);
        }

        if entered_test_page
            && self.auto_probe_on_enter
            && self.has_initial_probed
            && !self.is_probing_all()
            && !self.awaiting_daemon_cache
        {
            let live_fp = build_live_cache_fingerprint(ui_state, &self.ip_provider);
            let cached_local = self
                .cache_updated_at_ms
                .zip(self.cache_fingerprint.clone())
                .map(|(updated_at_ms, fingerprint)| {
                    self.build_cache_snapshot(fingerprint, updated_at_ms)
                });
            let freshness = NetworkTestCacheSnapshot::evaluate_freshness(
                cached_local.as_ref(),
                &live_fp,
                current_unix_ms(),
                NETWORK_TEST_CACHE_TTL_MS,
            );
            if !matches!(freshness, NetworkTestCacheFreshness::Fresh { .. }) {
                let silent = matches!(
                    freshness,
                    NetworkTestCacheFreshness::StaleWhileRevalidate { .. }
                );
                self.revalidating_in_background = silent;
                self.start_full_probe(
                    TestProbeContext::from(ui_state),
                    live_fp,
                    main_view,
                    silent,
                    cx,
                );
                return;
            }
        }

        if changed {
            cx.notify();
        }
    }

    pub fn start_full_probe(
        &mut self,
        probe_ctx: TestProbeContext,
        fingerprint: NetworkTestCacheFingerprint,
        main_view: WeakEntity<MainView>,
        silent_background: bool,
        cx: &mut Context<Self>,
    ) {
        if self.is_probing_all() {
            return;
        }
        let TestProbeContext {
            proxy_url,
            core_running,
            rules,
            proxies,
            mode,
        } = probe_ctx;
        self.has_initial_probed = true;
        self.revalidating_in_background = silent_background;
        self.in_flight_bulk_fingerprint = Some(fingerprint);
        self.in_flight_ip_fingerprint = None;
        self.bulk_gen = self.bulk_gen.wrapping_add(1);
        let bulk_gen = self.bulk_gen;
        self.ip_probe_gen = self.ip_probe_gen.wrapping_add(1);
        let ip_gen = self.ip_probe_gen;
        let provider = self.ip_provider.clone();
        let mut multi_names: HashSet<String> = MULTI_SOURCE_NAMES
            .iter()
            .map(|&name| name.to_owned())
            .collect();
        multi_names.extend(self.multi_source_gen.keys().cloned());
        multi_names.extend(self.in_flight_multi_sources.iter().cloned());
        for name in multi_names {
            self.next_multi_source_gen(&name);
        }
        self.probe_tasks.clear();
        self.ip_probe_tasks.clear();
        self.single_multi_source_tasks.clear();
        self.in_flight_multi_sources.clear();
        self.single_site_tasks.clear();
        self.in_flight_sites.clear();
        self.start_local_network_probe(cx);
        self.direct_probing = true;
        self.proxy_probing = true;
        self.multi_probing = true;
        self.batch_sites_probing = true;

        let sites = self.all_sites();
        let mut batch_site_gens = Vec::with_capacity(sites.len());
        let mut batch_site_gen_map = HashMap::with_capacity(sites.len());
        for site in &sites {
            let expected_gen = self.next_site_gen(&site.id);
            batch_site_gens.push((site.id.clone(), expected_gen));
            batch_site_gen_map.insert(site.id.clone(), expected_gen);
            self.in_flight_sites.insert(site.id.clone());
        }
        cx.notify();

        let direct_provider = provider.clone();
        let main_view_for_direct = main_view.clone();
        let direct_task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    crate::network_test::probe_direct_outbound_with_provider(&direct_provider)
                })
                .await;
            let _ = this.update(cx, |state, cx| {
                if state.bulk_gen != bulk_gen || state.ip_probe_gen != ip_gen {
                    return;
                }
                state.direct_outbound = Some(result);
                state.direct_probing = false;
                state.maybe_commit_full_probe_cache(bulk_gen, &main_view_for_direct, cx);
                cx.notify();
            });
        });

        let proxy_url_for_ip = proxy_url.clone();
        let proxy_provider = provider;
        let main_view_for_proxy = main_view.clone();
        let proxy_task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    crate::network_test::probe_proxy_outbound_with_provider(
                        proxy_url_for_ip.as_deref(),
                        core_running,
                        &proxy_provider,
                    )
                })
                .await;
            let _ = this.update(cx, |state, cx| {
                if state.bulk_gen != bulk_gen || state.ip_probe_gen != ip_gen {
                    return;
                }
                state.proxy_outbound = Some(result);
                state.proxy_probing = false;
                state.maybe_commit_full_probe_cache(bulk_gen, &main_view_for_proxy, cx);
                cx.notify();
            });
        });

        let proxy_url_for_multi = proxy_url.clone();
        let rules_for_multi = rules.clone();
        let proxies_for_multi = Arc::clone(&proxies);
        let main_view_for_multi = main_view.clone();
        let multi_task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    crate::network_test::probe_multi_source(
                        proxy_url_for_multi.as_deref(),
                        core_running,
                        &rules_for_multi,
                        &proxies_for_multi,
                        mode,
                    )
                })
                .await;
            let _ = this.update(cx, |state, cx| {
                if state.bulk_gen != bulk_gen {
                    return;
                }
                state.multi_sources = result;
                state.multi_probing = false;
                state.maybe_commit_full_probe_cache(bulk_gen, &main_view_for_multi, cx);
                cx.notify();
            });
        });

        let sites_task = cx.spawn(async move |this, cx| {
            let (sender, mut receiver) =
                futures::channel::mpsc::unbounded::<SingleSiteProbeSample>();
            let bg = cx.background_executor().spawn(async move {
                crate::network_test::probe_sites_batch_with_callback(
                    &sites,
                    proxy_url.as_deref(),
                    core_running,
                    &rules,
                    &proxies,
                    mode,
                    move |sample| {
                        let _ = sender.unbounded_send(sample);
                    },
                );
            });
            while let Some(sample) = receiver.next().await {
                let Some(expected_gen) = batch_site_gen_map.get(&sample.site_id).copied() else {
                    continue;
                };
                let _ = this.update(cx, |state, cx| {
                    if state.bulk_gen != bulk_gen {
                        return;
                    }
                    if state.apply_site_sample_if_current(sample, expected_gen) {
                        cx.notify();
                    }
                });
            }
            bg.await;
            let _ = this.update(cx, |state, cx| {
                if state.finish_bulk_batch_if_current(bulk_gen, &batch_site_gens) {
                    state.maybe_commit_full_probe_cache(bulk_gen, &main_view, cx);
                    cx.notify();
                }
            });
        });

        self.ip_probe_tasks = vec![direct_task, proxy_task];
        self.probe_tasks = vec![multi_task, sites_task];
    }

    pub fn start_outbound_ip_probe(
        &mut self,
        probe_ctx: TestProbeContext,
        fingerprint: NetworkTestCacheFingerprint,
        main_view: WeakEntity<MainView>,
        cx: &mut Context<Self>,
    ) {
        let TestProbeContext {
            proxy_url,
            core_running,
            ..
        } = probe_ctx;
        self.ip_probe_gen = self.ip_probe_gen.wrapping_add(1);
        let ip_gen = self.ip_probe_gen;
        self.in_flight_ip_fingerprint = Some(fingerprint);
        let provider = self.ip_provider.clone();
        self.ip_probe_tasks.clear();
        self.direct_outbound = None;
        self.proxy_outbound = None;
        self.direct_probing = true;
        self.proxy_probing = true;
        cx.notify();

        let direct_provider = provider.clone();
        let main_view_for_direct = main_view.clone();
        let direct_task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    crate::network_test::probe_direct_outbound_with_provider(&direct_provider)
                })
                .await;
            let _ = this.update(cx, |state, cx| {
                if state.ip_probe_gen != ip_gen {
                    return;
                }
                state.direct_outbound = Some(result);
                state.direct_probing = false;
                state.maybe_commit_ip_probe_cache(ip_gen, &main_view_for_direct, cx);
                cx.notify();
            });
        });

        let proxy_provider = provider;
        let proxy_task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    crate::network_test::probe_proxy_outbound_with_provider(
                        proxy_url.as_deref(),
                        core_running,
                        &proxy_provider,
                    )
                })
                .await;
            let _ = this.update(cx, |state, cx| {
                if state.ip_probe_gen != ip_gen {
                    return;
                }
                state.proxy_outbound = Some(result);
                state.proxy_probing = false;
                state.maybe_commit_ip_probe_cache(ip_gen, &main_view, cx);
                cx.notify();
            });
        });

        self.ip_probe_tasks = vec![direct_task, proxy_task];
    }

    pub fn start_single_multi_source_probe(
        &mut self,
        source_name: String,
        probe_ctx: TestProbeContext,
        cx: &mut Context<Self>,
    ) {
        if self.multi_probing || self.in_flight_multi_sources.contains(&source_name) {
            return;
        }
        let TestProbeContext {
            proxy_url,
            core_running,
            rules,
            proxies,
            mode,
        } = probe_ctx;
        let expected_gen = self.next_multi_source_gen(&source_name);
        self.in_flight_multi_sources.insert(source_name.clone());
        let name_for_task = source_name.clone();
        let name_for_cleanup = source_name.clone();
        cx.notify();

        let task = cx.spawn(async move |this, cx| {
            let probe = cx
                .background_executor()
                .spawn(async move {
                    crate::network_test::probe_single_multi_source(
                        &name_for_task,
                        proxy_url.as_deref(),
                        core_running,
                        &rules,
                        &proxies,
                        mode,
                    )
                })
                .await;
            let _ = this.update(cx, |state, cx| {
                if state.apply_multi_source_if_current(probe, expected_gen) {
                    state.single_multi_source_tasks.remove(&name_for_cleanup);
                    cx.notify();
                }
            });
        });
        self.single_multi_source_tasks.insert(source_name, task);
    }

    pub fn start_single_site_probe(
        &mut self,
        site: NetworkTestSite,
        probe_ctx: TestProbeContext,
        cx: &mut Context<Self>,
    ) {
        if self.in_flight_sites.contains(&site.id) {
            return;
        }
        let TestProbeContext {
            proxy_url,
            core_running,
            rules,
            proxies,
            mode,
        } = probe_ctx;
        let site_id = site.id.clone();
        let site_id_for_cleanup = site_id.clone();
        let expected_site_gen = self.next_site_gen(&site_id);
        self.in_flight_sites.insert(site_id.clone());
        cx.notify();

        let task = cx.spawn(async move |this, cx| {
            let sample = cx
                .background_executor()
                .spawn(async move {
                    crate::network_test::probe_site(
                        &site,
                        proxy_url.as_deref(),
                        core_running,
                        &rules,
                        &proxies,
                        mode,
                    )
                })
                .await;
            let _ = this.update(cx, |state, cx| {
                if state.apply_site_sample_if_current(sample, expected_site_gen) {
                    state.single_site_tasks.remove(&site_id_for_cleanup);
                    cx.notify();
                }
            });
        });
        self.single_site_tasks.insert(site_id, task);
    }

    pub fn start_route_probe(
        &mut self,
        raw_target: String,
        probe_ctx: TestProbeContext,
        main_view: WeakEntity<MainView>,
        cx: &mut Context<Self>,
    ) {
        if self.route_probing || raw_target.trim().is_empty() {
            return;
        }
        let TestProbeContext {
            proxy_url,
            core_running,
            rules,
            proxies,
            mode,
        } = probe_ctx;
        self.route_gen = self.route_gen.wrapping_add(1);
        let route_gen = self.route_gen;
        self.route_probing = true;
        cx.notify();

        self.route_probe_task = Some(cx.spawn(async move |this, cx| {
            let mut result = cx
                .background_executor()
                .spawn(async move {
                    crate::network_test::probe_route(
                        &raw_target,
                        proxy_url.as_deref(),
                        core_running,
                        &rules,
                        &proxies,
                        mode,
                    )
                })
                .await;
            let _ = this.update(cx, |state, cx| {
                if state.route_gen != route_gen {
                    return;
                }
                if result.status_code.is_some()
                    && !result.has_deterministic_chain()
                    && let Some(view_entity) = main_view.upgrade()
                {
                    let (connections, latest_proxies) = {
                        let view = view_entity.read(cx);
                        (
                            collect_known_connections(view, cx),
                            Arc::clone(&view.state.proxies),
                        )
                    };
                    result.enrich_from_connections(&connections, &latest_proxies, None);
                }
                state.route_probe_result = Some(result);
                state.route_probing = false;
                state.route_probe_task = None;
                cx.notify();
            });
        }));
    }
}

fn collect_known_connections(view: &MainView, cx: &App) -> Vec<Connection> {
    let active_len = view
        .state
        .connections
        .as_ref()
        .map_or(0, |snap| snap.connections.len());
    let closed_table = &view.connections_table.read(cx).delegate().closed;
    let mut connections =
        Vec::with_capacity(active_len + view.state.closed_connections.len() + closed_table.len());
    if let Some(snapshot) = view.state.connections.as_ref() {
        connections.extend(snapshot.connections.iter().cloned());
    }
    for entry in &view.state.closed_connections {
        connections.push(entry.connection.clone());
    }
    for entry in closed_table {
        connections.push(entry.connection.clone());
    }
    connections
}

fn current_unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

pub(crate) fn build_live_cache_fingerprint(
    ui_state: &UiState,
    ip_provider: &IpProviderSettings,
) -> NetworkTestCacheFingerprint {
    let profile_id = ui_state
        .selected_profile
        .as_ref()
        .map(|id| id.as_str().to_owned());
    let primary_node = active_proxy_node_label(&ui_state.proxies, ui_state.mode);
    let network_key = ui_state
        .application_settings
        .as_ref()
        .map(|snap| snap.network_scene_status.context.display_label())
        .unwrap_or_default();
    NetworkTestCacheFingerprint::build(
        profile_id.as_deref(),
        ui_state.mode,
        primary_node.as_deref(),
        &network_key,
        ip_provider,
    )
}

pub(crate) fn format_cache_age_label(updated_at_ms: i64, now_ms: i64, lang: Lang) -> String {
    let age_ms = now_ms.saturating_sub(updated_at_ms).max(0);
    let mins = age_ms / 60_000;
    if mins < 1 {
        tr(lang, "test.cache.just_now").to_owned()
    } else if mins < 60 {
        i18n::fmt(
            lang,
            "test.cache.minutes_ago",
            &[("minutes", &mins.to_string())],
        )
    } else {
        let hours = mins / 60;
        i18n::fmt(
            lang,
            "test.cache.hours_ago",
            &[("hours", &hours.to_string())],
        )
    }
}

impl MainView {
    pub(crate) fn sync_test_page(&self, cx: &mut Context<Self>) {
        let main_view = cx.entity().downgrade();
        self.test_page.update(cx, |page, cx| {
            page.sync_with_ui_state(&self.state, main_view, cx);
        });
    }

    pub(crate) fn trigger_test_page_full_probe(&mut self, cx: &mut Context<Self>) {
        self.sync_test_page(cx);
        let should_check_cache = {
            let page = self.test_page.read(cx);
            !page.cache_checked
                && !page.has_initial_probed
                && !page.awaiting_daemon_cache
                && self.state.connection_notice.is_none()
        };
        if should_check_cache {
            if let Some(cached_opt) = self.state.network_test_cache.as_ref() {
                let main_view = cx.entity().downgrade();
                self.test_page.update(cx, |page, cx| {
                    let live_fp = build_live_cache_fingerprint(&self.state, &page.ip_provider);
                    page.synced_cache_revision = self.state.network_test_cache_revision;
                    page.apply_daemon_cache_snapshot(
                        cached_opt.as_ref(),
                        live_fp,
                        current_unix_ms(),
                        &self.state,
                        main_view,
                        cx,
                    );
                });
                return;
            }
            self.test_page.update(cx, |page, cx| {
                page.awaiting_daemon_cache = true;
                cx.notify();
            });
            self.dispatch(UiAction::LoadNetworkTestCache, cx);
            return;
        }
        self.force_test_page_full_probe(cx);
    }

    pub(crate) fn force_test_page_full_probe(&mut self, cx: &mut Context<Self>) {
        self.sync_test_page(cx);
        let probe_ctx = TestProbeContext::from(&self.state);
        let main_view = cx.entity().downgrade();
        self.test_page.update(cx, |page, cx| {
            page.awaiting_daemon_cache = false;
            page.cache_checked = true;
            let live_fp = build_live_cache_fingerprint(&self.state, &page.ip_provider);
            page.start_full_probe(probe_ctx, live_fp, main_view, false, cx);
        });
    }

    pub(crate) fn trigger_test_page_outbound_ip_probe(&mut self, cx: &mut Context<Self>) {
        self.sync_test_page(cx);
        let probe_ctx = TestProbeContext::from(&self.state);
        let main_view = cx.entity().downgrade();
        self.test_page.update(cx, |page, cx| {
            let live_fp = build_live_cache_fingerprint(&self.state, &page.ip_provider);
            page.start_outbound_ip_probe(probe_ctx, live_fp, main_view, cx);
        });
    }

    pub(crate) fn open_route_probe_page(&mut self, cx: &mut Context<Self>) {
        self.test_page.update(cx, |page, cx| {
            page.active_tab = TestTab::RouteProbe;
            page.hovered_multi_source = None;
            page.hovered_site_id = None;
            cx.notify();
        });
        self.navigate(Page::Test, cx);
    }

    pub(crate) fn jump_to_route_probe_for_site(
        &mut self,
        raw_target: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = raw_target.trim();
        if target.is_empty() {
            return;
        }
        let probe_input = self.test_page.read(cx).probe_input.clone();
        probe_input.update(cx, |input, cx| {
            input.set_value(target.to_owned(), window, cx);
        });
        self.test_page.update(cx, |page, cx| {
            page.active_tab = TestTab::RouteProbe;
            page.hovered_multi_source = None;
            page.hovered_site_id = None;
            page.route_gen = page.route_gen.wrapping_add(1);
            page.route_probing = false;
            page.route_probe_task = None;
            cx.notify();
        });
        self.run_test_page_route_probe(cx);
    }

    pub(crate) fn select_ip_provider_preset(
        &mut self,
        kind: IpProviderKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if kind == IpProviderKind::Custom {
            self.open_custom_ip_provider_dialog(window, cx);
            return;
        }
        let mut next = self.test_page.read(cx).ip_provider.clone();
        if next.active == kind {
            return;
        }
        next.active = kind;
        match normalize_ip_provider_settings(&next) {
            Ok(saved) => {
                self.state.ip_provider_settings = saved.clone();
                self.test_page.update(cx, |page, cx| {
                    page.ip_provider = saved.clone();
                    cx.notify();
                });
                self.dispatch(UiAction::UpdateIpProviderSettings(saved), cx);
                self.trigger_test_page_outbound_ip_probe(cx);
            }
            Err(error) => {
                window.push_notification(Notification::error(error.message), cx);
            }
        }
    }

    pub(crate) fn open_custom_ip_provider_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang();
        let current = self.test_page.read(cx).ip_provider.custom.clone();
        let name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "test.ip_provider.modal.name_placeholder"))
                .default_value(current.name.clone())
        });
        let ipv4_url_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "test.ip_provider.modal.ipv4_url_placeholder"))
                .default_value(current.ipv4_url.clone())
        });
        let ipv6_url_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "test.ip_provider.modal.ipv6_url_placeholder"))
                .default_value(current.ipv6_url.clone())
        });
        let ip_path_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "test.ip_provider.modal.ip_path_placeholder"))
                .default_value(current.mapping.ip_path.clone())
        });
        let country_path_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "test.ip_provider.modal.country_path_placeholder"))
                .default_value(current.mapping.country_path.clone())
        });
        let region_path_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "test.ip_provider.modal.region_path_placeholder"))
                .default_value(current.mapping.region_path.clone())
        });
        let city_path_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "test.ip_provider.modal.city_path_placeholder"))
                .default_value(current.mapping.city_path.clone())
        });
        let org_path_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "test.ip_provider.modal.org_path_placeholder"))
                .default_value(current.mapping.org_path.clone())
        });
        let asn_path_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "test.ip_provider.modal.asn_path_placeholder"))
                .default_value(current.mapping.asn_path.clone())
        });
        let draft = cx.new(|_| CustomIpProviderDraft {
            name_input,
            ipv4_url_input,
            ipv6_url_input,
            format: current.format,
            ip_path_input,
            country_path_input,
            region_path_input,
            city_path_input,
            org_path_input,
            asn_path_input,
            ip_type_path: current.mapping.ip_type_path.clone(),
            error: None,
        });
        let observation = std::rc::Rc::new(cx.observe(&draft, |_, _, cx| cx.notify()));
        let view = cx.entity();
        window.open_dialog(cx, move |dialog, window, cx| {
            let _observation = &observation;
            let state = draft.read(cx);
            let name_input = state.name_input.clone();
            let ipv4_url_input = state.ipv4_url_input.clone();
            let ipv6_url_input = state.ipv6_url_input.clone();
            let format = state.format;
            let ip_path_input = state.ip_path_input.clone();
            let country_path_input = state.country_path_input.clone();
            let region_path_input = state.region_path_input.clone();
            let city_path_input = state.city_path_input.clone();
            let org_path_input = state.org_path_input.clone();
            let asn_path_input = state.asn_path_input.clone();
            let error_text = state.error.clone();
            let draft_for_format = draft.clone();

            let save = {
                let draft = draft.clone();
                let view = view.clone();
                std::rc::Rc::new(move |_window: &mut Window, cx: &mut App| -> bool {
                    let next = draft.read(cx).build_settings(cx);
                    if let Err(message) = validate_custom_ip_provider_for_ui(&next, lang) {
                        draft.update(cx, |item, cx| {
                            item.error = Some(message);
                            cx.notify();
                        });
                        return false;
                    }
                    match normalize_ip_provider_settings(&next) {
                        Ok(saved) => {
                            draft.update(cx, |item, cx| {
                                item.error = None;
                                cx.notify();
                            });
                            view.update(cx, |this, cx| {
                                this.state.ip_provider_settings = saved.clone();
                                this.test_page.update(cx, |page, cx| {
                                    page.ip_provider = saved.clone();
                                    cx.notify();
                                });
                                this.dispatch(UiAction::UpdateIpProviderSettings(saved), cx);
                                this.trigger_test_page_outbound_ip_probe(cx);
                            });
                            true
                        }
                        Err(error) => {
                            draft.update(cx, |item, cx| {
                                item.error = Some(error.message);
                                cx.notify();
                            });
                            false
                        }
                    }
                })
            };
            let save_click = save.clone();

            let format_toggle = h_flex().gap_1p5().children(
                [
                    (
                        CustomIpResponseFormat::PlainText,
                        "test-ip-provider-format-plain",
                        "test.ip_provider.modal.format_plain",
                    ),
                    (
                        CustomIpResponseFormat::Json,
                        "test-ip-provider-format-json",
                        "test.ip_provider.modal.format_json",
                    ),
                ]
                .map(|(item_format, id, key)| {
                    let draft_ref = draft_for_format.clone();
                    Button::new(id)
                        .debug_selector(move || id.into())
                        .xsmall()
                        .outline()
                        .selected(format == item_format)
                        .cursor_pointer()
                        .label(tr(lang, key))
                        .on_click(move |_, _, cx| {
                            draft_ref.update(cx, |item, cx| {
                                if item.format != item_format {
                                    item.format = item_format;
                                    item.error = None;
                                    cx.notify();
                                }
                            });
                        })
                }),
            );

            let mut body = v_flex()
                .w_full()
                .px(px(4.))
                .py(px(2.))
                .gap_3()
                .child(dialog_input_field(
                    tr(lang, "test.ip_provider.modal.name"),
                    false,
                    &name_input,
                    cx,
                ))
                .child(dialog_input_field(
                    tr(lang, "test.ip_provider.modal.ipv4_url"),
                    true,
                    &ipv4_url_input,
                    cx,
                ))
                .child(dialog_input_field(
                    tr(lang, "test.ip_provider.modal.ipv6_url"),
                    false,
                    &ipv6_url_input,
                    cx,
                ))
                .child(
                    v_flex()
                        .gap_1p5()
                        .child(
                            div()
                                .text_xs()
                                .font_medium()
                                .text_color(cx.theme().foreground)
                                .child(tr(lang, "test.ip_provider.modal.format")),
                        )
                        .child(format_toggle)
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(cx.theme().muted_foreground)
                                .child(if format == CustomIpResponseFormat::Json {
                                    tr(lang, "test.ip_provider.modal.json_hint")
                                } else {
                                    tr(lang, "test.ip_provider.modal.plain_hint")
                                }),
                        ),
                );

            if format == CustomIpResponseFormat::Json {
                body = body
                    .child(dialog_input_field(
                        tr(lang, "test.ip_provider.modal.ip_path"),
                        true,
                        &ip_path_input,
                        cx,
                    ))
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .child(div().flex_1().min_w_0().child(dialog_input_field(
                                tr(lang, "test.ip_provider.modal.country_path"),
                                false,
                                &country_path_input,
                                cx,
                            )))
                            .child(div().flex_1().min_w_0().child(dialog_input_field(
                                tr(lang, "test.ip_provider.modal.region_path"),
                                false,
                                &region_path_input,
                                cx,
                            ))),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .child(div().flex_1().min_w_0().child(dialog_input_field(
                                tr(lang, "test.ip_provider.modal.city_path"),
                                false,
                                &city_path_input,
                                cx,
                            )))
                            .child(div().flex_1().min_w_0().child(dialog_input_field(
                                tr(lang, "test.ip_provider.modal.asn_path"),
                                false,
                                &asn_path_input,
                                cx,
                            ))),
                    )
                    .child(dialog_input_field(
                        tr(lang, "test.ip_provider.modal.org_path"),
                        false,
                        &org_path_input,
                        cx,
                    ));
            }

            if let Some(message) = error_text {
                body = body.child(
                    div()
                        .debug_selector(|| "test-ip-provider-error".into())
                        .w_full()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(6.))
                        .bg(cx.theme().danger.opacity(0.1))
                        .border_1()
                        .border_color(cx.theme().danger.opacity(0.4))
                        .text_xs()
                        .text_color(cx.theme().danger)
                        .child(message),
                );
            }

            dialog
                .title(tr(lang, "test.ip_provider.modal.title"))
                .width(rems(32.).to_pixels(window.rem_size()))
                .child(
                    div()
                        .id("test-ip-provider-dialog-body")
                        .max_h(px(480.))
                        .overflow_y_scrollbar()
                        .child(body),
                )
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("test-ip-provider-cancel")
                                .debug_selector(|| "test-ip-provider-cancel".into())
                                .small()
                                .outline()
                                .cursor_pointer()
                                .label(tr(lang, "common.cancel"))
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("test-ip-provider-save")
                                .debug_selector(|| "test-ip-provider-save".into())
                                .small()
                                .primary()
                                .cursor_pointer()
                                .label(tr(lang, "test.ip_provider.modal.save_retest"))
                                .on_click(move |_, window, cx| {
                                    if save_click(window, cx) {
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                )
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(tr(lang, "test.ip_provider.modal.save_retest"))
                        .cancel_text(tr(lang, "common.cancel"))
                        .show_cancel(true),
                )
                .on_ok(move |_, window, cx| save(window, cx))
        });
    }

    pub(crate) fn trigger_test_page_single_multi_source(
        &mut self,
        source_name: String,
        cx: &mut Context<Self>,
    ) {
        self.sync_test_page(cx);
        let probe_ctx = TestProbeContext::from(&self.state);
        self.test_page.update(cx, |page, cx| {
            page.start_single_multi_source_probe(source_name, probe_ctx, cx);
        });
    }

    pub(crate) fn trigger_test_page_single_site(
        &mut self,
        site: NetworkTestSite,
        cx: &mut Context<Self>,
    ) {
        self.sync_test_page(cx);
        let probe_ctx = TestProbeContext::from(&self.state);
        self.test_page.update(cx, |page, cx| {
            page.start_single_site_probe(site, probe_ctx, cx);
        });
    }

    pub(crate) fn run_test_page_route_probe(&mut self, cx: &mut Context<Self>) {
        let raw_target = self
            .test_page
            .read(cx)
            .probe_input
            .read(cx)
            .value()
            .trim()
            .to_owned();
        if raw_target.is_empty() {
            return;
        }
        self.sync_test_page(cx);
        let probe_ctx = TestProbeContext::from(&self.state);
        let main_view = cx.entity().downgrade();
        self.test_page.update(cx, |page, cx| {
            page.start_route_probe(raw_target, probe_ctx, main_view, cx);
        });
    }

    pub(crate) fn remove_custom_test_site(
        &mut self,
        site_id: String,
        site_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang();
        let mut remaining = self.test_page.read(cx).custom_sites.clone();
        let original_len = remaining.len();
        remaining.retain(|site| site.id != site_id);
        if remaining.len() == original_len {
            window.push_notification(Notification::error("custom test site not found"), cx);
            return;
        }
        self.state.network_test_sites = remaining.clone();
        self.test_page.update(cx, |page, cx| {
            page.custom_sites = remaining;
            page.site_routes.get_mut().by_url.clear();
            page.site_results.remove(&site_id);
            page.in_flight_sites.remove(&site_id);
            page.site_gen.remove(&site_id);
            page.single_site_tasks.remove(&site_id);
            if page.hovered_site_id.as_deref() == Some(site_id.as_str()) {
                page.hovered_site_id = None;
            }
            cx.notify();
        });
        self.dispatch(UiAction::RemoveCustomTestSite { site_id }, cx);
        window.push_notification(
            Notification::success(i18n::fmt(
                lang,
                "test.sites.removed",
                &[("name", &site_name)],
            )),
            cx,
        );
    }

    pub(crate) fn open_add_test_site_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang();
        let existing_count = self.test_page.read(cx).custom_sites.len();
        if existing_count >= MAX_CUSTOM_TEST_SITES {
            window.push_notification(
                Notification::error(i18n::fmt(
                    lang,
                    "test.modal.limit_reached",
                    &[("max", &MAX_CUSTOM_TEST_SITES.to_string())],
                )),
                cx,
            );
            return;
        }
        let name_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr(lang, "test.modal.name_placeholder"))
        });
        let url_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr(lang, "test.modal.url_placeholder"))
        });
        let view = cx.entity();
        window.open_dialog(cx, move |dialog, window, _| {
            let save = {
                let name_input = name_input.clone();
                let url_input = url_input.clone();
                let view = view.clone();
                std::rc::Rc::new(move |window: &mut Window, cx: &mut App| -> bool {
                    let name = name_input.read(cx).value().trim().to_owned();
                    let url = url_input.read(cx).value().trim().to_owned();
                    if name.is_empty()
                        || name.chars().count() > crate::domain::MAX_SITE_NAME_CHARS
                        || name.len() > MAX_SITE_NAME_BYTES
                        || name.chars().any(char::is_control)
                    {
                        window.push_notification(
                            Notification::error(tr(lang, "test.modal.invalid_name")),
                            cx,
                        );
                        return false;
                    }
                    let Ok((clean_name, clean_url)) = validate_custom_site_input(&name, &url)
                    else {
                        window.push_notification(
                            Notification::error(tr(lang, "test.modal.invalid_url")),
                            cx,
                        );
                        return false;
                    };
                    let mut updated_list = view.read(cx).test_page.read(cx).custom_sites.clone();
                    if updated_list.len() >= MAX_CUSTOM_TEST_SITES {
                        window.push_notification(
                            Notification::error(i18n::fmt(
                                lang,
                                "test.modal.limit_reached",
                                &[("max", &MAX_CUSTOM_TEST_SITES.to_string())],
                            )),
                            cx,
                        );
                        return false;
                    }
                    let added = NetworkTestSite {
                        id: next_custom_site_id(&updated_list),
                        name: clean_name.clone(),
                        url: clean_url.clone(),
                        custom: true,
                    };
                    updated_list.push(added.clone());
                    view.update(cx, |this, cx| {
                        this.state.network_test_sites = updated_list.clone();
                        this.test_page.update(cx, |page, cx| {
                            page.custom_sites = updated_list;
                            cx.notify();
                        });
                        this.dispatch(
                            UiAction::AddCustomTestSite {
                                name: clean_name,
                                url: clean_url,
                            },
                            cx,
                        );
                        this.trigger_test_page_single_site(added, cx);
                    });
                    true
                })
            };
            let save_click = save.clone();
            dialog
                .title(tr(lang, "test.modal.title"))
                .width(rems(28.).to_pixels(window.rem_size()))
                .child(
                    div().px(px(4.)).py(px(2.)).child(
                        dialog_v_form()
                            .child(
                                form_field()
                                    .label(tr(lang, "test.modal.name"))
                                    .required(true)
                                    .child(CellInput::new(&name_input)),
                            )
                            .child(
                                form_field()
                                    .label(tr(lang, "test.modal.url"))
                                    .required(true)
                                    .description(tr(lang, "test.modal.url_hint"))
                                    .child(CellInput::new(&url_input)),
                            ),
                    ),
                )
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("test-add-site-cancel")
                                .debug_selector(|| "test-add-site-cancel".into())
                                .small()
                                .outline()
                                .cursor_pointer()
                                .label(tr(lang, "common.cancel"))
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("test-add-site-confirm")
                                .debug_selector(|| "test-add-site-confirm".into())
                                .small()
                                .primary()
                                .cursor_pointer()
                                .label(tr(lang, "test.modal.confirm"))
                                .on_click(move |_, window, cx| {
                                    if save_click(window, cx) {
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                )
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(tr(lang, "test.modal.confirm"))
                        .cancel_text(tr(lang, "common.cancel"))
                        .show_cancel(true),
                )
                .on_ok(move |_, window, cx| save(window, cx))
        });
    }
}

pub fn render(view: &MainView, window: &mut Window, cx: &mut Context<MainView>) -> AnyElement {
    let hairline = cx.theme().border;
    let narrow = super::connections::available_content_width(view, window) < TEST_NARROW_BREAKPOINT;
    let active_tab = view.test_page.read(cx).active_tab;

    let topbar = render_topbar(view, hairline, window, cx);
    let body = match active_tab {
        TestTab::Overview => render_overview_tab(view, narrow, window, cx),
        TestTab::RouteProbe => render_route_probe_tab(view, cx),
    };

    v_flex()
        .id("test-page")
        .debug_selector(|| "test-page".into())
        .size_full()
        .min_h_0()
        .bg(cx.theme().background)
        .child(topbar)
        .child(
            v_flex()
                .id("test-body")
                .debug_selector(|| "test-body".into())
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .child(body),
        )
        .into_any_element()
}

fn render_topbar(
    view: &MainView,
    hairline: Hsla,
    window: &mut Window,
    cx: &mut Context<MainView>,
) -> AnyElement {
    const TABS: [TestTab; 2] = [TestTab::Overview, TestTab::RouteProbe];
    let lang = view.lang();
    let snapshot = view.test_page.read(cx);
    let current_tab = snapshot.active_tab;
    let probing = snapshot.is_probing_all();
    let provider_settings = snapshot.ip_provider.clone();
    let active_provider_kind = provider_settings.active;
    let active_provider_text = active_ip_provider_label(&provider_settings, lang);

    let tab_key = |tab: TestTab| -> &'static str {
        match tab {
            TestTab::Overview => "overview",
            TestTab::RouteProbe => "route",
        }
    };
    let tab_items: Vec<SegmentItem> = TABS
        .into_iter()
        .map(|tab| {
            let label = match tab {
                TestTab::Overview => tr(lang, "test.tab.overview"),
                TestTab::RouteProbe => tr(lang, "test.tab.route"),
            };
            SegmentItem::new(tab_key(tab), label)
        })
        .collect();
    let tab_entity = cx.entity();
    let tabs = div()
        .id("test-tab-group")
        .debug_selector(|| "test-tab-group".into())
        .relative()
        .flex_shrink_0()
        .w(px(196.))
        .child(
            Segmented::new("test-tab-segmented", tab_items, tab_key(current_tab))
                .glass(true)
                .full_width()
                .on_change(move |value, _, cx| {
                    let tab = if value.as_ref() == "route" {
                        TestTab::RouteProbe
                    } else {
                        TestTab::Overview
                    };
                    tab_entity.update(cx, |this, cx| {
                        this.test_page.update(cx, |page, cx| {
                            if page.active_tab != tab {
                                page.active_tab = tab;
                                cx.notify();
                            }
                        });
                    });
                }),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_row()
                .children(TABS.map(|tab| {
                    let id = match tab {
                        TestTab::Overview => "test-tab-overview",
                        TestTab::RouteProbe => "test-tab-route",
                    };
                    div()
                        .flex_1()
                        .h_full()
                        .debug_selector(move || id.into())
                })),
        );

    let cache_pill = if snapshot.revalidating_in_background && probing {
        Some(
            div()
                .debug_selector(|| "test-cache-badge".into())
                .flex_shrink_0()
                .child(
                    Badge::new(tr(lang, "test.cache.refreshing")).variant(BadgeVariant::Outline),
                ),
        )
    } else if !probing {
        snapshot.cache_updated_at_ms.map(|updated_at_ms| {
            div()
                .debug_selector(|| "test-cache-badge".into())
                .flex_shrink_0()
                .child(
                    Badge::new(format_cache_age_label(
                        updated_at_ms,
                        current_unix_ms(),
                        lang,
                    ))
                    .variant(BadgeVariant::Outline),
                )
        })
    } else {
        None
    };

    let ip_provider_controls = (current_tab == TestTab::Overview).then(|| {
        let view_for_menu = cx.entity();
        let provider_label = tr(lang, "test.ip_provider.label");
        let provider_subtitle = tr(lang, "test.ip_provider.menu.subtitle");
        let short_label = tr(lang, "test.ip_provider.short_label");
        let provider_base_look = cell_ui::skin::secondary(cx);
        let provider_ring = ink(c::RING, cx);
        let provider_glyph = ink(c::GLYPH, cx);
        let provider_muted = ink(c::MUTED_FOREGROUND, cx);
        let provider_fg = cx.theme().foreground;
        let provider_border = cx.theme().border;
        let provider_selector = cell_dropdown(
            "test-ip-provider-dd",
            Placement::new(Side::Below, Align::End).gap(space::_6),
            window,
            cx,
            move |is_open, toggle| {
                let look = if is_open {
                    provider_base_look.border(1., provider_ring)
                } else {
                    provider_base_look
                };
                h_flex()
                    .id("test-ip-provider-selector")
                    .debug_selector(|| "test-ip-provider-selector".into())
                    .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                    .px_2p5()
                    .max_w(px(230.))
                    .min_w_0()
                    .items_center()
                    .gap(px(5.))
                    .cursor_pointer()
                    .child(CellIcon::Globe.el(I::SM, provider_glyph))
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_xs()
                            .text_color(provider_muted)
                            .child(short_label),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(1.))
                            .h(px(10.))
                            .bg(provider_border),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .whitespace_nowrap()
                            .type_style(style::LABEL_MEDIUM)
                            .text_color(provider_fg)
                            .child(active_provider_text),
                    )
                    .child(CellIcon::ChevronDown.el(I::XS, provider_muted))
                    .on_click(move |ev, window, cx| toggle(ev, window, cx))
                    .capsule_look(look)
                    .into_any_element()
            },
            move |dismiss| {
                let mut menu = Menu::new("test-ip-provider-menu")
                    .width(216.)
                    .label(provider_label)
                    .child(
                        div()
                            .debug_selector(|| "test-ip-provider-menu-header".into())
                            .px_n(space::_12)
                            .pb_n(space::_6)
                            .type_style(style::CAPTION)
                            .text_color(provider_muted)
                            .child(provider_subtitle),
                    );
                for (i, kind) in BUILTIN_IP_PROVIDERS.into_iter().enumerate() {
                    let checked = active_provider_kind == kind;
                    let owner = view_for_menu.clone();
                    let on_pick_dismiss = dismiss.clone();
                    menu = menu.item(
                        MenuItem::new(("test-ip-provider-item", i), ip_provider_preset_label(kind, lang))
                            .active(checked)
                            .trailing(checked.then_some(CellIcon::Check))
                            .on_click(move |_, window, cx| {
                                on_pick_dismiss(window, cx);
                                owner.update(cx, |this, cx| {
                                    this.select_ip_provider_preset(kind, window, cx);
                                });
                            }),
                    );
                }
                let custom_owner = view_for_menu.clone();
                let custom_active = active_provider_kind == IpProviderKind::Custom;
                let custom_dismiss = dismiss;
                menu.item(
                    MenuItem::new(
                        "test-ip-provider-custom",
                        tr(lang, "test.ip_provider.menu.custom"),
                    )
                    .icon(CellIcon::Sliders)
                    .active(custom_active)
                    .trailing(custom_active.then_some(CellIcon::Check))
                    .on_click(move |_, window, cx| {
                        custom_dismiss(window, cx);
                        custom_owner.update(cx, |this, cx| {
                            this.open_custom_ip_provider_dialog(window, cx);
                        });
                    }),
                )
            },
        );

        h_flex()
            .items_center()
            .gap_1p5()
            .child(provider_selector)
            .when(active_provider_kind == IpProviderKind::Custom, |row| {
                let cfg_entity = cx.entity();
                row.child(
                    div()
                        .debug_selector(|| "test-ip-provider-configure".into())
                        .flex_shrink_0()
                        .child(
                            CellButton::new("test-ip-provider-configure")
                                .variant(ButtonVariant::Icon)
                                .icon(CellIcon::Sliders)
                                .icon_size(I::SM)
                                .on_click(move |_, window, cx| {
                                    cfg_entity.update(cx, |this, cx| {
                                        this.open_custom_ip_provider_dialog(window, cx);
                                    });
                                }),
                        ),
                )
            })
    });

    let retest_entity = cx.entity();
    let retest_btn = div()
        .debug_selector(|| "test-retest-all".into())
        .flex_shrink_0()
        .child(
            CellButton::new("test-retest-all")
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Small)
                .disabled(probing)
                .leading(if probing {
                    CellIcon::Spinner
                } else {
                    CellIcon::RotateCw
                })
                .label(tr(
                    lang,
                    if probing {
                        "test.retesting"
                    } else {
                        "test.retest_all"
                    },
                ))
                .on_click(move |_, _, cx| {
                    retest_entity.update(cx, |this, cx| {
                        this.force_test_page_full_probe(cx);
                    });
                }),
        )
        .into_any_element();

    let header = PageHeader::new(tr(lang, "test.title"))
        .title_suffix(tabs)
        .when_some(cache_pill, |header, pill| header.child(pill))
        .when_some(ip_provider_controls, |header, controls| {
            header.child(controls)
        })
        .child(retest_btn);

    full_bleed_topbar("test-topbar", hairline)
        .child(header)
        .into_any_element()
}

fn render_overview_tab(
    view: &MainView,
    narrow: bool,
    window: &mut Window,
    cx: &mut Context<MainView>,
) -> AnyElement {
    v_flex()
        .w_full()
        .child(render_local_network_section(view, narrow, window, cx))
        .child(render_ip_outbound_section(view, narrow, cx))
        .child(render_multi_source_strip(view, narrow, cx))
        .child(render_sites_section(view, narrow, cx))
        .into_any_element()
}

fn section_bar(cx: &App) -> Div {
    h_flex()
        .w_full()
        .px(px(metrics::PAGE_INSET))
        .py_n(space::_6)
        .bg_muted(cx)
        .border_b_1()
        .border_color(ink(c::HAIRLINE, cx))
        .items_center()
        .justify_between()
        .gap_n(space::_8)
        .type_style(style::LABEL_MEDIUM)
        .fg(cx)
}

fn render_ip_outbound_section(
    view: &MainView,
    narrow: bool,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let hairline = cx.theme().border;
    let state = view.test_page.read(cx);
    let direct = state.direct_outbound.clone();
    let proxy = state.proxy_outbound.clone();
    let direct_probing = state.direct_probing;
    let proxy_probing = state.proxy_probing;
    let active_node = active_proxy_node_label(&view.state.proxies, view.state.mode);
    let tun_enabled = view
        .state
        .network_settings
        .as_ref()
        .is_some_and(|settings| settings.tun_enabled);
    let direct_subtitle = if tun_enabled {
        tr(lang, "test.direct.subtitle_tun")
    } else {
        tr(lang, "test.direct.subtitle")
    };
    let direct_subtitle_color = if tun_enabled {
        cx.theme().warning
    } else {
        cx.theme().muted_foreground
    };
    let proxy_node_label = match active_node {
        Some(node) => node,
        None => tr(lang, "test.proxy.no_node").to_owned(),
    };

    let direct_col = v_flex()
        .when(!narrow, |col| {
            col.flex_1()
                .min_w_0()
                .overflow_hidden()
                .border_r_1()
                .border_color(hairline)
        })
        .when(narrow, |col| {
            col.w_full().border_b_1().border_color(hairline)
        })
        .child(
            section_bar(cx)
                .debug_selector(|| "test-direct-header-bar".into())
                .h(px(OUTBOUND_BAR_HEIGHT))
                .py(px(0.))
                .overflow_hidden()
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .whitespace_nowrap()
                                .font_semibold()
                                .text_color(cx.theme().foreground)
                                .child(tr(lang, "test.direct.title")),
                        )
                        .child(Badge::new("DIRECT").variant(BadgeVariant::Success)),
                )
                .child(
                    div()
                        .when(tun_enabled, |el| {
                            el.debug_selector(|| "test-direct-tun-subtitle".into())
                        })
                        .min_w_0()
                        .truncate()
                        .whitespace_nowrap()
                        .text_size(px(11.5))
                        .line_height(px(16.))
                        .text_color(direct_subtitle_color)
                        .child(direct_subtitle),
                ),
        )
        .child(render_ip_rows(
            "direct",
            direct.as_ref(),
            direct_probing,
            lang,
            cx,
        ));

    let proxy_col = v_flex()
        .when(!narrow, |col| col.flex_1().min_w_0().overflow_hidden())
        .when(narrow, |col| col.w_full())
        .child(
            section_bar(cx)
                .debug_selector(|| "test-proxy-header-bar".into())
                .h(px(OUTBOUND_BAR_HEIGHT))
                .py(px(0.))
                .overflow_hidden()
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .whitespace_nowrap()
                                .font_semibold()
                                .text_color(cx.theme().foreground)
                                .child(tr(lang, "test.proxy.title")),
                        )
                        .child(Badge::new("PROXY").variant(BadgeVariant::Tinted)),
                )
                .child(
                    div()
                        .max_w(px(220.))
                        .min_w_0()
                        .truncate_line()
                        .child(Badge::new(proxy_node_label).variant(BadgeVariant::Secondary)),
                ),
        )
        .child(render_ip_rows(
            "proxy",
            proxy.as_ref(),
            proxy_probing,
            lang,
            cx,
        ));

    let columns: AnyElement = if narrow {
        v_flex()
            .w_full()
            .child(direct_col)
            .child(proxy_col)
            .into_any_element()
    } else {
        h_flex()
            .w_full()
            .items_stretch()
            .child(direct_col)
            .child(proxy_col)
            .into_any_element()
    };

    v_flex()
        .debug_selector(|| "test-outbound-section".into())
        .w_full()
        .hairline_card(radius::CARD, c::CARD, cx)
        .child(columns)
        .into_any_element()
}

fn format_interface_label(wifi_ssid: Option<&str>, interface_name: Option<&str>) -> Option<String> {
    match (
        wifi_ssid.map(str::trim).filter(|value| !value.is_empty()),
        interface_name
            .map(str::trim)
            .filter(|value| !value.is_empty()),
    ) {
        (Some(ssid), Some(iface)) if !ssid.eq_ignore_ascii_case(iface) => {
            Some(format!("{ssid} · {iface}"))
        }
        (Some(ssid), _) => Some(ssid.to_owned()),
        (None, Some(iface)) => Some(iface.to_owned()),
        (None, None) => None,
    }
}

#[cfg(test)]
fn format_local_network_interface(snapshot: &LocalNetworkSnapshot) -> Option<String> {
    format_interface_label(
        snapshot.wifi_ssid.as_deref(),
        snapshot.interface_name.as_deref(),
    )
}

fn format_local_interface_menu_label(iface: &LocalNetworkInterface) -> String {
    let base = format_interface_label(iface.wifi_ssid.as_deref(), Some(&iface.name))
        .unwrap_or_else(|| iface.name.clone());
    if iface
        .wifi_ssid
        .as_deref()
        .map(str::trim)
        .is_some_and(|value| !value.is_empty())
    {
        base
    } else if let Some(ip) = iface
        .lan_ipv4
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        format!("{base} · {ip}")
    } else {
        base
    }
}

fn normalize_local_dns_servers(servers: &[String]) -> Vec<String> {
    servers
        .iter()
        .map(|server| server.trim())
        .filter(|server| !server.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn render_local_network_section(
    view: &MainView,
    narrow: bool,
    window: &mut Window,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let test_page = view.test_page.clone();
    let state = view.test_page.read(cx);
    let local_network = state.local_network.clone();
    let selected_interface = state.selected_local_interface.clone();
    let local_network_loading = state.local_network_loading;
    render_local_network_card(
        local_network.as_ref(),
        selected_interface.as_deref(),
        test_page,
        local_network_loading,
        narrow,
        lang,
        window,
        cx,
    )
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_local_network_card(
    snapshot: Option<&LocalNetworkSnapshot>,
    selected_interface: Option<&str>,
    test_page: Entity<TestPageState>,
    loading: bool,
    narrow: bool,
    lang: Lang,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let dark = cx.theme().is_dark();
    let hairline = cx.theme().border;
    let soft_border = cx.theme().border.opacity(if dark { 0.5 } else { 0.65 });
    let mono = SharedString::new_static(typeface::MONO);

    let active_iface = snapshot.and_then(|snap| snap.resolve_interface(selected_interface));
    let interfaces: Vec<LocalNetworkInterface> = snapshot
        .map(|snap| snap.interfaces.clone())
        .unwrap_or_default();
    let active_iface_name = active_iface
        .as_ref()
        .map(|iface| iface.name.clone())
        .filter(|name| !name.is_empty());
    let iface_badge = active_iface
        .as_ref()
        .and_then(|iface| format_interface_label(iface.wifi_ssid.as_deref(), Some(&iface.name)));

    let right_control: Option<AnyElement> = if interfaces.len() > 1 {
        let badge_text = iface_badge
            .or_else(|| active_iface_name.clone())
            .unwrap_or_else(|| interfaces[0].name.clone());
        let menu_interfaces = interfaces;
        let iface_base_look = cell_ui::skin::secondary(cx);
        let iface_ring = ink(c::RING, cx);
        let iface_fg = cx.theme().foreground;
        let iface_muted = ink(c::MUTED_FOREGROUND, cx);
        Some(cell_dropdown(
            "test-local-network-iface-dd",
            Placement::new(Side::Below, Align::End).gap(space::_6),
            window,
            cx,
            move |is_open, toggle| {
                let look = if is_open {
                    iface_base_look.border(1., iface_ring)
                } else {
                    iface_base_look
                };
                h_flex()
                    .id("test-local-network-iface-selector")
                    .debug_selector(|| "test-local-network-iface-selector".into())
                    .h(px(26.))
                    .px_2()
                    .max_w(px(220.))
                    .min_w_0()
                    .items_center()
                    .gap_1()
                    .cursor_pointer()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .whitespace_nowrap()
                            .type_style(style::CAPTION_MEDIUM)
                            .text_color(iface_fg)
                            .child(badge_text),
                    )
                    .child(CellIcon::ChevronDown.el(I::XS, iface_muted))
                    .on_click(move |ev, window, cx| toggle(ev, window, cx))
                    .capsule_look(look)
                    .into_any_element()
            },
            move |dismiss| {
                let mut menu = Menu::new("test-local-network-iface-menu").width(240.);
                for (i, iface) in menu_interfaces.iter().enumerate() {
                    let is_selected = active_iface_name.as_deref() == Some(iface.name.as_str());
                    let target = test_page.clone();
                    let iface_name = iface.name.clone();
                    let item_label = format_local_interface_menu_label(iface);
                    let on_pick_dismiss = dismiss.clone();
                    menu = menu.item(
                        MenuItem::new(("test-local-iface-item", i), item_label)
                            .active(is_selected)
                            .trailing(is_selected.then_some(CellIcon::Check))
                            .on_click(move |_, window, cx| {
                                on_pick_dismiss(window, cx);
                                target.update(cx, |page, cx| {
                                    if page.selected_local_interface.as_deref()
                                        != Some(iface_name.as_str())
                                    {
                                        page.selected_local_interface = Some(iface_name.clone());
                                        cx.notify();
                                    }
                                });
                            }),
                    );
                }
                menu
            },
        ))
    } else {
        iface_badge.map(|badge| {
            div()
                .max_w(px(220.))
                .min_w_0()
                .truncate_line()
                .child(Badge::new(badge).variant(BadgeVariant::Secondary))
                .into_any_element()
        })
    };

    let header_bar = section_bar(cx)
        .debug_selector(|| "test-local-network-header-bar".into())
        .h(px(OUTBOUND_BAR_HEIGHT))
        .py(px(0.))
        .overflow_hidden()
        .child(
            div()
                .debug_selector(|| "test-local-network-label".into())
                .flex_shrink_0()
                .whitespace_nowrap()
                .font_semibold()
                .text_color(cx.theme().foreground)
                .child(tr(lang, "test.local_net.label")),
        )
        .when_some(right_control, |bar, control| bar.child(control));

    let col_label = |text: &'static str| {
        div()
            .flex_shrink_0()
            .whitespace_nowrap()
            .text_size(px(11.))
            .line_height(px(16.))
            .font_semibold()
            .text_color(cx.theme().muted_foreground)
            .child(text)
    };

    let wifi_ssid = active_iface
        .as_ref()
        .and_then(|iface| iface.wifi_ssid.as_deref())
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let iface_name = active_iface
        .as_ref()
        .map(|iface| iface.name.as_str().trim())
        .filter(|value| !value.is_empty());

    let interface_value: AnyElement = match (wifi_ssid, iface_name) {
        (Some(ssid), Some(iface)) if !ssid.eq_ignore_ascii_case(iface) => v_flex()
            .w_full()
            .min_w_0()
            .gap(px(2.))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .font_semibold()
                    .text_color(cx.theme().foreground)
                    .child(ssid.to_owned()),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .font_family(mono.clone())
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .text_color(cx.theme().muted_foreground)
                    .child(iface.to_owned()),
            )
            .into_any_element(),
        (Some(ssid), _) => div()
            .w_full()
            .min_w_0()
            .whitespace_normal()
            .text_size(px(13.))
            .line_height(px(18.))
            .font_semibold()
            .text_color(cx.theme().foreground)
            .child(ssid.to_owned())
            .into_any_element(),
        (None, Some(iface)) => div()
            .w_full()
            .min_w_0()
            .font_family(mono.clone())
            .text_size(px(13.))
            .line_height(px(18.))
            .font_semibold()
            .text_color(cx.theme().foreground)
            .child(iface.to_owned())
            .into_any_element(),
        (None, None) => div()
            .text_size(px(12.5))
            .line_height(px(18.))
            .text_color(cx.theme().muted_foreground.opacity(0.75))
            .child(if loading && snapshot.is_none() {
                tr(lang, "test.ip.probing")
            } else {
                "—"
            })
            .into_any_element(),
    };

    let col_interface = v_flex()
        .debug_selector(|| "test-local-net-interface".into())
        .min_w_0()
        .gap(px(5.))
        .child(
            h_flex()
                .w_full()
                .h(px(20.))
                .items_center()
                .child(col_label(tr(lang, "test.local_net.interface"))),
        )
        .child(interface_value);

    let ipv4_opt = active_iface
        .as_ref()
        .and_then(|iface| iface.lan_ipv4.as_deref());
    let ipv4_copy_btn = ipv4_opt.map(|ip| {
        let ip_copy = ip.to_owned();
        div()
            .debug_selector(|| "test-local-net-copy-v4".into())
            .flex_shrink_0()
            .child(
                CellButton::new("test-local-net-copy-v4")
                    .variant(ButtonVariant::Icon)
                    .icon(CellIcon::Copy)
                    .icon_size(I::XS)
                    .on_click(move |_, window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(ip_copy.clone()));
                        window.push_notification(
                            Notification::success(tr(lang, "common.copied")),
                            cx,
                        );
                    }),
            )
    });
    let ipv4_value: AnyElement = match ipv4_opt {
        Some(ip) => div()
            .w_full()
            .min_w_0()
            .whitespace_nowrap()
            .font_family(mono.clone())
            .font_features(appearance::tabular_nums())
            .text_size(px(13.))
            .line_height(px(18.))
            .font_semibold()
            .text_color(cx.theme().foreground)
            .child(ip.to_owned())
            .into_any_element(),
        None => div()
            .debug_selector(|| "test-local-net-v4-empty".into())
            .whitespace_nowrap()
            .font_family(mono.clone())
            .text_size(px(12.5))
            .line_height(px(18.))
            .text_color(cx.theme().muted_foreground.opacity(0.75))
            .child(if loading && snapshot.is_none() {
                tr(lang, "test.ip.probing")
            } else {
                "—"
            })
            .into_any_element(),
    };
    let col_ipv4 = v_flex()
        .debug_selector(|| "test-local-net-v4".into())
        .min_w_0()
        .gap(px(5.))
        .child(
            h_flex()
                .w_full()
                .h(px(20.))
                .items_center()
                .justify_between()
                .gap_1()
                .child(col_label(tr(lang, "test.local_net.lan_ipv4")))
                .when_some(ipv4_copy_btn, |row, btn| row.child(btn)),
        )
        .child(ipv4_value);

    let ipv6_opt = active_iface
        .as_ref()
        .and_then(|iface| iface.local_ipv6.as_deref());
    let ipv6_copy_btn = ipv6_opt.map(|ip| {
        let ip_copy = ip.to_owned();
        div()
            .debug_selector(|| "test-local-net-copy-v6".into())
            .flex_shrink_0()
            .child(
                CellButton::new("test-local-net-copy-v6")
                    .variant(ButtonVariant::Icon)
                    .icon(CellIcon::Copy)
                    .icon_size(I::XS)
                    .on_click(move |_, window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(ip_copy.clone()));
                        window.push_notification(
                            Notification::success(tr(lang, "common.copied")),
                            cx,
                        );
                    }),
            )
    });
    let ipv6_value: AnyElement = match ipv6_opt {
        Some(ip) => div()
            .debug_selector(|| "test-local-net-v6-value".into())
            .w_full()
            .min_w_0()
            .whitespace_normal()
            .font_family(mono.clone())
            .font_features(appearance::tabular_nums())
            .text_size(px(12.5))
            .line_height(px(18.))
            .font_semibold()
            .text_color(cx.theme().foreground)
            .child(ip.to_owned())
            .into_any_element(),
        None if loading && snapshot.is_none() => div()
            .whitespace_nowrap()
            .text_size(px(12.5))
            .line_height(px(18.))
            .text_color(cx.theme().muted_foreground.opacity(0.75))
            .child("—")
            .into_any_element(),
        None => h_flex()
            .items_center()
            .child(
                div()
                    .debug_selector(|| "test-local-net-ipv6-none".into())
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(7.))
                    .py(px(1.5))
                    .rounded(px(5.))
                    .bg(cx.theme().muted)
                    .text_size(px(11.))
                    .line_height(px(15.))
                    .font_medium()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr(lang, "test.local_net.none")),
            )
            .into_any_element(),
    };
    let col_ipv6 = v_flex()
        .debug_selector(|| "test-local-net-v6".into())
        .min_w_0()
        .gap(px(5.))
        .child(
            h_flex()
                .w_full()
                .h(px(20.))
                .items_center()
                .justify_between()
                .gap_1()
                .child(col_label(tr(lang, "test.local_net.ipv6")))
                .when_some(ipv6_copy_btn, |row, btn| row.child(btn)),
        )
        .child(ipv6_value);

    let dns_servers = active_iface
        .as_ref()
        .map(|iface| normalize_local_dns_servers(&iface.dns_servers))
        .unwrap_or_default();
    let dns_value = v_flex()
        .id("test-local-net-dns-value")
        .debug_selector(|| "test-local-net-dns-value".into())
        .w_full()
        .min_w_0()
        .gap(px(2.))
        .when(!dns_servers.is_empty(), |list| {
            list.children(dns_servers.iter().map(|server| {
                div()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .font_family(mono.clone())
                    .font_features(appearance::tabular_nums())
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .font_medium()
                    .text_color(cx.theme().foreground)
                    .child(server.clone())
            }))
        })
        .when(dns_servers.is_empty(), |list| {
            list.child(
                div()
                    .font_family(mono)
                    .text_size(px(12.5))
                    .line_height(px(18.))
                    .text_color(cx.theme().muted_foreground.opacity(0.75))
                    .child("—"),
            )
        });
    let col_dns = v_flex()
        .debug_selector(|| "test-local-net-dns".into())
        .min_w_0()
        .gap(px(5.))
        .child(
            h_flex()
                .w_full()
                .h(px(20.))
                .items_center()
                .child(col_label(tr(lang, "test.local_net.dns"))),
        )
        .child(dns_value);

    let grid: AnyElement = if narrow {
        v_flex()
            .w_full()
            .child(
                h_flex()
                    .w_full()
                    .items_stretch()
                    .border_b_1()
                    .border_color(soft_border)
                    .child(
                        col_interface
                            .flex_1()
                            .pl(px(metrics::PAGE_INSET))
                            .pr(px(16.))
                            .py(px(11.))
                            .border_r_1()
                            .border_color(soft_border),
                    )
                    .child(
                        col_ipv4
                            .flex_1()
                            .pl(px(16.))
                            .pr(px(metrics::PAGE_INSET))
                            .py(px(11.)),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .items_stretch()
                    .child(
                        col_ipv6
                            .flex_1()
                            .pl(px(metrics::PAGE_INSET))
                            .pr(px(16.))
                            .py(px(11.))
                            .border_r_1()
                            .border_color(soft_border),
                    )
                    .child(
                        col_dns
                            .flex_1()
                            .pl(px(16.))
                            .pr(px(metrics::PAGE_INSET))
                            .py(px(11.)),
                    ),
            )
            .into_any_element()
    } else {
        h_flex()
            .w_full()
            .items_stretch()
            .child(
                col_interface
                    .flex_basis(px(0.))
                    .flex_grow(1.0)
                    .min_w(px(130.))
                    .pl(px(metrics::PAGE_INSET))
                    .pr(px(16.))
                    .py(px(11.))
                    .border_r_1()
                    .border_color(soft_border),
            )
            .child(
                col_ipv4
                    .flex_basis(px(0.))
                    .flex_grow(1.15)
                    .min_w(px(155.))
                    .px(px(16.))
                    .py(px(11.))
                    .border_r_1()
                    .border_color(soft_border),
            )
            .child(
                col_ipv6
                    .flex_basis(px(0.))
                    .flex_grow(1.85)
                    .min_w(px(230.))
                    .px(px(16.))
                    .py(px(11.))
                    .border_r_1()
                    .border_color(soft_border),
            )
            .child(
                col_dns
                    .flex_basis(px(0.))
                    .flex_grow(1.25)
                    .min_w(px(165.))
                    .pl(px(16.))
                    .pr(px(metrics::PAGE_INSET))
                    .py(px(11.)),
            )
            .into_any_element()
    };

    v_flex()
        .debug_selector(|| "test-local-network-strip".into())
        .w_full()
        .bg(cx.theme().background)
        .border_b_1()
        .border_color(hairline)
        .child(header_bar)
        .child(grid)
}

struct CustomIpProviderDraft {
    name_input: Entity<InputState>,
    ipv4_url_input: Entity<InputState>,
    ipv6_url_input: Entity<InputState>,
    format: CustomIpResponseFormat,
    ip_path_input: Entity<InputState>,
    country_path_input: Entity<InputState>,
    region_path_input: Entity<InputState>,
    city_path_input: Entity<InputState>,
    org_path_input: Entity<InputState>,
    asn_path_input: Entity<InputState>,
    ip_type_path: Option<String>,
    error: Option<String>,
}

impl CustomIpProviderDraft {
    fn build_settings(&self, cx: &App) -> IpProviderSettings {
        IpProviderSettings {
            active: IpProviderKind::Custom,
            custom: CustomIpProviderConfig {
                name: self.name_input.read(cx).value().trim().to_owned(),
                ipv4_url: self.ipv4_url_input.read(cx).value().trim().to_owned(),
                ipv6_url: self.ipv6_url_input.read(cx).value().trim().to_owned(),
                format: self.format,
                mapping: CustomIpFieldMapping {
                    ip_path: self.ip_path_input.read(cx).value().trim().to_owned(),
                    country_path: self.country_path_input.read(cx).value().trim().to_owned(),
                    region_path: self.region_path_input.read(cx).value().trim().to_owned(),
                    city_path: self.city_path_input.read(cx).value().trim().to_owned(),
                    org_path: self.org_path_input.read(cx).value().trim().to_owned(),
                    asn_path: self.asn_path_input.read(cx).value().trim().to_owned(),
                    ip_type_path: self.ip_type_path.clone(),
                },
            },
        }
    }
}

fn dialog_input_field(
    label: &'static str,
    required: bool,
    input: &Entity<InputState>,
    cx: &App,
) -> Div {
    v_flex()
        .w_full()
        .gap_1()
        .child(
            h_flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .font_medium()
                        .text_color(cx.theme().foreground)
                        .child(label),
                )
                .when(required, |row| {
                    row.child(div().text_xs().text_color(cx.theme().danger).child("*"))
                }),
        )
        .child(CellInput::new(input))
}

fn ip_provider_preset_label(kind: IpProviderKind, lang: Lang) -> &'static str {
    match kind {
        IpProviderKind::Auto => tr(lang, "test.ip_provider.preset.auto"),
        IpProviderKind::Cloudflare => tr(lang, "test.ip_provider.preset.cloudflare"),
        IpProviderKind::IpSb => tr(lang, "test.ip_provider.preset.ip_sb"),
        IpProviderKind::IpInfo => tr(lang, "test.ip_provider.preset.ip_info"),
        IpProviderKind::IpApiCo => tr(lang, "test.ip_provider.preset.ip_api_co"),
        IpProviderKind::Ipify => tr(lang, "test.ip_provider.preset.ipify"),
        IpProviderKind::Custom => tr(lang, "test.ip_provider.preset.custom"),
    }
}

fn active_ip_provider_label(settings: &IpProviderSettings, lang: Lang) -> String {
    match settings.active {
        IpProviderKind::Custom => {
            let name = settings.custom.name.trim();
            if !name.is_empty() {
                name.to_owned()
            } else {
                let host = site_host(&settings.custom.ipv4_url);
                if !host.is_empty() {
                    host
                } else {
                    tr(lang, "test.ip_provider.preset.custom").to_owned()
                }
            }
        }
        other => ip_provider_preset_label(other, lang).to_owned(),
    }
}

fn validate_custom_ip_provider_for_ui(
    settings: &IpProviderSettings,
    lang: Lang,
) -> Result<(), String> {
    let name = settings.custom.name.trim();
    if name.chars().count() > MAX_IP_PROVIDER_NAME_CHARS
        || name.len() > MAX_IP_PROVIDER_NAME_BYTES
        || name.chars().any(char::is_control)
    {
        return Err(tr(lang, "test.ip_provider.err.invalid_name").to_owned());
    }
    if let Err(error) = validate_ip_provider_settings(settings) {
        let key = if error.message.contains("ipv4_url") {
            "test.ip_provider.err.invalid_ipv4_url"
        } else if error.message.contains("ipv6_url") {
            "test.ip_provider.err.invalid_ipv6_url"
        } else if error.message.contains("ip_path is required")
            || error.message.contains("ip_path must be")
        {
            "test.ip_provider.err.missing_ip_path"
        } else if error.message.contains("path") {
            "test.ip_provider.err.invalid_path"
        } else if error.message.contains("name") {
            "test.ip_provider.err.invalid_name"
        } else {
            return Err(error.message);
        };
        return Err(tr(lang, key).to_owned());
    }
    Ok(())
}

fn render_ip_rows(
    prefix: &'static str,
    pair: Option<&OutboundIpPair>,
    probing: bool,
    lang: Lang,
    cx: &App,
) -> Div {
    let dark = cx.theme().is_dark();
    let soft_border = cx.theme().border.opacity(if dark { 0.5 } else { 0.65 });
    let pair_error = pair.and_then(|p| p.error.as_deref());

    v_flex()
        .w_full()
        .child(render_ipv4_row(
            prefix,
            pair.and_then(|p| p.ipv4.as_ref()),
            pair_error,
            probing,
            soft_border,
            lang,
            cx,
        ))
        .child(render_ipv6_row(
            prefix,
            pair.and_then(|p| p.ipv6.as_ref()),
            probing,
            lang,
            cx,
        ))
}

fn render_ipv4_row(
    prefix: &'static str,
    info: Option<&IpEndpointInfo>,
    pair_error: Option<&str>,
    probing: bool,
    soft_border: Hsla,
    lang: Lang,
    cx: &App,
) -> Div {
    let mono = SharedString::new_static(typeface::MONO);
    let mut row = v_flex()
        .debug_selector(move || format!("test-{prefix}-ipv4-row"))
        .w_full()
        .h(px(IPV4_ROW_HEIGHT))
        .px(px(metrics::PAGE_INSET))
        .py(px(11.))
        .gap(px(5.))
        .justify_center()
        .overflow_hidden()
        .border_b_1()
        .border_color(soft_border);

    let right_head = match info {
        Some(ep) => {
            let flag = ep
                .country_code
                .as_deref()
                .and_then(country_flag_emoji)
                .unwrap_or_default();
            h_flex()
                .flex_shrink_0()
                .items_center()
                .gap_2()
                .when_some(ep.latency_ms, |el, ms| {
                    el.child(
                        div()
                            .font_family(mono.clone())
                            .font_features(appearance::tabular_nums())
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .whitespace_nowrap()
                            .font_semibold()
                            .text_color(ink(delay_tone(ms), cx))
                            .child(format!("{ms} ms")),
                    )
                })
                .when(!flag.is_empty(), |el| {
                    el.child(div().text_sm().line_height(px(16.)).child(flag))
                })
                .into_any_element()
        }
        None if probing => div()
            .min_w_0()
            .truncate()
            .whitespace_nowrap()
            .text_size(px(11.5))
            .line_height(px(16.))
            .text_color(cx.theme().muted_foreground)
            .child(tr(lang, "test.ip.probing"))
            .into_any_element(),
        None => div().into_any_element(),
    };

    row = row.child(
        h_flex()
            .w_full()
            .h(px(20.))
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .font_semibold()
                    .text_color(cx.theme().muted_foreground)
                    .child("IPv4"),
            )
            .child(right_head),
    );

    match info {
        Some(ep) => {
            let display_ip = ep.ip.clone();
            let real_ip = ep.ip.clone();
            let copy_selector = format!("test-copy-{prefix}-v4");
            let copy_id = SharedString::from(copy_selector.clone());
            row = row.child(
                h_flex()
                    .w_full()
                    .h(px(24.))
                    .min_w_0()
                    .overflow_hidden()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .whitespace_nowrap()
                            .font_family(mono)
                            .font_features(appearance::tabular_nums())
                            .text_size(px(16.5))
                            .line_height(px(22.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(cx.theme().foreground)
                            .child(display_ip),
                    )
                    .child(
                        Button::new(copy_id)
                            .debug_selector(move || copy_selector)
                            .xsmall()
                            .ghost()
                            .flex_shrink_0()
                            .cursor_pointer()
                            .label(tr(lang, "common.copy"))
                            .text_color(cx.theme().muted_foreground)
                            .on_click(move |_, window, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(real_ip.clone()));
                                window.push_notification(
                                    Notification::success(tr(lang, "common.copied")),
                                    cx,
                                );
                            }),
                    ),
            );

            let location_text = format_endpoint_location(ep).unwrap_or_else(|| "—".into());
            let asn_text = match ep.asn.as_deref() {
                Some(asn) => asn.to_owned(),
                None => "—".into(),
            };
            let isp_text = match ep.isp.as_deref() {
                Some(isp) => isp.to_owned(),
                None => "—".into(),
            };
            row = row.child(
                h_flex()
                    .w_full()
                    .h(px(18.))
                    .min_w_0()
                    .overflow_hidden()
                    .items_center()
                    .gap(px(12.))
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        h_flex()
                            .min_w_0()
                            .flex_shrink_0()
                            .max_w(px(160.))
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .child(tr(lang, "test.ip.location")),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .whitespace_nowrap()
                                    .font_medium()
                                    .text_color(cx.theme().foreground)
                                    .child(location_text),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap_1()
                            .child(div().flex_shrink_0().whitespace_nowrap().child("ASN"))
                            .child(
                                div()
                                    .whitespace_nowrap()
                                    .font_medium()
                                    .text_color(cx.theme().foreground)
                                    .child(asn_text),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap_1()
                            .child(div().flex_shrink_0().whitespace_nowrap().child("ISP"))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .whitespace_nowrap()
                                    .font_medium()
                                    .text_color(cx.theme().foreground)
                                    .child(isp_text),
                            ),
                    ),
            );
        }
        None => {
            let message = if probing {
                "—".to_owned()
            } else if pair_error == Some(ERROR_PROXY_UNAVAILABLE) {
                tr(lang, "test.proxy.unavailable").to_owned()
            } else if let Some(err) = pair_error {
                format!("{}: {err}", tr(lang, "test.ip.failed"))
            } else {
                "—".to_owned()
            };
            let is_err = !probing && pair_error.is_some();
            row = row
                .child(
                    h_flex()
                        .w_full()
                        .h(px(24.))
                        .min_w_0()
                        .overflow_hidden()
                        .items_center()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .whitespace_nowrap()
                                .text_size(if is_err { px(12.5) } else { px(16.5) })
                                .line_height(px(22.))
                                .when(!is_err, |el| {
                                    el.font_family(mono).font_weight(FontWeight::BOLD)
                                })
                                .text_color(if is_err {
                                    cx.theme().muted_foreground
                                } else {
                                    cx.theme().muted_foreground.opacity(0.75)
                                })
                                .child(message),
                        ),
                )
                .child(div().w_full().h(px(18.)));
        }
    }
    row
}

fn render_ipv6_row(
    prefix: &'static str,
    info: Option<&IpEndpointInfo>,
    probing: bool,
    lang: Lang,
    cx: &App,
) -> Div {
    let mono = SharedString::new_static(typeface::MONO);
    let mut row = v_flex()
        .debug_selector(move || format!("test-{prefix}-ipv6-row"))
        .w_full()
        .h(px(IPV6_ROW_HEIGHT))
        .px(px(metrics::PAGE_INSET))
        .py(px(11.))
        .gap(px(4.))
        .justify_center()
        .overflow_hidden();

    let right_head = match info {
        Some(ep) => {
            let flag = ep
                .country_code
                .as_deref()
                .and_then(country_flag_emoji)
                .unwrap_or_default();
            h_flex()
                .flex_shrink_0()
                .items_center()
                .gap_2()
                .when_some(ep.latency_ms, |el, ms| {
                    el.child(
                        div()
                            .font_family(mono.clone())
                            .font_features(appearance::tabular_nums())
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .whitespace_nowrap()
                            .font_semibold()
                            .text_color(ink(delay_tone(ms), cx))
                            .child(format!("{ms} ms")),
                    )
                })
                .when(!flag.is_empty(), |el| {
                    el.child(div().text_sm().line_height(px(16.)).child(flag))
                })
                .into_any_element()
        }
        None if probing => div()
            .min_w_0()
            .truncate()
            .whitespace_nowrap()
            .text_size(px(11.5))
            .line_height(px(16.))
            .text_color(cx.theme().muted_foreground)
            .child(tr(lang, "test.ip.probing"))
            .into_any_element(),
        None => div()
            .min_w_0()
            .truncate()
            .whitespace_nowrap()
            .text_size(px(11.5))
            .line_height(px(16.))
            .text_color(cx.theme().muted_foreground)
            .child(tr(lang, "test.ip.ipv6_unavailable"))
            .into_any_element(),
    };

    row = row.child(
        h_flex()
            .w_full()
            .h(px(20.))
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .font_semibold()
                    .text_color(cx.theme().muted_foreground)
                    .child("IPv6"),
            )
            .child(right_head),
    );

    match info {
        Some(ep) => {
            let display_ip = ep.ip.clone();
            let real_ip = ep.ip.clone();
            let copy_selector = format!("test-copy-{prefix}-v6");
            let copy_id = SharedString::from(copy_selector.clone());
            row = row.child(
                h_flex()
                    .w_full()
                    .h(px(22.))
                    .min_w_0()
                    .overflow_hidden()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .whitespace_nowrap()
                            .font_family(mono)
                            .font_features(appearance::tabular_nums())
                            .text_size(px(13.5))
                            .line_height(px(18.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(cx.theme().foreground)
                            .child(display_ip),
                    )
                    .child(
                        Button::new(copy_id)
                            .debug_selector(move || copy_selector)
                            .xsmall()
                            .ghost()
                            .flex_shrink_0()
                            .cursor_pointer()
                            .label(tr(lang, "common.copy"))
                            .text_color(cx.theme().muted_foreground)
                            .on_click(move |_, window, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(real_ip.clone()));
                                window.push_notification(
                                    Notification::success(tr(lang, "common.copied")),
                                    cx,
                                );
                            }),
                    ),
            );
        }
        None => {
            row = row.child(
                h_flex().w_full().h(px(22.)).items_center().child(
                    div()
                        .font_family(mono)
                        .text_size(px(13.5))
                        .line_height(px(18.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(cx.theme().muted_foreground.opacity(0.65))
                        .child("—"),
                ),
            );
        }
    }
    row
}

fn card_refresh_button(
    id: SharedString,
    selector: String,
    probing: bool,
    tooltip: &'static str,
    accessibility_label: Option<String>,
    cx: &App,
) -> Button {
    Button::new(id)
        .debug_selector(move || selector)
        .xsmall()
        .ghost()
        .h(px(20.))
        .w(px(20.))
        .p_0()
        .flex_shrink_0()
        .rounded(px(5.))
        .child(
            if probing {
                CellIcon::Spinner
            } else {
                CellIcon::RotateCw
            }
            .el(I::XS, ink(c::GLYPH, cx)),
        )
        .text_color(ink(c::MUTED_FOREGROUND, cx))
        .loading(probing)
        .disabled(probing)
        .when(!probing, |btn| btn.cursor_pointer())
        .tooltip(tooltip)
        .when_some(accessibility_label, |btn, label| {
            btn.accessibility_label(label)
        })
}

fn render_multi_source_strip(
    view: &MainView,
    narrow: bool,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let dark = cx.theme().is_dark();
    let hairline = cx.theme().border;
    let soft_border = cx.theme().border.opacity(if dark { 0.5 } else { 0.65 });
    let mono = SharedString::new_static(typeface::MONO);
    let dns_override = view
        .state
        .core_network_settings
        .as_ref()
        .is_some_and(|settings| settings.dns_override);
    let dns_status = if dns_override {
        tr(lang, "test.dns.override_on")
    } else {
        tr(lang, "test.dns.profile_dns")
    };
    let (multi_probing, in_flight_multi, hovered_multi_source, sources) = {
        let state = view.test_page.read(cx);
        let existing_by_name: HashMap<&str, &MultiSourceProbe> = state
            .multi_sources
            .iter()
            .map(|item| (item.name.as_str(), item))
            .collect();
        let sources: Vec<MultiSourceProbe> = MULTI_SOURCE_NAMES
            .iter()
            .map(|&name| {
                existing_by_name
                    .get(name)
                    .map(|probe| (*probe).clone())
                    .unwrap_or_else(|| MultiSourceProbe {
                        name: name.into(),
                        route_tag: String::new(),
                        ..MultiSourceProbe::default()
                    })
            })
            .collect();
        (
            state.multi_probing,
            state.in_flight_multi_sources.clone(),
            state.hovered_multi_source.clone(),
            sources,
        )
    };
    let total = sources.len();

    let cells: Vec<AnyElement> = sources
        .into_iter()
        .enumerate()
        .map(|(index, source)| {
            let is_last = index + 1 == total;
            let source_probing = multi_probing || in_flight_multi.contains(&source.name);
            let route_pill = source.deterministic_route_tag().map(|tag| {
                let variant = match tag {
                    "PROXY" => BadgeVariant::Tinted,
                    "TAILSCALE" => BadgeVariant::Info,
                    _ => BadgeVariant::Success,
                };
                (tag.to_owned(), variant)
            });
            let value_text = if source.name == "DNS" {
                if source_probing && source.colo.is_none() && source.error.is_none() {
                    format!("{dns_status} · {}", tr(lang, "test.verify.probing"))
                } else if let Some(colo) = source.colo.as_deref() {
                    format!("{dns_status} · Edge {colo}")
                } else if let Some(err) = source.error.as_deref() {
                    format!(
                        "{dns_status} · {}",
                        format_site_error_label(Some(err), lang)
                    )
                } else {
                    dns_status.to_owned()
                }
            } else if source_probing && source.ip.is_none() && source.error.is_none() {
                tr(lang, "test.verify.probing").to_owned()
            } else if let Some(ip) = source.ip.as_deref() {
                match source.location.as_deref() {
                    Some(loc) => format!("{ip} · {loc}"),
                    None => ip.to_owned(),
                }
            } else if source.error.is_some() {
                format_site_error_label(source.error.as_deref(), lang)
            } else {
                "—".to_owned()
            };

            let latency_el = match source.latency_ms {
                Some(ms) => div()
                    .flex_shrink_0()
                    .font_family(mono.clone())
                    .font_features(appearance::tabular_nums())
                    .text_size(px(11.5))
                    .font_semibold()
                    .text_color(ink(delay_tone(ms), cx))
                    .child(format!("{ms} ms")),
                None if source.error.is_some() => div()
                    .flex_shrink_0()
                    .font_family(mono.clone())
                    .text_size(px(11.5))
                    .font_semibold()
                    .text_color(cx.theme().danger)
                    .child("—"),
                None => div()
                    .flex_shrink_0()
                    .font_family(mono.clone())
                    .text_size(px(11.5))
                    .text_color(cx.theme().muted_foreground)
                    .child("—"),
            };

            let is_hovered = hovered_multi_source.as_deref() == Some(source.name.as_str());
            let show_refresh = is_hovered || source_probing;
            let source_name_for_hover = source.name.clone();
            let source_name_for_click = source.name.clone();
            let refresh_selector = format!("test-multi-source-refresh-{index}");
            let refresh_id = SharedString::from(refresh_selector.clone());
            let refresh_btn = show_refresh.then(|| {
                card_refresh_button(
                    refresh_id,
                    refresh_selector,
                    source_probing,
                    tr(lang, "common.refresh"),
                    Some(format!("{} {}", tr(lang, "common.refresh"), source.name)),
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.trigger_test_page_single_multi_source(source_name_for_click.clone(), cx);
                }))
            });

            let pad_left = if narrow {
                if index % 2 == 0 {
                    px(metrics::PAGE_INSET)
                } else {
                    px(16.)
                }
            } else if index == 0 {
                px(metrics::PAGE_INSET)
            } else {
                px(16.)
            };
            let pad_right = if narrow {
                if index % 2 == 1 {
                    px(metrics::PAGE_INSET)
                } else {
                    px(16.)
                }
            } else if is_last {
                px(metrics::PAGE_INSET)
            } else {
                px(16.)
            };

            let cell_id = SharedString::from(format!("test-multi-source-cell-{index}"));
            v_flex()
                .id(cell_id)
                .debug_selector(move || format!("test-multi-source-cell-{index}"))
                .flex_1()
                .min_w_0()
                .h(px(MULTI_SOURCE_CELL_HEIGHT))
                .pl(pad_left)
                .pr(pad_right)
                .justify_center()
                .gap(px(3.))
                .overflow_hidden()
                .when(!narrow && !is_last, |el| {
                    el.border_r_1().border_color(soft_border)
                })
                .when(narrow && index % 2 == 0, |el| {
                    el.border_r_1().border_color(soft_border)
                })
                .on_hover(cx.listener(move |this, hovered, _, cx| {
                    let name = source_name_for_hover.clone();
                    this.test_page.update(cx, |page, cx| {
                        if *hovered {
                            if page.hovered_multi_source.as_deref() != Some(name.as_str()) {
                                page.hovered_multi_source = Some(name);
                                cx.notify();
                            }
                        } else if page.hovered_multi_source.as_deref() == Some(name.as_str()) {
                            page.hovered_multi_source = None;
                            cx.notify();
                        }
                    });
                }))
                .child(
                    h_flex()
                        .w_full()
                        .h(px(20.))
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap_1p5()
                        .child(
                            h_flex()
                                .min_w_0()
                                .flex_1()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .whitespace_nowrap()
                                        .text_size(px(11.5))
                                        .line_height(px(16.))
                                        .font_semibold()
                                        .text_color(cx.theme().foreground)
                                        .child(source.name),
                                )
                                .when_some(route_pill, |row, (tag, variant)| {
                                    row.child(
                                        div()
                                            .debug_selector(move || {
                                                format!("test-multi-route-badge-{index}")
                                            })
                                            .flex_shrink_0()
                                            .child(Badge::new(tag).variant(variant)),
                                    )
                                }),
                        )
                        .when_some(refresh_btn, |row, btn| row.child(btn)),
                )
                .child(
                    h_flex()
                        .w_full()
                        .h(px(16.))
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .whitespace_nowrap()
                                .font_family(mono.clone())
                                .font_features(appearance::tabular_nums())
                                .text_size(px(11.5))
                                .line_height(px(16.))
                                .text_color(cx.theme().muted_foreground)
                                .child(value_text),
                        )
                        .child(latency_el),
                )
                .into_any_element()
        })
        .collect();

    let strip = if narrow {
        let mut rows = v_flex()
            .debug_selector(|| "test-multi-source-strip".into())
            .w_full()
            .border_b_1()
            .border_color(hairline)
            .bg(cx.theme().background);
        let row_count = cells.len().div_ceil(2);
        let mut iter = cells.into_iter();
        for row_ix in 0..row_count {
            let mut row = h_flex().w_full().items_stretch();
            if row_ix + 1 < row_count {
                row = row.border_b_1().border_color(soft_border);
            }
            if let Some(left) = iter.next() {
                row = row.child(left);
            }
            if let Some(right) = iter.next() {
                row = row.child(right);
            }
            rows = rows.child(row);
        }
        rows
    } else {
        h_flex()
            .debug_selector(|| "test-multi-source-strip".into())
            .w_full()
            .items_stretch()
            .border_b_1()
            .border_color(hairline)
            .bg(cx.theme().background)
            .children(cells)
    };
    strip.into_any_element()
}

fn effective_site_route(
    site: &NetworkTestSite,
    page: &TestPageState,
    state: &UiState,
) -> (SiteRouteKind, String) {
    if state.rules.is_empty()
        && state.mode.is_none()
        && let Some(res) = page.site_results.get(&site.id)
        && res.route_kind != SiteRouteKind::Unknown
        && !res.route_label.is_empty()
    {
        return (res.route_kind, res.route_label.clone());
    }
    page.site_routes.borrow_mut().route(state, &site.url)
}

pub(crate) fn format_site_error_label(error: Option<&str>, lang: Lang) -> String {
    match error {
        Some(ERROR_PROXY_UNAVAILABLE) => tr(lang, "test.sites.proxy_offline").to_owned(),
        Some(ERROR_TIMEOUT) => tr(lang, "test.sites.timeout").to_owned(),
        Some(err) if err.starts_with("HTTP ") => err.to_owned(),
        Some(ERROR_CONNECT_FAILED) => tr(lang, "test.sites.unreachable").to_owned(),
        Some(_) | None => tr(lang, "test.sites.unreachable").to_owned(),
    }
}

fn site_badge_color(index: usize, cx: &App) -> Hsla {
    let palette = [
        cx.theme().warning,
        cx.theme().foreground,
        cx.theme().chart_2,
        cx.theme().danger,
        cx.theme().muted_foreground,
        cx.theme().success,
        cx.theme().primary,
    ];
    palette[index % palette.len()]
}

fn builtin_site_brand(site_id: &str, cx: &App) -> Option<(&'static str, Hsla, Hsla)> {
    let dark = cx.theme().is_dark();
    let (path, icon_color, mono) = match site_id {
        "builtin-cloudflare" => (
            "icons/sites/cloudflare.svg",
            Hsla::from(rgb(if dark { 0xfb923c } else { 0xf38020 })),
            false,
        ),
        "builtin-github" => ("icons/sites/github.svg", cx.theme().foreground, true),
        "builtin-google" => (
            "icons/sites/google.svg",
            Hsla::from(rgb(if dark { 0x60a5fa } else { 0x4285f4 })),
            false,
        ),
        "builtin-youtube" => (
            "icons/sites/youtube.svg",
            Hsla::from(rgb(if dark { 0xf87171 } else { 0xe62117 })),
            false,
        ),
        "builtin-apple" => ("icons/sites/apple.svg", cx.theme().foreground, true),
        "builtin-openai" => (
            "icons/sites/openai.svg",
            Hsla::from(rgb(if dark { 0x34d399 } else { 0x10a37f })),
            false,
        ),
        "builtin-claude" => (
            "icons/sites/claude.svg",
            Hsla::from(rgb(if dark { 0xe58e6b } else { 0xd97757 })),
            false,
        ),
        "builtin-meta" => (
            "icons/sites/meta.svg",
            Hsla::from(rgb(if dark { 0x3b82f6 } else { 0x0668e1 })),
            false,
        ),
        _ => return None,
    };
    let badge_bg = if mono {
        icon_color.opacity(if dark { 0.14 } else { 0.08 })
    } else {
        icon_color.opacity(if dark { 0.18 } else { 0.12 })
    };
    Some((path, icon_color, badge_bg))
}

fn render_sites_section(view: &MainView, narrow: bool, cx: &Context<MainView>) -> AnyElement {
    const FILTERS: [(SiteFilter, &str, &str); 4] = [
        (SiteFilter::All, "test-filter-all", "test.sites.filter.all"),
        (
            SiteFilter::Proxy,
            "test-filter-proxy",
            "test.sites.filter.proxy",
        ),
        (
            SiteFilter::Direct,
            "test-filter-direct",
            "test.sites.filter.direct",
        ),
        (
            SiteFilter::Custom,
            "test-filter-custom",
            "test.sites.filter.custom",
        ),
    ];

    let lang = view.lang();
    let state = view.test_page.read(cx);
    let active_filter = state.site_filter;
    let all_sites = state.all_sites();
    let results = &state.site_results;
    let in_flight = &state.in_flight_sites;
    let hovered_id = state.hovered_site_id.as_deref();

    let filter_key = |filter: SiteFilter| -> &'static str {
        match filter {
            SiteFilter::All => "all",
            SiteFilter::Proxy => "proxy",
            SiteFilter::Direct => "direct",
            SiteFilter::Custom => "custom",
        }
    };
    let filter_items: Vec<SegmentItem> = FILTERS
        .iter()
        .map(|&(filter, _, key)| SegmentItem::new(filter_key(filter), tr(lang, key)))
        .collect();
    let filter_entity = cx.entity();
    let filter_pills = div()
        .id("test-site-filter-group")
        .debug_selector(|| "test-site-filter-group".into())
        .relative()
        .flex_shrink_0()
        .w(px(268.))
        .child(
            Segmented::new(
                "test-site-filter-segmented",
                filter_items,
                filter_key(active_filter),
            )
            .glass(true)
            .full_width()
            .on_change(move |value, _, cx| {
                let filter = match value.as_ref() {
                    "proxy" => SiteFilter::Proxy,
                    "direct" => SiteFilter::Direct,
                    "custom" => SiteFilter::Custom,
                    _ => SiteFilter::All,
                };
                filter_entity.update(cx, |this, cx| {
                    this.test_page.update(cx, |page, cx| {
                        if page.site_filter != filter {
                            page.site_filter = filter;
                            cx.notify();
                        }
                    });
                });
            }),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_row()
                .children(FILTERS.map(|(_, id, _)| {
                    div()
                        .flex_1()
                        .h_full()
                        .debug_selector(move || id.into())
                })),
        );

    let add_site_entity = cx.entity();
    let add_site_btn = div()
        .debug_selector(|| "test-add-site".into())
        .flex_shrink_0()
        .child(
            CellButton::new("test-add-site")
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Small)
                .leading(CellIcon::Plus)
                .label(tr(lang, "test.sites.add"))
                .on_click(move |_, window, cx| {
                    add_site_entity.update(cx, |this, cx| {
                        this.open_add_test_site_dialog(window, cx);
                    });
                }),
        );

    let bar = section_bar(cx)
        .child(
            h_flex()
                .flex_wrap()
                .items_center()
                .gap_2p5()
                .child(
                    div()
                        .font_semibold()
                        .text_color(cx.theme().foreground)
                        .child(tr(lang, "test.sites.title")),
                )
                .child(filter_pills),
        )
        .child(add_site_btn);

    let filtered: Vec<(usize, NetworkTestSite, SiteRouteKind, String)> = all_sites
        .into_iter()
        .enumerate()
        .filter_map(|(index, site)| {
            let (route_kind, route_label) = effective_site_route(&site, state, &view.state);
            let keep = match active_filter {
                SiteFilter::All => true,
                SiteFilter::Proxy => {
                    matches!(route_kind, SiteRouteKind::Proxy | SiteRouteKind::Tailscale)
                }
                SiteFilter::Direct => route_kind == SiteRouteKind::Direct,
                SiteFilter::Custom => site.custom,
            };
            keep.then_some((index, site, route_kind, route_label))
        })
        .collect();

    let grid: AnyElement = if filtered.is_empty() {
        Empty::new(tr(lang, "test.sites.empty"))
            .size(EmptySize::Medium)
            .icon(CellIcon::Globe)
            .description(tr(lang, "test.sites.empty_desc"))
            .into_any_element()
    } else {
        let cols = if narrow { 2 } else { 4 };
        let dark = cx.theme().is_dark();
        let soft_border = cx.theme().border.opacity(if dark { 0.5 } else { 0.65 });
        let mut rows = v_flex()
            .debug_selector(|| "test-sites-grid".into())
            .w_full()
            .hairline_card(radius::CARD, c::CARD, cx);
        for (row_ix, chunk) in filtered.chunks(cols).enumerate() {
            let mut row = h_flex().w_full().items_stretch();
            for (col_ix, (orig_ix, site, route_kind, route_label)) in chunk.iter().enumerate() {
                let is_last_col = col_ix + 1 == cols;
                let res = results.get(&site.id);
                let site_probing = in_flight.contains(&site.id);
                let is_hovered = hovered_id == Some(site.id.as_str());
                row = row.child(
                    div()
                        .debug_selector(move || format!("test-site-slot-{row_ix}-{col_ix}"))
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .border_b_1()
                        .border_color(soft_border)
                        .when(!is_last_col, |el| el.border_r_1().border_color(soft_border))
                        .child(render_site_cell(
                            *orig_ix,
                            site,
                            *route_kind,
                            route_label,
                            res,
                            site_probing,
                            is_hovered,
                            lang,
                            cx,
                        )),
                );
            }
            for pad_ix in chunk.len()..cols {
                let is_last_col = pad_ix + 1 == cols;
                row = row.child(
                    div()
                        .debug_selector(move || format!("test-site-slot-{row_ix}-{pad_ix}"))
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .border_b_1()
                        .border_color(soft_border)
                        .when(!is_last_col, |el| el.border_r_1().border_color(soft_border)),
                );
            }
            rows = rows.child(row);
        }
        rows.into_any_element()
    };

    v_flex().w_full().child(bar).child(grid).into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_site_cell(
    color_index: usize,
    site: &NetworkTestSite,
    route_kind: SiteRouteKind,
    route_label: &str,
    result: Option<&SiteProbeResult>,
    probing: bool,
    is_hovered: bool,
    lang: Lang,
    cx: &Context<MainView>,
) -> AnyElement {
    let dark = cx.theme().is_dark();
    let mono = SharedString::new_static(typeface::MONO);
    let route_badge = match route_kind {
        SiteRouteKind::Direct => Some((tr(lang, "test.route.direct"), BadgeVariant::Success)),
        SiteRouteKind::Proxy => Some((tr(lang, "test.route.proxy"), BadgeVariant::Tinted)),
        SiteRouteKind::Tailscale => Some((tr(lang, "test.route.tailscale"), BadgeVariant::Info)),
        SiteRouteKind::Rule | SiteRouteKind::Unknown => None,
    };
    let node_sublabel = route_kind.card_node_label(route_label);

    let site_id_for_hover = site.id.clone();
    let site_for_retest = site.clone();
    let site_id_for_del = site.id.clone();
    let site_name_for_del = site.name.clone();
    let site_url_tip = site.url.clone();
    let host = site_host(&site.url);
    let show_actions = is_hovered || probing;

    let (latency_text, latency_color) = if probing && result.is_none() {
        (
            tr(lang, "test.retesting").to_owned(),
            cx.theme().muted_foreground,
        )
    } else if let Some(res) = result {
        if let Some(ms) = res.latest_ms {
            (format!("{ms} ms"), ink(delay_tone(ms), cx))
        } else if res.error.is_some() || !res.history_ms.is_empty() {
            (
                format_site_error_label(res.error.as_deref(), lang),
                cx.theme().danger,
            )
        } else {
            ("—".to_owned(), cx.theme().muted_foreground)
        }
    } else {
        ("—".to_owned(), cx.theme().muted_foreground)
    };

    let bars = appearance::delay_bar_colors(cx);
    let history_len = result.map_or(0, |res| res.history_ms.len());
    let leading_untested = SITE_PROBE_HISTORY_LIMIT.saturating_sub(history_len);
    let mut dots = h_flex().items_center().gap(px(3.));
    for dot_ix in 0..SITE_PROBE_HISTORY_LIMIT {
        let (dot_color, dot_tip) = if dot_ix < leading_untested {
            (
                bars.untested.opacity(0.45),
                tr(lang, "test.sites.untested").to_owned(),
            )
        } else {
            let sample = result
                .and_then(|res| res.history_ms.get(dot_ix - leading_untested))
                .copied()
                .flatten();
            match sample {
                Some(ms) if ms <= 120 => (bars.low, format!("{ms} ms")),
                Some(ms) => (bars.slow, format!("{ms} ms")),
                None => (bars.failed, tr(lang, "test.sites.failed").to_owned()),
            }
        };
        let dot_id = SharedString::from(format!("site-dot-{}-{dot_ix}", site.id));
        dots = dots.child(
            div()
                .id(dot_id)
                .size(px(6.))
                .rounded_full()
                .bg(dot_color)
                .tooltip(move |window, cx| Tooltip::new(dot_tip.clone()).build(window, cx)),
        );
    }

    let mut actions = h_flex().flex_shrink_0().items_center().gap(px(3.));
    if show_actions {
        let retest_selector = format!("test-site-retest-{}", site.id);
        let retest_id = SharedString::from(retest_selector.clone());
        actions = actions.child(
            card_refresh_button(
                retest_id,
                retest_selector,
                probing,
                tr(lang, "test.sites.retest"),
                None,
                cx,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.trigger_test_page_single_site(site_for_retest.clone(), cx);
            })),
        );
        if site.custom {
            let del_selector = format!("test-site-del-{}", site.id);
            let del_id = SharedString::from(del_selector.clone());
            let del_entity = cx.entity();
            actions = actions.child(
                div()
                    .debug_selector(move || del_selector)
                    .flex_shrink_0()
                    .child(
                        CellButton::new(del_id)
                            .variant(ButtonVariant::Icon)
                            .icon(CellIcon::Close)
                            .icon_size(I::XS)
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                let id = site_id_for_del.clone();
                                let name = site_name_for_del.clone();
                                del_entity.update(cx, |this, cx| {
                                    this.remove_custom_test_site(id, name, window, cx);
                                });
                            }),
                    ),
            );
        }
    }

    let cell_id = SharedString::from(format!("test-site-cell-{}", site.id));
    let cell_selector = format!("test-site-cell-{}", site.id);
    let probe_target = host.clone();
    let click_probe_tip = tr(lang, "test.sites.click_to_probe").to_owned();
    let name_id = SharedString::from(format!("test-site-name-{}", site.id));
    let site_id_for_badge = site.id.clone();
    let site_id_for_node = site.id.clone();
    let footer = match node_sublabel {
        Some(node_label) => h_flex()
            .w_full()
            .h(px(16.))
            .min_w_0()
            .items_center()
            .justify_between()
            .gap_2()
            .text_size(px(11.))
            .line_height(px(16.))
            .text_color(cx.theme().muted_foreground)
            .child(
                div()
                    .debug_selector(move || format!("test-site-node-{site_id_for_node}"))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .whitespace_nowrap()
                    .child(node_label),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_shrink_0()
                    .truncate()
                    .whitespace_nowrap()
                    .child(host),
            ),
        None => h_flex()
            .w_full()
            .h(px(16.))
            .min_w_0()
            .items_center()
            .text_size(px(11.))
            .line_height(px(16.))
            .text_color(cx.theme().muted_foreground)
            .child(div().min_w_0().truncate().whitespace_nowrap().child(host)),
    };

    let site_icon =
        if let Some((icon_path, icon_color, badge_bg)) = builtin_site_brand(&site.id, cx) {
            let icon_selector = format!("test-site-brand-icon-{}", site.id);
            div()
                .debug_selector(move || icon_selector)
                .flex_shrink_0()
                .size(px(22.))
                .rounded(px(6.))
                .bg(badge_bg)
                .flex()
                .items_center()
                .justify_center()
                .child(svg().path(icon_path).size(px(13.)).text_color(icon_color))
        } else {
            let badge_color = site_badge_color(color_index, cx);
            div()
                .flex_shrink_0()
                .size(px(22.))
                .rounded(px(6.))
                .bg(badge_color.opacity(if dark { 0.18 } else { 0.12 }))
                .text_color(badge_color)
                .text_size(px(11.))
                .font_weight(FontWeight::BOLD)
                .flex()
                .items_center()
                .justify_center()
                .child(site_initial(&site.name))
        };

    v_flex()
        .id(cell_id)
        .debug_selector(move || cell_selector)
        .size_full()
        .min_w_0()
        .px(px(metrics::PAGE_INSET))
        .py(px(12.))
        .gap(px(8.))
        .cursor_pointer()
        .hover(|style| style.bg(cx.theme().list_hover))
        .tooltip(move |window, cx| Tooltip::new(click_probe_tip.clone()).build(window, cx))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.jump_to_route_probe_for_site(&probe_target, window, cx);
        }))
        .on_hover(cx.listener(move |this, hovered, _, cx| {
            let id = site_id_for_hover.clone();
            this.test_page.update(cx, |page, cx| {
                if *hovered {
                    if page.hovered_site_id.as_deref() != Some(id.as_str()) {
                        page.hovered_site_id = Some(id);
                        cx.notify();
                    }
                } else if page.hovered_site_id.as_deref() == Some(id.as_str()) {
                    page.hovered_site_id = None;
                    cx.notify();
                }
            });
        }))
        .child(
            h_flex()
                .w_full()
                .h(px(22.))
                .items_center()
                .justify_between()
                .gap_1p5()
                .child(
                    h_flex()
                        .min_w_0()
                        .flex_1()
                        .items_center()
                        .gap_1p5()
                        .child(site_icon)
                        .child(
                            div()
                                .id(name_id)
                                .min_w_0()
                                .truncate()
                                .whitespace_nowrap()
                                .text_size(px(12.5))
                                .font_semibold()
                                .text_color(cx.theme().foreground)
                                .tooltip(move |window, cx| {
                                    Tooltip::new(site_url_tip.clone()).build(window, cx)
                                })
                                .child(site.name.clone()),
                        )
                        .when_some(route_badge, |row, (label, variant)| {
                            row.child(
                                div()
                                    .debug_selector(move || {
                                        format!("test-site-route-badge-{site_id_for_badge}")
                                    })
                                    .flex_shrink_0()
                                    .child(Badge::new(label).variant(variant)),
                            )
                        }),
                )
                .child(actions),
        )
        .child(
            h_flex()
                .w_full()
                .h(px(18.))
                .items_center()
                .justify_between()
                .gap_1p5()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .whitespace_nowrap()
                        .font_family(mono)
                        .font_features(appearance::tabular_nums())
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .font_semibold()
                        .text_color(latency_color)
                        .child(latency_text),
                )
                .child(dots.flex_shrink_0()),
        )
        .child(footer)
        .into_any_element()
}

fn render_route_probe_tab(view: &MainView, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let dark = cx.theme().is_dark();
    let hairline = cx.theme().border;
    let soft_border = cx.theme().border.opacity(if dark { 0.5 } else { 0.65 });
    let mono = SharedString::new_static(typeface::MONO);
    let state = view.test_page.read(cx);
    let probe_input = state.probe_input.clone();
    let probing = state.route_probing;
    let result = state.route_probe_result.clone();

    let run_entity = cx.entity();
    let run_btn = div()
        .debug_selector(|| "test-route-probe-run".into())
        .flex_shrink_0()
        .child(
            CellButton::new("test-route-probe-run")
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Small)
                .disabled(probing)
                .leading(if probing {
                    CellIcon::Spinner
                } else {
                    CellIcon::Search
                })
                .label(tr(
                    lang,
                    if probing {
                        "test.probe.running"
                    } else {
                        "test.probe.run"
                    },
                ))
                .on_click(move |_, _, cx| {
                    run_entity.update(cx, |this, cx| {
                        this.run_test_page_route_probe(cx);
                    });
                }),
        )
        .into_any_element();

    let result_card: AnyElement = match result {
        Some(mut res) => {
            if res.status_code.is_some() && !res.has_deterministic_chain() {
                let known = collect_known_connections(view, cx);
                res.enrich_from_connections(&known, &view.state.proxies, None);
            }

            let (status_text, status_color) = if probing {
                (
                    tr(lang, "test.probe.running").to_owned(),
                    cx.theme().muted_foreground,
                )
            } else if let (Some(code), Some(ms)) = (res.status_code, res.latency_ms) {
                let color = if code >= 500 {
                    cx.theme().danger
                } else {
                    ink(delay_tone(ms), cx)
                };
                (format!("HTTP {code} · {ms} ms"), color)
            } else if let Some(err) = res.error.as_deref() {
                let display_err = match err {
                    ERROR_PROXY_UNAVAILABLE => tr(lang, "test.proxy.unavailable").to_owned(),
                    ERROR_TIMEOUT => tr(lang, "test.sites.timeout").to_owned(),
                    ERROR_CONNECT_FAILED => tr(lang, "test.sites.unreachable").to_owned(),
                    _ => err.to_owned(),
                };
                (display_err, cx.theme().danger)
            } else {
                ("—".to_owned(), cx.theme().muted_foreground)
            };

            let mut rows: Vec<(&'static str, &str, String, Hsla)> = Vec::with_capacity(4);
            rows.push((
                "test-route-probe-row-target",
                tr(lang, "test.probe.target"),
                res.target.clone(),
                cx.theme().foreground,
            ));
            if let Some(rule) = res.deterministic_rule() {
                rows.push((
                    "test-route-probe-row-rule",
                    tr(lang, "test.probe.rule"),
                    rule.to_owned(),
                    cx.theme().foreground,
                ));
            }
            if let Some(chain) = res.deterministic_chain() {
                rows.push((
                    "test-route-probe-row-chain",
                    tr(lang, "test.probe.chain"),
                    chain.to_owned(),
                    cx.theme().foreground,
                ));
            }
            rows.push((
                "test-route-probe-row-status",
                tr(lang, "test.probe.status"),
                status_text,
                status_color,
            ));

            let row_count = rows.len();
            let mut card = v_flex()
                .w_full()
                .rounded(px(10.))
                .bg(cx.theme().group_box)
                .border_1()
                .border_color(hairline)
                .overflow_hidden();
            for (index, (selector, label, value, color)) in rows.into_iter().enumerate() {
                let last = index + 1 == row_count;
                card = card.child(
                    h_flex()
                        .debug_selector(move || selector.into())
                        .w_full()
                        .px(px(16.))
                        .py(px(10.))
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .text_size(px(12.5))
                        .when(!last, |el| el.border_b_1().border_color(soft_border))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_color(cx.theme().muted_foreground)
                                .child(label.to_owned()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(mono.clone())
                                .font_features(appearance::tabular_nums())
                                .font_semibold()
                                .text_color(color)
                                .child(value),
                        ),
                );
            }
            card.into_any_element()
        }
        None => div()
            .w_full()
            .px(px(16.))
            .py(px(18.))
            .rounded(px(10.))
            .bg(cx.theme().group_box)
            .border_1()
            .border_color(hairline)
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(tr(lang, "test.probe.empty_hint"))
            .into_any_element(),
    };

    v_flex()
        .w_full()
        .child(
            section_bar(cx)
                .child(
                    div()
                        .font_semibold()
                        .text_color(cx.theme().foreground)
                        .child(tr(lang, "test.probe.title")),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(lang, "test.probe.subtitle")),
                ),
        )
        .child(
            v_flex()
                .w_full()
                .px(px(metrics::PAGE_INSET))
                .py(px(18.))
                .gap(px(14.))
                .child(
                    h_flex()
                        .w_full()
                        .min_h(px(ROUTE_PROBE_CONTROL_HEIGHT))
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .debug_selector(|| "test-route-probe-input".into())
                                .flex()
                                .items_center()
                                .flex_1()
                                .min_w_0()
                                .child(CellInput::new(&probe_input)),
                        )
                        .child(run_btn),
                )
                .child(result_card),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::core::prelude::v1::test;

    #[test]
    fn site_route_cache_ignores_delays_and_invalidates_on_routing_changes() {
        let mut state = crate::ui::UiState::default();
        let mut cache = SiteRouteCache::default();
        let url = "https://example.invalid";
        cache.route(&state, url);
        cache.route(&state, "https://other.invalid");
        state.proxy_revision += 1;
        cache.route(&state, url);
        assert_eq!(cache.by_url.len(), 2);
        state.proxy_topology_revision += 1;
        cache.route(&state, url);
        assert_eq!(cache.by_url.len(), 1);
        state.rules_revision += 1;
        cache.route(&state, "https://other.invalid");
        assert!(!cache.by_url.contains_key(url));
        state.mode = Some(RunMode::Direct);
        assert_eq!(cache.route(&state, url).0, SiteRouteKind::Direct);
        assert_eq!(cache.by_url.len(), 1);
    }

    #[test]
    fn distinguishes_timeout_http_error_unreachable_and_proxy_offline_labels() {
        assert_eq!(
            format_site_error_label(Some(ERROR_TIMEOUT), Lang::En),
            "Timeout"
        );
        assert_eq!(
            format_site_error_label(Some(ERROR_TIMEOUT), Lang::ZhCn),
            "超时"
        );
        assert_eq!(
            format_site_error_label(Some("HTTP 503"), Lang::En),
            "HTTP 503"
        );
        assert_eq!(
            format_site_error_label(Some(ERROR_CONNECT_FAILED), Lang::En),
            "Unreachable"
        );
        assert_eq!(
            format_site_error_label(Some(ERROR_CONNECT_FAILED), Lang::ZhCn),
            "不可达"
        );
        assert_eq!(
            format_site_error_label(Some(ERROR_PROXY_UNAVAILABLE), Lang::En),
            "No Proxy"
        );
        assert_eq!(
            format_site_error_label(Some(ERROR_PROXY_UNAVAILABLE), Lang::ZhCn),
            "无活跃代理"
        );
    }

    #[gpui_kit::test]
    fn test_page_upper_section_is_stable_and_site_grid_and_badges_are_clean(
        cx: &mut TestAppContext,
    ) {
        use crate::domain::ProxyGroup;
        use gpui_kit::component::Root;
        use std::{cell::RefCell, rc::Rc, sync::mpsc};

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_reduce_motion(true);
        });
        let (tx, _rx) = mpsc::sync_channel(32);
        let holder = Rc::new(RefCell::new(None));
        let copy = holder.clone();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| MainView::new(tx, window, cx));
            *copy.borrow_mut() = Some(view.clone());
            Root::new(view, window, cx)
        });
        let view = holder.borrow().clone().unwrap();
        let test_page = cx.update(|_, cx| view.read(cx).test_page.clone());
        cx.simulate_resize(size(px(1200.), px(800.)));

        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state.mode = Some(RunMode::Rule);
                v.state.rules = vec![
                    RuleEntry {
                        kind: "DOMAIN-SUFFIX".into(),
                        payload: "github.com".into(),
                        proxy: "Proxy".into(),
                        size: -1,
                    },
                    RuleEntry {
                        kind: "DOMAIN-SUFFIX".into(),
                        payload: "apple.com".into(),
                        proxy: "DIRECT".into(),
                        size: -1,
                    },
                    RuleEntry {
                        kind: "PROCESS-NAME".into(),
                        payload: "curl".into(),
                        proxy: "DIRECT".into(),
                        size: -1,
                    },
                    RuleEntry {
                        kind: "MATCH".into(),
                        payload: String::new(),
                        proxy: "Proxy".into(),
                        size: -1,
                    },
                ]
                .into();
                v.state.rules_revision += 1;
                assert!(Arc::ptr_eq(
                    &v.state.rules,
                    &TestProbeContext::from(&v.state).rules
                ));
                v.state.proxies = Arc::new(ProxySnapshot {
                    groups: vec![ProxyGroup {
                        name: "Proxy".into(),
                        kind: "Selector".into(),
                        selected: Some("🇸🇬 15 新加坡-专线".into()),
                        members: vec!["🇸🇬 15 新加坡-专线".into()],
                    }],
                    proxies: Default::default(),
                });
                v.state.proxy_revision += 1;
                v.state.proxy_topology_revision += 1;
                v.navigate(Page::Test, cx);
                v.sync_test_page(cx);
                cx.notify();
            });
        });
        cx.run_until_parked();

        let topbar = cx.debug_bounds("test-topbar").unwrap();
        let provider_selector = cx.debug_bounds("test-ip-provider-selector").unwrap();
        let retest_btn = cx.debug_bounds("test-retest-all").unwrap();
        let direct_bar = cx.debug_bounds("test-direct-header-bar").unwrap();
        let proxy_bar = cx.debug_bounds("test-proxy-header-bar").unwrap();
        assert!(cx.debug_bounds("test-ip-provider-bar").is_none());
        assert!(provider_selector.top() >= topbar.top() - px(0.5));
        assert!(provider_selector.bottom() <= topbar.bottom() + px(0.5));
        assert!(provider_selector.right() <= retest_btn.left() + px(0.5));
        assert!(
            (provider_selector.size.height - px(metrics::TOOLBAR_CONTROL_HEIGHT)).abs() < px(0.5)
        );
        assert!((direct_bar.top() - proxy_bar.top()).abs() < px(0.5));
        assert!((direct_bar.bottom() - proxy_bar.bottom()).abs() < px(0.5));
        assert!((direct_bar.size.height - px(OUTBOUND_BAR_HEIGHT)).abs() < px(0.5));
        assert!((proxy_bar.size.height - px(OUTBOUND_BAR_HEIGHT)).abs() < px(0.5));

        let initial_outbound = cx.debug_bounds("test-outbound-section").unwrap();
        let initial_multi = cx.debug_bounds("test-multi-source-strip").unwrap();
        let initial_grid = cx.debug_bounds("test-sites-grid").unwrap();

        let assert_zero_jitter = |cx: &mut VisualTestContext, stage: &str| {
            let outbound = cx.debug_bounds("test-outbound-section").unwrap();
            let multi = cx.debug_bounds("test-multi-source-strip").unwrap();
            let grid = cx.debug_bounds("test-sites-grid").unwrap();
            let multi_cell = cx.debug_bounds("test-multi-source-cell-0").unwrap();
            assert!(
                (outbound.size.height - initial_outbound.size.height).abs() < px(0.5),
                "{stage}: outbound height shifted from {:?} to {:?}",
                initial_outbound.size.height,
                outbound.size.height
            );
            assert!(
                (multi.size.height - initial_multi.size.height).abs() < px(0.5),
                "{stage}: multi-source strip height shifted from {:?} to {:?}",
                initial_multi.size.height,
                multi.size.height
            );
            assert!(
                (multi_cell.size.height - px(MULTI_SOURCE_CELL_HEIGHT)).abs() < px(0.5),
                "{stage}: multi-source cell height {:?} != {MULTI_SOURCE_CELL_HEIGHT}",
                multi_cell.size.height
            );
            assert!(
                (grid.top() - initial_grid.top()).abs() < px(0.5),
                "{stage}: sites grid top shifted from {:?} to {:?}",
                initial_grid.top(),
                grid.top()
            );
        };

        // Stage 1: Probing started.
        cx.update(|_, cx| {
            test_page.update(cx, |page, cx| {
                page.direct_probing = true;
                page.proxy_probing = true;
                page.multi_probing = true;
                cx.notify();
            });
        });
        cx.run_until_parked();
        assert_zero_jitter(cx, "probing");

        // Stage 2: Direct IPv4 arrives with long ISP name; Proxy still probing.
        cx.update(|_, cx| {
            test_page.update(cx, |page, cx| {
                page.direct_probing = false;
                page.direct_outbound = Some(OutboundIpPair {
                    ipv4: Some(IpEndpointInfo {
                        ip: "203.0.113.42".into(),
                        country: Some("China".into()),
                        country_code: Some("CN".into()),
                        city: Some("Shanghai".into()),
                        asn: Some("AS4134".into()),
                        isp: Some(
                            "China Telecom Very Long Autonomous System Backbone Network Co., Ltd."
                                .into(),
                        ),
                        latency_ms: Some(45),
                        error: None,
                    }),
                    ipv6: None,
                    error: None,
                });
                cx.notify();
            });
        });
        cx.run_until_parked();
        assert_zero_jitter(cx, "direct_ipv4_loaded");

        // Stage 3: Proxy IPv4 + IPv6 and multi-source probes arrive.
        cx.update(|_, cx| {
            test_page.update(cx, |page, cx| {
                page.proxy_probing = false;
                page.multi_probing = false;
                page.proxy_outbound = Some(OutboundIpPair {
                    ipv4: Some(IpEndpointInfo {
                        ip: "198.51.100.7".into(),
                        country: Some("Singapore".into()),
                        country_code: Some("SG".into()),
                        city: Some("Singapore".into()),
                        asn: Some("AS16509".into()),
                        isp: Some("Amazon Data Services Singapore".into()),
                        latency_ms: Some(118),
                        error: None,
                    }),
                    ipv6: Some(IpEndpointInfo {
                        ip: "2406:da18:88a:3304:abcd:ef01:2345:6789".into(),
                        country: Some("Singapore".into()),
                        country_code: Some("SG".into()),
                        city: Some("Singapore".into()),
                        asn: Some("AS16509".into()),
                        isp: Some("Amazon Data Services Singapore".into()),
                        latency_ms: Some(122),
                        error: None,
                    }),
                    error: None,
                });
                page.multi_sources = vec![
                    MultiSourceProbe {
                        name: "Cloudflare".into(),
                        ip: Some("198.51.100.7".into()),
                        location: Some("SG".into()),
                        colo: Some("SIN".into()),
                        route_tag: "RULE".into(),
                        latency_ms: Some(90),
                        error: None,
                    },
                    MultiSourceProbe {
                        name: "IPinfo.io".into(),
                        ip: Some("198.51.100.7".into()),
                        location: Some("SG".into()),
                        colo: None,
                        route_tag: "PROXY".into(),
                        latency_ms: Some(110),
                        error: None,
                    },
                    MultiSourceProbe {
                        name: "ip.sb".into(),
                        ip: Some("198.51.100.7".into()),
                        location: Some("SG".into()),
                        colo: None,
                        route_tag: "DIRECT".into(),
                        latency_ms: Some(64),
                        error: None,
                    },
                    MultiSourceProbe {
                        name: "DNS".into(),
                        ip: None,
                        location: None,
                        colo: Some("SIN".into()),
                        route_tag: "RULE".into(),
                        latency_ms: Some(85),
                        error: None,
                    },
                ];
                cx.notify();
            });
        });
        cx.run_until_parked();
        assert_zero_jitter(cx, "all_loaded");

        assert!(cx.debug_bounds("test-mask-ip").is_none());
        for selector in [
            "test-site-brand-icon-builtin-cloudflare",
            "test-site-brand-icon-builtin-github",
            "test-site-brand-icon-builtin-google",
            "test-site-brand-icon-builtin-youtube",
            "test-site-brand-icon-builtin-apple",
            "test-site-brand-icon-builtin-openai",
            "test-site-brand-icon-builtin-claude",
            "test-site-brand-icon-builtin-meta",
        ] {
            assert!(
                cx.debug_bounds(selector).is_some(),
                "missing brand icon for {selector}"
            );
        }

        // Deterministic-only route badges & clean cards.
        assert!(
            cx.debug_bounds("test-site-route-badge-builtin-github")
                .is_some()
        );
        assert!(cx.debug_bounds("test-site-node-builtin-github").is_some());
        assert!(
            cx.debug_bounds("test-site-route-badge-builtin-apple")
                .is_some()
        );
        assert!(cx.debug_bounds("test-site-node-builtin-apple").is_none());
        assert!(
            cx.debug_bounds("test-site-route-badge-builtin-google")
                .is_none()
        );
        assert!(cx.debug_bounds("test-site-node-builtin-google").is_none());
        assert!(cx.debug_bounds("test-multi-route-badge-0").is_none());
        assert!(cx.debug_bounds("test-multi-route-badge-1").is_some());
        assert!(cx.debug_bounds("test-multi-route-badge-2").is_some());
        assert!(cx.debug_bounds("test-multi-route-badge-3").is_none());
        for (cell_id, refresh_id) in [
            ("test-multi-source-cell-0", "test-multi-source-refresh-0"),
            ("test-multi-source-cell-1", "test-multi-source-refresh-1"),
            ("test-multi-source-cell-2", "test-multi-source-refresh-2"),
            ("test-multi-source-cell-3", "test-multi-source-refresh-3"),
        ] {
            let cell = cx
                .debug_bounds(cell_id)
                .unwrap_or_else(|| panic!("missing multi-source cell {cell_id}"));
            assert!(
                cx.debug_bounds(refresh_id).is_none(),
                "per-card refresh button {refresh_id} should stay hidden until hovered"
            );
            cx.simulate_mouse_move(cell.center(), None, Modifiers::default());
            cx.run_until_parked();
            let refresh_bounds = cx
                .debug_bounds(refresh_id)
                .unwrap_or_else(|| panic!("missing per-card refresh button {refresh_id} on hover"));
            assert!((refresh_bounds.size.width - px(20.)).abs() < px(0.5));
            assert!((refresh_bounds.size.height - px(20.)).abs() < px(0.5));
        }
        // Hovering a site connectivity card reveals a retest button with the same 20x20 size.
        let site_cell = cx
            .debug_bounds("test-site-cell-builtin-github")
            .expect("GitHub site card must mount");
        cx.simulate_mouse_move(site_cell.center(), None, Modifiers::default());
        cx.run_until_parked();
        let site_retest = cx
            .debug_bounds("test-site-retest-builtin-github")
            .expect("GitHub site retest button must mount on hover");
        assert!((site_retest.size.width - px(20.)).abs() < px(0.5));
        assert!((site_retest.size.height - px(20.)).abs() < px(0.5));
        let filter_group = cx
            .debug_bounds("test-site-filter-group")
            .expect("site filter segmented control group must mount");
        assert!((filter_group.size.height - px(metrics::TOOLBAR_CONTROL_HEIGHT)).abs() < px(0.5));

        // 4-column site grid alignment: row 0 (4 cards) and row 1 (4 cards) form a full 2x4 grid.
        let grid = cx.debug_bounds("test-sites-grid").unwrap();
        let slot_pairs = [
            ("test-site-slot-0-0", "test-site-slot-1-0"),
            ("test-site-slot-0-1", "test-site-slot-1-1"),
            ("test-site-slot-0-2", "test-site-slot-1-2"),
            ("test-site-slot-0-3", "test-site-slot-1-3"),
        ];
        for (col, (top_sel, bottom_sel)) in slot_pairs.into_iter().enumerate() {
            let top = cx.debug_bounds(top_sel).unwrap();
            let bottom = cx.debug_bounds(bottom_sel).unwrap();
            assert!(
                (top.left() - bottom.left()).abs() < px(0.5),
                "col {col} left mismatch: {:?} vs {:?}",
                top.left(),
                bottom.left()
            );
            assert!(
                (top.right() - bottom.right()).abs() < px(0.5),
                "col {col} right mismatch: {:?} vs {:?}",
                top.right(),
                bottom.right()
            );
            assert!(
                (top.size.width - bottom.size.width).abs() < px(0.5),
                "col {col} width mismatch: {:?} vs {:?}",
                top.size.width,
                bottom.size.width
            );
        }
        let col0 = cx.debug_bounds("test-site-slot-0-0").unwrap();
        let col3 = cx.debug_bounds("test-site-slot-0-3").unwrap();
        assert!((col0.left() - grid.left()).abs() < px(0.5));
        assert!((col3.right() - grid.right()).abs() < px(0.5));
    }

    #[gpui_kit::test]
    fn route_probe_aligns_controls_and_hides_undetermined_rows_unless_mihomo_connection_matches(
        cx: &mut TestAppContext,
    ) {
        use crate::domain::ConnectionSnapshot;
        use gpui_kit::component::Root;
        use std::{cell::RefCell, rc::Rc, sync::mpsc};

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_reduce_motion(true);
        });
        let (tx, _rx) = mpsc::sync_channel(32);
        let holder = Rc::new(RefCell::new(None));
        let copy = holder.clone();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| MainView::new(tx, window, cx));
            *copy.borrow_mut() = Some(view.clone());
            Root::new(view, window, cx)
        });
        let view = holder.borrow().clone().unwrap();
        let test_page = cx.update(|_, cx| view.read(cx).test_page.clone());
        cx.simulate_resize(size(px(1200.), px(800.)));

        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.navigate(Page::Test, cx);
                cx.notify();
            });
            test_page.update(cx, |page, cx| {
                page.active_tab = TestTab::RouteProbe;
                page.route_probe_result = Some(RouteProbeResult {
                    target: "www.google.com".into(),
                    matched_rule: "Dynamic (PROCESS-NAME)".into(),
                    outbound_chain: String::new(),
                    route_kind: SiteRouteKind::Rule,
                    status_code: Some(200),
                    latency_ms: Some(92),
                    error: None,
                });
                cx.notify();
            });
        });
        cx.run_until_parked();

        let input_bounds = cx.debug_bounds("test-route-probe-input").unwrap();
        let btn_bounds = cx.debug_bounds("test-route-probe-run").unwrap();
        assert!((input_bounds.top() - btn_bounds.top()).abs() < px(0.5));
        assert!((input_bounds.bottom() - btn_bounds.bottom()).abs() < px(0.5));
        assert!((input_bounds.size.height - px(ROUTE_PROBE_CONTROL_HEIGHT)).abs() < px(0.5));
        assert!((btn_bounds.size.height - px(ROUTE_PROBE_CONTROL_HEIGHT)).abs() < px(0.5));

        assert!(cx.debug_bounds("test-route-probe-row-target").is_some());
        assert!(cx.debug_bounds("test-route-probe-row-rule").is_none());
        assert!(cx.debug_bounds("test-route-probe-row-chain").is_none());
        assert!(cx.debug_bounds("test-route-probe-row-status").is_some());

        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state.connections = Some(Arc::new(ConnectionSnapshot {
                    upload_total: 0,
                    download_total: 0,
                    connection_count: 1,
                    connections: vec![Connection {
                        id: "probe-conn".into(),
                        host: "www.google.com".into(),
                        start: "2026-12-25T14:55:00Z".into(),
                        rule: "DOMAIN-SUFFIX".into(),
                        rule_payload: "google.com".into(),
                        chains: vec![
                            "🇸🇬 15 新加坡-专线".into(),
                            "自动选择".into(),
                            "示例代理.example".into(),
                        ],
                        ..Connection::default()
                    }],
                }));
                cx.notify();
            });
        });
        cx.run_until_parked();

        assert!(cx.debug_bounds("test-route-probe-row-target").is_some());
        assert!(cx.debug_bounds("test-route-probe-row-rule").is_some());
        assert!(cx.debug_bounds("test-route-probe-row-chain").is_some());
        assert!(cx.debug_bounds("test-route-probe-row-status").is_some());
    }

    #[gpui_kit::test]
    fn daemon_cache_fresh_skips_reprobe_and_stale_or_changed_revalidates_in_background(
        cx: &mut TestAppContext,
    ) {
        use crate::domain::{
            ApplicationSettings, ApplicationSettingsSnapshot, NetworkContext, NetworkSceneStatus,
            ProxyGroup,
        };
        use gpui_kit::component::Root;
        use std::{cell::RefCell, rc::Rc, sync::mpsc};

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_reduce_motion(true);
        });
        let (tx, _rx) = mpsc::sync_channel(32);
        let holder = Rc::new(RefCell::new(None));
        let copy = holder.clone();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| MainView::new(tx, window, cx));
            *copy.borrow_mut() = Some(view.clone());
            Root::new(view, window, cx)
        });
        let view = holder.borrow().clone().unwrap();
        let test_page = cx.update(|_, cx| view.read(cx).test_page.clone());
        cx.simulate_resize(size(px(1200.), px(800.)));

        let now_ms = current_unix_ms();
        let mut gh = SiteProbeResult::new("builtin-github");
        gh.record_probe(Some(58), true, None, SiteRouteKind::Proxy, "SG-01".into());
        let base_fp = NetworkTestCacheFingerprint::build(
            Some("daily"),
            Some(RunMode::Rule),
            Some("SG-01"),
            "Wi-Fi · Office",
            &IpProviderSettings::default(),
        );
        let fresh_snapshot = NetworkTestCacheSnapshot {
            fingerprint: base_fp.clone(),
            updated_at_ms: now_ms - 120_000,
            direct: OutboundIpPair {
                ipv4: Some(IpEndpointInfo {
                    ip: "203.0.113.20".into(),
                    country_code: Some("CN".into()),
                    city: Some("Shanghai".into()),
                    latency_ms: Some(25),
                    ..IpEndpointInfo::default()
                }),
                ..OutboundIpPair::default()
            },
            proxy: OutboundIpPair {
                ipv4: Some(IpEndpointInfo {
                    ip: "198.51.100.20".into(),
                    country_code: Some("SG".into()),
                    city: Some("Singapore".into()),
                    latency_ms: Some(72),
                    ..IpEndpointInfo::default()
                }),
                ..OutboundIpPair::default()
            },
            multi_source: Vec::new(),
            sites: vec![gh],
        };

        // 1. Fresh cache (< 5 min, same fingerprint): hydrates immediately, skips auto-reprobe, shows cache pill.
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state.selected_profile = Some(ProfileId::parse("daily").unwrap());
                v.state.mode = Some(RunMode::Rule);
                v.state.proxies = Arc::new(ProxySnapshot {
                    groups: vec![ProxyGroup {
                        name: "Proxy".into(),
                        kind: "Selector".into(),
                        selected: Some("SG-01".into()),
                        members: vec!["SG-01".into(), "JP-01".into()],
                    }],
                    proxies: Default::default(),
                });
                v.state.application_settings = Some(ApplicationSettingsSnapshot {
                    settings: ApplicationSettings::default(),
                    data_directory: "/tmp/verge-test-cache".into(),
                    app_version: None,
                    network_scene_status: NetworkSceneStatus {
                        context: NetworkContext {
                            primary_service: Some("Wi-Fi".into()),
                            primary_interface: Some("en0".into()),
                            wifi_ssid: Some("Office".into()),
                        },
                        ..NetworkSceneStatus::default()
                    },
                });
                v.navigate(Page::Test, cx);
                let main_view = cx.entity().downgrade();
                let state_ref = &v.state;
                v.test_page.update(cx, |page, cx| {
                    let live_fp = build_live_cache_fingerprint(state_ref, &page.ip_provider);
                    assert_eq!(live_fp, base_fp);
                    let freshness = page.apply_daemon_cache_snapshot(
                        Some(&fresh_snapshot),
                        live_fp,
                        now_ms,
                        state_ref,
                        main_view,
                        cx,
                    );
                    assert!(matches!(freshness, NetworkTestCacheFreshness::Fresh { .. }));
                    assert!(!page.is_probing_all());
                    assert!(!page.revalidating_in_background);
                    assert_eq!(
                        page.direct_outbound
                            .as_ref()
                            .and_then(|pair| pair.ipv4.as_ref())
                            .map(|ep| ep.ip.as_str()),
                        Some("203.0.113.20")
                    );
                    assert_eq!(
                        page.site_results
                            .get("builtin-github")
                            .and_then(|res| res.latest_ms),
                        Some(58)
                    );
                });
                cx.notify();
            });
        });
        cx.run_until_parked();
        assert!(
            cx.debug_bounds("test-cache-badge").is_some(),
            "fresh daemon cache must display subtle cache timestamp pill"
        );

        // 2. Stale cache (>= 5 min) or fingerprint change: keeps cached data visible while revalidating in background.
        let stale_snapshot = NetworkTestCacheSnapshot {
            updated_at_ms: now_ms - NETWORK_TEST_CACHE_TTL_MS - 1_000,
            ..fresh_snapshot.clone()
        };
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                let main_view = cx.entity().downgrade();
                let state_ref = &v.state;
                v.test_page.update(cx, |page, cx| {
                    let live_fp = build_live_cache_fingerprint(state_ref, &page.ip_provider);
                    let freshness = page.apply_daemon_cache_snapshot(
                        Some(&stale_snapshot),
                        live_fp,
                        now_ms,
                        state_ref,
                        main_view,
                        cx,
                    );
                    assert_eq!(
                        freshness,
                        NetworkTestCacheFreshness::StaleWhileRevalidate {
                            age_ms: NETWORK_TEST_CACHE_TTL_MS + 1_000,
                            fingerprint_changed: false,
                        }
                    );
                    assert!(page.revalidating_in_background);
                    assert!(page.is_probing_all());
                    assert_eq!(
                        page.direct_outbound
                            .as_ref()
                            .and_then(|pair| pair.ipv4.as_ref())
                            .map(|ep| ep.ip.as_str()),
                        Some("203.0.113.20"),
                        "stale-while-revalidate must keep previous cached IP visible without blank flash"
                    );
                    page.invalidate_in_flight_probes();
                });
            });
        });

        // 3. Fingerprint changed (node switched from SG-01 to JP-01) within TTL triggers stale-while-revalidate.
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state.proxies = Arc::new(ProxySnapshot {
                    groups: vec![ProxyGroup {
                        name: "Proxy".into(),
                        kind: "Selector".into(),
                        selected: Some("JP-01".into()),
                        members: vec!["SG-01".into(), "JP-01".into()],
                    }],
                    proxies: Default::default(),
                });
                let main_view = cx.entity().downgrade();
                let state_ref = &v.state;
                v.test_page.update(cx, |page, cx| {
                    let live_fp = build_live_cache_fingerprint(state_ref, &page.ip_provider);
                    let freshness = page.apply_daemon_cache_snapshot(
                        Some(&fresh_snapshot),
                        live_fp,
                        now_ms,
                        state_ref,
                        main_view,
                        cx,
                    );
                    assert_eq!(
                        freshness,
                        NetworkTestCacheFreshness::StaleWhileRevalidate {
                            age_ms: 120_000,
                            fingerprint_changed: true,
                        }
                    );
                    assert!(page.revalidating_in_background);
                    assert!(page.is_probing_all());
                    page.invalidate_in_flight_probes();
                });
            });
        });

        // 4. Empty cache starts a normal full probe (not background revalidation).
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                let main_view = cx.entity().downgrade();
                let state_ref = &v.state;
                v.test_page.update(cx, |page, cx| {
                    let live_fp = build_live_cache_fingerprint(state_ref, &page.ip_provider);
                    let freshness = page.apply_daemon_cache_snapshot(
                        None, live_fp, now_ms, state_ref, main_view, cx,
                    );
                    assert_eq!(freshness, NetworkTestCacheFreshness::Empty);
                    assert!(!page.revalidating_in_background);
                    assert!(page.is_probing_all());
                    page.invalidate_in_flight_probes();
                });
            });
        });

        // Keep test_page referenced cleanly.
        assert!(cx.read_entity(&test_page, |page, _| page.cache_checked));
    }

    #[gpui_kit::test]
    fn clicking_site_card_jumps_to_route_probe_populates_host_and_runs_probe(
        cx: &mut TestAppContext,
    ) {
        use crate::domain::ProxyGroup;
        use gpui_kit::component::Root;
        use std::{cell::RefCell, rc::Rc, sync::mpsc};

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_reduce_motion(true);
        });
        let (tx, _rx) = mpsc::sync_channel(32);
        let holder = Rc::new(RefCell::new(None));
        let copy = holder.clone();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| MainView::new(tx, window, cx));
            *copy.borrow_mut() = Some(view.clone());
            Root::new(view, window, cx)
        });
        let view = holder.borrow().clone().unwrap();
        let test_page = cx.update(|_, cx| view.read(cx).test_page.clone());
        cx.simulate_resize(size(px(1200.), px(800.)));

        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.state.mode = Some(RunMode::Rule);
                v.state.rules = vec![
                    RuleEntry {
                        kind: "DOMAIN-SUFFIX".into(),
                        payload: "github.com".into(),
                        proxy: "Proxy".into(),
                        size: -1,
                    },
                    RuleEntry {
                        kind: "DOMAIN-SUFFIX".into(),
                        payload: "claude.ai".into(),
                        proxy: "Proxy".into(),
                        size: -1,
                    },
                    RuleEntry {
                        kind: "MATCH".into(),
                        payload: String::new(),
                        proxy: "DIRECT".into(),
                        size: -1,
                    },
                ]
                .into();
                v.state.proxies = Arc::new(ProxySnapshot {
                    groups: vec![ProxyGroup {
                        name: "Proxy".into(),
                        kind: "Selector".into(),
                        selected: Some("SG-01".into()),
                        members: vec!["SG-01".into()],
                    }],
                    proxies: Default::default(),
                });
                v.navigate(Page::Test, cx);
                cx.notify();
            });
        });
        cx.run_until_parked();

        // Click GitHub site card -> switches to Route Probe tab, fills "github.com", runs probe_route.
        let github_card = cx
            .debug_bounds("test-site-cell-builtin-github")
            .expect("GitHub site card must mount");
        cx.simulate_click(github_card.center(), Modifiers::default());
        cx.run_until_parked();

        let (active_tab, input_val, probe_result) = cx.read_entity(&test_page, |page, cx| {
            (
                page.active_tab,
                page.probe_input.read(cx).value().to_string(),
                page.route_probe_result.clone(),
            )
        });
        assert_eq!(active_tab, TestTab::RouteProbe);
        assert_eq!(input_val, "github.com");
        let res = probe_result.expect("clicking site card must trigger route probe immediately");
        assert_eq!(res.target, "github.com");
        assert_eq!(res.route_kind, SiteRouteKind::Proxy);
        assert_eq!(res.matched_rule, "DOMAIN-SUFFIX, github.com (#1)");

        // Switch back to Overview and click the new Claude card -> fills "claude.ai" and runs probe_route.
        let overview_tab = cx
            .debug_bounds("test-tab-overview")
            .expect("Overview tab button must mount");
        cx.simulate_click(overview_tab.center(), Modifiers::default());
        cx.run_until_parked();

        let claude_card = cx
            .debug_bounds("test-site-cell-builtin-claude")
            .expect("Claude site card must mount");
        cx.simulate_click(claude_card.center(), Modifiers::default());
        cx.run_until_parked();

        let (active_tab, input_val, probe_result) = cx.read_entity(&test_page, |page, cx| {
            (
                page.active_tab,
                page.probe_input.read(cx).value().to_string(),
                page.route_probe_result.clone(),
            )
        });
        assert_eq!(active_tab, TestTab::RouteProbe);
        assert_eq!(input_val, "claude.ai");
        let res = probe_result.expect("clicking Claude card must trigger route probe immediately");
        assert_eq!(res.target, "claude.ai");
        assert_eq!(res.route_kind, SiteRouteKind::Proxy);
        assert_eq!(res.matched_rule, "DOMAIN-SUFFIX, claude.ai (#2)");
    }

    #[test]
    fn local_network_formatting_helpers_cover_interface_and_dns_list() {
        let with_both = LocalNetworkSnapshot {
            interface_name: Some("en0".into()),
            wifi_ssid: Some("Office-5G".into()),
            ..LocalNetworkSnapshot::default()
        };
        assert_eq!(
            format_local_network_interface(&with_both).as_deref(),
            Some("Office-5G · en0")
        );

        let iface_only = LocalNetworkSnapshot {
            interface_name: Some("en0".into()),
            ..LocalNetworkSnapshot::default()
        };
        assert_eq!(
            format_local_network_interface(&iface_only).as_deref(),
            Some("en0")
        );

        let empty = LocalNetworkSnapshot::default();
        assert_eq!(format_local_network_interface(&empty), None);

        assert!(normalize_local_dns_servers(&[]).is_empty());
        assert_eq!(
            normalize_local_dns_servers(&[
                " fe80::1%en0 ".into(),
                "".into(),
                "192.168.1.1".into(),
                "1.1.1.1".into(),
            ]),
            vec![
                "fe80::1%en0".to_owned(),
                "192.168.1.1".to_owned(),
                "1.1.1.1".to_owned(),
            ]
        );
    }

    #[gpui_kit::test]
    fn local_network_section_sits_at_top_with_topbar_provider_and_copies_ips(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::component::Root;
        use std::{cell::RefCell, rc::Rc, sync::mpsc};

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_reduce_motion(true);
        });
        let (tx, _rx) = mpsc::sync_channel(32);
        let holder = Rc::new(RefCell::new(None));
        let copy = holder.clone();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| MainView::new(tx, window, cx));
            *copy.borrow_mut() = Some(view.clone());
            Root::new(view, window, cx)
        });
        let view = holder.borrow().clone().unwrap();
        let test_page = cx.update(|_, cx| view.read(cx).test_page.clone());
        cx.simulate_resize(size(px(1200.), px(800.)));

        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.navigate(Page::Test, cx);
                cx.notify();
            });
            test_page.update(cx, |page, cx| {
                page.local_network = Some(LocalNetworkSnapshot {
                    interface_name: Some("en0".into()),
                    wifi_ssid: Some("Office-5G".into()),
                    lan_ipv4: Some("192.168.1.24".into()),
                    local_ipv6: None,
                    dns_servers: vec!["fe80::1%en0".into(), "192.168.1.1".into(), "1.1.1.1".into()],
                    ..LocalNetworkSnapshot::default()
                });
                cx.notify();
            });
        });
        cx.run_until_parked();

        assert!(cx.debug_bounds("test-ip-provider-bar").is_none());
        let topbar = cx.debug_bounds("test-topbar").unwrap();
        let provider_selector = cx.debug_bounds("test-ip-provider-selector").unwrap();
        let retest_btn = cx.debug_bounds("test-retest-all").unwrap();
        let local_section = cx.debug_bounds("test-local-network-strip").unwrap();
        let direct_bar = cx.debug_bounds("test-direct-header-bar").unwrap();

        assert!(provider_selector.top() >= topbar.top() - px(0.5));
        assert!(provider_selector.bottom() <= topbar.bottom() + px(0.5));
        assert!(provider_selector.right() <= retest_btn.left() + px(0.5));
        assert!(
            (provider_selector.size.height - px(metrics::TOOLBAR_CONTROL_HEIGHT)).abs() < px(0.5)
        );
        assert!((local_section.top() - topbar.bottom()).abs() < px(1.0));
        assert!(local_section.bottom() <= direct_bar.top() + px(0.5));
        assert!(
            cx.debug_bounds("test-local-network-accent").is_none(),
            "left vertical accent bar must be removed from Local Network header"
        );
        assert!(
            cx.debug_bounds("test-local-network-iface-selector")
                .is_none(),
            "single interface must not render dropdown selector"
        );

        let col_iface = cx.debug_bounds("test-local-net-interface").unwrap();
        let col_v4 = cx.debug_bounds("test-local-net-v4").unwrap();
        let col_v6 = cx.debug_bounds("test-local-net-v6").unwrap();
        let col_dns = cx.debug_bounds("test-local-net-dns").unwrap();
        assert!(col_iface.right() <= col_v4.left() + px(0.5));
        assert!(col_v4.right() <= col_v6.left() + px(0.5));
        assert!(col_v6.right() <= col_dns.left() + px(0.5));
        assert!(cx.debug_bounds("test-local-net-ipv6-none").is_some());
        assert!(cx.debug_bounds("test-local-net-copy-v6").is_none());
        assert!(cx.debug_bounds("test-local-net-dns-value").is_some());

        let copy_v4 = cx.debug_bounds("test-local-net-copy-v4").unwrap();
        cx.simulate_click(copy_v4.center(), Modifiers::default());
        cx.run_until_parked();
        cx.update(|_, cx| {
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().as_deref(),
                Some("192.168.1.24")
            );
        });

        cx.update(|_, cx| {
            test_page.update(cx, |page, cx| {
                page.local_network.as_mut().unwrap().local_ipv6 =
                    Some("2406:da18:88a:3304:abcd:ef01:2345:6789".into());
                cx.notify();
            });
        });
        cx.run_until_parked();

        assert!(cx.debug_bounds("test-local-net-ipv6-none").is_none());
        assert!(cx.debug_bounds("test-local-net-v6-value").is_some());
        let copy_v6 = cx.debug_bounds("test-local-net-copy-v6").unwrap();
        cx.simulate_click(copy_v6.center(), Modifiers::default());
        cx.run_until_parked();
        cx.update(|_, cx| {
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().as_deref(),
                Some("2406:da18:88a:3304:abcd:ef01:2345:6789")
            );
        });

        // Multi-NIC snapshot shows interface selector and switching updates displayed IP/DNS.
        cx.update(|_, cx| {
            test_page.update(cx, |page, cx| {
                page.local_network = Some(LocalNetworkSnapshot {
                    interface_name: Some("en0".into()),
                    wifi_ssid: Some("Office-5G".into()),
                    lan_ipv4: Some("192.168.1.24".into()),
                    local_ipv6: None,
                    dns_servers: vec!["192.168.1.1".into()],
                    interfaces: vec![
                        LocalNetworkInterface {
                            name: "en0".into(),
                            wifi_ssid: Some("Office-5G".into()),
                            lan_ipv4: Some("192.168.1.24".into()),
                            local_ipv6: None,
                            dns_servers: vec!["192.168.1.1".into()],
                            is_primary: true,
                        },
                        LocalNetworkInterface {
                            name: "en1".into(),
                            wifi_ssid: None,
                            lan_ipv4: Some("10.0.0.42".into()),
                            local_ipv6: Some("fd00::42".into()),
                            dns_servers: vec!["1.1.1.1".into()],
                            is_primary: false,
                        },
                    ],
                });
                page.selected_local_interface = Some("en1".into());
                cx.notify();
            });
        });
        cx.run_until_parked();

        assert!(
            cx.debug_bounds("test-local-network-iface-selector")
                .is_some(),
            "multi-NIC snapshot must mount interface dropdown selector"
        );
        let copy_v4_en1 = cx.debug_bounds("test-local-net-copy-v4").unwrap();
        cx.simulate_click(copy_v4_en1.center(), Modifiers::default());
        cx.run_until_parked();
        cx.update(|_, cx| {
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().as_deref(),
                Some("10.0.0.42")
            );
        });

        // Auto preset label must not include "(默认)" / "(Default)".
        assert_eq!(
            ip_provider_preset_label(IpProviderKind::Auto, Lang::ZhCn),
            "自动"
        );
        assert_eq!(
            ip_provider_preset_label(IpProviderKind::Auto, Lang::En),
            "Auto"
        );

        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.navigate(Page::Rules, cx);
                v.open_route_probe_page(cx);
            });
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            assert_eq!(view.read(cx).state.page, Page::Test);
            assert_eq!(test_page.read(cx).active_tab, TestTab::RouteProbe);
        });
        assert!(cx.debug_bounds("test-ip-provider-selector").is_none());
    }

    #[gpui_kit::test]
    fn single_multi_source_refresh_updates_only_target_card_and_ignores_stale_generation(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::component::Root;
        use std::{cell::RefCell, rc::Rc, sync::mpsc};

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_reduce_motion(true);
        });
        let (tx, _rx) = mpsc::sync_channel(32);
        let holder = Rc::new(RefCell::new(None));
        let copy = holder.clone();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| MainView::new(tx, window, cx));
            *copy.borrow_mut() = Some(view.clone());
            Root::new(view, window, cx)
        });
        let view = holder.borrow().clone().unwrap();
        let test_page = cx.update(|_, cx| view.read(cx).test_page.clone());
        cx.simulate_resize(size(px(1200.), px(800.)));

        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.navigate(Page::Test, cx);
                cx.notify();
            });
            test_page.update(cx, |page, cx| {
                page.multi_sources = vec![
                    MultiSourceProbe {
                        name: "Cloudflare".into(),
                        ip: Some("1.1.1.1".into()),
                        location: Some("SG".into()),
                        colo: Some("SIN".into()),
                        route_tag: "PROXY".into(),
                        latency_ms: Some(80),
                        error: None,
                    },
                    MultiSourceProbe {
                        name: "IPinfo.io".into(),
                        ip: Some("2.2.2.2".into()),
                        location: Some("JP".into()),
                        colo: None,
                        route_tag: "PROXY".into(),
                        latency_ms: Some(95),
                        error: None,
                    },
                    MultiSourceProbe {
                        name: "ip.sb".into(),
                        ip: Some("3.3.3.3".into()),
                        location: Some("US".into()),
                        colo: None,
                        route_tag: "DIRECT".into(),
                        latency_ms: Some(60),
                        error: None,
                    },
                    MultiSourceProbe {
                        name: "DNS".into(),
                        ip: None,
                        location: None,
                        colo: Some("NRT".into()),
                        route_tag: "PROXY".into(),
                        latency_ms: Some(70),
                        error: None,
                    },
                ];
                let gen_1 = page.next_multi_source_gen("ip.sb");
                let gen_2 = page.next_multi_source_gen("ip.sb");
                assert!(
                    !page.apply_multi_source_if_current(
                        MultiSourceProbe {
                            name: "ip.sb".into(),
                            ip: Some("9.9.9.9".into()),
                            route_tag: "DIRECT".into(),
                            latency_ms: Some(12),
                            ..MultiSourceProbe::default()
                        },
                        gen_1,
                    ),
                    "stale generation must be rejected"
                );
                assert!(page.apply_multi_source_if_current(
                    MultiSourceProbe {
                        name: "ip.sb".into(),
                        ip: Some("4.4.4.4".into()),
                        location: Some("HK".into()),
                        route_tag: "PROXY".into(),
                        latency_ms: Some(42),
                        ..MultiSourceProbe::default()
                    },
                    gen_2,
                ));
                assert_eq!(page.multi_sources.len(), 4);
                assert_eq!(page.multi_sources[0].ip.as_deref(), Some("1.1.1.1"));
                assert_eq!(page.multi_sources[1].ip.as_deref(), Some("2.2.2.2"));
                assert_eq!(page.multi_sources[2].name, "ip.sb");
                assert_eq!(page.multi_sources[2].ip.as_deref(), Some("4.4.4.4"));
                assert_eq!(page.multi_sources[2].location.as_deref(), Some("HK"));
                assert_eq!(page.multi_sources[3].colo.as_deref(), Some("NRT"));
                cx.notify();
            });
        });
        cx.run_until_parked();

        // Hovering card 2 (ip.sb) reveals its refresh button, then clicking runs only that single source.
        assert!(cx.debug_bounds("test-multi-source-refresh-2").is_none());
        let ipsb_cell = cx
            .debug_bounds("test-multi-source-cell-2")
            .expect("ip.sb card must mount");
        cx.simulate_mouse_move(ipsb_cell.center(), None, Modifiers::default());
        cx.run_until_parked();
        let refresh_ipsb = cx
            .debug_bounds("test-multi-source-refresh-2")
            .expect("ip.sb per-card refresh button must mount on hover");
        cx.simulate_click(refresh_ipsb.center(), Modifiers::default());
        cx.run_until_parked();

        cx.read_entity(&test_page, |page, _| {
            assert_eq!(page.multi_sources.len(), 4);
            assert_eq!(page.multi_sources[0].ip.as_deref(), Some("1.1.1.1"));
            assert_eq!(page.multi_sources[1].ip.as_deref(), Some("2.2.2.2"));
            assert_eq!(page.multi_sources[2].name, "ip.sb");
            assert_eq!(
                page.multi_sources[2].error.as_deref(),
                Some(ERROR_PROXY_UNAVAILABLE)
            );
            assert_eq!(page.multi_sources[3].colo.as_deref(), Some("NRT"));
        });
    }

    #[gpui_kit::test]
    fn local_network_snapshot_update_preserves_clears_and_guards_generation(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::component::Root;
        use std::{cell::RefCell, rc::Rc, sync::mpsc};

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_reduce_motion(true);
        });
        let (tx, _rx) = mpsc::sync_channel(16);
        let holder = Rc::new(RefCell::new(None));
        let copy = holder.clone();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| MainView::new(tx, window, cx));
            *copy.borrow_mut() = Some(view.clone());
            Root::new(view, window, cx)
        });
        let view = holder.borrow().clone().unwrap();
        let test_page = cx.update(|_, cx| view.read(cx).test_page.clone());

        let iface = |name: &str, primary: bool| LocalNetworkInterface {
            name: name.into(),
            wifi_ssid: None,
            lan_ipv4: Some("192.0.2.10".into()),
            local_ipv6: None,
            dns_servers: vec!["192.0.2.1".into()],
            is_primary: primary,
        };

        cx.update(|_, cx| {
            test_page.update(cx, |page, _| {
                page.local_network_gen = 2;
                page.local_network_loading = true;
                page.selected_local_interface = Some("utun4".into());

                // 1. Out-of-order generation is ignored without mutating state.
                let stale = LocalNetworkSnapshot {
                    interface_name: Some("en0".into()),
                    interfaces: vec![iface("en0", true)],
                    ..Default::default()
                };
                assert!(!page.apply_local_network_snapshot(1, stale));
                assert!(page.local_network.is_none());
                assert!(page.local_network_loading);
                assert_eq!(page.selected_local_interface.as_deref(), Some("utun4"));

                // 2. Empty snapshot keeps existing selection intact.
                assert!(page.apply_local_network_snapshot(2, LocalNetworkSnapshot::default()));
                assert!(!page.local_network_loading);
                assert_eq!(page.selected_local_interface.as_deref(), Some("utun4"));

                // 3. Non-empty snapshot where selected interface is still present preserves it.
                page.local_network_gen = 3;
                let with_vpn = LocalNetworkSnapshot {
                    interface_name: Some("en0".into()),
                    interfaces: vec![iface("en0", true), iface("utun4", false)],
                    ..Default::default()
                };
                assert!(page.apply_local_network_snapshot(3, with_vpn.clone()));
                assert_eq!(page.local_network, Some(with_vpn));
                assert_eq!(page.selected_local_interface.as_deref(), Some("utun4"));

                // 4. Non-empty snapshot where selected interface disappeared clears selection.
                page.local_network_gen = 4;
                let without_vpn = LocalNetworkSnapshot {
                    interface_name: Some("en0".into()),
                    interfaces: vec![iface("en0", true)],
                    ..Default::default()
                };
                assert!(page.apply_local_network_snapshot(4, without_vpn.clone()));
                assert_eq!(page.local_network, Some(without_vpn));
                assert_eq!(page.selected_local_interface, None);
            });
        });
    }

    #[gpui_kit::test]
    fn network_changed_event_refreshes_visible_and_defers_for_hidden_test_and_home_pages(
        cx: &mut TestAppContext,
    ) {
        use crate::domain::RealtimeEvent;
        use gpui_kit::component::Root;
        use std::{cell::RefCell, rc::Rc, sync::mpsc};

        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_reduce_motion(true);
        });
        let (tx, _rx) = mpsc::sync_channel(64);
        let holder = Rc::new(RefCell::new(None));
        let copy = holder.clone();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| MainView::new(tx, window, cx));
            *copy.borrow_mut() = Some(view.clone());
            Root::new(view, window, cx)
        });
        let view = holder.borrow().clone().unwrap();
        let test_page = cx.update(|_, cx| view.read(cx).test_page.clone());

        cx.update(|window, app| {
            // 1. Visible Home page refreshes immediately on NetworkChanged (and collapses batches).
            let gen0 = test_page.read(app).local_network_gen();
            view.update(app, |v, cx| {
                assert_eq!(v.state.page, Page::Home);
                v.apply_realtime_batch(
                    vec![RealtimeEvent::NetworkChanged, RealtimeEvent::NetworkChanged],
                    window,
                    cx,
                );
                assert!(!v.pending_local_network_refresh);
            });
            let gen1 = test_page.read(app).local_network_gen();
            assert_eq!(gen1, gen0 + 1);

            // 2. Visible Test page refreshes immediately on NetworkChanged.
            view.update(app, |v, cx| {
                v.navigate(Page::Test, cx);
                v.apply_realtime_batch(vec![RealtimeEvent::NetworkChanged], window, cx);
                assert!(!v.pending_local_network_refresh);
            });
            let gen2 = test_page.read(app).local_network_gen();
            assert_eq!(gen2, gen1 + 1);

            // 3. Hidden page (Logs): defers refresh; navigating to another hidden page keeps it
            // pending; returning to Home triggers exactly one refresh.
            view.update(app, |v, cx| {
                v.navigate(Page::Logs, cx);
                v.apply_realtime_batch(vec![RealtimeEvent::NetworkChanged], window, cx);
                assert!(v.pending_local_network_refresh);
            });
            assert_eq!(test_page.read(app).local_network_gen(), gen2);

            view.update(app, |v, cx| {
                v.navigate(Page::Rules, cx);
                assert!(v.pending_local_network_refresh);
            });
            assert_eq!(test_page.read(app).local_network_gen(), gen2);

            view.update(app, |v, cx| {
                v.navigate(Page::Home, cx);
                assert!(!v.pending_local_network_refresh);
            });
            let gen3 = test_page.read(app).local_network_gen();
            assert_eq!(gen3, gen2 + 1);

            // 4. Hidden page -> return to Test (with auto_probe_on_enter=false): refreshes once.
            view.update(app, |v, cx| {
                v.navigate(Page::Logs, cx);
                v.apply_realtime_batch(vec![RealtimeEvent::NetworkChanged], window, cx);
                assert!(v.pending_local_network_refresh);
                v.navigate(Page::Test, cx);
                assert!(!v.pending_local_network_refresh);
            });
            let gen4 = test_page.read(app).local_network_gen();
            assert_eq!(gen4, gen3 + 1);

            // 5. Hidden page -> return to Test with auto_probe_on_enter=true deduplicates with
            // Test's own enter probe so local_network_gen advances once (not twice).
            test_page.update(app, |page, _| {
                page.auto_probe_on_enter = true;
                page.has_initial_probed = true;
                page.awaiting_daemon_cache = true;
            });
            view.update(app, |v, cx| {
                v.navigate(Page::Logs, cx);
                v.sync_test_page(cx);
                v.apply_realtime_batch(vec![RealtimeEvent::NetworkChanged], window, cx);
                assert!(v.pending_local_network_refresh);
                v.navigate(Page::Test, cx);
                assert!(!v.pending_local_network_refresh);
            });
            let gen5 = test_page.read(app).local_network_gen();
            assert_eq!(gen5, gen4 + 1);

            // Cancel spawned background probe task so test exits immediately without OS subprocesses.
            test_page.update(app, |page, _| {
                page.local_network_task = None;
            });
        });
    }
}
