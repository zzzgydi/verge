//! Native three-step GPUI Kit wizard for creating and editing composed profiles.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::appearance::{self, metrics};
use crate::config::pipeline::is_reserved_proxy_name;
use crate::config::rulesets;
use crate::domain::{
    ComposedGroupSpec, ComposedNode, ComposedRecipe, ComposedRoute, ComposedRouting, ProfileId,
};
use crate::i18n::{self, Lang, tr};
use crate::mcp::backend::McpNodePoolEntry;
use crate::pages::filters::contains_ignore_case;
use crate::ui::UiAction;
use crate::view::MainView;
use cell_ui::palette as c;
use cell_ui::prelude::{TwExt as _, ink};
use cell_ui::tokens::{icon as I, space, style};
use cell_ui::{
    Align as CellAlign, Badge as CellBadge, BadgeVariant as CellBadgeVariant, Button as CellButton,
    ButtonVariant as CellButtonVariant, Icon as CellIcon, Input as CellInput, Menu as CellMenu,
    MenuItem as CellMenuItem, Placement as CellPlacement, SearchField as CellSearchField,
    Side as CellSide,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _, WindowExt as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Editor, EditorState, InputEvent, InputState},
    scroll::ScrollableElement as _,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use super::nodepool::{
    DialogSubmission, effective_node_name, format_node_short_id, format_node_source,
};
use super::pipeline_editor::YamlSnapshot;

const DEFAULT_PRIMARY_GROUP: &str = "Proxy";
const DEFAULT_HEALTH_CHECK_URL: &str = "https://www.gstatic.com/generate_204";
const DEFAULT_HEALTH_CHECK_INTERVAL: u64 = 300;
const GROUP_TYPES: [&str; 4] = ["select", "url-test", "fallback", "load-balance"];
const BUILTIN_TARGETS: [&str; 4] = ["DIRECT", "REJECT", "REJECT-DROP", "PASS"];
const BUILTIN_GROUP_MEMBERS: [&str; 2] = ["DIRECT", "REJECT"];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum WizardStep {
    #[default]
    Nodes,
    Groups,
    Routing,
}

impl WizardStep {
    const ALL: [Self; 3] = [Self::Nodes, Self::Groups, Self::Routing];

    fn index(self) -> usize {
        match self {
            Self::Nodes => 0,
            Self::Groups => 1,
            Self::Routing => 2,
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Nodes => "composer-step-nodes",
            Self::Groups => "composer-step-groups",
            Self::Routing => "composer-step-routing",
        }
    }

    fn label_key(self) -> &'static str {
        match self {
            Self::Nodes => "profiles.composer.step.nodes",
            Self::Groups => "profiles.composer.step.groups",
            Self::Routing => "profiles.composer.step.routing",
        }
    }

    fn prev(self) -> Option<Self> {
        match self {
            Self::Nodes => None,
            Self::Groups => Some(Self::Nodes),
            Self::Routing => Some(Self::Groups),
        }
    }

    fn next(self) -> Option<Self> {
        match self {
            Self::Nodes => Some(Self::Groups),
            Self::Groups => Some(Self::Routing),
            Self::Routing => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct PoolNodeOption {
    pub(super) node_id: String,
    pub(super) node_ref: String,
    pub(super) name: String,
    pub(super) origin: String,
    pub(super) protocol: String,
    pub(super) source_label: String,
    pub(super) short_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct RuleSetOption {
    id: String,
    name: String,
    category: String,
    source: String,
    behavior: String,
    format: String,
    builtin: bool,
}

struct NodeLineState {
    uid: u64,
    node_id: String,
    alias_input: Entity<InputState>,
    last_alias: String,
    dialer: Option<String>,
    _subscription: Subscription,
}

struct GroupDraftState {
    uid: u64,
    name_input: Entity<InputState>,
    last_name: String,
    group_type: String,
    proxies: Vec<String>,
    url_input: Entity<InputState>,
    interval_input: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

enum RouteKind {
    RuleSet(String),
    CustomRule {
        input: Entity<InputState>,
        _subscription: Subscription,
    },
}

struct RouteDraftState {
    uid: u64,
    kind: RouteKind,
    target: String,
    download_proxy: Option<String>,
}

struct ComposerState {
    lang: Lang,
    editing_id: Option<ProfileId>,
    recipe_version: u32,
    step: WizardStep,
    name_input: Entity<InputState>,
    search_input: Entity<InputState>,
    pool_nodes: Vec<PoolNodeOption>,
    pool_index: HashMap<String, usize>,
    // Pool revision, language and allowed sources are fixed for this dialog.
    pool_search: RefCell<PoolSearch>,
    rule_sets: Vec<RuleSetOption>,
    ruleset_index: HashMap<String, usize>,
    templates: Vec<(String, ComposedRouting)>,
    active_template: Option<String>,
    nodes: Vec<NodeLineState>,
    groups: Vec<GroupDraftState>,
    selected_group_uid: Option<u64>,
    auto_sync_default_group: bool,
    routing_download_proxy: Option<String>,
    routing_fallback: String,
    routes: Vec<RouteDraftState>,
    merge_editor: Entity<EditorState>,
    merge_expanded: bool,
    last_validated_merge_yaml: YamlSnapshot,
    merge_error: Option<String>,
    merge_key_count: usize,
    next_uid: u64,
    submission: Entity<DialogSubmission>,
    _subscriptions: Vec<Subscription>,
}

pub(super) fn collect_pool_nodes(nodes: &[McpNodePoolEntry], lang: Lang) -> Vec<PoolNodeOption> {
    let mut out = Vec::new();
    let mut seen_ids = HashSet::new();
    for node in nodes {
        if node.origin == "provider" {
            continue;
        }
        if node.origin != "manual" && node.origin != "subscription" {
            continue;
        }
        let Some(node_id) = node
            .node_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
        else {
            continue;
        };
        if !seen_ids.insert(node_id.clone()) {
            continue;
        }
        let source_label = if node.origin == "manual" {
            tr(lang, "profiles.nodepool.origin.manual").to_owned()
        } else {
            format_node_source(node)
                .unwrap_or_else(|| tr(lang, "profiles.nodepool.origin.subscription").to_owned())
        };
        out.push(PoolNodeOption {
            node_id,
            node_ref: node.node_ref.clone(),
            name: effective_node_name(node).to_owned(),
            origin: node.origin.clone(),
            protocol: node.protocol.clone(),
            source_label,
            short_id: format_node_short_id(node),
        });
    }
    out
}

#[derive(Default)]
pub(super) struct PoolSearch {
    query: Option<String>,
    indices: Rc<[usize]>,
}

impl PoolSearch {
    pub(super) fn filter(&mut self, pool: &[PoolNodeOption], query: &str) -> Rc<[usize]> {
        let query = query.trim().to_lowercase();
        if self.query.as_ref() != Some(&query) {
            self.indices = pool
                .iter()
                .enumerate()
                .filter_map(|(index, node)| {
                    matches_normalized_pool_search(node, &query).then_some(index)
                })
                .collect();
            self.query = Some(query);
        }
        self.indices.clone()
    }
}

#[cfg(test)]
pub(super) fn matches_pool_search(node: &PoolNodeOption, query: &str) -> bool {
    matches_normalized_pool_search(node, &query.trim().to_lowercase())
}

fn matches_normalized_pool_search(node: &PoolNodeOption, query: &str) -> bool {
    query.is_empty()
        || contains_ignore_case(&node.node_id, query)
        || contains_ignore_case(&node.short_id, query)
        || contains_ignore_case(&node.name, query)
        || contains_ignore_case(&node.source_label, query)
        || contains_ignore_case(&node.origin, query)
        || contains_ignore_case(&node.protocol, query)
}

pub(super) fn next_unique_name(base: &str, fallback: &str, used: &HashSet<String>) -> String {
    let candidate = base.trim();
    let root = if candidate.is_empty() || is_reserved_proxy_name(candidate) {
        let fb = fallback.trim();
        if fb.is_empty() || is_reserved_proxy_name(fb) {
            "Node"
        } else {
            fb
        }
    } else {
        candidate
    };
    if !used.contains(root) && !is_reserved_proxy_name(root) {
        return root.to_owned();
    }
    for n in 2u32.. {
        let next = format!("{root}-{n}");
        if !used.contains(&next) && !is_reserved_proxy_name(&next) {
            return next;
        }
    }
    unreachable!("unbounded u32 suffix search always terminates")
}

pub(super) fn find_graph_cycle(edges: &HashMap<String, Vec<String>>) -> Option<Vec<String>> {
    let mut keys: Vec<&String> = edges.keys().collect();
    keys.sort();
    let mut state: HashMap<&str, u8> = HashMap::new();
    let mut stack: Vec<String> = Vec::new();

    fn dfs<'a>(
        node: &'a str,
        edges: &'a HashMap<String, Vec<String>>,
        state: &mut HashMap<&'a str, u8>,
        stack: &mut Vec<String>,
    ) -> Option<Vec<String>> {
        state.insert(node, 1);
        stack.push(node.to_owned());
        if let Some(neighbors) = edges.get(node) {
            for next in neighbors {
                match state.get(next.as_str()).copied().unwrap_or(0) {
                    1 => {
                        let pos = stack.iter().position(|n| n == next).unwrap_or(0);
                        let mut cycle = stack[pos..].to_vec();
                        cycle.push(next.clone());
                        return Some(cycle);
                    }
                    0 => {
                        if let Some(cycle) = dfs(next.as_str(), edges, state, stack) {
                            return Some(cycle);
                        }
                    }
                    _ => {}
                }
            }
        }
        stack.pop();
        state.insert(node, 2);
        None
    }

    for key in keys {
        if state.get(key.as_str()).copied().unwrap_or(0) == 0
            && let Some(cycle) = dfs(key.as_str(), edges, &mut state, &mut stack)
        {
            return Some(cycle);
        }
    }
    None
}

pub(super) fn is_builtin_target(name: &str) -> bool {
    BUILTIN_TARGETS
        .iter()
        .any(|builtin| builtin.eq_ignore_ascii_case(name))
}

fn template_label(lang: Lang, key: &str) -> String {
    match key {
        "basic" => tr(lang, "profiles.composer.routing.template.basic").to_owned(),
        "domestic" => tr(lang, "profiles.composer.routing.template.domestic").to_owned(),
        "on_demand" => tr(lang, "profiles.composer.routing.template.on_demand").to_owned(),
        "custom" => tr(lang, "profiles.composer.routing.template.custom").to_owned(),
        other => other.to_owned(),
    }
}

fn normalize_group_type(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    if GROUP_TYPES.contains(&lower.as_str()) {
        lower
    } else {
        "select".to_owned()
    }
}

fn group_needs_health_check(group_type: &str) -> bool {
    matches!(group_type, "url-test" | "fallback" | "load-balance")
}

impl ComposerState {
    fn new(
        view: &MainView,
        existing: Option<(ProfileId, String, ComposedRecipe)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let lang = view.lang();
        let pool_nodes = collect_pool_nodes(&view.state.nodes, lang);
        let selected_refs = view.profiles_page.node_pool.selected_refs.clone();
        let rule_sets: Vec<RuleSetOption> = view
            .state
            .rule_sets
            .iter()
            .map(|rs| RuleSetOption {
                id: rs.id.clone(),
                name: rs.name.clone(),
                category: rs.category.clone(),
                source: rs.source.clone(),
                behavior: rs.behavior.clone(),
                format: rs.format.clone(),
                builtin: rs.builtin,
            })
            .collect();
        let templates = rulesets::templates();

        let (editing_id, initial_name, existing_recipe) = match existing {
            Some((id, name, recipe)) => (Some(id), name, Some(recipe)),
            None => (None, String::new(), None),
        };
        let recipe_version = existing_recipe
            .as_ref()
            .map(|r| r.version)
            .filter(|v| *v > 0)
            .unwrap_or_else(|| ComposedRecipe::default().version);

        let name_input = cx.new(|cx| {
            let state = InputState::new(window, cx)
                .placeholder(tr(lang, "profiles.nodepool.compose.name_placeholder"));
            if initial_name.is_empty() {
                state
            } else {
                state.default_value(initial_name)
            }
        });
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, "profiles.composer.nodes.search_placeholder"))
        });
        let initial_merge_yaml = existing_recipe
            .as_ref()
            .and_then(|r| r.verge_merge.as_ref())
            .filter(|map| !map.is_empty())
            .and_then(|map| serde_yaml::to_string(map).ok())
            .unwrap_or_default();
        let merge_editor = cx.new(|cx| {
            let state = EditorState::new(window, cx).language("yaml");
            if initial_merge_yaml.is_empty() {
                state
            } else {
                state.default_value(initial_merge_yaml)
            }
        });
        let submission = cx.new(|_| DialogSubmission::default());

        let name_sub = cx.subscribe(&name_input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.clear_error(cx);
            }
        });
        let search_sub = cx.subscribe(&search_input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) && this.step == WizardStep::Nodes {
                cx.notify();
            }
        });
        let merge_sub = cx.subscribe(&merge_editor, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.clear_error(cx);
                this.refresh_merge_validation(cx);
            }
        });
        let merge_obs = cx.observe(&merge_editor, |this, _, cx| {
            this.refresh_merge_validation(cx);
        });

        let pool_index: HashMap<String, usize> = pool_nodes
            .iter()
            .enumerate()
            .map(|(i, opt)| (opt.node_id.clone(), i))
            .collect();
        let ruleset_index: HashMap<String, usize> = rule_sets
            .iter()
            .enumerate()
            .map(|(i, rs)| (rs.id.clone(), i))
            .collect();

        let mut state = Self {
            lang,
            editing_id,
            recipe_version,
            step: WizardStep::Nodes,
            name_input,
            search_input,
            pool_nodes,
            pool_index,
            pool_search: RefCell::default(),
            rule_sets,
            ruleset_index,
            templates,
            active_template: None,
            nodes: Vec::new(),
            groups: Vec::new(),
            selected_group_uid: None,
            auto_sync_default_group: existing_recipe.is_none(),
            routing_download_proxy: None,
            routing_fallback: DEFAULT_PRIMARY_GROUP.to_owned(),
            routes: Vec::new(),
            merge_editor,
            merge_expanded: false,
            last_validated_merge_yaml: YamlSnapshot::default(),
            merge_error: None,
            merge_key_count: 0,
            next_uid: 1,
            submission,
            _subscriptions: vec![name_sub, search_sub, merge_sub, merge_obs],
        };

        state.refresh_merge_validation(cx);
        if let Some(recipe) = existing_recipe {
            for cn in recipe.nodes {
                let alias = cn
                    .alias
                    .as_deref()
                    .map(str::trim)
                    .filter(|a| !a.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        state
                            .pool_nodes
                            .iter()
                            .find(|p| p.node_id == cn.node_id)
                            .map(|p| p.name.clone())
                            .unwrap_or_else(|| cn.node_id.clone())
                    });
                let dialer = cn
                    .dialer
                    .as_deref()
                    .map(str::trim)
                    .filter(|d| !d.is_empty())
                    .map(str::to_owned);
                state.push_node_line(cn.node_id, alias, dialer, window, cx);
            }
            for spec in recipe.groups {
                state.push_group_from_spec(spec, window, cx);
            }
            state.selected_group_uid = state.groups.first().map(|g| g.uid);
            state.load_routing(recipe.routing, window, cx);
        } else {
            let preselected: Vec<(String, String)> = state
                .pool_nodes
                .iter()
                .filter(|opt| selected_refs.contains(&opt.node_ref))
                .map(|opt| (opt.node_id.clone(), opt.name.trim().to_owned()))
                .collect();
            for (node_id, alias) in preselected {
                state.push_node_line(node_id, alias, None, window, cx);
            }
            let mut seen_members = HashSet::new();
            let default_members: Vec<String> = state
                .nodes
                .iter()
                .map(|n| n.last_alias.trim())
                .filter(|alias| {
                    !alias.is_empty()
                        && *alias != DEFAULT_PRIMARY_GROUP
                        && !is_reserved_proxy_name(alias)
                        && seen_members.insert((*alias).to_owned())
                })
                .map(str::to_owned)
                .collect();
            let default_group = ComposedGroupSpec {
                name: DEFAULT_PRIMARY_GROUP.to_owned(),
                group_type: "select".to_owned(),
                proxies: default_members,
                url: None,
                interval: None,
            };
            state.push_group_from_spec(default_group, window, cx);
            state.selected_group_uid = state.groups.first().map(|g| g.uid);

            if let Some((key, routing)) = state
                .templates
                .iter()
                .find(|(k, _)| k == "basic")
                .or_else(|| state.templates.first())
                .cloned()
            {
                state.active_template = Some(key);
                state.load_routing(routing, window, cx);
            }
        }

        state
    }

    fn alloc_uid(&mut self) -> u64 {
        let id = self.next_uid;
        self.next_uid = self.next_uid.saturating_add(1);
        id
    }

    fn clear_error(&self, cx: &mut App) {
        if self.submission.read(cx).error.is_some() {
            self.submission.update(cx, |state, cx| {
                state.error = None;
                cx.notify();
            });
        }
    }

    fn set_error(&self, message: String, cx: &mut App) {
        self.submission.update(cx, |state, cx| {
            state.error = Some(message);
            cx.notify();
        });
    }

    fn refresh_merge_validation(&mut self, cx: &mut Context<Self>) {
        let Some(raw) = self
            .last_validated_merge_yaml
            .changed_text(self.merge_editor.read(cx))
        else {
            return;
        };
        let (next_count, next_error) = match crate::config::parse_composed_verge_merge_yaml(raw) {
            Ok(Some(map)) => (map.len(), None),
            Ok(None) => (0, None),
            Err(err) => (0, Some(err.message)),
        };
        if self.merge_key_count != next_count || self.merge_error != next_error {
            self.merge_key_count = next_count;
            self.merge_error = next_error;
            cx.notify();
        }
    }

    fn used_names(&self, cx: &App) -> HashSet<String> {
        let mut names = HashSet::new();
        for node in &self.nodes {
            let live = node.alias_input.read(cx).value().trim().to_owned();
            if !live.is_empty() {
                names.insert(live);
            }
            if !node.last_alias.is_empty() {
                names.insert(node.last_alias.clone());
            }
        }
        for group in &self.groups {
            let live = group.name_input.read(cx).value().trim().to_owned();
            if !live.is_empty() {
                names.insert(live);
            }
            if !group.last_name.is_empty() {
                names.insert(group.last_name.clone());
            }
        }
        names
    }

    fn current_node_aliases(&self, cx: &App) -> Vec<String> {
        self.nodes
            .iter()
            .filter_map(|n| {
                let alias = n.alias_input.read(cx).value().trim().to_owned();
                if !alias.is_empty() {
                    Some(alias)
                } else if !n.last_alias.is_empty() {
                    Some(n.last_alias.clone())
                } else {
                    None
                }
            })
            .collect()
    }

    fn current_group_names(&self, cx: &App) -> Vec<String> {
        self.groups
            .iter()
            .filter_map(|g| {
                let name = g.name_input.read(cx).value().trim().to_owned();
                if !name.is_empty() {
                    Some(name)
                } else if !g.last_name.is_empty() {
                    Some(g.last_name.clone())
                } else {
                    None
                }
            })
            .collect()
    }

    fn default_route_target(&self, cx: &App) -> String {
        self.current_group_names(cx)
            .into_iter()
            .next()
            .or_else(|| self.current_node_aliases(cx).into_iter().next())
            .unwrap_or_else(|| "DIRECT".to_owned())
    }

    fn push_node_line(
        &mut self,
        node_id: String,
        alias: String,
        dialer: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let uid = self.alloc_uid();
        let lang = self.lang;
        let alias_clone = alias.clone();
        let alias_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(alias_clone)
                .placeholder(tr(lang, "profiles.composer.nodes.alias_placeholder"))
        });
        let subscription = cx.subscribe(&alias_input, move |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.sync_node_alias(uid, cx);
            }
        });
        self.nodes.push(NodeLineState {
            uid,
            node_id,
            alias_input,
            last_alias: alias,
            dialer,
            _subscription: subscription,
        });
    }

    fn name_exists_elsewhere(
        &self,
        name: &str,
        exclude_node_uid: Option<u64>,
        exclude_group_uid: Option<u64>,
        cx: &App,
    ) -> bool {
        self.nodes.iter().any(|n| {
            Some(n.uid) != exclude_node_uid
                && (n.last_alias == name || n.alias_input.read(cx).value().trim() == name)
        }) || self.groups.iter().any(|g| {
            Some(g.uid) != exclude_group_uid
                && (g.last_name == name || g.name_input.read(cx).value().trim() == name)
        })
    }

    fn dropdown_group_names(&self, cx: &App) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for g in &self.groups {
            let raw = g.name_input.read(cx).value();
            let name = raw.trim();
            if !name.is_empty() && !is_reserved_proxy_name(name) && seen.insert(name.to_owned()) {
                out.push(name.to_owned());
            }
        }
        out
    }

    fn dropdown_node_aliases(&self, cx: &App) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for n in &self.nodes {
            let raw = n.alias_input.read(cx).value();
            let alias = raw.trim();
            if !alias.is_empty() && !is_reserved_proxy_name(alias) && seen.insert(alias.to_owned())
            {
                out.push(alias.to_owned());
            }
        }
        out
    }

    fn add_node_instance(
        &mut self,
        node_id: String,
        base_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let alias = base_name.trim().to_owned();
        let can_sync_default = !alias.is_empty()
            && !is_reserved_proxy_name(&alias)
            && !self.name_exists_elsewhere(&alias, None, None, cx);
        self.push_node_line(node_id, alias.clone(), None, window, cx);
        if self.auto_sync_default_group
            && can_sync_default
            && let Some(first_group) = self.groups.first_mut()
            && !first_group.proxies.contains(&alias)
        {
            first_group.proxies.push(alias);
        }
        self.clear_error(cx);
        cx.notify();
    }

    fn replace_node_id(&mut self, uid: u64, new_node_id: String, cx: &mut Context<Self>) {
        let Some(node) = self.nodes.iter_mut().find(|n| n.uid == uid) else {
            return;
        };
        if node.node_id == new_node_id {
            return;
        }
        node.node_id = new_node_id;
        self.clear_error(cx);
        cx.notify();
    }

    fn remove_node_line(&mut self, uid: u64, cx: &mut Context<Self>) {
        let Some(pos) = self.nodes.iter().position(|n| n.uid == uid) else {
            return;
        };
        let removed = self.nodes.remove(pos);
        let live_alias = removed.alias_input.read(cx).value().trim().to_owned();
        let removed_aliases: Vec<String> = [live_alias, removed.last_alias]
            .into_iter()
            .filter(|a| !a.is_empty() && !is_reserved_proxy_name(a))
            .collect();

        for alias in removed_aliases {
            if self.name_exists_elsewhere(&alias, None, None, cx) {
                continue;
            }
            for other in &mut self.nodes {
                if other.dialer.as_deref() == Some(alias.as_str()) {
                    other.dialer = None;
                }
            }
            for group in &mut self.groups {
                group.proxies.retain(|member| member != &alias);
            }
            if self.routing_download_proxy.as_deref() == Some(alias.as_str()) {
                self.routing_download_proxy = None;
            }
            for route in &mut self.routes {
                if route.download_proxy.as_deref() == Some(alias.as_str()) {
                    route.download_proxy = None;
                }
            }
            if self.routing_fallback == alias {
                self.routing_fallback = self.default_route_target(cx);
            }
        }
        self.clear_error(cx);
        cx.notify();
    }

    fn set_node_dialer(&mut self, uid: u64, dialer: Option<String>, cx: &mut Context<Self>) {
        let Some(node) = self.nodes.iter_mut().find(|n| n.uid == uid) else {
            return;
        };
        if node.dialer == dialer {
            return;
        }
        node.dialer = dialer;
        self.clear_error(cx);
        cx.notify();
    }

    fn sync_node_alias(&mut self, uid: u64, cx: &mut Context<Self>) {
        let Some(idx) = self.nodes.iter().position(|n| n.uid == uid) else {
            return;
        };
        let new_alias = self.nodes[idx]
            .alias_input
            .read(cx)
            .value()
            .trim()
            .to_owned();
        let old_alias = self.nodes[idx].last_alias.clone();
        self.clear_error(cx);
        if new_alias.is_empty() || new_alias == old_alias || is_reserved_proxy_name(&new_alias) {
            cx.notify();
            return;
        }
        if self.name_exists_elsewhere(&new_alias, Some(uid), None, cx) {
            cx.notify();
            return;
        }
        let old_reserved = is_reserved_proxy_name(&old_alias);
        let old_shared = !old_alias.is_empty()
            && !old_reserved
            && self.name_exists_elsewhere(&old_alias, Some(uid), None, cx);
        self.nodes[idx].last_alias = new_alias.clone();
        if !old_alias.is_empty() && !old_reserved && !old_shared {
            self.propagate_reference_rename(&old_alias, &new_alias, Some(uid), None);
        } else if self.auto_sync_default_group {
            let first_group_name = self
                .groups
                .first()
                .map(|g| g.name_input.read(cx).value().trim().to_owned());
            if let Some(first_group) = self.groups.first_mut()
                && first_group_name.as_deref() != Some(new_alias.as_str())
                && !first_group.proxies.contains(&new_alias)
            {
                first_group.proxies.push(new_alias);
            }
        }
        cx.notify();
    }

    fn propagate_reference_rename(
        &mut self,
        old_name: &str,
        new_name: &str,
        renamed_node_uid: Option<u64>,
        renamed_group_uid: Option<u64>,
    ) {
        if let Some(node_uid) = renamed_node_uid {
            for node in &mut self.nodes {
                if node.uid != node_uid && node.dialer.as_deref() == Some(old_name) {
                    node.dialer = Some(new_name.to_owned());
                }
            }
        }
        for group in &mut self.groups {
            if Some(group.uid) == renamed_group_uid {
                continue;
            }
            for member in &mut group.proxies {
                if member == old_name {
                    *member = new_name.to_owned();
                }
            }
        }
        if self.routing_download_proxy.as_deref() == Some(old_name) {
            self.routing_download_proxy = Some(new_name.to_owned());
        }
        if self.routing_fallback == old_name {
            self.routing_fallback = new_name.to_owned();
        }
        for route in &mut self.routes {
            if route.target == old_name {
                route.target = new_name.to_owned();
            }
            if route.download_proxy.as_deref() == Some(old_name) {
                route.download_proxy = Some(new_name.to_owned());
            }
        }
    }

    fn push_group_from_spec(
        &mut self,
        spec: ComposedGroupSpec,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> u64 {
        let uid = self.alloc_uid();
        let lang = self.lang;
        let name = spec.name.trim().to_owned();
        let group_type = normalize_group_type(&spec.group_type);
        let url_str = spec.url.unwrap_or_default();
        let interval_str = spec.interval.map(|v| v.to_string()).unwrap_or_default();

        let name_clone = name.clone();
        let name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(name_clone)
                .placeholder(tr(lang, "profiles.composer.groups.name_placeholder"))
        });
        let url_input = cx.new(|cx| {
            let s = InputState::new(window, cx).placeholder(DEFAULT_HEALTH_CHECK_URL);
            if url_str.is_empty() {
                s
            } else {
                s.default_value(url_str)
            }
        });
        let interval_input = cx.new(|cx| {
            let s = InputState::new(window, cx).placeholder("300");
            if interval_str.is_empty() {
                s
            } else {
                s.default_value(interval_str)
            }
        });

        let name_sub = cx.subscribe(&name_input, move |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.sync_group_name(uid, cx);
            }
        });
        let url_sub = cx.subscribe(&url_input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.clear_error(cx);
            }
        });
        let interval_sub = cx.subscribe(&interval_input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.clear_error(cx);
            }
        });

        self.groups.push(GroupDraftState {
            uid,
            name_input,
            last_name: name,
            group_type,
            proxies: spec.proxies,
            url_input,
            interval_input,
            _subscriptions: vec![name_sub, url_sub, interval_sub],
        });
        uid
    }

    fn add_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let used = self.used_names(cx);
        let base = if !used.contains(DEFAULT_PRIMARY_GROUP) {
            DEFAULT_PRIMARY_GROUP
        } else if !used.contains("Auto") {
            "Auto"
        } else {
            "Group"
        };
        let name = next_unique_name(base, "Group", &used);
        let uid = self.push_group_from_spec(
            ComposedGroupSpec {
                name,
                group_type: "select".to_owned(),
                proxies: Vec::new(),
                url: None,
                interval: None,
            },
            window,
            cx,
        );
        self.selected_group_uid = Some(uid);
        self.clear_error(cx);
        cx.notify();
    }

    fn remove_group(&mut self, uid: u64, cx: &mut Context<Self>) {
        let Some(pos) = self.groups.iter().position(|g| g.uid == uid) else {
            return;
        };
        if pos == 0 {
            self.auto_sync_default_group = false;
        }
        let removed = self.groups.remove(pos);
        let live_name = removed.name_input.read(cx).value().trim().to_owned();
        let removed_names: Vec<String> = [live_name, removed.last_name]
            .into_iter()
            .filter(|n| !n.is_empty() && !is_reserved_proxy_name(n))
            .collect();

        for name in removed_names {
            if self.name_exists_elsewhere(&name, None, None, cx) {
                continue;
            }
            for other in &mut self.groups {
                other.proxies.retain(|member| member != &name);
            }
            if self.routing_download_proxy.as_deref() == Some(name.as_str()) {
                self.routing_download_proxy = None;
            }
            for route in &mut self.routes {
                if route.download_proxy.as_deref() == Some(name.as_str()) {
                    route.download_proxy = None;
                }
            }
            if self.routing_fallback == name {
                self.routing_fallback = self.default_route_target(cx);
            }
        }
        if self.selected_group_uid == Some(uid) {
            self.selected_group_uid = self
                .groups
                .get(pos)
                .or_else(|| self.groups.last())
                .map(|g| g.uid);
        }
        self.clear_error(cx);
        cx.notify();
    }

    fn move_group(&mut self, uid: u64, delta: isize, cx: &mut Context<Self>) {
        let Some(pos) = self.groups.iter().position(|g| g.uid == uid) else {
            return;
        };
        let target = pos as isize + delta;
        if target < 0 || target as usize >= self.groups.len() {
            return;
        }
        self.groups.swap(pos, target as usize);
        self.auto_sync_default_group = false;
        self.clear_error(cx);
        cx.notify();
    }

    fn sync_group_name(&mut self, uid: u64, cx: &mut Context<Self>) {
        let Some(idx) = self.groups.iter().position(|g| g.uid == uid) else {
            return;
        };
        let new_name = self.groups[idx]
            .name_input
            .read(cx)
            .value()
            .trim()
            .to_owned();
        let old_name = self.groups[idx].last_name.clone();
        self.clear_error(cx);
        if new_name.is_empty() || new_name == old_name || is_reserved_proxy_name(&new_name) {
            cx.notify();
            return;
        }
        if self.name_exists_elsewhere(&new_name, None, Some(uid), cx) {
            cx.notify();
            return;
        }
        let old_reserved = is_reserved_proxy_name(&old_name);
        let old_shared = !old_name.is_empty()
            && !old_reserved
            && self.name_exists_elsewhere(&old_name, None, Some(uid), cx);
        self.groups[idx].last_name = new_name.clone();
        if !old_name.is_empty() && !old_reserved && !old_shared {
            self.propagate_reference_rename(&old_name, &new_name, None, Some(uid));
        }
        cx.notify();
    }

    fn set_group_type(
        &mut self,
        uid: u64,
        group_type: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(group) = self.groups.iter_mut().find(|g| g.uid == uid) else {
            return;
        };
        let normalized = normalize_group_type(group_type);
        if group.group_type == normalized {
            return;
        }
        group.group_type = normalized.clone();
        if group_needs_health_check(&normalized) {
            if group.url_input.read(cx).value().trim().is_empty() {
                group.url_input.update(cx, |input, cx| {
                    input.set_value(DEFAULT_HEALTH_CHECK_URL, window, cx);
                });
            }
            if group.interval_input.read(cx).value().trim().is_empty() {
                group.interval_input.update(cx, |input, cx| {
                    input.set_value(DEFAULT_HEALTH_CHECK_INTERVAL.to_string(), window, cx);
                });
            }
        }
        self.clear_error(cx);
        cx.notify();
    }

    fn add_group_member(&mut self, uid: u64, member: String, cx: &mut Context<Self>) {
        if let Some(pos) = self.groups.iter().position(|g| g.uid == uid) {
            if pos == 0 {
                self.auto_sync_default_group = false;
            }
            if !self.groups[pos].proxies.contains(&member) {
                self.groups[pos].proxies.push(member);
                self.clear_error(cx);
                cx.notify();
            }
        }
    }

    fn add_all_nodes_to_group(&mut self, uid: u64, cx: &mut Context<Self>) {
        let aliases = self.dropdown_node_aliases(cx);
        let Some(pos) = self.groups.iter().position(|g| g.uid == uid) else {
            return;
        };
        let group_name = self.groups[pos]
            .name_input
            .read(cx)
            .value()
            .trim()
            .to_owned();
        if pos == 0 {
            self.auto_sync_default_group = false;
        }
        let mut changed = false;
        for alias in aliases {
            if alias != group_name && !self.groups[pos].proxies.contains(&alias) {
                self.groups[pos].proxies.push(alias);
                changed = true;
            }
        }
        if changed {
            self.clear_error(cx);
            cx.notify();
        }
    }

    fn remove_group_member(&mut self, uid: u64, member_idx: usize, cx: &mut Context<Self>) {
        if let Some(pos) = self.groups.iter().position(|g| g.uid == uid)
            && member_idx < self.groups[pos].proxies.len()
        {
            if pos == 0 {
                self.auto_sync_default_group = false;
            }
            self.groups[pos].proxies.remove(member_idx);
            self.clear_error(cx);
            cx.notify();
        }
    }

    fn move_group_member(
        &mut self,
        uid: u64,
        member_idx: usize,
        delta: isize,
        cx: &mut Context<Self>,
    ) {
        if let Some(pos) = self.groups.iter().position(|g| g.uid == uid) {
            let target = member_idx as isize + delta;
            if target >= 0 && (target as usize) < self.groups[pos].proxies.len() {
                if pos == 0 {
                    self.auto_sync_default_group = false;
                }
                self.groups[pos].proxies.swap(member_idx, target as usize);
                self.clear_error(cx);
                cx.notify();
            }
        }
    }

    fn load_routing(
        &mut self,
        routing: ComposedRouting,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.routing_download_proxy = routing
            .download_proxy
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        self.routing_fallback = if routing.fallback.trim().is_empty() {
            self.default_route_target(cx)
        } else {
            routing.fallback.trim().to_owned()
        };
        self.routes.clear();
        for route in routing.rules {
            self.push_route_from_domain(route, window, cx);
        }
    }

    fn push_route_from_domain(
        &mut self,
        route: ComposedRoute,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let uid = self.alloc_uid();
        let lang = self.lang;
        let kind = if let Some(ruleset_id) = route
            .ruleset
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
        {
            RouteKind::RuleSet(ruleset_id)
        } else {
            let raw = route.rule.unwrap_or_default();
            let input = cx.new(|cx| {
                let s = InputState::new(window, cx)
                    .placeholder(tr(lang, "profiles.composer.routing.rule_placeholder"));
                if raw.is_empty() {
                    s
                } else {
                    s.default_value(raw)
                }
            });
            let sub = cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.clear_error(cx);
                }
            });
            RouteKind::CustomRule {
                input,
                _subscription: sub,
            }
        };
        let target = if route.target.trim().is_empty() {
            self.default_route_target(cx)
        } else {
            route.target.trim().to_owned()
        };
        let download_proxy = route
            .download_proxy
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        self.routes.push(RouteDraftState {
            uid,
            kind,
            target,
            download_proxy,
        });
    }

    fn apply_template(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut routing) = self
            .templates
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, r)| r.clone())
        else {
            return;
        };
        // If user renamed the primary "Proxy" group in Step 2, remap template's default "Proxy" references cleanly.
        let group_names = self.current_group_names(cx);
        let node_aliases = self.current_node_aliases(cx);
        let has_proxy = group_names.iter().any(|g| g == DEFAULT_PRIMARY_GROUP)
            || node_aliases.iter().any(|n| n == DEFAULT_PRIMARY_GROUP);
        if !has_proxy && let Some(primary) = group_names.first().or_else(|| node_aliases.first()) {
            if routing.fallback == DEFAULT_PRIMARY_GROUP {
                routing.fallback = primary.clone();
            }
            if routing.download_proxy.as_deref() == Some(DEFAULT_PRIMARY_GROUP) {
                routing.download_proxy = Some(primary.clone());
            }
            for rule in &mut routing.rules {
                if rule.target == DEFAULT_PRIMARY_GROUP {
                    rule.target = primary.clone();
                }
                if rule.download_proxy.as_deref() == Some(DEFAULT_PRIMARY_GROUP) {
                    rule.download_proxy = Some(primary.clone());
                }
            }
        }
        self.load_routing(routing, window, cx);
        self.active_template = Some(key.to_owned());
        self.clear_error(cx);
        cx.notify();
    }

    fn add_ruleset_route(
        &mut self,
        ruleset_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.default_route_target(cx);
        self.push_route_from_domain(
            ComposedRoute {
                ruleset: Some(ruleset_id),
                rule: None,
                target,
                download_proxy: None,
            },
            window,
            cx,
        );
        self.clear_error(cx);
        cx.notify();
    }

    fn add_custom_route(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.default_route_target(cx);
        self.push_route_from_domain(
            ComposedRoute {
                ruleset: None,
                rule: Some(String::new()),
                target,
                download_proxy: None,
            },
            window,
            cx,
        );
        self.clear_error(cx);
        cx.notify();
    }

    fn remove_route(&mut self, uid: u64, cx: &mut Context<Self>) {
        if let Some(pos) = self.routes.iter().position(|r| r.uid == uid) {
            self.routes.remove(pos);
            self.clear_error(cx);
            cx.notify();
        }
    }

    fn move_route(&mut self, uid: u64, delta: isize, cx: &mut Context<Self>) {
        let Some(pos) = self.routes.iter().position(|r| r.uid == uid) else {
            return;
        };
        let target = pos as isize + delta;
        if target < 0 || target as usize >= self.routes.len() {
            return;
        }
        self.routes.swap(pos, target as usize);
        self.clear_error(cx);
        cx.notify();
    }

    fn set_route_ruleset(&mut self, uid: u64, ruleset_id: String, cx: &mut Context<Self>) {
        let Some(route) = self.routes.iter_mut().find(|r| r.uid == uid) else {
            return;
        };
        if let RouteKind::RuleSet(current) = &mut route.kind {
            if *current == ruleset_id {
                return;
            }
            *current = ruleset_id;
            self.clear_error(cx);
            cx.notify();
        }
    }

    fn set_route_target(&mut self, uid: u64, target: String, cx: &mut Context<Self>) {
        let Some(route) = self.routes.iter_mut().find(|r| r.uid == uid) else {
            return;
        };
        if route.target == target {
            return;
        }
        route.target = target;
        self.clear_error(cx);
        cx.notify();
    }

    fn set_route_download_proxy(
        &mut self,
        uid: u64,
        download_proxy: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(route) = self.routes.iter_mut().find(|r| r.uid == uid) else {
            return;
        };
        if route.download_proxy == download_proxy {
            return;
        }
        route.download_proxy = download_proxy;
        self.clear_error(cx);
        cx.notify();
    }

    fn build_recipe(
        &self,
        require_name: bool,
        cx: &App,
    ) -> Result<(String, ComposedRecipe), String> {
        let lang = self.lang;
        let name = self.name_input.read(cx).value().trim().to_owned();
        if require_name && name.is_empty() {
            return Err(tr(lang, "profiles.nodepool.compose.error_empty_name").to_owned());
        }
        if self.nodes.is_empty() {
            return Err(tr(lang, "profiles.composer.error.no_nodes").to_owned());
        }

        let mut node_aliases = HashSet::new();
        let mut nodes = Vec::with_capacity(self.nodes.len());
        let mut dialer_edges: HashMap<String, Vec<String>> = HashMap::new();
        for line in &self.nodes {
            let alias = line.alias_input.read(cx).value().trim().to_owned();
            if alias.is_empty() {
                return Err(tr(lang, "profiles.composer.error.empty_alias").to_owned());
            }
            if is_reserved_proxy_name(&alias) {
                return Err(i18n::fmt(
                    lang,
                    "profiles.composer.error.reserved_name",
                    &[("name", &alias)],
                ));
            }
            if !node_aliases.insert(alias.clone()) {
                return Err(i18n::fmt(
                    lang,
                    "profiles.composer.error.duplicate_alias",
                    &[("name", &alias)],
                ));
            }
            let dialer = line
                .dialer
                .as_deref()
                .map(str::trim)
                .filter(|d| !d.is_empty())
                .map(str::to_owned);
            nodes.push(ComposedNode {
                node_id: line.node_id.clone(),
                alias: Some(alias),
                dialer,
            });
        }

        for node in &nodes {
            let alias = node.alias.as_deref().unwrap_or_default();
            if let Some(dialer) = node.dialer.as_deref() {
                if dialer == alias || !node_aliases.contains(dialer) {
                    return Err(i18n::fmt(
                        lang,
                        "profiles.composer.error.invalid_dialer",
                        &[("alias", alias), ("dialer", dialer)],
                    ));
                }
                dialer_edges.insert(alias.to_owned(), vec![dialer.to_owned()]);
            }
        }
        if let Some(cycle) = find_graph_cycle(&dialer_edges) {
            return Err(i18n::fmt(
                lang,
                "profiles.composer.error.dialer_cycle",
                &[("cycle", &cycle.join(" -> "))],
            ));
        }

        let mut group_names = HashSet::new();
        let mut groups = Vec::with_capacity(self.groups.len());
        for group in &self.groups {
            let gname = group.name_input.read(cx).value().trim().to_owned();
            if gname.is_empty() {
                return Err(tr(lang, "profiles.composer.error.empty_group_name").to_owned());
            }
            if is_reserved_proxy_name(&gname) {
                return Err(i18n::fmt(
                    lang,
                    "profiles.composer.error.reserved_name",
                    &[("name", &gname)],
                ));
            }
            if node_aliases.contains(&gname) || !group_names.insert(gname.clone()) {
                return Err(i18n::fmt(
                    lang,
                    "profiles.composer.error.duplicate_group_name",
                    &[("name", &gname)],
                ));
            }
            if group.proxies.is_empty() {
                return Err(i18n::fmt(
                    lang,
                    "profiles.composer.error.empty_group_members",
                    &[("name", &gname)],
                ));
            }
            let (url, interval) = if group_needs_health_check(&group.group_type) {
                let raw_url = group.url_input.read(cx).value().trim().to_owned();
                let url = (!raw_url.is_empty()).then_some(raw_url);
                let raw_interval = group.interval_input.read(cx).value().trim().to_owned();
                let interval = if raw_interval.is_empty() {
                    None
                } else {
                    match raw_interval.parse::<u64>() {
                        Ok(val) if val > 0 => Some(val),
                        _ => {
                            return Err(i18n::fmt(
                                lang,
                                "profiles.composer.error.invalid_interval",
                                &[("name", &gname)],
                            ));
                        }
                    }
                };
                (url, interval)
            } else {
                (None, None)
            };
            groups.push(ComposedGroupSpec {
                name: gname,
                group_type: group.group_type.clone(),
                proxies: group.proxies.clone(),
                url,
                interval,
            });
        }

        let mut group_edges: HashMap<String, Vec<String>> = HashMap::new();
        for group in &groups {
            let mut nested = Vec::new();
            for member in &group.proxies {
                if member == &group.name {
                    return Err(i18n::fmt(
                        lang,
                        "profiles.composer.error.group_cycle",
                        &[("cycle", &format!("{} -> {}", group.name, group.name))],
                    ));
                }
                if group_names.contains(member) {
                    nested.push(member.clone());
                } else if !node_aliases.contains(member) && !is_builtin_target(member) {
                    return Err(i18n::fmt(
                        lang,
                        "profiles.composer.error.missing_member",
                        &[("group", &group.name), ("member", member)],
                    ));
                }
            }
            if !nested.is_empty() {
                group_edges.insert(group.name.clone(), nested);
            }
        }
        if let Some(cycle) = find_graph_cycle(&group_edges) {
            return Err(i18n::fmt(
                lang,
                "profiles.composer.error.group_cycle",
                &[("cycle", &cycle.join(" -> "))],
            ));
        }

        let is_valid_target = |target: &str| {
            !target.is_empty()
                && (group_names.contains(target)
                    || node_aliases.contains(target)
                    || is_builtin_target(target))
        };

        let fallback = self.routing_fallback.trim().to_owned();
        if !is_valid_target(&fallback) {
            return Err(i18n::fmt(
                lang,
                "profiles.composer.error.invalid_target",
                &[("target", &fallback)],
            ));
        }
        if let Some(dp) = self.routing_download_proxy.as_deref()
            && !is_valid_target(dp)
        {
            return Err(i18n::fmt(
                lang,
                "profiles.composer.error.invalid_target",
                &[("target", dp)],
            ));
        }

        let mut rules = Vec::with_capacity(self.routes.len());
        for (idx, route) in self.routes.iter().enumerate() {
            let ordinal = (idx + 1).to_string();
            let (ruleset, rule) = match &route.kind {
                RouteKind::RuleSet(id) => {
                    let id = id.trim().to_owned();
                    if id.is_empty() {
                        return Err(i18n::fmt(
                            lang,
                            "profiles.composer.error.empty_ruleset",
                            &[("index", &ordinal)],
                        ));
                    }
                    (Some(id), None)
                }
                RouteKind::CustomRule { input, .. } => {
                    let raw = input.read(cx).value().trim().to_owned();
                    if raw.is_empty() {
                        return Err(i18n::fmt(
                            lang,
                            "profiles.composer.error.empty_rule",
                            &[("index", &ordinal)],
                        ));
                    }
                    (None, Some(raw))
                }
            };
            let target = route.target.trim().to_owned();
            if !is_valid_target(&target) {
                return Err(i18n::fmt(
                    lang,
                    "profiles.composer.error.invalid_target",
                    &[("target", &target)],
                ));
            }
            let download_proxy = if ruleset.is_some() {
                if let Some(dp) = route.download_proxy.as_deref()
                    && !is_valid_target(dp)
                {
                    return Err(i18n::fmt(
                        lang,
                        "profiles.composer.error.invalid_target",
                        &[("target", dp)],
                    ));
                }
                route.download_proxy.clone()
            } else {
                None
            };
            rules.push(ComposedRoute {
                ruleset,
                rule,
                target,
                download_proxy,
            });
        }

        Ok((
            name,
            ComposedRecipe {
                version: self.recipe_version,
                nodes,
                groups,
                routing: ComposedRouting {
                    download_proxy: self.routing_download_proxy.clone(),
                    rules,
                    fallback,
                },
                verge_merge: None,
            },
        ))
    }

    fn build_recipe_checked(
        &self,
        require_name: bool,
        cx: &App,
    ) -> Result<(String, ComposedRecipe), RecipeBuildError> {
        let (name, mut recipe) = self
            .build_recipe(require_name, cx)
            .map_err(RecipeBuildError::General)?;
        let raw_merge = self.merge_editor.read(cx).value().to_string();
        recipe.verge_merge = crate::config::parse_composed_verge_merge_yaml(&raw_merge)
            .map_err(|err| RecipeBuildError::MergeYaml(err.message))?;
        Ok((name, recipe))
    }
}

enum RecipeBuildError {
    General(String),
    MergeYaml(String),
}

fn apply_recipe_build_error(
    state_entity: &Entity<ComposerState>,
    error: RecipeBuildError,
    cx: &mut App,
) {
    match error {
        RecipeBuildError::General(message) => {
            state_entity.update(cx, |state, cx| state.set_error(message, cx));
        }
        RecipeBuildError::MergeYaml(message) => {
            // Keep YAML validation feedback strictly in the fixed-height inline status slot
            // instead of inserting a duplicate footer Alert that shifts dialog height.
            state_entity.update(cx, |state, cx| {
                state.clear_error(cx);
                state.merge_error = Some(message);
                state.step = WizardStep::Routing;
                state.merge_expanded = true;
                cx.notify();
            });
        }
    }
}

fn dispatch_preview(
    state_entity: &Entity<ComposerState>,
    view_entity: &Entity<MainView>,
    cx: &mut App,
) {
    let built = state_entity.read(cx).build_recipe_checked(false, cx);
    match built {
        Ok((_, recipe)) => {
            state_entity.update(cx, |state, cx| state.clear_error(cx));
            view_entity.update(cx, |this, cx| {
                this.dispatch(UiAction::PreviewComposition { recipe }, cx);
            });
        }
        Err(error) => {
            apply_recipe_build_error(state_entity, error, cx);
        }
    }
}

fn dispatch_submit(
    state_entity: &Entity<ComposerState>,
    view_entity: &Entity<MainView>,
    cx: &mut App,
) {
    let (editing_id, submission, built) = {
        let state = state_entity.read(cx);
        (
            state.editing_id.clone(),
            state.submission.clone(),
            state.build_recipe_checked(true, cx),
        )
    };
    match built {
        Ok((name, recipe)) => {
            view_entity.update(cx, |this, cx| {
                this.submit_node_dialog(
                    UiAction::ComposeProfile {
                        id: editing_id,
                        name,
                        recipe,
                    },
                    &submission,
                    cx,
                );
            });
        }
        Err(error) => {
            apply_recipe_build_error(state_entity, error, cx);
        }
    }
}

pub(crate) fn open(
    view: &mut MainView,
    existing: Option<(ProfileId, String, ComposedRecipe)>,
    window: &mut Window,
    cx: &mut Context<MainView>,
) {
    let lang = view.lang();
    let is_edit = existing.is_some();
    let view_entity = cx.entity();
    let composer_state = cx.new(|cx| ComposerState::new(view, existing, window, cx));
    let submission = composer_state.read(cx).submission.clone();
    let observation = Rc::new((
        cx.observe(&composer_state, |_, _, cx| cx.notify()),
        cx.observe(&submission, |_, _, cx| cx.notify()),
    ));
    let initial_focus = Cell::new(true);

    window.open_dialog(cx, move |dialog, window, cx| {
        let _observation = &observation;
        let win_size = window.bounds().size;
        let dialog_width = px((f32::from(win_size.width) - 80.).clamp(580., 800.));
        let body_height = px((f32::from(win_size.height) - 290.).clamp(240., 430.));

        let (step, name_input, node_count, group_count, route_count, pending, error) = {
            let state = composer_state.read(cx);
            let sub = state.submission.read(cx);
            (
                state.step,
                state.name_input.clone(),
                state.nodes.len(),
                state.groups.len(),
                state.routes.len(),
                sub.pending,
                sub.error.clone(),
            )
        };
        if initial_focus.replace(false) {
            name_input.focus_handle(cx).focus(window, cx);
        }

        let title = if is_edit {
            tr(lang, "profiles.composer.title_edit")
        } else {
            tr(lang, "profiles.nodepool.compose.title")
        };
        let submit_label = if is_edit {
            tr(lang, "profiles.composer.save_edit")
        } else {
            tr(lang, "profiles.nodepool.compose.submit")
        };

        let stepper = render_stepper(
            &composer_state,
            step,
            [node_count, group_count, route_count],
            lang,
            cx,
        );
        let step_body = match step {
            WizardStep::Nodes => render_step_nodes(&composer_state, body_height, lang, cx),
            WizardStep::Groups => render_step_groups(&composer_state, body_height, lang, cx),
            WizardStep::Routing => render_step_routing(&composer_state, body_height, lang, cx),
        };

        let preview_state = composer_state.clone();
        let preview_view = view_entity.clone();
        let prev_state = composer_state.clone();
        let next_state = composer_state.clone();
        let submit_state = composer_state.clone();
        let submit_view = view_entity.clone();

        dialog
            .title(title)
            .width(dialog_width)
            .child(
                v_flex()
                    .debug_selector(|| "nodepool-compose-dialog".into())
                    .w_full()
                    .gap_3()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(cx.theme().foreground)
                                    .child(tr(lang, "profiles.nodepool.compose.name_label")),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "nodepool-compose-name".into())
                                    .flex_1()
                                    .min_w_0()
                                    .child(CellInput::new(&name_input).disabled(pending)),
                            ),
                    )
                    .child(stepper)
                    .child(step_body),
            )
            .on_ok(|_, _, _| false)
            .footer(
                v_flex()
                    .w_full()
                    .gap_2()
                    .when_some(error, |footer, message| {
                        footer.child(
                            div()
                                .debug_selector(|| "nodepool-dialog-error".into())
                                .child(Alert::error("nodepool-compose-error", message)),
                        )
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_none()
                                    .debug_selector(|| "composer-preview-btn".into())
                                    .child(
                                        CellButton::new("composer-preview-btn")
                                            .variant(CellButtonVariant::Secondary)
                                            .leading(CellIcon::Eye)
                                            .disabled(pending)
                                            .label(tr(lang, "profiles.composer.preview"))
                                            .on_click(move |_, _, cx| {
                                                dispatch_preview(
                                                    &preview_state,
                                                    &preview_view,
                                                    cx,
                                                );
                                            }),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_n(space::_8)
                                    .child(
                                        div()
                                            .flex_none()
                                            .debug_selector(|| "nodepool-compose-cancel".into())
                                            .child(
                                                CellButton::new("nodepool-compose-cancel")
                                                    .variant(CellButtonVariant::Secondary)
                                                    .label(tr(lang, "common.cancel"))
                                                    .on_click(|_, window, cx| {
                                                        window.close_dialog(cx);
                                                    }),
                                            ),
                                    )
                                    .when_some(step.prev(), |bar, prev_step| {
                                        bar.child(
                                            div()
                                                .flex_none()
                                                .debug_selector(|| "composer-prev-btn".into())
                                                .child(
                                                    CellButton::new("composer-prev-btn")
                                                        .variant(CellButtonVariant::Secondary)
                                                        .leading(CellIcon::Back)
                                                        .disabled(pending)
                                                        .label(tr(lang, "profiles.composer.prev"))
                                                        .on_click(move |_, _, cx| {
                                                            prev_state.update(cx, |s, cx| {
                                                                s.step = prev_step;
                                                                cx.notify();
                                                            });
                                                        }),
                                                ),
                                        )
                                    })
                                    .when_some(step.next(), |bar, next_step| {
                                        bar.child(
                                            div()
                                                .flex_none()
                                                .debug_selector(|| "composer-next-btn".into())
                                                .child(
                                                    CellButton::new("composer-next-btn")
                                                        .variant(CellButtonVariant::Primary)
                                                        .disabled(pending)
                                                        .label(tr(lang, "profiles.composer.next"))
                                                        .on_click(move |_, _, cx| {
                                                            next_state.update(cx, |s, cx| {
                                                                s.step = next_step;
                                                                cx.notify();
                                                            });
                                                        }),
                                                ),
                                        )
                                    })
                                    .child({
                                        let btn = Button::new("nodepool-compose-submit")
                                            .debug_selector(|| "nodepool-compose-submit".into())
                                            .loading(pending)
                                            .disabled(pending)
                                            .when(!pending, |b| b.cursor_pointer())
                                            .label(submit_label)
                                            .on_click(move |_, _, cx| {
                                                dispatch_submit(&submit_state, &submit_view, cx);
                                            });
                                        if step == WizardStep::Routing {
                                            btn.primary()
                                        } else {
                                            btn.outline()
                                        }
                                    }),
                            ),
                    ),
            )
    });
}

fn render_stepper(
    state_entity: &Entity<ComposerState>,
    active_step: WizardStep,
    counts: [usize; 3],
    lang: Lang,
    cx: &App,
) -> AnyElement {
    let border = cx.theme().border;
    let muted_bg = cx.theme().muted;
    let primary = cx.theme().primary;
    let badge_ink = appearance::contrasting_swatch_ink(primary);

    h_flex()
        .w_full()
        .p(px(3.))
        .gap(px(4.))
        .rounded(px(8.))
        .bg(muted_bg)
        .border_1()
        .border_color(border)
        .children(WizardStep::ALL.map(|step| {
            let idx = step.index();
            let selected = active_step == step;
            let count = counts[idx];
            let step_state = state_entity.clone();
            let id = step.id();
            h_flex()
                .id(SharedString::from(id))
                .debug_selector(move || id.into())
                .flex_1()
                .min_w_0()
                .h(px(30.))
                .px_2p5()
                .gap_1p5()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .border_1()
                .cursor_pointer()
                .when(selected, |el| {
                    el.bg(cx.theme().group_box)
                        .border_color(cx.theme().list_active_border.opacity(0.75))
                        .shadow(appearance::elevated_pill_shadows(cx))
                })
                .when(!selected, |el| {
                    el.border_color(transparent_black())
                        .hover(|s| s.bg(cx.theme().background.opacity(0.5)))
                })
                .on_click(move |_, _, cx| {
                    step_state.update(cx, |s, cx| {
                        if s.step != step {
                            s.step = step;
                            cx.notify();
                        }
                    });
                })
                .child(
                    h_flex()
                        .size(px(18.))
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .rounded(px(9.))
                        .text_size(px(10.5))
                        .font_semibold()
                        .font_features(appearance::tabular_nums())
                        .when(selected, |b| b.bg(primary).text_color(badge_ink))
                        .when(!selected, |b| {
                            b.bg(cx.theme().background)
                                .border_1()
                                .border_color(border)
                                .text_color(cx.theme().muted_foreground)
                        })
                        .child((idx + 1).to_string()),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .when(selected, |t| {
                            t.font_medium().text_color(cx.theme().foreground)
                        })
                        .when(!selected, |t| t.text_color(cx.theme().muted_foreground))
                        .child(tr(lang, step.label_key())),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(11.))
                        .font_features(appearance::tabular_nums())
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("({count})")),
                )
        }))
        .into_any_element()
}

fn render_step_nodes(
    state_entity: &Entity<ComposerState>,
    body_height: Pixels,
    lang: Lang,
    cx: &App,
) -> AnyElement {
    let border = cx.theme().border;
    let well_bg = appearance::well_background(cx);
    let mono = cx.theme().mono_font_family.clone();

    let state = state_entity.read(cx);
    let search_query = state.search_input.read(cx).value();
    let pool_empty = state.pool_nodes.is_empty();

    let line_aliases: Vec<SharedString> = state
        .nodes
        .iter()
        .map(|n| n.alias_input.read(cx).value())
        .collect();
    let group_name_vals: Vec<SharedString> = state
        .groups
        .iter()
        .map(|g| g.name_input.read(cx).value())
        .collect();

    let mut counts_by_id: HashMap<&str, usize> = HashMap::with_capacity(state.nodes.len());
    let mut alias_counts: HashMap<&str, usize> = HashMap::with_capacity(state.nodes.len());
    for (node, raw_alias) in state.nodes.iter().zip(&line_aliases) {
        *counts_by_id.entry(node.node_id.as_str()).or_default() += 1;
        let trimmed = raw_alias.trim();
        if !trimmed.is_empty() {
            *alias_counts.entry(trimmed).or_default() += 1;
        }
    }
    let group_names: HashSet<&str> = group_name_vals
        .iter()
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
        .collect();

    let filtered_pool = state
        .pool_search
        .borrow_mut()
        .filter(&state.pool_nodes, &search_query);

    let pool_header = i18n::fmt(
        lang,
        "profiles.composer.nodes.pool_title",
        &[("count", &filtered_pool.len().to_string())],
    );
    let selected_header = i18n::fmt(
        lang,
        "profiles.composer.nodes.selected_title",
        &[("count", &state.nodes.len().to_string())],
    );

    let left_pane = v_flex()
        .w(px(296.))
        .flex_shrink_0()
        .h_full()
        .min_h_0()
        .rounded(px(8.))
        .bg(well_bg)
        .border_1()
        .border_color(border)
        .overflow_hidden()
        .child(
            v_flex()
                .w_full()
                .flex_shrink_0()
                .p_2()
                .gap_1p5()
                .border_b_1()
                .border_color(border)
                .child(
                    div()
                        .text_xs()
                        .font_medium()
                        .font_features(appearance::tabular_nums())
                        .text_color(cx.theme().foreground)
                        .child(pool_header),
                )
                .child(
                    div()
                        .debug_selector(|| "composer-node-search".into())
                        .w_full()
                        .child(CellSearchField::new(&state.search_input)),
                ),
        )
        .child(
            div()
                .id("composer-pool-list")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .child(if pool_empty {
                    div()
                        .p_3()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(lang, "profiles.composer.nodes.empty_pool"))
                        .into_any_element()
                } else if filtered_pool.is_empty() {
                    div()
                        .p_3()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(lang, "profiles.composer.nodes.empty_search"))
                        .into_any_element()
                } else {
                    v_flex()
                        .w_full()
                        .children(filtered_pool.iter().enumerate().map(|(idx, &pool_idx)| {
                            let opt = &state.pool_nodes[pool_idx];
                            let added_count =
                                counts_by_id.get(opt.node_id.as_str()).copied().unwrap_or(0);
                            let add_state = state_entity.clone();
                            let add_id = opt.node_id.clone();
                            let add_name = opt.name.clone();
                            let btn_id = format!("composer-pool-add-{idx}");
                            let dbg_id = btn_id.clone();
                            let add_tip = if added_count > 0 {
                                tr(lang, "profiles.composer.nodes.add_line")
                            } else {
                                tr(lang, "profiles.composer.nodes.add")
                            };
                            let proto = opt.protocol.to_ascii_uppercase();

                            h_flex()
                                .w_full()
                                .px_2p5()
                                .py_1p5()
                                .gap_2()
                                .items_center()
                                .justify_between()
                                .border_b_1()
                                .border_color(border.opacity(0.6))
                                .hover(|s| s.bg(cx.theme().background.opacity(0.55)))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(2.))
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
                                                        .text_xs()
                                                        .font_medium()
                                                        .text_color(cx.theme().foreground)
                                                        .child(opt.name.clone()),
                                                )
                                                .when(added_count > 0, |row| {
                                                    row.child(
                                                        div()
                                                            .font_features(
                                                                appearance::tabular_nums(),
                                                            )
                                                            .child(
                                                                CellBadge::new(format!(
                                                                    "×{added_count}"
                                                                ))
                                                                .variant(CellBadgeVariant::Tinted),
                                                            ),
                                                    )
                                                }),
                                        )
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .min_w_0()
                                                .items_center()
                                                .gap_1p5()
                                                .text_size(px(10.5))
                                                .text_color(cx.theme().muted_foreground)
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .font_family(mono.clone())
                                                        .child(proto),
                                                )
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .truncate()
                                                        .child(opt.source_label.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .font_family(mono.clone())
                                                        .child(opt.short_id.clone()),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("{btn_id}-wrap")))
                                        .flex_none()
                                        .debug_selector(move || dbg_id)
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(add_tip).build(window, cx)
                                        })
                                        .child(
                                            CellButton::new(SharedString::from(btn_id))
                                                .variant(CellButtonVariant::Icon)
                                                .icon(CellIcon::Plus)
                                                .icon_size(I::SM)
                                                .on_click(move |_, window, cx| {
                                                    add_state.update(cx, |s, cx| {
                                                        s.add_node_instance(
                                                            add_id.clone(),
                                                            add_name.clone(),
                                                            window,
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        ),
                                )
                        }))
                        .into_any_element()
                }),
        );

    let right_pane = v_flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .min_h_0()
        .rounded(px(8.))
        .bg(well_bg)
        .border_1()
        .border_color(border)
        .overflow_hidden()
        .child(
            h_flex()
                .w_full()
                .flex_shrink_0()
                .px_3()
                .py_2()
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(border)
                .child(
                    div()
                        .text_xs()
                        .font_medium()
                        .font_features(appearance::tabular_nums())
                        .text_color(cx.theme().foreground)
                        .child(selected_header),
                ),
        )
        .child(
            div()
                .id("composer-selected-lines")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .child(if state.nodes.is_empty() {
                    div()
                        .p_3()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(lang, "profiles.composer.nodes.empty_selected"))
                        .into_any_element()
                } else {
                    v_flex()
                        .w_full()
                        .children(state.nodes.iter().zip(&line_aliases).enumerate().map(
                            |(idx, (node, raw_alias))| {
                                let uid = node.uid;
                                let live_alias = raw_alias.trim();
                                let pool_meta = state
                                    .pool_index
                                    .get(node.node_id.as_str())
                                    .and_then(|&i| state.pool_nodes.get(i));
                                let source_desc = pool_meta
                                    .map(|opt| format!("{} · {}", opt.name, opt.source_label));
                                let dup_base = pool_meta.map(|opt| opt.name.clone()).unwrap_or_else(
                                    || {
                                        if !live_alias.is_empty() {
                                            live_alias.to_owned()
                                        } else {
                                            node.node_id.clone()
                                        }
                                    },
                                );
                                let alias_error: Option<String> = if live_alias.is_empty() {
                                    Some(tr(lang, "profiles.composer.error.empty_alias").to_owned())
                                } else if is_reserved_proxy_name(live_alias) {
                                    Some(i18n::fmt(
                                        lang,
                                        "profiles.composer.error.reserved_name",
                                        &[("name", live_alias)],
                                    ))
                                } else if alias_counts.get(live_alias).copied().unwrap_or(0) > 1
                                    || group_names.contains(live_alias)
                                {
                                    Some(
                                        tr(lang, "profiles.composer.nodes.alias_conflict")
                                            .to_owned(),
                                    )
                                } else {
                                    None
                                };

                                let dialer_active = node.dialer.is_some();
                                let dialer_label: SharedString = match node.dialer.as_deref() {
                                    Some(d) => SharedString::from(d.to_owned()),
                                    None => SharedString::from(tr(
                                        lang,
                                        "profiles.composer.nodes.dialer_none",
                                    )),
                                };
                                let dialer_state = state_entity.clone();
                                let replace_state = state_entity.clone();
                                let dup_state = state_entity.clone();
                                let dup_node_id = node.node_id.clone();
                                let remove_state = state_entity.clone();

                                let alias_dbg = format!("composer-line-alias-{idx}");
                                let alias_err_dbg = format!("composer-line-alias-error-{idx}");
                                let dialer_id = format!("composer-line-dialer-{idx}");
                                let dialer_dbg = dialer_id.clone();
                                let replace_id = format!("composer-line-replace-{idx}");
                                let replace_dbg = replace_id.clone();
                                let dup_id = format!("composer-line-dup-{idx}");
                                let dup_dbg = dup_id.clone();
                                let del_id = format!("composer-line-remove-{idx}");
                                let del_dbg = del_id.clone();

                                v_flex()
                                    .w_full()
                                    .px_3()
                                    .py_2()
                                    .gap_1p5()
                                    .border_b_1()
                                    .border_color(border.opacity(0.6))
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                h_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .font_family(mono.clone())
                                                            .text_size(px(10.5))
                                                            .text_color(cx.theme().muted_foreground)
                                                            .child(node.node_id.clone()),
                                                    )
                                                    .when_some(source_desc, |row, desc| {
                                                        row.child(
                                                            div()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_size(px(11.))
                                                                .text_color(
                                                                    cx.theme().muted_foreground,
                                                                )
                                                                .child(desc),
                                                        )
                                                    })
                                                    .when(pool_meta.is_none(), |row| {
                                                        row.child(
                                                            CellBadge::new(tr(
                                                                lang,
                                                                "profiles.composer.nodes.missing_pool",
                                                            ))
                                                            .variant(CellBadgeVariant::Warning),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                h_flex()
                                                    .flex_shrink_0()
                                                    .items_center()
                                                    .gap_1()
                                                    .when(pool_meta.is_none(), |actions| {
                                                        actions.child(
                                                            ComposerDropdown::new(
                                                                SharedString::from(replace_id),
                                                                tr(
                                                                    lang,
                                                                    "profiles.composer.nodes.replace",
                                                                ),
                                                                move |cx| {
                                                                    let state =
                                                                        replace_state.read(cx);
                                                                    if state.pool_nodes.is_empty() {
                                                                        return vec![
                                                                            ComposerMenuEntry::item(
                                                                                tr(
                                                                                    lang,
                                                                                    "profiles.composer.nodes.empty_pool",
                                                                                ),
                                                                            )
                                                                            .disabled(true),
                                                                        ];
                                                                    }
                                                                    state
                                                                        .pool_nodes
                                                                        .iter()
                                                                        .map(|opt| {
                                                                            let display = if opt
                                                                                .short_id
                                                                                .is_empty()
                                                                            {
                                                                                format!(
                                                                                    "{} · {}",
                                                                                    opt.name,
                                                                                    opt.source_label
                                                                                )
                                                                            } else {
                                                                                format!(
                                                                                    "{} · {} ({})",
                                                                                    opt.name,
                                                                                    opt.source_label,
                                                                                    opt.short_id
                                                                                )
                                                                            };
                                                                            let next_id =
                                                                                opt.node_id.clone();
                                                                            let st =
                                                                                replace_state
                                                                                    .clone();
                                                                            ComposerMenuEntry::item(
                                                                                display,
                                                                            )
                                                                            .icon(CellIcon::Network)
                                                                            .on_click(
                                                                                move |_, cx| {
                                                                                    st.update(
                                                                                        cx,
                                                                                        |s, cx| {
                                                                                            s.replace_node_id(
                                                                                                uid,
                                                                                                next_id.clone(),
                                                                                                cx,
                                                                                            );
                                                                                        },
                                                                                    );
                                                                                },
                                                                            )
                                                                        })
                                                                        .collect()
                                                                },
                                                            )
                                                            .debug_id(SharedString::from(
                                                                replace_dbg,
                                                            ))
                                                            .leading_icon(CellIcon::Swap)
                                                            .disabled(pool_empty)
                                                            .tooltip(tr(
                                                                lang,
                                                                "profiles.composer.nodes.replace_tip",
                                                            ))
                                                            .menu_width(240.),
                                                        )
                                                    })
                                                    .child(
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "{dup_id}-wrap"
                                                            )))
                                                            .flex_none()
                                                            .debug_selector(move || dup_dbg)
                                                            .tooltip(move |window, cx| {
                                                                Tooltip::new(tr(
                                                                    lang,
                                                                    "profiles.composer.nodes.add_line",
                                                                ))
                                                                .build(window, cx)
                                                            })
                                                            .child(
                                                                CellButton::new(SharedString::from(
                                                                    dup_id,
                                                                ))
                                                                .variant(CellButtonVariant::Icon)
                                                                .icon(CellIcon::Plus)
                                                                .icon_size(I::SM)
                                                                .on_click(move |_, window, cx| {
                                                                    dup_state.update(
                                                                        cx,
                                                                        |s, cx| {
                                                                            s.add_node_instance(
                                                                                dup_node_id.clone(),
                                                                                dup_base.clone(),
                                                                                window,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    );
                                                                }),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "{del_id}-wrap"
                                                            )))
                                                            .flex_none()
                                                            .debug_selector(move || del_dbg)
                                                            .tooltip(move |window, cx| {
                                                                Tooltip::new(tr(
                                                                    lang,
                                                                    "common.delete",
                                                                ))
                                                                .build(window, cx)
                                                            })
                                                            .child(
                                                                CellButton::new(SharedString::from(
                                                                    del_id,
                                                                ))
                                                                .variant(CellButtonVariant::Icon)
                                                                .icon_slot(CellIcon::Trash.el(
                                                                    I::SM,
                                                                    ink(c::DESTRUCTIVE, cx),
                                                                ))
                                                                .on_click(move |_, _, cx| {
                                                                    remove_state.update(
                                                                        cx,
                                                                        |s, cx| {
                                                                            s.remove_node_line(
                                                                                uid, cx,
                                                                            );
                                                                        },
                                                                    );
                                                                }),
                                                            ),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .debug_selector(move || alias_dbg)
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(CellInput::new(&node.alias_input)),
                                            )
                                            .child(
                                                h_flex()
                                                    .flex_shrink_0()
                                                    .items_center()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .text_size(px(11.))
                                                            .text_color(cx.theme().muted_foreground)
                                                            .child(tr(
                                                                lang,
                                                                "profiles.composer.nodes.dialer_label",
                                                            )),
                                                    )
                                                    .child(
                                                        ComposerDropdown::new(
                                                            SharedString::from(dialer_id),
                                                            dialer_label.clone(),
                                                            move |cx| {
                                                                let state = dialer_state.read(cx);
                                                                let dialer_current = state
                                                                    .nodes
                                                                    .iter()
                                                                    .find(|n| n.uid == uid)
                                                                    .and_then(|n| {
                                                                        n.dialer.as_deref()
                                                                    });
                                                                let mut entries = vec![
                                                                    ComposerMenuEntry::item(tr(
                                                                        lang,
                                                                        "profiles.composer.nodes.dialer_none",
                                                                    ))
                                                                    .active(
                                                                        dialer_current.is_none(),
                                                                    )
                                                                    .on_click({
                                                                        let st =
                                                                            dialer_state.clone();
                                                                        move |_, cx| {
                                                                            st.update(
                                                                                cx,
                                                                                |s, cx| {
                                                                                    s.set_node_dialer(
                                                                                        uid, None,
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            );
                                                                        }
                                                                    }),
                                                                ];
                                                                let mut seen = HashSet::new();
                                                                for other in &state.nodes {
                                                                    if other.uid == uid {
                                                                        continue;
                                                                    }
                                                                    let raw = other
                                                                        .alias_input
                                                                        .read(cx)
                                                                        .value();
                                                                    let alias = raw.trim();
                                                                    if alias.is_empty()
                                                                        || is_reserved_proxy_name(
                                                                            alias,
                                                                        )
                                                                    {
                                                                        continue;
                                                                    }
                                                                    let val = alias.to_owned();
                                                                    if !seen.insert(val.clone()) {
                                                                        continue;
                                                                    }
                                                                    let checked = dialer_current
                                                                        == Some(val.as_str());
                                                                    let st = dialer_state.clone();
                                                                    entries.push(
                                                                        ComposerMenuEntry::item(
                                                                            val.clone(),
                                                                        )
                                                                        .icon(CellIcon::Network)
                                                                        .active(checked)
                                                                        .on_click(move |_, cx| {
                                                                            st.update(
                                                                                cx,
                                                                                |s, cx| {
                                                                                    s.set_node_dialer(
                                                                                        uid,
                                                                                        Some(
                                                                                            val.clone(),
                                                                                        ),
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            );
                                                                        }),
                                                                    );
                                                                }
                                                                entries
                                                            },
                                                        )
                                                        .debug_id(SharedString::from(dialer_dbg))
                                                        .tooltip(dialer_label)
                                                        .active(dialer_active)
                                                        .max_w(px(136.))
                                                        .menu_width(210.),
                                                    ),
                                            ),
                                    )
                                    .when_some(alias_error, |row, message| {
                                        row.child(
                                            div()
                                                .debug_selector(move || alias_err_dbg)
                                                .text_size(px(11.))
                                                .text_color(cx.theme().danger)
                                                .child(message),
                                        )
                                    })
                            },
                        ))
                        .into_any_element()
                }),
        );

    h_flex()
        .w_full()
        .h(body_height)
        .gap_3()
        .child(left_pane)
        .child(right_pane)
        .into_any_element()
}

fn render_step_groups(
    state_entity: &Entity<ComposerState>,
    body_height: Pixels,
    lang: Lang,
    cx: &App,
) -> AnyElement {
    let border = cx.theme().border;
    let well_bg = appearance::well_background(cx);
    let mono = cx.theme().mono_font_family.clone();

    let state = state_entity.read(cx);
    let group_name_vals: Vec<SharedString> = state
        .groups
        .iter()
        .map(|g| g.name_input.read(cx).value())
        .collect();
    let node_alias_vals: Vec<SharedString> = state
        .nodes
        .iter()
        .map(|n| n.alias_input.read(cx).value())
        .collect();

    let active_idx = state
        .selected_group_uid
        .and_then(|uid| state.groups.iter().position(|g| g.uid == uid))
        .or_else(|| (!state.groups.is_empty()).then_some(0));
    let selected_uid = active_idx.map(|i| state.groups[i].uid);
    let total_groups = state.groups.len();
    let list_header = i18n::fmt(
        lang,
        "profiles.composer.groups.list_title",
        &[("count", &total_groups.to_string())],
    );
    let add_group_state = state_entity.clone();

    let left_pane = v_flex()
        .w(px(232.))
        .flex_shrink_0()
        .h_full()
        .min_h_0()
        .rounded(px(8.))
        .bg(well_bg)
        .border_1()
        .border_color(border)
        .overflow_hidden()
        .child(
            h_flex()
                .w_full()
                .flex_shrink_0()
                .px_2p5()
                .py_2()
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(border)
                .child(
                    div()
                        .text_xs()
                        .font_medium()
                        .font_features(appearance::tabular_nums())
                        .text_color(cx.theme().foreground)
                        .child(list_header),
                )
                .child(
                    div()
                        .flex_none()
                        .debug_selector(|| "composer-group-add".into())
                        .child(
                            CellButton::new("composer-group-add")
                                .variant(CellButtonVariant::Secondary)
                                .leading(CellIcon::Plus)
                                .label(tr(lang, "profiles.composer.groups.add"))
                                .on_click(move |_, window, cx| {
                                    add_group_state.update(cx, |s, cx| s.add_group(window, cx));
                                }),
                        ),
                ),
        )
        .child(
            div()
                .id("composer-groups-list")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .child(if state.groups.is_empty() {
                    div()
                        .p_3()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(lang, "profiles.composer.groups.empty"))
                        .into_any_element()
                } else {
                    v_flex()
                        .w_full()
                        .children(state.groups.iter().zip(&group_name_vals).enumerate().map(
                            |(idx, (g, raw_name))| {
                                let g_uid = g.uid;
                                let g_name = {
                                    let trimmed = raw_name.trim();
                                    if trimmed.is_empty() {
                                        g.last_name.as_str()
                                    } else {
                                        trimmed
                                    }
                                };
                                let is_selected = selected_uid == Some(g_uid);
                                let select_state = state_entity.clone();
                                let up_state = state_entity.clone();
                                let down_state = state_entity.clone();
                                let del_state = state_entity.clone();
                                let row_id = format!("composer-group-row-{idx}");
                                let row_dbg = row_id.clone();
                                let del_id = format!("composer-group-delete-{idx}");
                                let del_dbg = del_id.clone();

                                h_flex()
                                    .id(SharedString::from(row_id))
                                    .debug_selector(move || row_dbg)
                                    .relative()
                                    .w_full()
                                    .px_2p5()
                                    .py_2()
                                    .gap_1p5()
                                    .items_center()
                                    .justify_between()
                                    .border_b_1()
                                    .border_color(border.opacity(0.6))
                                    .cursor_pointer()
                                    .when(is_selected, |el| el.bg(cx.theme().accent.opacity(0.5)))
                                    .when(!is_selected, |el| {
                                        el.hover(|s| s.bg(cx.theme().background.opacity(0.55)))
                                    })
                                    .on_click(move |_, _, cx| {
                                        select_state.update(cx, |s, cx| {
                                            if s.selected_group_uid != Some(g_uid) {
                                                s.selected_group_uid = Some(g_uid);
                                                cx.notify();
                                            }
                                        });
                                    })
                                    .when(is_selected, |el| {
                                        el.child(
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
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_xs()
                                                    .font_medium()
                                                    .text_color(cx.theme().foreground)
                                                    .child(if g_name.is_empty() {
                                                        "—".to_owned()
                                                    } else {
                                                        g_name.to_owned()
                                                    }),
                                            )
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .font_family(mono.clone())
                                                            .text_size(px(10.5))
                                                            .text_color(cx.theme().muted_foreground)
                                                            .child(g.group_type.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(10.5))
                                                            .font_features(
                                                                appearance::tabular_nums(),
                                                            )
                                                            .text_color(cx.theme().muted_foreground)
                                                            .child(format!(
                                                                "· {}",
                                                                g.proxies.len()
                                                            )),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .id(SharedString::from(format!(
                                                "composer-group-actions-{idx}"
                                            )))
                                            .flex_shrink_0()
                                            .items_center()
                                            .gap(px(2.))
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation()
                                            })
                                            .on_click(|_, _, cx| cx.stop_propagation())
                                            .child(
                                                CellButton::new(SharedString::from(format!(
                                                    "composer-group-up-{idx}"
                                                )))
                                                .variant(CellButtonVariant::Icon)
                                                .icon(CellIcon::ChevronUp)
                                                .icon_size(I::SM)
                                                .disabled(idx == 0)
                                                .on_click(move |_, _, cx| {
                                                    up_state.update(cx, |s, cx| {
                                                        s.move_group(g_uid, -1, cx);
                                                    });
                                                }),
                                            )
                                            .child(
                                                CellButton::new(SharedString::from(format!(
                                                    "composer-group-down-{idx}"
                                                )))
                                                .variant(CellButtonVariant::Icon)
                                                .icon(CellIcon::ChevronDown)
                                                .icon_size(I::SM)
                                                .disabled(idx + 1 >= total_groups)
                                                .on_click(move |_, _, cx| {
                                                    down_state.update(cx, |s, cx| {
                                                        s.move_group(g_uid, 1, cx);
                                                    });
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "{del_id}-wrap"
                                                    )))
                                                    .flex_none()
                                                    .debug_selector(move || del_dbg)
                                                    .tooltip(move |window, cx| {
                                                        Tooltip::new(tr(lang, "common.delete"))
                                                            .build(window, cx)
                                                    })
                                                    .child(
                                                        CellButton::new(SharedString::from(del_id))
                                                            .variant(CellButtonVariant::Icon)
                                                            .icon_slot(CellIcon::Trash.el(
                                                                I::SM,
                                                                ink(c::DESTRUCTIVE, cx),
                                                            ))
                                                            .on_click(move |_, _, cx| {
                                                                del_state.update(cx, |s, cx| {
                                                                    s.remove_group(g_uid, cx);
                                                                });
                                                            }),
                                                    ),
                                            ),
                                    )
                            },
                        ))
                        .into_any_element()
                }),
        );

    let node_set: HashSet<&str> = node_alias_vals
        .iter()
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
        .collect();
    let group_set: HashSet<&str> = group_name_vals
        .iter()
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
        .collect();

    let right_pane = v_flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .min_h_0()
        .rounded(px(8.))
        .bg(well_bg)
        .border_1()
        .border_color(border)
        .overflow_hidden()
        .child(match active_idx {
            None => div()
                .p_3()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(tr(lang, "profiles.composer.groups.empty"))
                .into_any_element(),
            Some(active_idx) => {
                let group = &state.groups[active_idx];
                let uid = group.uid;
                let needs_hc = group_needs_health_check(&group.group_type);
                let active_group_name = group_name_vals[active_idx].trim();
                let existing_members: HashSet<&str> =
                    group.proxies.iter().map(String::as_str).collect();
                let has_addable_nodes = node_set.iter().any(|alias| {
                    *alias != active_group_name
                        && !is_reserved_proxy_name(alias)
                        && !existing_members.contains(*alias)
                });

                let members_header = i18n::fmt(
                    lang,
                    "profiles.composer.groups.members_label",
                    &[("count", &group.proxies.len().to_string())],
                );
                let add_member_state = state_entity.clone();
                let add_all_state = state_entity.clone();
                let member_total = group.proxies.len();

                div()
                    .id("composer-group-editor-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .child(
                        v_flex()
                            .w_full()
                            .p_3()
                            .gap_3()
                            .child(
                                v_flex()
                                    .w_full()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_medium()
                                            .text_color(cx.theme().foreground)
                                            .child(tr(lang, "profiles.composer.groups.name_label")),
                                    )
                                    .child(
                                        div()
                                            .debug_selector(|| "composer-group-name".into())
                                            .w_full()
                                            .child(CellInput::new(&group.name_input)),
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
                                            .child(tr(lang, "profiles.composer.groups.type_label")),
                                    )
                                    .child(h_flex().w_full().gap_1p5().flex_wrap().children(
                                        GROUP_TYPES.map(|gt| {
                                            let selected = group.group_type == gt;
                                            let type_state = state_entity.clone();
                                            let id = format!("composer-group-type-{gt}");
                                            let dbg = id.clone();
                                            Button::new(SharedString::from(id))
                                                .debug_selector(move || dbg)
                                                .xsmall()
                                                .h(px(metrics::COMPACT_CONTROL))
                                                .px(px(9.))
                                                .outline()
                                                .cursor_pointer()
                                                .label(gt)
                                                .when(selected, |b| {
                                                    b.bg(cx.theme().accent)
                                                        .border_color(cx.theme().list_active_border)
                                                        .text_color(cx.theme().accent_foreground)
                                                        .font_medium()
                                                })
                                                .on_click(move |_, window, cx| {
                                                    type_state.update(cx, |s, cx| {
                                                        s.set_group_type(uid, gt, window, cx);
                                                    });
                                                })
                                        }),
                                    )),
                            )
                            .when(needs_hc, |form| {
                                form.child(
                                    h_flex()
                                        .w_full()
                                        .gap_2()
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
                                                        .child(tr(
                                                            lang,
                                                            "profiles.composer.groups.url_label",
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .debug_selector(|| {
                                                            "composer-group-url".into()
                                                        })
                                                        .w_full()
                                                        .child(CellInput::new(&group.url_input)),
                                                ),
                                        )
                                        .child(
                                            v_flex()
                                                .w(px(110.))
                                                .flex_shrink_0()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_medium()
                                                        .text_color(cx.theme().foreground)
                                                        .child(tr(
                                                            lang,
                                                            "profiles.composer.groups.interval_label",
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .debug_selector(|| {
                                                            "composer-group-interval".into()
                                                        })
                                                        .w_full()
                                                        .child(CellInput::new(
                                                            &group.interval_input,
                                                        )),
                                                ),
                                        ),
                                )
                            })
                            .child(
                                v_flex()
                                    .w_full()
                                    .gap_1p5()
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_medium()
                                                    .font_features(appearance::tabular_nums())
                                                    .text_color(cx.theme().foreground)
                                                    .child(members_header),
                                            )
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .child(
                                                        Button::new("composer-member-add-all-nodes")
                                                            .debug_selector(|| {
                                                                "composer-member-add-all-nodes"
                                                                    .into()
                                                            })
                                                            .xsmall()
                                                            .h(px(24.))
                                                            .px(px(7.))
                                                            .ghost()
                                                            .disabled(!has_addable_nodes)
                                                            .when(has_addable_nodes, |b| {
                                                                b.cursor_pointer()
                                                            })
                                                            .label(tr(
                                                                lang,
                                                                "profiles.composer.groups.add_all_nodes",
                                                            ))
                                                            .on_click(move |_, _, cx| {
                                                                add_all_state.update(cx, |s, cx| {
                                                                    s.add_all_nodes_to_group(
                                                                        uid, cx,
                                                                    );
                                                                });
                                                            }),
                                                    )
                                                    .child(
                                                        ComposerDropdown::new(
                                                            "composer-member-add",
                                                            tr(
                                                                lang,
                                                                "profiles.composer.groups.add_member",
                                                            ),
                                                            move |cx| {
                                                                let state =
                                                                    add_member_state.read(cx);
                                                                let Some(group) = state
                                                                    .groups
                                                                    .iter()
                                                                    .find(|g| g.uid == uid)
                                                                else {
                                                                    return Vec::new();
                                                                };
                                                                let current_name = group
                                                                    .name_input
                                                                    .read(cx)
                                                                    .value();
                                                                let current_name =
                                                                    current_name.trim();
                                                                let existing: HashSet<&str> = group
                                                                    .proxies
                                                                    .iter()
                                                                    .map(String::as_str)
                                                                    .collect();
                                                                let candidate_groups: Vec<String> =
                                                                    state
                                                                        .dropdown_group_names(cx)
                                                                        .into_iter()
                                                                        .filter(|name| {
                                                                            name != current_name
                                                                                && !existing
                                                                                    .contains(
                                                                                        name.as_str(
                                                                                        ),
                                                                                    )
                                                                        })
                                                                        .collect();
                                                                let candidate_nodes: Vec<String> =
                                                                    state
                                                                        .dropdown_node_aliases(cx)
                                                                        .into_iter()
                                                                        .filter(|alias| {
                                                                            alias != current_name
                                                                                && !existing
                                                                                    .contains(
                                                                                        alias.as_str(),
                                                                                    )
                                                                        })
                                                                        .collect();
                                                                let candidate_builtins: Vec<
                                                                    &'static str,
                                                                > = BUILTIN_GROUP_MEMBERS
                                                                    .iter()
                                                                    .copied()
                                                                    .filter(|b| {
                                                                        !existing.contains(*b)
                                                                    })
                                                                    .collect();

                                                                let mut entries = Vec::new();
                                                                if !candidate_groups.is_empty() {
                                                                    entries.push(
                                                                        ComposerMenuEntry::section(
                                                                            tr(
                                                                                lang,
                                                                                "profiles.composer.groups.section_groups",
                                                                            ),
                                                                        ),
                                                                    );
                                                                    for gname in candidate_groups {
                                                                        let st =
                                                                            add_member_state.clone();
                                                                        entries.push(
                                                                            ComposerMenuEntry::item(
                                                                                gname.clone(),
                                                                            )
                                                                            .icon(CellIcon::Layers)
                                                                            .on_click(
                                                                                move |_, cx| {
                                                                                    st.update(
                                                                                        cx,
                                                                                        |s, cx| {
                                                                                            s.add_group_member(
                                                                                                uid,
                                                                                                gname.clone(),
                                                                                                cx,
                                                                                            );
                                                                                        },
                                                                                    );
                                                                                },
                                                                            ),
                                                                        );
                                                                    }
                                                                }
                                                                if !candidate_nodes.is_empty() {
                                                                    entries.push(
                                                                        ComposerMenuEntry::section(
                                                                            tr(
                                                                                lang,
                                                                                "profiles.composer.groups.section_nodes",
                                                                            ),
                                                                        ),
                                                                    );
                                                                    for alias in candidate_nodes {
                                                                        let st =
                                                                            add_member_state.clone();
                                                                        entries.push(
                                                                            ComposerMenuEntry::item(
                                                                                alias.clone(),
                                                                            )
                                                                            .icon(CellIcon::Network)
                                                                            .on_click(
                                                                                move |_, cx| {
                                                                                    st.update(
                                                                                        cx,
                                                                                        |s, cx| {
                                                                                            s.add_group_member(
                                                                                                uid,
                                                                                                alias.clone(),
                                                                                                cx,
                                                                                            );
                                                                                        },
                                                                                    );
                                                                                },
                                                                            ),
                                                                        );
                                                                    }
                                                                }
                                                                if !candidate_builtins.is_empty() {
                                                                    entries.push(
                                                                        ComposerMenuEntry::section(
                                                                            tr(
                                                                                lang,
                                                                                "profiles.composer.groups.section_builtin",
                                                                            ),
                                                                        ),
                                                                    );
                                                                    for builtin in
                                                                        candidate_builtins
                                                                    {
                                                                        let st =
                                                                            add_member_state.clone();
                                                                        entries.push(
                                                                            ComposerMenuEntry::item(
                                                                                builtin,
                                                                            )
                                                                            .icon(CellIcon::Shield)
                                                                            .on_click(
                                                                                move |_, cx| {
                                                                                    st.update(
                                                                                        cx,
                                                                                        |s, cx| {
                                                                                            s.add_group_member(
                                                                                                uid,
                                                                                                builtin.to_owned(),
                                                                                                cx,
                                                                                            );
                                                                                        },
                                                                                    );
                                                                                },
                                                                            ),
                                                                        );
                                                                    }
                                                                }
                                                                if entries.is_empty() {
                                                                    entries.push(
                                                                        ComposerMenuEntry::item(
                                                                            tr(
                                                                                lang,
                                                                                "profiles.composer.groups.no_more_members",
                                                                            ),
                                                                        )
                                                                        .disabled(true),
                                                                    );
                                                                }
                                                                entries
                                                            },
                                                        )
                                                        .leading_icon(CellIcon::Plus)
                                                        .placement(
                                                            CellPlacement::new(
                                                                CellSide::Below,
                                                                CellAlign::End,
                                                            )
                                                            .gap(space::_6),
                                                        )
                                                        .menu_width(220.),
                                                    ),
                                            ),
                                    )
                                    .child(if group.proxies.is_empty() {
                                        div()
                                            .w_full()
                                            .px_2p5()
                                            .py_2()
                                            .rounded(px(6.))
                                            .bg(cx.theme().background)
                                            .border_1()
                                            .border_color(border)
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(tr(
                                                lang,
                                                "profiles.composer.groups.empty_members",
                                            ))
                                            .into_any_element()
                                    } else {
                                        v_flex()
                                            .w_full()
                                            .rounded(px(6.))
                                            .bg(cx.theme().background)
                                            .border_1()
                                            .border_color(border)
                                            .overflow_hidden()
                                            .children(group.proxies.iter().enumerate().map(
                                                |(i, member)| {
                                                    let (kind_key, kind_variant) =
                                                        if group_set.contains(member.as_str()) {
                                                            (
                                                                "profiles.composer.groups.kind_group",
                                                                CellBadgeVariant::Tinted,
                                                            )
                                                        } else if node_set
                                                            .contains(member.as_str())
                                                        {
                                                            (
                                                                "profiles.composer.groups.kind_node",
                                                                CellBadgeVariant::Secondary,
                                                            )
                                                        } else if is_builtin_target(member) {
                                                            (
                                                                "profiles.composer.groups.kind_builtin",
                                                                CellBadgeVariant::Secondary,
                                                            )
                                                        } else {
                                                            (
                                                                "profiles.composer.groups.kind_missing",
                                                                CellBadgeVariant::Warning,
                                                            )
                                                        };
                                                    let up_st = state_entity.clone();
                                                    let down_st = state_entity.clone();
                                                    let rm_st = state_entity.clone();
                                                    let up_id = format!("composer-member-up-{i}");
                                                    let up_dbg = up_id.clone();
                                                    let dn_id = format!("composer-member-down-{i}");
                                                    let dn_dbg = dn_id.clone();
                                                    let rm_id =
                                                        format!("composer-member-remove-{i}");
                                                    let rm_dbg = rm_id.clone();

                                                    h_flex()
                                                        .w_full()
                                                        .px_2p5()
                                                        .py_1p5()
                                                        .gap_2()
                                                        .items_center()
                                                        .justify_between()
                                                        .when(i + 1 < member_total, |row| {
                                                            row.border_b_1()
                                                                .border_color(border.opacity(0.6))
                                                        })
                                                        .child(
                                                            h_flex()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .items_center()
                                                                .gap_1p5()
                                                                .child(
                                                                    div()
                                                                        .flex_shrink_0()
                                                                        .w(px(22.))
                                                                        .font_family(mono.clone())
                                                                        .font_features(
                                                                            appearance::tabular_nums(),
                                                                        )
                                                                        .text_size(px(10.5))
                                                                        .text_color(
                                                                            cx.theme()
                                                                                .muted_foreground,
                                                                        )
                                                                        .child(format!(
                                                                            "#{}",
                                                                            i + 1
                                                                        )),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .min_w_0()
                                                                        .truncate()
                                                                        .text_xs()
                                                                        .text_color(
                                                                            cx.theme().foreground,
                                                                        )
                                                                        .child(member.clone()),
                                                                )
                                                                .child(
                                                                    CellBadge::new(tr(
                                                                        lang, kind_key,
                                                                    ))
                                                                    .variant(kind_variant),
                                                                ),
                                                        )
                                                        .child(
                                                            h_flex()
                                                                .flex_shrink_0()
                                                                .items_center()
                                                                .gap(px(2.))
                                                                .child(
                                                                    div()
                                                                        .flex_none()
                                                                        .debug_selector(move || {
                                                                            up_dbg
                                                                        })
                                                                        .child(
                                                                            CellButton::new(
                                                                                SharedString::from(
                                                                                    up_id,
                                                                                ),
                                                                            )
                                                                            .variant(
                                                                                CellButtonVariant::Icon,
                                                                            )
                                                                            .icon(
                                                                                CellIcon::ChevronUp,
                                                                            )
                                                                            .icon_size(I::SM)
                                                                            .disabled(i == 0)
                                                                            .on_click(
                                                                                move |_, _, cx| {
                                                                                    up_st.update(
                                                                                        cx,
                                                                                        |s, cx| {
                                                                                            s.move_group_member(
                                                                                                uid, i, -1, cx,
                                                                                            );
                                                                                        },
                                                                                    );
                                                                                },
                                                                            ),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_none()
                                                                        .debug_selector(move || {
                                                                            dn_dbg
                                                                        })
                                                                        .child(
                                                                            CellButton::new(
                                                                                SharedString::from(
                                                                                    dn_id,
                                                                                ),
                                                                            )
                                                                            .variant(
                                                                                CellButtonVariant::Icon,
                                                                            )
                                                                            .icon(
                                                                                CellIcon::ChevronDown,
                                                                            )
                                                                            .icon_size(I::SM)
                                                                            .disabled(
                                                                                i + 1
                                                                                    >= member_total,
                                                                            )
                                                                            .on_click(
                                                                                move |_, _, cx| {
                                                                                    down_st.update(
                                                                                        cx,
                                                                                        |s, cx| {
                                                                                            s.move_group_member(
                                                                                                uid, i, 1, cx,
                                                                                            );
                                                                                        },
                                                                                    );
                                                                                },
                                                                            ),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_none()
                                                                        .debug_selector(move || {
                                                                            rm_dbg
                                                                        })
                                                                        .child(
                                                                            CellButton::new(
                                                                                SharedString::from(
                                                                                    rm_id,
                                                                                ),
                                                                            )
                                                                            .variant(
                                                                                CellButtonVariant::Icon,
                                                                            )
                                                                            .icon(CellIcon::Close)
                                                                            .icon_size(I::SM)
                                                                            .on_click(
                                                                                move |_, _, cx| {
                                                                                    rm_st.update(
                                                                                        cx,
                                                                                        |s, cx| {
                                                                                            s.remove_group_member(
                                                                                                uid, i, cx,
                                                                                            );
                                                                                        },
                                                                                    );
                                                                                },
                                                                            ),
                                                                        ),
                                                                ),
                                                        )
                                                },
                                            ))
                                            .into_any_element()
                                    }),
                            ),
                    )
                    .into_any_element()
            }
        });

    h_flex()
        .w_full()
        .h(body_height)
        .gap_3()
        .child(left_pane)
        .child(right_pane)
        .into_any_element()
}

type ChoiceCallback<T> = Rc<dyn Fn(T, &mut App)>;
type ComposerMenuClick = Rc<dyn Fn(&mut Window, &mut App)>;

enum ComposerMenuEntry {
    Section(SharedString),
    Item {
        label: SharedString,
        icon: Option<CellIcon>,
        active: bool,
        disabled: bool,
        on_click: Option<ComposerMenuClick>,
    },
}

impl ComposerMenuEntry {
    fn section(label: impl Into<SharedString>) -> Self {
        Self::Section(label.into())
    }

    fn item(label: impl Into<SharedString>) -> Self {
        Self::Item {
            label: label.into(),
            icon: None,
            active: false,
            disabled: false,
            on_click: None,
        }
    }

    fn icon(mut self, ic: CellIcon) -> Self {
        if let Self::Item { icon, .. } = &mut self {
            *icon = Some(ic);
        }
        self
    }

    fn active(mut self, on: bool) -> Self {
        if let Self::Item { active, .. } = &mut self {
            *active = on;
        }
        self
    }

    fn disabled(mut self, on: bool) -> Self {
        if let Self::Item { disabled, .. } = &mut self {
            *disabled = on;
        }
        self
    }

    fn on_click(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        if let Self::Item { on_click, .. } = &mut self {
            *on_click = Some(Rc::new(f));
        }
        self
    }
}

#[derive(IntoElement)]
struct ComposerDropdown {
    id: SharedString,
    debug_id: SharedString,
    label: SharedString,
    tooltip: Option<SharedString>,
    leading_icon: Option<CellIcon>,
    active: bool,
    disabled: bool,
    max_w: Option<Pixels>,
    menu_width: f32,
    placement: CellPlacement,
    collect_entries: Box<dyn FnOnce(&App) -> Vec<ComposerMenuEntry>>,
}

impl ComposerDropdown {
    fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        collect_entries: impl FnOnce(&App) -> Vec<ComposerMenuEntry> + 'static,
    ) -> Self {
        let id = id.into();
        let debug_id = id.clone();
        Self {
            id,
            debug_id,
            label: label.into(),
            tooltip: None,
            leading_icon: None,
            active: false,
            disabled: false,
            max_w: None,
            menu_width: 220.,
            placement: CellPlacement::new(CellSide::Below, CellAlign::Start).gap(space::_6),
            collect_entries: Box::new(collect_entries),
        }
    }

    fn debug_id(mut self, id: impl Into<SharedString>) -> Self {
        self.debug_id = id.into();
        self
    }

    fn tooltip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tip.into());
        self
    }

    fn leading_icon(mut self, icon: CellIcon) -> Self {
        self.leading_icon = Some(icon);
        self
    }

    fn active(mut self, on: bool) -> Self {
        self.active = on;
        self
    }

    fn disabled(mut self, on: bool) -> Self {
        self.disabled = on;
        self
    }

    fn max_w(mut self, w: Pixels) -> Self {
        self.max_w = Some(w);
        self
    }

    fn menu_width(mut self, w: f32) -> Self {
        self.menu_width = w;
        self
    }

    fn placement(mut self, placement: CellPlacement) -> Self {
        self.placement = placement;
        self
    }
}

impl RenderOnce for ComposerDropdown {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let debug_id = self.debug_id;
        if self.disabled {
            let mut btn = CellButton::new(self.id)
                .variant(CellButtonVariant::Secondary)
                .label(self.label)
                .disabled(true);
            if let Some(icon) = self.leading_icon {
                btn = btn.leading(icon);
            }
            let wrap_id = SharedString::from(format!("{debug_id}-disabled-wrap"));
            return div()
                .id(wrap_id)
                .flex_none()
                .debug_selector(move || debug_id.to_string())
                .when_some(self.tooltip, |d, tip| {
                    d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                })
                .child(btn)
                .into_any_element();
        }

        let entries = (self.collect_entries)(cx);
        let dd_id = SharedString::from(format!("{}-dd", self.id));
        let wrap_id = SharedString::from(format!("{}-wrap", self.id));
        let trigger_id = self.id.clone();
        let menu_id = SharedString::from(format!("{}-menu", self.id));
        let label = self.label;
        let tooltip = self.tooltip;
        let leading_icon = self.leading_icon;
        let active = self.active;
        let max_w = self.max_w;
        let menu_width = self.menu_width;

        crate::cell_bridge::cell_dropdown(
            dd_id,
            self.placement,
            window,
            cx,
            move |is_open, toggle| {
                let mut trigger =
                    super::CellPillTrigger::new(trigger_id, label, active, is_open, toggle);
                if let Some(icon) = leading_icon {
                    trigger = trigger.icon(icon);
                }
                if let Some(w) = max_w {
                    trigger = trigger.max_w(w);
                }
                div()
                    .id(wrap_id)
                    .flex_none()
                    .debug_selector(move || debug_id.to_string())
                    .when_some(tooltip, |d, tip| {
                        d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    })
                    .child(trigger)
                    .into_any_element()
            },
            move |dismiss| {
                let mut menu = CellMenu::new(menu_id.clone()).width(menu_width);
                for (ix, entry) in entries.into_iter().enumerate() {
                    match entry {
                        ComposerMenuEntry::Section(title) => {
                            menu = menu.label(title);
                        }
                        ComposerMenuEntry::Item {
                            label,
                            icon,
                            active,
                            disabled,
                            on_click,
                        } => {
                            let item_id = SharedString::from(format!("{menu_id}-item-{ix}"));
                            let mut item = CellMenuItem::new(item_id, label)
                                .active(active)
                                .disabled(disabled)
                                .trailing(active.then_some(CellIcon::Check));
                            if let Some(ic) = icon {
                                item = item.icon(ic);
                            }
                            if let Some(cb) = on_click {
                                let d = dismiss.clone();
                                item = item.on_click(move |_, window, cx| {
                                    d(window, cx);
                                    cb(window, cx);
                                });
                            }
                            menu = menu.item(item);
                        }
                    }
                }
                menu
            },
        )
    }
}

fn render_target_dropdown(
    id: String,
    current: String,
    state_entity: Entity<ComposerState>,
    lang: Lang,
    on_select: ChoiceCallback<String>,
) -> impl IntoElement {
    let label: SharedString = if current.is_empty() {
        SharedString::from("—")
    } else {
        SharedString::from(current.clone())
    };
    let active = !current.is_empty();
    ComposerDropdown::new(SharedString::from(id), label.clone(), move |cx| {
        let (groups, nodes) = {
            let state = state_entity.read(cx);
            (
                state.dropdown_group_names(cx),
                state.dropdown_node_aliases(cx),
            )
        };
        let mut entries = Vec::new();
        if !groups.is_empty() {
            entries.push(ComposerMenuEntry::section(tr(
                lang,
                "profiles.composer.groups.section_groups",
            )));
            for g in groups {
                let checked = current == g;
                let cb = on_select.clone();
                entries.push(
                    ComposerMenuEntry::item(g.clone())
                        .icon(CellIcon::Layers)
                        .active(checked)
                        .on_click(move |_, cx| cb(g.clone(), cx)),
                );
            }
        }
        if !nodes.is_empty() {
            entries.push(ComposerMenuEntry::section(tr(
                lang,
                "profiles.composer.groups.section_nodes",
            )));
            for n in nodes {
                let checked = current == n;
                let cb = on_select.clone();
                entries.push(
                    ComposerMenuEntry::item(n.clone())
                        .icon(CellIcon::Network)
                        .active(checked)
                        .on_click(move |_, cx| cb(n.clone(), cx)),
                );
            }
        }
        entries.push(ComposerMenuEntry::section(tr(
            lang,
            "profiles.composer.groups.section_builtin",
        )));
        for builtin in BUILTIN_TARGETS {
            let cb = on_select.clone();
            entries.push(
                ComposerMenuEntry::item(builtin)
                    .icon(CellIcon::Shield)
                    .active(current == builtin)
                    .on_click(move |_, cx| cb(builtin.to_owned(), cx)),
            );
        }
        entries
    })
    .tooltip(label)
    .active(active)
    .max_w(px(136.))
    .menu_width(216.)
}

fn render_optional_proxy_dropdown(
    id: String,
    current: Option<String>,
    none_label: &'static str,
    width: f32,
    state_entity: Entity<ComposerState>,
    lang: Lang,
    on_select: ChoiceCallback<Option<String>>,
) -> impl IntoElement {
    let label: SharedString = match current.as_deref() {
        Some(v) => SharedString::from(v.to_owned()),
        None => SharedString::from(none_label),
    };
    let active = current.is_some();
    ComposerDropdown::new(SharedString::from(id), label.clone(), move |cx| {
        let (groups, nodes) = {
            let state = state_entity.read(cx);
            (
                state.dropdown_group_names(cx),
                state.dropdown_node_aliases(cx),
            )
        };
        let cb_none = on_select.clone();
        let mut entries = vec![
            ComposerMenuEntry::item(none_label)
                .active(current.is_none())
                .on_click(move |_, cx| cb_none(None, cx)),
        ];
        if !groups.is_empty() {
            entries.push(ComposerMenuEntry::section(tr(
                lang,
                "profiles.composer.groups.section_groups",
            )));
            for g in groups {
                let checked = current.as_deref() == Some(g.as_str());
                let cb = on_select.clone();
                entries.push(
                    ComposerMenuEntry::item(g.clone())
                        .icon(CellIcon::Layers)
                        .active(checked)
                        .on_click(move |_, cx| cb(Some(g.clone()), cx)),
                );
            }
        }
        if !nodes.is_empty() {
            entries.push(ComposerMenuEntry::section(tr(
                lang,
                "profiles.composer.groups.section_nodes",
            )));
            for n in nodes {
                let checked = current.as_deref() == Some(n.as_str());
                let cb = on_select.clone();
                entries.push(
                    ComposerMenuEntry::item(n.clone())
                        .icon(CellIcon::Network)
                        .active(checked)
                        .on_click(move |_, cx| cb(Some(n.clone()), cx)),
                );
            }
        }
        entries.push(ComposerMenuEntry::section(tr(
            lang,
            "profiles.composer.groups.section_builtin",
        )));
        entries.push(
            ComposerMenuEntry::item("DIRECT")
                .icon(CellIcon::Shield)
                .active(current.as_deref() == Some("DIRECT"))
                .on_click({
                    let cb = on_select.clone();
                    move |_, cx| cb(Some("DIRECT".to_owned()), cx)
                }),
        );
        entries
    })
    .tooltip(label)
    .active(active)
    .max_w(px(width))
    .menu_width(216.)
}

fn render_step_routing(
    state_entity: &Entity<ComposerState>,
    body_height: Pixels,
    lang: Lang,
    cx: &App,
) -> AnyElement {
    let border = cx.theme().border;
    let well_bg = appearance::well_background(cx);
    let mono = cx.theme().mono_font_family.clone();

    let state = state_entity.read(cx);

    let global_dp_state = state_entity.clone();
    let global_dp_btn = render_optional_proxy_dropdown(
        "composer-routing-download-proxy".to_owned(),
        state.routing_download_proxy.clone(),
        tr(lang, "profiles.composer.routing.download_default"),
        156.,
        state_entity.clone(),
        lang,
        Rc::new(move |val, cx| {
            global_dp_state.update(cx, |s, cx| {
                if s.routing_download_proxy != val {
                    s.routing_download_proxy = val;
                    s.clear_error(cx);
                    cx.notify();
                }
            });
        }),
    );

    let fallback_state = state_entity.clone();
    let fallback_btn = render_target_dropdown(
        "composer-routing-fallback".to_owned(),
        state.routing_fallback.clone(),
        state_entity.clone(),
        lang,
        Rc::new(move |val, cx| {
            fallback_state.update(cx, |s, cx| {
                if s.routing_fallback != val {
                    s.routing_fallback = val;
                    s.clear_error(cx);
                    cx.notify();
                }
            });
        }),
    );

    let route_total = state.routes.len();
    let rules_title = i18n::fmt(
        lang,
        "profiles.composer.routing.rules_title",
        &[("count", &route_total.to_string())],
    );
    let add_rs_state = state_entity.clone();
    let add_custom_state = state_entity.clone();
    let pending = state.submission.read(cx).pending;
    let merge_editor = state.merge_editor.clone();
    let merge_expanded = state.merge_expanded;
    let merge_error = state.merge_error.clone();
    let merge_key_count = state.merge_key_count;
    let toggle_merge_state = state_entity.clone();

    v_flex()
        .w_full()
        .h(body_height)
        .min_h_0()
        .gap_2p5()
        .child(
            h_flex()
                .w_full()
                .flex_shrink_0()
                .items_center()
                .justify_between()
                .gap_2()
                .flex_wrap()
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .flex_wrap()
                        .child(
                            div()
                                .text_xs()
                                .font_medium()
                                .text_color(cx.theme().foreground)
                                .child(tr(lang, "profiles.composer.routing.templates")),
                        )
                        .children(state.templates.iter().map(|(key, _)| {
                            let selected =
                                state.active_template.as_deref() == Some(key.as_str());
                            let apply_state = state_entity.clone();
                            let apply_key = key.clone();
                            let id = format!("composer-template-{key}");
                            let dbg = id.clone();
                            Button::new(SharedString::from(id))
                                .debug_selector(move || dbg)
                                .xsmall()
                                .h(px(metrics::COMPACT_CONTROL))
                                .px(px(9.))
                                .outline()
                                .cursor_pointer()
                                .label(template_label(lang, key))
                                .when(selected, |b| {
                                    b.bg(cx.theme().accent)
                                        .border_color(cx.theme().list_active_border)
                                        .text_color(cx.theme().accent_foreground)
                                        .font_medium()
                                })
                                .on_click(move |_, window, cx| {
                                    apply_state.update(cx, |s, cx| {
                                        s.apply_template(&apply_key, window, cx);
                                    });
                                })
                        })),
                ),
        )
        .child(
            h_flex()
                .w_full()
                .flex_shrink_0()
                .px_3()
                .py_2()
                .rounded(px(8.))
                .bg(well_bg)
                .border_1()
                .border_color(border)
                .items_center()
                .justify_between()
                .gap_3()
                .flex_wrap()
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_medium()
                                .text_color(cx.theme().foreground)
                                .child(tr(lang, "profiles.composer.routing.download_proxy")),
                        )
                        .child(global_dp_btn),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_medium()
                                .text_color(cx.theme().foreground)
                                .child(tr(lang, "profiles.composer.routing.fallback")),
                        )
                        .child(fallback_btn),
                ),
        )
        .child(
            v_flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .rounded(px(8.))
                .bg(well_bg)
                .border_1()
                .border_color(border)
                .overflow_hidden()
                .child(
                    h_flex()
                        .w_full()
                        .flex_shrink_0()
                        .px_3()
                        .py_2()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .border_b_1()
                        .border_color(border)
                        .child(
                            div()
                                .text_xs()
                                .font_medium()
                                .font_features(appearance::tabular_nums())
                                .text_color(cx.theme().foreground)
                                .child(rules_title),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    ComposerDropdown::new(
                                        "composer-route-add-ruleset",
                                        tr(lang, "profiles.composer.routing.add_ruleset"),
                                        move |cx| {
                                            let state = add_rs_state.read(cx);
                                            if state.rule_sets.is_empty() {
                                                return vec![
                                                    ComposerMenuEntry::item(tr(
                                                        lang,
                                                        "profiles.composer.routing.no_rulesets",
                                                    ))
                                                    .disabled(true),
                                                ];
                                            }
                                            state
                                                .rule_sets
                                                .iter()
                                                .map(|rs| {
                                                    let display = if rs.name.trim().is_empty() {
                                                        rs.id.clone()
                                                    } else if rs.category.trim().is_empty() {
                                                        rs.name.clone()
                                                    } else {
                                                        format!("{} · {}", rs.name, rs.category)
                                                    };
                                                    let rs_id = rs.id.clone();
                                                    let st = add_rs_state.clone();
                                                    ComposerMenuEntry::item(display)
                                                        .icon(CellIcon::BookOpen)
                                                        .on_click(move |window, cx| {
                                                            st.update(cx, |s, cx| {
                                                                s.add_ruleset_route(
                                                                    rs_id.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            });
                                                        })
                                                })
                                                .collect()
                                        },
                                    )
                                    .leading_icon(CellIcon::Plus)
                                    .placement(
                                        CellPlacement::new(CellSide::Below, CellAlign::End)
                                            .gap(space::_6),
                                    )
                                    .menu_width(240.),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .debug_selector(|| "composer-route-add-custom".into())
                                        .child(
                                            CellButton::new("composer-route-add-custom")
                                                .variant(CellButtonVariant::Secondary)
                                                .leading(CellIcon::Plus)
                                                .label(tr(
                                                    lang,
                                                    "profiles.composer.routing.add_custom",
                                                ))
                                                .on_click(move |_, window, cx| {
                                                    add_custom_state.update(cx, |s, cx| {
                                                        s.add_custom_route(window, cx);
                                                    });
                                                }),
                                        ),
                                ),
                        ),
                )
                .child(
                    div()
                        .id("composer-routes-list")
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_y_scrollbar()
                        .child(if state.routes.is_empty() {
                            div()
                                .p_3()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(lang, "profiles.composer.routing.empty_rules"))
                                .into_any_element()
                        } else {
                            v_flex()
                                .w_full()
                                .children(state.routes.iter().enumerate().map(|(idx, route)| {
                                    let uid = route.uid;
                                    let target_state = state_entity.clone();
                                    let target_btn = render_target_dropdown(
                                        format!("composer-route-target-{idx}"),
                                        route.target.clone(),
                                        state_entity.clone(),
                                        lang,
                                        Rc::new(move |val, cx| {
                                            target_state.update(cx, |s, cx| {
                                                s.set_route_target(uid, val, cx);
                                            });
                                        }),
                                    );
                                    let up_state = state_entity.clone();
                                    let dn_state = state_entity.clone();
                                    let del_state = state_entity.clone();
                                    let up_id = format!("composer-route-up-{idx}");
                                    let up_dbg = up_id.clone();
                                    let dn_id = format!("composer-route-down-{idx}");
                                    let dn_dbg = dn_id.clone();
                                    let del_id = format!("composer-route-delete-{idx}");
                                    let del_dbg = del_id.clone();

                                    let match_control = match &route.kind {
                                        RouteKind::RuleSet(rs_id) => {
                                            let meta = state
                                                .ruleset_index
                                                .get(rs_id.as_str())
                                                .and_then(|&i| state.rule_sets.get(i));
                                            let label = meta
                                                .map(|m| {
                                                    if m.name.trim().is_empty() {
                                                        m.id.clone()
                                                    } else {
                                                        m.name.clone()
                                                    }
                                                })
                                                .unwrap_or_else(|| rs_id.clone());
                                            let tip = meta
                                                .map(|m| {
                                                    format!(
                                                        "{} ({} · {} · {})",
                                                        m.id, m.behavior, m.format, m.source
                                                    )
                                                })
                                                .unwrap_or_else(|| rs_id.clone());
                                            let rs_state = state_entity.clone();
                                            let rs_current = rs_id.clone();
                                            let dp_state = state_entity.clone();
                                            let dp_btn = render_optional_proxy_dropdown(
                                                format!("composer-route-dp-{idx}"),
                                                route.download_proxy.clone(),
                                                tr(
                                                    lang,
                                                    "profiles.composer.routing.route_download_inherit",
                                                ),
                                                104.,
                                                state_entity.clone(),
                                                lang,
                                                Rc::new(move |val, cx| {
                                                    dp_state.update(cx, |s, cx| {
                                                        s.set_route_download_proxy(uid, val, cx);
                                                    });
                                                }),
                                            );
                                            let rs_btn_id = format!("composer-route-ruleset-{idx}");
                                            let rs_btn_dbg = rs_btn_id.clone();

                                            h_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .items_center()
                                                .gap_1p5()
                                                .child(
                                                    div().flex_1().min_w_0().child(
                                                        ComposerDropdown::new(
                                                            SharedString::from(rs_btn_id),
                                                            label,
                                                            move |cx| {
                                                                let state = rs_state.read(cx);
                                                                if state.rule_sets.is_empty() {
                                                                    return vec![
                                                                        ComposerMenuEntry::item(
                                                                            rs_current.clone(),
                                                                        )
                                                                        .active(true)
                                                                        .disabled(true),
                                                                    ];
                                                                }
                                                                state
                                                                    .rule_sets
                                                                    .iter()
                                                                    .map(|opt| {
                                                                        let text = if opt
                                                                            .name
                                                                            .trim()
                                                                            .is_empty()
                                                                        {
                                                                            opt.id.clone()
                                                                        } else if opt
                                                                            .category
                                                                            .trim()
                                                                            .is_empty()
                                                                        {
                                                                            opt.name.clone()
                                                                        } else {
                                                                            format!(
                                                                                "{} · {}",
                                                                                opt.name,
                                                                                opt.category
                                                                            )
                                                                        };
                                                                        let next_id =
                                                                            opt.id.clone();
                                                                        let st = rs_state.clone();
                                                                        ComposerMenuEntry::item(
                                                                            text,
                                                                        )
                                                                        .icon(CellIcon::BookOpen)
                                                                        .active(
                                                                            rs_current == opt.id,
                                                                        )
                                                                        .on_click(move |_, cx| {
                                                                            st.update(
                                                                                cx,
                                                                                |s, cx| {
                                                                                    s.set_route_ruleset(
                                                                                        uid,
                                                                                        next_id.clone(),
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            );
                                                                        })
                                                                    })
                                                                    .collect()
                                                            },
                                                        )
                                                        .debug_id(SharedString::from(rs_btn_dbg))
                                                        .tooltip(tip)
                                                        .active(true)
                                                        .menu_width(248.),
                                                    ),
                                                )
                                                .when(
                                                    meta.is_some_and(|m| m.builtin),
                                                    |row| {
                                                        row.child(
                                                            CellBadge::new(tr(
                                                                lang,
                                                                "profiles.composer.routing.builtin_badge",
                                                            ))
                                                            .variant(CellBadgeVariant::Secondary),
                                                        )
                                                    },
                                                )
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "composer-route-dp-wrap-{idx}"
                                                        )))
                                                        .tooltip({
                                                            let tip = tr(
                                                                lang,
                                                                "profiles.composer.routing.route_download",
                                                            )
                                                            .to_owned();
                                                            move |window, cx| {
                                                                Tooltip::new(tip.clone())
                                                                    .build(window, cx)
                                                            }
                                                        })
                                                        .child(dp_btn),
                                                )
                                                .into_any_element()
                                        }
                                        RouteKind::CustomRule { input, .. } => {
                                            let dbg = format!("composer-route-rule-{idx}");
                                            h_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .items_center()
                                                .gap_1p5()
                                                .child(
                                                    CellBadge::new(tr(
                                                        lang,
                                                        "profiles.composer.routing.custom_badge",
                                                    ))
                                                    .variant(CellBadgeVariant::Secondary),
                                                )
                                                .child(
                                                    div()
                                                        .debug_selector(move || dbg)
                                                        .flex_1()
                                                        .min_w_0()
                                                        .child(CellInput::new(input)),
                                                )
                                                .into_any_element()
                                        }
                                    };

                                    h_flex()
                                        .w_full()
                                        .px_2p5()
                                        .py_1p5()
                                        .gap_2()
                                        .items_center()
                                        .border_b_1()
                                        .border_color(border.opacity(0.6))
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .w(px(26.))
                                                .font_family(mono.clone())
                                                .font_features(appearance::tabular_nums())
                                                .text_size(px(10.5))
                                                .text_color(cx.theme().muted_foreground)
                                                .child(format!("#{:02}", idx + 1)),
                                        )
                                        .child(match_control)
                                        .child(target_btn)
                                        .child(
                                            h_flex()
                                                .flex_shrink_0()
                                                .items_center()
                                                .gap(px(2.))
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .debug_selector(move || up_dbg)
                                                        .child(
                                                            CellButton::new(SharedString::from(
                                                                up_id,
                                                            ))
                                                            .variant(CellButtonVariant::Icon)
                                                            .icon(CellIcon::ChevronUp)
                                                            .icon_size(I::SM)
                                                            .disabled(idx == 0)
                                                            .on_click(move |_, _, cx| {
                                                                up_state.update(cx, |s, cx| {
                                                                    s.move_route(uid, -1, cx);
                                                                });
                                                            }),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .debug_selector(move || dn_dbg)
                                                        .child(
                                                            CellButton::new(SharedString::from(
                                                                dn_id,
                                                            ))
                                                            .variant(CellButtonVariant::Icon)
                                                            .icon(CellIcon::ChevronDown)
                                                            .icon_size(I::SM)
                                                            .disabled(idx + 1 >= route_total)
                                                            .on_click(move |_, _, cx| {
                                                                dn_state.update(cx, |s, cx| {
                                                                    s.move_route(uid, 1, cx);
                                                                });
                                                            }),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "{del_id}-wrap"
                                                        )))
                                                        .flex_none()
                                                        .debug_selector(move || del_dbg)
                                                        .tooltip(move |window, cx| {
                                                            Tooltip::new(tr(lang, "common.delete"))
                                                                .build(window, cx)
                                                        })
                                                        .child(
                                                            CellButton::new(SharedString::from(
                                                                del_id,
                                                            ))
                                                            .variant(CellButtonVariant::Icon)
                                                            .icon_slot(CellIcon::Trash.el(
                                                                I::SM,
                                                                ink(c::DESTRUCTIVE, cx),
                                                            ))
                                                            .on_click(move |_, _, cx| {
                                                                del_state.update(cx, |s, cx| {
                                                                    s.remove_route(uid, cx);
                                                                });
                                                            }),
                                                        ),
                                                ),
                                        )
                                }))
                                .into_any_element()
                        }),
                ),
        )
        .child(
            v_flex()
                .w_full()
                .flex_shrink_0()
                .rounded(px(8.))
                .bg(well_bg)
                .border_1()
                .border_color(if merge_error.is_some() {
                    cx.theme().danger
                } else {
                    border
                })
                .overflow_hidden()
                .child(
                    h_flex()
                        .id("composer-merge-toggle")
                        .debug_selector(|| "composer-merge-toggle".into())
                        .w_full()
                        .px_3()
                        .py_1p5()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .cursor_pointer()
                        .when(merge_expanded, |row| row.border_b_1().border_color(border))
                        .on_click(move |_, _, cx| {
                            toggle_merge_state.update(cx, |s, cx| {
                                s.merge_expanded = !s.merge_expanded;
                                cx.notify();
                            });
                        })
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    if merge_expanded {
                                        CellIcon::ChevronDown
                                    } else {
                                        CellIcon::ChevronRight
                                    }
                                    .el(I::SM, ink(c::GLYPH, cx)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(cx.theme().foreground)
                                        .child(tr(lang, "profiles.composer.merge.title")),
                                ),
                        )
                        .child(if merge_error.is_some() {
                            div()
                                .flex_none()
                                .debug_selector(|| "composer-merge-error-badge".into())
                                .child(
                                    CellBadge::new(tr(
                                        lang,
                                        "profiles.composer.merge.invalid_badge",
                                    ))
                                    .variant(CellBadgeVariant::Danger),
                                )
                                .into_any_element()
                        } else if merge_key_count > 0 {
                            CellBadge::new(i18n::fmt(
                                lang,
                                "profiles.composer.merge.keys_badge",
                                &[("count", &merge_key_count.to_string())],
                            ))
                            .variant(CellBadgeVariant::Secondary)
                            .into_any_element()
                        } else {
                            div()
                                .text_size(px(10.5))
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(lang, "profiles.composer.merge.optional_badge"))
                                .into_any_element()
                        }),
                )
                .when(merge_expanded, |panel| {
                    let status_text = merge_error
                        .clone()
                        .unwrap_or_else(|| tr(lang, "profiles.composer.merge.hint").to_owned());
                    let tooltip_err = merge_error.clone();
                    panel.child(
                        v_flex()
                            .w_full()
                            .px_3()
                            .py_2()
                            .gap_1p5()
                            .child(
                                div()
                                    .debug_selector(|| "composer-merge-editor".into())
                                    .w_full()
                                    .h(px(120.))
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .border_1()
                                    .border_color(if merge_error.is_some() {
                                        cx.theme().danger
                                    } else {
                                        border
                                    })
                                    .rounded(px(6.))
                                    .overflow_hidden()
                                    .child(
                                        Editor::new(&merge_editor)
                                            .bordered(false)
                                            .readonly(pending)
                                            .h_full(),
                                    ),
                            )
                            .child(
                                div()
                                    .id("composer-merge-status")
                                    .debug_selector(|| "composer-merge-status".into())
                                    .w_full()
                                    .h(px(18.))
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.))
                                    .text_color(if merge_error.is_some() {
                                        cx.theme().danger
                                    } else {
                                        cx.theme().muted_foreground
                                    })
                                    .when_some(tooltip_err, |el, err| {
                                        el.tooltip(move |window, cx| {
                                            Tooltip::new(err.clone()).build(window, cx)
                                        })
                                    })
                                    .child(div().w_full().truncate().child(status_text)),
                            ),
                    )
                }),
        )
        .into_any_element()
}
