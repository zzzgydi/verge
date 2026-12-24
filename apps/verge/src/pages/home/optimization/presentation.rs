use crate::i18n::Lang;
use crate::optimization::{Finding, Measurement, Phase, Report, Severity, Snapshot};
use crate::ui::Page;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Next {
    Check,
    Probe,
    Profiles,
    Network,
    Proxies,
    Compare,
    Review,
    Logs,
    None,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum VisualState {
    Running,
    Healthy,
    Attention,
    Fault,
    Ready,
}

impl VisualState {
    pub(super) fn label_key(self) -> &'static str {
        match self {
            Self::Running => "health.state_running",
            Self::Healthy => "health.state_healthy",
            Self::Attention => "health.state_attention",
            Self::Fault => "health.state_fault",
            Self::Ready => "health.state_ready",
        }
    }
}

pub(super) struct Verdict {
    pub title: &'static str,
    pub detail: &'static str,
    pub next: Next,
    pub state: VisualState,
}

fn verdict(title: &'static str, detail: &'static str, next: Next, state: VisualState) -> Verdict {
    Verdict {
        title,
        detail,
        next,
        state,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum LocalAction {
    Profiles,
    Network,
    Proxies,
    Logs,
}

impl LocalAction {
    pub(super) fn page(self) -> Page {
        match self {
            Self::Profiles => Page::Profiles,
            Self::Network => Page::Settings,
            Self::Proxies => Page::Proxies,
            Self::Logs => Page::Logs,
        }
    }

    pub(super) fn label_key(self) -> &'static str {
        match self {
            Self::Profiles => "health.open_profiles",
            Self::Network => "health.open_network",
            Self::Proxies => "health.open_proxies",
            Self::Logs => "health.open_logs",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct LocalCheckItem {
    pub code: &'static str,
    pub label_key: &'static str,
    pub status_key: &'static str,
    pub detail: String,
    pub severity: Severity,
    pub action: Option<LocalAction>,
}

pub(super) fn finding<'a>(report: &'a Report, code: &str) -> Option<&'a Finding> {
    report.findings.iter().find(|f| f.code == code)
}

pub(super) fn nodes(report: &Report) -> Vec<(&str, [Option<&Measurement>; 2])> {
    let mut result: Vec<(&str, [Option<&Measurement>; 2])> = Vec::new();
    for m in &report.measurements {
        if m.target >= 2 {
            continue;
        }
        let index = result
            .iter()
            .position(|(name, _)| *name == m.node)
            .unwrap_or_else(|| {
                result.push((&m.node, [None, None]));
                result.len() - 1
            });
        // Later verification replaces earlier attempts in the compact result; details keep all rounds.
        result[index].1[m.target] = Some(m);
    }
    result
}

pub(super) fn node_samples<'a>(
    report: &'a Report,
    node_name: &str,
) -> [Option<&'a Measurement>; 2] {
    nodes(report)
        .into_iter()
        .find(|(name, _)| *name == node_name)
        .map(|(_, samples)| samples)
        .unwrap_or([None, None])
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct ProbeStats {
    pub passed: usize,
    pub failed: usize,
    pub min_ms: Option<u32>,
    pub max_ms: Option<u32>,
}

pub(super) fn probe_stats(report: &Report) -> ProbeStats {
    let measured = nodes(report);
    let mut stats = ProbeStats::default();
    for (_, samples) in measured {
        for sample in samples.into_iter().flatten() {
            if let Some(ms) = sample.delay_ms.filter(|ms| *ms > 0) {
                stats.passed += 1;
                stats.min_ms = Some(stats.min_ms.map_or(ms, |prev| prev.min(ms)));
                stats.max_ms = Some(stats.max_ms.map_or(ms, |prev| prev.max(ms)));
            } else {
                stats.failed += 1;
            }
        }
    }
    stats
}

pub(super) fn format_config_audit_detail(lang: Lang, detail: &str) -> String {
    let zh = lang == Lang::ZhCn;
    let parts: Vec<String> = detail
        .split(';')
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .map(|token| match token {
            "fake-ip-without-dns" => {
                if zh {
                    "已启用 Fake-IP 但未开启 DNS".into()
                } else {
                    "Fake-IP is enabled without DNS".into()
                }
            }
            "mixed-port=0" => {
                if zh {
                    "混合代理端口为 0，部分应用可能无法接入".into()
                } else {
                    "Mixed proxy port is disabled (0)".into()
                }
            }
            "tcp-concurrent=off" => {
                if zh {
                    "未开启 TCP 并发连接".into()
                } else {
                    "TCP concurrent dialing is off".into()
                }
            }
            _ => {
                if let Some(count) = token.strip_prefix("process-rules=") {
                    if zh {
                        format!("含 {count} 条进程规则")
                    } else {
                        format!("{count} process rules active")
                    }
                } else {
                    token.to_owned()
                }
            }
        })
        .collect();
    parts.join(if zh { "；" } else { "; " })
}

pub(super) fn partition_local_checks(
    report: &Report,
) -> (Vec<LocalCheckItem>, Vec<LocalCheckItem>) {
    let mut alerts = Vec::new();
    let mut passed = Vec::new();

    for f in &report.findings {
        match f.code.as_str() {
            "profile" => match f.severity {
                Severity::Pass => passed.push(LocalCheckItem {
                    code: "profile",
                    label_key: "optimization.profile",
                    status_key: "health.profile_ok",
                    detail: String::new(),
                    severity: Severity::Pass,
                    action: None,
                }),
                _ => alerts.push(LocalCheckItem {
                    code: "profile",
                    label_key: "optimization.profile",
                    status_key: "health.profile_missing",
                    detail: String::new(),
                    severity: Severity::Warning,
                    action: Some(LocalAction::Profiles),
                }),
            },
            "core" => match f.severity {
                Severity::Pass => passed.push(LocalCheckItem {
                    code: "core",
                    label_key: "optimization.core",
                    status_key: "health.core_ok",
                    detail: String::new(),
                    severity: Severity::Pass,
                    action: None,
                }),
                _ => alerts.push(LocalCheckItem {
                    code: "core",
                    label_key: "optimization.core",
                    status_key: "health.core_unreachable",
                    detail: String::new(),
                    severity: Severity::Warning,
                    action: None,
                }),
            },
            "system_proxy" => match f.severity {
                Severity::Pass => passed.push(LocalCheckItem {
                    code: "system_proxy",
                    label_key: "optimization.system_proxy",
                    status_key: "health.proxy_ok",
                    detail: String::new(),
                    severity: Severity::Pass,
                    action: None,
                }),
                Severity::Notice => passed.push(LocalCheckItem {
                    code: "system_proxy",
                    label_key: "optimization.system_proxy",
                    status_key: "health.proxy_unmanaged",
                    detail: String::new(),
                    severity: Severity::Pass,
                    action: None,
                }),
                Severity::Warning => alerts.push(LocalCheckItem {
                    code: "system_proxy",
                    label_key: "optimization.system_proxy",
                    status_key: "health.proxy_different",
                    detail: String::new(),
                    severity: Severity::Warning,
                    action: Some(LocalAction::Network),
                }),
                Severity::Unknown => {}
            },
            "tun" => match f.severity {
                Severity::Warning => alerts.push(LocalCheckItem {
                    code: "tun",
                    label_key: "optimization.tun",
                    status_key: "health.tun_disconnected",
                    detail: String::new(),
                    severity: Severity::Warning,
                    action: Some(LocalAction::Network),
                }),
                Severity::Notice | Severity::Pass => passed.push(LocalCheckItem {
                    code: "tun",
                    label_key: "optimization.tun",
                    status_key: "health.tun_ok",
                    detail: String::new(),
                    severity: Severity::Pass,
                    action: None,
                }),
                Severity::Unknown => {}
            },
            "helper" => match f.severity {
                Severity::Warning => alerts.push(LocalCheckItem {
                    code: "helper",
                    label_key: "optimization.helper",
                    status_key: match f.detail.as_str() {
                        "missing" => "health.helper_missing",
                        "incompatible" => "health.helper_incompatible",
                        _ => "health.helper_issue",
                    },
                    detail: String::new(),
                    severity: Severity::Warning,
                    action: Some(LocalAction::Network),
                }),
                Severity::Pass => passed.push(LocalCheckItem {
                    code: "helper",
                    label_key: "optimization.helper",
                    status_key: "health.helper_ready",
                    detail: String::new(),
                    severity: Severity::Pass,
                    action: None,
                }),
                Severity::Notice => passed.push(LocalCheckItem {
                    code: "helper",
                    label_key: "optimization.helper",
                    status_key: if f.detail == "incompatible" {
                        "health.helper_incompatible"
                    } else {
                        "health.helper_optional"
                    },
                    detail: String::new(),
                    severity: Severity::Pass,
                    action: None,
                }),
                Severity::Unknown => {}
            },
            "config_audit" => match f.severity {
                Severity::Warning => alerts.push(LocalCheckItem {
                    code: "config_audit",
                    label_key: "optimization.config_audit",
                    status_key: "health.config_audit_warning",
                    detail: f.detail.clone(),
                    severity: Severity::Warning,
                    action: Some(LocalAction::Profiles),
                }),
                Severity::Notice if !f.detail.is_empty() && f.detail != "clean" => {
                    alerts.push(LocalCheckItem {
                        code: "config_audit",
                        label_key: "optimization.config_audit",
                        status_key: "health.config_audit_notice",
                        detail: f.detail.clone(),
                        severity: Severity::Notice,
                        action: Some(LocalAction::Profiles),
                    })
                }
                Severity::Pass | Severity::Notice => passed.push(LocalCheckItem {
                    code: "config_audit",
                    label_key: "optimization.config_audit",
                    status_key: "health.config_audit_clean",
                    detail: String::new(),
                    severity: Severity::Pass,
                    action: None,
                }),
                Severity::Unknown => {}
            },
            "logs" => match f.severity {
                Severity::Warning => alerts.push(LocalCheckItem {
                    code: "logs",
                    label_key: "optimization.logs",
                    status_key: "health.logs_errors",
                    detail: f.detail.clone(),
                    severity: Severity::Warning,
                    action: Some(LocalAction::Logs),
                }),
                Severity::Notice | Severity::Pass => passed.push(LocalCheckItem {
                    code: "logs",
                    label_key: "optimization.logs",
                    status_key: "health.logs_clean",
                    detail: String::new(),
                    severity: Severity::Pass,
                    action: None,
                }),
                Severity::Unknown => {}
            },
            "dns" if f.severity == Severity::Notice || f.severity == Severity::Pass => {
                passed.push(LocalCheckItem {
                    code: "dns",
                    label_key: "optimization.dns",
                    status_key: "health.dns_enabled",
                    detail: String::new(),
                    severity: Severity::Pass,
                    action: None,
                });
            }
            "direct_mode" => alerts.push(LocalCheckItem {
                code: "direct_mode",
                label_key: "optimization.routes",
                status_key: "health.direct_mode_note",
                detail: String::new(),
                severity: Severity::Notice,
                action: Some(LocalAction::Network),
            }),
            "routes" if f.severity == Severity::Unknown => alerts.push(LocalCheckItem {
                code: "routes",
                label_key: "optimization.routes",
                status_key: "health.routes_missing",
                detail: String::new(),
                severity: Severity::Notice,
                action: Some(LocalAction::Proxies),
            }),
            "probes_disabled" => alerts.push(LocalCheckItem {
                code: "probes_disabled",
                label_key: "health.active_probes",
                status_key: "health.probes_off_note",
                detail: String::new(),
                severity: Severity::Notice,
                action: None,
            }),
            _ => {}
        }
    }

    (alerts, passed)
}

pub(super) fn summarize(snapshot: &Snapshot) -> Verdict {
    use Next::*;
    use Severity::*;
    use VisualState::*;
    match snapshot.phase {
        Phase::Checking => {
            return verdict("health.checking", "health.checking_detail", None, Running);
        }
        Phase::Optimizing => {
            return verdict("health.comparing", "health.comparing_detail", None, Running);
        }
        Phase::Verifying => {
            return verdict("health.verifying", "health.verifying_detail", None, Running);
        }
        Phase::Idle => {}
    }
    if snapshot.error.as_deref().is_some_and(|e| {
        matches!(
            e,
            "optimization.apply_unknown" | "optimization.recovery_failed"
        )
    }) || snapshot.report.as_ref().is_some_and(|r| {
        matches!(
            r.outcome.as_deref(),
            Some("optimization.apply_unknown" | "optimization.recovery_failed")
        )
    }) {
        return verdict(
            "health.uncertain",
            "health.uncertain_detail",
            Proxies,
            Fault,
        );
    }
    let Some(r) = &snapshot.report else {
        if snapshot.error.is_some() {
            return verdict(
                "health.incomplete",
                "health.incomplete_detail",
                Check,
                Attention,
            );
        }
        return verdict("health.ready", "health.ready_detail", Check, Ready);
    };
    if r.cancelled {
        return verdict(
            "health.cancelled",
            "health.cancelled_detail",
            Check,
            Attention,
        );
    }
    if finding(r, "stale").is_some() {
        return verdict("health.stale", "health.stale_detail", Check, Attention);
    }
    if finding(r, "profile").is_some_and(|f| f.severity == Unknown) {
        return verdict(
            "health.no_profile",
            "health.no_profile_detail",
            Profiles,
            Fault,
        );
    }
    if finding(r, "core").is_some_and(|f| f.severity == Warning) {
        return verdict("health.core_down", "health.core_down_detail", Check, Fault);
    }
    if finding(r, "system_proxy").is_some_and(|f| f.severity == Warning) {
        return verdict(
            "health.proxy_mismatch",
            "health.proxy_mismatch_detail",
            Network,
            Fault,
        );
    }
    if finding(r, "tun").is_some_and(|f| f.severity == Warning) {
        return verdict(
            "health.tun_problem",
            "health.tun_problem_detail",
            Network,
            Fault,
        );
    }
    if finding(r, "helper").is_some_and(|f| f.severity == Warning) {
        return verdict(
            "health.tun_problem",
            "health.tun_problem_detail",
            Network,
            Fault,
        );
    }
    if finding(r, "config_audit").is_some_and(|f| f.severity == Warning) {
        return verdict(
            "health.config_problem",
            "health.config_problem_detail",
            Profiles,
            Fault,
        );
    }
    if finding(r, "check_failed").is_some() || snapshot.error.is_some() {
        return verdict(
            "health.incomplete",
            "health.incomplete_detail",
            Check,
            Attention,
        );
    }
    if r.plan.is_some() {
        return verdict(
            "health.candidate",
            "health.candidate_detail",
            Review,
            Attention,
        );
    }
    if r.outcome.as_deref() == Some("optimization.applied") {
        return verdict("health.switched", "health.switched_detail", None, Healthy);
    }
    if matches!(
        r.outcome.as_deref(),
        Some("optimization.restored" | "optimization.not_applied")
    ) {
        return verdict(
            "health.not_fixed",
            "health.not_fixed_detail",
            Compare,
            Fault,
        );
    }
    match r.outcome.as_deref() {
        Some("optimization.no_candidate") => {
            return verdict(
                "health.no_candidate",
                "health.no_candidate_detail",
                Proxies,
                Fault,
            );
        }
        Some("optimization.inconclusive") => {
            return verdict(
                "health.insufficient",
                "health.insufficient_detail",
                Check,
                Attention,
            );
        }
        _ => {}
    }
    if nodes(r).iter().any(|(_, probes)| {
        probes
            .iter()
            .flatten()
            .any(|m| m.delay_ms.is_none_or(|d| d == 0))
    }) {
        return verdict(
            "health.probe_problem",
            "health.probe_problem_detail",
            if r.groups.is_empty() { Check } else { Compare },
            Fault,
        );
    }
    if finding(r, "logs").is_some_and(|f| f.severity == Warning) {
        return verdict(
            "health.log_problem",
            "health.log_problem_detail",
            Logs,
            Attention,
        );
    }
    if finding(r, "direct_mode").is_some() {
        return verdict("health.direct", "health.direct_detail", Network, Attention);
    }
    if finding(r, "probes_disabled").is_some() {
        return verdict(
            "health.local_only",
            "health.local_only_detail",
            Probe,
            Attention,
        );
    }
    let measured = nodes(r);
    if !measured.is_empty()
        && measured.iter().all(|(_, probes)| {
            probes
                .iter()
                .all(|m| m.is_some_and(|m| m.delay_ms.is_some_and(|d| d > 0)))
        })
    {
        return verdict(
            "health.reachable",
            if r.partial {
                "health.reachable_partial"
            } else {
                "health.reachable_detail"
            },
            None,
            Healthy,
        );
    }
    verdict(
        "health.incomplete",
        "health.incomplete_detail",
        Check,
        Attention,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(findings: &[(&str, Severity)]) -> Snapshot {
        Snapshot {
            report: Some(Report {
                findings: findings
                    .iter()
                    .map(|(code, severity)| Finding {
                        code: (*code).into(),
                        severity: *severity,
                        detail: String::new(),
                    })
                    .collect(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn conclusions_prioritize_actionable_faults_and_do_not_invent_connectivity() {
        let local = state(&[
            ("core", Severity::Pass),
            ("probes_disabled", Severity::Unknown),
        ]);
        assert_eq!(summarize(&local).next, Next::Probe);
        assert_ne!(summarize(&local).state, VisualState::Healthy);
        for (code, severity, next) in [
            ("profile", Severity::Unknown, Next::Profiles),
            ("core", Severity::Warning, Next::Check),
            ("system_proxy", Severity::Warning, Next::Network),
            ("logs", Severity::Warning, Next::Logs),
        ] {
            assert_eq!(
                summarize(&state(&[
                    (code, severity),
                    ("probes_disabled", Severity::Unknown)
                ]))
                .next,
                next
            );
        }
    }

    #[test]
    fn comparison_outcomes_explain_why_no_switch_was_proposed() {
        for (outcome, title, next) in [
            (
                "optimization.no_candidate",
                "health.no_candidate",
                Next::Proxies,
            ),
            (
                "optimization.inconclusive",
                "health.insufficient",
                Next::Check,
            ),
        ] {
            let mut snapshot = state(&[]);
            let report = snapshot.report.as_mut().unwrap();
            report.outcome = Some(outcome.into());
            report.measurements.push(Measurement {
                node: "failed attempt".into(),
                target: 0,
                delay_ms: None,
                captured_at: 1,
            });
            let verdict = summarize(&snapshot);
            assert_eq!(verdict.title, title);
            assert_eq!(verdict.next, next);
            assert_ne!(verdict.state, VisualState::Healthy);
        }
    }

    #[test]
    fn historical_failure_is_not_promoted_to_success() {
        let mut report = Report {
            measurements: (0..2)
                .map(|target| Measurement {
                    node: "a".into(),
                    target,
                    delay_ms: Some(20),
                    captured_at: 1,
                })
                .collect(),
            ..Default::default()
        };
        assert_eq!(
            summarize(&Snapshot {
                report: Some(report.clone()),
                ..Default::default()
            })
            .title,
            "health.reachable"
        );
        report.findings.push(Finding {
            code: "check_failed".into(),
            severity: Severity::Unknown,
            detail: String::new(),
        });
        assert_eq!(
            summarize(&Snapshot {
                report: Some(report.clone()),
                ..Default::default()
            })
            .title,
            "health.incomplete"
        );
        report.outcome = Some("optimization.apply_unknown".into());
        assert_eq!(
            summarize(&Snapshot {
                report: Some(report),
                ..Default::default()
            })
            .title,
            "health.uncertain"
        );
    }

    #[test]
    fn stable_single_target_failure_is_not_described_as_fluctuation() {
        let report = Report {
            outcome: Some("optimization.inconclusive".into()),
            measurements: [0, 1, 0, 1]
                .into_iter()
                .map(|target| Measurement {
                    node: "a".into(),
                    target,
                    delay_ms: if target == 0 { None } else { Some(20) },
                    captured_at: 1,
                })
                .collect(),
            ..Default::default()
        };
        let verdict = summarize(&Snapshot {
            report: Some(report),
            ..Default::default()
        });
        assert_eq!(verdict.title, "health.insufficient");
        assert_ne!(verdict.state, VisualState::Healthy);
    }

    #[test]
    fn latest_results_are_grouped_but_one_target_is_not_a_pass() {
        let mut s = state(&[]);
        let r = s.report.as_mut().unwrap();
        r.measurements.push(Measurement {
            node: "a".into(),
            target: 0,
            delay_ms: None,
            captured_at: 1,
        });
        r.measurements.push(Measurement {
            node: "a".into(),
            target: 0,
            delay_ms: Some(23),
            captured_at: 2,
        });
        assert_eq!(nodes(r).len(), 1);
        assert_eq!(nodes(r)[0].1[0].unwrap().delay_ms, Some(23));
        assert_ne!(summarize(&s).state, VisualState::Healthy);
        s.report.as_mut().unwrap().measurements.push(Measurement {
            node: "a".into(),
            target: 1,
            delay_ms: Some(40),
            captured_at: 3,
        });
        assert_eq!(summarize(&s).title, "health.reachable");
        s.report.as_mut().unwrap().findings.push(Finding {
            code: "stale".into(),
            severity: Severity::Unknown,
            detail: String::new(),
        });
        assert_eq!(summarize(&s).next, Next::Check);
    }

    #[test]
    fn dynamic_local_checks_pin_tun_helper_config_and_log_alerts_above_passed_baseline() {
        let report = Report {
            findings: vec![
                Finding {
                    code: "profile".into(),
                    severity: Severity::Pass,
                    detail: String::new(),
                },
                Finding {
                    code: "core".into(),
                    severity: Severity::Pass,
                    detail: String::new(),
                },
                Finding {
                    code: "system_proxy".into(),
                    severity: Severity::Pass,
                    detail: String::new(),
                },
                Finding {
                    code: "tun".into(),
                    severity: Severity::Warning,
                    detail: String::new(),
                },
                Finding {
                    code: "config_audit".into(),
                    severity: Severity::Warning,
                    detail: "fake-ip conflict".into(),
                },
                Finding {
                    code: "logs".into(),
                    severity: Severity::Warning,
                    detail: "4".into(),
                },
            ],
            ..Default::default()
        };
        let (alerts, passed) = partition_local_checks(&report);
        let alert_codes: Vec<&str> = alerts.iter().map(|item| item.code).collect();
        let passed_codes: Vec<&str> = passed.iter().map(|item| item.code).collect();
        assert_eq!(alert_codes, vec!["tun", "config_audit", "logs"]);
        assert_eq!(passed_codes, vec!["profile", "core", "system_proxy"]);
        assert_eq!(alerts[0].action, Some(LocalAction::Network));
        assert_eq!(alerts[1].action, Some(LocalAction::Profiles));
        assert_eq!(alerts[2].action, Some(LocalAction::Logs));
    }

    #[test]
    fn config_audit_tokens_are_formatted_into_readable_guidance() {
        assert_eq!(
            format_config_audit_detail(Lang::ZhCn, "tcp-concurrent=off; process-rules=46"),
            "未开启 TCP 并发连接；含 46 条进程规则"
        );
        assert_eq!(
            format_config_audit_detail(Lang::En, "tcp-concurrent=off; process-rules=46"),
            "TCP concurrent dialing is off; 46 process rules active"
        );
        assert_eq!(
            format_config_audit_detail(Lang::ZhCn, "fake-ip-without-dns; mixed-port=0"),
            "已启用 Fake-IP 但未开启 DNS；混合代理端口为 0，部分应用可能无法接入"
        );
        assert_eq!(
            format_config_audit_detail(Lang::En, "fake-ip conflict"),
            "fake-ip conflict"
        );
    }

    #[test]
    fn probe_stats_summarizes_counts_and_latency_bounds() {
        let report = Report {
            measurements: vec![
                Measurement {
                    node: "HK-01".into(),
                    target: 0,
                    delay_ms: Some(42),
                    captured_at: 1,
                },
                Measurement {
                    node: "HK-01".into(),
                    target: 1,
                    delay_ms: Some(118),
                    captured_at: 1,
                },
                Measurement {
                    node: "JP-02".into(),
                    target: 0,
                    delay_ms: None,
                    captured_at: 1,
                },
            ],
            ..Default::default()
        };
        let stats = probe_stats(&report);
        assert_eq!(stats.passed, 2);
        assert_eq!(stats.failed, 1);
        assert_eq!(stats.min_ms, Some(42));
        assert_eq!(stats.max_ms, Some(118));
    }
}
