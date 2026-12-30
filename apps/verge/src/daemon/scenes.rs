use std::time::{Duration, Instant};

use crate::domain::{
    AppError, NetworkContext, NetworkSceneAction, NetworkSceneRule, NetworkSceneStatus, RunMode,
    match_network_scene,
};

pub const DEFAULT_SCENE_DEBOUNCE: Duration = Duration::from_secs(3);

/// Debounced network scene state machine.
/// Only fires when the observed `NetworkContext` genuinely changes and remains stable
/// for `debounce`, guaranteeing it never repeatedly overrides manual user adjustments.
pub(super) struct SceneEngine {
    debounce: Duration,
    last_raw: Option<NetworkContext>,
    pending_since: Option<Instant>,
    last_applied_context: Option<NetworkContext>,
    status: NetworkSceneStatus,
}

impl SceneEngine {
    pub fn new(initial: NetworkContext, debounce: Duration) -> Self {
        Self {
            debounce,
            last_raw: Some(initial.clone()),
            pending_since: None,
            last_applied_context: Some(initial.clone()),
            status: NetworkSceneStatus {
                context: initial,
                ..Default::default()
            },
        }
    }

    pub fn poll(
        &mut self,
        now: Instant,
        context: NetworkContext,
        rules: &[NetworkSceneRule],
    ) -> Option<NetworkSceneRule> {
        self.status.context = context.clone();
        if self.last_raw.as_ref() != Some(&context) {
            self.last_raw = Some(context);
            self.pending_since = Some(now);
            return None;
        }
        if let Some(since) = self.pending_since {
            if now.saturating_duration_since(since) < self.debounce {
                return None;
            }
            self.pending_since = None;
        }
        if self.last_applied_context.as_ref() == Some(&context) {
            return None;
        }
        self.last_applied_context = Some(context.clone());
        match match_network_scene(rules, &context) {
            Some(rule) => Some(rule.clone()),
            None => {
                self.status.matched_rule_id = None;
                self.status.matched_rule_name = None;
                self.status.last_error = None;
                None
            }
        }
    }

    pub fn record_applied(
        &mut self,
        rule: &NetworkSceneRule,
        applied_at: u64,
        error: Option<String>,
    ) {
        self.status.matched_rule_id = Some(rule.id.clone());
        self.status.matched_rule_name = Some(rule.name.clone());
        self.status.last_applied_at = Some(applied_at);
        self.status.last_error = error;
    }

    /// Deadline at which a newly observed context change finishes its debounce window
    /// and should be re-read to confirm the scene transition.
    pub fn pending_confirmation_deadline(&self) -> Option<Instant> {
        self.pending_since.map(|since| since + self.debounce)
    }

    pub fn status(&self) -> NetworkSceneStatus {
        self.status.clone()
    }
}

pub(super) trait SceneActionTarget {
    fn set_mode(&mut self, mode: RunMode) -> Result<(), AppError>;
    fn select_proxy(&mut self, group: &str, node: &str) -> Result<(), AppError>;
    fn set_system_proxy(&mut self, enabled: bool) -> Result<(), AppError>;
    fn is_dev_channel(&self) -> bool;
}

/// Execute all actions in a matched `NetworkSceneAction`.
/// Collects non-fatal errors so one failed sub-action does not silently skip the rest.
pub(super) fn apply_scene_action<T: SceneActionTarget>(
    target: &mut T,
    action: &NetworkSceneAction,
) -> Option<String> {
    let mut errors = Vec::new();
    if let Some(mode) = action.mode
        && let Err(err) = target.set_mode(mode)
    {
        errors.push(format!("mode: {}", err.message));
    }
    if let (Some(group), Some(node)) = (&action.select_group, &action.select_node)
        && let Err(err) = target.select_proxy(group, node)
    {
        errors.push(format!("select({group}->{node}): {}", err.message));
    }
    if let Some(enabled) = action.system_proxy {
        if target.is_dev_channel() {
            errors.push("system_proxy skipped in dev channel".into());
        } else if let Err(err) = target.set_system_proxy(enabled) {
            errors.push(format!("system_proxy({enabled}): {}", err.message));
        }
    }
    (!errors.is_empty()).then(|| errors.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::NetworkSceneMatch;

    fn ctx(service: &str, ssid: Option<&str>) -> NetworkContext {
        NetworkContext {
            primary_service: Some(service.into()),
            primary_interface: Some("en0".into()),
            wifi_ssid: ssid.map(str::to_owned),
        }
    }

    fn office_rule() -> NetworkSceneRule {
        NetworkSceneRule {
            id: "office".into(),
            name: "Office".into(),
            enabled: true,
            matcher: NetworkSceneMatch::SsidExact {
                value: "Office-5G".into(),
            },
            action: NetworkSceneAction {
                mode: Some(RunMode::Direct),
                select_group: Some("PROXY".into()),
                select_node: Some("HK-01".into()),
                system_proxy: Some(false),
            },
        }
    }

    #[test]
    fn debounces_transitions_and_never_retriggers_on_unchanged_network() {
        let rules = vec![office_rule()];
        let start = Instant::now();
        let mut engine = SceneEngine::new(ctx("Wi-Fi", Some("Home-5G")), Duration::from_secs(3));

        // Unchanged initial context never triggers.
        assert!(
            engine
                .poll(
                    start + Duration::from_secs(1),
                    ctx("Wi-Fi", Some("Home-5G")),
                    &rules
                )
                .is_none()
        );

        // Switch to Office-5G: debounced for 3 seconds.
        assert!(
            engine
                .poll(
                    start + Duration::from_secs(2),
                    ctx("Wi-Fi", Some("Office-5G")),
                    &rules
                )
                .is_none()
        );
        assert!(
            engine
                .poll(
                    start + Duration::from_secs(4),
                    ctx("Wi-Fi", Some("Office-5G")),
                    &rules
                )
                .is_none()
        );

        // Stable after 3s -> fires once!
        let matched = engine
            .poll(
                start + Duration::from_secs(5),
                ctx("Wi-Fi", Some("Office-5G")),
                &rules,
            )
            .expect("should fire after debounce");
        assert_eq!(matched.id, "office");
        engine.record_applied(&matched, 1_000, None);
        assert_eq!(engine.status().matched_rule_id.as_deref(), Some("office"));

        // Staying on Office-5G must NEVER fire again (protects manual user overrides).
        for offset in [6, 10, 30, 120] {
            assert!(
                engine
                    .poll(
                        start + Duration::from_secs(offset),
                        ctx("Wi-Fi", Some("Office-5G")),
                        &rules,
                    )
                    .is_none()
            );
        }

        // Moving to an unmatched network clears matched_rule_id after debounce.
        assert!(
            engine
                .poll(
                    start + Duration::from_secs(130),
                    ctx("Ethernet", None),
                    &rules
                )
                .is_none()
        );
        assert!(
            engine
                .poll(
                    start + Duration::from_secs(134),
                    ctx("Ethernet", None),
                    &rules
                )
                .is_none()
        );
        assert!(engine.status().matched_rule_id.is_none());
    }

    struct MockTarget {
        dev: bool,
        calls: Vec<String>,
    }

    impl SceneActionTarget for MockTarget {
        fn set_mode(&mut self, mode: RunMode) -> Result<(), AppError> {
            self.calls.push(format!("mode:{mode:?}"));
            Ok(())
        }
        fn select_proxy(&mut self, group: &str, node: &str) -> Result<(), AppError> {
            self.calls.push(format!("select:{group}:{node}"));
            Ok(())
        }
        fn set_system_proxy(&mut self, enabled: bool) -> Result<(), AppError> {
            self.calls.push(format!("proxy:{enabled}"));
            Ok(())
        }
        fn is_dev_channel(&self) -> bool {
            self.dev
        }
    }

    #[test]
    fn executes_combined_actions_and_respects_dev_channel_guard() {
        let action = office_rule().action;
        let mut prod = MockTarget {
            dev: false,
            calls: Vec::new(),
        };
        assert_eq!(apply_scene_action(&mut prod, &action), None);
        assert_eq!(
            prod.calls,
            vec!["mode:Direct", "select:PROXY:HK-01", "proxy:false"]
        );

        let mut dev = MockTarget {
            dev: true,
            calls: Vec::new(),
        };
        let note = apply_scene_action(&mut dev, &action);
        assert!(note.is_some());
        assert_eq!(dev.calls, vec!["mode:Direct", "select:PROXY:HK-01"]);
    }

    #[test]
    fn pending_confirmation_deadline_tracks_transition_window() {
        let rules = vec![office_rule()];
        let start = Instant::now();
        let mut engine = SceneEngine::new(ctx("Wi-Fi", Some("Home-5G")), Duration::from_secs(3));
        assert_eq!(engine.pending_confirmation_deadline(), None);

        assert!(
            engine
                .poll(
                    start + Duration::from_secs(2),
                    ctx("Wi-Fi", Some("Office-5G")),
                    &rules,
                )
                .is_none()
        );
        assert_eq!(
            engine.pending_confirmation_deadline(),
            Some(start + Duration::from_secs(5))
        );

        // Before deadline expires, deadline remains unchanged.
        assert!(
            engine
                .poll(
                    start + Duration::from_secs(4),
                    ctx("Wi-Fi", Some("Office-5G")),
                    &rules,
                )
                .is_none()
        );
        assert_eq!(
            engine.pending_confirmation_deadline(),
            Some(start + Duration::from_secs(5))
        );

        // Confirming at deadline clears pending confirmation state.
        let matched = engine.poll(
            start + Duration::from_secs(5),
            ctx("Wi-Fi", Some("Office-5G")),
            &rules,
        );
        assert!(matched.is_some());
        assert_eq!(engine.pending_confirmation_deadline(), None);
    }
}
