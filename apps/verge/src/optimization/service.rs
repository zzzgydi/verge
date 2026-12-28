use super::*;
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

const REPORT_LIMIT: usize = 50;

#[derive(Deserialize, Serialize)]
#[serde(default)]
struct Saved {
    observe: bool,
    history: Vec<Report>,
    day: u64,
    runs: u16,
    #[serde(default = "default_active_probes")]
    active_probes: bool,
    sample_cursor: u64,
    failover_policy: FailoverPolicy,
    failover_history: Vec<FailoverEvent>,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            observe: false,
            history: Vec::new(),
            day: 0,
            runs: 0,
            active_probes: default_active_probes(),
            sample_cursor: 0,
            failover_policy: FailoverPolicy::default(),
            failover_history: Vec::new(),
        }
    }
}

struct State {
    snapshot: Snapshot,
    pending: Option<checks::Pending>,
    invalidated: bool,
    next_check: Instant,
    day: u64,
    runs: u16,
    network: Option<String>,
    last_tick: Instant,
    last_network_check: Instant,
    observed_errors: VecDeque<u64>,
    connections: Option<(u64, usize)>,
    sample_cursor: u64,
    manual_cursor: u64,
    next_failover_check: Instant,
    failover_running: bool,
    failover_tracker: failover::FailoverTracker,
    failover_cancel: Arc<AtomicBool>,
}

pub struct Service {
    state: Arc<Mutex<State>>,
    cancel: Arc<AtomicBool>,
    pub(crate) epoch: Arc<AtomicU64>,
    directory: PathBuf,
}

impl Service {
    pub fn new(directory: PathBuf) -> Self {
        let saved: Saved =
            crate::config::read_bounded(&directory.join("optimization.json"), 512 * 1024)
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or_default();
        let mut history = saved.history;
        history.retain(|r| now().saturating_sub(r.captured_at) < 7 * 86400);
        history.truncate(REPORT_LIMIT);
        // Old reports are historical; neither pending changes nor cloud context survive restart.
        for report in &mut history {
            report.plan = None;
            report.explanation = None;
        }
        let failover_policy = if saved.failover_policy.validate().is_ok() {
            saved.failover_policy
        } else {
            FailoverPolicy::default()
        };
        let mut failover_history = saved.failover_history;
        failover_history.retain(|event| now().saturating_sub(event.timestamp) < 7 * 86400);
        failover_history.truncate(failover::MAX_FAILOVER_HISTORY);
        let mut tracker = failover::FailoverTracker::default();
        tracker.seed_from_history(&failover_history);
        Self {
            state: Arc::new(Mutex::new(State {
                snapshot: Snapshot {
                    revision: 1,
                    observe: saved.observe,
                    active_probes: saved.active_probes,
                    history,
                    failover_policy,
                    failover_history,
                    error: {
                        let intent_path = directory.join("optimization-intent.json");
                        (intent_path.exists() && !is_failover_intent(&intent_path))
                            .then(|| "optimization.apply_unknown".into())
                    },
                    failover_error: {
                        let intent_path = directory.join("optimization-intent.json");
                        (intent_path.exists() && is_failover_intent(&intent_path))
                            .then(|| "optimization.apply_unknown".into())
                    },
                    ..Default::default()
                },
                pending: None,
                invalidated: false,
                next_check: Instant::now() + Duration::from_secs(60),
                day: now() / 86400,
                runs: if saved.day == now() / 86400 {
                    saved.runs
                } else {
                    0
                },
                network: None,
                last_tick: Instant::now(),
                last_network_check: Instant::now() - Duration::from_secs(5),
                observed_errors: VecDeque::new(),
                connections: None,
                sample_cursor: saved.sample_cursor,
                manual_cursor: 0,
                next_failover_check: Instant::now() + Duration::from_secs(30),
                failover_running: false,
                failover_tracker: tracker,
                failover_cancel: Arc::new(AtomicBool::new(false)),
            })),
            cancel: Arc::new(AtomicBool::new(false)),
            epoch: Arc::new(AtomicU64::new(0)),
            directory,
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        self.state.lock().unwrap().snapshot.clone()
    }

    pub fn active_probes(&self) -> bool {
        self.state.lock().unwrap().snapshot.active_probes
    }
    pub fn revision(&self) -> u64 {
        self.state.lock().unwrap().snapshot.revision
    }
    pub fn verifying(&self) -> bool {
        self.snapshot().phase == Phase::Verifying
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.state
            .lock()
            .unwrap()
            .failover_cancel
            .store(true, Ordering::Relaxed);
    }

    pub fn shutdown(&self) {
        self.cancel();
        // All controller operations have timeouts. Finish a confirmed transaction before stopping the core.
        while self.verifying() {
            std::thread::sleep(Duration::from_millis(20));
        }
        self.invalidate();
    }

    pub fn observations(&self) -> (Option<usize>, Option<usize>) {
        let state = self.state.lock().unwrap();
        (
            state.snapshot.observe.then(|| {
                state
                    .observed_errors
                    .iter()
                    .filter(|t| now().saturating_sub(**t) <= 300)
                    .count()
            }),
            state
                .connections
                .filter(|(t, _)| now().saturating_sub(*t) <= 10)
                .map(|(_, n)| n),
        )
    }

    pub fn invalidate(&self) {
        let mut state = self.state.lock().unwrap();
        state.failover_cancel.store(true, Ordering::Relaxed);
        state.failover_tracker.reset_failures();
        self.epoch.fetch_add(1, Ordering::Relaxed);
        state.invalidated = true;
        state.pending = None;
        if let Some(report) = &mut state.snapshot.report {
            report.plan = None;
            if !report.findings.iter().any(|f| f.code == "stale") {
                report.findings.push(Finding {
                    code: "stale".into(),
                    severity: Severity::Unknown,
                    detail: String::new(),
                });
            }
        }
        state.next_check = Instant::now() + Duration::from_secs(60);
        state.snapshot.revision += 1;
    }

    pub fn observe(&self, event: &crate::domain::RealtimeEvent) {
        let mut state = self.state.lock().unwrap();
        if !state.snapshot.observe {
            return;
        }
        match event {
            crate::domain::RealtimeEvent::Log(log) if network_failure(log) => {
                while state
                    .observed_errors
                    .front()
                    .is_some_and(|t| now().saturating_sub(*t) > 300)
                {
                    state.observed_errors.pop_front();
                }
                state.observed_errors.push_back(now());
                while state.observed_errors.len() > 100 {
                    state.observed_errors.pop_front();
                }
                if state.observed_errors.len() == 3 {
                    state.next_check = state
                        .next_check
                        .min(Instant::now() + Duration::from_secs(60));
                }
            }
            crate::domain::RealtimeEvent::Connections(sample) => {
                state.connections = Some((now(), sample.connection_count))
            }
            _ => {}
        }
    }

    /// Called at the daemon's existing one-second tick. No network IO on this path.
    /// Returns `(errors, connections)` only when a scheduled background check should start,
    /// avoiding expensive context cloning on idle ticks.
    pub(crate) fn poll_scheduled(&mut self) -> Option<(Option<usize>, Option<usize>)> {
        let mut state = self.state.lock().unwrap();
        let woke = state.last_tick.elapsed() > Duration::from_secs(30);
        state.last_tick = Instant::now();
        if state
            .pending
            .as_ref()
            .is_some_and(|p| p.created.elapsed() > Duration::from_secs(120))
        {
            state.pending = None;
            if let Some(report) = &mut state.snapshot.report {
                report.plan = None;
            }
            state.snapshot.revision += 1;
        }
        let old_len = state.snapshot.history.len();
        state
            .snapshot
            .history
            .retain(|r| now().saturating_sub(r.captured_at) < 7 * 86400);
        let expired_report = !state.snapshot.busy()
            && state
                .snapshot
                .report
                .as_ref()
                .is_some_and(|r| now().saturating_sub(r.captured_at) >= 7 * 86400);
        if expired_report {
            state.snapshot.report = None;
            state.pending = None;
        }
        if old_len != state.snapshot.history.len() || expired_report {
            state.snapshot.revision += 1;
            if persist(&self.directory, &saved_state(&state)).is_err() {
                state.snapshot.error = Some("optimization.storage_failed".into());
            }
        }
        if !state.snapshot.busy()
            && let Some(report) = &mut state.snapshot.report
            && now().saturating_sub(report.captured_at) > 600
            && !report.findings.iter().any(|f| f.code == "stale")
        {
            report.plan = None;
            report.findings.push(Finding {
                code: "stale".into(),
                severity: Severity::Unknown,
                detail: String::new(),
            });
            state.pending = None;
            state.snapshot.revision += 1;
        }
        if woke || state.last_network_check.elapsed() >= Duration::from_secs(5) {
            state.last_network_check = Instant::now();
            let network = checks::fingerprint().ok();
            let changed = woke || (state.network.is_some() && state.network != network);
            if state.network.is_none() || changed {
                state.next_check = Instant::now() + Duration::from_secs(60);
            }
            state.network = network;
            if changed {
                self.epoch.fetch_add(1, Ordering::Relaxed);
                state.failover_cancel.store(true, Ordering::Relaxed);
                state.failover_tracker.reset_failures();
                state.pending = None;
                state.invalidated = true;
                if let Some(report) = &mut state.snapshot.report {
                    report.plan = None;
                    if !report.findings.iter().any(|f| f.code == "stale") {
                        report.findings.push(Finding {
                            code: "stale".into(),
                            severity: Severity::Unknown,
                            detail: String::new(),
                        });
                    }
                }
                state.snapshot.revision += 1;
            }
        }
        while state
            .observed_errors
            .front()
            .is_some_and(|t| now().saturating_sub(*t) > 300)
        {
            state.observed_errors.pop_front();
        }
        if state.day != now() / 86400 {
            state.day = now() / 86400;
            state.runs = 0;
        }
        if state.snapshot.busy()
            || !state.snapshot.observe
            || Instant::now() < state.next_check
            || state.runs >= 144
            || state.network.is_none()
            || state.pending.is_some()
        {
            return None;
        }
        let errors = Some(state.observed_errors.len());
        let connections = state
            .connections
            .filter(|(t, _)| now().saturating_sub(*t) <= 10)
            .map(|(_, n)| n);
        state.runs += 1;
        state.next_check = Instant::now() + Duration::from_secs(600 + now() % 601);
        if persist(&self.directory, &saved_state(&state)).is_err() {
            state.snapshot.error = Some("optimization.storage_failed".into());
            state.snapshot.revision += 1;
            return None;
        }
        Some((errors, connections))
    }

    pub(crate) fn start_scheduled_check(&mut self, context: checks::Context) {
        let _ = self.start_check(context, None, true);
    }

    /// Check whether a background Smart Failover probe cycle is due. Non-blocking.
    pub(crate) fn poll_failover_due(&mut self) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.snapshot.busy()
            || state.failover_running
            || !state.snapshot.failover_policy.enabled
            || !state.snapshot.active_probes
            || state.network.is_none()
            || Instant::now() < state.next_failover_check
            || self.directory.join("optimization-intent.json").exists()
        {
            return false;
        }
        state.failover_running = true;
        state.next_failover_check = Instant::now() + Duration::from_secs(30);
        true
    }

    pub(crate) fn start_failover_cycle(&mut self, context: checks::Context) {
        let (policy, mut tracker_copy, cycle_cancel, start_epoch) = {
            let mut state = self.state.lock().unwrap();
            let cycle_cancel = Arc::new(AtomicBool::new(false));
            state.failover_cancel = cycle_cancel.clone();
            (
                state.snapshot.failover_policy.clone(),
                state.failover_tracker.clone(),
                cycle_cancel,
                self.epoch.load(Ordering::Relaxed),
            )
        };
        let profile_id = context.profiles.selected().map(|id| id.as_str().to_owned());
        let active_yaml = checks::load_active_yaml(&context.profiles);
        let preferred_groups = context.profiles.primary_route_groups();
        let active_rule_targets = active_yaml
            .as_ref()
            .map(checks::ordered_rule_targets)
            .filter(|targets| !targets.is_empty());
        let tailscale_exit_nodes = context.profiles.tailscale_exit_nodes();
        let shared = self.state.clone();
        let epoch = self.epoch.clone();
        let directory = self.directory.clone();
        std::thread::spawn(move || {
            let mut entered_verifying = false;
            let mut wrote_intent = false;
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut client = context.client()?;
                failover::evaluate_failover_cycle(
                    &mut client,
                    &policy,
                    &mut tracker_copy,
                    now(),
                    profile_id,
                    &preferred_groups,
                    active_rule_targets.as_deref(),
                    &tailscale_exit_nodes,
                    |snapshot, mode| context.baseline(snapshot, mode),
                    || {
                        {
                            let mut state = shared.lock().unwrap();
                            if state.snapshot.busy() {
                                return Err(error("optimization.busy"));
                            }
                            if !state.snapshot.active_probes
                                || !state.snapshot.failover_policy.enabled
                                || cycle_cancel.load(Ordering::Relaxed)
                                || epoch.load(Ordering::Relaxed) != start_epoch
                            {
                                return Err(error("optimization.stale"));
                            }
                            state.snapshot.phase = Phase::Verifying;
                            state.snapshot.revision += 1;
                            entered_verifying = true;
                        }
                        crate::config::restore_runtime_artifact(
                            &directory.join("optimization-intent.json"),
                            &serde_json::to_vec(&serde_json::json!({
                                "kind": "smart_failover",
                                "started_at": now()
                            }))
                            .unwrap(),
                        )
                        .map_err(|_| error("optimization.storage_failed"))?;
                        wrote_intent = true;
                        Ok(())
                    },
                    &cycle_cancel,
                    Instant::now() + Duration::from_secs(25),
                )
            }))
            .unwrap_or_else(|_| Err(error("optimization.failed")));

            let mut state = shared.lock().unwrap();
            state.failover_running = false;
            if entered_verifying && state.snapshot.phase == Phase::Verifying {
                state.snapshot.phase = Phase::Idle;
                state.snapshot.revision += 1;
            }
            if epoch.load(Ordering::Relaxed) == start_epoch
                && state.snapshot.failover_policy == policy
            {
                state.failover_tracker.merge_from(&tracker_copy);
            }
            match outcome {
                Ok(Some(event)) => {
                    state.snapshot.failover_history.insert(0, event);
                    state
                        .snapshot
                        .failover_history
                        .retain(|e| now().saturating_sub(e.timestamp) < 7 * 86400);
                    state
                        .snapshot
                        .failover_history
                        .truncate(failover::MAX_FAILOVER_HISTORY);
                    state.snapshot.failover_error = None;
                    state.snapshot.revision += 1;
                    let saved = saved_state(&state);
                    if persist(&directory, &saved).is_err()
                        || (wrote_intent && clear_intent(&directory).is_err())
                    {
                        state.snapshot.failover_error = Some("optimization.storage_failed".into());
                    }
                }
                Ok(None) => {
                    if wrote_intent && clear_intent(&directory).is_err() {
                        state.snapshot.failover_error = Some("optimization.storage_failed".into());
                        state.snapshot.revision += 1;
                    } else if state.snapshot.failover_error.is_some() {
                        state.snapshot.failover_error = None;
                        state.snapshot.revision += 1;
                    }
                }
                Err(failure) => {
                    if entered_verifying || wrote_intent {
                        state.snapshot.failover_error = Some(failure.message);
                        state.snapshot.revision += 1;
                    }
                }
            }
        });
    }

    pub(crate) fn handle(
        &mut self,
        command: Command,
        mut context: checks::Context,
    ) -> Result<Snapshot, AppError> {
        context.active_probes = self.active_probes();
        match command {
            Command::AllowProbesAndCheck => {
                self.handle(Command::SetActiveProbes { enabled: true }, context.clone())?;
                self.start_check(context, None, false)?;
            }
            Command::GetState => return Ok(self.snapshot()),
            Command::ClearHistory => {
                let mut state = self.state.lock().unwrap();
                if state.snapshot.busy() {
                    return Err(error("optimization.busy"));
                }
                let mut saved = saved_state(&state);
                saved.history.clear();
                persist(&self.directory, &saved)?;
                clear_intent(&self.directory)?;
                state.snapshot.history.clear();
                state.snapshot.report = None;
                state.snapshot.error = None;
                state.pending = None;
                state.observed_errors.clear();
                state.connections = None;
                state.snapshot.revision += 1;
            }
            Command::Cancel => {
                if self.verifying() {
                    return Err(error("optimization.verifying"));
                }
                self.cancel();
                return Ok(self.snapshot());
            }
            Command::Configure { observe } => {
                if self.snapshot().busy() {
                    return Err(error("optimization.busy"));
                }
                let mut state = self.state.lock().unwrap();
                let saved = Saved {
                    observe,
                    ..saved_state(&state)
                };
                persist(&self.directory, &saved)?;
                state.snapshot.observe = saved.observe;
                state.snapshot.revision += 1;
                state.next_check = Instant::now() + Duration::from_secs(60);
                state.pending = None;
                if !observe {
                    state.observed_errors.clear();
                    state.connections = None;
                }
                if let Some(report) = &mut state.snapshot.report {
                    report.plan = None;
                }
            }
            Command::SetActiveProbes { enabled } => {
                let mut state = self.state.lock().unwrap();
                if state.snapshot.busy() {
                    return Err(error("optimization.busy"));
                }
                let saved = Saved {
                    active_probes: enabled,
                    ..saved_state(&state)
                };
                persist(&self.directory, &saved)?;
                state.snapshot.active_probes = enabled;
                if !enabled {
                    state.failover_cancel.store(true, Ordering::Relaxed);
                    state.failover_tracker.reset_failures();
                }
                state.pending = None;
                if let Some(report) = &mut state.snapshot.report {
                    report.plan = None;
                }
                state.next_check = Instant::now() + Duration::from_secs(60);
                state.snapshot.revision += 1;
            }
            Command::ConfigureFailover { policy } => {
                policy.validate()?;
                let mut state = self.state.lock().unwrap();
                if state.snapshot.busy() {
                    return Err(error("optimization.busy"));
                }
                let saved = Saved {
                    failover_policy: policy.clone(),
                    ..saved_state(&state)
                };
                persist(&self.directory, &saved)?;
                state.snapshot.failover_policy = policy;
                state.snapshot.failover_error = None;
                state.failover_cancel.store(true, Ordering::Relaxed);
                state.failover_tracker.reset_failures();
                state.next_failover_check = Instant::now() + Duration::from_secs(15);
                state.snapshot.revision += 1;
            }
            Command::RevertFailover { event_id } => {
                let event = {
                    let state = self.state.lock().unwrap();
                    if state.snapshot.busy() {
                        return Err(error("optimization.busy"));
                    }
                    state
                        .snapshot
                        .failover_history
                        .iter()
                        .find(|e| e.id == event_id)
                        .cloned()
                        .ok_or_else(|| error("optimization.stale"))?
                };
                let current_profile = context.profiles.selected().map(|id| id.as_str());
                let mut client = context.client()?;
                failover::revert_failover_event(&mut client, &event, current_profile)?;
                let mut state = self.state.lock().unwrap();
                if let Some(entry) = state
                    .snapshot
                    .failover_history
                    .iter_mut()
                    .find(|e| e.id == event_id)
                {
                    entry.reverted = true;
                }
                state.failover_tracker.mark_switched(&event.group, now());
                state.snapshot.revision += 1;
                let saved = saved_state(&state);
                persist(&self.directory, &saved)?;
            }
            Command::ClearFailoverHistory => {
                let mut state = self.state.lock().unwrap();
                if state.snapshot.busy() {
                    return Err(error("optimization.busy"));
                }
                let mut saved = saved_state(&state);
                saved.failover_history.clear();
                persist(&self.directory, &saved)?;
                state.snapshot.failover_history.clear();
                state.snapshot.failover_error = None;
                state.snapshot.revision += 1;
            }
            Command::Check => self.start_check(context, None, false)?,
            Command::Optimize { group } => {
                if group.len() > 96 {
                    return Err(error("optimization.group_unavailable"));
                }
                self.start_check(context, Some(group), false)?;
            }
            Command::Apply { id } => {
                if !context.active_probes {
                    return Err(error("optimization.probes_required"));
                }
                if self.directory.join("optimization-intent.json").exists() {
                    return Err(error("optimization.apply_unknown"));
                }
                let (pending, mut report) = {
                    let mut state = self.state.lock().unwrap();
                    if state.snapshot.busy() {
                        return Err(error("optimization.busy"));
                    }
                    if state.pending.as_ref().is_none_or(|p| p.plan.id != id) {
                        return Err(error("optimization.expired"));
                    }
                    let pending = state.pending.take().unwrap();
                    let mut report = state
                        .snapshot
                        .report
                        .clone()
                        .ok_or_else(|| error("optimization.expired"))?;
                    report.plan = None;
                    state.snapshot.phase = Phase::Verifying;
                    state.invalidated = false;
                    state.snapshot.error = None;
                    state.snapshot.report = Some(report.clone());
                    state.snapshot.revision += 1;
                    (pending, report)
                };
                let shared = self.state.clone();
                let directory = self.directory.clone();
                let report_id = report.id;
                std::thread::spawn(move || {
                    let mut started = false;
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        checks::apply(&context, &pending, &mut report, || {
                            crate::config::restore_runtime_artifact(
                                &directory.join("optimization-intent.json"),
                                &serde_json::to_vec(
                                    &serde_json::json!({"report_id": report_id,"started_at":now()}),
                                )
                                .unwrap(),
                            )
                            .map_err(|_| error("optimization.storage_failed"))?;
                            started = true;
                            Ok(())
                        })
                    }))
                    .unwrap_or_else(|_| Err(error("optimization.apply_unknown")));
                    if result.is_err() && started {
                        report.outcome = Some("optimization.apply_unknown".into());
                    }
                    let confirmed = result.is_ok();
                    report.completed_at = now();
                    finish(&shared, &directory, report, None, result.err(), confirmed);
                });
            }
        }
        Ok(self.snapshot())
    }

    fn start_check(
        &mut self,
        mut context: checks::Context,
        group: Option<String>,
        background: bool,
    ) -> Result<(), AppError> {
        let (id, explicit_failover_targets) = {
            let mut state = self.state.lock().unwrap();
            if state.snapshot.busy() {
                return Err(error("optimization.busy"));
            }
            context.active_probes = state.snapshot.active_probes;
            if group.is_some() && !context.active_probes {
                return Err(error("optimization.probes_required"));
            }
            if group.is_none() && context.active_probes {
                context.sample_cursor = if background {
                    state.sample_cursor
                } else {
                    state.manual_cursor
                };
                if background {
                    let saved = Saved {
                        sample_cursor: state.sample_cursor.wrapping_add(1),
                        ..saved_state(&state)
                    };
                    persist(&self.directory, &saved)?;
                    state.sample_cursor = saved.sample_cursor;
                } else {
                    state.manual_cursor = state.manual_cursor.wrapping_add(1);
                }
            }
            if let Some(mut old) = state.snapshot.report.take() {
                old.plan = None;
                old.explanation = None;
                state.snapshot.history.insert(0, old);
                state
                    .snapshot
                    .history
                    .retain(|r| now().saturating_sub(r.captured_at) < 7 * 86400);
                state.snapshot.history.truncate(REPORT_LIMIT);
            }
            state.pending = None;
            state.invalidated = false;
            state.snapshot.phase = if group.is_some() {
                Phase::Optimizing
            } else {
                Phase::Checking
            };
            state.snapshot.error = None;
            state.snapshot.revision += 1;
            (
                state.snapshot.revision,
                state.snapshot.failover_policy.target_groups.clone(),
            )
        };
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let shared = self.state.clone();
        let directory = self.directory.clone();
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                checks::check_with_targets(
                    &context,
                    id,
                    group.as_deref(),
                    background,
                    &explicit_failover_targets,
                    &cancel,
                    |report| {
                        let mut state = shared.lock().unwrap();
                        state.snapshot.report = Some(report.clone());
                        state.snapshot.revision += 1;
                    },
                )
            }))
            .unwrap_or_else(|_| Err(error("optimization.failed")));
            match result {
                Ok(result) => {
                    finish(
                        &shared,
                        &directory,
                        result.report,
                        result.pending,
                        None,
                        false,
                    );
                }
                Err(failure) => {
                    let mut report = shared
                        .lock()
                        .unwrap()
                        .snapshot
                        .report
                        .clone()
                        .unwrap_or_default();
                    report.partial = true;
                    report.completed_at = now();
                    report.cancelled = cancel.load(Ordering::Relaxed);
                    finish(&shared, &directory, report, None, Some(failure), false);
                }
            }
        });
        Ok(())
    }
}

pub(super) fn persisted_history(snapshot: &Snapshot) -> Vec<Report> {
    snapshot
        .report
        .iter()
        .chain(&snapshot.history)
        .filter(|r| now().saturating_sub(r.captured_at) < 7 * 86400)
        .take(REPORT_LIMIT)
        .cloned()
        .map(|mut r| {
            r.plan = None;
            r.explanation = None;
            r.groups.clear();
            // Persist measurements under per-report labels, not subscription names.
            let mut labels = std::collections::BTreeMap::new();
            for m in &mut r.measurements {
                let n = labels.len() + 1;
                m.node = labels
                    .entry(m.node.clone())
                    .or_insert_with(|| format!("node-{n}"))
                    .clone();
            }
            r
        })
        .collect()
}

fn persist(directory: &std::path::Path, saved: &Saved) -> Result<(), AppError> {
    let bytes = serde_json::to_vec(saved).map_err(|_| error("optimization.storage_failed"))?;
    crate::config::restore_runtime_artifact(&directory.join("optimization.json"), &bytes)
        .map_err(|_| error("optimization.storage_failed"))
}

fn saved_state(state: &State) -> Saved {
    Saved {
        observe: state.snapshot.observe,
        history: persisted_history(&state.snapshot),
        day: state.day,
        runs: state.runs,
        active_probes: state.snapshot.active_probes,
        sample_cursor: state.sample_cursor,
        failover_policy: state.snapshot.failover_policy.clone(),
        failover_history: state.snapshot.failover_history.clone(),
    }
}

fn network_failure(log: &crate::domain::LogEvent) -> bool {
    if log.level.eq_ignore_ascii_case("error") {
        return true;
    }
    // Mihomo's logMetadataErr emits warning-level TCP/UDP dial failures.
    // Do not count unrelated configuration warnings or retain the log body.
    (log.level.eq_ignore_ascii_case("warn") || log.level.eq_ignore_ascii_case("warning"))
        && (log.payload.starts_with("[TCP] dial ") || log.payload.starts_with("[UDP] dial "))
        && log.payload.contains(" error: ")
}

fn is_failover_intent(path: &std::path::Path) -> bool {
    crate::config::read_bounded(path, 16 * 1024)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .is_some_and(|value| value.get("kind").and_then(|v| v.as_str()) == Some("smart_failover"))
}

fn clear_intent(directory: &std::path::Path) -> Result<(), AppError> {
    match std::fs::remove_file(directory.join("optimization-intent.json")) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(error("optimization.storage_failed")),
    }
}

fn finish(
    shared: &Mutex<State>,
    directory: &std::path::Path,
    mut report: Report,
    mut pending: Option<checks::Pending>,
    failure: Option<AppError>,
    confirmed: bool,
) {
    let mut state = shared.lock().unwrap();
    // Retain terminal failure in history without persisting raw controller errors.
    if failure.is_some() && !report.findings.iter().any(|f| f.code == "check_failed") {
        report.findings.push(Finding {
            code: "check_failed".into(),
            severity: Severity::Unknown,
            detail: String::new(),
        });
    }
    if state.invalidated {
        report.plan = None;
        pending = None;
        if !report.findings.iter().any(|f| f.code == "stale") {
            report.findings.push(Finding {
                code: "stale".into(),
                severity: Severity::Unknown,
                detail: String::new(),
            });
        }
    }
    state.snapshot.report = Some(report);
    state.pending = pending;
    state.snapshot.phase = Phase::Idle;
    state.snapshot.error = failure.map(|e| e.message);
    state.snapshot.revision += 1;
    let saved = saved_state(&state);
    if persist(directory, &saved).is_err() || (confirmed && clear_intent(directory).is_err()) {
        state.snapshot.error = Some("optimization.storage_failed".into());
        state.snapshot.phase = Phase::Idle;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_failure_survives_archiving_restart_and_redaction() {
        let mut random = [0; 8];
        getrandom::fill(&mut random).unwrap();
        let directory =
            std::env::temp_dir().join(format!("verge-health-failure-{}", hex::encode(random)));
        let context = checks::Context {
            socket: directory.join("missing.sock"),
            controller: None,
            data_dir: directory.clone(),
            profiles: crate::config::FileProfileStore::open(directory.clone()).unwrap(),
            services: Vec::new(),
            recovery: directory.join("recovery.json"),
            target: None,
            helper_socket: directory.join("helper.sock"),
            tun_connected: false,
            errors: None,
            connections: None,
            epoch: Arc::new(AtomicU64::new(0)),
            active_probes: false,
            sample_cursor: 0,
        };
        let mut service = Service::new(directory.clone());
        let report = Report {
            id: 1,
            captured_at: now(),
            partial: true,
            measurements: (0..2)
                .map(|target| Measurement {
                    node: "private-node".into(),
                    target,
                    delay_ms: Some(20),
                    captured_at: now(),
                })
                .collect(),
            ..Default::default()
        };
        finish(
            &service.state,
            &directory,
            report,
            None,
            Some(error("private controller read error")),
            false,
        );
        let failed = |r: &Report| r.findings.iter().any(|f| f.code == "check_failed");
        assert!(failed(service.snapshot().report.as_ref().unwrap()));
        assert!(failed(
            &Service::new(directory.clone()).snapshot().history[0]
        ));
        service.start_check(context.clone(), None, false).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while service.snapshot().busy() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(failed(&service.snapshot().history[0]));
        let saved = std::fs::read_to_string(directory.join("optimization.json")).unwrap();
        assert!(saved.contains("check_failed"));
        assert!(!saved.contains("private"));
        service.handle(Command::ClearHistory, context).unwrap();
        assert!(service.snapshot().report.is_none());
        assert!(service.snapshot().history.is_empty());
        assert!(
            Service::new(directory.clone())
                .snapshot()
                .history
                .is_empty()
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn background_cursor_survives_restart_and_manual_checks_do_not_advance_it() {
        let mut random = [0; 8];
        getrandom::fill(&mut random).unwrap();
        let directory =
            std::env::temp_dir().join(format!("verge-rotation-{}", hex::encode(random)));
        let context = checks::Context {
            socket: directory.join("missing.sock"),
            controller: None,
            data_dir: directory.clone(),
            profiles: crate::config::FileProfileStore::open(directory.clone()).unwrap(),
            services: Vec::new(),
            recovery: directory.join("recovery.json"),
            target: None,
            helper_socket: directory.join("helper.sock"),
            tun_connected: false,
            errors: None,
            connections: None,
            epoch: Arc::new(AtomicU64::new(0)),
            active_probes: false,
            sample_cursor: 0,
        };
        let mut service = Service::new(directory.clone());
        service
            .handle(Command::SetActiveProbes { enabled: true }, context.clone())
            .unwrap();
        for (background, expected) in [(true, 1), (false, 1), (true, 2)] {
            service
                .start_check(context.clone(), None, background)
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while service.snapshot().busy() {
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(service.state.lock().unwrap().sample_cursor, expected);
            service = Service::new(directory.clone());
            assert_eq!(service.state.lock().unwrap().sample_cursor, expected);
        }
        service.handle(Command::ClearHistory, context).unwrap();
        assert_eq!(
            Service::new(directory.clone())
                .state
                .lock()
                .unwrap()
                .sample_cursor,
            2
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn network_warning_burst_advances_check_and_expires_old_errors() {
        let directory = std::env::temp_dir().join(format!("verge-observer-{}", std::process::id()));
        let service = Service::new(directory);
        {
            let mut state = service.state.lock().unwrap();
            state.snapshot.observe = true;
            state.next_check = Instant::now() + Duration::from_secs(900);
            state.observed_errors.extend([now() - 301; 3]);
        }
        for _ in 0..3 {
            service.observe(&crate::domain::RealtimeEvent::Log(
                crate::domain::LogEvent {
                    source: crate::domain::LogSource::Mihomo,
                    level: "warning".into(),
                    payload: "[TCP] dial Proxy error: timeout".into(),
                },
            ));
        }
        assert_eq!(service.observations().0, Some(3));
        assert!(
            service.state.lock().unwrap().next_check <= Instant::now() + Duration::from_secs(60)
        );
    }
}
