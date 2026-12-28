//! Local, deterministic Network Doctor checks and safe selector failover plans.
mod checks;
mod failover;
mod service;
#[cfg(test)]
mod tests;
pub(crate) use checks::Context;
pub(crate) use checks::audit_runtime_yaml;
pub(crate) fn run_readonly_check(context: &checks::Context) -> Result<Report, AppError> {
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = checks::check(context, now(), None, false, &cancel, |_| {})?;
    Ok(result.report)
}
#[cfg(all(test, target_os = "macos"))]
pub(crate) use checks::proxy_severity;
pub use failover::{
    DEFAULT_COOLDOWN_SECS, DEFAULT_FAILURE_THRESHOLD, FailoverEvent, FailoverPolicy,
    MAX_COOLDOWN_SECS, MAX_FAILURE_THRESHOLD, MAX_TARGET_GROUPS, MIN_COOLDOWN_SECS,
    MIN_FAILURE_THRESHOLD,
};
pub(crate) use service::AutomationPolicyFile;
pub use service::Service;

use crate::domain::{AppError, ErrorCode};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};

pub const CAPABILITY: &str = "optimization_v3";
pub const PROBES: [&str; 2] = [
    "https://www.gstatic.com/generate_204",
    "https://cp.cloudflare.com/generate_204",
];

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Command {
    GetState,
    ClearHistory,
    Check,
    Optimize { group: String },
    Cancel,
    Apply { id: String },
    Configure { observe: bool },
    SetActiveProbes { enabled: bool },
    AllowProbesAndCheck,
    ConfigureFailover { policy: FailoverPolicy },
    RevertFailover { event_id: String },
    ClearFailoverHistory,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    Optimizing,
    Verifying,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Severity {
    Pass,
    Notice,
    Warning,
    Unknown,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Finding {
    pub code: String,
    pub severity: Severity,
    /// Only bounded, local display values; never raw logs/configuration.
    pub detail: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Measurement {
    pub node: String,
    pub target: usize,
    pub delay_ms: Option<u32>,
    pub captured_at: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Plan {
    pub id: String,
    pub group: String,
    pub previous: String,
    pub proposed: String,
    pub expires_at: u64,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Report {
    pub id: u64,
    pub captured_at: u64,
    pub completed_at: u64,
    pub findings: Vec<Finding>,
    pub measurements: Vec<Measurement>,
    pub groups: Vec<String>,
    pub cancelled: bool,
    pub partial: bool,
    pub background: bool,
    pub plan: Option<Plan>,
    pub outcome: Option<String>,
    pub explanation: Option<String>,
}

pub(crate) fn default_active_probes() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Snapshot {
    pub revision: u64,
    pub phase: Phase,
    pub report: Option<Report>,
    pub history: Vec<Report>,
    pub observe: bool,
    #[serde(default = "default_active_probes")]
    pub active_probes: bool,
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failover_error: Option<String>,
    #[serde(default)]
    pub failover_policy: FailoverPolicy,
    #[serde(default)]
    pub failover_history: Vec<FailoverEvent>,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            revision: 0,
            phase: Phase::default(),
            report: None,
            history: Vec::new(),
            observe: false,
            active_probes: default_active_probes(),
            error: None,
            failover_error: None,
            failover_policy: FailoverPolicy::default(),
            failover_history: Vec::new(),
        }
    }
}

impl Snapshot {
    pub fn busy(&self) -> bool {
        self.phase != Phase::Idle
    }
}

pub(crate) fn error(message: &str) -> AppError {
    AppError::new(ErrorCode::Conflict, message)
}

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(crate) fn digest(bytes: impl AsRef<[u8]>) -> String {
    hex::encode(Sha256::digest(bytes.as_ref()))
}

/// Redact names that appear to carry URLs or credentials and bound length for display.
pub(crate) fn sanitize_label(value: &str) -> String {
    let lower = value.to_ascii_lowercase();
    if [
        "://",
        "token",
        "secret",
        "password",
        "authorization",
        "api_key",
        "sk-",
    ]
    .iter()
    .any(|key| lower.contains(key))
    {
        "[redacted]".into()
    } else {
        let cleaned: String = value.chars().filter(|ch| !ch.is_control()).collect();
        if cleaned.chars().count() <= 96 {
            cleaned
        } else {
            cleaned.chars().take(96).collect()
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub enum LocalIssue {
    NoProfile,
    CoreUnreachable,
    SystemProxyMismatch,
    TunDisconnected,
    HelperUnavailable { detail: String },
    ConfigAudit { detail: String },
    RecentErrors { count: String },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct ProbeSummary {
    pub passed: usize,
    pub failed: usize,
    pub min_ms: Option<u32>,
    pub max_ms: Option<u32>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct LocalSummary {
    pub issues: Vec<LocalIssue>,
    pub probes: Option<ProbeSummary>,
    pub all_local_passed: bool,
    pub has_unknown_local: bool,
}

/// Derive a fresh, deterministic, localization-ready summary from the latest evidence in `report`.
pub fn summarize_local(report: &Report) -> Option<LocalSummary> {
    if report.findings.is_empty() && report.measurements.is_empty() {
        return None;
    }
    let mut issues = Vec::new();
    let mut profile_passed = false;
    let mut core_passed = false;
    let mut has_unknown_local = false;
    for finding in &report.findings {
        match (finding.code.as_str(), finding.severity) {
            ("profile", Severity::Pass) => profile_passed = true,
            ("profile", Severity::Unknown) => issues.push(LocalIssue::NoProfile),
            ("core", Severity::Pass) => core_passed = true,
            ("core", Severity::Warning) => issues.push(LocalIssue::CoreUnreachable),
            ("system_proxy", Severity::Warning) => issues.push(LocalIssue::SystemProxyMismatch),
            ("tun", Severity::Warning) => issues.push(LocalIssue::TunDisconnected),
            ("helper", Severity::Warning) => issues.push(LocalIssue::HelperUnavailable {
                detail: finding.detail.clone(),
            }),
            ("config_audit", Severity::Warning | Severity::Notice)
                if !finding.detail.is_empty() =>
            {
                issues.push(LocalIssue::ConfigAudit {
                    detail: finding.detail.clone(),
                });
            }
            ("logs", Severity::Warning) if !finding.detail.is_empty() => {
                issues.push(LocalIssue::RecentErrors {
                    count: finding.detail.clone(),
                });
            }
            (code, Severity::Unknown)
                if !matches!(
                    code,
                    "probes_disabled" | "logs" | "connections" | "direct_mode" | "routes"
                ) =>
            {
                has_unknown_local = true;
            }
            _ => {}
        }
    }
    // Use the latest measurement per (node, target) so post-apply verification supersedes earlier rounds.
    let mut latest: Vec<(&str, usize, Option<u32>)> = Vec::new();
    for measurement in &report.measurements {
        if let Some(slot) = latest
            .iter_mut()
            .find(|(node, target, _)| *node == measurement.node && *target == measurement.target)
        {
            slot.2 = measurement.delay_ms;
        } else {
            latest.push((&measurement.node, measurement.target, measurement.delay_ms));
        }
    }
    let probes = if latest.is_empty() {
        None
    } else {
        let mut passed = 0usize;
        let mut failed = 0usize;
        let mut min_ms: Option<u32> = None;
        let mut max_ms: Option<u32> = None;
        for (_, _, delay_ms) in latest {
            if let Some(delay) = delay_ms.filter(|delay| *delay > 0) {
                passed += 1;
                min_ms = Some(min_ms.map_or(delay, |prev| prev.min(delay)));
                max_ms = Some(max_ms.map_or(delay, |prev| prev.max(delay)));
            } else {
                failed += 1;
            }
        }
        Some(ProbeSummary {
            passed,
            failed,
            min_ms,
            max_ms,
        })
    };
    let all_local_passed = issues.is_empty() && !has_unknown_local && profile_passed && core_passed;
    Some(LocalSummary {
        issues,
        probes,
        all_local_passed,
        has_unknown_local,
    })
}
