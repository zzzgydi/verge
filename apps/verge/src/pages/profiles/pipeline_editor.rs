//! Dual-view 9-op Pipeline Editor (`Steps` | `Raw YAML`) for Global Pipeline and
//! Profile Pipeline.
//!
//! Preserves `# comments`, formatting, and `raw-yaml: |` block scalars verbatim:
//! - In `Raw YAML` view, edits are bound directly to `MainView::merge_editor`.
//! - Switching between `Steps` and `Raw YAML` without modifying a step form never
//!   re-serializes `merge_editor`.
//! - Saving from `Steps` view preserves any leading `#` file comments and emits
//!   valid `pipeline.yaml` v1 with verbatim `raw-yaml` block scalars.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::{
    appearance::{self, metrics},
    config::pipeline::{
        AppendRulesOp, ChainProviderOp, FilterGroupOp, JsOp, OnMissing, PINNED_ROUTES_STEP_ID,
        PipelineConfig, PipelineOp, PipelineStep, PrependRulesOp, ProxyGroupType, ProxyNodeOp,
        ProxyNodeTarget, RawYamlOp, RemoveRulesOp, RulePosition, UpsertGroupOp,
        serialize_pipeline_yaml,
    },
    domain::{AppError, ProfileId},
    i18n::{self, Lang, tr},
    mcp::backend::McpNodeSummary,
    pages::filters::contains_ignore_case,
    ui::UiAction,
    view::MainView,
};
use cell_ui::palette as c;
use cell_ui::prelude::{Look, Rounding, TwExt as _, TwSurfaceExt as _, ink};
use cell_ui::tokens::{icon as I, radius, role::line, space, style};
use cell_ui::{
    Badge as CellBadge, BadgeVariant as CellBadgeVariant, Button as CellButton,
    ButtonVariant as CellButtonVariant, Icon as CellIcon, Input as CellInput,
    SearchField as CellSearchField, SegmentItem as CellSegmentItem, Segmented as CellSegmented,
    Switch as CellSwitch, SwitchSize as CellSwitchSize,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _,
    WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Editor, EditorState, InputEvent, InputState, Textarea, TextareaState},
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use super::nodepool::NodeListKey;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum PipelineViewMode {
    #[default]
    Steps,
    RawYaml,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PipelineOpKind {
    ProxyNode,
    ChainProvider,
    UpsertGroup,
    FilterGroup,
    PrependRules,
    AppendRules,
    RemoveRules,
    RawYaml,
    Js,
}

impl PipelineOpKind {
    pub(crate) const ALL: [Self; 9] = [
        Self::ProxyNode,
        Self::ChainProvider,
        Self::UpsertGroup,
        Self::FilterGroup,
        Self::PrependRules,
        Self::AppendRules,
        Self::RemoveRules,
        Self::RawYaml,
        Self::Js,
    ];

    pub(crate) fn from_op(op: &PipelineOp) -> Self {
        match op {
            PipelineOp::ProxyNode(_) => Self::ProxyNode,
            PipelineOp::ChainProvider(_) => Self::ChainProvider,
            PipelineOp::UpsertGroup(_) => Self::UpsertGroup,
            PipelineOp::FilterGroup(_) => Self::FilterGroup,
            PipelineOp::PrependRules(_) => Self::PrependRules,
            PipelineOp::AppendRules(_) => Self::AppendRules,
            PipelineOp::RemoveRules(_) => Self::RemoveRules,
            PipelineOp::RawYaml(_) => Self::RawYaml,
            PipelineOp::Js(_) => Self::Js,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::ProxyNode => "proxy-node",
            Self::ChainProvider => "chain-provider",
            Self::UpsertGroup => "upsert-group",
            Self::FilterGroup => "filter-group",
            Self::PrependRules => "prepend-rules",
            Self::AppendRules => "append-rules",
            Self::RemoveRules => "remove-rules",
            Self::RawYaml => "raw-yaml",
            Self::Js => "js",
        }
    }

    fn title_key(self) -> &'static str {
        match self {
            Self::ProxyNode => "pipeline.op.proxy_node",
            Self::ChainProvider => "pipeline.op.chain_provider",
            Self::UpsertGroup => "pipeline.op.upsert_group",
            Self::FilterGroup => "pipeline.op.filter_group",
            Self::PrependRules => "pipeline.op.prepend_rules",
            Self::AppendRules => "pipeline.op.append_rules",
            Self::RemoveRules => "pipeline.op.remove_rules",
            Self::RawYaml => "pipeline.op.raw_yaml",
            Self::Js => "pipeline.op.js",
        }
    }

    fn desc_key(self) -> &'static str {
        match self {
            Self::ProxyNode => "pipeline.op.proxy_node.desc",
            Self::ChainProvider => "pipeline.op.chain_provider.desc",
            Self::UpsertGroup => "pipeline.op.upsert_group.desc",
            Self::FilterGroup => "pipeline.op.filter_group.desc",
            Self::PrependRules => "pipeline.op.prepend_rules.desc",
            Self::AppendRules => "pipeline.op.append_rules.desc",
            Self::RemoveRules => "pipeline.op.remove_rules.desc",
            Self::RawYaml => "pipeline.op.raw_yaml.desc",
            Self::Js => "pipeline.op.js.desc",
        }
    }

    fn pill_color(self, cx: &App) -> Hsla {
        match self {
            Self::ProxyNode => cx.theme().primary,
            Self::ChainProvider => appearance::tailscale_outbound_color(cx),
            Self::UpsertGroup => cx.theme().chart_2,
            Self::FilterGroup => cx.theme().chart_1,
            Self::PrependRules | Self::AppendRules => cx.theme().success,
            Self::RemoveRules => cx.theme().danger,
            Self::RawYaml => cx.theme().warning,
            Self::Js => ink(c::INFO, cx),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ProxyTargetMode {
    NodeId,
    Proxy,
    Inline,
    Uri,
}

impl ProxyTargetMode {
    const ALL: [Self; 4] = [Self::NodeId, Self::Proxy, Self::Inline, Self::Uri];

    fn label(self) -> &'static str {
        match self {
            Self::NodeId => "node-id",
            Self::Proxy => "proxy",
            Self::Inline => "inline",
            Self::Uri => "uri",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum JsSourceMode {
    Code,
    File,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PoolNodeCandidate {
    node_id: String,
    name: String,
    origin: String,
    protocol: String,
    source_label: String,
    hidden: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum NodePickerSourceFilter {
    #[default]
    All,
    Manual,
    Subscription,
}

impl NodePickerSourceFilter {
    const ALL: [Self; 3] = [Self::All, Self::Manual, Self::Subscription];

    fn tag(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Manual => "manual",
            Self::Subscription => "subscription",
        }
    }

    fn label_key(self) -> &'static str {
        match self {
            Self::All => "pipeline.node_picker.all",
            Self::Manual => "profiles.nodepool.origin.manual",
            Self::Subscription => "profiles.nodepool.origin.subscription",
        }
    }

    fn matches(self, origin: &str) -> bool {
        match self {
            Self::All => true,
            Self::Manual => origin == "manual",
            Self::Subscription => origin == "subscription",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum NodeIdRefStatus<'a> {
    Empty,
    Resolved(&'a PoolNodeCandidate),
    Loading,
    Missing,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum NodesSyncState {
    #[default]
    Idle,
    Requested,
    Loading,
    Ready,
}

fn format_pool_node_source(node: &McpNodeSummary, lang: Lang) -> String {
    if node.origin == "manual" {
        tr(lang, "profiles.nodepool.origin.manual").to_owned()
    } else {
        let base = tr(lang, "profiles.nodepool.origin.subscription");
        match super::nodepool::format_node_source(node) {
            Some(profile) => format!("{base} · {profile}"),
            None => base.to_owned(),
        }
    }
}

#[derive(Default)]
pub(super) struct PipelinePoolCache {
    current: RefCell<Option<Rc<PipelinePool>>>,
}

struct PipelinePool {
    list: NodeListKey,
    lang: Lang,
    nodes: Vec<PoolNodeCandidate>,
    by_id: HashMap<String, usize>,
}

impl PipelinePoolCache {
    fn get(&self, nodes: &[McpNodeSummary], revision: u64, lang: Lang) -> Rc<PipelinePool> {
        let list = NodeListKey::new(nodes, revision);
        let mut current = self.current.borrow_mut();
        if let Some(pool) = current.as_ref()
            && pool.list == list
            && pool.lang == lang
        {
            return pool.clone();
        }
        let pool = Rc::new(collect_selectable_pool_nodes(nodes, list, lang));
        *current = Some(pool.clone());
        pool
    }
}

fn pipeline_pool(view: &MainView, lang: Lang) -> Rc<PipelinePool> {
    view.profiles_page.node_pool.pipeline_pool.get(
        &view.state.nodes,
        view.state.nodes_revision,
        lang,
    )
}

fn collect_selectable_pool_nodes(
    nodes: &[McpNodeSummary],
    list: NodeListKey,
    lang: Lang,
) -> PipelinePool {
    let mut out = Vec::new();
    let mut by_id = HashMap::new();
    for node in nodes {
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
        let std::collections::hash_map::Entry::Vacant(entry) = by_id.entry(node_id.clone()) else {
            continue;
        };
        entry.insert(out.len());
        out.push(PoolNodeCandidate {
            node_id,
            name: super::nodepool::effective_node_name(node).to_owned(),
            origin: node.origin.clone(),
            protocol: node.protocol.clone(),
            source_label: format_pool_node_source(node, lang),
            hidden: node.hidden,
        });
    }
    PipelinePool {
        list,
        lang,
        nodes: out,
        by_id,
    }
}

fn matches_pool_node_query(node: &PoolNodeCandidate, query: &str) -> bool {
    query.is_empty()
        || contains_ignore_case(&node.name, query)
        || contains_ignore_case(&node.node_id, query)
        || contains_ignore_case(&node.source_label, query)
        || contains_ignore_case(&node.origin, query)
        || contains_ignore_case(&node.protocol, query)
}

fn resolve_node_id_status<'a>(
    node_id: &str,
    pool_nodes: &'a PipelinePool,
    pool_ready_for_missing: bool,
) -> NodeIdRefStatus<'a> {
    let trimmed = node_id.trim();
    if trimmed.is_empty() {
        return NodeIdRefStatus::Empty;
    }
    if let Some(&index) = pool_nodes.by_id.get(trimmed) {
        return NodeIdRefStatus::Resolved(&pool_nodes.nodes[index]);
    }
    if pool_ready_for_missing {
        NodeIdRefStatus::Missing
    } else {
        NodeIdRefStatus::Loading
    }
}

fn step_summary_with_pool(
    step: &PipelineStep,
    pool_nodes: &PipelinePool,
    pool_ready_for_missing: bool,
    lang: Lang,
) -> String {
    if let PipelineOp::ProxyNode(op) = &step.op
        && let ProxyNodeTarget::NodeId(id) = &op.target
    {
        let target = match resolve_node_id_status(id, pool_nodes, pool_ready_for_missing) {
            NodeIdRefStatus::Resolved(node) => {
                format!("{} · {} · {}", node.name, node.node_id, node.source_label)
            }
            NodeIdRefStatus::Missing => {
                format!(
                    "node-id: {id} ({})",
                    tr(lang, "pipeline.badge.missing_node")
                )
            }
            NodeIdRefStatus::Loading | NodeIdRefStatus::Empty => format!("node-id: {id}"),
        };
        let mut parts = vec![target];
        if let Some(alias) = &op.alias {
            parts.push(format!("as {alias}"));
        }
        if let Some(dialer) = &op.dialer {
            parts.push(format!("via {dialer}"));
        }
        if !op.groups.is_empty() {
            parts.push(format!("-> {}", op.groups.join(", ")));
        }
        return parts.join(" · ");
    }
    step_summary(step, lang)
}

/// Generates a unique `stp-<op>-<n>` step identifier not present in `existing`.
pub(crate) fn generate_unique_step_id(existing: &[PipelineStep], op: PipelineOpKind) -> String {
    let prefix = format!("stp-{}", op.as_str());
    let mut n = 1usize;
    loop {
        let candidate = format!("{prefix}-{n}");
        if !existing.iter().any(|step| step.id == candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// Constructs a valid default `PipelineStep` for any of the 9 v1 operations.
pub(crate) fn default_step_for_op(
    existing: &[PipelineStep],
    op: PipelineOpKind,
    lang: Lang,
) -> PipelineStep {
    let id = generate_unique_step_id(existing, op);
    let name = tr(lang, op.title_key()).to_owned();
    let payload = match op {
        PipelineOpKind::ProxyNode => PipelineOp::ProxyNode(ProxyNodeOp {
            target: ProxyNodeTarget::NodeId("nd_example".into()),
            alias: None,
            dialer: None,
            groups: vec!["Proxy".into()],
            position: RulePosition::Prepend,
        }),
        PipelineOpKind::ChainProvider => PipelineOp::ChainProvider(ChainProviderOp {
            provider: "my-provider".into(),
            dialer: Some("Proxy".into()),
            override_expr: None,
        }),
        PipelineOpKind::UpsertGroup => PipelineOp::UpsertGroup(UpsertGroupOp {
            group: "Custom-Group".into(),
            r#type: ProxyGroupType::Select,
            proxies: Some(vec!["DIRECT".into()]),
            use_providers: None,
            include_regex: None,
            exclude_regex: None,
            url: None,
            interval: None,
        }),
        PipelineOpKind::FilterGroup => PipelineOp::FilterGroup(FilterGroupOp {
            group: "Auto".into(),
            include_regex: Some("(?i)HK|JP|SG|US".into()),
            exclude_regex: None,
            add: None,
            remove: None,
        }),
        PipelineOpKind::PrependRules => PipelineOp::PrependRules(PrependRulesOp {
            rules: vec!["DOMAIN-SUFFIX,example.com,DIRECT".into()],
        }),
        PipelineOpKind::AppendRules => PipelineOp::AppendRules(AppendRulesOp {
            rules: vec!["DOMAIN-SUFFIX,local.test,DIRECT".into()],
        }),
        PipelineOpKind::RemoveRules => PipelineOp::RemoveRules(RemoveRulesOp {
            rules: None,
            contains: Some(vec!["tracker.example".into()]),
            allow_remove_match: false,
        }),
        PipelineOpKind::RawYaml => PipelineOp::RawYaml(RawYamlOp {
            yaml: "# Custom Clash/Mihomo YAML snippet (comments preserved)\nrules:\n  - DOMAIN,api.example.com,DIRECT\n"
                .into(),
        }),
        PipelineOpKind::Js => PipelineOp::Js(JsOp {
            code: Some("function main(config) {\n  return config;\n}\n".into()),
            file: None,
        }),
    };
    PipelineStep {
        id,
        name,
        enabled: true,
        on_missing: OnMissing::Error,
        op: payload,
    }
}

/// Extracts leading `#` comment lines (and separating blank lines) at the top
/// of a `pipeline.yaml` document so edits in `Steps` view preserve file headers
/// such as `# yaml-language-server: $schema=./pipeline.schema.json`.
///
/// Comment-only empty templates (containing no non-comment YAML keys at all) are
/// intentionally not prepended once the user begins adding real steps.
pub(crate) fn extract_leading_yaml_comments(raw: &str) -> String {
    let cleaned = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
    let mut header = String::new();
    let mut saw_yaml_content = false;
    for line in cleaned.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            header.push_str(line);
        } else {
            saw_yaml_content = true;
            break;
        }
    }
    if saw_yaml_content && header.lines().any(|l| l.trim_start().starts_with('#')) {
        if !header.ends_with('\n') {
            header.push('\n');
        }
        header
    } else {
        String::new()
    }
}

/// Serializes `config` to valid `pipeline.yaml` v1 while preserving leading
/// top-of-file `#` comments from `original_raw` and keeping multiline
/// `raw-yaml` block strings and their `#` comments verbatim.
pub(crate) fn serialize_pipeline_preserving_comments(
    original_raw: &str,
    config: &PipelineConfig,
) -> Result<String, AppError> {
    let body = serialize_pipeline_yaml(config)?;
    let header = extract_leading_yaml_comments(original_raw);
    if header.is_empty() {
        Ok(body)
    } else {
        Ok(format!("{header}{body}"))
    }
}

fn parse_list_field(raw: &str) -> Vec<String> {
    raw.split([',', '\n', '\r'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

fn format_list_field(items: &[String]) -> String {
    items.join(", ")
}

fn parse_lines_field(raw: &str) -> Vec<String> {
    raw.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

fn optional_trimmed(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn optional_list(raw: &str) -> Option<Vec<String>> {
    let items = parse_list_field(raw);
    (!items.is_empty()).then_some(items)
}

fn optional_lines(raw: &str) -> Option<Vec<String>> {
    let items = parse_lines_field(raw);
    (!items.is_empty()).then_some(items)
}

/// Concise 1-line summary of a step's `with:` payload for collapsed step rows.
pub(crate) fn step_summary(step: &PipelineStep, lang: Lang) -> String {
    match &step.op {
        PipelineOp::ProxyNode(op) => {
            let target = match &op.target {
                ProxyNodeTarget::NodeId(id) => format!("node-id: {id}"),
                ProxyNodeTarget::Proxy(name) => format!("proxy: {name}"),
                ProxyNodeTarget::Inline(map) => {
                    let proto = map
                        .get(serde_yaml::Value::String("type".into()))
                        .and_then(serde_yaml::Value::as_str)
                        .unwrap_or("proxy");
                    let server = map
                        .get(serde_yaml::Value::String("server".into()))
                        .and_then(serde_yaml::Value::as_str)
                        .unwrap_or("?");
                    let port = map
                        .get(serde_yaml::Value::String("port".into()))
                        .and_then(|v| v.as_u64().map(|p| p.to_string()))
                        .unwrap_or_else(|| "?".into());
                    format!("inline: {proto} · {server}:{port}")
                }
                ProxyNodeTarget::Uri(uri) => {
                    let scheme = uri.split("://").next().unwrap_or("uri");
                    format!("uri: {scheme}://…")
                }
            };
            let mut parts = vec![target];
            if let Some(alias) = &op.alias {
                parts.push(format!("as {alias}"));
            }
            if let Some(dialer) = &op.dialer {
                parts.push(format!("via {dialer}"));
            }
            if !op.groups.is_empty() {
                parts.push(format!("-> {}", op.groups.join(", ")));
            }
            parts.join(" · ")
        }
        PipelineOp::ChainProvider(op) => {
            let mut parts = vec![format!("provider: {}", op.provider)];
            if let Some(dialer) = &op.dialer {
                parts.push(format!("dialer: {dialer}"));
            }
            if let Some(expr) = &op.override_expr {
                parts.push(format!("expr: {expr}"));
            }
            parts.join(" · ")
        }
        PipelineOp::UpsertGroup(op) => {
            let mut parts = vec![format!("{} ({})", op.group, op.r#type.as_str())];
            if let Some(proxies) = &op.proxies {
                parts.push(format!("proxies: {}", proxies.len()));
            }
            if let Some(providers) = &op.use_providers {
                parts.push(format!("use: {}", providers.join(", ")));
            }
            parts.join(" · ")
        }
        PipelineOp::FilterGroup(op) => {
            let mut parts = vec![op.group.clone()];
            if let Some(inc) = &op.include_regex {
                parts.push(format!("+/{inc}/"));
            }
            if let Some(exc) = &op.exclude_regex {
                parts.push(format!("-/{exc}/"));
            }
            if let Some(add) = &op.add
                && !add.is_empty()
            {
                parts.push(format!("+{}", add.len()));
            }
            if let Some(rem) = &op.remove
                && !rem.is_empty()
            {
                parts.push(format!("-{}", rem.len()));
            }
            parts.join(" · ")
        }
        PipelineOp::PrependRules(op) => format_rules_summary(&op.rules, lang),
        PipelineOp::AppendRules(op) => format_rules_summary(&op.rules, lang),
        PipelineOp::RemoveRules(op) => {
            let mut parts = Vec::new();
            if let Some(rules) = &op.rules
                && !rules.is_empty()
            {
                parts.push(i18n::fmt(
                    lang,
                    "pipeline.summary.rules_count",
                    &[("count", &rules.len().to_string())],
                ));
            }
            if let Some(contains) = &op.contains
                && !contains.is_empty()
            {
                parts.push(i18n::fmt(
                    lang,
                    "pipeline.summary.contains_count",
                    &[("count", &contains.len().to_string())],
                ));
            }
            if op.allow_remove_match {
                parts.push("allow-remove-match".into());
            }
            parts.join(" · ")
        }
        PipelineOp::RawYaml(op) => {
            let line_count = op.yaml.lines().count();
            let first = op
                .yaml
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("");
            let count_text = i18n::fmt(
                lang,
                "pipeline.summary.lines_count",
                &[("count", &line_count.to_string())],
            );
            if first.is_empty() {
                count_text
            } else {
                format!("{count_text} · {first}")
            }
        }
        PipelineOp::Js(op) => match (&op.code, &op.file) {
            (Some(code), _) => {
                let count = code.lines().count();
                format!(
                    "code · {}",
                    i18n::fmt(
                        lang,
                        "pipeline.summary.lines_count",
                        &[("count", &count.to_string())],
                    )
                )
            }
            (None, Some(file)) => format!("file: {file}"),
            (None, None) => "js".into(),
        },
    }
}

fn format_rules_summary(rules: &[String], lang: Lang) -> String {
    let count = i18n::fmt(
        lang,
        "pipeline.summary.rules_count",
        &[("count", &rules.len().to_string())],
    );
    match rules.first() {
        Some(first) => format!("{count} · {first}"),
        None => count,
    }
}

enum StepOpForm {
    ProxyNode {
        target_mode: ProxyTargetMode,
        node_id: Entity<InputState>,
        proxy: Entity<InputState>,
        inline_yaml: Entity<EditorState>,
        uri: Entity<InputState>,
        alias: Entity<InputState>,
        dialer: Entity<InputState>,
        groups: Entity<TextareaState>,
        position: RulePosition,
    },
    ChainProvider {
        provider: Entity<InputState>,
        dialer: Entity<InputState>,
        override_expr: Entity<InputState>,
    },
    UpsertGroup {
        group: Entity<InputState>,
        group_type: ProxyGroupType,
        proxies: Entity<TextareaState>,
        use_providers: Entity<TextareaState>,
        include_regex: Entity<InputState>,
        exclude_regex: Entity<InputState>,
        url: Entity<InputState>,
        interval: Entity<InputState>,
    },
    FilterGroup {
        group: Entity<InputState>,
        include_regex: Entity<InputState>,
        exclude_regex: Entity<InputState>,
        add: Entity<TextareaState>,
        remove: Entity<TextareaState>,
    },
    PrependRules {
        rules: Entity<TextareaState>,
    },
    AppendRules {
        rules: Entity<TextareaState>,
    },
    RemoveRules {
        rules: Entity<TextareaState>,
        contains: Entity<TextareaState>,
        allow_remove_match: bool,
    },
    RawYaml {
        yaml: Entity<EditorState>,
    },
    Js {
        mode: JsSourceMode,
        code: Entity<EditorState>,
        file: Entity<InputState>,
    },
}

struct StepFormState {
    original_id: String,
    initial_step: PipelineStep,
    id_input: Entity<InputState>,
    name_input: Entity<InputState>,
    on_missing: OnMissing,
    op_form: StepOpForm,
}

impl StepFormState {
    fn from_step(step: &PipelineStep, window: &mut Window, cx: &mut App) -> Self {
        let id_val = step.id.clone();
        let name_val = step.name.clone();
        let id_input = cx.new(|cx| InputState::new(window, cx).default_value(id_val));
        let name_input = cx.new(|cx| InputState::new(window, cx).default_value(name_val));
        let op_form = match &step.op {
            PipelineOp::ProxyNode(op) => {
                let (target_mode, node_id_str, proxy_str, inline_str, uri_str) = match &op.target {
                    ProxyNodeTarget::NodeId(v) => (
                        ProxyTargetMode::NodeId,
                        v.clone(),
                        String::new(),
                        "type: socks5\nserver: 198.51.100.1\nport: 1080\n".into(),
                        String::new(),
                    ),
                    ProxyNodeTarget::Proxy(v) => (
                        ProxyTargetMode::Proxy,
                        String::new(),
                        v.clone(),
                        "type: socks5\nserver: 198.51.100.1\nport: 1080\n".into(),
                        String::new(),
                    ),
                    ProxyNodeTarget::Inline(map) => (
                        ProxyTargetMode::Inline,
                        String::new(),
                        String::new(),
                        serde_yaml::to_string(map).unwrap_or_default(),
                        String::new(),
                    ),
                    ProxyNodeTarget::Uri(v) => (
                        ProxyTargetMode::Uri,
                        String::new(),
                        String::new(),
                        "type: socks5\nserver: 198.51.100.1\nport: 1080\n".into(),
                        v.clone(),
                    ),
                };
                StepOpForm::ProxyNode {
                    target_mode,
                    node_id: cx.new(|cx| {
                        InputState::new(window, cx)
                            .placeholder("nd_...")
                            .default_value(node_id_str)
                    }),
                    proxy: cx.new(|cx| {
                        InputState::new(window, cx)
                            .placeholder("HK-01")
                            .default_value(proxy_str)
                    }),
                    inline_yaml: cx.new(|cx| {
                        EditorState::new(window, cx)
                            .language("yaml")
                            .default_value(inline_str)
                    }),
                    uri: cx.new(|cx| {
                        InputState::new(window, cx)
                            .placeholder("socks5://user:pass@host:1080#Alias")
                            .default_value(uri_str)
                    }),
                    alias: cx.new(|cx| {
                        InputState::new(window, cx)
                            .default_value(op.alias.clone().unwrap_or_default())
                    }),
                    dialer: cx.new(|cx| {
                        InputState::new(window, cx)
                            .placeholder("JP-Relay-01")
                            .default_value(op.dialer.clone().unwrap_or_default())
                    }),
                    groups: cx.new(|cx| {
                        TextareaState::new(window, cx)
                            .placeholder("Proxy, AI-Residential")
                            .default_value(format_list_field(&op.groups))
                            .rows(2)
                    }),
                    position: op.position,
                }
            }
            PipelineOp::ChainProvider(op) => StepOpForm::ChainProvider {
                provider: cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder("hk-provider")
                        .default_value(op.provider.clone())
                }),
                dialer: cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder("Entry-CN")
                        .default_value(op.dialer.clone().unwrap_or_default())
                }),
                override_expr: cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder("name contains 'IEPL'")
                        .default_value(op.override_expr.clone().unwrap_or_default())
                }),
            },
            PipelineOp::UpsertGroup(op) => StepOpForm::UpsertGroup {
                group: cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder("AI-Residential")
                        .default_value(op.group.clone())
                }),
                group_type: op.r#type,
                proxies: cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .placeholder("US-Home, DIRECT")
                        .default_value(
                            op.proxies
                                .as_deref()
                                .map(format_list_field)
                                .unwrap_or_default(),
                        )
                        .rows(2)
                }),
                use_providers: cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .placeholder("hk-provider")
                        .default_value(
                            op.use_providers
                                .as_deref()
                                .map(format_list_field)
                                .unwrap_or_default(),
                        )
                        .rows(2)
                }),
                include_regex: cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder("(?i)HK|JP|SG|US")
                        .default_value(op.include_regex.clone().unwrap_or_default())
                }),
                exclude_regex: cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder("(?i)expired|info")
                        .default_value(op.exclude_regex.clone().unwrap_or_default())
                }),
                url: cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder("https://www.gstatic.com/generate_204")
                        .default_value(op.url.clone().unwrap_or_default())
                }),
                interval: cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder("300")
                        .default_value(op.interval.map(|v| v.to_string()).unwrap_or_default())
                }),
            },
            PipelineOp::FilterGroup(op) => StepOpForm::FilterGroup {
                group: cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder("Auto")
                        .default_value(op.group.clone())
                }),
                include_regex: cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder("(?i)HK|JP|SG|US")
                        .default_value(op.include_regex.clone().unwrap_or_default())
                }),
                exclude_regex: cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder("(?i)expired|info")
                        .default_value(op.exclude_regex.clone().unwrap_or_default())
                }),
                add: cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .placeholder("US-Home")
                        .default_value(op.add.as_deref().map(format_list_field).unwrap_or_default())
                        .rows(2)
                }),
                remove: cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .placeholder("DIRECT")
                        .default_value(
                            op.remove
                                .as_deref()
                                .map(format_list_field)
                                .unwrap_or_default(),
                        )
                        .rows(2)
                }),
            },
            PipelineOp::PrependRules(op) => StepOpForm::PrependRules {
                rules: cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .placeholder("DOMAIN-SUFFIX,openai.com,Proxy")
                        .default_value(op.rules.join("\n"))
                        .rows(4)
                }),
            },
            PipelineOp::AppendRules(op) => StepOpForm::AppendRules {
                rules: cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .placeholder("DOMAIN-SUFFIX,corp.internal,DIRECT")
                        .default_value(op.rules.join("\n"))
                        .rows(4)
                }),
            },
            PipelineOp::RemoveRules(op) => StepOpForm::RemoveRules {
                rules: cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .placeholder("DOMAIN,ads.example.com,REJECT")
                        .default_value(op.rules.as_deref().unwrap_or(&[]).join("\n"))
                        .rows(3)
                }),
                contains: cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .placeholder("legacy-tracker.example")
                        .default_value(op.contains.as_deref().unwrap_or(&[]).join("\n"))
                        .rows(3)
                }),
                allow_remove_match: op.allow_remove_match,
            },
            PipelineOp::RawYaml(op) => StepOpForm::RawYaml {
                yaml: cx.new(|cx| {
                    EditorState::new(window, cx)
                        .language("yaml")
                        .default_value(op.yaml.clone())
                }),
            },
            PipelineOp::Js(op) => {
                let (mode, code_str, file_str) = match (&op.code, &op.file) {
                    (None, Some(file)) => (
                        JsSourceMode::File,
                        "function main(config) {\n  return config;\n}\n".into(),
                        file.clone(),
                    ),
                    (Some(code), _) => (JsSourceMode::Code, code.clone(), String::new()),
                    (None, None) => (
                        JsSourceMode::Code,
                        "function main(config) {\n  return config;\n}\n".into(),
                        String::new(),
                    ),
                };
                StepOpForm::Js {
                    mode,
                    code: cx.new(|cx| {
                        EditorState::new(window, cx)
                            .language("javascript")
                            .default_value(code_str)
                    }),
                    file: cx.new(|cx| {
                        InputState::new(window, cx)
                            .placeholder("scripts/custom-transform.js")
                            .default_value(file_str)
                    }),
                }
            }
        };
        Self {
            original_id: step.id.clone(),
            initial_step: step.clone(),
            id_input,
            name_input,
            on_missing: step.on_missing,
            op_form,
        }
    }

    fn build_step(&self, enabled: bool, lang: Lang, cx: &App) -> Result<PipelineStep, String> {
        let is_pinned = self.original_id == PINNED_ROUTES_STEP_ID;
        let id = if is_pinned {
            PINNED_ROUTES_STEP_ID.to_owned()
        } else {
            self.id_input.read(cx).value().trim().to_owned()
        };
        let name = self.name_input.read(cx).value().trim().to_owned();
        let op = match &self.op_form {
            StepOpForm::ProxyNode {
                target_mode,
                node_id,
                proxy,
                inline_yaml,
                uri,
                alias,
                dialer,
                groups,
                position,
            } => {
                let target = match target_mode {
                    ProxyTargetMode::NodeId => {
                        ProxyNodeTarget::NodeId(node_id.read(cx).value().trim().to_owned())
                    }
                    ProxyTargetMode::Proxy => {
                        ProxyNodeTarget::Proxy(proxy.read(cx).value().trim().to_owned())
                    }
                    ProxyTargetMode::Inline => {
                        let raw = inline_yaml.read(cx).value().to_string();
                        let parsed: serde_yaml::Value = serde_yaml::from_str(&raw)
                            .map_err(|_| tr(lang, "pipeline.error.inline_yaml").to_owned())?;
                        let serde_yaml::Value::Mapping(map) = parsed else {
                            return Err(tr(lang, "pipeline.error.inline_yaml").to_owned());
                        };
                        ProxyNodeTarget::Inline(map)
                    }
                    ProxyTargetMode::Uri => {
                        ProxyNodeTarget::Uri(uri.read(cx).value().trim().to_owned())
                    }
                };
                PipelineOp::ProxyNode(ProxyNodeOp {
                    target,
                    alias: optional_trimmed(&alias.read(cx).value()),
                    dialer: optional_trimmed(&dialer.read(cx).value()),
                    groups: parse_list_field(&groups.read(cx).value()),
                    position: *position,
                })
            }
            StepOpForm::ChainProvider {
                provider,
                dialer,
                override_expr,
            } => PipelineOp::ChainProvider(ChainProviderOp {
                provider: provider.read(cx).value().trim().to_owned(),
                dialer: optional_trimmed(&dialer.read(cx).value()),
                override_expr: optional_trimmed(&override_expr.read(cx).value()),
            }),
            StepOpForm::UpsertGroup {
                group,
                group_type,
                proxies,
                use_providers,
                include_regex,
                exclude_regex,
                url,
                interval,
            } => {
                let (url_opt, interval_opt) = if group_type.supports_health_check() {
                    let raw_interval = interval.read(cx).value();
                    let parsed_interval = if raw_interval.trim().is_empty() {
                        None
                    } else {
                        let secs = raw_interval
                            .trim()
                            .parse::<u64>()
                            .ok()
                            .filter(|&v| v > 0)
                            .ok_or_else(|| {
                                tr(lang, "pipeline.error.invalid_interval").to_owned()
                            })?;
                        Some(secs)
                    };
                    (optional_trimmed(&url.read(cx).value()), parsed_interval)
                } else {
                    (None, None)
                };
                PipelineOp::UpsertGroup(UpsertGroupOp {
                    group: group.read(cx).value().trim().to_owned(),
                    r#type: *group_type,
                    proxies: optional_list(&proxies.read(cx).value()),
                    use_providers: optional_list(&use_providers.read(cx).value()),
                    include_regex: optional_trimmed(&include_regex.read(cx).value()),
                    exclude_regex: optional_trimmed(&exclude_regex.read(cx).value()),
                    url: url_opt,
                    interval: interval_opt,
                })
            }
            StepOpForm::FilterGroup {
                group,
                include_regex,
                exclude_regex,
                add,
                remove,
            } => PipelineOp::FilterGroup(FilterGroupOp {
                group: group.read(cx).value().trim().to_owned(),
                include_regex: optional_trimmed(&include_regex.read(cx).value()),
                exclude_regex: optional_trimmed(&exclude_regex.read(cx).value()),
                add: optional_list(&add.read(cx).value()),
                remove: optional_list(&remove.read(cx).value()),
            }),
            StepOpForm::PrependRules { rules } => PipelineOp::PrependRules(PrependRulesOp {
                rules: parse_lines_field(&rules.read(cx).value()),
            }),
            StepOpForm::AppendRules { rules } => PipelineOp::AppendRules(AppendRulesOp {
                rules: parse_lines_field(&rules.read(cx).value()),
            }),
            StepOpForm::RemoveRules {
                rules,
                contains,
                allow_remove_match,
            } => PipelineOp::RemoveRules(RemoveRulesOp {
                rules: optional_lines(&rules.read(cx).value()),
                contains: optional_lines(&contains.read(cx).value()),
                allow_remove_match: *allow_remove_match,
            }),
            StepOpForm::RawYaml { yaml } => PipelineOp::RawYaml(RawYamlOp {
                // Preserve `# comments`, blank lines, and indentation verbatim.
                yaml: yaml.read(cx).value().to_string(),
            }),
            StepOpForm::Js { mode, code, file } => match mode {
                JsSourceMode::Code => PipelineOp::Js(JsOp {
                    code: Some(code.read(cx).value().to_string()),
                    file: None,
                }),
                JsSourceMode::File => PipelineOp::Js(JsOp {
                    code: None,
                    file: Some(file.read(cx).value().trim().to_owned()),
                }),
            },
        };
        let step = PipelineStep {
            id,
            name,
            enabled,
            on_missing: self.on_missing,
            op,
        };
        step.op.validate().map_err(|err| err.message)?;
        Ok(step)
    }

    fn is_modified(&self, current_enabled: bool, lang: Lang, cx: &App) -> bool {
        match self.build_step(current_enabled, lang, cx) {
            Ok(built) => {
                let mut baseline = self.initial_step.clone();
                baseline.enabled = current_enabled;
                built != baseline
            }
            Err(_) => true,
        }
    }
}

/// Bound to one editor. GPUI updates the display map on edits (including
/// set_value) and rewraps. Only a change in the actual text needs a new parse.
#[derive(Default)]
pub(super) struct YamlSnapshot {
    version: Option<usize>,
    raw: String,
}

impl YamlSnapshot {
    pub(super) fn changed_text(&mut self, editor: &EditorState) -> Option<&str> {
        let current = editor.text();
        if self.version.is_some() && current == self.raw.as_str() {
            return None;
        }
        self.version = Some(self.version.map_or(1, |v| v.wrapping_add(1)));
        self.raw = current.to_string();
        Some(&self.raw)
    }
}

#[derive(Default)]
pub(super) struct PipelineYamlCache {
    snapshot: YamlSnapshot,
    parsed: Option<Rc<Result<PipelineConfig, AppError>>>,
}

impl PipelineYamlCache {
    pub(super) fn parse(&mut self, editor: &EditorState) -> Rc<Result<PipelineConfig, AppError>> {
        if let Some(raw) = self.snapshot.changed_text(editor) {
            self.parsed = Some(Rc::new(crate::config::parse_merge_yaml(raw)));
        }
        self.parsed
            .as_ref()
            .expect("first snapshot always parses")
            .clone()
    }
}

#[derive(Default)]
struct PipelineUiState {
    yaml: PipelineYamlCache,
    mode: PipelineViewMode,
    expanded_step_id: Option<String>,
    step_error: Option<String>,
    active_form: Option<StepFormState>,
    node_id_sub: Option<Subscription>,
    nodes_sync: NodesSyncState,
    last_hidden_refetch_revision: Option<u64>,
    was_dirty: bool,
    replaced_original_node_ids: HashMap<String, String>,
}

impl PipelineUiState {
    fn set_active_form(
        &mut self,
        form: Option<StepFormState>,
        view: &Entity<MainView>,
        cx: &mut Context<Self>,
    ) {
        self.node_id_sub = form.as_ref().and_then(|f| match &f.op_form {
            StepOpForm::ProxyNode { node_id, .. } => {
                let weak_view = view.downgrade();
                Some(cx.subscribe(node_id, move |_, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                        let weak_view = weak_view.clone();
                        cx.defer(move |cx| {
                            let _ = weak_view.update(cx, |_, cx| cx.notify());
                        });
                    }
                }))
            }
            _ => None,
        });
        self.active_form = form;
    }

    fn clear_active_form(&mut self) {
        self.active_form = None;
        self.node_id_sub = None;
    }

    fn sync_replaced_original_after_apply(&mut self, original_id: &str, next_step: &PipelineStep) {
        if original_id != next_step.id
            && let Some(prev_node_id) = self.replaced_original_node_ids.remove(original_id)
        {
            self.replaced_original_node_ids
                .insert(next_step.id.clone(), prev_node_id);
        }
        if let PipelineOp::ProxyNode(op) = &next_step.op
            && let ProxyNodeTarget::NodeId(current_node_id) = &op.target
            && self
                .replaced_original_node_ids
                .get(&next_step.id)
                .is_some_and(|orig| orig == current_node_id.trim())
        {
            self.replaced_original_node_ids.remove(&next_step.id);
        }
    }
}

fn dispatch_full_node_pool_list(
    view: &Entity<MainView>,
    ui_state: &Entity<PipelineUiState>,
    cx: &mut App,
) {
    view.update(cx, |this, cx| {
        this.dispatch(
            UiAction::ListNodes {
                source: "all".into(),
                include_hidden: true,
                profile_id: None,
            },
            cx,
        );
    });
    ui_state.update(cx, |state, cx| {
        state.nodes_sync = NodesSyncState::Loading;
        cx.notify();
    });
}

fn mutate_pipeline_yaml(
    merge_editor: &Entity<EditorState>,
    view: &Entity<MainView>,
    window: &mut Window,
    cx: &mut App,
    mutate: impl FnOnce(&mut PipelineConfig) -> Result<(), String>,
) -> Result<(), String> {
    let raw = merge_editor.read(cx).value().to_string();
    let mut config = crate::config::parse_merge_yaml(&raw).map_err(|err| err.message)?;
    mutate(&mut config)?;
    config.validate().map_err(|err| err.message)?;
    let next_yaml =
        serialize_pipeline_preserving_comments(&raw, &config).map_err(|err| err.message)?;
    merge_editor.update(cx, |editor, cx| {
        editor.set_value(next_yaml, window, cx);
    });
    view.update(cx, |this, cx| {
        this.refresh_inline_merge_dirty(cx);
        cx.notify();
    });
    Ok(())
}

/// Flushes an expanded step form into `merge_editor` ONLY if the form was actually
/// modified. Never re-serializes untouched raw YAML so comments remain 100% intact.
fn flush_active_form_if_modified(
    ui_state: &Entity<PipelineUiState>,
    merge_editor: &Entity<EditorState>,
    view: &Entity<MainView>,
    lang: Lang,
    window: &mut Window,
    cx: &mut App,
) -> Result<(), String> {
    let raw = merge_editor.read(cx).value().to_string();
    let candidate = {
        let state = ui_state.read(cx);
        let Some(form) = state.active_form.as_ref() else {
            return Ok(());
        };
        let current_enabled = crate::config::parse_merge_yaml(&raw)
            .ok()
            .and_then(|cfg| {
                cfg.steps
                    .iter()
                    .find(|s| s.id == form.original_id)
                    .map(|s| s.enabled)
            })
            .unwrap_or(form.initial_step.enabled);
        if !form.is_modified(current_enabled, lang, cx) {
            return Ok(());
        }
        let built = form.build_step(current_enabled, lang, cx)?;
        (form.original_id.clone(), built)
    };
    let (original_id, next_step) = candidate;
    let next_id = next_step.id.clone();
    mutate_pipeline_yaml(merge_editor, view, window, cx, |config| {
        if let Some(existing) = config.steps.iter_mut().find(|s| s.id == original_id) {
            *existing = next_step.clone();
        }
        Ok(())
    })?;
    ui_state.update(cx, |state, cx| {
        state.step_error = None;
        state.expanded_step_id = Some(next_id);
        state.sync_replaced_original_after_apply(&original_id, &next_step);
        if let Some(form) = state.active_form.as_mut() {
            form.original_id = next_step.id.clone();
            form.initial_step = next_step;
        }
        cx.notify();
    });
    Ok(())
}

pub(super) fn render_inline_pipeline(
    view: &MainView,
    scope: Option<ProfileId>,
    hairline: Hsla,
    cx: &mut Context<MainView>,
) -> AnyElement {
    let lang = view.lang();
    let loading = match &scope {
        None => view.sheet_state.read(cx).pending_merge,
        Some(id) => view.sheet_state.read(cx).pending_profile_merge.as_ref() == Some(id),
    };
    let write_pending = view.is_pending(&["profile_write", "pipeline_config_write"]);
    let metadata_refreshing = view.is_pending(&["pipeline_config"]);
    let dirty = match &scope {
        None => view.is_inline_merge_dirty(cx),
        Some(id) => view.is_inline_profile_merge_dirty(id, cx),
    };
    let merge_enabled = match &scope {
        None => super::global_merge_enabled(view).unwrap_or(false),
        Some(id) => view.state.profile_merge_enabled(id).unwrap_or(false),
    };
    let selected_profile = match &scope {
        None => view.state.selected_profile.clone(),
        Some(id) => Some(id.clone()),
    };
    let warnings = view.state.pipeline_warnings_for(scope.as_ref()).to_vec();
    let pool_nodes = pipeline_pool(view, lang);
    let has_any_nodes = !view.state.nodes.is_empty();
    let nodes_loading = view.state.nodes_loading;
    let nodes_revision = view.state.nodes_revision;
    let nodes_hidden_filtered_count = view.state.nodes_hidden_filtered_count;

    PipelineEditorElement {
        view: cx.entity(),
        scope,
        lang,
        loading,
        write_pending,
        metadata_refreshing,
        dirty,
        merge_enabled,
        selected_profile,
        warnings,
        pool_nodes,
        has_any_nodes,
        nodes_loading,
        nodes_revision,
        nodes_hidden_filtered_count,
        merge_editor: view.merge_editor.clone(),
        hairline,
    }
    .into_any_element()
}

#[derive(IntoElement)]
struct PipelineEditorElement {
    view: Entity<MainView>,
    scope: Option<ProfileId>,
    lang: Lang,
    loading: bool,
    write_pending: bool,
    metadata_refreshing: bool,
    dirty: bool,
    merge_enabled: bool,
    selected_profile: Option<ProfileId>,
    warnings: Vec<String>,
    pool_nodes: Rc<PipelinePool>,
    has_any_nodes: bool,
    nodes_loading: bool,
    nodes_revision: u64,
    nodes_hidden_filtered_count: usize,
    merge_editor: Entity<EditorState>,
    hairline: Hsla,
}

impl RenderOnce for PipelineEditorElement {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let scope_key: SharedString = match &self.scope {
            None => "pipeline-ui-state:global".into(),
            Some(id) => format!("pipeline-ui-state:profile:{}", id.as_str()).into(),
        };
        let ui_state = window.use_keyed_state(scope_key, cx, |_, _| PipelineUiState::default());

        let lang = self.lang;
        let is_global = self.scope.is_none();
        let loading = self.loading;
        let write_pending = self.write_pending;
        let metadata_refreshing = self.metadata_refreshing;
        let busy = loading || write_pending;
        let dirty = self.dirty;
        let hairline = self.hairline;
        let control_h = px(metrics::TOOLBAR_CONTROL_HEIGHT);
        let mono = cx.theme().mono_font_family.clone();

        let mode = ui_state.read(cx).mode;
        // The keyed state scopes the parse cache to this global/profile editor.
        let parsed = ui_state.update(cx, |state, cx| {
            if !self.nodes_loading && state.nodes_sync == NodesSyncState::Loading {
                state.nodes_sync = NodesSyncState::Ready;
            }
            if state.was_dirty && !dirty {
                state.replaced_original_node_ids.clear();
            }
            state.was_dirty = dirty;
            if loading {
                Rc::new(Ok(PipelineConfig::default()))
            } else {
                state.yaml.parse(self.merge_editor.read(cx))
            }
        });
        let parsed = parsed.as_ref();

        let has_proxy_node_step = !loading
            && parsed.as_ref().is_ok_and(|config| {
                config
                    .steps
                    .iter()
                    .any(|step| matches!(step.op, PipelineOp::ProxyNode(_)))
            });
        let needs_nodes_fetch = {
            let state = ui_state.read(cx);
            let initial_needed = has_proxy_node_step && state.nodes_sync == NodesSyncState::Idle;
            let hidden_refetch_needed = has_proxy_node_step
                && self.nodes_hidden_filtered_count > 0
                && !self.nodes_loading
                && state.nodes_sync == NodesSyncState::Ready
                && state.last_hidden_refetch_revision != Some(self.nodes_revision);
            initial_needed || hidden_refetch_needed
        };
        if needs_nodes_fetch {
            ui_state.update(cx, |state, _| {
                state.nodes_sync = NodesSyncState::Requested;
                if self.nodes_hidden_filtered_count > 0 {
                    state.last_hidden_refetch_revision = Some(self.nodes_revision);
                }
            });
            let weak_view = self.view.downgrade();
            let weak_ui = ui_state.downgrade();
            window.defer(cx, move |_, cx| {
                let dispatched = weak_view
                    .update(cx, |this, cx| {
                        this.dispatch(
                            UiAction::ListNodes {
                                source: "all".into(),
                                include_hidden: true,
                                profile_id: None,
                            },
                            cx,
                        );
                    })
                    .is_ok();
                if dispatched {
                    let _ = weak_ui.update(cx, |state, _| {
                        if state.nodes_sync == NodesSyncState::Requested {
                            state.nodes_sync = NodesSyncState::Loading;
                        }
                    });
                }
            });
        }

        let pool_ready_for_missing = self.nodes_hidden_filtered_count == 0
            && (ui_state.read(cx).nodes_sync == NodesSyncState::Ready
                || self.has_any_nodes
                || self.nodes_revision > 0);

        // Ensure the expanded step form matches the currently expanded step id.
        if mode == PipelineViewMode::Steps
            && !loading
            && let Ok(config) = parsed
        {
            let expanded_id = ui_state.read(cx).expanded_step_id.clone();
            let needs_sync = match (&expanded_id, &ui_state.read(cx).active_form) {
                (Some(id), Some(form)) => form.original_id != *id,
                (Some(_), None) => true,
                (None, Some(_)) => true,
                (None, None) => false,
            };
            if needs_sync {
                let next_form = expanded_id.as_deref().and_then(|id| {
                    config
                        .steps
                        .iter()
                        .find(|step| step.id == id)
                        .map(|step| StepFormState::from_step(step, window, cx))
                });
                let still_exists = next_form.is_some();
                let view = self.view.clone();
                ui_state.update(cx, |state, cx| {
                    if !still_exists {
                        state.expanded_step_id = None;
                    }
                    state.set_active_form(next_form, &view, cx);
                });
            }
        }

        let title = if is_global {
            tr(lang, "pipeline.global_title")
        } else {
            tr(lang, "pipeline.profile_title")
        };
        let help_desc_key = if is_global {
            "sheet.merge.desc"
        } else {
            "sheet.profile_merge.desc"
        };

        let back_tip = tr(lang, "common.back");
        let back_button = div()
            .id("profiles-back-overview-wrap")
            .flex_none()
            .debug_selector(|| "profiles-back-overview".into())
            .tooltip(move |window, cx| Tooltip::new(back_tip).build(window, cx))
            .child(
                CellButton::new("profiles-back-overview")
                    .variant(CellButtonVariant::Icon)
                    .icon(CellIcon::ArrowLeft)
                    .on_click({
                        let view = self.view.clone();
                        move |_, _, cx| {
                            view.update(cx, |this, cx| {
                                if is_global {
                                    if let Some(target_id) = this
                                        .state
                                        .selected_profile
                                        .clone()
                                        .or_else(|| {
                                            this.state.profiles.first().map(|p| p.id.clone())
                                        })
                                    {
                                        this.select_profile_inspect(target_id, cx);
                                    } else {
                                        this.return_to_profile_overview(cx);
                                    }
                                } else {
                                    this.return_to_profile_overview(cx);
                                }
                            });
                        }
                    }),
            );

        let mode_value = match mode {
            PipelineViewMode::Steps => "pipeline-tab-steps",
            PipelineViewMode::RawYaml => "pipeline-tab-raw-yaml",
        };
        let segmented_tabs = div()
            .relative()
            .flex_none()
            .w(px(176.))
            .debug_selector(|| "pipeline-mode-tabs".into())
            .child(
                CellSegmented::new(
                    "pipeline-mode-tabs",
                    vec![
                        CellSegmentItem::new("pipeline-tab-steps", tr(lang, "pipeline.tab.steps")),
                        CellSegmentItem::new(
                            "pipeline-tab-raw-yaml",
                            tr(lang, "pipeline.tab.raw_yaml"),
                        ),
                    ],
                    mode_value,
                )
                .full_width()
                .glass(true)
                .disabled(loading)
                .on_change({
                    let ui_state = ui_state.clone();
                    let merge_editor = self.merge_editor.clone();
                    let view = self.view.clone();
                    move |value, window, cx| {
                        let tab_mode = if value.as_ref() == "pipeline-tab-raw-yaml" {
                            PipelineViewMode::RawYaml
                        } else {
                            PipelineViewMode::Steps
                        };
                        if tab_mode == PipelineViewMode::RawYaml
                            && ui_state.read(cx).mode == PipelineViewMode::Steps
                            && let Err(err) = flush_active_form_if_modified(
                                &ui_state,
                                &merge_editor,
                                &view,
                                lang,
                                window,
                                cx,
                            )
                        {
                            ui_state.update(cx, |s, cx| {
                                s.step_error = Some(err);
                                cx.notify();
                            });
                            view.update(cx, |_, cx| cx.notify());
                            return;
                        }
                        ui_state.update(cx, |state, cx| {
                            state.mode = tab_mode;
                            if tab_mode == PipelineViewMode::RawYaml {
                                state.clear_active_form();
                            }
                            state.step_error = None;
                            cx.notify();
                        });
                        view.update(cx, |_, cx| cx.notify());
                    }
                }),
            )
            .child(
                h_flex()
                    .absolute()
                    .inset_0()
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .debug_selector(|| "pipeline-tab-steps".into()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .debug_selector(|| "pipeline-tab-raw-yaml".into()),
                    ),
            );

        let switch_debug_id = if is_global {
            "merge-enable-switch"
        } else {
            "profile-merge-enable-switch"
        };
        let switch_id = if is_global {
            "merge-enabled-switch"
        } else {
            "profile-merge-enabled-switch"
        };
        let preview_id = if is_global {
            "preview-merge"
        } else {
            "preview-profile-merge"
        };
        let save_id = if is_global {
            "save-merge"
        } else {
            "save-profile-merge"
        };
        let root_debug_id = if is_global {
            "profiles-inline-merge"
        } else {
            "profiles-inline-profile-merge"
        };
        let toolbar_debug_id = if is_global {
            "profiles-merge-toolbar"
        } else {
            "profiles-profile-merge-toolbar"
        };

        let toolbar = h_flex()
            .debug_selector(move || toolbar_debug_id.into())
            .w_full()
            .flex_shrink_0()
            .px_n(space::_20)
            .py_n(space::_12)
            .gap_n(space::_8)
            .items_center()
            .justify_between()
            .flex_wrap()
            .bg_card(cx)
            .border_b_1()
            .border_color(ink(c::HAIRLINE_SUBTLE, cx))
            .child(
                h_flex()
                    .min_w_0()
                    .items_center()
                    .gap_n(space::_8)
                    .child(back_button)
                    .child(div().w(px(1.)).h(px(16.)).flex_shrink_0().bg(hairline))
                    .child(crate::cell_bridge::fade_text(
                        title,
                        style::BASE,
                        false,
                        ink(c::FOREGROUND, cx),
                        cx,
                    ))
                    .child(help_tip(lang, help_desc_key, cx))
                    .child(segmented_tabs),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_n(space::_8)
                    .items_center()
                    .child(
                        h_flex()
                            .debug_selector(move || switch_debug_id.into())
                            .flex_shrink_0()
                            .h(control_h)
                            .gap_n(space::_8)
                            .items_center()
                            .child(
                                CellSwitch::new(switch_id, self.merge_enabled)
                                    .size(CellSwitchSize::Small)
                                    .disabled(busy)
                                    .on_change({
                                        let view = self.view.clone();
                                        let scope = self.scope.clone();
                                        move |checked, _, cx| {
                                            let scope = scope.clone();
                                            view.update(cx, |this, cx| match scope {
                                                None => this.dispatch(
                                                    UiAction::SetMergeEnabled(checked),
                                                    cx,
                                                ),
                                                Some(id) => this.dispatch(
                                                    UiAction::SetProfileMergeEnabled {
                                                        id,
                                                        enabled: checked,
                                                    },
                                                    cx,
                                                ),
                                            });
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .type_style(style::LABEL)
                                    .fg(cx)
                                    .child(tr(lang, "script.enable_toggle")),
                            ),
                    )
                    .child(div().w(px(1.)).h(px(16.)).flex_shrink_0().bg(hairline))
                    .when(dirty, |row| {
                        let view = self.view.clone();
                        let ui_state = ui_state.clone();
                        let draft_key = match &self.scope {
                            None => super::ProfileDraftKey::GlobalMerge,
                            Some(id) => super::ProfileDraftKey::ProfileMerge(id.clone()),
                        };
                        row.child(
                            div()
                                .flex_none()
                                .debug_selector(|| "profiles-discard-draft".into())
                                .child(
                                    CellButton::new("profiles-discard-draft")
                                        .variant(CellButtonVariant::Ghost)
                                        .label(tr(lang, "profiles.discard_draft"))
                                        .disabled(busy)
                                        .on_click(move |_, window, cx| {
                                            ui_state.update(cx, |state, cx| {
                                                state.expanded_step_id = None;
                                                state.clear_active_form();
                                                state.replaced_original_node_ids.clear();
                                                state.step_error = None;
                                                cx.notify();
                                            });
                                            view.update(cx, |this, cx| {
                                                this.discard_inline_draft(
                                                    draft_key.clone(),
                                                    window,
                                                    cx,
                                                );
                                            });
                                        }),
                                ),
                        )
                    })
                    .child(
                        div()
                            .flex_none()
                            .debug_selector(move || preview_id.into())
                            .child(
                                CellButton::new(preview_id)
                                    .variant(CellButtonVariant::Secondary)
                                    .label(tr(lang, "pipeline.preview"))
                                    .disabled(loading || self.selected_profile.is_none())
                                    .on_click({
                                        let view = self.view.clone();
                                        let ui_state = ui_state.clone();
                                        let merge_editor = self.merge_editor.clone();
                                        let scope = self.scope.clone();
                                        let selected_profile = self.selected_profile.clone();
                                        move |_, window, cx| {
                                            if ui_state.read(cx).mode == PipelineViewMode::Steps
                                                && let Err(err) = flush_active_form_if_modified(
                                                    &ui_state,
                                                    &merge_editor,
                                                    &view,
                                                    lang,
                                                    window,
                                                    cx,
                                                )
                                            {
                                                ui_state.update(cx, |s, cx| {
                                                    s.step_error = Some(err);
                                                    cx.notify();
                                                });
                                                view.update(cx, |_, cx| cx.notify());
                                                return;
                                            }
                                            view.update(cx, |this, cx| match &scope {
                                                None => {
                                                    if let Some(id) = selected_profile.clone() {
                                                        this.preview_merge_draft(id, window, cx);
                                                    }
                                                }
                                                Some(id) => {
                                                    this.preview_profile_merge_draft(
                                                        id.clone(),
                                                        window,
                                                        cx,
                                                    );
                                                }
                                            });
                                        }
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .debug_selector(move || save_id.into())
                            .child(
                                CellButton::new(save_id)
                                    .variant(CellButtonVariant::Primary)
                                    .label(tr(lang, "common.save"))
                                    .disabled(busy || metadata_refreshing)
                                    .on_click({
                                        let view = self.view.clone();
                                        let ui_state = ui_state.clone();
                                        let merge_editor = self.merge_editor.clone();
                                        let scope = self.scope.clone();
                                        move |_, window, cx| {
                                            if ui_state.read(cx).mode == PipelineViewMode::Steps
                                                && let Err(err) = flush_active_form_if_modified(
                                                    &ui_state,
                                                    &merge_editor,
                                                    &view,
                                                    lang,
                                                    window,
                                                    cx,
                                                )
                                            {
                                                ui_state.update(cx, |s, cx| {
                                                    s.step_error = Some(err);
                                                    cx.notify();
                                                });
                                                view.update(cx, |_, cx| cx.notify());
                                                return;
                                            }
                                            view.update(cx, |this, cx| match &scope {
                                                None => this.confirm_save_merge(window, cx),
                                                Some(id) => {
                                                    this.confirm_save_profile_merge(
                                                        id.clone(),
                                                        window,
                                                        cx,
                                                    );
                                                }
                                            });
                                        }
                                    }),
                            ),
                    ),
            );

        let body: AnyElement = match mode {
            PipelineViewMode::RawYaml => div()
                .debug_selector(|| "pipeline-raw-yaml-view".into())
                .flex_1()
                .min_h_0()
                .w_full()
                .mono()
                .type_style(style::LABEL)
                .child(
                    Editor::new(&self.merge_editor)
                        .bordered(false)
                        .readonly(busy)
                        .rounded_none()
                        .h_full(),
                )
                .into_any_element(),
            PipelineViewMode::Steps => render_steps_view(
                &self,
                &ui_state,
                parsed,
                pool_ready_for_missing,
                hairline,
                &mono,
                cx,
            ),
        };

        v_flex()
            .debug_selector(move || root_debug_id.into())
            .flex_1()
            .min_h_0()
            .w_full()
            .child(toolbar)
            .when(!self.warnings.is_empty(), |col| {
                col.child(
                    div()
                        .relative()
                        .debug_selector(|| "pipeline-warnings-banner".into())
                        .w_full()
                        .flex_shrink_0()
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
                                .bg(cx.theme().warning),
                        )
                        .child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .px(px(metrics::PAGE_INSET))
                                .py_n(space::_8)
                                .gap_1()
                                .children(self.warnings.iter().map(|warning| {
                                    div()
                                        .type_style(style::NOTE)
                                        .text_color(cx.theme().warning)
                                        .child(warning.clone())
                                })),
                        ),
                )
            })
            .child(body)
    }
}

fn render_steps_view(
    el: &PipelineEditorElement,
    ui_state: &Entity<PipelineUiState>,
    parsed: &Result<PipelineConfig, AppError>,
    pool_ready_for_missing: bool,
    hairline: Hsla,
    mono: &SharedString,
    cx: &App,
) -> AnyElement {
    let lang = el.lang;
    let busy = el.loading || el.write_pending;

    if el.loading {
        return v_flex()
            .debug_selector(|| "pipeline-steps-view".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .items_center()
            .justify_center()
            .px(px(metrics::PAGE_INSET))
            .child(
                div()
                    .type_style(style::LABEL)
                    .text_color(cx.theme().muted_foreground)
                    .child(tr(
                        lang,
                        if el.scope.is_none() {
                            "sheet.merge.loading"
                        } else {
                            "sheet.profile_merge.loading"
                        },
                    )),
            )
            .into_any_element();
    }

    let config = match parsed {
        Ok(config) => config,
        Err(error) => {
            let ui_state = ui_state.clone();
            let view = el.view.clone();
            return v_flex()
                .debug_selector(|| "pipeline-steps-parse-error".into())
                .flex_1()
                .min_h_0()
                .w_full()
                .child(
                    div()
                        .relative()
                        .w_full()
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
                                .bg(cx.theme().danger),
                        )
                        .child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .px(px(metrics::PAGE_INSET))
                                .py_n(space::_14)
                                .gap_2()
                                .child(
                                    div()
                                        .type_style(style::BASE)
                                        .text_color(cx.theme().danger)
                                        .child(tr(lang, "pipeline.parse_error_title")),
                                )
                                .child(
                                    div()
                                        .type_style(style::LABEL)
                                        .font_family(mono.clone())
                                        .text_color(cx.theme().muted_foreground)
                                        .child(error.message.clone()),
                                )
                                .child(
                                    h_flex().child(
                                        Button::new("pipeline-error-switch-raw")
                                            .label(tr(lang, "pipeline.switch_to_raw"))
                                            .small()
                                            .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                                            .outline()
                                            .cursor_pointer()
                                            .on_click(move |_, _, cx| {
                                                ui_state.update(cx, |state, cx| {
                                                    state.mode = PipelineViewMode::RawYaml;
                                                    state.clear_active_form();
                                                    cx.notify();
                                                });
                                                view.update(cx, |_, cx| cx.notify());
                                            }),
                                    ),
                                ),
                        ),
                )
                .into_any_element();
        }
    };

    let state = ui_state.read(cx);
    let expanded_id = state.expanded_step_id.clone();
    let step_error = state.step_error.clone();
    let total_steps = config.steps.len();
    let missing_ref_count = config
        .steps
        .iter()
        .filter(|step| {
            matches!(
                &step.op,
                PipelineOp::ProxyNode(ProxyNodeOp {
                    target: ProxyNodeTarget::NodeId(id),
                    ..
                }) if resolve_node_id_status(id, &el.pool_nodes, pool_ready_for_missing)
                    == NodeIdRefStatus::Missing
            )
        })
        .count();

    let missing_banner = (missing_ref_count > 0).then(|| {
        let warn_color = cx.theme().warning;
        div()
            .relative()
            .debug_selector(|| "pipeline-missing-nodes-banner".into())
            .w_full()
            .squircle_look(
                radius::CARD,
                Look::new()
                    .fill(ink(c::CARD, cx))
                    .border(line::HAIRLINE, warn_color.opacity(0.35))
                    .clip(),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(3.))
                    .bg(warn_color),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .px_n(space::_20)
                    .py_n(space::_10)
                    .gap_n(space::_8)
                    .items_center()
                    .child(CellIcon::TriangleAlert.el(13., warn_color))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .type_style(style::NOTE)
                            .text_color(warn_color)
                            .child(i18n::fmt(
                                lang,
                                "pipeline.node_ref.missing_banner",
                                &[("count", &missing_ref_count.to_string())],
                            )),
                    ),
            )
    });

    let steps_card = if config.steps.is_empty() {
        crate::cell_bridge::cell_list_group(
            None,
            None,
            vec![
                v_flex()
                    .debug_selector(|| "pipeline-steps-empty".into())
                    .w_full()
                    .px_n(space::_20)
                    .py_n(space::_28)
                    .gap_n(space::_6)
                    .child(
                        div()
                            .type_style(style::BASE)
                            .text_color(cx.theme().foreground)
                            .child(tr(lang, "pipeline.empty_title")),
                    )
                    .child(
                        div()
                            .type_style(style::NOTE)
                            .text_color(cx.theme().muted_foreground)
                            .child(tr(lang, "pipeline.empty_desc")),
                    )
                    .into_any_element(),
            ],
            cx,
        )
    } else {
        let step_rows: Vec<AnyElement> = config
            .steps
            .iter()
            .enumerate()
            .map(|(index, step)| {
                let is_expanded = expanded_id.as_deref() == Some(step.id.as_str());
                render_step_row(
                    el,
                    ui_state,
                    index,
                    total_steps,
                    step,
                    is_expanded,
                    pool_ready_for_missing,
                    step_error.as_deref(),
                    hairline,
                    mono,
                    cx,
                )
            })
            .collect();
        crate::cell_bridge::cell_list_group(None, None, step_rows, cx)
    };

    // A Root dialog keeps all operations reachable even in a narrow detail pane.
    let add_bar = h_flex()
        .w_full()
        .px_n(space::_4)
        .py_n(space::_4)
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_n(space::_8)
        .child(
            div()
                .flex_none()
                .debug_selector(|| "pipeline-add-step-btn".into())
                .child(
                    CellButton::new("pipeline-add-step-btn")
                        .variant(CellButtonVariant::Secondary)
                        .leading(CellIcon::Plus)
                        .label(tr(lang, "pipeline.add_step"))
                        .disabled(busy)
                        .on_click({
                    let ui_state = ui_state.clone();
                    let view = el.view.clone();
                    let merge_editor = el.merge_editor.clone();
                    let mono = mono.clone();
                    move |_, window, cx| {
                        if let Err(err) = flush_active_form_if_modified(
                            &ui_state,
                            &merge_editor,
                            &view,
                            lang,
                            window,
                            cx,
                        ) {
                            ui_state.update(cx, |state, cx| {
                                state.step_error = Some(err);
                                cx.notify();
                            });
                            view.update(cx, |_, cx| cx.notify());
                            return;
                        }
                        let view = view.clone();
                        let ui_state = ui_state.clone();
                        let merge_editor = merge_editor.clone();
                        let mono = mono.clone();
                        window.open_dialog(cx, move |dialog, window, cx| {
                            dialog
                                .title(tr(lang, "pipeline.picker_title"))
                                .width(rems(36.).to_pixels(window.rem_size()))
                                .child(
                                    super::FrostedScroll::max_height(
                                        "pipeline-op-picker-scroll",
                                        px(360.),
                                        ink(c::CARD, cx),
                                        super::FrostedEdgeMode::ListRims,
                                    )
                                    .scrollbar(true)
                                    .child(render_op_picker(
                                        &view,
                                        &merge_editor,
                                        &ui_state,
                                        lang,
                                        &mono,
                                        cx,
                                    )),
                                )
                        });
                    }
                }),
            ),
        )
        .child(
            div()
                .type_style(style::LABEL.tabular())
                .text_color(cx.theme().muted_foreground)
                .child(i18n::fmt(
                    lang,
                    "pipeline.step_count",
                    &[("count", &total_steps.to_string())],
                )),
        );

    super::FrostedScroll::vertical(
        "pipeline-steps-scroll",
        ink(c::BACKGROUND, cx),
        super::FrostedEdgeMode::TopFrost,
    )
    .debug_id("pipeline-steps-view")
    .scrollbar(true)
    .px_n(space::_20)
    .py_n(space::_16)
    .gap_n(space::_12)
    .when_some(missing_banner, |col, banner| col.child(banner))
    .child(steps_card)
    .child(add_bar)
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_step_row(
    el: &PipelineEditorElement,
    ui_state: &Entity<PipelineUiState>,
    index: usize,
    total: usize,
    step: &PipelineStep,
    is_expanded: bool,
    pool_ready_for_missing: bool,
    step_error: Option<&str>,
    hairline: Hsla,
    mono: &SharedString,
    cx: &App,
) -> AnyElement {
    let lang = el.lang;
    let busy = el.loading || el.write_pending;
    let op_kind = PipelineOpKind::from_op(&step.op);
    let op_color = op_kind.pill_color(cx);
    let is_pinned = step.id == PINNED_ROUTES_STEP_ID;
    let dark = cx.theme().is_dark();
    let step_id = step.id.clone();
    let missing_node_id = match &step.op {
        PipelineOp::ProxyNode(op) => match &op.target {
            ProxyNodeTarget::NodeId(id)
                if resolve_node_id_status(id, &el.pool_nodes, pool_ready_for_missing)
                    == NodeIdRefStatus::Missing =>
            {
                Some(id.clone())
            }
            _ => None,
        },
        _ => None,
    };
    let missing_accent = if step.on_missing == OnMissing::Error {
        cx.theme().danger
    } else {
        cx.theme().warning
    };
    let summary = step_summary_with_pool(step, &el.pool_nodes, pool_ready_for_missing, lang);

    let header = div()
        .relative()
        .id(SharedString::from(format!("pipeline-step-row-{step_id}")))
        .debug_selector({
            let step_id = step_id.clone();
            move || format!("pipeline-step-row-{step_id}")
        })
        .w_full()
        .bg(if is_expanded {
            ink(c::MUTED, cx)
        } else {
            ink(c::CARD, cx)
        })
        .when(!is_expanded, |row| {
            row.hover(|style| style.bg(ink(c::ACCENT, cx)))
        })
        .when(is_expanded || missing_node_id.is_some(), |row| {
            let rail_color = if is_expanded {
                cx.theme().primary
            } else {
                missing_accent
            };
            row.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(3.))
                    .bg(rail_color),
            )
        })
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .px(px(metrics::PAGE_INSET))
                .py_n(space::_10)
                .gap_2()
                .items_center()
                .child(
                    // Clickable left info area toggles row expand/collapse.
                    h_flex()
                        .id(SharedString::from(format!(
                            "pipeline-step-toggle-{step_id}"
                        )))
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .cursor_pointer()
                        .on_click({
                            let ui_state = ui_state.clone();
                            let merge_editor = el.merge_editor.clone();
                            let view = el.view.clone();
                            let step_id = step_id.clone();
                            move |_, window, cx| {
                                if let Err(err) = flush_active_form_if_modified(
                                    &ui_state,
                                    &merge_editor,
                                    &view,
                                    lang,
                                    window,
                                    cx,
                                ) {
                                    ui_state.update(cx, |s, cx| {
                                        s.step_error = Some(err);
                                        cx.notify();
                                    });
                                    view.update(cx, |_, cx| cx.notify());
                                    return;
                                }
                                ui_state.update(cx, |state, cx| {
                                    if state.expanded_step_id.as_deref() == Some(step_id.as_str()) {
                                        state.expanded_step_id = None;
                                        state.clear_active_form();
                                    } else {
                                        state.expanded_step_id = Some(step_id.clone());
                                        state.clear_active_form();
                                    }
                                    state.step_error = None;
                                    cx.notify();
                                });
                                view.update(cx, |_, cx| cx.notify());
                            }
                        })
                        .child(
                            div()
                                .w(px(20.))
                                .flex_shrink_0()
                                .type_style(style::LABEL.tabular())
                                .text_color(cx.theme().muted_foreground)
                                .child(format!("{}.", index + 1)),
                        )
                        .child(op_pill(op_kind.as_str(), op_color, mono, dark))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_n(space::_2)
                                .child(
                                    h_flex()
                                        .min_w_0()
                                        .items_center()
                                        .gap_1p5()
                                        .child(crate::cell_bridge::fade_text(
                                            step.name.clone(),
                                            style::LABEL,
                                            false,
                                            if step.enabled {
                                                ink(c::FOREGROUND, cx)
                                            } else {
                                                ink(c::MUTED_FOREGROUND, cx)
                                            },
                                            cx,
                                        ))
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .font_family(mono.clone())
                                                .type_style(style::CAPTION)
                                                .text_color(cx.theme().muted_foreground)
                                                .child(format!("#{}", step.id)),
                                        )
                                        .when(missing_node_id.is_some(), |row| {
                                            let badge_step_id = step_id.clone();
                                            row.child(
                                                missing_node_pill(
                                                    tr(lang, "pipeline.badge.missing_node"),
                                                    missing_accent,
                                                    dark,
                                                )
                                                .debug_selector(move || {
                                                    format!(
                                                        "pipeline-step-missing-node-{badge_step_id}"
                                                    )
                                                }),
                                            )
                                        })
                                        .when(is_pinned, |row| {
                                            row.child(
                                                div()
                                                    .debug_selector(|| {
                                                        "pipeline-pinned-badge".into()
                                                    })
                                                    .child(
                                                        CellBadge::new(tr(
                                                            lang,
                                                            "pipeline.badge.pinned_routes",
                                                        ))
                                                        .variant(CellBadgeVariant::Tinted),
                                                    ),
                                            )
                                        }),
                                )
                                .child(crate::cell_bridge::fade_text(
                                    summary,
                                    style::CAPTION,
                                    false,
                                    if missing_node_id.is_some() {
                                        missing_accent
                                    } else {
                                        ink(c::MUTED_FOREGROUND, cx)
                                    },
                                    cx,
                                )),
                        ),
                )
                .child(
                    // Right row controls: optional Replace / Up / Down / Step Enable Switch / Delete / Chevron
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_1()
                        .when(!is_expanded, |controls| {
                            controls.when_some(missing_node_id.clone(), |controls, missing_id| {
                                let ui_state = ui_state.clone();
                                let merge_editor = el.merge_editor.clone();
                                let view = el.view.clone();
                                let step_clone = step.clone();
                                let step_id_click = step_id.clone();
                                let step_id_dbg = step_id.clone();
                                controls.child(
                                    Button::new(SharedString::from(format!(
                                        "pipeline-replace-node-{step_id}"
                                    )))
                                    .debug_selector(move || {
                                        format!("pipeline-step-replace-node-{step_id_dbg}")
                                    })
                                    .label(tr(lang, "pipeline.node_picker.replace_short"))
                                    .tooltip(tr(lang, "pipeline.node_picker.replace_action"))
                                    .xsmall()
                                    .h(px(24.))
                                    .px_n(space::_8)
                                    .outline()
                                    .disabled(busy)
                                    .when(!busy, |b| b.cursor_pointer())
                                    .on_click(
                                        move |_, window, cx| {
                                            if let Err(err) = flush_active_form_if_modified(
                                                &ui_state,
                                                &merge_editor,
                                                &view,
                                                lang,
                                                window,
                                                cx,
                                            ) {
                                                ui_state.update(cx, |s, cx| {
                                                    s.step_error = Some(err);
                                                    cx.notify();
                                                });
                                                view.update(cx, |_, cx| cx.notify());
                                                return;
                                            }
                                            let form =
                                                StepFormState::from_step(&step_clone, window, cx);
                                            let node_id_input = match &form.op_form {
                                                StepOpForm::ProxyNode { node_id, .. } => {
                                                    node_id.clone()
                                                }
                                                _ => return,
                                            };
                                            ui_state.update(cx, |state, cx| {
                                                state.expanded_step_id =
                                                    Some(step_id_click.clone());
                                                state.set_active_form(Some(form), &view, cx);
                                                state.step_error = None;
                                                cx.notify();
                                            });
                                            view.update(cx, |_, cx| cx.notify());
                                            open_node_picker_dialog(
                                                view.clone(),
                                                ui_state.clone(),
                                                step_id_click.clone(),
                                                node_id_input,
                                                Some(missing_id.clone()),
                                                lang,
                                                window,
                                                cx,
                                            );
                                        },
                                    ),
                                )
                            })
                        })
                        .child(
                            div()
                                .id(SharedString::from(format!("pipeline-up-wrap-{step_id}")))
                                .flex_none()
                                .debug_selector({
                                    let step_id = step_id.clone();
                                    move || format!("pipeline-step-up-{step_id}")
                                })
                                .tooltip(move |window, cx| {
                                    Tooltip::new(tr(lang, "pipeline.action.move_up"))
                                        .build(window, cx)
                                })
                                .child(
                                    CellButton::new(SharedString::from(format!(
                                        "pipeline-up-{step_id}"
                                    )))
                                    .variant(CellButtonVariant::Icon)
                                    .icon(CellIcon::ArrowUp)
                                    .icon_size(I::SM)
                                    .disabled(busy || index == 0)
                                    .on_click({
                                        let ui_state = ui_state.clone();
                                        let merge_editor = el.merge_editor.clone();
                                        let view = el.view.clone();
                                        move |_, window, cx| {
                                            if let Err(err) = flush_active_form_if_modified(
                                                &ui_state,
                                                &merge_editor,
                                                &view,
                                                lang,
                                                window,
                                                cx,
                                            ) {
                                                ui_state.update(cx, |s, cx| {
                                                    s.step_error = Some(err);
                                                    cx.notify();
                                                });
                                                view.update(cx, |_, cx| cx.notify());
                                                return;
                                            }
                                            let _ = mutate_pipeline_yaml(
                                                &merge_editor,
                                                &view,
                                                window,
                                                cx,
                                                |cfg| {
                                                    if index > 0 && index < cfg.steps.len() {
                                                        cfg.steps.swap(index - 1, index);
                                                    }
                                                    Ok(())
                                                },
                                            );
                                        }
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("pipeline-down-wrap-{step_id}")))
                                .flex_none()
                                .debug_selector({
                                    let step_id = step_id.clone();
                                    move || format!("pipeline-step-down-{step_id}")
                                })
                                .tooltip(move |window, cx| {
                                    Tooltip::new(tr(lang, "pipeline.action.move_down"))
                                        .build(window, cx)
                                })
                                .child(
                                    CellButton::new(SharedString::from(format!(
                                        "pipeline-down-{step_id}"
                                    )))
                                    .variant(CellButtonVariant::Icon)
                                    .icon(CellIcon::ArrowDown)
                                    .icon_size(I::SM)
                                    .disabled(busy || index + 1 >= total)
                                    .on_click({
                                        let ui_state = ui_state.clone();
                                        let merge_editor = el.merge_editor.clone();
                                        let view = el.view.clone();
                                        move |_, window, cx| {
                                            if let Err(err) = flush_active_form_if_modified(
                                                &ui_state,
                                                &merge_editor,
                                                &view,
                                                lang,
                                                window,
                                                cx,
                                            ) {
                                                ui_state.update(cx, |s, cx| {
                                                    s.step_error = Some(err);
                                                    cx.notify();
                                                });
                                                view.update(cx, |_, cx| cx.notify());
                                                return;
                                            }
                                            let _ = mutate_pipeline_yaml(
                                                &merge_editor,
                                                &view,
                                                window,
                                                cx,
                                                |cfg| {
                                                    if index + 1 < cfg.steps.len() {
                                                        cfg.steps.swap(index, index + 1);
                                                    }
                                                    Ok(())
                                                },
                                            );
                                        }
                                    }),
                                ),
                        )
                        .child(
                            CellSwitch::new(
                                SharedString::from(format!("pipeline-step-switch-{step_id}")),
                                step.enabled,
                            )
                            .size(CellSwitchSize::Small)
                            .disabled(busy)
                            .on_change({
                                let ui_state = ui_state.clone();
                                let merge_editor = el.merge_editor.clone();
                                let view = el.view.clone();
                                let target_id = step_id.clone();
                                move |checked, window, cx| {
                                    if let Err(err) = flush_active_form_if_modified(
                                        &ui_state,
                                        &merge_editor,
                                        &view,
                                        lang,
                                        window,
                                        cx,
                                    ) {
                                        ui_state.update(cx, |s, cx| {
                                            s.step_error = Some(err);
                                            cx.notify();
                                        });
                                        view.update(cx, |_, cx| cx.notify());
                                        return;
                                    }
                                    let _ = mutate_pipeline_yaml(
                                        &merge_editor,
                                        &view,
                                        window,
                                        cx,
                                        |cfg| {
                                            if let Some(s) =
                                                cfg.steps.iter_mut().find(|s| s.id == target_id)
                                            {
                                                s.enabled = checked;
                                            }
                                            Ok(())
                                        },
                                    );
                                }
                            }),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("pipeline-del-wrap-{step_id}")))
                                .flex_none()
                                .debug_selector({
                                    let step_id = step_id.clone();
                                    move || format!("pipeline-step-delete-{step_id}")
                                })
                                .tooltip(move |window, cx| {
                                    Tooltip::new(tr(
                                        lang,
                                        if is_pinned {
                                            "pipeline.badge.pinned_protected"
                                        } else {
                                            "pipeline.action.delete_step"
                                        },
                                    ))
                                    .build(window, cx)
                                })
                                .child(
                                    CellButton::new(SharedString::from(format!(
                                        "pipeline-del-{step_id}"
                                    )))
                                    .variant(CellButtonVariant::Icon)
                                    .icon(CellIcon::Trash)
                                    .icon_size(I::SM)
                                    .disabled(busy || is_pinned)
                                    .on_click({
                                        let ui_state = ui_state.clone();
                                        let merge_editor = el.merge_editor.clone();
                                        let view = el.view.clone();
                                        move |_, window, cx| {
                                            if step_id == PINNED_ROUTES_STEP_ID {
                                                return;
                                            }
                                            if mutate_pipeline_yaml(
                                                &merge_editor,
                                                &view,
                                                window,
                                                cx,
                                                |cfg| {
                                                    cfg.steps.retain(|s| s.id != step_id);
                                                    Ok(())
                                                },
                                            )
                                            .is_ok()
                                            {
                                                ui_state.update(cx, |state, cx| {
                                                    if state.expanded_step_id.as_deref()
                                                        == Some(step_id.as_str())
                                                    {
                                                        state.expanded_step_id = None;
                                                        state.clear_active_form();
                                                    }
                                                    state
                                                        .replaced_original_node_ids
                                                        .remove(&step_id);
                                                    state.step_error = None;
                                                    cx.notify();
                                                });
                                            }
                                        }
                                    }),
                                ),
                        )
                        .child(
                            if is_expanded {
                                CellIcon::ChevronDown
                            } else {
                                CellIcon::ChevronRight
                            }
                            .el(I::SM, ink(c::GLYPH, cx)),
                        ),
                ),
        );

    let mut wrapper = v_flex().w_full().child(header);
    if is_expanded
        && let Some(form) = ui_state.read(cx).active_form.as_ref()
        && form.original_id == step.id
    {
        wrapper = wrapper.child(render_step_form(
            el,
            ui_state,
            form,
            step.enabled,
            pool_ready_for_missing,
            step_error,
            hairline,
            mono,
            cx,
        ));
    }
    wrapper.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_step_form(
    el: &PipelineEditorElement,
    ui_state: &Entity<PipelineUiState>,
    form: &StepFormState,
    step_enabled: bool,
    pool_ready_for_missing: bool,
    step_error: Option<&str>,
    hairline: Hsla,
    mono: &SharedString,
    cx: &App,
) -> AnyElement {
    let lang = el.lang;
    let busy = el.loading || el.write_pending;
    let is_pinned = form.original_id == PINNED_ROUTES_STEP_ID;
    let step_id = form.original_id.clone();

    let common_row = h_flex()
        .w_full()
        .gap_3()
        .flex_wrap()
        .child(
            field_block(
                tr(lang, "pipeline.field.name"),
                CellInput::new(&form.name_input).disabled(busy),
                cx,
            )
            .flex_1()
            .min_w(px(160.)),
        )
        .child(
            field_block(
                tr(lang, "pipeline.field.id"),
                CellInput::new(&form.id_input).disabled(busy || is_pinned),
                cx,
            )
            .w(px(180.)),
        )
        .child(field_block(
            tr(lang, "pipeline.field.on_missing"),
            h_flex().gap_1().children(
                [
                    (OnMissing::Error, "pipeline.on_missing.error", "error"),
                    (OnMissing::Warn, "pipeline.on_missing.warn", "warn"),
                ]
                .map(|(variant, label_key, tag)| {
                    let active = form.on_missing == variant;
                    let ui_state = ui_state.clone();
                    let view = el.view.clone();
                    option_chip(
                        SharedString::from(format!("on-missing-{step_id}-{tag}")),
                        tr(lang, label_key),
                        active,
                        busy,
                        move |_, _, cx| {
                            ui_state.update(cx, |state, cx| {
                                if let Some(form) = state.active_form.as_mut() {
                                    form.on_missing = variant;
                                }
                                cx.notify();
                            });
                            view.update(cx, |_, cx| cx.notify());
                        },
                        cx,
                    )
                }),
            ),
            cx,
        ));

    let typed_fields: AnyElement = match &form.op_form {
        StepOpForm::ProxyNode {
            target_mode,
            node_id,
            proxy,
            inline_yaml,
            uri,
            alias,
            dialer,
            groups,
            position,
        } => {
            let target_selector = h_flex()
                .gap_1()
                .flex_wrap()
                .children(ProxyTargetMode::ALL.map(|mode_variant| {
                    let active = *target_mode == mode_variant;
                    let ui_state = ui_state.clone();
                    let view = el.view.clone();
                    option_chip(
                        SharedString::from(format!(
                            "proxy-target-{step_id}-{}",
                            mode_variant.label()
                        )),
                        mode_variant.label(),
                        active,
                        busy,
                        move |_, _, cx| {
                            ui_state.update(cx, |state, cx| {
                                if let Some(StepFormState {
                                    op_form: StepOpForm::ProxyNode { target_mode, .. },
                                    ..
                                }) = state.active_form.as_mut()
                                {
                                    *target_mode = mode_variant;
                                }
                                cx.notify();
                            });
                            view.update(cx, |_, cx| cx.notify());
                        },
                        cx,
                    )
                }));

            let target_input: AnyElement = match target_mode {
                ProxyTargetMode::NodeId => {
                    let current_id = node_id.read(cx).value().trim().to_owned();
                    let status =
                        resolve_node_id_status(&current_id, &el.pool_nodes, pool_ready_for_missing);
                    let initial_node_id = match &form.initial_step.op {
                        PipelineOp::ProxyNode(op) => match &op.target {
                            ProxyNodeTarget::NodeId(id) if !id.trim().is_empty() => {
                                Some(id.trim().to_owned())
                            }
                            _ => None,
                        },
                        _ => None,
                    };
                    let pending_original_id = ui_state
                        .read(cx)
                        .replaced_original_node_ids
                        .get(&step_id)
                        .cloned()
                        .or(initial_node_id)
                        .filter(|orig| !orig.is_empty() && orig != &current_id);
                    let missing_accent = if form.on_missing == OnMissing::Error {
                        cx.theme().danger
                    } else {
                        cx.theme().warning
                    };
                    let is_missing = matches!(status, NodeIdRefStatus::Missing);
                    let picker_label_key = if is_missing {
                        "pipeline.node_picker.replace_action"
                    } else {
                        "pipeline.node_picker.select_action"
                    };
                    let picker_orig_missing = if is_missing {
                        Some(current_id.clone())
                    } else {
                        pending_original_id.clone()
                    };

                    field_block(
                        tr(lang, "pipeline.field.node_id"),
                        v_flex()
                            .w_full()
                            .gap_2()
                            .child(
                                h_flex()
                                    .w_full()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .font_family(mono.clone())
                                            .child(CellInput::new(node_id).disabled(busy)),
                                    )
                                    .child(
                                        Button::new(SharedString::from(format!(
                                            "pipeline-pick-node-{step_id}"
                                        )))
                                        .debug_selector({
                                            let step_id = step_id.clone();
                                            move || format!("pipeline-pick-node-{step_id}")
                                        })
                                        .label(tr(lang, picker_label_key))
                                        .small()
                                        .h(px(28.))
                                        .outline()
                                        .disabled(busy)
                                        .when(!busy, |b| b.cursor_pointer())
                                        .on_click({
                                            let view = el.view.clone();
                                            let ui_state = ui_state.clone();
                                            let step_id = step_id.clone();
                                            let node_id_input = node_id.clone();
                                            move |_, window, cx| {
                                                open_node_picker_dialog(
                                                    view.clone(),
                                                    ui_state.clone(),
                                                    step_id.clone(),
                                                    node_id_input.clone(),
                                                    picker_orig_missing.clone(),
                                                    lang,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }),
                                    ),
                            )
                            .child(render_node_ref_card(
                                &step_id,
                                &current_id,
                                status,
                                pending_original_id.as_deref(),
                                missing_accent,
                                busy,
                                node_id,
                                ui_state,
                                &el.view,
                                hairline,
                                mono,
                                lang,
                                cx,
                            )),
                        cx,
                    )
                    .w_full()
                    .into_any_element()
                }
                ProxyTargetMode::Proxy => field_block(
                    tr(lang, "pipeline.field.proxy_name"),
                    CellInput::new(proxy).disabled(busy),
                    cx,
                )
                .w_full()
                .into_any_element(),
                ProxyTargetMode::Inline => field_block(
                    tr(lang, "pipeline.field.inline_yaml"),
                    div()
                        .w_full()
                        .h(px(120.))
                        .font_family(mono.clone())
                        .type_style(style::LABEL)
                        .overflow_hidden()
                        .child(
                            Editor::new(inline_yaml)
                                .bordered(false)
                                .readonly(busy)
                                .h_full(),
                        )
                        .squircle_look(
                            radius::CARD,
                            Look::new()
                                .fill(ink(c::CARD, cx))
                                .border(line::HAIRLINE, ink(c::HAIRLINE_SUBTLE, cx))
                                .clip(),
                        ),
                    cx,
                )
                .w_full()
                .into_any_element(),
                ProxyTargetMode::Uri => field_block(
                    tr(lang, "pipeline.field.proxy_uri"),
                    CellInput::new(uri).disabled(busy),
                    cx,
                )
                .w_full()
                .into_any_element(),
            };

            let position_selector = h_flex().gap_1().children(
                [
                    (
                        RulePosition::Prepend,
                        "pipeline.position.prepend",
                        "prepend",
                    ),
                    (RulePosition::Append, "pipeline.position.append", "append"),
                ]
                .map(|(pos, label_key, tag)| {
                    let active = *position == pos;
                    let ui_state = ui_state.clone();
                    let view = el.view.clone();
                    option_chip(
                        SharedString::from(format!("proxy-pos-{step_id}-{tag}")),
                        tr(lang, label_key),
                        active,
                        busy,
                        move |_, _, cx| {
                            ui_state.update(cx, |state, cx| {
                                if let Some(StepFormState {
                                    op_form: StepOpForm::ProxyNode { position, .. },
                                    ..
                                }) = state.active_form.as_mut()
                                {
                                    *position = pos;
                                }
                                cx.notify();
                            });
                            view.update(cx, |_, cx| cx.notify());
                        },
                        cx,
                    )
                }),
            );

            v_flex()
                .w_full()
                .gap_2p5()
                .child(field_block(
                    tr(lang, "pipeline.field.target_mode"),
                    target_selector,
                    cx,
                ))
                .child(target_input)
                .child(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .flex_wrap()
                        .child(
                            field_block(
                                tr(lang, "pipeline.field.alias"),
                                CellInput::new(alias).disabled(busy),
                                cx,
                            )
                            .flex_1()
                            .min_w(px(140.)),
                        )
                        .child(
                            field_block(
                                tr(lang, "pipeline.field.dialer"),
                                CellInput::new(dialer).disabled(busy),
                                cx,
                            )
                            .flex_1()
                            .min_w(px(140.)),
                        )
                        .child(field_block(
                            tr(lang, "pipeline.field.position"),
                            position_selector,
                            cx,
                        )),
                )
                .child(
                    field_block(
                        tr(lang, "pipeline.field.groups"),
                        Textarea::new(groups).readonly(busy).h(px(62.)),
                        cx,
                    )
                    .w_full(),
                )
                .into_any_element()
        }
        StepOpForm::ChainProvider {
            provider,
            dialer,
            override_expr,
        } => v_flex()
            .w_full()
            .gap_2p5()
            .child(
                h_flex()
                    .w_full()
                    .gap_3()
                    .flex_wrap()
                    .child(
                        field_block(
                            tr(lang, "pipeline.field.provider"),
                            CellInput::new(provider).disabled(busy),
                            cx,
                        )
                        .flex_1()
                        .min_w(px(160.)),
                    )
                    .child(
                        field_block(
                            tr(lang, "pipeline.field.dialer"),
                            CellInput::new(dialer).disabled(busy),
                            cx,
                        )
                        .flex_1()
                        .min_w(px(160.)),
                    ),
            )
            .child(
                field_block(
                    tr(lang, "pipeline.field.override_expr"),
                    div()
                        .w_full()
                        .font_family(mono.clone())
                        .child(CellInput::new(override_expr).disabled(busy)),
                    cx,
                )
                .w_full(),
            )
            .into_any_element(),
        StepOpForm::UpsertGroup {
            group,
            group_type,
            proxies,
            use_providers,
            include_regex,
            exclude_regex,
            url,
            interval,
        } => {
            let mut group_types = vec![
                ProxyGroupType::Select,
                ProxyGroupType::UrlTest,
                ProxyGroupType::Fallback,
                ProxyGroupType::LoadBalance,
            ];
            if !group_types.contains(group_type) {
                group_types.push(*group_type);
            }
            let type_selector = h_flex()
                .gap_1()
                .flex_wrap()
                .children(group_types.into_iter().map(|gt| {
                    let active = *group_type == gt;
                    let ui_state = ui_state.clone();
                    let view = el.view.clone();
                    option_chip(
                        SharedString::from(format!("group-type-{step_id}-{}", gt.as_str())),
                        gt.as_str(),
                        active,
                        busy,
                        move |_, _, cx| {
                            ui_state.update(cx, |state, cx| {
                                if let Some(StepFormState {
                                    op_form: StepOpForm::UpsertGroup { group_type, .. },
                                    ..
                                }) = state.active_form.as_mut()
                                {
                                    *group_type = gt;
                                }
                                cx.notify();
                            });
                            view.update(cx, |_, cx| cx.notify());
                        },
                        cx,
                    )
                }));

            v_flex()
                .w_full()
                .gap_2p5()
                .child(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .flex_wrap()
                        .child(
                            field_block(
                                tr(lang, "pipeline.field.group"),
                                CellInput::new(group).disabled(busy),
                                cx,
                            )
                            .flex_1()
                            .min_w(px(160.)),
                        )
                        .child(field_block(
                            tr(lang, "pipeline.field.group_type"),
                            type_selector,
                            cx,
                        )),
                )
                .child(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .flex_wrap()
                        .child(
                            field_block(
                                tr(lang, "pipeline.field.proxies"),
                                Textarea::new(proxies).readonly(busy).h(px(64.)),
                                cx,
                            )
                            .flex_1()
                            .min_w(px(180.)),
                        )
                        .child(
                            field_block(
                                tr(lang, "pipeline.field.use_providers"),
                                Textarea::new(use_providers).readonly(busy).h(px(64.)),
                                cx,
                            )
                            .flex_1()
                            .min_w(px(180.)),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .flex_wrap()
                        .child(
                            field_block(
                                tr(lang, "pipeline.field.include_regex"),
                                CellInput::new(include_regex).disabled(busy),
                                cx,
                            )
                            .flex_1()
                            .min_w(px(160.)),
                        )
                        .child(
                            field_block(
                                tr(lang, "pipeline.field.exclude_regex"),
                                CellInput::new(exclude_regex).disabled(busy),
                                cx,
                            )
                            .flex_1()
                            .min_w(px(160.)),
                        ),
                )
                .when(group_type.supports_health_check(), |col| {
                    col.child(
                        h_flex()
                            .w_full()
                            .gap_3()
                            .flex_wrap()
                            .child(
                                field_block(
                                    tr(lang, "pipeline.field.health_url"),
                                    CellInput::new(url).disabled(busy),
                                    cx,
                                )
                                .flex_1()
                                .min_w(px(200.)),
                            )
                            .child(
                                field_block(
                                    tr(lang, "pipeline.field.health_interval"),
                                    CellInput::new(interval).disabled(busy),
                                    cx,
                                )
                                .w(px(140.)),
                            ),
                    )
                })
                .into_any_element()
        }
        StepOpForm::FilterGroup {
            group,
            include_regex,
            exclude_regex,
            add,
            remove,
        } => v_flex()
            .w_full()
            .gap_2p5()
            .child(
                field_block(
                    tr(lang, "pipeline.field.group"),
                    CellInput::new(group).disabled(busy),
                    cx,
                )
                .w_full(),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_3()
                    .flex_wrap()
                    .child(
                        field_block(
                            tr(lang, "pipeline.field.include_regex"),
                            CellInput::new(include_regex).disabled(busy),
                            cx,
                        )
                        .flex_1()
                        .min_w(px(160.)),
                    )
                    .child(
                        field_block(
                            tr(lang, "pipeline.field.exclude_regex"),
                            CellInput::new(exclude_regex).disabled(busy),
                            cx,
                        )
                        .flex_1()
                        .min_w(px(160.)),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_3()
                    .flex_wrap()
                    .child(
                        field_block(
                            tr(lang, "pipeline.field.add_members"),
                            Textarea::new(add).readonly(busy).h(px(62.)),
                            cx,
                        )
                        .flex_1()
                        .min_w(px(180.)),
                    )
                    .child(
                        field_block(
                            tr(lang, "pipeline.field.remove_members"),
                            Textarea::new(remove).readonly(busy).h(px(62.)),
                            cx,
                        )
                        .flex_1()
                        .min_w(px(180.)),
                    ),
            )
            .into_any_element(),
        StepOpForm::PrependRules { rules } | StepOpForm::AppendRules { rules } => field_block(
            tr(lang, "pipeline.field.rules_lines"),
            Textarea::new(rules)
                .font_family(mono.clone())
                .readonly(busy)
                .h(px(108.)),
            cx,
        )
        .w_full()
        .into_any_element(),
        StepOpForm::RemoveRules {
            rules,
            contains,
            allow_remove_match,
        } => v_flex()
            .w_full()
            .gap_2p5()
            .child(
                h_flex()
                    .w_full()
                    .gap_3()
                    .flex_wrap()
                    .child(
                        field_block(
                            tr(lang, "pipeline.field.exact_rules"),
                            Textarea::new(rules)
                                .font_family(mono.clone())
                                .readonly(busy)
                                .h(px(88.)),
                            cx,
                        )
                        .flex_1()
                        .min_w(px(180.)),
                    )
                    .child(
                        field_block(
                            tr(lang, "pipeline.field.contains_lines"),
                            Textarea::new(contains)
                                .font_family(mono.clone())
                                .readonly(busy)
                                .h(px(88.)),
                            cx,
                        )
                        .flex_1()
                        .min_w(px(180.)),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_n(space::_8)
                    .child(
                        CellSwitch::new(
                            SharedString::from(format!("allow-rm-match-{step_id}")),
                            *allow_remove_match,
                        )
                        .size(CellSwitchSize::Small)
                        .disabled(busy)
                        .on_change({
                            let ui_state = ui_state.clone();
                            let view = el.view.clone();
                            move |checked, _, cx| {
                                ui_state.update(cx, |state, cx| {
                                    if let Some(StepFormState {
                                        op_form:
                                            StepOpForm::RemoveRules {
                                                allow_remove_match, ..
                                            },
                                        ..
                                    }) = state.active_form.as_mut()
                                    {
                                        *allow_remove_match = checked;
                                    }
                                    cx.notify();
                                });
                                view.update(cx, |_, cx| cx.notify());
                            }
                        }),
                    )
                    .child(
                        div()
                            .type_style(style::LABEL)
                            .fg(cx)
                            .child(tr(lang, "pipeline.field.allow_remove_match")),
                    ),
            )
            .into_any_element(),
        StepOpForm::RawYaml { yaml } => v_flex()
            .w_full()
            .gap_n(space::_6)
            .child(
                div()
                    .type_style(style::CAPTION)
                    .muted_fg(cx)
                    .child(tr(lang, "pipeline.field.raw_yaml_hint")),
            )
            .child(
                div()
                    .w_full()
                    .h(px(164.))
                    .mono()
                    .type_style(style::LABEL)
                    .overflow_hidden()
                    .child(Editor::new(yaml).bordered(false).readonly(busy).h_full())
                    .squircle_look(
                        radius::CARD,
                        Look::new()
                            .fill(ink(c::CARD, cx))
                            .border(line::HAIRLINE, ink(c::HAIRLINE_SUBTLE, cx))
                            .clip(),
                    ),
            )
            .into_any_element(),
        StepOpForm::Js { mode, code, file } => {
            let mode_selector = h_flex().gap_1().children(
                [
                    (JsSourceMode::Code, "pipeline.js_mode.code", "code"),
                    (JsSourceMode::File, "pipeline.js_mode.file", "file"),
                ]
                .map(|(m, label_key, tag)| {
                    let active = *mode == m;
                    let ui_state = ui_state.clone();
                    let view = el.view.clone();
                    option_chip(
                        SharedString::from(format!("js-mode-{step_id}-{tag}")),
                        tr(lang, label_key),
                        active,
                        busy,
                        move |_, _, cx| {
                            ui_state.update(cx, |state, cx| {
                                if let Some(StepFormState {
                                    op_form: StepOpForm::Js { mode, .. },
                                    ..
                                }) = state.active_form.as_mut()
                                {
                                    *mode = m;
                                }
                                cx.notify();
                            });
                            view.update(cx, |_, cx| cx.notify());
                        },
                        cx,
                    )
                }),
            );
            v_flex()
                .w_full()
                .gap_2p5()
                .child(field_block(
                    tr(lang, "pipeline.field.js_mode"),
                    mode_selector,
                    cx,
                ))
                .child(match mode {
                    JsSourceMode::Code => field_block(
                        tr(lang, "pipeline.field.js_code"),
                        div()
                            .w_full()
                            .h(px(164.))
                            .mono()
                            .type_style(style::LABEL)
                            .overflow_hidden()
                            .child(Editor::new(code).bordered(false).readonly(busy).h_full())
                            .squircle_look(
                                radius::CARD,
                                Look::new()
                                    .fill(ink(c::CARD, cx))
                                    .border(line::HAIRLINE, ink(c::HAIRLINE_SUBTLE, cx))
                                    .clip(),
                            ),
                        cx,
                    )
                    .w_full()
                    .into_any_element(),
                    JsSourceMode::File => field_block(
                        tr(lang, "pipeline.field.js_file"),
                        div()
                            .w_full()
                            .font_family(mono.clone())
                            .child(CellInput::new(file).disabled(busy)),
                        cx,
                    )
                    .w_full()
                    .into_any_element(),
                })
                .into_any_element()
        }
    };

    let form_footer = h_flex()
        .w_full()
        .items_center()
        .justify_end()
        .gap_2()
        .child(
            Button::new(SharedString::from(format!("pipeline-collapse-{step_id}")))
                .label(tr(lang, "pipeline.action.collapse"))
                .small()
                .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                .ghost()
                .cursor_pointer()
                .on_click({
                    let ui_state = ui_state.clone();
                    let merge_editor = el.merge_editor.clone();
                    let view = el.view.clone();
                    let step_id = step_id.clone();
                    move |_, _, cx| {
                        let yaml_node_id =
                            crate::config::parse_merge_yaml(&merge_editor.read(cx).value())
                                .ok()
                                .and_then(|cfg| {
                                    cfg.steps
                                        .into_iter()
                                        .find(|s| s.id == step_id)
                                        .and_then(|s| match s.op {
                                            PipelineOp::ProxyNode(ProxyNodeOp {
                                                target: ProxyNodeTarget::NodeId(id),
                                                ..
                                            }) => Some(id),
                                            _ => None,
                                        })
                                });
                        ui_state.update(cx, |state, cx| {
                            if let Some(current_yaml_id) = yaml_node_id.as_deref()
                                && state
                                    .replaced_original_node_ids
                                    .get(&step_id)
                                    .is_some_and(|orig| orig == current_yaml_id.trim())
                            {
                                state.replaced_original_node_ids.remove(&step_id);
                            }
                            state.expanded_step_id = None;
                            state.clear_active_form();
                            state.step_error = None;
                            cx.notify();
                        });
                        view.update(cx, |_, cx| cx.notify());
                    }
                }),
        )
        .child(
            Button::new(SharedString::from(format!("pipeline-apply-{step_id}")))
                .debug_selector(move || format!("pipeline-step-apply-{step_id}"))
                .label(tr(lang, "pipeline.action.apply_step"))
                .small()
                .h(px(metrics::TOOLBAR_CONTROL_HEIGHT))
                .primary()
                .disabled(busy)
                .when(!busy, |b| b.cursor_pointer())
                .on_click({
                    let ui_state = ui_state.clone();
                    let merge_editor = el.merge_editor.clone();
                    let view = el.view.clone();
                    move |_, window, cx| {
                        let built = {
                            let state = ui_state.read(cx);
                            state.active_form.as_ref().map(|f| {
                                (f.original_id.clone(), f.build_step(step_enabled, lang, cx))
                            })
                        };
                        let Some((original_id, result)) = built else {
                            return;
                        };
                        match result {
                            Ok(next_step) => {
                                let next_id = next_step.id.clone();
                                match mutate_pipeline_yaml(
                                    &merge_editor,
                                    &view,
                                    window,
                                    cx,
                                    |cfg| {
                                        if let Some(existing) =
                                            cfg.steps.iter_mut().find(|s| s.id == original_id)
                                        {
                                            *existing = next_step.clone();
                                        }
                                        Ok(())
                                    },
                                ) {
                                    Ok(()) => {
                                        ui_state.update(cx, |state, cx| {
                                            state.step_error = None;
                                            state.expanded_step_id = Some(next_id);
                                            state.sync_replaced_original_after_apply(
                                                &original_id,
                                                &next_step,
                                            );
                                            if let Some(form) = state.active_form.as_mut() {
                                                form.original_id = next_step.id.clone();
                                                form.initial_step = next_step;
                                            }
                                            cx.notify();
                                        });
                                        view.update(cx, |_, cx| cx.notify());
                                    }
                                    Err(err) => {
                                        ui_state.update(cx, |state, cx| {
                                            state.step_error = Some(err);
                                            cx.notify();
                                        });
                                        view.update(cx, |_, cx| cx.notify());
                                    }
                                }
                            }
                            Err(err) => {
                                ui_state.update(cx, |state, cx| {
                                    state.step_error = Some(err);
                                    cx.notify();
                                });
                                view.update(cx, |_, cx| cx.notify());
                            }
                        }
                    }
                }),
        );

    div()
        .relative()
        .debug_selector({
            let step_id = form.original_id.clone();
            move || format!("pipeline-step-editor-{step_id}")
        })
        .w_full()
        .bg(ink(c::MUTED, cx))
        .border_t_1()
        .border_color(ink(c::HAIRLINE_SUBTLE, cx))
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
            v_flex()
                .w_full()
                .min_w_0()
                .px(px(metrics::PAGE_INSET))
                .py_n(space::_12)
                .gap_3()
                .child(common_row)
                .child(typed_fields)
                .when_some(step_error, |col, err| {
                    col.child(
                        div()
                            .debug_selector(|| "pipeline-step-error".into())
                            .type_style(style::NOTE)
                            .text_color(cx.theme().danger)
                            .child(err.to_owned()),
                    )
                })
                .child(form_footer),
        )
        .into_any_element()
}

fn render_op_picker(
    view: &Entity<MainView>,
    merge_editor: &Entity<EditorState>,
    ui_state: &Entity<PipelineUiState>,
    lang: Lang,
    mono: &SharedString,
    cx: &App,
) -> AnyElement {
    let dark = cx.theme().is_dark();
    let op_rows: Vec<AnyElement> = PipelineOpKind::ALL
        .into_iter()
        .map(|op_kind| {
            let color = op_kind.pill_color(cx);
            let ui_state = ui_state.clone();
            let merge_editor = merge_editor.clone();
            let view = view.clone();
            h_flex()
                .id(SharedString::from(format!(
                    "pipeline-pick-op-{}",
                    op_kind.as_str()
                )))
                .debug_selector(move || format!("pipeline-pick-op-{}", op_kind.as_str()))
                .w_full()
                .px_n(space::_20)
                .py_n(space::_12)
                .gap_n(space::_10)
                .items_center()
                .cursor_pointer()
                .hover(|style| style.bg(ink(c::ACCENT, cx)))
                .on_click(move |_, window, cx| {
                    let mut inserted_id = None;
                    let result = mutate_pipeline_yaml(&merge_editor, &view, window, cx, |cfg| {
                        let new_step = default_step_for_op(&cfg.steps, op_kind, lang);
                        inserted_id = Some(new_step.id.clone());
                        cfg.steps.push(new_step);
                        Ok(())
                    });
                    window.close_dialog(cx);
                    match result {
                        Ok(()) => {
                            ui_state.update(cx, |state, cx| {
                                state.expanded_step_id = inserted_id;
                                state.clear_active_form();
                                state.step_error = None;
                                cx.notify();
                            });
                            view.update(cx, |_, cx| cx.notify());
                        }
                        Err(err) => {
                            ui_state.update(cx, |state, cx| {
                                state.step_error = Some(err);
                                cx.notify();
                            });
                            view.update(cx, |_, cx| cx.notify());
                        }
                    }
                })
                .child(op_pill(op_kind.as_str(), color, mono, dark))
                .child(
                    div()
                        .flex_shrink_0()
                        .type_style(style::LABEL)
                        .text_color(cx.theme().foreground)
                        .child(tr(lang, op_kind.title_key())),
                )
                .child(
                    crate::cell_bridge::fade_text(
                        tr(lang, op_kind.desc_key()),
                        style::LABEL,
                        false,
                        ink(c::MUTED_FOREGROUND, cx),
                        cx,
                    )
                    .flex_1(),
                )
                .into_any_element()
        })
        .collect();

    div()
        .debug_selector(|| "pipeline-op-picker".into())
        .w_full()
        .child(crate::cell_bridge::cell_list_group(None, None, op_rows, cx))
        .into_any_element()
}

fn op_pill(label: &'static str, color: Hsla, mono: &SharedString, dark: bool) -> Div {
    div()
        .flex_shrink_0()
        .px_n(space::_6)
        .py_n(space::_2)
        .rounded(px(4.))
        .bg(color.opacity(if dark { 0.18 } else { 0.11 }))
        .border_1()
        .border_color(color.opacity(if dark { 0.38 } else { 0.28 }))
        .font_family(mono.clone())
        .type_style(style::CAPTION)
        .text_color(color)
        .child(label)
}

fn missing_node_pill(label: &'static str, color: Hsla, dark: bool) -> Div {
    h_flex()
        .flex_shrink_0()
        .items_center()
        .gap_n(space::_4)
        .px_n(space::_6)
        .py_n(space::_2)
        .rounded(px(4.))
        .bg(color.opacity(if dark { 0.18 } else { 0.11 }))
        .border_1()
        .border_color(color.opacity(if dark { 0.4 } else { 0.3 }))
        .type_style(style::CAPTION)
        .text_color(color)
        .child(CellIcon::TriangleAlert.el(11., color))
        .child(label)
}

#[allow(clippy::too_many_arguments)]
fn render_node_ref_card(
    step_id: &str,
    current_id: &str,
    status: NodeIdRefStatus<'_>,
    pending_original_id: Option<&str>,
    missing_accent: Hsla,
    busy: bool,
    node_id_input: &Entity<InputState>,
    ui_state: &Entity<PipelineUiState>,
    view: &Entity<MainView>,
    hairline: Hsla,
    mono: &SharedString,
    lang: Lang,
    cx: &App,
) -> AnyElement {
    let dark = cx.theme().is_dark();
    let step_id_owned = step_id.to_owned();

    let pending_replace_row = pending_original_id.map(|orig_id| {
        let orig_owned = orig_id.to_owned();
        let restore_id = orig_owned.clone();
        let restore_step = step_id_owned.clone();
        let restore_btn_dbg = step_id_owned.clone();
        let node_id_input = node_id_input.clone();
        let ui_state = ui_state.clone();
        let view = view.clone();
        h_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .justify_between()
            .gap_2()
            .pt_n(space::_6)
            .mt_n(space::_6)
            .border_t_1()
            .border_color(hairline.opacity(0.75))
            .child(
                crate::cell_bridge::fade_text_tail(
                    i18n::fmt(
                        lang,
                        "pipeline.node_ref.pending_replace",
                        &[("id", &orig_owned)],
                    ),
                    style::CAPTION,
                    true,
                    ink(c::MUTED_FOREGROUND, cx),
                    cx,
                )
                .flex_1(),
            )
            .child(
                Button::new(SharedString::from(format!(
                    "pipeline-restore-node-{step_id_owned}"
                )))
                .debug_selector(move || format!("pipeline-restore-node-{restore_btn_dbg}"))
                .label(tr(lang, "pipeline.node_ref.restore"))
                .xsmall()
                .h(px(22.))
                .px_n(space::_6)
                .ghost()
                .disabled(busy)
                .when(!busy, |b| b.cursor_pointer())
                .on_click(move |_, window, cx| {
                    ui_state.update(cx, |state, cx| {
                        state.replaced_original_node_ids.remove(&restore_step);
                        state.step_error = None;
                        cx.notify();
                    });
                    node_id_input.update(cx, |input, cx| {
                        input.set_value(restore_id.clone(), window, cx);
                    });
                    view.update(cx, |_, cx| cx.notify());
                }),
            )
    });

    match status {
        NodeIdRefStatus::Missing => {
            let missing_dbg = step_id_owned.clone();
            div()
                .relative()
                .debug_selector(move || format!("pipeline-missing-node-card-{missing_dbg}"))
                .w_full()
                .squircle_look(
                    radius::CONTROL,
                    Look::new()
                        .fill(ink(c::CARD, cx))
                        .border(
                            line::HAIRLINE,
                            missing_accent.opacity(if dark { 0.42 } else { 0.32 }),
                        )
                        .clip(),
                )
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(3.))
                        .bg(missing_accent),
                )
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .px_3()
                        .py_2()
                        .gap_1()
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .gap_1p5()
                                .child(CellIcon::TriangleAlert.el(13., missing_accent))
                                .child(
                                    div()
                                        .type_style(style::LABEL)
                                        .text_color(missing_accent)
                                        .child(tr(lang, "pipeline.node_ref.missing_title")),
                                ),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .type_style(style::CAPTION)
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!(
                                            "{}:",
                                            tr(lang, "pipeline.node_ref.original_id")
                                        )),
                                )
                                .child(
                                    div()
                                        .debug_selector(move || {
                                            format!("pipeline-missing-node-id-{step_id_owned}")
                                        })
                                        .min_w_0()
                                        .px_n(space::_6)
                                        .py_n(space::_2)
                                        .rounded(px(4.))
                                        .bg(missing_accent.opacity(if dark { 0.16 } else { 0.1 }))
                                        .child(crate::cell_bridge::fade_text_tail(
                                            current_id.to_owned(),
                                            style::CAPTION,
                                            true,
                                            missing_accent,
                                            cx,
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .type_style(style::CAPTION)
                                .text_color(cx.theme().muted_foreground)
                                .child(tr(lang, "pipeline.node_ref.missing_desc")),
                        )
                        .when_some(pending_replace_row, |col, row| col.child(row)),
                )
                .into_any_element()
        }
        NodeIdRefStatus::Resolved(node) => {
            let proto = node.protocol.trim().to_ascii_uppercase();
            v_flex()
                .debug_selector(move || format!("pipeline-resolved-node-card-{step_id_owned}"))
                .w_full()
                .min_w_0()
                .px_n(space::_14)
                .py_n(space::_10)
                .gap_n(space::_4)
                .squircle_look(
                    radius::CONTROL,
                    Look::new()
                        .fill(ink(c::CARD, cx))
                        .border(line::HAIRLINE, ink(c::HAIRLINE_SUBTLE, cx))
                        .clip(),
                )
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .gap_1p5()
                        .child(crate::cell_bridge::fade_text(
                            node.name.clone(),
                            style::LABEL,
                            false,
                            ink(c::FOREGROUND, cx),
                            cx,
                        ))
                        .when(!proto.is_empty(), |row| {
                            row.child(CellBadge::new(proto).variant(CellBadgeVariant::Secondary))
                        })
                        .when(node.hidden, |row| {
                            row.child(
                                CellBadge::new(tr(lang, "pipeline.node_picker.hidden"))
                                    .variant(CellBadgeVariant::Secondary),
                            )
                        }),
                )
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .gap_1p5()
                        .type_style(style::CAPTION)
                        .text_color(cx.theme().muted_foreground)
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_family(mono.clone())
                                .child(format!(
                                    "{}: {}",
                                    tr(lang, "pipeline.node_ref.field_id"),
                                    node.node_id
                                )),
                        )
                        .child(div().flex_shrink_0().child("·"))
                        .child(crate::cell_bridge::fade_text(
                            format!(
                                "{}: {}",
                                tr(lang, "pipeline.node_ref.field_source"),
                                node.source_label
                            ),
                            style::CAPTION,
                            false,
                            ink(c::MUTED_FOREGROUND, cx),
                            cx,
                        )),
                )
                .when_some(pending_replace_row, |col, row| col.child(row))
                .into_any_element()
        }
        NodeIdRefStatus::Loading => v_flex()
            .w_full()
            .min_w_0()
            .px_n(space::_14)
            .py_n(space::_10)
            .gap_n(space::_4)
            .squircle_look(
                radius::CONTROL,
                Look::new()
                    .fill(ink(c::CARD, cx))
                    .border(line::HAIRLINE, ink(c::HAIRLINE_SUBTLE, cx))
                    .clip(),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap_1p5()
                    .type_style(style::CAPTION)
                    .text_color(cx.theme().muted_foreground)
                    .child(tr(lang, "pipeline.node_ref.loading"))
                    .child(crate::cell_bridge::fade_text_tail(
                        current_id.to_owned(),
                        style::CAPTION,
                        true,
                        ink(c::MUTED_FOREGROUND, cx),
                        cx,
                    )),
            )
            .when_some(pending_replace_row, |col, row| col.child(row))
            .into_any_element(),
        NodeIdRefStatus::Empty => v_flex()
            .w_full()
            .min_w_0()
            .gap_1()
            .child(
                div()
                    .type_style(style::CAPTION)
                    .text_color(cx.theme().muted_foreground)
                    .child(tr(lang, "pipeline.node_ref.empty_hint")),
            )
            .when_some(pending_replace_row, |col, row| col.child(row))
            .into_any_element(),
    }
}

#[allow(clippy::too_many_arguments)]
fn open_node_picker_dialog(
    view: Entity<MainView>,
    ui_state: Entity<PipelineUiState>,
    step_id: String,
    node_id_input: Entity<InputState>,
    original_missing_id: Option<String>,
    lang: Lang,
    window: &mut Window,
    cx: &mut App,
) {
    let needs_refresh = {
        let v = view.read(cx);
        let u = ui_state.read(cx);
        !v.state.nodes_loading
            && (u.nodes_sync == NodesSyncState::Idle || v.state.nodes_hidden_filtered_count > 0)
    };
    if needs_refresh {
        dispatch_full_node_pool_list(&view, &ui_state, cx);
    }

    let search_input = cx.new(|cx| {
        InputState::new(window, cx).placeholder(tr(lang, "pipeline.node_picker.search_placeholder"))
    });
    let source_filter = cx.new(|_| NodePickerSourceFilter::All);
    let observation = Rc::new(view.update(cx, |_, cx| {
        (
            cx.subscribe(&search_input, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.observe(&source_filter, |_, _, cx| cx.notify()),
        )
    }));
    let initial_focus = Cell::new(true);

    window.open_dialog(cx, move |dialog, window, cx| {
        let _observation = &observation;
        if initial_focus.replace(false) {
            search_input.focus_handle(cx).focus(window, cx);
        }

        let mono = cx.theme().mono_font_family.clone();
        let dark = cx.theme().is_dark();
        let query = search_input.read(cx).value().trim().to_lowercase();
        let active_filter = *source_filter.read(cx);
        let current_id = node_id_input.read(cx).value().trim().to_owned();
        let (pool_nodes, nodes_loading) = {
            let v = view.read(cx);
            (pipeline_pool(v, lang), v.state.nodes_loading)
        };
        let filtered: Vec<_> = pool_nodes
            .nodes
            .iter()
            .filter(|node| {
                active_filter.matches(&node.origin) && matches_pool_node_query(node, &query)
            })
            .collect();

        let title_key = if original_missing_id.is_some() {
            "pipeline.node_picker.title_replace"
        } else {
            "pipeline.node_picker.title"
        };

        let filter_bar = h_flex()
            .w_full()
            .gap_2()
            .items_center()
            .flex_wrap()
            .child(
                div()
                    .debug_selector(|| "pipeline-node-picker-search".into())
                    .flex_1()
                    .min_w(px(180.))
                    .child(CellSearchField::new(&search_input)),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_1()
                    .children(NodePickerSourceFilter::ALL.map(|variant| {
                        let active = active_filter == variant;
                        let source_filter = source_filter.clone();
                        option_chip(
                            SharedString::from(format!(
                                "pipeline-node-picker-filter-{}",
                                variant.tag()
                            )),
                            tr(lang, variant.label_key()),
                            active,
                            false,
                            move |_, _, cx| {
                                source_filter.update(cx, |f, cx| {
                                    *f = variant;
                                    cx.notify();
                                });
                            },
                            cx,
                        )
                    })),
            )
            .child(
                div()
                    .id("pipeline-node-picker-refresh-wrap")
                    .flex_none()
                    .debug_selector(|| "pipeline-node-picker-refresh".into())
                    .tooltip(move |window, cx| {
                        Tooltip::new(tr(lang, "pipeline.node_picker.refresh")).build(window, cx)
                    })
                    .child(
                        CellButton::new("pipeline-node-picker-refresh")
                            .variant(CellButtonVariant::Icon)
                            .icon(CellIcon::RotateCw)
                            .icon_size(I::SM)
                            .disabled(nodes_loading)
                            .on_click({
                                let view = view.clone();
                                let ui_state = ui_state.clone();
                                move |_, _, cx| {
                                    dispatch_full_node_pool_list(&view, &ui_state, cx);
                                }
                            }),
                    ),
            );

        let list_content: AnyElement = if nodes_loading && pool_nodes.nodes.is_empty() {
            div()
                .px_3()
                .py_n(space::_24)
                .type_style(style::NOTE)
                .text_color(cx.theme().muted_foreground)
                .child(tr(lang, "pipeline.node_picker.loading"))
                .into_any_element()
        } else if pool_nodes.nodes.is_empty() {
            div()
                .px_3()
                .py_n(space::_24)
                .type_style(style::NOTE)
                .text_color(cx.theme().muted_foreground)
                .child(tr(lang, "pipeline.node_picker.empty"))
                .into_any_element()
        } else if filtered.is_empty() {
            div()
                .px_3()
                .py_n(space::_24)
                .type_style(style::NOTE)
                .text_color(cx.theme().muted_foreground)
                .child(tr(lang, "pipeline.node_picker.empty_search"))
                .into_any_element()
        } else {
            let mut rows = v_flex().w_full();
            for (ix, opt) in filtered.into_iter().enumerate() {
                if ix > 0 {
                    rows = rows.child(crate::cell_bridge::cell_list_divider(cx));
                }
                let is_current = !current_id.is_empty() && opt.node_id == current_id;
                let opt_id = opt.node_id.clone();
                let opt_id_dbg = opt_id.clone();
                let opt_id_click = opt_id.clone();
                let proto = opt.protocol.trim().to_ascii_uppercase();
                let node_id_input = node_id_input.clone();
                let ui_state = ui_state.clone();
                let view = view.clone();
                let step_id = step_id.clone();
                let orig_missing = original_missing_id.clone();
                let prev_id = current_id.clone();

                rows = rows.child(
                    h_flex()
                        .id(SharedString::from(format!(
                            "pipeline-pick-node-opt-{opt_id}"
                        )))
                        .debug_selector(move || format!("pipeline-pick-node-opt-{opt_id_dbg}"))
                        .w_full()
                        .px_n(space::_20)
                        .py_n(space::_12)
                        .gap_n(space::_10)
                        .items_center()
                        .justify_between()
                        .when(is_current, |row| row.bg(ink(c::SIDEBAR_SELECTED, cx)))
                        .cursor_pointer()
                        .hover(|style| style.bg(ink(c::ACCENT, cx)))
                        .on_click(move |_, window, cx| {
                            let baseline_id = orig_missing
                                .clone()
                                .filter(|id| !id.trim().is_empty())
                                .or_else(|| (!prev_id.is_empty()).then(|| prev_id.clone()));
                            ui_state.update(cx, |state, cx| {
                                if let Some(orig) = baseline_id {
                                    if orig != opt_id_click {
                                        state
                                            .replaced_original_node_ids
                                            .entry(step_id.clone())
                                            .or_insert(orig);
                                    } else {
                                        state.replaced_original_node_ids.remove(&step_id);
                                    }
                                }
                                state.step_error = None;
                                cx.notify();
                            });
                            node_id_input.update(cx, |input, cx| {
                                input.set_value(opt_id_click.clone(), window, cx);
                            });
                            window.close_dialog(cx);
                            view.update(cx, |_, cx| cx.notify());
                        })
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_n(space::_2)
                                .child(
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .items_center()
                                        .gap_1p5()
                                        .child(crate::cell_bridge::fade_text(
                                            opt.name.clone(),
                                            style::LABEL,
                                            false,
                                            ink(c::FOREGROUND, cx),
                                            cx,
                                        ))
                                        .when(!proto.is_empty(), |row| {
                                            row.child(
                                                CellBadge::new(proto)
                                                    .variant(CellBadgeVariant::Secondary),
                                            )
                                        })
                                        .when(opt.hidden, |row| {
                                            row.child(
                                                CellBadge::new(tr(
                                                    lang,
                                                    "pipeline.node_picker.hidden",
                                                ))
                                                .variant(CellBadgeVariant::Secondary),
                                            )
                                        }),
                                )
                                .child(
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .items_center()
                                        .gap_1p5()
                                        .type_style(style::CAPTION)
                                        .text_color(cx.theme().muted_foreground)
                                        .child(
                                            div().flex_shrink_0().font_family(mono.clone()).child(
                                                format!(
                                                    "{}: {}",
                                                    tr(lang, "pipeline.node_ref.field_id"),
                                                    opt.node_id
                                                ),
                                            ),
                                        )
                                        .child(div().flex_shrink_0().child("·"))
                                        .child(crate::cell_bridge::fade_text(
                                            format!(
                                                "{}: {}",
                                                tr(lang, "pipeline.node_ref.field_source"),
                                                opt.source_label
                                            ),
                                            style::CAPTION,
                                            false,
                                            ink(c::MUTED_FOREGROUND, cx),
                                            cx,
                                        )),
                                ),
                        )
                        .when(is_current, |row| {
                            row.child(
                                h_flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap_1()
                                    .px_n(space::_6)
                                    .py_n(space::_2)
                                    .rounded(px(4.))
                                    .bg(cx.theme().primary.opacity(if dark { 0.18 } else { 0.11 }))
                                    .type_style(style::CAPTION)
                                    .text_color(cx.theme().primary)
                                    .child(CellIcon::Check.el(11., ink(c::PRIMARY, cx)))
                                    .child(tr(lang, "pipeline.node_picker.current")),
                            )
                        }),
                );
            }
            rows.into_any_element()
        };

        dialog
            .title(tr(lang, title_key))
            .width(rems(38.).to_pixels(window.rem_size()))
            .child(
                v_flex()
                    .debug_selector(|| "pipeline-node-picker".into())
                    .w_full()
                    .gap_2p5()
                    .when_some(original_missing_id.clone(), |col, orig| {
                        let warn_color = cx.theme().warning;
                        col.child(
                            div()
                                .relative()
                                .w_full()
                                .rounded(px(6.))
                                .bg(appearance::well_background(cx))
                                .border_1()
                                .border_color(warn_color.opacity(if dark { 0.42 } else { 0.32 }))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .top_0()
                                        .bottom_0()
                                        .w(px(3.))
                                        .bg(warn_color),
                                )
                                .child(
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .px_3()
                                        .py_2()
                                        .gap_1p5()
                                        .items_center()
                                        .child(CellIcon::TriangleAlert.el(13., warn_color))
                                        .child(
                                            div()
                                                .type_style(style::LABEL)
                                                .text_color(cx.theme().foreground)
                                                .child(format!(
                                                    "{}:",
                                                    tr(lang, "pipeline.node_ref.original_id")
                                                )),
                                        )
                                        .child(crate::cell_bridge::fade_text_tail(
                                            orig,
                                            style::LABEL,
                                            true,
                                            warn_color,
                                            cx,
                                        )),
                                ),
                        )
                    })
                    .child(filter_bar)
                    .child(
                        div()
                            .type_style(style::CAPTION)
                            .text_color(cx.theme().muted_foreground)
                            .child(tr(lang, "pipeline.node_picker.hint")),
                    )
                    .child(
                        div()
                            .w_full()
                            .squircle_look(
                                radius::CARD,
                                Look::new()
                                    .fill(ink(c::CARD, cx))
                                    .border(line::HAIRLINE, ink(c::HAIRLINE_SUBTLE, cx))
                                    .clip(),
                            )
                            .child(
                                super::FrostedScroll::max_height(
                                    "pipeline-node-picker-scroll",
                                    px(340.),
                                    ink(c::CARD, cx),
                                    super::FrostedEdgeMode::ListRims,
                                )
                                .scrollbar(true)
                                .child(list_content),
                            ),
                    ),
            )
    });
}

fn field_block(label: &'static str, control: impl IntoElement, cx: &App) -> Div {
    v_flex()
        .min_w_0()
        .gap_n(space::_4)
        .child(
            div()
                .type_style(style::LABEL)
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(control)
}

fn option_chip(
    id: SharedString,
    label: &'static str,
    active: bool,
    disabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Button {
    Button::new(id)
        .label(label)
        .xsmall()
        .h(px(24.))
        .px_n(space::_8)
        .ghost()
        .rounded(px(5.))
        .border(px(line::HAIRLINE))
        .disabled(disabled)
        .when(!disabled, |b| b.cursor_pointer())
        .selected(active)
        .when(active, |b| {
            b.bg(cx.theme().accent)
                .border_color(ink(c::PRIMARY, cx))
                .text_color(cx.theme().accent_foreground)
        })
        .when(!active, |b| {
            b.bg(ink(c::CARD, cx))
                .border_color(ink(c::HAIRLINE, cx))
                .text_color(cx.theme().muted_foreground)
        })
        .on_click(on_click)
}

fn help_tip(lang: Lang, desc_key: &'static str, cx: &App) -> impl IntoElement {
    div()
        .id("merge-help-tip")
        .debug_selector(|| "merge-help-tip".into())
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .size(px(18.))
        .rounded_full()
        .border(px(line::HAIRLINE))
        .border_color(ink(c::HAIRLINE_STRONG, cx))
        .type_style(style::CAPTION)
        .text_color(cx.theme().muted_foreground)
        .hover(|style| {
            style
                .text_color(cx.theme().foreground)
                .border_color(ink(c::PRIMARY, cx))
        })
        .tooltip(move |window, cx| {
            Tooltip::element(move |_, _| {
                div()
                    .debug_selector(|| "merge-help-tooltip".into())
                    .w(px(300.))
                    .max_w(px(300.))
                    .whitespace_normal()
                    .type_style(style::NOTE)
                    .py_0p5()
                    .child(tr(lang, desc_key))
            })
            .build(window, cx)
        })
        .child("?")
}

#[cfg(test)]
mod unit_tests {
    use super::*;
    use crate::config::pipeline::{PIPELINE_SCHEMA_VERSION, parse_pipeline_yaml};
    use core::prelude::v1::test;

    #[test]
    fn default_steps_for_all_nine_ops_are_unique_and_valid() {
        let mut config = PipelineConfig {
            version: PIPELINE_SCHEMA_VERSION,
            steps: Vec::new(),
        };
        for op in PipelineOpKind::ALL {
            let step = default_step_for_op(&config.steps, op, Lang::En);
            assert!(step.enabled);
            assert!(step.id.starts_with(&format!("stp-{}-", op.as_str())));
            config.steps.push(step);
        }
        // Adding a second step of the same op bumps the numeric suffix.
        let second = default_step_for_op(&config.steps, PipelineOpKind::ProxyNode, Lang::En);
        assert_eq!(second.id, "stp-proxy-node-2");
        config.steps.push(second);
        config.validate().expect("all 9 default ops must validate");
    }

    #[test]
    fn serialize_preserves_header_and_raw_yaml_comments_verbatim() {
        let original = concat!(
            "# yaml-language-server: $schema=./pipeline.schema.json\n",
            "# User pipeline header\n",
            "version: 1\n",
            "steps:\n",
            "  - id: stp-raw\n",
            "    name: Raw Patch\n",
            "    enabled: true\n",
            "    op: raw-yaml\n",
            "    with:\n",
            "      yaml: |\n",
            "        # Important routing note\n",
            "        rules:\n",
            "          - DOMAIN,api.example.com,DIRECT\n",
        );
        let parsed = parse_pipeline_yaml(original).unwrap();
        let serialized = serialize_pipeline_preserving_comments(original, &parsed).unwrap();
        assert!(serialized.starts_with("# yaml-language-server: $schema=./pipeline.schema.json\n"));
        assert!(serialized.contains("# User pipeline header\n"));
        assert!(serialized.contains("# Important routing note\n"));
        let reparsed = parse_pipeline_yaml(&serialized).unwrap();
        assert_eq!(reparsed, parsed);
    }

    #[test]
    fn comment_only_template_header_is_not_prepended_when_adding_first_step() {
        let template = "# example\n# prepend-rules:\n#   - DOMAIN,a.com,DIRECT\n";
        assert_eq!(extract_leading_yaml_comments(template), "");
    }

    #[test]
    fn collect_selectable_pool_nodes_includes_manual_and_subscription_excludes_provider() {
        let entries: Vec<McpNodeSummary> = serde_json::from_value(serde_json::json!([
            {
                "origin": "manual",
                "node_id": "m1a2b3c4",
                "node_ref": "manual:m1a2b3c4",
                "name": "Home-SOCKS5",
                "protocol": "socks5",
                "hidden": false,
                "read_only": false
            },
            {
                "origin": "subscription",
                "node_id": "s9d8e7f6",
                "node_ref": "sub:airport:s9d8e7f6",
                "name": "HK-IEPL-01",
                "protocol": "vless",
                "hidden": true,
                "read_only": true,
                "profile_id": "airport",
                "profile_name": "MyAirport"
            },
            {
                "origin": "provider",
                "node_id": "p0000000",
                "node_ref": "provider:airport:hk:HK-01",
                "name": "Provider-HK",
                "protocol": "trojan",
                "hidden": false,
                "read_only": true
            }
        ]))
        .expect("deserialize sample McpNodeSummary entries");

        let cache = PipelinePoolCache::default();
        let indexed = cache.get(&entries, 1, Lang::En);
        assert!(Rc::ptr_eq(&indexed, &cache.get(&entries, 1, Lang::En)));
        assert!(!Rc::ptr_eq(&indexed, &cache.get(&entries, 2, Lang::En)));
        let pool = &indexed.nodes;
        assert_eq!(pool.len(), 2);
        assert_eq!(pool[0].node_id, "m1a2b3c4");
        assert_eq!(pool[0].name, "Home-SOCKS5");
        assert_eq!(pool[0].source_label, "Manual");
        assert!(!pool[0].hidden);

        assert_eq!(pool[1].node_id, "s9d8e7f6");
        assert_eq!(pool[1].name, "HK-IEPL-01");
        assert_eq!(pool[1].source_label, "Subscription · MyAirport");
        assert!(pool[1].hidden);
    }

    fn sample_pipeline_pool() -> PipelinePool {
        let entries = serde_json::from_value::<Vec<McpNodeSummary>>(serde_json::json!([{
            "node_id": "s9d8e7f6", "node_ref": "sub:main:s9d8e7f6",
            "name": "HK-IEPL-01", "origin": "subscription", "protocol": "vless",
            "profile_name": "MyAirport", "hidden": false, "read_only": true
        }]))
        .unwrap();
        collect_selectable_pool_nodes(&entries, NodeListKey::new(&entries, 1), Lang::En)
    }

    #[test]
    fn resolve_node_id_status_distinguishes_resolved_missing_and_loading() {
        let pool = sample_pipeline_pool();
        assert_eq!(
            resolve_node_id_status("   ", &pool, true),
            NodeIdRefStatus::Empty
        );
        assert_eq!(
            resolve_node_id_status("s9d8e7f6", &pool, false),
            NodeIdRefStatus::Resolved(&pool.nodes[0])
        );
        assert_eq!(
            resolve_node_id_status("stale_id", &pool, false),
            NodeIdRefStatus::Loading
        );
        assert_eq!(
            resolve_node_id_status("stale_id", &pool, true),
            NodeIdRefStatus::Missing
        );
    }

    #[test]
    fn step_summary_with_pool_marks_missing_and_displays_resolved_node_metadata() {
        let pool = sample_pipeline_pool();
        let resolved_step = PipelineStep {
            id: "stp-proxy-1".into(),
            name: "Chain HK".into(),
            enabled: true,
            on_missing: OnMissing::Error,
            op: PipelineOp::ProxyNode(ProxyNodeOp {
                target: ProxyNodeTarget::NodeId("s9d8e7f6".into()),
                alias: None,
                dialer: Some("Entry".into()),
                groups: vec!["Proxy".into()],
                position: RulePosition::Prepend,
            }),
        };
        assert_eq!(
            step_summary_with_pool(&resolved_step, &pool, true, Lang::En),
            "HK-IEPL-01 · s9d8e7f6 · Subscription · MyAirport · via Entry · -> Proxy"
        );

        let missing_step = PipelineStep {
            id: "stp-proxy-2".into(),
            name: "Broken Ref".into(),
            enabled: true,
            on_missing: OnMissing::Warn,
            op: PipelineOp::ProxyNode(ProxyNodeOp {
                target: ProxyNodeTarget::NodeId("old_dead_id".into()),
                alias: None,
                dialer: None,
                groups: vec!["Proxy".into()],
                position: RulePosition::Prepend,
            }),
        };
        assert_eq!(
            step_summary_with_pool(&missing_step, &pool, true, Lang::En),
            "node-id: old_dead_id (Missing node) · -> Proxy"
        );
    }
}
