use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::f32::consts::{FRAC_PI_2, PI};
use std::time::{Duration, Instant};

use cell_ui::palette as c;
use cell_ui::theme::{ink, ink_alpha};
use cell_ui::tokens::{icon as I, radius, role::line, space, style};
use cell_ui::typeface;
use cell_ui::{
    Badge, BadgeVariant, Button as CellButton, ButtonVariant, ControlSize, Icon as CellIcon,
    Input as CellInput, SegmentItem, Segmented, TwExt, TwSurfaceExt,
};
use chrono::{DateTime, Utc};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::InputState,
    notification::Notification,
    scroll::Scrollbar,
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use super::{ScrollRims, section_bar};
use crate::cell_bridge;
#[cfg(test)]
use crate::domain::RuleEntry;
use crate::domain::{AppError, RunMode, TapCaptureConfig, TapScopeMode};
use crate::i18n::{self, Lang, tr};
use crate::tap::{TAP_PROXY_NAME, TAP_RETURN_LISTENER_NAME, TapFlowSummary, TapUpstreamMode};
use crate::ui::UiAction;
use crate::view::MainView;

const LIVE_TRAFFIC_WINDOW_SECS: i64 = 4;
const LIVE_TRAFFIC_WINDOW: Duration = Duration::from_secs(LIVE_TRAFFIC_WINDOW_SECS as u64);
const CLEAN_TAP_DISPLAY_NAME: &str = "Verge Tap";

// Single-row 4-node horizontal proportions (sum = 1.000).
// Shared between the GPUI vector canvas and the native GPUI card row so wires
// always attach cleanly to card edges and centers at every window width.
const N1_W: f32 = 0.210;
const G1_W: f32 = 0.065;
const N2_W: f32 = 0.225;
const G2_W: f32 = 0.130;
const N3_W: f32 = 0.175;
const G3_W: f32 = 0.045;
const N4_W: f32 = 0.150;

const N1_RIGHT_FRAC: f32 = N1_W;
const N2_LEFT_FRAC: f32 = N1_W + G1_W;
const N2_CX_FRAC: f32 = N2_LEFT_FRAC + N2_W * 0.5;
const N2_RIGHT_FRAC: f32 = N2_LEFT_FRAC + N2_W;
const N3_LEFT_FRAC: f32 = N2_RIGHT_FRAC + G2_W;
const N3_RIGHT_FRAC: f32 = N3_LEFT_FRAC + N3_W;
const N4_LEFT_FRAC: f32 = N3_RIGHT_FRAC + G3_W;
const N4_CX_FRAC: f32 = N4_LEFT_FRAC + N4_W * 0.5;

const STAGE_PAD_X: f32 = 16.0;
const NODE_CARD_GAP: f32 = 5.0;
const PILL_PAD_Y: f32 = 1.0;
const CONFLICT_PILL_PAD_X: f32 = 7.0;
const QUICK_ADD_PAD_X: f32 = 18.0;
const CARD_TOP: f32 = 24.0;
const CARD_HEIGHT: f32 = 76.0;
const CARD_BOTTOM: f32 = CARD_TOP + CARD_HEIGHT;
const CARD_MID_Y: f32 = CARD_TOP + CARD_HEIGHT * 0.5;
const LOOP_FWD_Y: f32 = 50.0;
const LOOP_RET_Y: f32 = 74.0;
const LOOP_ARC_Y: f32 = 138.0;
const LOOP_ARC_RADIUS: f32 = 12.0;
const STAGE_HEIGHT_LOOPBACK: f32 = 160.0;
const STAGE_HEIGHT_DIRECT: f32 = 120.0;
const QUICK_ADD_CONTROL_HEIGHT: f32 = 32.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TrafficEntryMode {
    None,
    SystemProxy,
    Tun,
    Both,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RoutingLinkError {
    NoEntry,
    GlobalModeConflict,
    DirectModeConflict,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RoutingVisualState {
    Stopped,
    Broken(RoutingLinkError),
    Idle,
    Live,
}

pub(crate) fn detect_traffic_entry(
    system_proxy_enabled: bool,
    tun_enabled: bool,
) -> TrafficEntryMode {
    match (system_proxy_enabled, tun_enabled) {
        (true, true) => TrafficEntryMode::Both,
        (true, false) => TrafficEntryMode::SystemProxy,
        (false, true) => TrafficEntryMode::Tun,
        (false, false) => TrafficEntryMode::None,
    }
}

pub(crate) fn detect_routing_error(
    entry: TrafficEntryMode,
    run_mode: Option<RunMode>,
) -> Option<RoutingLinkError> {
    if entry == TrafficEntryMode::None {
        return Some(RoutingLinkError::NoEntry);
    }
    match run_mode {
        Some(RunMode::Global) => Some(RoutingLinkError::GlobalModeConflict),
        Some(RunMode::Direct) => Some(RoutingLinkError::DirectModeConflict),
        Some(RunMode::Rule) | None => None,
    }
}

pub(crate) fn routing_visual_state(
    running: bool,
    system_proxy_enabled: bool,
    tun_enabled: bool,
    run_mode: Option<RunMode>,
    has_recent_traffic: bool,
) -> RoutingVisualState {
    if !running {
        return RoutingVisualState::Stopped;
    }
    let entry = detect_traffic_entry(system_proxy_enabled, tun_enabled);
    if let Some(error) = detect_routing_error(entry, run_mode) {
        return RoutingVisualState::Broken(error);
    }
    if has_recent_traffic {
        RoutingVisualState::Live
    } else {
        RoutingVisualState::Idle
    }
}

#[derive(Default)]
pub(super) struct FlowTimestamps {
    by_id: HashMap<i64, (String, Option<i64>)>,
}

impl FlowTimestamps {
    pub(super) fn clear(&mut self) {
        self.by_id.clear();
    }

    fn activity(&mut self, flows: &[TapFlowSummary], now_utc: DateTime<Utc>) -> (bool, usize) {
        let now_ms = now_utc.timestamp_millis();
        let mut recent = false;
        let mut rate = 0;
        for (index, flow) in flows.iter().enumerate() {
            let entry = self.by_id.entry(flow.id).or_default();
            if entry.0 != flow.created_at {
                entry.0.clone_from(&flow.created_at);
                entry.1 = DateTime::parse_from_rfc3339(flow.created_at.trim())
                    .ok()
                    .map(|dt| dt.timestamp_millis());
            }
            if let Some(start_ms) = entry.1 {
                let age_ms = now_ms - start_ms;
                recent |=
                    index < 12 && (-2_000..=LIVE_TRAFFIC_WINDOW_SECS * 1_000).contains(&age_ms);
                // Preserve the original whole-second rate window.
                rate += usize::from((-2..=60).contains(&(age_ms / 1_000)));
            }
        }
        if self.by_id.len() > flows.len() {
            let live: HashSet<_> = flows.iter().map(|flow| flow.id).collect();
            self.by_id.retain(|id, _| live.contains(id));
        }
        (recent, rate)
    }
}

struct RoutingMotionTracker {
    epoch: Instant,
    was_running: bool,
    last_observed_activity_seq: u64,
    live_until: Option<Instant>,
    expiry_notified: bool,
}

impl RoutingMotionTracker {
    fn new(now: Instant) -> Self {
        Self {
            epoch: now,
            was_running: false,
            last_observed_activity_seq: 0,
            live_until: None,
            expiry_notified: false,
        }
    }

    fn observe(
        &mut self,
        running: bool,
        flow_activity_seq: u64,
        has_recent_flow_ts: bool,
        now: Instant,
    ) -> (Instant, Option<Instant>) {
        if !running {
            self.was_running = false;
            self.last_observed_activity_seq = 0;
            self.live_until = None;
            self.expiry_notified = false;
            return (self.epoch, None);
        }

        if !self.was_running {
            self.was_running = true;
            self.last_observed_activity_seq = flow_activity_seq;
            self.live_until = has_recent_flow_ts.then(|| now + LIVE_TRAFFIC_WINDOW);
            self.expiry_notified = false;
        } else if flow_activity_seq != self.last_observed_activity_seq {
            let cleared = flow_activity_seq == 0;
            self.last_observed_activity_seq = flow_activity_seq;
            self.live_until = if cleared {
                has_recent_flow_ts.then(|| now + LIVE_TRAFFIC_WINDOW)
            } else {
                Some(now + LIVE_TRAFFIC_WINDOW)
            };
            self.expiry_notified = false;
        } else if has_recent_flow_ts && self.live_until.is_none() && !self.expiry_notified {
            self.live_until = Some(now + LIVE_TRAFFIC_WINDOW);
            self.expiry_notified = false;
        }

        let active_deadline = self.live_until.filter(|deadline| now < *deadline);
        if active_deadline.is_none() {
            self.live_until = None;
        }
        (self.epoch, active_deadline)
    }

    fn claim_expiry_notify(&mut self) -> bool {
        if self.expiry_notified {
            return false;
        }
        self.expiry_notified = true;
        self.live_until = None;
        true
    }
}

thread_local! {
    static MOTION_TRACKER: RefCell<RoutingMotionTracker> =
        RefCell::new(RoutingMotionTracker::new(Instant::now()));
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TapDslRuleKind {
    ReturnDirect,
    QuicReject,
    Domain,
    DomainSuffix,
    Process,
    AllTlsPorts,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TapDslRule {
    pub kind: TapDslRuleKind,
    pub matcher: String,
    pub target: String,
    pub guards: Vec<String>,
    pub raw_entry: Option<String>,
}

impl TapDslRule {
    pub(crate) fn display_line(&self) -> String {
        if self.guards.is_empty() {
            format!("{}  ->  {}", self.matcher, self.target)
        } else {
            format!(
                "{}  ->  {}  [{}]",
                self.matcher,
                self.target,
                self.guards.join(", ")
            )
        }
    }
}

#[cfg(test)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RuleOverride {
    pub kind: String,
    pub payload: String,
    pub proxy: String,
}

#[cfg(test)]
impl RuleOverride {
    pub(crate) fn display_summary(&self) -> String {
        format!("{} {} -> {}", self.kind, self.payload, self.proxy)
    }
}

/// Technical Mihomo System-Inject DSL lines (used by Profiles inspector and technical tests).
pub(crate) fn format_tap_dsl_rules(config: &TapCaptureConfig) -> Vec<TapDslRule> {
    let config = config.normalized();
    let mut rules = Vec::new();

    let return_guard = format!("!IN-NAME({TAP_RETURN_LISTENER_NAME})");

    match config.scope_mode {
        TapScopeMode::Targeted => {
            if config.block_quic && (!config.domains.is_empty() || !config.processes.is_empty()) {
                rules.push(TapDslRule {
                    kind: TapDslRuleKind::QuicReject,
                    matcher: "UDP :443".to_owned(),
                    target: "REJECT".to_owned(),
                    guards: vec!["QUIC fallback".to_owned()],
                    raw_entry: None,
                });
            }
            for domain in &config.domains {
                let (kind, matcher) = if let Some(suffix) = domain
                    .strip_prefix("*.")
                    .or_else(|| domain.strip_prefix('.'))
                {
                    (
                        TapDslRuleKind::DomainSuffix,
                        format!("DOMAIN-SUFFIX {suffix}"),
                    )
                } else {
                    (TapDslRuleKind::Domain, format!("DOMAIN {domain}"))
                };
                rules.push(TapDslRule {
                    kind,
                    matcher,
                    target: TAP_PROXY_NAME.to_owned(),
                    guards: vec![return_guard.clone()],
                    raw_entry: Some(domain.clone()),
                });
            }
            for process in &config.processes {
                rules.push(TapDslRule {
                    kind: TapDslRuleKind::Process,
                    matcher: format!("PROCESS {process}"),
                    target: TAP_PROXY_NAME.to_owned(),
                    guards: vec![return_guard.clone()],
                    raw_entry: Some(process.clone()),
                });
            }
        }
        TapScopeMode::AllHttp => {
            if config.block_quic {
                rules.push(TapDslRule {
                    kind: TapDslRuleKind::QuicReject,
                    matcher: "UDP :443".to_owned(),
                    target: "REJECT".to_owned(),
                    guards: vec!["QUIC fallback".to_owned()],
                    raw_entry: None,
                });
            }
            let mut guards = vec![return_guard, "!loopback".to_owned()];
            if !config.bypass_hosts.is_empty() {
                guards.push("!bypass".to_owned());
            }
            rules.push(TapDslRule {
                kind: TapDslRuleKind::AllTlsPorts,
                matcher: "TCP :443,:8443".to_owned(),
                target: TAP_PROXY_NAME.to_owned(),
                guards,
                raw_entry: None,
            });
        }
    }

    if config.upstream_mode == TapUpstreamMode::Direct && !rules.is_empty() {
        rules.insert(
            0,
            TapDslRule {
                kind: TapDslRuleKind::ReturnDirect,
                matcher: format!("IN-NAME {TAP_RETURN_LISTENER_NAME}"),
                target: "DIRECT".to_owned(),
                guards: vec!["loop-safe direct".to_owned()],
                raw_entry: None,
            },
        );
    }

    rules
}

/// Clean user-facing symbolic rules for the MitM Routing view:
/// hides internal `verge-tap-return` listener guards and `Verge-Tap` proxy names.
pub(crate) fn format_clean_routing_rules(config: &TapCaptureConfig) -> Vec<TapDslRule> {
    let config = config.normalized();
    let mut rules = Vec::new();

    match config.scope_mode {
        TapScopeMode::Targeted => {
            if config.block_quic && (!config.domains.is_empty() || !config.processes.is_empty()) {
                rules.push(TapDslRule {
                    kind: TapDslRuleKind::QuicReject,
                    matcher: "UDP :443".to_owned(),
                    target: "REJECT".to_owned(),
                    guards: Vec::new(),
                    raw_entry: None,
                });
            }
            for domain in &config.domains {
                let (kind, matcher) = if let Some(suffix) = domain
                    .strip_prefix("*.")
                    .or_else(|| domain.strip_prefix('.'))
                {
                    (
                        TapDslRuleKind::DomainSuffix,
                        format!("DOMAIN-SUFFIX {suffix}"),
                    )
                } else {
                    (TapDslRuleKind::Domain, format!("DOMAIN {domain}"))
                };
                rules.push(TapDslRule {
                    kind,
                    matcher,
                    target: CLEAN_TAP_DISPLAY_NAME.to_owned(),
                    guards: Vec::new(),
                    raw_entry: Some(domain.clone()),
                });
            }
            for process in &config.processes {
                rules.push(TapDslRule {
                    kind: TapDslRuleKind::Process,
                    matcher: format!("PROCESS {process}"),
                    target: CLEAN_TAP_DISPLAY_NAME.to_owned(),
                    guards: Vec::new(),
                    raw_entry: Some(process.clone()),
                });
            }
        }
        TapScopeMode::AllHttp => {
            if config.block_quic {
                rules.push(TapDslRule {
                    kind: TapDslRuleKind::QuicReject,
                    matcher: "UDP :443".to_owned(),
                    target: "REJECT".to_owned(),
                    guards: Vec::new(),
                    raw_entry: None,
                });
            }
            rules.push(TapDslRule {
                kind: TapDslRuleKind::AllTlsPorts,
                matcher: "TCP :443,:8443".to_owned(),
                target: CLEAN_TAP_DISPLAY_NAME.to_owned(),
                guards: Vec::new(),
                raw_entry: None,
            });
        }
    }

    rules
}

#[cfg(test)]
pub(crate) fn find_overridden_rule(
    rule: &TapDslRule,
    existing_rules: &[RuleEntry],
) -> Option<RuleOverride> {
    let raw_entry = rule.raw_entry.as_deref()?;
    match rule.kind {
        TapDslRuleKind::Domain | TapDslRuleKind::DomainSuffix => {
            find_overridden_domain_rule(raw_entry, existing_rules)
        }
        TapDslRuleKind::Process => find_overridden_process_rule(raw_entry, existing_rules),
        TapDslRuleKind::ReturnDirect | TapDslRuleKind::QuicReject | TapDslRuleKind::AllTlsPorts => {
            None
        }
    }
}

#[cfg(test)]
fn is_mitm_injected_rule(entry: &RuleEntry) -> bool {
    entry.proxy == TAP_PROXY_NAME
        || entry.payload.contains(TAP_RETURN_LISTENER_NAME)
        || entry.payload.contains(TAP_PROXY_NAME)
}

#[cfg(test)]
fn find_overridden_domain_rule(
    domain_pattern: &str,
    existing_rules: &[RuleEntry],
) -> Option<RuleOverride> {
    let trimmed = domain_pattern.trim();
    let is_wildcard_target = trimmed.starts_with("*.") || trimmed.starts_with('.');
    let target_host = trimmed
        .trim_start_matches("*.")
        .trim_start_matches('.')
        .to_ascii_lowercase();
    if target_host.is_empty() {
        return None;
    }

    for entry in existing_rules {
        if is_mitm_injected_rule(entry) {
            continue;
        }
        let kind_upper = entry.kind.trim().to_ascii_uppercase();
        let payload_clean = entry.payload.trim();
        let payload_lower = payload_clean.to_ascii_lowercase();
        let matched = match kind_upper.as_str() {
            "DOMAIN" => {
                payload_lower == target_host
                    || (is_wildcard_target && payload_lower.ends_with(&format!(".{target_host}")))
            }
            "DOMAIN-SUFFIX" => {
                let suffix = payload_lower.trim_start_matches('.');
                !suffix.is_empty()
                    && (target_host == suffix || target_host.ends_with(&format!(".{suffix}")))
            }
            "DOMAIN-KEYWORD" => !payload_lower.is_empty() && target_host.contains(&payload_lower),
            "DOMAIN-WILDCARD" => {
                let suffix = payload_lower
                    .trim_start_matches("*.")
                    .trim_start_matches('.');
                !suffix.is_empty()
                    && (target_host == suffix || target_host.ends_with(&format!(".{suffix}")))
            }
            _ => false,
        };
        if matched {
            return Some(RuleOverride {
                kind: kind_upper,
                payload: payload_clean.to_owned(),
                proxy: entry.proxy.clone(),
            });
        }
    }
    None
}

#[cfg(test)]
fn find_overridden_process_rule(
    process_name: &str,
    existing_rules: &[RuleEntry],
) -> Option<RuleOverride> {
    let trimmed = process_name.trim();
    if trimmed.is_empty() {
        return None;
    }
    for entry in existing_rules {
        if is_mitm_injected_rule(entry) {
            continue;
        }
        let kind_upper = entry.kind.trim().to_ascii_uppercase();
        if matches!(kind_upper.as_str(), "PROCESS-NAME" | "PROCESS-PATH")
            && entry.payload.trim().eq_ignore_ascii_case(trimmed)
        {
            return Some(RuleOverride {
                kind: kind_upper,
                payload: entry.payload.trim().to_owned(),
                proxy: entry.proxy.clone(),
            });
        }
    }
    None
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BypassConflictKind {
    SystemProxy,
    TapBypass,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct BypassConflict {
    pub kind: BypassConflictKind,
    pub pattern: String,
}

fn normalize_host_entry(raw: &str) -> String {
    raw.trim().trim_end_matches('.').to_ascii_lowercase()
}

fn is_subdomain_of(host: &str, suffix: &str) -> bool {
    host.len() > suffix.len()
        && host.ends_with(suffix)
        && host.as_bytes()[host.len() - suffix.len() - 1] == b'.'
}

fn wildcard_matches(pattern: &str, candidate: &str) -> bool {
    let p = pattern.as_bytes();
    let s = candidate.as_bytes();
    let (mut pi, mut si) = (0usize, 0usize);
    let (mut star_pi, mut match_si) = (None, 0usize);
    while si < s.len() {
        if pi < p.len() && p[pi] == s[si] {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star_pi = Some(pi);
            pi += 1;
            match_si = si;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            match_si += 1;
            si = match_si;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

/// Checks whether a capture target domain (exact host or `*.suffix` / `.suffix`)
/// is shadowed by a System Proxy or Tap bypass entry.
pub(crate) fn bypass_pattern_matches_domain(target_domain: &str, bypass_pattern: &str) -> bool {
    let target = normalize_host_entry(target_domain);
    let pattern = normalize_host_entry(bypass_pattern);
    if target.is_empty() || pattern.is_empty() || pattern == "<local>" || pattern.contains('/') {
        return false;
    }
    let (target_is_wildcard, target_host) = if let Some(suffix) = target.strip_prefix("*.") {
        (true, suffix)
    } else if let Some(suffix) = target.strip_prefix('.') {
        (true, suffix)
    } else {
        (false, target.as_str())
    };
    if target_host.is_empty() {
        return false;
    }
    if pattern == "*" {
        return true;
    }
    if let Some(suffix) = pattern.strip_prefix("*.") {
        if suffix.is_empty() {
            return false;
        }
        return (target_is_wildcard && target_host == suffix)
            || is_subdomain_of(target_host, suffix);
    }
    if let Some(suffix) = pattern.strip_prefix('.') {
        if suffix.is_empty() {
            return false;
        }
        return target_host == suffix || is_subdomain_of(target_host, suffix);
    }
    if pattern.contains('*') {
        if target_is_wildcard {
            return wildcard_matches(&pattern, &target);
        }
        return wildcard_matches(&pattern, target_host);
    }
    !target_is_wildcard && target_host == pattern
}

pub(crate) fn match_bypass_pattern<'a>(
    target_domain: &str,
    patterns: &'a [String],
) -> Option<&'a str> {
    patterns
        .iter()
        .find(|pattern| bypass_pattern_matches_domain(target_domain, pattern))
        .map(String::as_str)
}

pub(crate) fn find_domain_bypass_conflicts(
    target_domain: &str,
    system_proxy_bypass: &[String],
    tap_bypass_hosts: &[String],
) -> Vec<BypassConflict> {
    let mut conflicts = Vec::new();
    if let Some(pattern) = match_bypass_pattern(target_domain, system_proxy_bypass) {
        conflicts.push(BypassConflict {
            kind: BypassConflictKind::SystemProxy,
            pattern: pattern.to_owned(),
        });
    }
    if let Some(pattern) = match_bypass_pattern(target_domain, tap_bypass_hosts) {
        conflicts.push(BypassConflict {
            kind: BypassConflictKind::TapBypass,
            pattern: pattern.to_owned(),
        });
    }
    conflicts
}

fn active_system_proxy_bypass(
    view: &MainView,
    system_proxy_enabled: bool,
    tun_enabled: bool,
) -> Vec<String> {
    if !system_proxy_enabled || tun_enabled {
        return Vec::new();
    }
    let mut out = Vec::new();
    if let Some(sp) = view.state.system_proxy.as_ref() {
        for service in &sp.services {
            for entry in &service.bypass {
                if !out.contains(entry) {
                    out.push(entry.clone());
                }
            }
        }
    }
    if let Some(app_settings) = view.state.application_settings.as_ref() {
        for entry in app_settings.settings.system_proxy.effective_bypass() {
            if !out.contains(&entry) {
                out.push(entry);
            }
        }
    }
    out
}

pub(crate) fn append_target_domain(
    config: &TapCaptureConfig,
    raw_input: &str,
) -> Result<Option<TapCaptureConfig>, AppError> {
    let domain = raw_input.trim();
    if domain.is_empty() {
        return Ok(None);
    }
    let mut next = config.normalized();
    if next.domains.iter().any(|existing| existing == domain) {
        return Ok(None);
    }
    next.domains.push(domain.to_owned());
    next.validate()?;
    Ok(Some(next.normalized()))
}

pub(crate) fn remove_target_entry(
    config: &TapCaptureConfig,
    kind: TapDslRuleKind,
    raw_entry: &str,
) -> TapCaptureConfig {
    let mut next = config.normalized();
    match kind {
        TapDslRuleKind::Domain | TapDslRuleKind::DomainSuffix => {
            next.domains.retain(|item| item != raw_entry);
        }
        TapDslRuleKind::Process => {
            next.processes.retain(|item| item != raw_entry);
        }
        TapDslRuleKind::ReturnDirect | TapDslRuleKind::QuicReject | TapDslRuleKind::AllTlsPorts => {
        }
    }
    next.normalized()
}

fn teal_color(cx: &App) -> Hsla {
    rgb(if cx.theme().is_dark() {
        0x2dd4bf
    } else {
        0x0d9488
    })
    .into()
}

pub(super) fn render(view: &MainView, cx: &mut Context<MainView>) -> AnyElement {
    let lang = view.lang();
    let hairline = cx.theme().border;
    let mono = SharedString::new_static(typeface::MONO);
    let tap_status = &view.state.tap_status;
    let running = tap_status.running;
    let busy = view.state.tap_busy;
    let config = tap_status.config.normalized();
    let upstream_mode = config.upstream_mode;
    let run_mode = view.state.mode;
    let system_proxy_enabled = view.state.system_proxy_enabled();
    let tun_enabled = view
        .state
        .network_settings
        .as_ref()
        .is_some_and(|settings| settings.tun_enabled);
    let mixed_port = view
        .state
        .core_network_settings
        .as_ref()
        .map(|settings| settings.mixed_port)
        .filter(|port| *port > 0)
        .or_else(|| {
            view.state
                .runtime_settings
                .as_ref()
                .map(|settings| settings.system_proxy_endpoint.port)
                .filter(|port| *port > 0)
        });

    let now_utc = Utc::now();
    let (
        quick_input,
        flow_activity_seq,
        captured_count,
        recent_flow_ts,
        req_per_min,
        routing_scroll,
    ) = {
        let page = view.mitm_page.read(cx);
        let captured = page.capture_count.max(page.flows.len() as i64);
        let (recent_ts, rate) = page
            .routing_times
            .borrow_mut()
            .activity(&page.flows, now_utc);
        (
            page.routing_quick_target.clone(),
            page.flow_activity_seq,
            captured,
            recent_ts,
            rate,
            page.routing_scroll.clone(),
        )
    };

    let now_instant = Instant::now();
    let (epoch, live_until) = MOTION_TRACKER.with(|tracker| {
        tracker
            .borrow_mut()
            .observe(running, flow_activity_seq, recent_flow_ts, now_instant)
    });
    let entry_mode = detect_traffic_entry(system_proxy_enabled, tun_enabled);
    let visual_state = routing_visual_state(
        running,
        system_proxy_enabled,
        tun_enabled,
        run_mode,
        live_until.is_some(),
    );
    let clean_rules = format_clean_routing_rules(&config);
    let sysproxy_bypass = active_system_proxy_bypass(view, system_proxy_enabled, tun_enabled);
    let weak_view = cx.entity().downgrade();
    let routing_bg = cx.theme().background;

    div()
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_hidden()
        .child(ScrollRims::page_frost(
            div()
                .id("mitm-routing-scroll")
                .debug_selector(|| "mitm-routing-scroll".into())
                .size_full()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&routing_scroll)
                .child(
                    v_flex()
                        .w_full()
                        .pb_n(space::_28)
                        .child(
                            section_bar(cx)
                                .child(div().child(tr(lang, "mitm.routing.pipeline_title")))
                                .child(render_upstream_quick_toggle(upstream_mode, busy, lang, cx)),
                        )
                        .child(render_flow_stage_section(
                            visual_state,
                            entry_mode,
                            upstream_mode,
                            run_mode,
                            mixed_port,
                            captured_count,
                            req_per_min,
                            epoch,
                            live_until,
                            weak_view,
                            hairline,
                            lang,
                            &mono,
                            cx,
                        ))
                        .child(
                            section_bar(cx)
                                .child(div().child(tr(lang, "mitm.routing.dsl_title")))
                                .child(
                                    div()
                                        .type_style(style::LABEL.tabular())
                                        .text_color(cx.theme().muted_foreground)
                                        .child(i18n::fmt(
                                            lang,
                                            "mitm.routing.rule_count",
                                            &[("count", &clean_rules.len().to_string())],
                                        )),
                                ),
                        )
                        .child(render_capture_rules_section(
                            &config,
                            &clean_rules,
                            &sysproxy_bypass,
                            quick_input,
                            busy,
                            lang,
                            cx,
                        )),
                ),
            routing_scroll.clone(),
            routing_bg,
        ))
        .child(Scrollbar::vertical(&routing_scroll))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_flow_stage_section(
    visual_state: RoutingVisualState,
    entry_mode: TrafficEntryMode,
    upstream_mode: TapUpstreamMode,
    run_mode: Option<RunMode>,
    mixed_port: Option<u16>,
    captured_count: i64,
    req_per_min: usize,
    epoch: Instant,
    live_until: Option<Instant>,
    weak_view: WeakEntity<MainView>,
    hairline: Hsla,
    lang: Lang,
    mono: &SharedString,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    let is_loopback = upstream_mode == TapUpstreamMode::MihomoLoopback;
    let stage_height = if is_loopback {
        STAGE_HEIGHT_LOOPBACK
    } else {
        STAGE_HEIGHT_DIRECT
    };

    let (entry_title, entry_sub, entry_badge, entry_badge_variant, entry_mono_sub) =
        entry_card_meta(entry_mode, mixed_port, lang);
    let entry_border = if entry_mode == TrafficEntryMode::None {
        cx.theme().danger.opacity(0.75)
    } else {
        cx.theme().border
    };

    let (mihomo_badge, mihomo_badge_variant, mihomo_border) = match run_mode {
        Some(RunMode::Global) => (
            tr(lang, "mitm.routing.mihomo_badge_global_conflict"),
            BadgeVariant::Danger,
            cx.theme().danger.opacity(0.75),
        ),
        Some(RunMode::Direct) => (
            tr(lang, "mitm.routing.mihomo_badge_direct_conflict"),
            BadgeVariant::Danger,
            cx.theme().danger.opacity(0.75),
        ),
        Some(RunMode::Rule) | None => (
            tr(lang, "mitm.routing.mihomo_badge_rule"),
            BadgeVariant::Tinted,
            cx.theme().primary.opacity(0.36),
        ),
    };

    let teal = teal_color(cx);
    let (tap_badge, tap_badge_variant, tap_badge_dot, tap_border) = match visual_state {
        RoutingVisualState::Stopped => (
            tr(lang, "mitm.routing.tap_badge_stopped"),
            BadgeVariant::Secondary,
            false,
            cx.theme().border,
        ),
        RoutingVisualState::Live => (
            tr(lang, "mitm.routing.tap_badge_live"),
            BadgeVariant::Success,
            true,
            teal.opacity(0.45),
        ),
        RoutingVisualState::Idle | RoutingVisualState::Broken(_) => (
            tr(lang, "mitm.routing.tap_badge_idle"),
            BadgeVariant::Info,
            false,
            cx.theme().border,
        ),
    };

    let (egress_title, egress_sub) = match upstream_mode {
        TapUpstreamMode::MihomoLoopback => (
            tr(lang, "mitm.routing.egress_loopback_title"),
            tr(lang, "mitm.routing.egress_loopback_sub"),
        ),
        TapUpstreamMode::Direct => (
            tr(lang, "mitm.routing.egress_direct_title"),
            tr(lang, "mitm.routing.egress_direct_sub"),
        ),
    };

    let wire2_broken = matches!(
        visual_state,
        RoutingVisualState::Broken(
            RoutingLinkError::GlobalModeConflict | RoutingLinkError::DirectModeConflict
        )
    );
    let is_live = visual_state == RoutingVisualState::Live;
    let top_pill_label = match visual_state {
        RoutingVisualState::Live => tr(lang, "mitm.routing.wire_capture_live"),
        RoutingVisualState::Idle => tr(lang, "mitm.routing.wire_capture_idle"),
        RoutingVisualState::Stopped | RoutingVisualState::Broken(_) => {
            tr(lang, "mitm.routing.wire_capture_preview")
        }
    };
    let top_pill_color = if is_live {
        cx.theme().primary
    } else {
        cx.theme().muted_foreground
    };
    let return_pill_color = if is_live {
        teal
    } else {
        cx.theme().muted_foreground
    };

    let top_pill_y = if is_loopback { 22.0 } else { 34.0 };

    v_flex()
        .debug_selector(|| "mitm-routing-diagram".into())
        .w_full()
        .border_b_1()
        .border_color(hairline)
        .bg(cx.theme().background)
        .child(
            div()
                .relative()
                .w_full()
                .h(px(stage_height))
                .overflow_hidden()
                .child(render_flow_canvas(
                    visual_state,
                    upstream_mode,
                    epoch,
                    live_until,
                    weak_view,
                    cx,
                ))
                .child(
                    h_flex()
                        .debug_selector(|| "mitm-routing-nodes-row".into())
                        .absolute()
                        .top(px(CARD_TOP))
                        .left(px(STAGE_PAD_X))
                        .right(px(STAGE_PAD_X))
                        .h(px(CARD_HEIGHT))
                        .items_stretch()
                        .child(div().w(relative(N1_W)).h_full().min_w_0().child(node_card(
                            entry_title,
                            entry_sub,
                            Some((entry_badge, entry_badge_variant, false)),
                            entry_border,
                            entry_mono_sub.then_some(mono),
                            cx,
                        )))
                        .child(div().w(relative(G1_W)).h_full())
                        .child(div().w(relative(N2_W)).h_full().min_w_0().child(node_card(
                            "Verge Mihomo".to_owned(),
                            tr(lang, "mitm.routing.mihomo_sub").to_owned(),
                            Some((mihomo_badge, mihomo_badge_variant, false)),
                            mihomo_border,
                            None,
                            cx,
                        )))
                        .child(div().w(relative(G2_W)).h_full())
                        .child(div().w(relative(N3_W)).h_full().min_w_0().child(node_card(
                            CLEAN_TAP_DISPLAY_NAME.to_owned(),
                            tr(lang, "mitm.routing.tap_sub").to_owned(),
                            Some((tap_badge, tap_badge_variant, tap_badge_dot)),
                            tap_border,
                            None,
                            cx,
                        )))
                        .child(div().w(relative(G3_W)).h_full())
                        .child(div().w(relative(N4_W)).h_full().min_w_0().child(node_card(
                            egress_title.to_owned(),
                            egress_sub.to_owned(),
                            None,
                            cx.theme().border,
                            None,
                            cx,
                        ))),
                )
                .when(!wire2_broken, |stage| {
                    stage.child(
                        h_flex()
                            .absolute()
                            .top(px(top_pill_y))
                            .left(px(STAGE_PAD_X))
                            .right(px(STAGE_PAD_X))
                            .h(px(20.))
                            .child(div().w(relative(N2_RIGHT_FRAC)))
                            .child(
                                h_flex()
                                    .w(relative(G2_W))
                                    .h_full()
                                    .items_center()
                                    .justify_center()
                                    .child(wire_pill(top_pill_label, top_pill_color, cx)),
                            ),
                    )
                })
                .when(is_loopback && !wire2_broken, |stage| {
                    stage.child(
                        h_flex()
                            .absolute()
                            .top(px(83.))
                            .left(px(STAGE_PAD_X))
                            .right(px(STAGE_PAD_X))
                            .h(px(20.))
                            .child(div().w(relative(N2_RIGHT_FRAC)))
                            .child(
                                h_flex()
                                    .w(relative(G2_W))
                                    .h_full()
                                    .items_center()
                                    .justify_center()
                                    .child(wire_pill(
                                        tr(lang, "mitm.routing.wire_return_label"),
                                        return_pill_color,
                                        cx,
                                    )),
                            ),
                    )
                })
                .when(is_loopback, |stage| {
                    stage.child(
                        h_flex()
                            .absolute()
                            .top(px(LOOP_ARC_Y - 10.0))
                            .left(px(STAGE_PAD_X))
                            .right(px(STAGE_PAD_X))
                            .h(px(20.))
                            .child(div().w(relative(N2_CX_FRAC)))
                            .child(
                                h_flex()
                                    .w(relative(N4_CX_FRAC - N2_CX_FRAC))
                                    .h_full()
                                    .items_center()
                                    .justify_center()
                                    .child(wire_pill(
                                        tr(lang, "mitm.routing.wire_final_egress"),
                                        return_pill_color,
                                        cx,
                                    )),
                            ),
                    )
                }),
        )
        .child(
            div()
                .w_full()
                .px(px(STAGE_PAD_X))
                .pb_n(space::_12)
                .child(render_canvas_footnote(
                    visual_state,
                    captured_count,
                    req_per_min,
                    lang,
                    mono,
                    cx,
                )),
        )
}

fn entry_card_meta(
    entry_mode: TrafficEntryMode,
    mixed_port: Option<u16>,
    lang: Lang,
) -> (String, String, &'static str, BadgeVariant, bool) {
    match entry_mode {
        TrafficEntryMode::None => (
            tr(lang, "mitm.routing.entry_none_title").to_owned(),
            tr(lang, "mitm.routing.entry_none_sub").to_owned(),
            tr(lang, "mitm.routing.entry_broken_badge"),
            BadgeVariant::Danger,
            false,
        ),
        TrafficEntryMode::SystemProxy => {
            let sub = mixed_port
                .map(|port| format!("127.0.0.1:{port}"))
                .unwrap_or_else(|| "127.0.0.1".to_owned());
            (
                tr(lang, "mitm.routing.entry_sysproxy_title").to_owned(),
                sub,
                tr(lang, "mitm.routing.entry_active_badge"),
                BadgeVariant::Success,
                true,
            )
        }
        TrafficEntryMode::Tun => (
            tr(lang, "mitm.routing.entry_tun_title").to_owned(),
            tr(lang, "mitm.routing.entry_tun_sub").to_owned(),
            tr(lang, "mitm.routing.entry_active_badge"),
            BadgeVariant::Success,
            false,
        ),
        TrafficEntryMode::Both => {
            let sub = match mixed_port {
                Some(port) => i18n::fmt(
                    lang,
                    "mitm.routing.entry_both_sub",
                    &[("port", &port.to_string())],
                ),
                None => tr(lang, "mitm.routing.entry_both_sub_no_port").to_owned(),
            };
            (
                tr(lang, "mitm.routing.entry_both_title").to_owned(),
                sub,
                tr(lang, "mitm.routing.entry_active_badge"),
                BadgeVariant::Success,
                false,
            )
        }
    }
}

fn node_card(
    title: String,
    subtitle: String,
    badge: Option<(&'static str, BadgeVariant, bool)>,
    border_color: Hsla,
    mono_subtitle: Option<&SharedString>,
    cx: &App,
) -> impl IntoElement {
    let sub_el = cell_bridge::fade_text(
        subtitle,
        style::CAPTION,
        mono_subtitle.is_some(),
        ink(c::MUTED_FOREGROUND, cx),
        cx,
    )
    .w_full();

    v_flex()
        .size_full()
        .min_w_0()
        .justify_center()
        .px_n(space::_12)
        .py_n(space::_10)
        .gap_n(NODE_CARD_GAP)
        .squircle_look(
            radius::CARD,
            cell_ui::Look::new()
                .fill(ink(c::CARD, cx))
                .border(line::HAIRLINE, border_color)
                .clip(),
        )
        .child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .justify_between()
                .gap_1p5()
                .child(
                    cell_bridge::fade_text(title, style::CHAT, false, ink(c::FOREGROUND, cx), cx)
                        .flex_1(),
                )
                .when_some(badge, |row, (label, variant, dot)| {
                    row.child(Badge::new(label).variant(variant).dot(dot))
                }),
        )
        .child(sub_el)
}

fn wire_pill(label: &'static str, color: Hsla, cx: &App) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px_n(space::_8)
        .py_n(PILL_PAD_Y)
        .rounded(px(999.))
        .bg(cx.theme().background)
        .border_1()
        .border_color(cx.theme().border)
        .type_style(style::CAPTION)
        .text_color(color)
        .child(label)
}

#[derive(Clone, Copy)]
struct FlowCanvasPalette {
    dark: bool,
    stage_bg: Hsla,
    dot_grid: Hsla,
    wire_base: Hsla,
    wire_muted: Hsla,
    brand: Hsla,
    teal: Hsla,
    green: Hsla,
    red: Hsla,
}

fn render_flow_canvas(
    visual_state: RoutingVisualState,
    upstream_mode: TapUpstreamMode,
    epoch: Instant,
    live_until: Option<Instant>,
    weak_view: WeakEntity<MainView>,
    cx: &App,
) -> impl IntoElement {
    let dark = cx.theme().is_dark();
    let palette = FlowCanvasPalette {
        dark,
        stage_bg: cx.theme().background,
        dot_grid: cx.theme().border.opacity(if dark { 0.36 } else { 0.68 }),
        wire_base: cx.theme().border.opacity(if dark { 0.55 } else { 0.8 }),
        wire_muted: cx
            .theme()
            .muted_foreground
            .opacity(if dark { 0.48 } else { 0.45 }),
        brand: cx.theme().primary,
        teal: teal_color(cx),
        green: cx.theme().success,
        red: cx.theme().danger,
    };

    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
                return;
            }
            let now = Instant::now();
            let reduce_motion = cx.reduce_motion();
            let window_active = window.is_window_active();

            let (effective_state, phase_secs, animate_next) = match visual_state {
                RoutingVisualState::Live => match live_until {
                    Some(deadline) if now < deadline => {
                        let phase = now.saturating_duration_since(epoch).as_secs_f32();
                        let keep_going = window_active && !reduce_motion;
                        (RoutingVisualState::Live, phase, keep_going)
                    }
                    _ => {
                        let should_notify = MOTION_TRACKER
                            .with(|tracker| tracker.borrow_mut().claim_expiry_notify());
                        if should_notify && let Some(view) = weak_view.upgrade() {
                            cx.defer(move |cx| {
                                view.update(cx, |_, cx| cx.notify());
                            });
                        }
                        (RoutingVisualState::Idle, 0.0, false)
                    }
                },
                other => (other, 0.0, false),
            };

            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                paint_flow_stage(
                    bounds,
                    effective_state,
                    upstream_mode,
                    phase_secs,
                    reduce_motion,
                    palette,
                    window,
                );
            });

            if animate_next {
                window.request_animation_frame();
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

fn paint_flow_stage(
    bounds: Bounds<Pixels>,
    visual_state: RoutingVisualState,
    upstream_mode: TapUpstreamMode,
    phase_secs: f32,
    reduce_motion: bool,
    palette: FlowCanvasPalette,
    window: &mut Window,
) {
    paint_dot_grid(bounds, palette.dot_grid, window);

    let left = f32::from(bounds.left()) + STAGE_PAD_X;
    let top = f32::from(bounds.top());
    let inner_w = (f32::from(bounds.size.width) - STAGE_PAD_X * 2.0).max(1.0);

    let x_at = |frac: f32| left + inner_w * frac;
    let n1_r = x_at(N1_RIGHT_FRAC);
    let n2_l = x_at(N2_LEFT_FRAC);
    let n2_cx = x_at(N2_CX_FRAC);
    let n2_r = x_at(N2_RIGHT_FRAC);
    let n3_l = x_at(N3_LEFT_FRAC);
    let n3_r = x_at(N3_RIGHT_FRAC);
    let n4_l = x_at(N4_LEFT_FRAC);
    let n4_cx = x_at(N4_CX_FRAC);

    let mid_y = top + CARD_MID_Y;
    let fwd_y = top + LOOP_FWD_Y;
    let ret_y = top + LOOP_RET_Y;
    let card_bot = top + CARD_BOTTOM;
    let arc_y = top + LOOP_ARC_Y;

    let is_live = visual_state == RoutingVisualState::Live;
    let is_err_entry = visual_state == RoutingVisualState::Broken(RoutingLinkError::NoEntry);
    let is_err_wire2 = matches!(
        visual_state,
        RoutingVisualState::Broken(
            RoutingLinkError::GlobalModeConflict | RoutingLinkError::DirectModeConflict
        )
    );
    let is_loopback = upstream_mode == TapUpstreamMode::MihomoLoopback;

    // 1. Entry -> Verge Mihomo
    paint_horizontal_connector(
        n1_r + 1.0,
        n2_l - 1.0,
        mid_y,
        true,
        if is_err_entry {
            WireStyle::Error
        } else if is_live {
            WireStyle::Live(palette.brand)
        } else {
            WireStyle::Static
        },
        palette,
        window,
    );
    if is_err_entry {
        paint_error_cross_badge((n1_r + n2_l) * 0.5, mid_y, palette, window);
    } else if is_live {
        let t = if reduce_motion {
            0.5
        } else {
            (phase_secs / 1.35).fract()
        };
        paint_linear_packet(
            n1_r + 4.0,
            n2_l - 9.0,
            mid_y,
            t,
            palette.brand,
            palette.dark,
            window,
        );
    }

    // 2. Verge Mihomo <-> Verge Tap
    let wire2_style = if is_err_wire2 {
        WireStyle::Error
    } else if is_live {
        WireStyle::Live(palette.brand)
    } else {
        WireStyle::Static
    };
    if is_loopback && !is_err_wire2 {
        paint_horizontal_connector(
            n2_r + 1.0,
            n3_l - 1.0,
            fwd_y,
            true,
            wire2_style,
            palette,
            window,
        );
        let ret_style = if is_live {
            WireStyle::Live(palette.teal)
        } else {
            WireStyle::Static
        };
        paint_horizontal_connector(
            n3_l - 1.0,
            n2_r + 1.0,
            ret_y,
            false,
            ret_style,
            palette,
            window,
        );
        if is_live {
            let t_fwd = if reduce_motion {
                0.5
            } else {
                (phase_secs / 1.25).fract()
            };
            let t_ret = if reduce_motion {
                0.5
            } else {
                (phase_secs / 1.45).fract()
            };
            paint_linear_packet(
                n2_r + 4.0,
                n3_l - 9.0,
                fwd_y,
                t_fwd,
                palette.brand,
                palette.dark,
                window,
            );
            paint_linear_packet(
                n3_l - 4.0,
                n2_r + 9.0,
                ret_y,
                t_ret,
                palette.teal,
                palette.dark,
                window,
            );
        }
    } else {
        paint_horizontal_connector(
            n2_r + 1.0,
            n3_l - 1.0,
            mid_y,
            true,
            wire2_style,
            palette,
            window,
        );
        if is_err_wire2 {
            paint_error_cross_badge((n2_r + n3_l) * 0.5, mid_y, palette, window);
        } else if is_live {
            let t = if reduce_motion {
                0.5
            } else {
                (phase_secs / 1.25).fract()
            };
            paint_linear_packet(
                n2_r + 4.0,
                n3_l - 9.0,
                mid_y,
                t,
                palette.brand,
                palette.dark,
                window,
            );
        }
    }

    // 3. Final Egress connector
    if is_loopback {
        let arc_style = if is_live {
            WireStyle::Live(palette.teal)
        } else {
            WireStyle::Static
        };
        paint_loopback_bottom_arc(
            n2_cx,
            n4_cx,
            card_bot + 1.0,
            arc_y,
            LOOP_ARC_RADIUS,
            arc_style,
            palette,
            window,
        );
        if is_live {
            let base_t = if reduce_motion {
                0.28
            } else {
                (phase_secs / 2.10).fract()
            };
            for offset in [0.0_f32, 0.5_f32] {
                let t = (base_t + offset).fract();
                let pt =
                    sample_loopback_arc(n2_cx, n4_cx, card_bot + 2.0, arc_y, LOOP_ARC_RADIUS, t);
                if t > 0.04 {
                    let tail_pt = sample_loopback_arc(
                        n2_cx,
                        n4_cx,
                        card_bot + 2.0,
                        arc_y,
                        LOOP_ARC_RADIUS,
                        t - 0.035,
                    );
                    paint_packet_tail(tail_pt, palette.teal, window);
                }
                paint_packet_dot(pt, palette.teal, palette.dark, window);
            }
        }
    } else {
        let direct_style = if is_live {
            WireStyle::Live(palette.green)
        } else {
            WireStyle::Static
        };
        paint_horizontal_connector(
            n3_r + 1.0,
            n4_l - 1.0,
            mid_y,
            true,
            direct_style,
            palette,
            window,
        );
        if is_live {
            let t = if reduce_motion {
                0.5
            } else {
                (phase_secs / 0.85).fract()
            };
            paint_linear_packet(
                n3_r + 3.0,
                n4_l - 8.0,
                mid_y,
                t,
                palette.green,
                palette.dark,
                window,
            );
        }
    }
}

#[derive(Clone, Copy)]
enum WireStyle {
    Live(Hsla),
    Static,
    Error,
}

fn paint_dot_grid(bounds: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    let spacing = 20.0_f32;
    let left = f32::from(bounds.left()) + 10.0;
    let top = f32::from(bounds.top()) + 10.0;
    let right = f32::from(bounds.right());
    let bottom = f32::from(bounds.bottom());

    let mut y = top;
    while y < bottom {
        let mut x = left;
        while x < right {
            let dot = Bounds::new(point(px(x), px(y)), size(px(1.5), px(1.5)));
            window.paint_quad(gpui_kit::fill(dot, color).corner_radii(px(0.75)));
            x += spacing;
        }
        y += spacing;
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_horizontal_connector(
    from_x: f32,
    to_x: f32,
    y: f32,
    pointing_right: bool,
    style: WireStyle,
    palette: FlowCanvasPalette,
    window: &mut Window,
) {
    let line_end_x = if pointing_right {
        (to_x - 6.0).max(from_x)
    } else {
        (to_x + 6.0).min(from_x)
    };

    // Subtle grounded base track.
    let mut base = PathBuilder::stroke(px(1.5));
    base.move_to(point(px(from_x), px(y)));
    base.line_to(point(px(line_end_x), px(y)));
    if let Ok(path) = base.build() {
        window.paint_path(path, palette.wire_base);
    }

    let arrow_color = match style {
        WireStyle::Live(color) => {
            let mut glow = PathBuilder::stroke(px(5.0));
            glow.move_to(point(px(from_x), px(y)));
            glow.line_to(point(px(line_end_x), px(y)));
            if let Ok(path) = glow.build() {
                window.paint_path(path, color.opacity(if palette.dark { 0.16 } else { 0.12 }));
            }

            let mut active = PathBuilder::stroke(px(2.0));
            active.move_to(point(px(from_x), px(y)));
            active.line_to(point(px(line_end_x), px(y)));
            if let Ok(path) = active.build() {
                window.paint_path(path, color);
            }
            color
        }
        WireStyle::Static => {
            let mut dashed = PathBuilder::stroke(px(1.8)).dash_array(&[px(4.), px(5.)]);
            dashed.move_to(point(px(from_x), px(y)));
            dashed.line_to(point(px(line_end_x), px(y)));
            if let Ok(path) = dashed.build() {
                window.paint_path(path, palette.wire_muted);
            }
            palette.wire_muted
        }
        WireStyle::Error => {
            let mut dashed = PathBuilder::stroke(px(2.0)).dash_array(&[px(4.), px(4.)]);
            dashed.move_to(point(px(from_x), px(y)));
            dashed.line_to(point(px(line_end_x), px(y)));
            if let Ok(path) = dashed.build() {
                window.paint_path(path, palette.red);
            }
            palette.red
        }
    };

    if pointing_right {
        paint_arrow_right(to_x, y, arrow_color, window);
    } else {
        paint_arrow_left(to_x, y, arrow_color, window);
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_loopback_bottom_arc(
    x1: f32,
    x2: f32,
    y_top: f32,
    y_bot: f32,
    radius: f32,
    style: WireStyle,
    palette: FlowCanvasPalette,
    window: &mut Window,
) {
    let r = radius
        .min((x2 - x1) * 0.25)
        .min((y_bot - y_top) * 0.45)
        .max(2.0);
    let y_end = y_top + 6.0;

    let build_arc = |mut path: PathBuilder| {
        let kappa = r * 0.552_284_8;
        path.move_to(point(px(x1), px(y_top)));
        path.line_to(point(px(x1), px(y_bot - r)));
        path.cubic_bezier_to(
            point(px(x1 + r), px(y_bot)),
            point(px(x1), px(y_bot - r + kappa)),
            point(px(x1 + r - kappa), px(y_bot)),
        );
        path.line_to(point(px(x2 - r), px(y_bot)));
        path.cubic_bezier_to(
            point(px(x2), px(y_bot - r)),
            point(px(x2 - r + kappa), px(y_bot)),
            point(px(x2), px(y_bot - r + kappa)),
        );
        path.line_to(point(px(x2), px(y_end)));
        path.build().ok()
    };

    if let Some(path) = build_arc(PathBuilder::stroke(px(1.5))) {
        window.paint_path(path, palette.wire_base);
    }

    let arrow_color = match style {
        WireStyle::Live(color) => {
            if let Some(path) = build_arc(PathBuilder::stroke(px(5.0))) {
                window.paint_path(path, color.opacity(if palette.dark { 0.16 } else { 0.12 }));
            }
            if let Some(path) = build_arc(PathBuilder::stroke(px(2.0))) {
                window.paint_path(path, color);
            }
            color
        }
        WireStyle::Static => {
            if let Some(path) =
                build_arc(PathBuilder::stroke(px(1.8)).dash_array(&[px(4.), px(5.)]))
            {
                window.paint_path(path, palette.wire_muted);
            }
            palette.wire_muted
        }
        WireStyle::Error => {
            if let Some(path) =
                build_arc(PathBuilder::stroke(px(2.0)).dash_array(&[px(4.), px(4.)]))
            {
                window.paint_path(path, palette.red);
            }
            palette.red
        }
    };

    paint_arrow_up(x2, y_top, arrow_color, window);
}

fn sample_loopback_arc(
    x1: f32,
    x2: f32,
    y_top: f32,
    y_bot: f32,
    radius: f32,
    t: f32,
) -> (f32, f32) {
    let r = radius
        .min((x2 - x1) * 0.25)
        .min((y_bot - y_top) * 0.45)
        .max(2.0);
    let y_end = y_top + 6.0;
    let l1 = (y_bot - r - y_top).max(0.0);
    let l2 = FRAC_PI_2 * r;
    let l3 = ((x2 - r) - (x1 + r)).max(0.0);
    let l4 = FRAC_PI_2 * r;
    let l5 = (y_bot - r - y_end).max(0.0);
    let total = (l1 + l2 + l3 + l4 + l5).max(1.0);
    let mut dist = t.clamp(0.0, 1.0) * total;

    if dist <= l1 {
        return (x1, y_top + dist);
    }
    dist -= l1;
    if dist <= l2 {
        let u = dist / l2;
        let angle = PI - u * FRAC_PI_2;
        return (x1 + r + r * angle.cos(), y_bot - r + r * angle.sin());
    }
    dist -= l2;
    if dist <= l3 {
        return (x1 + r + dist, y_bot);
    }
    dist -= l3;
    if dist <= l4 {
        let u = dist / l4;
        let angle = FRAC_PI_2 - u * FRAC_PI_2;
        return (x2 - r + r * angle.cos(), y_bot - r + r * angle.sin());
    }
    dist -= l4;
    (x2, (y_bot - r - dist).max(y_end))
}

fn paint_arrow_right(tip_x: f32, tip_y: f32, color: Hsla, window: &mut Window) {
    let mut arrow = PathBuilder::fill();
    arrow.move_to(point(px(tip_x), px(tip_y)));
    arrow.line_to(point(px(tip_x - 7.0), px(tip_y - 3.8)));
    arrow.line_to(point(px(tip_x - 7.0), px(tip_y + 3.8)));
    arrow.close();
    if let Ok(path) = arrow.build() {
        window.paint_path(path, color);
    }
}

fn paint_arrow_left(tip_x: f32, tip_y: f32, color: Hsla, window: &mut Window) {
    let mut arrow = PathBuilder::fill();
    arrow.move_to(point(px(tip_x), px(tip_y)));
    arrow.line_to(point(px(tip_x + 7.0), px(tip_y - 3.8)));
    arrow.line_to(point(px(tip_x + 7.0), px(tip_y + 3.8)));
    arrow.close();
    if let Ok(path) = arrow.build() {
        window.paint_path(path, color);
    }
}

fn paint_arrow_up(tip_x: f32, tip_y: f32, color: Hsla, window: &mut Window) {
    let mut arrow = PathBuilder::fill();
    arrow.move_to(point(px(tip_x), px(tip_y)));
    arrow.line_to(point(px(tip_x - 3.8), px(tip_y + 7.0)));
    arrow.line_to(point(px(tip_x + 3.8), px(tip_y + 7.0)));
    arrow.close();
    if let Ok(path) = arrow.build() {
        window.paint_path(path, color);
    }
}

fn paint_linear_packet(
    from_x: f32,
    to_x: f32,
    y: f32,
    t: f32,
    color: Hsla,
    dark: bool,
    window: &mut Window,
) {
    if (to_x - from_x).abs() < 2.0 {
        return;
    }
    let t = t.clamp(0.0, 1.0);
    let x = from_x + (to_x - from_x) * t;
    if t > 0.08 {
        let tail_x = from_x + (to_x - from_x) * (t - 0.08);
        paint_packet_tail((tail_x, y), color, window);
    }
    paint_packet_dot((x, y), color, dark, window);
}

fn paint_packet_tail((x, y): (f32, f32), color: Hsla, window: &mut Window) {
    let tail = Bounds::new(point(px(x - 2.2), px(y - 2.2)), size(px(4.4), px(4.4)));
    window.paint_quad(gpui_kit::fill(tail, color.opacity(0.42)).corner_radii(px(2.2)));
}

fn paint_packet_dot((x, y): (f32, f32), color: Hsla, dark: bool, window: &mut Window) {
    let halo = Bounds::new(point(px(x - 6.0), px(y - 6.0)), size(px(12.0), px(12.0)));
    window.paint_quad(
        gpui_kit::fill(halo, color.opacity(if dark { 0.32 } else { 0.22 })).corner_radii(px(6.0)),
    );
    let core = Bounds::new(point(px(x - 3.25), px(y - 3.25)), size(px(6.5), px(6.5)));
    window.paint_quad(gpui_kit::fill(core, color).corner_radii(px(3.25)));
    let glint = Bounds::new(point(px(x - 1.2), px(y - 1.2)), size(px(2.4), px(2.4)));
    window.paint_quad(gpui_kit::fill(glint, Hsla::white().opacity(0.72)).corner_radii(px(1.2)));
}

fn paint_error_cross_badge(
    cx_pos: f32,
    cy_pos: f32,
    palette: FlowCanvasPalette,
    window: &mut Window,
) {
    let r = 10.5_f32;
    let circle = Bounds::new(
        point(px(cx_pos - r), px(cy_pos - r)),
        size(px(r * 2.0), px(r * 2.0)),
    );
    window.paint_quad(
        gpui_kit::fill(circle, palette.red)
            .corner_radii(px(r))
            .border_widths(px(1.5))
            .border_color(palette.stage_bg),
    );

    let arm = 3.6_f32;
    let mut slash1 = PathBuilder::stroke(px(1.9));
    slash1.move_to(point(px(cx_pos - arm), px(cy_pos - arm)));
    slash1.line_to(point(px(cx_pos + arm), px(cy_pos + arm)));
    if let Ok(path) = slash1.build() {
        window.paint_path(path, Hsla::white());
    }

    let mut slash2 = PathBuilder::stroke(px(1.9));
    slash2.move_to(point(px(cx_pos + arm), px(cy_pos - arm)));
    slash2.line_to(point(px(cx_pos - arm), px(cy_pos + arm)));
    if let Ok(path) = slash2.build() {
        window.paint_path(path, Hsla::white());
    }
}

fn render_canvas_footnote(
    visual_state: RoutingVisualState,
    captured_count: i64,
    req_per_min: usize,
    lang: Lang,
    mono: &SharedString,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    let dark = cx.theme().is_dark();
    let fg = ink(c::FOREGROUND, cx);
    let muted_fg = ink(c::MUTED_FOREGROUND, cx);
    let danger_fg = ink(c::DESTRUCTIVE_TEXT, cx);
    let calm_look = cell_ui::Look::new()
        .fill(ink(c::CARD, cx))
        .border(line::HAIRLINE, ink(c::HAIRLINE_SUBTLE, cx))
        .clip();
    let broken_look = cell_ui::Look::new()
        .fill(ink_alpha(c::DESTRUCTIVE, if dark { 0.14 } else { 0.08 }, cx))
        .border(line::HAIRLINE, ink_alpha(c::DESTRUCTIVE, 0.28, cx))
        .clip();
    let base_row = h_flex()
        .debug_selector(|| "mitm-routing-footnote".into())
        .w_full()
        .px_n(space::_16)
        .py_n(space::_10)
        .gap_2p5()
        .items_center()
        .justify_between()
        .type_style(style::LABEL);

    match visual_state {
        RoutingVisualState::Live => base_row
            .squircle_look(radius::CARD, calm_look)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .size(px(7.))
                            .rounded(px(999.))
                            .bg(cx.theme().success)
                            .flex_shrink_0(),
                    )
                    .child(
                        cell_bridge::fade_text(
                            tr(lang, "mitm.routing.footnote_live"),
                            style::LABEL,
                            false,
                            fg,
                            cx,
                        )
                        .flex_1(),
                    ),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_3()
                    .font_family(mono.clone())
                    .type_style(style::CAPTION.tabular())
                    .text_color(muted_fg)
                    .child(i18n::fmt(
                        lang,
                        "mitm.routing.footnote_captured",
                        &[("count", &captured_count.to_string())],
                    ))
                    .when(req_per_min > 0, |row| {
                        row.child(i18n::fmt(
                            lang,
                            "mitm.routing.footnote_rate",
                            &[("rate", &req_per_min.to_string())],
                        ))
                    }),
            )
            .into_any_element(),
        RoutingVisualState::Idle => base_row
            .squircle_look(radius::CARD, calm_look)
            .child(
                cell_bridge::fade_text(
                    tr(lang, "mitm.routing.footnote_idle"),
                    style::LABEL,
                    false,
                    muted_fg,
                    cx,
                )
                .flex_1(),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(mono.clone())
                    .type_style(style::CAPTION.tabular())
                    .text_color(muted_fg)
                    .child(i18n::fmt(
                        lang,
                        "mitm.routing.footnote_captured",
                        &[("count", &captured_count.to_string())],
                    )),
            )
            .into_any_element(),
        RoutingVisualState::Broken(RoutingLinkError::NoEntry) => base_row
            .squircle_look(radius::CARD, broken_look)
            .child(
                cell_bridge::fade_text(
                    tr(lang, "mitm.routing.error_no_entry"),
                    style::LABEL,
                    false,
                    danger_fg,
                    cx,
                )
                .flex_1(),
            )
            .child(
                Button::new("mitm-routing-fix-enable-sysproxy")
                    .debug_selector(|| "mitm-routing-fix-enable-sysproxy".into())
                    .outline()
                    .cursor_pointer()
                    .xsmall()
                    .label(tr(lang, "mitm.routing.action_enable_sysproxy"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dispatch(UiAction::SetSystemProxy { enabled: true }, cx);
                    })),
            )
            .into_any_element(),
        RoutingVisualState::Broken(RoutingLinkError::GlobalModeConflict) => base_row
            .squircle_look(radius::CARD, broken_look)
            .child(
                cell_bridge::fade_text(
                    tr(lang, "mitm.routing.error_global_mode"),
                    style::LABEL,
                    false,
                    danger_fg,
                    cx,
                )
                .flex_1(),
            )
            .child(
                Button::new("mitm-routing-fix-rule-mode")
                    .debug_selector(|| "mitm-routing-fix-rule-mode".into())
                    .outline()
                    .cursor_pointer()
                    .xsmall()
                    .label(tr(lang, "mitm.routing.action_switch_rule_mode"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dispatch(UiAction::SetMode(RunMode::Rule), cx);
                    })),
            )
            .into_any_element(),
        RoutingVisualState::Broken(RoutingLinkError::DirectModeConflict) => base_row
            .squircle_look(radius::CARD, broken_look)
            .child(
                cell_bridge::fade_text(
                    tr(lang, "mitm.routing.error_direct_mode"),
                    style::LABEL,
                    false,
                    danger_fg,
                    cx,
                )
                .flex_1(),
            )
            .child(
                Button::new("mitm-routing-fix-direct-rule-mode")
                    .debug_selector(|| "mitm-routing-fix-direct-rule-mode".into())
                    .outline()
                    .cursor_pointer()
                    .xsmall()
                    .label(tr(lang, "mitm.routing.action_switch_rule_mode"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dispatch(UiAction::SetMode(RunMode::Rule), cx);
                    })),
            )
            .into_any_element(),
        RoutingVisualState::Stopped => base_row
            .squircle_look(radius::CARD, calm_look)
            .child(
                cell_bridge::fade_text(
                    tr(lang, "mitm.routing.footnote_stopped"),
                    style::LABEL,
                    false,
                    muted_fg,
                    cx,
                )
                .flex_1(),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(mono.clone())
                    .type_style(style::CAPTION)
                    .text_color(muted_fg)
                    .child(tr(lang, "mitm.routing.footnote_stopped_tag")),
            )
            .into_any_element(),
    }
}

fn render_upstream_quick_toggle(
    current: TapUpstreamMode,
    disabled: bool,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    const MODES: [TapUpstreamMode; 2] = [TapUpstreamMode::MihomoLoopback, TapUpstreamMode::Direct];
    let mode_key = |mode: TapUpstreamMode| -> &'static str {
        match mode {
            TapUpstreamMode::MihomoLoopback => "loopback",
            TapUpstreamMode::Direct => "direct",
        }
    };
    let items: Vec<SegmentItem> = MODES
        .into_iter()
        .map(|mode| {
            let label_key = match mode {
                TapUpstreamMode::MihomoLoopback => "mitm.routing.upstream_loopback_short",
                TapUpstreamMode::Direct => "mitm.routing.upstream_direct_short",
            };
            SegmentItem::new(mode_key(mode), tr(lang, label_key))
        })
        .collect();
    let entity = cx.entity();
    div()
        .id("mitm-routing-upstream-toggle")
        .debug_selector(|| "mitm-routing-upstream-toggle".into())
        .relative()
        .flex_shrink_0()
        .w(px(196.))
        .child(
            Segmented::new("mitm-routing-upstream-segmented", items, mode_key(current))
                .glass(true)
                .full_width()
                .disabled(disabled)
                .on_change(move |value, window, cx| {
                    let mode = if value.as_ref() == "direct" {
                        TapUpstreamMode::Direct
                    } else {
                        TapUpstreamMode::MihomoLoopback
                    };
                    entity.update(cx, |this, cx| {
                        switch_upstream_mode(this, mode, window, cx);
                    });
                }),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_row()
                .children(MODES.map(|mode| {
                    let id = match mode {
                        TapUpstreamMode::MihomoLoopback => "mitm-routing-upstream-loopback",
                        TapUpstreamMode::Direct => "mitm-routing-upstream-direct",
                    };
                    div()
                        .flex_1()
                        .h_full()
                        .debug_selector(move || id.into())
                })),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_capture_rules_section(
    config: &TapCaptureConfig,
    clean_rules: &[TapDslRule],
    sysproxy_bypass: &[String],
    quick_input: Entity<InputState>,
    busy: bool,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    let show_bypass_chips =
        config.scope_mode == TapScopeMode::AllHttp && !config.bypass_hosts.is_empty();
    let entity = cx.entity();
    let mut quick_rows: Vec<AnyElement> = Vec::with_capacity(2);
    quick_rows.push(
        h_flex()
            .w_full()
            .min_h(px(QUICK_ADD_CONTROL_HEIGHT))
            .px_n(space::_20)
            .py_n(space::_12)
            .items_center()
            .gap_2()
            .child(
                div()
                    .debug_selector(|| "mitm-routing-quick-add-input".into())
                    .flex()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .child(CellInput::new(&quick_input).disabled(busy)),
            )
            .child(
                div()
                    .debug_selector(|| "mitm-routing-quick-add-btn".into())
                    .flex_shrink_0()
                    .child(
                        CellButton::new("mitm-routing-quick-add-btn")
                            .variant(ButtonVariant::Primary)
                            .size(ControlSize::Small)
                            .disabled(busy)
                            .leading(CellIcon::Plus)
                            .label(tr(lang, "mitm.routing.add_domain"))
                            .on_click(move |_, window, cx| {
                                entity.update(cx, |this, cx| {
                                    quick_add_target_domain(this, window, cx);
                                });
                            }),
                    ),
            )
            .into_any_element(),
    );
    if show_bypass_chips {
        let mut chips = h_flex()
            .w_full()
            .px_n(space::_20)
            .py_n(space::_10)
            .items_center()
            .gap_1p5()
            .flex_wrap();
        for bypass in &config.bypass_hosts {
            chips = chips.child(
                div()
                    .max_w(px(220.))
                    .px_n(space::_6)
                    .py_n(space::_2)
                    .squircle_look(
                        radius::SM,
                        cell_ui::Look::new().fill(ink(c::MUTED, cx)).clip(),
                    )
                    .child(cell_bridge::fade_text(
                        format!("!{bypass}"),
                        style::CAPTION,
                        true,
                        ink(c::MUTED_FOREGROUND, cx),
                        cx,
                    )),
            );
        }
        quick_rows.push(chips.into_any_element());
    }

    v_flex()
        .debug_selector(|| "mitm-routing-quick-add".into())
        .w_full()
        .px_n(QUICK_ADD_PAD_X)
        .py_n(space::_14)
        .gap_n(space::_12)
        .child(cell_bridge::cell_list_group(None, None, quick_rows, cx))
        .child(render_clean_rules_table(
            config,
            clean_rules,
            sysproxy_bypass,
            busy,
            lang,
            cx,
        ))
}

#[allow(clippy::too_many_arguments)]
fn render_clean_rules_table(
    config: &TapCaptureConfig,
    clean_rules: &[TapDslRule],
    sysproxy_bypass: &[String],
    busy: bool,
    lang: Lang,
    cx: &mut Context<MainView>,
) -> impl IntoElement {
    let fg = ink(c::FOREGROUND, cx);
    let muted_fg = ink(c::MUTED_FOREGROUND, cx);

    if clean_rules.is_empty() {
        let empty_row = v_flex()
            .w_full()
            .px_n(space::_20)
            .py_n(space::_20)
            .gap_1()
            .child(
                div()
                    .type_style(style::BASE)
                    .text_color(fg)
                    .child(tr(lang, "mitm.routing.empty_rules_title")),
            )
            .child(
                div()
                    .type_style(style::NOTE)
                    .text_color(muted_fg)
                    .child(tr(lang, "mitm.routing.empty_rules_desc")),
            )
            .into_any_element();
        return v_flex()
            .debug_selector(|| "mitm-routing-rules-list".into())
            .w_full()
            .child(cell_bridge::cell_list_group(None, None, vec![empty_row], cx));
    }

    let mut rows: Vec<AnyElement> = Vec::with_capacity(clean_rules.len());
    for (idx, rule) in clean_rules.iter().enumerate() {
        let rule_badge = match rule.kind {
            TapDslRuleKind::QuicReject => Badge::new("QUIC").variant(BadgeVariant::Warning),
            _ => Badge::new(tr(lang, "mitm.routing.tag_capture")).variant(BadgeVariant::Tinted),
        };
        let target_color = if rule.target == "REJECT" {
            ink(c::DESTRUCTIVE_TEXT, cx)
        } else {
            ink(c::PRIMARY, cx)
        };
        let removable = rule.raw_entry.clone().map(|entry| (rule.kind, entry));
        let quic_hint = (rule.kind == TapDslRuleKind::QuicReject)
            .then(|| tr(lang, "mitm.routing.quic_fallback_hint"));
        let all_http_bypass_note = (rule.kind == TapDslRuleKind::AllTlsPorts
            && !config.bypass_hosts.is_empty())
        .then(|| {
            i18n::fmt(
                lang,
                "mitm.routing.bypass_count",
                &[("count", &config.bypass_hosts.len().to_string())],
            )
        });
        let conflicts = if matches!(
            rule.kind,
            TapDslRuleKind::Domain | TapDslRuleKind::DomainSuffix
        ) {
            rule.raw_entry
                .as_deref()
                .map(|domain| {
                    find_domain_bypass_conflicts(domain, sysproxy_bypass, &config.bypass_hosts)
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        rows.push(
            h_flex()
                .w_full()
                .px_n(space::_20)
                .py_n(space::_10)
                .gap_2p5()
                .items_center()
                .justify_between()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .child(rule_badge)
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap_1p5()
                                .overflow_hidden()
                                .child(cell_bridge::fade_text(
                                    rule.matcher.clone(),
                                    style::LABEL,
                                    true,
                                    fg,
                                    cx,
                                ))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .mono()
                                        .type_style(style::LABEL)
                                        .text_color(muted_fg)
                                        .child("->"),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .mono()
                                        .type_style(style::LABEL)
                                        .text_color(target_color)
                                        .child(rule.target.clone()),
                                )
                                .when_some(quic_hint, |r, hint| {
                                    r.child(
                                        div()
                                            .flex_shrink_0()
                                            .type_style(style::CAPTION)
                                            .text_color(muted_fg)
                                            .child(hint),
                                    )
                                }),
                        ),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_1p5()
                        .when_some(all_http_bypass_note, |r, note| {
                            r.child(
                                div()
                                    .px_n(CONFLICT_PILL_PAD_X)
                                    .py_n(PILL_PAD_Y)
                                    .rounded(px(999.))
                                    .bg(ink(c::MUTED, cx))
                                    .type_style(style::CAPTION)
                                    .text_color(muted_fg)
                                    .child(note),
                            )
                        })
                        .children(conflicts.into_iter().enumerate().map(|(c_idx, conflict)| {
                            let (badge_label, tooltip_text) = match conflict.kind {
                                BypassConflictKind::SystemProxy => (
                                    tr(lang, "mitm.routing.conflict_sysproxy_badge"),
                                    i18n::fmt(
                                        lang,
                                        "mitm.routing.conflict_sysproxy_tooltip",
                                        &[("pattern", &conflict.pattern)],
                                    ),
                                ),
                                BypassConflictKind::TapBypass => (
                                    tr(lang, "mitm.routing.conflict_tap_bypass_badge"),
                                    i18n::fmt(
                                        lang,
                                        "mitm.routing.conflict_tap_bypass_tooltip",
                                        &[("pattern", &conflict.pattern)],
                                    ),
                                ),
                            };
                            h_flex()
                                .id(SharedString::from(format!(
                                    "mitm-routing-rule-conflict-{idx}-{c_idx}"
                                )))
                                .flex_shrink_0()
                                .cursor_default()
                                .child(
                                    Badge::new(badge_label)
                                        .variant(BadgeVariant::Warning)
                                        .icon(CellIcon::TriangleAlert),
                                )
                                .tooltip(move |window, cx| {
                                    Tooltip::new(tooltip_text.clone()).build(window, cx)
                                })
                        }))
                        .when_some(removable, |r, (kind, entry)| {
                            let btn_id = format!("mitm-routing-remove-rule-{idx}");
                            let entity = cx.entity();
                            r.child(
                                CellButton::new(SharedString::from(btn_id))
                                    .variant(ButtonVariant::Icon)
                                    .icon(CellIcon::Close)
                                    .icon_size(I::SM)
                                    .disabled(busy)
                                    .on_click(move |_, window, cx| {
                                        entity.update(cx, |this, cx| {
                                            remove_target_and_dispatch(
                                                this, kind, &entry, window, cx,
                                            );
                                        });
                                    }),
                            )
                        }),
                )
                .into_any_element(),
        );
    }

    v_flex()
        .debug_selector(|| "mitm-routing-rules-list".into())
        .w_full()
        .child(cell_bridge::cell_list_group(None, None, rows, cx))
}

pub(super) fn quick_add_target_domain(
    view: &mut MainView,
    window: &mut Window,
    cx: &mut Context<MainView>,
) {
    let lang = view.lang();
    let raw = view
        .mitm_page
        .read(cx)
        .routing_quick_target
        .read(cx)
        .value()
        .to_string();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    let current = view.state.tap_status.config.clone();
    match append_target_domain(&current, trimmed) {
        Ok(Some(config)) => {
            view.mitm_page.update(cx, |page, cx| {
                page.routing_quick_target
                    .update(cx, |input, cx| input.set_value("", window, cx));
                cx.notify();
            });
            view.dispatch(UiAction::UpdateTapConfig { config }, cx);
        }
        Ok(None) => {
            view.mitm_page.update(cx, |page, cx| {
                page.routing_quick_target
                    .update(cx, |input, cx| input.set_value("", window, cx));
                cx.notify();
            });
            window.push_notification(
                Notification::info(tr(lang, "mitm.routing.target_exists")),
                cx,
            );
        }
        Err(error) => {
            window.push_notification(Notification::error(error.message), cx);
        }
    }
}

fn remove_target_and_dispatch(
    view: &mut MainView,
    kind: TapDslRuleKind,
    raw_entry: &str,
    _window: &mut Window,
    cx: &mut Context<MainView>,
) {
    let config = remove_target_entry(&view.state.tap_status.config, kind, raw_entry);
    view.dispatch(UiAction::UpdateTapConfig { config }, cx);
}

fn switch_upstream_mode(
    view: &mut MainView,
    mode: TapUpstreamMode,
    _window: &mut Window,
    cx: &mut Context<MainView>,
) {
    if view.state.tap_status.config.upstream_mode == mode {
        return;
    }
    let mut config = view.state.tap_status.config.normalized();
    config.upstream_mode = mode;
    view.dispatch(UiAction::UpdateTapConfig { config }, cx);
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn sample_flow(id: i64, created_at: &str) -> TapFlowSummary {
        TapFlowSummary {
            diagnostics: Default::default(),
            id,
            commit_seq: id,
            method: "GET".to_owned(),
            scheme: "https".to_owned(),
            host: "shop.example.com".to_owned(),
            path: "/api/order".to_owned(),
            status: 200,
            protocol: "HTTP/2".to_owned(),
            content_type: "application/json".to_owned(),
            req_size: 64,
            res_size: 256,
            duration_ms: 18,
            is_websocket: false,
            ws_frame_count: 0,
            is_sse: false,
            sse_event_count: 0,
            matched_rules: Vec::new(),
            created_at: created_at.to_owned(),
        }
    }

    #[test]
    fn detect_traffic_entry_covers_all_four_combinations() {
        assert_eq!(detect_traffic_entry(false, false), TrafficEntryMode::None);
        assert_eq!(
            detect_traffic_entry(true, false),
            TrafficEntryMode::SystemProxy
        );
        assert_eq!(detect_traffic_entry(false, true), TrafficEntryMode::Tun);
        assert_eq!(detect_traffic_entry(true, true), TrafficEntryMode::Both);
    }

    #[test]
    fn routing_visual_state_prioritizes_stopped_errors_live_and_idle() {
        // Stopped always stays in calm preview mode.
        assert_eq!(
            routing_visual_state(false, false, false, Some(RunMode::Global), true),
            RoutingVisualState::Stopped
        );
        // Running with neither System Proxy nor TUN reports broken entry.
        assert_eq!(
            routing_visual_state(true, false, false, Some(RunMode::Rule), true),
            RoutingVisualState::Broken(RoutingLinkError::NoEntry)
        );
        // Running in Global or Direct mode reports mode conflict on Mihomo -> Tap.
        assert_eq!(
            routing_visual_state(true, true, false, Some(RunMode::Global), true),
            RoutingVisualState::Broken(RoutingLinkError::GlobalModeConflict)
        );
        assert_eq!(
            routing_visual_state(true, false, true, Some(RunMode::Direct), false),
            RoutingVisualState::Broken(RoutingLinkError::DirectModeConflict)
        );
        // Running with healthy entry + Rule mode switches cleanly between Live and Idle.
        assert_eq!(
            routing_visual_state(true, true, false, Some(RunMode::Rule), true),
            RoutingVisualState::Live
        );
        assert_eq!(
            routing_visual_state(true, false, true, Some(RunMode::Rule), false),
            RoutingVisualState::Idle
        );
    }

    #[test]
    fn format_clean_routing_rules_hides_verge_tap_return_and_internal_proxy_name() {
        let config = TapCaptureConfig {
            scope_mode: TapScopeMode::Targeted,
            upstream_mode: TapUpstreamMode::Direct,
            domains: vec!["shop.example.com".into(), "*.example.net".into()],
            processes: vec!["curl".into()],
            bypass_hosts: Vec::new(),
            block_quic: true,
            clear_on_start: true,
            storage_mb: 256,
        };
        let rules = format_clean_routing_rules(&config);
        let lines: Vec<String> = rules.iter().map(TapDslRule::display_line).collect();
        assert_eq!(
            lines,
            vec![
                "UDP :443  ->  REJECT",
                "DOMAIN shop.example.com  ->  Verge Tap",
                "DOMAIN-SUFFIX example.net  ->  Verge Tap",
                "PROCESS curl  ->  Verge Tap",
            ]
        );
        for line in &lines {
            assert!(
                !line.contains(TAP_RETURN_LISTENER_NAME),
                "clean DSL must not expose internal return listener: {line}"
            );
            assert!(
                !line.contains(TAP_PROXY_NAME),
                "clean DSL must not expose hyphenated internal proxy name: {line}"
            );
        }

        let all_http = TapCaptureConfig {
            scope_mode: TapScopeMode::AllHttp,
            upstream_mode: TapUpstreamMode::Direct,
            bypass_hosts: vec!["*.apple.com".into()],
            block_quic: true,
            ..TapCaptureConfig::default()
        };
        let all_lines: Vec<String> = format_clean_routing_rules(&all_http)
            .iter()
            .map(TapDslRule::display_line)
            .collect();
        assert_eq!(
            all_lines,
            vec!["UDP :443  ->  REJECT", "TCP :443,:8443  ->  Verge Tap"]
        );
    }

    #[test]
    fn has_recent_flow_activity_and_rate_respect_time_windows() {
        let now = DateTime::parse_from_rfc3339("2026-12-25T10:00:10Z")
            .unwrap()
            .with_timezone(&Utc);
        let fresh = sample_flow(3, "2026-12-25T10:00:08Z");
        let stale = sample_flow(2, "2026-12-25T09:59:50Z");
        let old = sample_flow(1, "2026-12-25T09:55:00Z");

        let mut times = FlowTimestamps::default();
        assert_eq!(
            times.activity(&[fresh.clone(), stale.clone(), old.clone()], now),
            (true, 2)
        );
        assert_eq!(
            times.activity(&[stale.clone(), old.clone()], now),
            (false, 1)
        );
        assert_eq!(
            times.activity(&[sample_flow(4, "not-a-timestamp")], now),
            (false, 0)
        );
        assert_eq!(times.activity(&[fresh, stale, old], now), (true, 2));
    }

    #[test]
    fn cached_flow_timestamps_expire_and_refresh_when_an_id_is_reused() {
        let now = DateTime::parse_from_rfc3339("2026-12-25T10:00:10Z")
            .unwrap()
            .with_timezone(&Utc);
        let mut times = FlowTimestamps::default();
        let mut flows = [sample_flow(1, "2026-12-25T10:00:09Z")];
        assert_eq!(times.activity(&flows, now), (true, 1));
        assert_eq!(
            times.activity(&flows, now + chrono::Duration::seconds(4)),
            (false, 1)
        );
        assert_eq!(
            times.activity(&flows, now + chrono::Duration::seconds(60)),
            (false, 0)
        );
        flows[0].created_at = "invalid".into();
        assert_eq!(times.activity(&flows, now), (false, 0));
        assert_eq!(times.activity(&[], now), (false, 0));
        assert!(times.by_id.is_empty());
    }

    #[test]
    fn motion_tracker_transitions_cleanly_between_idle_live_and_stopped() {
        let t0 = Instant::now();
        let mut tracker = RoutingMotionTracker::new(t0);

        // Starting without recent traffic stays idle (zero frame burn).
        assert!(tracker.observe(true, 10, false, t0).1.is_none());

        // New commit_seq triggers live animation window.
        let t1 = t0 + Duration::from_secs(1);
        let deadline = tracker.observe(true, 11, false, t1).1;
        assert!(deadline.is_some());

        // Still live inside the 4s window.
        let t2 = t1 + Duration::from_secs(2);
        assert!(tracker.observe(true, 11, false, t2).1.is_some());

        // Expires back to idle once 4s elapse without new traffic.
        let t3 = t1 + LIVE_TRAFFIC_WINDOW + Duration::from_millis(50);
        assert!(tracker.observe(true, 11, false, t3).1.is_none());
        assert!(tracker.claim_expiry_notify());
        assert!(!tracker.claim_expiry_notify());

        // Expired window stays idle even if a borderline flow timestamp is still passed.
        assert!(tracker.observe(true, 11, true, t3).1.is_none());

        // Clearing flows (seq -> 0) drops immediately to idle without recent timestamps.
        assert!(tracker.observe(true, 12, false, t3).1.is_some());
        assert!(tracker.observe(true, 0, false, t3).1.is_none());

        // Stopping clears session tracking cleanly.
        assert!(tracker.observe(false, 11, true, t3).1.is_none());
    }

    #[test]
    fn loopback_arc_sampler_and_column_fractions_stay_geometrically_aligned() {
        let total = N1_W + G1_W + N2_W + G2_W + N3_W + G3_W + N4_W;
        assert!(
            (total - 1.0).abs() < 1e-6,
            "column fractions must sum to 1.0"
        );

        let start = sample_loopback_arc(200.0, 600.0, 100.0, 138.0, 12.0, 0.0);
        let mid = sample_loopback_arc(200.0, 600.0, 100.0, 138.0, 12.0, 0.5);
        let end = sample_loopback_arc(200.0, 600.0, 100.0, 138.0, 12.0, 1.0);

        assert!((start.0 - 200.0).abs() < 1e-3 && (start.1 - 100.0).abs() < 1e-3);
        assert!((mid.1 - 138.0).abs() < 1e-3 && mid.0 > 220.0 && mid.0 < 580.0);
        assert!((end.0 - 600.0).abs() < 1e-3 && (end.1 - 106.0).abs() < 1e-3);
    }
}
