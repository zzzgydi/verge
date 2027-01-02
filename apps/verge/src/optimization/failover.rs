use std::{
    collections::HashMap,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use super::{Plan, Report, checks, error, sanitize_label};
use crate::{
    domain::{AppError, ErrorCode, ProxyGroup, ProxySnapshot, RunMode, apply_tailscale_exit_nodes},
    mihomo::{ControllerTransport, MihomoClient},
};

pub const DEFAULT_FAILURE_THRESHOLD: u8 = 2;
pub const MIN_FAILURE_THRESHOLD: u8 = 2;
pub const MAX_FAILURE_THRESHOLD: u8 = 10;
pub const DEFAULT_COOLDOWN_SECS: u64 = 300;
pub const MIN_COOLDOWN_SECS: u64 = 60;
pub const MAX_COOLDOWN_SECS: u64 = 3600;
pub const MAX_TARGET_GROUPS: usize = 8;
pub const MAX_FAILOVER_HISTORY: usize = 24;
const MAX_CANDIDATE_PROBES: usize = 4;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct FailoverPolicy {
    pub enabled: bool,
    /// Empty means follow the active primary Selector group for the current run mode.
    pub target_groups: Vec<String>,
    /// Consecutive full dual-probe failures required before switching.
    pub failure_threshold: u8,
    /// Minimum seconds between automatic switches on the same group.
    pub cooldown_secs: u64,
}

impl Default for FailoverPolicy {
    fn default() -> Self {
        Self {
            enabled: false,
            target_groups: Vec::new(),
            failure_threshold: DEFAULT_FAILURE_THRESHOLD,
            cooldown_secs: DEFAULT_COOLDOWN_SECS,
        }
    }
}

impl FailoverPolicy {
    pub fn validate(&self) -> Result<(), AppError> {
        if !(MIN_FAILURE_THRESHOLD..=MAX_FAILURE_THRESHOLD).contains(&self.failure_threshold) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "failover failure threshold must be between {MIN_FAILURE_THRESHOLD} and {MAX_FAILURE_THRESHOLD}"
                ),
            ));
        }
        if !(MIN_COOLDOWN_SECS..=MAX_COOLDOWN_SECS).contains(&self.cooldown_secs) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "failover cooldown must be between {MIN_COOLDOWN_SECS} and {MAX_COOLDOWN_SECS} seconds"
                ),
            ));
        }
        if self.target_groups.len() > MAX_TARGET_GROUPS {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("failover supports at most {MAX_TARGET_GROUPS} target groups"),
            ));
        }
        for group in &self.target_groups {
            let trimmed = group.trim();
            if trimmed.is_empty()
                || trimmed.len() > 96
                || trimmed != group
                || sanitize_label(trimmed) != trimmed
            {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "failover target group name is invalid",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct FailoverEvent {
    pub id: String,
    pub timestamp: u64,
    pub group: String,
    pub previous: String,
    pub selected: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    #[serde(default)]
    pub reverted: bool,
}

#[derive(Clone, Default)]
pub(crate) struct FailoverTracker {
    consecutive_failures: HashMap<String, (String, u8)>,
    last_switch_at: HashMap<String, u64>,
    candidate_cursor: HashMap<String, usize>,
}

impl FailoverTracker {
    pub fn reset_failures(&mut self) {
        self.consecutive_failures.clear();
    }

    pub fn merge_from(&mut self, updated: &FailoverTracker) {
        self.consecutive_failures
            .clone_from(&updated.consecutive_failures);
        self.candidate_cursor.clone_from(&updated.candidate_cursor);
        for (group, ts) in &updated.last_switch_at {
            self.last_switch_at
                .entry(group.clone())
                .and_modify(|existing| *existing = (*existing).max(*ts))
                .or_insert(*ts);
        }
    }

    pub fn seed_from_history(&mut self, history: &[FailoverEvent]) {
        for event in history {
            self.last_switch_at
                .entry(event.group.clone())
                .and_modify(|ts| *ts = (*ts).max(event.timestamp))
                .or_insert(event.timestamp);
        }
    }

    pub fn record_probe_outcome(&mut self, group: &str, active_node: &str, any_passed: bool) -> u8 {
        if any_passed {
            self.consecutive_failures.remove(group);
            return 0;
        }
        let entry = self
            .consecutive_failures
            .entry(group.to_owned())
            .or_insert_with(|| (active_node.to_owned(), 0));
        if entry.0 != active_node {
            active_node.clone_into(&mut entry.0);
            entry.1 = 1;
        } else {
            entry.1 = entry.1.saturating_add(1);
        }
        entry.1
    }

    pub fn in_cooldown(&self, group: &str, now_ts: u64, cooldown_secs: u64) -> bool {
        self.last_switch_at
            .get(group)
            .is_some_and(|last| now_ts.saturating_sub(*last) < cooldown_secs)
    }

    pub fn mark_switched(&mut self, group: &str, now_ts: u64) {
        self.consecutive_failures.remove(group);
        self.last_switch_at.insert(group.to_owned(), now_ts);
    }

    pub fn next_candidates(
        &mut self,
        group: &str,
        eligible: &[String],
        limit: usize,
    ) -> Vec<String> {
        if eligible.is_empty() || limit == 0 {
            return Vec::new();
        }
        let len = eligible.len();
        let cursor = self.candidate_cursor.get(group).copied().unwrap_or(0) % len;
        let count = limit.min(len);
        let selected: Vec<String> = (0..count)
            .map(|offset| eligible[(cursor + offset) % len].clone())
            .collect();
        self.candidate_cursor
            .insert(group.to_owned(), (cursor + count) % len);
        selected
    }
}

pub(crate) fn resolve_target_groups<'a>(
    proxies: &'a ProxySnapshot,
    mode: RunMode,
    policy: &FailoverPolicy,
    preferred_groups: &[String],
    active_rule_targets: Option<&[String]>,
) -> Vec<&'a ProxyGroup> {
    if mode == RunMode::Direct {
        return Vec::new();
    }
    fn push_unique<'a>(resolved: &mut Vec<&'a ProxyGroup>, group: &'a ProxyGroup) {
        if !resolved.iter().any(|existing| existing.name == group.name) {
            resolved.push(group);
        }
    }

    let mut resolved: Vec<&'a ProxyGroup> = Vec::new();
    if !policy.target_groups.is_empty() {
        for name in &policy.target_groups {
            if let Some(group) = checks::resolve_active_selector_on_chain(proxies, name) {
                push_unique(&mut resolved, group);
            }
        }
        return resolved;
    }
    if mode == RunMode::Global {
        return checks::resolve_active_selector_on_chain(proxies, "GLOBAL")
            .into_iter()
            .collect();
    }
    if let Some(rule_targets) = active_rule_targets {
        for target in rule_targets {
            if target != "GLOBAL"
                && let Some(group) = checks::resolve_active_selector_on_chain(proxies, target)
            {
                push_unique(&mut resolved, group);
                if resolved.len() >= MAX_TARGET_GROUPS {
                    break;
                }
            }
        }
        return resolved;
    }
    for name in preferred_groups {
        if name != "GLOBAL"
            && let Some(group) = checks::resolve_active_selector_on_chain(proxies, name)
        {
            return vec![group];
        }
    }
    proxies
        .groups
        .iter()
        .find(|group| {
            group.name != "GLOBAL" && checks::selected_group(proxies, &group.name).is_some()
        })
        .into_iter()
        .collect()
}

fn average_delay(report: &Report, node: &str) -> Option<u32> {
    let mut sum = 0u64;
    let mut count = 0u64;
    for m in &report.measurements {
        if m.node == node
            && let Some(ms) = m.delay_ms
        {
            sum += u64::from(ms);
            count += 1;
        }
    }
    (count > 0).then(|| (sum / count) as u32)
}

/// Evaluate one Smart Failover cycle. Performs dual-target probes on target Selector group(s),
/// enforces consecutive failure threshold + cooldown, picks the lowest-latency healthy candidate,
/// and switches strictly via `checks::apply_verified` (auto-rolling back on failed verification).
#[allow(clippy::too_many_arguments)]
pub(crate) fn evaluate_failover_cycle<T: ControllerTransport>(
    client: &mut MihomoClient<T>,
    policy: &FailoverPolicy,
    tracker: &mut FailoverTracker,
    now_ts: u64,
    profile_id: Option<String>,
    preferred_groups: &[String],
    active_rule_targets: Option<&[String]>,
    tailscale_exit_nodes: &HashMap<String, bool>,
    baseline_fn: impl Fn(&ProxySnapshot, RunMode) -> Result<String, AppError>,
    mut intent_fn: impl FnMut() -> Result<(), AppError>,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<Option<FailoverEvent>, AppError> {
    if !policy.enabled {
        return Ok(None);
    }
    let mode = client.mode()?;
    let mut proxies = client.proxy_groups()?;
    apply_tailscale_exit_nodes(&mut proxies, tailscale_exit_nodes);
    let baseline = baseline_fn(&proxies, mode)?;
    let targets: Vec<(String, String, Vec<String>)> = resolve_target_groups(
        &proxies,
        mode,
        policy,
        preferred_groups,
        active_rule_targets,
    )
    .into_iter()
    .filter_map(|group| {
        let active = group.selected.clone()?;
        Some((group.name.clone(), active, group.members.clone()))
    })
    .collect();

    for (group_name, active_node, members) in targets {
        if cancel.load(Ordering::Relaxed) || Instant::now() + Duration::from_secs(5) > deadline {
            break;
        }
        let mut probe_report = Report::default();
        checks::measure(client, &active_node, &mut probe_report, cancel, deadline);
        if probe_report.partial || cancel.load(Ordering::Relaxed) {
            continue;
        }
        let any_passed = probe_report
            .measurements
            .iter()
            .any(|m| m.node == active_node && m.delay_ms.is_some());
        let failures = tracker.record_probe_outcome(&group_name, &active_node, any_passed);
        if failures < policy.failure_threshold
            || tracker.in_cooldown(&group_name, now_ts, policy.cooldown_secs)
        {
            continue;
        }

        let mut best_candidate: Option<(String, u32)> = None;
        let eligible_candidates: Vec<String> = members
            .iter()
            .filter(|node| *node != &active_node && checks::eligible(&proxies, node))
            .cloned()
            .collect();
        let sampled =
            tracker.next_candidates(&group_name, &eligible_candidates, MAX_CANDIDATE_PROBES);
        for candidate in &sampled {
            if cancel.load(Ordering::Relaxed) || Instant::now() + Duration::from_secs(5) > deadline
            {
                break;
            }
            let mut cand_report = Report::default();
            checks::measure(client, candidate, &mut cand_report, cancel, deadline);
            if checks::healthy(&cand_report, candidate)
                && let Some(avg_ms) = average_delay(&cand_report, candidate)
                && best_candidate
                    .as_ref()
                    .is_none_or(|(_, best_ms)| avg_ms < *best_ms)
            {
                best_candidate = Some((candidate.clone(), avg_ms));
            }
        }

        let Some((proposed, _)) = best_candidate else {
            continue;
        };

        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|_| error("optimization.failed"))?;
        let event_id = hex::encode(random);
        let pending = checks::Pending {
            plan: Plan {
                id: event_id.clone(),
                group: group_name.clone(),
                previous: active_node.clone(),
                proposed: proposed.clone(),
                expires_at: now_ts + 120,
            },
            baseline,
            created: Instant::now(),
        };
        let mut apply_report = Report::default();
        checks::apply_verified_with_tailscale(
            client,
            &pending,
            &mut apply_report,
            &baseline_fn,
            &mut intent_fn,
            tailscale_exit_nodes,
        )?;
        if apply_report.outcome.as_deref() == Some("optimization.applied") {
            tracker.mark_switched(&group_name, now_ts);
            return Ok(Some(FailoverEvent {
                id: event_id,
                timestamp: now_ts,
                group: group_name,
                previous: active_node,
                selected: proposed,
                reason: format!("consecutive_failures:{failures}"),
                profile_id,
                reverted: false,
            }));
        }
        // Verification failed and rolled back to `previous`; reset failure count so we don't spin.
        tracker.consecutive_failures.remove(&group_name);
        return Ok(None);
    }
    Ok(None)
}

/// Revert a previous automatic failover event back to `event.previous` only if the group
/// still currently selects `event.selected`.
pub(crate) fn revert_failover_event<T: ControllerTransport>(
    client: &mut MihomoClient<T>,
    event: &FailoverEvent,
    current_profile_id: Option<&str>,
) -> Result<(), AppError> {
    if event.reverted {
        return Err(error("optimization.already_reverted"));
    }
    if let Some(expected_profile) = event.profile_id.as_deref()
        && current_profile_id != Some(expected_profile)
    {
        return Err(error("optimization.stale"));
    }
    let proxies = client.proxy_groups()?;
    let group = proxies
        .groups
        .iter()
        .find(|g| g.name == event.group && g.kind.eq_ignore_ascii_case("selector"))
        .ok_or_else(|| error("optimization.group_unavailable"))?;
    if group.selected.as_deref() != Some(event.selected.as_str()) {
        return Err(error("optimization.stale"));
    }
    if !group.members.iter().any(|m| m == &event.previous) {
        return Err(error("optimization.stale"));
    }
    client.select_proxy(&event.group, &event.previous)?;
    let after = client.proxy_groups()?;
    if after
        .groups
        .iter()
        .any(|g| g.name == event.group && g.selected.as_deref() == Some(event.previous.as_str()))
    {
        Ok(())
    } else {
        Err(error("optimization.recovery_failed"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mihomo::{ControllerRequest, ControllerResponse};
    use std::{cell::RefCell, collections::VecDeque, rc::Rc};

    struct MockTransport {
        selected: Rc<RefCell<String>>,
        delays: Rc<RefCell<VecDeque<Result<u32, AppError>>>>,
        switches: Rc<RefCell<Vec<(String, String)>>>,
    }

    impl MockTransport {
        fn new(initial: &str, delays: Vec<Result<u32, AppError>>) -> Self {
            Self {
                selected: Rc::new(RefCell::new(initial.into())),
                delays: Rc::new(RefCell::new(delays.into())),
                switches: Rc::new(RefCell::new(Vec::new())),
            }
        }
    }

    impl ControllerTransport for MockTransport {
        fn send(&mut self, request: ControllerRequest) -> Result<ControllerResponse, AppError> {
            let method = request.method;
            let path = request.path.as_str();
            let body = request.body.as_deref();
            if method == "GET" && path == "/configs" {
                return Ok(ControllerResponse {
                    status: 200,
                    body: r#"{"mode":"rule"}"#.into(),
                });
            }
            if method == "GET" && path == "/proxies" {
                let current = self.selected.borrow().clone();
                let body = serde_json::json!({
                    "proxies": {
                        "PROXY": { "type": "Selector", "now": current, "all": ["NodeA", "NodeB", "NodeC"] },
                        "NodeA": { "type": "Shadowsocks" },
                        "NodeB": { "type": "Shadowsocks" },
                        "NodeC": { "type": "Shadowsocks" }
                    }
                })
                .to_string();
                return Ok(ControllerResponse { status: 200, body });
            }
            if method == "GET" && path.contains("/delay") {
                let next = self.delays.borrow_mut().pop_front().unwrap_or(Ok(50));
                return match next {
                    Ok(delay) => Ok(ControllerResponse {
                        status: 200,
                        body: format!(r#"{{"delay":{delay}}}"#),
                    }),
                    Err(err) => Err(err),
                };
            }
            if method == "PUT" && path.starts_with("/proxies/") {
                let group = path.trim_start_matches("/proxies/").to_owned();
                let parsed: serde_json::Value = serde_json::from_str(body.unwrap_or("{}")).unwrap();
                let name = parsed["name"].as_str().unwrap().to_owned();
                *self.selected.borrow_mut() = name.clone();
                self.switches.borrow_mut().push((group, name));
                return Ok(ControllerResponse {
                    status: 204,
                    body: String::new(),
                });
            }
            unreachable!("unexpected request {method} {path}");
        }
    }

    fn timeout_err() -> AppError {
        AppError::new(ErrorCode::CoreUnavailable, "timeout")
    }

    fn fake_baseline(snapshot: &ProxySnapshot, mode: RunMode) -> Result<String, AppError> {
        Ok(format!("{mode:?}:{:?}", snapshot.groups))
    }

    #[test]
    fn consecutive_failures_trigger_verified_switch_cooldown_and_manual_revert() {
        let policy = FailoverPolicy {
            enabled: true,
            target_groups: vec!["PROXY".into()],
            failure_threshold: 2,
            cooldown_secs: 300,
        };
        let mut tracker = FailoverTracker::default();
        let cancel = AtomicBool::new(false);

        // Round 1: single blip (both probes fail once) -> must NOT switch.
        let transport = MockTransport::new("NodeA", vec![Err(timeout_err()), Err(timeout_err())]);
        let switches = transport.switches.clone();
        let mut client = MihomoClient::new(transport);
        let res = evaluate_failover_cycle(
            &mut client,
            &policy,
            &mut tracker,
            1_000,
            Some("prof-1".into()),
            &[],
            None,
            &HashMap::new(),
            fake_baseline,
            || Ok(()),
            &cancel,
            Instant::now() + Duration::from_secs(30),
        )
        .unwrap();
        assert!(res.is_none());
        assert!(switches.borrow().is_empty());

        // Round 1b: partial pass resets streak -> next single failure still must NOT switch.
        let transport = MockTransport::new(
            "NodeA",
            vec![
                Ok(60),
                Err(timeout_err()),
                Err(timeout_err()),
                Err(timeout_err()),
            ],
        );
        let mut client = MihomoClient::new(transport);
        assert!(
            evaluate_failover_cycle(
                &mut client,
                &policy,
                &mut tracker,
                1_030,
                Some("prof-1".into()),
                &[],
                None,
                &HashMap::new(),
                fake_baseline,
                || Ok(()),
                &cancel,
                Instant::now() + Duration::from_secs(30),
            )
            .unwrap()
            .is_none()
        );
        assert!(
            evaluate_failover_cycle(
                &mut client,
                &policy,
                &mut tracker,
                1_060,
                Some("prof-1".into()),
                &[],
                None,
                &HashMap::new(),
                fake_baseline,
                || Ok(()),
                &cancel,
                Instant::now() + Duration::from_secs(30),
            )
            .unwrap()
            .is_none()
        );

        // Round 2: second consecutive failure -> probes NodeB (120ms/140ms) and NodeC (40ms/60ms),
        // picks faster healthy NodeC, switches and passes post-switch dual-probe verification (45ms/55ms).
        let transport = MockTransport::new(
            "NodeA",
            vec![
                Err(timeout_err()),
                Err(timeout_err()),
                Ok(120),
                Ok(140),
                Ok(40),
                Ok(60),
                Ok(45),
                Ok(55),
            ],
        );
        let selected = transport.selected.clone();
        let mut client = MihomoClient::new(transport);
        let event = evaluate_failover_cycle(
            &mut client,
            &policy,
            &mut tracker,
            1_090,
            Some("prof-1".into()),
            &[],
            None,
            &HashMap::new(),
            fake_baseline,
            || Ok(()),
            &cancel,
            Instant::now() + Duration::from_secs(30),
        )
        .unwrap()
        .expect("second consecutive failure should switch to fastest healthy node");
        assert_eq!(event.group, "PROXY");
        assert_eq!(event.previous, "NodeA");
        assert_eq!(event.selected, "NodeC");
        assert_eq!(event.profile_id.as_deref(), Some("prof-1"));
        assert_eq!(*selected.borrow(), "NodeC");

        // Cooldown suppression: even 2 consecutive failures within 300s must NOT switch again.
        let transport = MockTransport::new(
            "NodeC",
            vec![
                Err(timeout_err()),
                Err(timeout_err()),
                Err(timeout_err()),
                Err(timeout_err()),
            ],
        );
        let switches = transport.switches.clone();
        let revert_selected = transport.selected.clone();
        let mut client = MihomoClient::new(transport);
        for ts in [1_120, 1_150] {
            assert!(
                evaluate_failover_cycle(
                    &mut client,
                    &policy,
                    &mut tracker,
                    ts,
                    Some("prof-1".into()),
                    &[],
                    None,
                    &HashMap::new(),
                    fake_baseline,
                    || Ok(()),
                    &cancel,
                    Instant::now() + Duration::from_secs(30),
                )
                .unwrap()
                .is_none()
            );
        }
        assert!(switches.borrow().is_empty());

        // Reverting under a different active profile is rejected as stale.
        assert_eq!(
            revert_failover_event(&mut client, &event, Some("prof-2"))
                .unwrap_err()
                .message,
            "optimization.stale"
        );
        assert_eq!(*revert_selected.borrow(), "NodeC");

        // One-click revert restores NodeA cleanly.
        revert_failover_event(&mut client, &event, Some("prof-1")).unwrap();
        assert_eq!(*revert_selected.borrow(), "NodeA");
    }

    #[test]
    fn failed_post_switch_verification_rolls_back_to_previous_node() {
        let policy = FailoverPolicy {
            enabled: true,
            target_groups: Vec::new(),
            failure_threshold: 2,
            cooldown_secs: 60,
        };
        let mut tracker = FailoverTracker::default();
        let cancel = AtomicBool::new(false);
        tracker.record_probe_outcome("PROXY", "NodeA", false);

        // Active NodeA fails (2nd time), NodeB passes candidate probe, NodeC fails candidate probe,
        // then post-switch verification on NodeB fails -> apply_verified must roll back to NodeA.
        let transport = MockTransport::new(
            "NodeA",
            vec![
                Err(timeout_err()),
                Err(timeout_err()),
                Ok(50),
                Ok(55),
                Err(timeout_err()),
                Err(timeout_err()),
                Err(timeout_err()),
                Err(timeout_err()),
            ],
        );
        let selected = transport.selected.clone();
        let mut client = MihomoClient::new(transport);
        let res = evaluate_failover_cycle(
            &mut client,
            &policy,
            &mut tracker,
            2_000,
            Some("prof-1".into()),
            &[],
            None,
            &HashMap::new(),
            fake_baseline,
            || Ok(()),
            &cancel,
            Instant::now() + Duration::from_secs(30),
        )
        .unwrap();
        assert!(res.is_none());
        assert_eq!(*selected.borrow(), "NodeA");
    }

    #[test]
    fn global_tailnet_only_tailscale_is_excluded_from_failover_targets_and_candidates() {
        let mut proxies = ProxySnapshot {
            groups: vec![ProxyGroup {
                name: "GLOBAL".into(),
                kind: "Selector".into(),
                selected: Some(crate::domain::TAILSCALE_PROXY.into()),
                members: vec![crate::domain::TAILSCALE_PROXY.into(), "NodeA".into()],
            }],
            ..Default::default()
        };
        proxies.proxies.insert(
            crate::domain::TAILSCALE_PROXY.into(),
            crate::domain::ProxyDetails {
                kind: "Tailscale".into(),
                tailscale_exit_node: Some(false),
                ..Default::default()
            },
        );
        proxies.proxies.insert(
            "NodeA".into(),
            crate::domain::ProxyDetails {
                kind: "Shadowsocks".into(),
                ..Default::default()
            },
        );
        let policy = FailoverPolicy {
            enabled: true,
            target_groups: Vec::new(),
            failure_threshold: 2,
            cooldown_secs: 300,
        };
        assert!(
            resolve_target_groups(&proxies, RunMode::Global, &policy, &[], None).is_empty(),
            "GLOBAL selecting a tailnet-only Tailscale outbound must not be probed by failover"
        );

        proxies
            .proxies
            .get_mut(crate::domain::TAILSCALE_PROXY)
            .unwrap()
            .tailscale_exit_node = Some(true);
        assert_eq!(
            resolve_target_groups(&proxies, RunMode::Global, &policy, &[], None).len(),
            1,
            "GLOBAL selecting a Tailscale outbound with an exit node remains eligible"
        );
    }

    #[test]
    fn rotates_candidate_samples_and_prefers_profile_route_order() {
        let mut tracker = FailoverTracker::default();
        let eligible: Vec<String> = (1..=6).map(|n| format!("N{n}")).collect();
        let batch1 = tracker.next_candidates("PROXY", &eligible, 4);
        let batch2 = tracker.next_candidates("PROXY", &eligible, 4);
        assert_eq!(batch1, vec!["N1", "N2", "N3", "N4"]);
        assert_eq!(batch2, vec!["N5", "N6", "N1", "N2"]);

        let mut proxies = ProxySnapshot {
            groups: vec![
                ProxyGroup {
                    name: "Apple".into(),
                    kind: "Selector".into(),
                    selected: Some("N1".into()),
                    members: vec!["N1".into()],
                },
                ProxyGroup {
                    name: "PROXY".into(),
                    kind: "Selector".into(),
                    selected: Some("N1".into()),
                    members: vec!["N1".into()],
                },
            ],
            ..Default::default()
        };
        proxies.proxies.insert(
            "N1".into(),
            crate::domain::ProxyDetails {
                kind: "Shadowsocks".into(),
                ..Default::default()
            },
        );
        let policy = FailoverPolicy {
            enabled: true,
            target_groups: Vec::new(),
            failure_threshold: 2,
            cooldown_secs: 300,
        };
        let preferred = vec!["PROXY".to_owned(), "Apple".to_owned()];
        let resolved = resolve_target_groups(&proxies, RunMode::Rule, &policy, &preferred, None);
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].name, "PROXY");
    }
}
