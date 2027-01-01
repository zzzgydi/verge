use super::*;
use crate::mcp::backend::TapControlArgs;
use crate::tap::TapScopeMode;

const MAX_TTL_SECS: u64 = 900;
const MAX_SESSION_SECS: u64 = 3600;

pub(super) struct Diagnosis {
    owner: String,
    owner_key: Option<(u64, String)>,
    deadline: Instant,
    hard_stop: Instant,
}

fn ttl(seconds: Option<u64>) -> Result<Duration, AppError> {
    seconds
        .filter(|s| (1..=MAX_TTL_SECS).contains(s))
        .map(Duration::from_secs)
        .ok_or_else(|| {
            AppError::new(
                ErrorCode::InvalidInput,
                "Temporary capture requires ttl_secs between 1 and 900",
            )
        })
}

impl Diagnosis {
    fn new(auth: &AuthContext, seconds: Option<u64>, now: Instant) -> Result<Self, AppError> {
        Ok(Self {
            owner: auth.client_name.clone(),
            owner_key: Some((auth.listener_generation, auth.token_sha256.clone())),
            deadline: now + ttl(seconds)?,
            hard_stop: now + Duration::from_secs(MAX_SESSION_SECS),
        })
    }

    // Count the requested interval from successful injection, excluding startup.
    pub(super) fn activated(mut self, now: Instant) -> Self {
        let start = self.hard_stop - Duration::from_secs(MAX_SESSION_SECS);
        self.deadline = now + self.deadline.duration_since(start);
        self.hard_stop = now + Duration::from_secs(MAX_SESSION_SECS);
        self
    }

    pub(super) fn expired(&self, now: Instant) -> bool {
        self.owner_key.is_some() && now >= self.deadline
    }

    fn authorize(&self, auth: &AuthContext, now: Instant) -> Result<(), AppError> {
        if !self.expired(now)
            && self.owner_key.as_ref().is_some_and(|(generation, key)| {
                *generation == auth.listener_generation && *key == auth.token_sha256
            })
        {
            return Ok(());
        }
        Err(AppError::new(
            ErrorCode::PermissionDenied,
            "This temporary capture is not owned by the current MCP credential",
        ))
    }

    fn renew(
        &mut self,
        auth: &AuthContext,
        seconds: Option<u64>,
        now: Instant,
    ) -> Result<(), AppError> {
        self.authorize(auth, now)?;
        let next = self.deadline.max(now + ttl(seconds)?);
        if next > self.hard_stop {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Renewal exceeds the one-hour capture limit",
            ));
        }
        self.deadline = next;
        Ok(())
    }

    fn status(&self, now: Instant) -> TapDiagnosisStatus {
        let taken_over = self.owner_key.is_none();
        let remaining = |end: Instant| {
            if taken_over {
                0
            } else {
                end.saturating_duration_since(now)
                    .as_millis()
                    .div_ceil(1000) as u64
            }
        };
        TapDiagnosisStatus {
            owner: self.owner.clone(),
            taken_over,
            remaining_secs: remaining(self.deadline),
            max_remaining_secs: remaining(self.hard_stop),
        }
    }
}

impl TapManager {
    pub(in crate::daemon) fn instance(&self) -> Option<String> {
        self.instance_id.clone()
    }
    pub(in crate::daemon) fn diagnosis_status(&self) -> Option<TapDiagnosisStatus> {
        self.diagnosis.as_ref().map(|d| d.status(Instant::now()))
    }
    pub(in crate::daemon) fn authorize_instance(
        &self,
        auth: &AuthContext,
        expected: Option<&str>,
    ) -> Result<String, AppError> {
        let id = self
            .instance_id
            .as_ref()
            .ok_or_else(|| AppError::new(ErrorCode::Conflict, "MitM capture is not running"))?;
        if let Some(d) = &self.diagnosis {
            d.authorize(auth, Instant::now())?;
            if expected.is_none() {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "Supply instance_id from tap_status for temporary capture",
                ));
            }
        }
        if expected.is_some_and(|v| v != id) {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "MitM capture instance changed",
            ));
        }
        Ok(id.clone())
    }
    pub(in crate::daemon) fn require_regular(&self) -> Result<(), AppError> {
        if self.diagnosis.is_some() {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "Stop temporary capture before changing scope, rules, core or composing requests",
            ));
        }
        Ok(())
    }
    pub(super) fn take_over(&mut self) -> Result<(), AppError> {
        let d = self.diagnosis.as_mut().ok_or_else(|| {
            AppError::new(ErrorCode::Conflict, "No temporary capture to take over")
        })?;
        d.owner_key = None;
        Ok(())
    }
    pub(in crate::daemon) fn renew_diagnosis(
        &mut self,
        auth: &AuthContext,
        seconds: Option<u64>,
    ) -> Result<(), AppError> {
        self.diagnosis
            .as_mut()
            .ok_or_else(|| AppError::new(ErrorCode::Conflict, "No temporary capture to renew"))?
            .renew(auth, seconds, Instant::now())
    }
}

fn targeted_config(
    base: &TapCaptureConfig,
    args: &TapControlArgs,
) -> Result<TapCaptureConfig, AppError> {
    let domains = args.domains.clone().unwrap_or_default();
    let processes = args.processes.clone().unwrap_or_default();
    if domains.len() + processes.len() > 64
        || domains
            .iter()
            .chain(&processes)
            .any(|s| s.trim().is_empty() || s.len() > 253)
        || domains.is_empty() && processes.is_empty()
        || args.domains.as_ref().is_some_and(Vec::is_empty)
        || args.processes.as_ref().is_some_and(Vec::is_empty)
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "Specify 1 to 64 non-empty domain or process targets",
        ));
    }
    let config = TapCaptureConfig {
        scope_mode: TapScopeMode::Targeted,
        domains,
        processes,
        clear_on_start: false,
        ..base.clone()
    }
    .normalized();
    config.validate()?;
    for target in &config.domains {
        let name = target
            .trim_start_matches("*.")
            .trim_start_matches('.')
            .to_ascii_lowercase();
        if config.bypass_hosts.iter().any(|host| {
            let host = host.to_ascii_lowercase();
            if let Some(suffix) = host.strip_prefix("*.").or_else(|| host.strip_prefix('.')) {
                name == suffix
                    || name
                        .strip_suffix(suffix)
                        .is_some_and(|prefix| prefix.ends_with('.'))
            } else {
                target.eq_ignore_ascii_case(&host)
            }
        }) {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "A diagnostic domain is excluded by the configured bypass list",
            ));
        }
    }
    Ok(config)
}

impl Backend {
    pub(in crate::daemon) fn start_diagnosis(
        &mut self,
        auth: &AuthContext,
        args: &TapControlArgs,
    ) -> Result<TapSessionStatus, AppError> {
        self.ensure_tun_recovery_idle()?;
        self.reap_tap_if_exited();
        if self.tap.is_running_snapshot() {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "An existing capture must be stopped first",
            ));
        }
        let config = targeted_config(&self.settings.get().tap, args)?;
        let lease = Diagnosis::new(auth, args.ttl_secs, Instant::now())?;
        if self.engine.is_none() {
            return Err(self.runtime_unavailable());
        }
        if self.profiles.selected().is_none() {
            return Err(AppError::new(ErrorCode::NotFound, "Select a profile first"));
        }
        if !matches!(
            self.engine.as_mut().map(|engine| engine.runtime.mode()),
            Some(Ok(crate::domain::RunMode::Rule))
        ) {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "Temporary capture requires Mihomo Rule mode",
            ));
        }
        if check_ca_trusted(&self.tap.ca_path(&self.config.data_dir)) != Some(true) {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "Verify trust of the Verge MitM CA before temporary capture",
            ));
        }
        // Isolated storage never loads the persisted rewrite or breakpoint rules.
        self.launch_tap(config, false, Some(lease))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caller() -> AuthContext {
        AuthContext {
            client_id: None,
            client_name: "test client".into(),
            auth_kind: crate::domain::McpAuthKind::StaticToken,
            scopes: vec!["verge:read".into(), "verge:write".into()],
            token_has_write: true,
            effective_write: true,
            global_access_mode: crate::domain::McpAccessMode::ReadWrite,
            token_sha256: "test-credential".into(),
            listener_generation: 3,
        }
    }

    fn start() -> TapControlArgs {
        TapControlArgs {
            action: "start".into(),
            ttl_secs: Some(60),
            domains: Some(vec!["chat.example.com".into()]),
            processes: Some(vec!["client".into()]),
            ..Default::default()
        }
    }

    #[test]
    fn tap_diagnosis_validates_targets_and_preserves_preferences() {
        let mut base = TapCaptureConfig {
            scope_mode: TapScopeMode::AllHttp,
            bypass_hosts: vec!["other.example.com".into()],
            clear_on_start: true,
            ..Default::default()
        };
        let mut args = start();
        args.validate().unwrap();
        let config = targeted_config(&base, &args).unwrap();
        assert_eq!(config.scope_mode, TapScopeMode::Targeted);
        assert!(!config.clear_on_start);
        assert_eq!(config.bypass_hosts, base.bypass_hosts);
        assert!(base.clear_on_start && base.domains.is_empty());
        for bypass in ["*.EXAMPLE.com", ".example.com", "Chat.example.com"] {
            base.bypass_hosts = vec![bypass.into()];
            assert!(targeted_config(&base, &args).is_err());
        }
        base.bypass_hosts.clear();
        args.domains = Some(vec![]);
        assert!(args.validate().is_err());
        args.domains = None;
        assert!(targeted_config(&base, &args).is_ok());
        for process in [" ", "a,b", "app)"] {
            args.processes = Some(vec![process.into()]);
            assert!(targeted_config(&base, &args).is_err());
        }
        args.processes = Some(vec!["client".into(); 65]);
        assert!(targeted_config(&base, &args).is_err());
        args.processes = None;
        assert!(args.validate().is_err());
        args = start();
        for duration in [None, Some(0), Some(901)] {
            args.ttl_secs = duration;
            assert!(args.validate().is_err());
        }
    }

    #[test]
    fn tap_lease_bounds_renewal_and_rejects_stale_credentials() {
        let auth = caller();
        let now = Instant::now();
        let mut lease = Diagnosis::new(&auth, Some(1), now)
            .unwrap()
            .activated(now + Duration::from_secs(2));
        let start = now + Duration::from_secs(2);
        assert_eq!(lease.status(start).remaining_secs, 1);
        lease.renew(&auth, Some(900), start).unwrap();
        lease.renew(&auth, Some(900), start).unwrap();
        assert_eq!(lease.status(start).remaining_secs, 900);
        for offset in [800, 1600, 2400, 2700] {
            lease
                .renew(&auth, Some(900), start + Duration::from_secs(offset))
                .unwrap();
        }
        assert!(
            lease
                .renew(&auth, Some(900), start + Duration::from_secs(2701))
                .is_err()
        );
        assert!(
            lease
                .renew(&auth, Some(1), start + Duration::from_secs(3600))
                .is_err()
        );
        let mut manager = TapManager {
            instance_id: Some("active".into()),
            diagnosis: Some(lease),
            ..Default::default()
        };
        assert!(manager.authorize_instance(&auth, None).is_err());
        assert!(manager.authorize_instance(&auth, Some("old")).is_err());
        assert!(manager.authorize_instance(&auth, Some("active")).is_ok());
        let mut other = caller();
        other.token_sha256 = "other".into();
        assert!(manager.authorize_instance(&other, Some("active")).is_err());
        other = caller();
        other.listener_generation += 1;
        assert!(manager.authorize_instance(&other, Some("active")).is_err());
        manager.take_over().unwrap();
        assert!(manager.authorize_instance(&auth, Some("active")).is_err());
        assert!(manager.renew_diagnosis(&auth, Some(30)).is_err());
        assert!(manager.diagnosis_status().unwrap().taken_over);
        assert!(
            !manager
                .diagnosis
                .as_ref()
                .unwrap()
                .expired(start + Duration::from_secs(4000))
        );
        manager.stop();
        assert!(manager.instance().is_none());
    }

    #[test]
    #[ignore = "requires a temporary-capture capable VERGE_TAPD_PATH"]
    fn live_tap_temporary_session() {
        let binary = PathBuf::from(std::env::var_os("VERGE_TAPD_PATH").unwrap());
        let (mut backend, root) = crate::daemon::tests::test_backend("tap-lease");
        let dir = tap_data_dir(&root);
        std::fs::create_dir_all(&dir).unwrap();
        let sentinel = dir.join("settings.json");
        std::fs::write(&sentinel, b"persistent fixture").unwrap();
        let auth = caller();
        for takeover in [false, true] {
            let config = targeted_config(&backend.settings.get().tap, &start()).unwrap();
            let return_port = allocate_loopback_port().unwrap();
            let process =
                TapdProcess::spawn_with_mode(&binary, &dir, return_port, &config, true).unwrap();
            let ready = process.ready();
            let client = TapClient::new(&ready.api_addr, &ready.ui_token).unwrap();
            let status = client.status().unwrap();
            assert!(status.temporary_capture && status.diagnostics && status.capture_count == 0);
            backend
                .profiles
                .set_tap_injection(Some(TapRuntimeInjection {
                    diagnostic_intersection: true,
                    tap_proxy_port: process.proxy_port(),
                    return_port,
                    config,
                }));
            backend.tap.set_process_locked(&mut None, process);
            backend.tap.instance_id = Some("test".into());
            backend.tap.diagnosis = Some(Diagnosis::new(&auth, Some(60), Instant::now()).unwrap());
            let settings = TapCaptureConfig {
                domains: vec!["saved.example".into()],
                ..Default::default()
            };
            let live = backend.update_tap_config(settings).unwrap();
            assert_eq!(live.active_config().domains, ["chat.example.com"]);
            assert_eq!(live.config.domains, ["saved.example"]);
            assert_eq!(live.config, backend.settings.get().tap);
            if takeover {
                assert!(
                    backend
                        .execute_tap(TapCommand::StopInstance {
                            instance_id: "stale".into()
                        })
                        .is_err()
                );
                assert!(
                    backend
                        .execute_tap(TapCommand::TakeOver {
                            instance_id: "stale".into()
                        })
                        .is_err()
                );
                backend
                    .execute_tap(TapCommand::TakeOver {
                        instance_id: "test".into(),
                    })
                    .unwrap();
            }
            backend.tap.diagnosis.as_mut().unwrap().deadline = Instant::now();
            backend.reap_tap_if_exited();
            if takeover {
                assert!(client.status().unwrap().temporary_capture);
                assert!(backend.tap.authorize_instance(&auth, Some("test")).is_err());
                backend.stop_tap().unwrap();
            }
            assert!(backend.profiles.tap_injection().is_none());
            assert!(backend.tap.instance().is_none());
            assert!(client.status().is_err());
            assert_eq!(backend.settings.get().tap.domains, ["saved.example"]);
            assert_eq!(std::fs::read(&sentinel).unwrap(), b"persistent fixture");
            assert!(!std::fs::read_dir(&dir).unwrap().any(|entry| {
                entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".temporary-capture-")
            }));
        }
        drop(backend);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod e2e_tests;
