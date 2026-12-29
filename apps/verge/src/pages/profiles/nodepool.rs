//! Full-width dense Node Pool table, inline Import Node drawer, and Composed Profile wizard.

use std::collections::HashSet;

use crate::appearance::{self, metrics};
use crate::domain::{
    ComposedDynamicSource, ComposedFixedNode, ComposedGroupSpec, ComposedRecipe, ComposedRuleSuite,
    IpProviderKind, IpProviderSettings,
};
use crate::format;
use crate::i18n::{self, Lang, tr};
use crate::mcp::backend::{McpIpFamilyObservation, McpNodePoolEntry, McpNodeReference};
use crate::pages::components::tag_pill;
use crate::ui::{CoreStatus, Page, UiAction};
use crate::view::MainView;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
    StyledExt as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    notification::Notification,
    scroll::ScrollableElement as _,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

pub(crate) const DELAY_COL_WIDTH: f32 = 66.;
const CHECKBOX_COL_WIDTH: f32 = 24.;
const EXIT_COL_WIDTH: f32 = 240.;
const REFS_COL_WIDTH: f32 = 128.;
const ACTIONS_COL_WIDTH: f32 = 104.;
const BATCH_DELAY_MAX_TARGETS: usize = 24;
const DELAY_TEST_URL: &str = "https://www.gstatic.com/generate_204";
const DELAY_TEST_TIMEOUT_MS: u32 = 5_000;
const PROBE_DEFAULT_TIMEOUT_SECS: u64 = 15;
const COMPOSE_PROTOCOL_CHOICES: [&str; 6] =
    ["vless", "ss", "socks5", "trojan", "vmess", "hysteria2"];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum NodeSourceFilter {
    #[default]
    All,
    Manual,
    Subscription,
    Provider,
}

impl NodeSourceFilter {
    const ALL: [Self; 4] = [Self::All, Self::Manual, Self::Subscription, Self::Provider];

    fn id(self) -> &'static str {
        match self {
            Self::All => "nodepool-filter-all",
            Self::Manual => "nodepool-filter-manual",
            Self::Subscription => "nodepool-filter-subscription",
            Self::Provider => "nodepool-filter-provider",
        }
    }

    fn label_key(self) -> &'static str {
        match self {
            Self::All => "profiles.nodepool.filter.all",
            Self::Manual => "profiles.nodepool.filter.manual",
            Self::Subscription => "profiles.nodepool.filter.subscription",
            Self::Provider => "profiles.nodepool.filter.provider",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ComposedRulePreset {
    AiDev,
    #[default]
    CnDirectGlobal,
    MinimalDirect,
}

impl ComposedRulePreset {
    const ALL: [Self; 3] = [Self::AiDev, Self::CnDirectGlobal, Self::MinimalDirect];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::AiDev => "ai_dev_proxy",
            Self::CnDirectGlobal => "cn_direct_global_proxy",
            Self::MinimalDirect => "minimal_direct_proxy",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::AiDev => "nodepool-compose-preset-ai",
            Self::CnDirectGlobal => "nodepool-compose-preset-cn",
            Self::MinimalDirect => "nodepool-compose-preset-minimal",
        }
    }

    fn label_key(self) -> &'static str {
        match self {
            Self::AiDev => "profiles.nodepool.compose.preset_ai_dev",
            Self::CnDirectGlobal => "profiles.nodepool.compose.preset_cn_direct",
            Self::MinimalDirect => "profiles.nodepool.compose.preset_minimal",
        }
    }
}

#[derive(Default)]
pub struct NodePoolState {
    pub source_filter: NodeSourceFilter,
    /// Selected non-provider `node_ref` entries.
    pub selected_refs: HashSet<String>,
    pub import_drawer_open: bool,
    pub compose_drawer_open: bool,
    /// Manual `node_id`s selected as fixed nodes in the Composed Wizard.
    pub compose_fixed_node_ids: Vec<String>,
    /// Existing profile IDs selected as dynamic sources in the Composed Wizard.
    pub compose_source_profile_ids: HashSet<String>,
    /// Protocol filters for dynamic sources (empty means all protocols).
    pub compose_protocols: HashSet<String>,
    pub compose_preset: ComposedRulePreset,
    /// Local inline validation error for the active drawer.
    pub drawer_error: Option<String>,
}

struct NodePoolInputs {
    search: Entity<InputState>,
    import_content: Entity<TextareaState>,
    import_name: Entity<InputState>,
    import_tags: Entity<InputState>,
    compose_name: Entity<InputState>,
    compose_include_regex: Entity<InputState>,
    compose_exclude_regex: Entity<InputState>,
    lang: Lang,
    _subscriptions: Vec<Subscription>,
}

impl NodePoolInputs {
    fn new(lang: Lang, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "profiles.nodepool.search_placeholder"))
        });
        let search_sub = cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let import_content = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(tr(lang, "profiles.nodepool.import.content_placeholder"))
                .rows(4)
        });
        let import_name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "profiles.nodepool.import.name_placeholder"))
        });
        let import_tags = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "profiles.nodepool.import.tags_placeholder"))
        });
        let compose_name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "profiles.nodepool.compose.name_placeholder"))
        });
        let compose_include_regex = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "profiles.nodepool.compose.include_placeholder"))
        });
        let compose_exclude_regex = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "profiles.nodepool.compose.exclude_placeholder"))
        });
        Self {
            search,
            import_content,
            import_name,
            import_tags,
            compose_name,
            compose_include_regex,
            compose_exclude_regex,
            lang,
            _subscriptions: vec![search_sub],
        }
    }

    fn sync_placeholders(&mut self, lang: Lang, window: &mut Window, cx: &mut App) {
        if self.lang == lang {
            return;
        }
        self.lang = lang;
        self.search.update(cx, |s, cx| {
            s.set_placeholder(tr(lang, "profiles.nodepool.search_placeholder"), window, cx);
        });
        self.import_content.update(cx, |s, cx| {
            s.set_placeholder(
                tr(lang, "profiles.nodepool.import.content_placeholder"),
                window,
                cx,
            );
        });
        self.import_name.update(cx, |s, cx| {
            s.set_placeholder(
                tr(lang, "profiles.nodepool.import.name_placeholder"),
                window,
                cx,
            );
        });
        self.import_tags.update(cx, |s, cx| {
            s.set_placeholder(
                tr(lang, "profiles.nodepool.import.tags_placeholder"),
                window,
                cx,
            );
        });
        self.compose_name.update(cx, |s, cx| {
            s.set_placeholder(
                tr(lang, "profiles.nodepool.compose.name_placeholder"),
                window,
                cx,
            );
        });
        self.compose_include_regex.update(cx, |s, cx| {
            s.set_placeholder(
                tr(lang, "profiles.nodepool.compose.include_placeholder"),
                window,
                cx,
            );
        });
        self.compose_exclude_regex.update(cx, |s, cx| {
            s.set_placeholder(
                tr(lang, "profiles.nodepool.compose.exclude_placeholder"),
                window,
                cx,
            );
        });
    }
}

pub(crate) fn toggle_import_drawer(view: &mut MainView, cx: &mut Context<MainView>) {
    let next = !view.profiles_page.node_pool.import_drawer_open;
    view.profiles_page.node_pool.import_drawer_open = next;
    if next {
        view.profiles_page.node_pool.compose_drawer_open = false;
    }
    view.profiles_page.node_pool.drawer_error = None;
    cx.notify();
}

pub(crate) fn open_compose_drawer_from_selection(view: &mut MainView, cx: &mut Context<MainView>) {
    let selected_refs = view.profiles_page.node_pool.selected_refs.clone();
    let mut fixed_ids = Vec::new();
    let mut source_profiles = HashSet::new();

    for node in &view.state.nodes {
        if !selected_refs.contains(&node.node_ref) {
            continue;
        }
        if node.origin == "manual"
            && let Some(id) = &node.node_id
            && !fixed_ids.contains(id)
        {
            fixed_ids.push(id.clone());
        } else if node.origin == "subscription"
            && let Some(profile_id) = &node.profile_id
        {
            source_profiles.insert(profile_id.clone());
        }
    }

    view.profiles_page.node_pool.compose_fixed_node_ids = fixed_ids;
    view.profiles_page.node_pool.compose_source_profile_ids = source_profiles;
    view.profiles_page.node_pool.import_drawer_open = false;
    view.profiles_page.node_pool.compose_drawer_open = true;
    view.profiles_page.node_pool.drawer_error = None;
    cx.notify();
}

/// Encapsulated node-pool delay cache & addressing key.
/// Static subscriptions temporarily use `sub:<profile_id>:<name>` for precise
/// addressing; manual (`manual:<node_id>`) and provider
/// (`provider:<profile_id>:<provider>:<name>`) use `node.node_ref`.
pub(crate) fn node_delay_ref(node: &McpNodePoolEntry) -> String {
    if node.origin == "subscription"
        && let Some(profile_id) = node
            .profile_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        && !node.name.trim().is_empty()
    {
        return crate::domain::format_subscription_delay_ref(profile_id, node.name.trim());
    }
    node.node_ref.clone()
}

pub(crate) fn trigger_batch_delay_test(
    view: &mut MainView,
    window: &mut Window,
    cx: &mut Context<MainView>,
) {
    let lang = view.lang();
    let core_online = view.state.core_status != CoreStatus::Offline;
    let filter = view.profiles_page.node_pool.source_filter;
    let include_hidden = view.state.nodes_include_hidden;
    let selected_refs = &view.profiles_page.node_pool.selected_refs;

    let mut targets: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut skipped_offline_provider = false;

    let use_selection = !selected_refs.is_empty();
    for node in &view.state.nodes {
        if use_selection {
            if !selected_refs.contains(&node.node_ref) {
                continue;
            }
        } else {
            if !include_hidden && node.hidden {
                continue;
            }
            if !matches_source_filter(&node.origin, filter) {
                continue;
            }
        }
        if is_provider_readonly(node) && !core_online {
            skipped_offline_provider = true;
            continue;
        }
        let delay_ref = node_delay_ref(node);
        if !delay_ref.trim().is_empty() && seen.insert(delay_ref.clone()) {
            targets.push(delay_ref);
            if targets.len() >= BATCH_DELAY_MAX_TARGETS {
                break;
            }
        }
    }

    if targets.is_empty() {
        let notice = if skipped_offline_provider && !core_online {
            Notification::warning(tr(lang, "profiles.nodepool.core_offline_notice"))
        } else {
            Notification::info(tr(lang, "profiles.nodepool.batch_delay_empty"))
        };
        window.push_notification(notice, cx);
        return;
    }

    let count = targets.len();
    view.dispatch(
        UiAction::TestNodeDelay {
            node_refs: targets,
            url: DELAY_TEST_URL.into(),
            timeout_ms: DELAY_TEST_TIMEOUT_MS,
        },
        cx,
    );
    window.push_notification(
        Notification::info(i18n::fmt(
            lang,
            "profiles.nodepool.batch_delay_started",
            &[("count", &count.to_string())],
        )),
        cx,
    );
}

fn is_provider_readonly(node: &McpNodePoolEntry) -> bool {
    node.origin == "provider"
}

pub(crate) fn matches_source_filter(origin: &str, filter: NodeSourceFilter) -> bool {
    match filter {
        NodeSourceFilter::All => true,
        NodeSourceFilter::Manual => origin == "manual",
        NodeSourceFilter::Subscription => origin == "subscription",
        NodeSourceFilter::Provider => origin == "provider",
    }
}

pub(crate) fn matches_search(node: &McpNodePoolEntry, query: &str) -> bool {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return true;
    }
    if node.name.to_ascii_lowercase().contains(&q)
        || node.protocol.to_ascii_lowercase().contains(&q)
        || node
            .display_name
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase().contains(&q))
        || node
            .profile_name
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase().contains(&q))
        || node
            .provider
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase().contains(&q))
        || node
            .tags
            .iter()
            .any(|tag| tag.to_ascii_lowercase().contains(&q))
    {
        return true;
    }
    if let Some(tel) = &node.telemetry {
        for obs in [tel.ipv4.as_ref(), tel.ipv6.as_ref()].into_iter().flatten() {
            if observation_matches_query(obs, &q) {
                return true;
            }
        }
    }
    false
}

fn observation_matches_query(obs: &McpIpFamilyObservation, query: &str) -> bool {
    obs.ip.to_ascii_lowercase().contains(query)
        || obs
            .asn
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase().contains(query))
        || obs
            .org
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase().contains(query))
        || obs
            .country
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase().contains(query))
        || obs
            .country_code
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase().contains(query))
        || obs
            .city
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase().contains(query))
        || obs
            .ip_type
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase().contains(query))
}

pub(crate) fn split_import_input(raw: &str) -> (Option<String>, Option<String>) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (None, None);
    }
    let before_fragment = trimmed.split('#').next().unwrap_or(trimmed);
    let looks_like_uri = !trimmed.contains('\n')
        && !trimmed.starts_with('-')
        && before_fragment.contains("://")
        && !before_fragment.contains(": ");
    if looks_like_uri {
        (Some(trimmed.to_owned()), None)
    } else {
        (None, Some(trimmed.to_owned()))
    }
}

pub(crate) fn effective_node_name(node: &McpNodePoolEntry) -> &str {
    if let Some(display) = node
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        display
    } else if !node.name.trim().is_empty() {
        node.name.trim()
    } else {
        node.node_id.as_deref().unwrap_or(node.node_ref.as_str())
    }
}

pub(crate) fn parse_tags_csv(raw: &str) -> Vec<String> {
    let mut tags = Vec::new();
    let mut seen = HashSet::new();
    for piece in raw.split([',', '，']) {
        let trimmed = piece.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_owned()) {
            tags.push(trimmed.to_owned());
        }
    }
    tags
}

fn active_ip_provider_display(settings: &IpProviderSettings, lang: Lang) -> String {
    match settings.active {
        IpProviderKind::Auto => tr(lang, "test.ip_provider.preset.auto").to_owned(),
        IpProviderKind::Cloudflare => tr(lang, "test.ip_provider.preset.cloudflare").to_owned(),
        IpProviderKind::IpSb => tr(lang, "test.ip_provider.preset.ip_sb").to_owned(),
        IpProviderKind::IpInfo => tr(lang, "test.ip_provider.preset.ip_info").to_owned(),
        IpProviderKind::IpApiCo => tr(lang, "test.ip_provider.preset.ip_api_co").to_owned(),
        IpProviderKind::Ipify => tr(lang, "test.ip_provider.preset.ipify").to_owned(),
        IpProviderKind::Custom => {
            let name = settings.custom.name.trim();
            if name.is_empty() {
                tr(lang, "test.ip_provider.preset.custom").to_owned()
            } else {
                name.to_owned()
            }
        }
    }
}

pub fn render_node_pool(
    view: &MainView,
    window: &mut Window,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let inputs = window.use_keyed_state("profiles-nodepool-inputs", cx, |window, cx| {
        NodePoolInputs::new(lang, window, cx)
    });
    if inputs.read(cx).lang != lang {
        inputs.update(cx, |state, cx| {
            state.sync_placeholders(lang, window, cx);
        });
    }

    let search_input = inputs.read(cx).search.clone();
    let search_query = search_input.read(cx).value().to_string();
    let source_filter = view.profiles_page.node_pool.source_filter;
    let include_hidden = view.state.nodes_include_hidden;
    let hidden_count = view.state.nodes.iter().filter(|n| n.hidden).count()
        + view.state.nodes_hidden_filtered_count;

    let filtered_nodes: Vec<&McpNodePoolEntry> = view
        .state
        .nodes
        .iter()
        .filter(|node| include_hidden || !node.hidden)
        .filter(|node| matches_source_filter(&node.origin, source_filter))
        .filter(|node| matches_search(node, &search_query))
        .collect();

    let visible_selectable_refs: Vec<String> = filtered_nodes
        .iter()
        .filter(|n| !is_provider_readonly(n))
        .map(|n| n.node_ref.clone())
        .collect();

    let selected_non_provider_count = view
        .state
        .nodes
        .iter()
        .filter(|n| {
            (include_hidden || !n.hidden)
                && !is_provider_readonly(n)
                && view
                    .profiles_page
                    .node_pool
                    .selected_refs
                    .contains(&n.node_ref)
        })
        .count();

    let all_visible_selected = !visible_selectable_refs.is_empty()
        && visible_selectable_refs
            .iter()
            .all(|r| view.profiles_page.node_pool.selected_refs.contains(r));

    let filter_toolbar = render_filter_toolbar(
        view,
        &search_input,
        source_filter,
        include_hidden,
        hidden_count,
        hairline,
        cx,
    );

    let import_drawer = view
        .profiles_page
        .node_pool
        .import_drawer_open
        .then(|| render_import_drawer(view, &inputs, hairline, cx));

    let compose_drawer = view
        .profiles_page
        .node_pool
        .compose_drawer_open
        .then(|| render_compose_drawer(view, &inputs, hairline, cx));

    let probe_failed_banner = view
        .state
        .node_probe_failed_batch_count
        .map(|failed_count| {
            let count_str = failed_count.to_string();
            h_flex()
                .debug_selector(|| "nodepool-probe-failed-notice".into())
                .w_full()
                .flex_shrink_0()
                .px(px(metrics::PAGE_INSET))
                .py(px(6.))
                .gap_2()
                .items_center()
                .justify_between()
                .bg(cx.theme().warning.opacity(0.08))
                .border_b_1()
                .border_color(hairline)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(cx.theme().warning)
                        .child(i18n::fmt(
                            lang,
                            "profiles.nodepool.probe_all_failed",
                            &[("count", count_str.as_str())],
                        )),
                )
                .child(
                    Button::new("nodepool-dismiss-probe-failed")
                        .debug_selector(|| "nodepool-dismiss-probe-failed".into())
                        .ghost()
                        .xsmall()
                        .w(px(22.))
                        .h(px(22.))
                        .icon(IconName::Close)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state.node_probe_failed_batch_count = None;
                            cx.notify();
                        })),
                )
                .into_any_element()
        });

    let selection_bar = (selected_non_provider_count > 0)
        .then(|| render_selection_bar(view, selected_non_provider_count, hairline, cx));

    let table_header = render_table_header(
        lang,
        all_visible_selected,
        visible_selectable_refs,
        hairline,
        cx,
    );

    let table_body = render_table_body(
        view,
        &filtered_nodes,
        &search_input,
        !search_query.trim().is_empty() || source_filter != NodeSourceFilter::All,
        hairline,
        cx,
    );

    v_flex()
        .debug_selector(|| "profiles-nodepool-view".into())
        .flex_1()
        .min_h_0()
        .w_full()
        .when_some(probe_failed_banner, |root, banner| root.child(banner))
        .when_some(import_drawer, |root, drawer| root.child(drawer))
        .when_some(compose_drawer, |root, drawer| root.child(drawer))
        .child(filter_toolbar)
        .when_some(selection_bar, |root, bar| root.child(bar))
        .child(table_header)
        .child(table_body)
        .into_any_element()
}

fn render_filter_toolbar(
    view: &MainView,
    search_input: &Entity<InputState>,
    source_filter: NodeSourceFilter,
    include_hidden: bool,
    hidden_count: usize,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let control_height = px(metrics::TOOLBAR_CONTROL_HEIGHT);
    let provider_name = active_ip_provider_display(&view.state.ip_provider_settings, lang);
    let provider_tip = tr(lang, "profiles.nodepool.ip_source_tip");

    let source_tabs = h_flex()
        .id("nodepool-source-tabs")
        .debug_selector(|| "nodepool-source-tabs".into())
        .h(control_height)
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(8.))
        .bg(cx.theme().muted)
        .border_1()
        .border_color(cx.theme().border)
        .children(NodeSourceFilter::ALL.map(|tab| {
            let active = source_filter == tab;
            let id = tab.id();
            Button::new(id)
                .debug_selector(move || id.into())
                .ghost()
                .xsmall()
                .label(tr(lang, tab.label_key()))
                .h_full()
                .px_2()
                .text_size(px(12.))
                .rounded(px(6.))
                .border_1()
                .border_color(transparent_black())
                .selected(active)
                .cursor_pointer()
                .when(!active, |btn| btn.text_color(cx.theme().muted_foreground))
                .when(active, |btn| {
                    btn.bg(cx.theme().group_box)
                        .text_color(cx.theme().accent_foreground)
                        .border_color(cx.theme().list_active_border.opacity(0.75))
                        .shadow(appearance::elevated_pill_shadows(cx))
                        .font_medium()
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.profiles_page.node_pool.source_filter != tab {
                        this.profiles_page.node_pool.source_filter = tab;
                        cx.notify();
                    }
                }))
        }));

    let hidden_label = i18n::fmt(
        lang,
        "profiles.nodepool.show_hidden",
        &[("count", &hidden_count.to_string())],
    );

    let toggle_hidden_btn = Button::new("nodepool-toggle-hidden")
        .debug_selector(|| "nodepool-toggle-hidden".into())
        .small()
        .h(control_height)
        .px(px(10.))
        .text_size(px(12.))
        .outline()
        .cursor_pointer()
        .icon(if include_hidden {
            IconName::Eye
        } else {
            IconName::EyeOff
        })
        .label(hidden_label)
        .font_features(appearance::tabular_nums())
        .when(include_hidden, |btn| {
            btn.bg(cx.theme().accent)
                .text_color(cx.theme().accent_foreground)
                .border_color(cx.theme().list_active_border.opacity(0.75))
        })
        .on_click(cx.listener(|this, _, _, cx| {
            let next = !this.state.nodes_include_hidden;
            this.state.nodes_include_hidden = next;
            this.dispatch(
                UiAction::ListNodes {
                    source: "all".into(),
                    include_hidden: next,
                    profile_id: None,
                },
                cx,
            );
            cx.notify();
        }));

    let compose_btn = Button::new("nodepool-open-compose")
        .debug_selector(|| "nodepool-open-compose".into())
        .small()
        .h(control_height)
        .px(px(10.))
        .text_size(px(12.))
        .outline()
        .cursor_pointer()
        .icon(IconName::FileText)
        .label(tr(lang, "profiles.nodepool.compose.button"))
        .on_click(cx.listener(|this, _, _, cx| {
            open_compose_drawer_from_selection(this, cx);
        }));

    let ip_provider_pill = Button::new("nodepool-ip-provider-indicator")
        .debug_selector(|| "nodepool-ip-provider-indicator".into())
        .small()
        .h(control_height)
        .px(px(9.))
        .text_size(px(12.))
        .ghost()
        .cursor_pointer()
        .tooltip(provider_tip)
        .child(
            h_flex()
                .items_center()
                .gap(px(5.))
                .child(
                    Icon::new(IconName::Globe)
                        .size(px(13.))
                        .text_color(cx.theme().muted_foreground),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(cx.theme().foreground)
                        .child(format!("{provider_name} ▾")),
                ),
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.navigate(Page::Test, cx);
        }));

    h_flex()
        .debug_selector(|| "nodepool-filter-toolbar".into())
        .w_full()
        .flex_shrink_0()
        .px(px(metrics::PAGE_INSET))
        .py(px(8.))
        .gap_2()
        .items_center()
        .justify_between()
        .flex_wrap()
        .bg(cx.theme().background)
        .border_b_1()
        .border_color(hairline)
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(
                    div()
                        .debug_selector(|| "nodepool-search".into())
                        .w(px(220.))
                        .h(control_height)
                        .flex_shrink_0()
                        .child(gpui_kit::Styled::h(
                            Input::new(search_input)
                                .small()
                                .cleanable(true)
                                .prefix(Icon::new(IconName::Search).size(px(13.))),
                            control_height,
                        )),
                )
                .child(source_tabs)
                .child(toggle_hidden_btn),
        )
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .flex_shrink_0()
                .child(compose_btn)
                .child(ip_provider_pill),
        )
        .into_any_element()
}

fn render_selection_bar(
    view: &MainView,
    selected_count: usize,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let dark = cx.theme().is_dark();
    let probing = view.state.node_probe_pending;
    let control_height = px(metrics::TOOLBAR_CONTROL_HEIGHT);

    let count_text = i18n::fmt(
        lang,
        "profiles.nodepool.selected_count",
        &[("count", &selected_count.to_string())],
    );

    h_flex()
        .debug_selector(|| "nodepool-selection-bar".into())
        .relative()
        .w_full()
        .flex_shrink_0()
        .px(px(metrics::PAGE_INSET))
        .py(px(7.))
        .gap_3()
        .items_center()
        .justify_between()
        .bg(cx.theme().accent.opacity(if dark { 0.45 } else { 0.55 }))
        .border_b_1()
        .border_color(hairline)
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(3.))
                .bg(cx.theme().primary),
        )
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_size(px(12.))
                        .font_semibold()
                        .font_features(appearance::tabular_nums())
                        .text_color(cx.theme().accent_foreground)
                        .child(count_text),
                )
                .child(
                    Button::new("nodepool-clear-selection")
                        .debug_selector(|| "nodepool-clear-selection".into())
                        .ghost()
                        .xsmall()
                        .cursor_pointer()
                        .label(tr(lang, "profiles.nodepool.clear_selection"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.profiles_page.node_pool.selected_refs.clear();
                            cx.notify();
                        })),
                ),
        )
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .child(
                    Button::new("nodepool-probe-selected")
                        .debug_selector(|| "nodepool-probe-selected".into())
                        .small()
                        .h(control_height)
                        .px(px(10.))
                        .text_size(px(12.))
                        .outline()
                        .loading(probing)
                        .disabled(probing)
                        .when(!probing, |b| b.cursor_pointer())
                        .icon(IconName::Globe)
                        .label(tr(lang, "profiles.nodepool.probe_selected"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let mut node_ids = Vec::new();
                            let mut node_refs = Vec::new();
                            for node in &this.state.nodes {
                                if is_provider_readonly(node)
                                    || !this
                                        .profiles_page
                                        .node_pool
                                        .selected_refs
                                        .contains(&node.node_ref)
                                {
                                    continue;
                                }
                                if let Some(id) = &node.node_id {
                                    node_ids.push(id.clone());
                                } else {
                                    node_refs.push(node.node_ref.clone());
                                }
                            }
                            if !node_ids.is_empty() || !node_refs.is_empty() {
                                this.dispatch(
                                    UiAction::ProbeNodeIp {
                                        node_ids,
                                        node_refs,
                                        timeout_secs: Some(PROBE_DEFAULT_TIMEOUT_SECS),
                                    },
                                    cx,
                                );
                            }
                        })),
                )
                .child(
                    Button::new("nodepool-compose-selected")
                        .debug_selector(|| "nodepool-compose-selected".into())
                        .small()
                        .h(control_height)
                        .px(px(10.))
                        .text_size(px(12.))
                        .primary()
                        .cursor_pointer()
                        .label(tr(lang, "profiles.nodepool.compose_selected"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            open_compose_drawer_from_selection(this, cx);
                        })),
                ),
        )
        .into_any_element()
}

fn render_import_drawer(
    view: &MainView,
    inputs: &Entity<NodePoolInputs>,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let mono = cx.theme().mono_font_family.clone();
    let content_input = inputs.read(cx).import_content.clone();
    let name_input = inputs.read(cx).import_name.clone();
    let tags_input = inputs.read(cx).import_tags.clone();
    let error = view.profiles_page.node_pool.drawer_error.clone();
    let control_height = px(metrics::TOOLBAR_CONTROL_HEIGHT);

    let submit_content = content_input.clone();
    let submit_name = name_input.clone();
    let submit_tags = tags_input.clone();

    v_flex()
        .debug_selector(|| "nodepool-import-drawer".into())
        .relative()
        .w_full()
        .flex_shrink_0()
        .px(px(metrics::PAGE_INSET))
        .py(px(12.))
        .gap_2p5()
        .bg(appearance::well_background(cx))
        .border_b_1()
        .border_color(hairline)
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(3.))
                .bg(cx.theme().primary),
        )
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_semibold()
                                .text_color(cx.theme().foreground)
                                .child(tr(lang, "profiles.nodepool.import.title")),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(lang, "profiles.nodepool.import.hint")),
                        ),
                )
                .child(
                    Button::new("nodepool-import-close")
                        .ghost()
                        .xsmall()
                        .cursor_pointer()
                        .icon(IconName::Close)
                        .accessibility_label(tr(lang, "common.close"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.profiles_page.node_pool.import_drawer_open = false;
                            this.profiles_page.node_pool.drawer_error = None;
                            cx.notify();
                        })),
                ),
        )
        .child(
            v_flex()
                .w_full()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .font_medium()
                        .text_color(cx.theme().foreground)
                        .child(tr(lang, "profiles.nodepool.import.content_label")),
                )
                .child(
                    div()
                        .debug_selector(|| "nodepool-import-content".into())
                        .w_full()
                        .child(Textarea::new(&content_input).font_family(mono).h(px(84.))),
                ),
        )
        .child(
            h_flex()
                .w_full()
                .gap_3()
                .items_end()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_medium()
                                .text_color(cx.theme().foreground)
                                .child(tr(lang, "profiles.nodepool.import.name_label")),
                        )
                        .child(
                            div()
                                .debug_selector(|| "nodepool-import-name".into())
                                .child(gpui_kit::Styled::h(
                                    Input::new(&name_input).small(),
                                    control_height,
                                )),
                        ),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_medium()
                                .text_color(cx.theme().foreground)
                                .child(tr(lang, "profiles.nodepool.import.tags_label")),
                        )
                        .child(
                            div()
                                .debug_selector(|| "nodepool-import-tags".into())
                                .child(gpui_kit::Styled::h(
                                    Input::new(&tags_input).small(),
                                    control_height,
                                )),
                        ),
                ),
        )
        .when_some(error, |drawer, message| {
            drawer.child(
                div()
                    .debug_selector(|| "nodepool-drawer-error".into())
                    .text_xs()
                    .text_color(cx.theme().danger)
                    .child(message),
            )
        })
        .child(
            h_flex()
                .w_full()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("nodepool-import-cancel")
                        .debug_selector(|| "nodepool-import-cancel".into())
                        .small()
                        .h(control_height)
                        .px(px(12.))
                        .text_size(px(12.))
                        .outline()
                        .cursor_pointer()
                        .label(tr(lang, "common.cancel"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.profiles_page.node_pool.import_drawer_open = false;
                            this.profiles_page.node_pool.drawer_error = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("nodepool-import-submit")
                        .debug_selector(|| "nodepool-import-submit".into())
                        .small()
                        .h(control_height)
                        .px(px(12.))
                        .text_size(px(12.))
                        .primary()
                        .cursor_pointer()
                        .label(tr(lang, "profiles.nodepool.import.submit"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let raw = submit_content.read(cx).value().to_string();
                            let (uri, yaml) = split_import_input(&raw);
                            if uri.is_none() && yaml.is_none() {
                                this.profiles_page.node_pool.drawer_error = Some(
                                    tr(this.lang(), "profiles.nodepool.import.error_empty")
                                        .to_owned(),
                                );
                                cx.notify();
                                return;
                            }
                            let name_raw = submit_name.read(cx).value().trim().to_owned();
                            let display_name = (!name_raw.is_empty()).then_some(name_raw);
                            let tags = parse_tags_csv(&submit_tags.read(cx).value());

                            this.dispatch(
                                UiAction::UpsertManualNode {
                                    node_id: None,
                                    display_name,
                                    tags: Some(tags),
                                    uri,
                                    yaml,
                                    proxy: None,
                                    expected_revision: None,
                                    include_hidden: this.state.nodes_include_hidden,
                                },
                                cx,
                            );

                            submit_content.update(cx, |s, cx| s.set_value("", window, cx));
                            submit_name.update(cx, |s, cx| s.set_value("", window, cx));
                            submit_tags.update(cx, |s, cx| s.set_value("", window, cx));
                            this.profiles_page.node_pool.drawer_error = None;
                            this.profiles_page.node_pool.import_drawer_open = false;
                            cx.notify();
                        })),
                ),
        )
        .into_any_element()
}

fn render_compose_drawer(
    view: &MainView,
    inputs: &Entity<NodePoolInputs>,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let control_height = px(metrics::TOOLBAR_CONTROL_HEIGHT);
    let name_input = inputs.read(cx).compose_name.clone();
    let include_input = inputs.read(cx).compose_include_regex.clone();
    let exclude_input = inputs.read(cx).compose_exclude_regex.clone();
    let error = view.profiles_page.node_pool.drawer_error.clone();
    let active_preset = view.profiles_page.node_pool.compose_preset;

    let manual_nodes: Vec<(String, String)> = view
        .state
        .nodes
        .iter()
        .filter(|n| n.origin == "manual")
        .filter_map(|n| n.node_id.clone().map(|id| (id, n.name.clone())))
        .collect();

    let source_profiles: Vec<(String, String, bool)> = view
        .state
        .profiles
        .iter()
        .filter(|p| !p.is_composed())
        .map(|p| {
            let remote = matches!(p.source, crate::domain::ProfileSource::Remote { .. });
            (p.id.as_str().to_owned(), p.name.clone(), remote)
        })
        .collect();

    let fixed_count = view.profiles_page.node_pool.compose_fixed_node_ids.len();
    let fixed_label = i18n::fmt(
        lang,
        "profiles.nodepool.compose.fixed_nodes",
        &[("count", &fixed_count.to_string())],
    );

    let submit_name = name_input.clone();
    let submit_include = include_input.clone();
    let submit_exclude = exclude_input.clone();

    v_flex()
        .debug_selector(|| "nodepool-compose-drawer".into())
        .relative()
        .w_full()
        .flex_shrink_0()
        .px(px(metrics::PAGE_INSET))
        .py(px(12.))
        .gap_2p5()
        .bg(appearance::well_background(cx))
        .border_b_1()
        .border_color(hairline)
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(3.))
                .bg(cx.theme().primary),
        )
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_size(px(13.))
                        .font_semibold()
                        .text_color(cx.theme().foreground)
                        .child(tr(lang, "profiles.nodepool.compose.title")),
                )
                .child(
                    Button::new("nodepool-compose-close")
                        .ghost()
                        .xsmall()
                        .cursor_pointer()
                        .icon(IconName::Close)
                        .accessibility_label(tr(lang, "common.close"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.profiles_page.node_pool.compose_drawer_open = false;
                            this.profiles_page.node_pool.drawer_error = None;
                            cx.notify();
                        })),
                ),
        )
        .child(
            h_flex()
                .w_full()
                .gap_3()
                .items_end()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_medium()
                                .text_color(cx.theme().foreground)
                                .child(tr(lang, "profiles.nodepool.compose.name_label")),
                        )
                        .child(
                            div()
                                .debug_selector(|| "nodepool-compose-name".into())
                                .child(gpui_kit::Styled::h(
                                    Input::new(&name_input).small(),
                                    control_height,
                                )),
                        ),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_medium()
                                .text_color(cx.theme().foreground)
                                .child(tr(lang, "profiles.nodepool.compose.rule_suite")),
                        )
                        .child(h_flex().gap_1p5().flex_wrap().children(
                            ComposedRulePreset::ALL.map(|preset| {
                                let selected = active_preset == preset;
                                let id = preset.id();
                                Button::new(id)
                                    .debug_selector(move || id.into())
                                    .xsmall()
                                    .h(control_height)
                                    .px(px(9.))
                                    .text_size(px(11.5))
                                    .outline()
                                    .cursor_pointer()
                                    .label(tr(lang, preset.label_key()))
                                    .when(selected, |b| {
                                        b.bg(cx.theme().accent)
                                            .border_color(cx.theme().list_active_border)
                                            .text_color(cx.theme().accent_foreground)
                                            .font_medium()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.profiles_page.node_pool.compose_preset = preset;
                                        cx.notify();
                                    }))
                            }),
                        )),
                ),
        )
        .child(
            v_flex()
                .w_full()
                .gap_1()
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_medium()
                                .font_features(appearance::tabular_nums())
                                .text_color(cx.theme().foreground)
                                .child(fixed_label),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(lang, "profiles.nodepool.compose.add_nodes_hint")),
                        ),
                )
                .child(if manual_nodes.is_empty() {
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(lang, "profiles.nodepool.compose.empty_manual"))
                        .into_any_element()
                } else {
                    h_flex()
                        .w_full()
                        .gap_1p5()
                        .flex_wrap()
                        .children(manual_nodes.into_iter().map(|(node_id, node_name)| {
                            let selected = view
                                .profiles_page
                                .node_pool
                                .compose_fixed_node_ids
                                .contains(&node_id);
                            let toggle_id = node_id.clone();
                            let btn_id = format!("nodepool-compose-fixed-{node_id}");
                            Button::new(SharedString::from(btn_id))
                                .xsmall()
                                .h(px(24.))
                                .px(px(8.))
                                .outline()
                                .cursor_pointer()
                                .label(node_name)
                                .when(selected, |b| {
                                    b.bg(cx.theme().accent)
                                        .border_color(cx.theme().list_active_border)
                                        .text_color(cx.theme().accent_foreground)
                                        .font_medium()
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let list =
                                        &mut this.profiles_page.node_pool.compose_fixed_node_ids;
                                    if let Some(pos) = list.iter().position(|id| id == &toggle_id) {
                                        list.remove(pos);
                                    } else {
                                        list.push(toggle_id.clone());
                                    }
                                    cx.notify();
                                }))
                        }))
                        .into_any_element()
                }),
        )
        .child(
            v_flex()
                .w_full()
                .gap_1p5()
                .child(
                    div()
                        .text_xs()
                        .font_medium()
                        .text_color(cx.theme().foreground)
                        .child(tr(lang, "profiles.nodepool.compose.dynamic_sources")),
                )
                .child(if source_profiles.is_empty() {
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(lang, "profiles.nodepool.compose.empty_profiles"))
                        .into_any_element()
                } else {
                    h_flex()
                        .w_full()
                        .gap_1p5()
                        .flex_wrap()
                        .children(source_profiles.into_iter().map(|(pid, pname, remote)| {
                            let selected = view
                                .profiles_page
                                .node_pool
                                .compose_source_profile_ids
                                .contains(&pid);
                            let toggle_pid = pid.clone();
                            let kind_tag = tr(
                                lang,
                                if remote {
                                    "profiles.source.remote"
                                } else {
                                    "profiles.source.local"
                                },
                            );
                            Button::new(SharedString::from(format!("nodepool-compose-src-{pid}")))
                                .xsmall()
                                .h(px(24.))
                                .px(px(8.))
                                .outline()
                                .cursor_pointer()
                                .label(format!("{pname} · {kind_tag}"))
                                .when(selected, |b| {
                                    b.bg(cx.theme().accent)
                                        .border_color(cx.theme().list_active_border)
                                        .text_color(cx.theme().accent_foreground)
                                        .font_medium()
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let set = &mut this
                                        .profiles_page
                                        .node_pool
                                        .compose_source_profile_ids;
                                    if !set.remove(&toggle_pid) {
                                        set.insert(toggle_pid.clone());
                                    }
                                    cx.notify();
                                }))
                        }))
                        .into_any_element()
                })
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .flex_wrap()
                        .child(div().flex_1().min_w(px(180.)).child(gpui_kit::Styled::h(
                            Input::new(&include_input).small(),
                            control_height,
                        )))
                        .child(div().flex_1().min_w(px(180.)).child(gpui_kit::Styled::h(
                            Input::new(&exclude_input).small(),
                            control_height,
                        )))
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1()
                                .flex_wrap()
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tr(lang, "profiles.nodepool.compose.protocols")),
                                )
                                .children(COMPOSE_PROTOCOL_CHOICES.map(|proto| {
                                    let selected = view
                                        .profiles_page
                                        .node_pool
                                        .compose_protocols
                                        .contains(proto);
                                    Button::new(SharedString::from(format!(
                                        "nodepool-compose-proto-{proto}"
                                    )))
                                    .xsmall()
                                    .h(px(22.))
                                    .px(px(6.))
                                    .outline()
                                    .cursor_pointer()
                                    .label(proto.to_ascii_uppercase())
                                    .when(selected, |b| {
                                        b.bg(cx.theme().accent)
                                            .border_color(cx.theme().list_active_border)
                                            .text_color(cx.theme().accent_foreground)
                                            .font_medium()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let set =
                                            &mut this.profiles_page.node_pool.compose_protocols;
                                        if !set.remove(proto) {
                                            set.insert(proto.to_owned());
                                        }
                                        cx.notify();
                                    }))
                                })),
                        ),
                ),
        )
        .child(
            v_flex()
                .w_full()
                .gap(px(3.))
                .pl(px(8.))
                .border_l_2()
                .border_color(cx.theme().border)
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(cx.theme().foreground)
                        .child(tr(lang, "profiles.nodepool.compose.dns_note")),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(lang, "profiles.nodepool.compose.quote")),
                ),
        )
        .when_some(error, |drawer, message| {
            drawer.child(
                div()
                    .debug_selector(|| "nodepool-drawer-error".into())
                    .text_xs()
                    .text_color(cx.theme().danger)
                    .child(message),
            )
        })
        .child(
            h_flex()
                .w_full()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("nodepool-compose-cancel")
                        .debug_selector(|| "nodepool-compose-cancel".into())
                        .small()
                        .h(control_height)
                        .px(px(12.))
                        .text_size(px(12.))
                        .outline()
                        .cursor_pointer()
                        .label(tr(lang, "common.cancel"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.profiles_page.node_pool.compose_drawer_open = false;
                            this.profiles_page.node_pool.drawer_error = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("nodepool-compose-submit")
                        .debug_selector(|| "nodepool-compose-submit".into())
                        .small()
                        .h(control_height)
                        .px(px(12.))
                        .text_size(px(12.))
                        .primary()
                        .cursor_pointer()
                        .label(tr(lang, "profiles.nodepool.compose.submit"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let name = submit_name.read(cx).value().trim().to_owned();
                            if name.is_empty() {
                                this.profiles_page.node_pool.drawer_error = Some(
                                    tr(this.lang(), "profiles.nodepool.compose.error_empty_name")
                                        .to_owned(),
                                );
                                cx.notify();
                                return;
                            }

                            let fixed_nodes: Vec<ComposedFixedNode> = this
                                .profiles_page
                                .node_pool
                                .compose_fixed_node_ids
                                .iter()
                                .map(|node_id| ComposedFixedNode {
                                    node_id: node_id.clone(),
                                    alias: None,
                                })
                                .collect();

                            let include_regex = {
                                let raw = submit_include.read(cx).value().trim().to_owned();
                                (!raw.is_empty()).then_some(raw)
                            };
                            let exclude_regex = {
                                let raw = submit_exclude.read(cx).value().trim().to_owned();
                                (!raw.is_empty()).then_some(raw)
                            };
                            let mut protocols: Vec<String> = this
                                .profiles_page
                                .node_pool
                                .compose_protocols
                                .iter()
                                .cloned()
                                .collect();
                            protocols.sort();

                            let mut source_ids: Vec<String> = this
                                .profiles_page
                                .node_pool
                                .compose_source_profile_ids
                                .iter()
                                .cloned()
                                .collect();
                            source_ids.sort();

                            let dynamic_sources: Vec<ComposedDynamicSource> = source_ids
                                .into_iter()
                                .map(|profile_id| ComposedDynamicSource {
                                    profile_id,
                                    include_regex: include_regex.clone(),
                                    exclude_regex: exclude_regex.clone(),
                                    protocols: protocols.clone(),
                                })
                                .collect();

                            if fixed_nodes.is_empty() && dynamic_sources.is_empty() {
                                this.profiles_page.node_pool.drawer_error = Some(
                                    tr(this.lang(), "profiles.nodepool.compose.error_no_sources")
                                        .to_owned(),
                                );
                                cx.notify();
                                return;
                            }

                            let mut include_buckets = Vec::new();
                            if !dynamic_sources.is_empty() {
                                include_buckets.push("dynamic".to_owned());
                            }
                            if !fixed_nodes.is_empty() {
                                include_buckets.push("fixed".to_owned());
                            }
                            let mut groups = vec![ComposedGroupSpec {
                                name: "Proxy".to_owned(),
                                group_type: "select".to_owned(),
                                include_buckets,
                                url: None,
                                interval: None,
                            }];
                            if !dynamic_sources.is_empty() {
                                groups.push(ComposedGroupSpec {
                                    name: "Auto".to_owned(),
                                    group_type: "url-test".to_owned(),
                                    include_buckets: vec!["dynamic".to_owned()],
                                    url: Some(DELAY_TEST_URL.to_owned()),
                                    interval: Some(300),
                                });
                            }

                            let recipe = ComposedRecipe {
                                fixed_nodes,
                                dynamic_sources,
                                groups,
                                rule_suite: ComposedRuleSuite {
                                    preset: this
                                        .profiles_page
                                        .node_pool
                                        .compose_preset
                                        .as_str()
                                        .to_owned(),
                                    custom_rules: Vec::new(),
                                },
                            };

                            this.dispatch(UiAction::ComposeProfile { name, recipe }, cx);

                            submit_name.update(cx, |s, cx| s.set_value("", window, cx));
                            submit_include.update(cx, |s, cx| s.set_value("", window, cx));
                            submit_exclude.update(cx, |s, cx| s.set_value("", window, cx));
                            this.profiles_page.node_pool.drawer_error = None;
                            this.profiles_page.node_pool.compose_drawer_open = false;
                            cx.notify();
                        })),
                ),
        )
        .into_any_element()
}

fn render_table_header(
    lang: Lang,
    all_visible_selected: bool,
    visible_selectable_refs: Vec<String>,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let disabled = visible_selectable_refs.is_empty();
    let select_all_tip = tr(lang, "profiles.nodepool.select_all").to_owned();

    h_flex()
        .debug_selector(|| "nodepool-table-header".into())
        .w_full()
        .h(px(32.))
        .flex_shrink_0()
        .px(px(metrics::PAGE_INSET))
        .gap_3()
        .items_center()
        .bg(cx.theme().table_head)
        .border_b_1()
        .border_color(hairline)
        .text_size(px(11.))
        .font_medium()
        .text_color(cx.theme().muted_foreground)
        .child(
            h_flex()
                .w(px(CHECKBOX_COL_WIDTH))
                .flex_shrink_0()
                .items_center()
                .child(render_checkbox(
                    "nodepool-select-all",
                    "nodepool-select-all".to_owned(),
                    all_visible_selected,
                    disabled,
                    Some(select_all_tip),
                    cx.listener(move |this, _, _, cx| {
                        if all_visible_selected {
                            for node_ref in &visible_selectable_refs {
                                this.profiles_page.node_pool.selected_refs.remove(node_ref);
                            }
                        } else {
                            for node_ref in &visible_selectable_refs {
                                this.profiles_page
                                    .node_pool
                                    .selected_refs
                                    .insert(node_ref.clone());
                            }
                        }
                        cx.notify();
                    }),
                    cx,
                )),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(160.))
                .child(tr(lang, "profiles.nodepool.col.name")),
        )
        .child(
            div()
                .w(px(EXIT_COL_WIDTH))
                .flex_shrink_0()
                .child(tr(lang, "profiles.nodepool.col.exit")),
        )
        .child(
            div()
                .w(px(REFS_COL_WIDTH))
                .flex_shrink_0()
                .child(tr(lang, "profiles.nodepool.col.references")),
        )
        .child(
            h_flex()
                .w(px(DELAY_COL_WIDTH))
                .flex_shrink_0()
                .justify_end()
                .child(tr(lang, "profiles.nodepool.col.delay")),
        )
        .child(
            h_flex()
                .w(px(ACTIONS_COL_WIDTH))
                .flex_shrink_0()
                .justify_end()
                .child(tr(lang, "profiles.nodepool.col.actions")),
        )
        .into_any_element()
}

fn render_table_body(
    view: &MainView,
    filtered_nodes: &[&McpNodePoolEntry],
    search_input: &Entity<InputState>,
    has_active_filter: bool,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();

    if view.state.nodes_loading && view.state.nodes.is_empty() {
        return div()
            .debug_selector(|| "nodepool-loading".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .px(px(metrics::PAGE_INSET))
            .py(px(16.))
            .child(crate::pages::skeleton_rows(5))
            .into_any_element();
    }

    if filtered_nodes.is_empty() {
        let empty = if view.state.nodes.is_empty() || !has_active_filter {
            crate::pages::EmptyState::new(
                IconName::Network,
                tr(lang, "profiles.nodepool.empty_title"),
                tr(lang, "profiles.nodepool.empty_desc"),
            )
            .action(
                Button::new("nodepool-empty-import")
                    .debug_selector(|| "nodepool-empty-import".into())
                    .small()
                    .h(px(metrics::COMPACT_CONTROL))
                    .primary()
                    .cursor_pointer()
                    .icon(IconName::Plus)
                    .label(tr(lang, "profiles.nodepool.import.button"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        toggle_import_drawer(this, cx);
                    })),
            )
            .into_any_element()
        } else {
            let clear_search = search_input.clone();
            crate::pages::EmptyState::new(
                IconName::Search,
                tr(lang, "profiles.nodepool.empty_filtered_title"),
                tr(lang, "profiles.nodepool.empty_filtered_desc"),
            )
            .action(
                Button::new("nodepool-clear-filters")
                    .debug_selector(|| "nodepool-clear-filters".into())
                    .small()
                    .h(px(metrics::COMPACT_CONTROL))
                    .outline()
                    .cursor_pointer()
                    .label(tr(lang, "profiles.nodepool.clear_filters"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.profiles_page.node_pool.source_filter = NodeSourceFilter::All;
                        clear_search.update(cx, |s, cx| s.set_value("", window, cx));
                        cx.notify();
                    })),
            )
            .into_any_element()
        };

        return v_flex()
            .debug_selector(|| "nodepool-empty-state".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .items_center()
            .justify_center()
            .px(px(metrics::PAGE_INSET))
            .py(px(16.))
            .child(empty)
            .into_any_element();
    }

    let mut rows = v_flex().w_full();
    for (idx, node) in filtered_nodes.iter().enumerate() {
        rows = rows.child(render_node_row(idx, node, view, hairline, cx));
    }

    div()
        .id("nodepool-table-scroll")
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scrollbar()
        .child(rows)
        .into_any_element()
}

fn render_node_row(
    idx: usize,
    node: &McpNodePoolEntry,
    view: &MainView,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let mono = cx.theme().mono_font_family.clone();
    let readonly = is_provider_readonly(node);
    let selected = !readonly
        && view
            .profiles_page
            .node_pool
            .selected_refs
            .contains(&node.node_ref);
    let node_ref_toggle = node.node_ref.clone();
    let row_selector = format!("nodepool-row-{idx}");

    let (origin_label, origin_color) = match node.origin.as_str() {
        "manual" => (
            tr(lang, "profiles.nodepool.origin.manual"),
            cx.theme().primary,
        ),
        "provider" => (
            tr(lang, "profiles.nodepool.origin.provider"),
            cx.theme().warning,
        ),
        _ => (
            tr(lang, "profiles.nodepool.origin.subscription"),
            cx.theme().muted_foreground,
        ),
    };

    let secondary_meta = if node.origin == "provider" {
        node.provider
            .as_deref()
            .or(node.profile_name.as_deref())
            .map(str::to_owned)
    } else if node.origin == "subscription" {
        node.profile_name.clone()
    } else {
        None
    };

    let checkbox = render_checkbox(
        SharedString::from(format!("nodepool-check-{idx}")),
        format!("nodepool-check-{idx}"),
        selected,
        readonly,
        readonly.then(|| tr(lang, "profiles.nodepool.provider_readonly_tip").to_owned()),
        cx.listener(move |this, _, _, cx| {
            let set = &mut this.profiles_page.node_pool.selected_refs;
            if !set.remove(&node_ref_toggle) {
                set.insert(node_ref_toggle.clone());
            }
            cx.notify();
        }),
        cx,
    );

    let name_col = v_flex()
        .flex_1()
        .min_w(px(160.))
        .gap(px(4.))
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .font_medium()
                        .text_color(if node.hidden {
                            cx.theme().muted_foreground
                        } else {
                            cx.theme().foreground
                        })
                        .child(effective_node_name(node).to_owned()),
                )
                .when(node.hidden, |line| {
                    line.child(tag_pill(
                        tr(lang, "profiles.nodepool.hidden_badge"),
                        false,
                        cx,
                    ))
                }),
        )
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap_1p5()
                .flex_wrap()
                .child(semantic_badge(origin_label, origin_color, cx))
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(5.))
                        .py(px(1.))
                        .rounded(px(4.))
                        .bg(cx.theme().muted.opacity(0.8))
                        .font_family(mono.clone())
                        .text_size(px(10.5))
                        .text_color(cx.theme().muted_foreground)
                        .child(node.protocol.to_ascii_uppercase()),
                )
                .when_some(secondary_meta, |row, meta| {
                    row.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(cx.theme().muted_foreground)
                            .child(meta),
                    )
                })
                .children(
                    node.tags
                        .iter()
                        .take(2)
                        .map(|tag| tag_pill(tag.clone(), false, cx)),
                ),
        );

    let exit_col = render_exit_column(idx, node, view, &mono, cx);
    let refs_col = render_references_column(idx, &node.references, lang, cx);
    let delay_col = render_delay_column(idx, node, view, cx);
    let actions_col = render_actions_column(idx, node, view, cx);

    h_flex()
        .id(SharedString::from(row_selector.clone()))
        .debug_selector(move || row_selector.clone())
        .relative()
        .w_full()
        .px(px(metrics::PAGE_INSET))
        .py(px(9.))
        .gap_3()
        .items_center()
        .border_b_1()
        .border_color(hairline.opacity(0.65))
        .when(selected, |row| row.bg(cx.theme().list_active))
        .when(!selected, |row| {
            row.bg(cx.theme().background)
                .hover(|style| style.bg(cx.theme().list_hover))
        })
        .when(selected, |row| {
            row.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(3.))
                    .bg(cx.theme().primary),
            )
        })
        .child(
            h_flex()
                .w(px(CHECKBOX_COL_WIDTH))
                .flex_shrink_0()
                .items_center()
                .child(checkbox),
        )
        .child(name_col)
        .child(exit_col)
        .child(refs_col)
        .child(delay_col)
        .child(actions_col)
        .into_any_element()
}

fn render_exit_column(
    idx: usize,
    node: &McpNodePoolEntry,
    view: &MainView,
    mono: &SharedString,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();

    if is_provider_readonly(node) {
        return div()
            .w(px(EXIT_COL_WIDTH))
            .flex_shrink_0()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(tr(lang, "profiles.nodepool.provider_readonly"))
            .into_any_element();
    }

    if let Some(tel) = &node.telemetry
        && let Some(primary) = tel.ipv4.as_ref().or(tel.ipv6.as_ref())
    {
        let country_tag = primary
            .country_code
            .as_deref()
            .or(primary.country.as_deref())
            .map(str::to_owned);
        let ip_type_pill = primary
            .ip_type
            .as_deref()
            .map(|kind| render_ip_type_pill(kind, lang, cx));
        let secondary_v6 = (tel.ipv4.is_some() && tel.ipv6.is_some())
            .then(|| tel.ipv6.as_ref().map(|obs| obs.ip.clone()))
            .flatten();

        let mut meta_parts = Vec::new();
        if let Some(asn) = &primary.asn
            && !asn.trim().is_empty()
        {
            meta_parts.push(asn.clone());
        }
        if let Some(org) = &primary.org
            && !org.trim().is_empty()
        {
            meta_parts.push(org.clone());
        }
        let cached_at = format::updated_at(lang, tel.probed_at);
        if !cached_at.is_empty() {
            meta_parts.push(cached_at);
        }
        let meta_line = meta_parts.join(" · ");

        return v_flex()
            .w(px(EXIT_COL_WIDTH))
            .flex_shrink_0()
            .min_w_0()
            .gap(px(3.))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(mono.clone())
                            .font_features(appearance::tabular_nums())
                            .text_size(px(11.5))
                            .text_color(cx.theme().foreground)
                            .child(primary.ip.clone()),
                    )
                    .when_some(country_tag, |row, country| {
                        row.child(tag_pill(country, false, cx))
                    })
                    .when_some(ip_type_pill, |row, pill| row.child(pill))
                    .when_some(secondary_v6, |row, v6_ip| {
                        row.child(
                            div()
                                .id(SharedString::from(format!("nodepool-v6-{idx}")))
                                .tooltip(move |window, cx| {
                                    Tooltip::new(format!("IPv6: {v6_ip}")).build(window, cx)
                                })
                                .child(tag_pill("IPv6", false, cx)),
                        )
                    }),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.))
                            .font_features(appearance::tabular_nums())
                            .text_color(cx.theme().muted_foreground)
                            .child(meta_line),
                    )
                    .when(tel.revision_stale, |row| {
                        row.child(
                            semantic_badge(
                                tr(lang, "profiles.nodepool.telemetry_stale"),
                                cx.theme().warning,
                                cx,
                            )
                            .debug_selector(move || format!("nodepool-stale-{idx}")),
                        )
                    }),
            )
            .into_any_element();
    }

    let probing = view.state.node_probe_pending;
    let node_id = node.node_id.clone();
    let node_ref = node.node_ref.clone();

    h_flex()
        .w(px(EXIT_COL_WIDTH))
        .flex_shrink_0()
        .items_center()
        .gap_2()
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child("—"),
        )
        .child(
            Button::new(SharedString::from(format!("nodepool-probe-row-{idx}")))
                .debug_selector(move || format!("nodepool-probe-row-{idx}"))
                .ghost()
                .xsmall()
                .h(px(22.))
                .px(px(6.))
                .disabled(probing)
                .when(!probing, |b| b.cursor_pointer())
                .label(tr(lang, "profiles.nodepool.probe_row"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let (node_ids, node_refs) = if let Some(id) = &node_id {
                        (vec![id.clone()], Vec::new())
                    } else {
                        (Vec::new(), vec![node_ref.clone()])
                    };
                    this.dispatch(
                        UiAction::ProbeNodeIp {
                            node_ids,
                            node_refs,
                            timeout_secs: Some(PROBE_DEFAULT_TIMEOUT_SECS),
                        },
                        cx,
                    );
                })),
        )
        .into_any_element()
}

fn render_ip_type_pill(ip_type: &str, lang: Lang, cx: &App) -> Div {
    let normalized = ip_type.trim().to_ascii_lowercase();
    let (label, color) = match normalized.as_str() {
        "residential" => (
            tr(lang, "profiles.nodepool.ip_type.residential").to_owned(),
            cx.theme().success,
        ),
        "datacenter" | "hosting" => (
            tr(lang, "profiles.nodepool.ip_type.datacenter").to_owned(),
            cx.theme().danger,
        ),
        "isp" => (
            tr(lang, "profiles.nodepool.ip_type.isp").to_owned(),
            cx.theme().chart_2,
        ),
        "mobile" => (
            tr(lang, "profiles.nodepool.ip_type.mobile").to_owned(),
            cx.theme().warning,
        ),
        _ => (ip_type.to_owned(), cx.theme().muted_foreground),
    };
    semantic_badge(label, color, cx)
}

fn render_references_column(
    idx: usize,
    references: &[McpNodeReference],
    lang: Lang,
    cx: &App,
) -> AnyElement {
    if references.is_empty() {
        return div()
            .w(px(REFS_COL_WIDTH))
            .flex_shrink_0()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(tr(lang, "profiles.nodepool.unreferenced"))
            .into_any_element();
    }

    let first = &references[0];
    let target = if !first.step_name.trim().is_empty() {
        first.step_name.as_str()
    } else if let Some(profile_name) = first.profile_name.as_deref() {
        profile_name
    } else {
        first.scope.as_str()
    };
    let primary_label = i18n::fmt(lang, "profiles.nodepool.ref_prefix", &[("target", target)]);
    let extra = references.len().saturating_sub(1);
    let tooltip_text = references
        .iter()
        .map(|r| {
            let scope = r.profile_name.as_deref().unwrap_or(r.scope.as_str());
            format!("{scope}: {}", r.step_name)
        })
        .collect::<Vec<_>>()
        .join("\n");

    h_flex()
        .id(SharedString::from(format!("nodepool-refs-{idx}")))
        .w(px(REFS_COL_WIDTH))
        .flex_shrink_0()
        .min_w_0()
        .items_center()
        .gap_1()
        .tooltip(move |window, cx| Tooltip::new(tooltip_text.clone()).build(window, cx))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_xs()
                .text_color(cx.theme().foreground)
                .child(primary_label),
        )
        .when(extra > 0, |row| {
            row.child(
                tag_pill(format!("+{extra}"), true, cx).font_features(appearance::tabular_nums()),
            )
        })
        .into_any_element()
}

fn render_delay_column(
    idx: usize,
    node: &McpNodePoolEntry,
    view: &MainView,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let delay_ref = node_delay_ref(node);
    let pending = view.state.node_delay_pending.contains(&delay_ref);
    let error = view.state.node_delay_errors.get(&delay_ref);
    let delay = if error.is_some() {
        None
    } else {
        view.state
            .node_delays
            .get(&delay_ref)
            .copied()
            .or(node.delay_ms)
    };
    let is_provider = is_provider_readonly(node);
    let can_test = !pending && (!is_provider || view.state.core_status != CoreStatus::Offline);
    let error_tip = error.map(|e| e.message.clone());

    let (label, color, is_error) = if let Some(ms) = delay {
        if ms == 0 {
            ("—".to_owned(), cx.theme().danger, true)
        } else {
            (format!("{ms} ms"), appearance::delay_color(ms, cx), false)
        }
    } else if error.is_some() {
        ("—".to_owned(), cx.theme().danger, true)
    } else {
        ("—".to_owned(), appearance::delay_neutral(cx), false)
    };

    Button::new(SharedString::from(format!("nodepool-delay-{idx}")))
        .debug_selector(move || format!("nodepool-delay-{idx}"))
        .ghost()
        .xsmall()
        .w(px(DELAY_COL_WIDTH))
        .h(px(24.))
        .px(px(4.))
        .justify_end()
        .flex_shrink_0()
        .loading(pending)
        .disabled(!can_test)
        .when(can_test, |b| b.cursor_pointer())
        .when_some(error_tip, |b, tip| b.tooltip(tip))
        .child(
            h_flex()
                .items_center()
                .justify_end()
                .gap(px(3.))
                .when(is_error && !pending, |row| {
                    row.child(
                        Icon::new(IconName::TriangleAlert)
                            .size(px(12.))
                            .text_color(cx.theme().danger),
                    )
                })
                .when(!is_error && !pending, |row| {
                    row.child(
                        div()
                            .font_features(appearance::tabular_nums())
                            .text_size(px(12.))
                            .font_semibold()
                            .text_color(color)
                            .whitespace_nowrap()
                            .child(label),
                    )
                }),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.dispatch(
                UiAction::TestNodeDelay {
                    node_refs: vec![delay_ref.clone()],
                    url: DELAY_TEST_URL.into(),
                    timeout_ms: DELAY_TEST_TIMEOUT_MS,
                },
                cx,
            );
        }))
        .into_any_element()
}

fn render_actions_column(
    idx: usize,
    node: &McpNodePoolEntry,
    view: &MainView,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let expected_revision = Some(view.state.nodes_revision);
    let next_hidden = !node.hidden;
    let hide_node_id = node.node_id.clone();
    let hide_clear_ref = node.node_ref.clone();
    let hide_node_ref = if node.node_id.is_some() {
        None
    } else {
        Some(node.node_ref.clone())
    };
    let hide_label = tr(
        lang,
        if node.hidden {
            "profiles.nodepool.restore"
        } else {
            "profiles.nodepool.hide"
        },
    );
    let hide_icon = if node.hidden {
        IconName::Eye
    } else {
        IconName::EyeOff
    };

    let is_manual = node.origin == "manual" && node.node_id.is_some();
    let has_references = !node.references.is_empty();
    let delete_id = node.node_id.clone();
    let delete_tip = if has_references {
        tr(lang, "profiles.nodepool.delete_referenced_tip")
    } else {
        tr(lang, "common.delete")
    };

    h_flex()
        .w(px(ACTIONS_COL_WIDTH))
        .flex_shrink_0()
        .items_center()
        .justify_end()
        .gap_1()
        .child(
            Button::new(SharedString::from(format!("nodepool-hide-{idx}")))
                .debug_selector(move || format!("nodepool-hide-{idx}"))
                .ghost()
                .xsmall()
                .h(px(24.))
                .px(px(6.))
                .cursor_pointer()
                .icon(hide_icon)
                .label(hide_label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if next_hidden {
                        this.profiles_page
                            .node_pool
                            .selected_refs
                            .remove(&hide_clear_ref);
                    }
                    this.dispatch(
                        UiAction::SetNodeHidden {
                            node_id: hide_node_id.clone(),
                            node_ref: hide_node_ref.clone(),
                            hidden: next_hidden,
                            expected_revision,
                            include_hidden: this.state.nodes_include_hidden,
                        },
                        cx,
                    );
                })),
        )
        .when(is_manual, |row| {
            row.child(
                Button::new(SharedString::from(format!("nodepool-delete-{idx}")))
                    .debug_selector(move || format!("nodepool-delete-{idx}"))
                    .ghost()
                    .xsmall()
                    .w(px(24.))
                    .h(px(24.))
                    .icon(gpui_kit::assets::IconName::Trash)
                    .tooltip(delete_tip)
                    .accessibility_label(delete_tip)
                    .disabled(has_references)
                    .when(!has_references, |b| {
                        b.cursor_pointer().text_color(cx.theme().danger)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(id) = &delete_id {
                            this.dispatch(
                                UiAction::DeleteManualNode {
                                    node_id: id.clone(),
                                    expected_revision,
                                    include_hidden: this.state.nodes_include_hidden,
                                },
                                cx,
                            );
                        }
                    })),
            )
        })
        .into_any_element()
}

fn render_checkbox(
    id: impl Into<SharedString>,
    debug_id: String,
    checked: bool,
    disabled: bool,
    tooltip: Option<String>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let check_ink = appearance::contrasting_swatch_ink(cx.theme().primary);
    h_flex()
        .id(id.into())
        .debug_selector(move || debug_id.clone())
        .size(px(16.))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .when(checked && !disabled, |box_el| {
            box_el
                .bg(cx.theme().primary)
                .border_color(cx.theme().primary)
                .child(
                    Icon::new(IconName::Check)
                        .size(px(11.))
                        .text_color(check_ink),
                )
        })
        .when(!checked || disabled, |box_el| {
            box_el
                .bg(cx.theme().background)
                .border_color(cx.theme().border)
        })
        .when(disabled, |box_el| box_el.opacity(0.4))
        .when(!disabled, |box_el| {
            box_el
                .cursor_pointer()
                .hover(|s| s.border_color(cx.theme().primary))
                .on_click(on_click)
        })
        .when_some(tooltip, |box_el, tip| {
            box_el.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        })
        .into_any_element()
}

fn semantic_badge(label: impl Into<SharedString>, color: Hsla, cx: &App) -> Div {
    let dark = cx.theme().is_dark();
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(5.))
        .text_size(px(10.5))
        .line_height(px(15.))
        .font_medium()
        .bg(color.opacity(if dark { 0.16 } else { 0.10 }))
        .border_1()
        .border_color(color.opacity(if dark { 0.34 } else { 0.24 }))
        .text_color(color)
        .child(label.into())
}
