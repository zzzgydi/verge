use super::*;
use crate::application::CoreControl;
use crate::domain::ProfileId;
use std::sync::atomic::{AtomicU64, Ordering};

static VALIDATION_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

struct IsolatedValidationDir {
    root: PathBuf,
    mihomo_dir: PathBuf,
}

impl IsolatedValidationDir {
    fn create(prefix: &str) -> Result<Self, AppError> {
        let seq = VALIDATION_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("{prefix}-{}-{nanos}-{seq}", std::process::id()));
        let mihomo_dir = root.join("mihomo");
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&mihomo_dir)
                .map_err(|e| AppError::new(ErrorCode::StorageFailed, e.to_string()))?;
        }
        #[cfg(not(unix))]
        {
            fs::create_dir_all(&mihomo_dir)
                .map_err(|e| AppError::new(ErrorCode::StorageFailed, e.to_string()))?;
        }
        Ok(Self { root, mihomo_dir })
    }
}

impl Drop for IsolatedValidationDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct ScriptRuntimeRollback {
    selected: ProfileId,
    previous_bytes: Option<Vec<u8>>,
}

impl Backend {
    fn validate_offline_yaml_candidate(
        &self,
        id: &ProfileId,
        yaml: &str,
    ) -> Result<crate::config::CandidateConfig, AppError> {
        let candidate = self.profiles.prepare_runtime_candidate(
            id,
            yaml,
            self.config.controller,
            &self.config.secret,
        )?;
        let working_dir = self.config.paths().mihomo_work_dir();
        fs::create_dir_all(&working_dir)
            .map_err(|e| AppError::new(ErrorCode::StorageFailed, e.to_string()))?;
        crate::mihomo::validate_config_file(&self.config.binary, &working_dir, candidate.path())?;
        Ok(candidate)
    }

    pub(super) fn validate_offline_yaml(&self, id: &ProfileId, yaml: &str) -> Result<(), AppError> {
        self.validate_offline_yaml_candidate(id, yaml).map(|_| ())
    }

    pub(super) fn validate_compiled_offline(
        &self,
        compiled: &serde_yaml::Value,
    ) -> Result<(), AppError> {
        let runtime = self.profiles.render_compiled_runtime_yaml(
            compiled,
            self.config.controller,
            &self.config.secret,
        )?;
        let isolated = IsolatedValidationDir::create("verge-preview-validate")?;
        let candidate_path = isolated.root.join("candidate.runtime.yaml");
        crate::config::restore_runtime_artifact(&candidate_path, runtime.as_bytes())?;
        crate::mihomo::validate_config_file(
            &self.config.binary,
            &isolated.mihomo_dir,
            &candidate_path,
        )
    }

    pub(super) fn apply_profile_script_atomically(
        &mut self,
        scope: Option<&ProfileId>,
        next: crate::script::ProfileScript,
    ) -> Result<crate::script::ProfileScript, AppError> {
        if next.active.is_some() && self.profiles.list().is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Import a profile before enabling a script",
            ));
        }
        let previous_state = self.profiles.load_script_state(scope)?;
        let previous_enabled = self.profiles.script_enabled_override(scope);
        let mut runtime = None;
        self.profiles.set_script(scope, &next)?;
        if let Err(cause) = self.apply_profile_changes(scope, &mut runtime) {
            let _ = self.profiles.restore_script_state(scope, &previous_state);
            let _ = self
                .profiles
                .set_script_enabled_override(scope, previous_enabled);
            let _ = self.restore_script_runtime(runtime);
            return Err(cause);
        }
        self.profiles.script(scope)
    }

    /// Transactionally restores an exact orthogonal 3-state script snapshot
    /// (`published`, `draft`, `enabled_override`) with full rollback if runtime
    /// validation or hot-reload fails.
    pub(super) fn restore_profile_script_state_atomically(
        &mut self,
        scope: Option<&ProfileId>,
        published: Option<String>,
        draft: Option<String>,
        enabled_override: Option<bool>,
    ) -> Result<crate::script::ProfileScript, AppError> {
        let effective_enabled = published.is_some() && enabled_override.unwrap_or(true);
        if effective_enabled && self.profiles.list().is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Import a profile before enabling a script",
            ));
        }
        let previous_state = self.profiles.load_script_state(scope)?;
        let previous_enabled = self.profiles.script_enabled_override(scope);
        let mut runtime = None;
        let target_state = crate::config::ScriptState {
            published,
            draft,
            revision: String::new(),
        };
        let apply_result = (|| -> Result<(), AppError> {
            self.profiles.restore_script_state(scope, &target_state)?;
            self.profiles
                .set_script_enabled_override(scope, enabled_override)?;
            self.apply_profile_changes(scope, &mut runtime)
        })();
        if let Err(cause) = apply_result {
            let _ = self.profiles.restore_script_state(scope, &previous_state);
            let _ = self
                .profiles
                .set_script_enabled_override(scope, previous_enabled);
            let _ = self.restore_script_runtime(runtime);
            return Err(cause);
        }
        self.profiles.script(scope)
    }

    pub(super) fn validate_profiles_offline(&self) -> Result<(), AppError> {
        for profile in self.profiles.list() {
            self.validate_offline_yaml(&profile.id, &self.profiles.yaml(&profile.id)?)?;
        }
        Ok(())
    }

    pub(super) fn execute_script_command(
        &mut self,
        command: AppCommand,
        now: i64,
    ) -> Result<AppCommandResult, AppError> {
        let output = match command {
            AppCommand::GetProfileScript { id } => {
                AppCommandOutput::ProfileScript(self.profiles.script(id.as_ref())?)
            }
            AppCommand::SaveScriptDraft { id, source } => AppCommandOutput::ProfileScript(
                self.profiles.save_script_draft(id.as_ref(), source)?,
            ),
            AppCommand::PreviewProfileScript {
                id,
                profile,
                source,
            } => AppCommandOutput::ScriptPreview(self.profiles.preview_script(
                id.as_ref(),
                &profile,
                &source,
            )?),
            AppCommand::SetScriptEnabled { id, enabled } => {
                if enabled && self.profiles.list().is_empty() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "Import a profile before enabling a script",
                    ));
                }
                let scope = id.as_ref();
                let previous_enabled = self.profiles.script_enabled_override(scope);
                let mut runtime = None;
                let apply_result = (|| -> Result<(), AppError> {
                    // Orthogonal 3-state switch: ONLY toggles `enabled` against the
                    // already-published `*.js`; never modifies or publishes `*.draft.js`.
                    self.profiles.set_script_enabled(scope, enabled)?;
                    self.apply_profile_changes(scope, &mut runtime)
                })();
                if let Err(cause) = apply_result {
                    self.profiles
                        .set_script_enabled_override(scope, previous_enabled)?;
                    self.restore_script_runtime(runtime)?;
                    return Err(cause);
                }
                AppCommandOutput::ProfileScript(self.profiles.script(scope)?)
            }
            AppCommand::PublishScriptDraft {
                id,
                source,
                expected_revision,
            } => {
                let scope = id.as_ref();
                let previous_state = self.profiles.load_script_state(scope)?;
                let previous_enabled = self.profiles.script_enabled_override(scope);
                let was_enabled = self.profiles.script_enabled(scope)?;
                if previous_state.revision != expected_revision {
                    return Err(AppError::new(
                        ErrorCode::Conflict,
                        "Script state changed since last read; reload before publishing",
                    ));
                }
                let mut runtime = None;
                let apply_result = (|| -> Result<(), AppError> {
                    match &source {
                        Some(src) => {
                            if src.trim().is_empty() {
                                return Err(AppError::new(
                                    ErrorCode::InvalidInput,
                                    "Script is empty",
                                ));
                            }
                            let saved = self.profiles.save_draft(scope, src)?;
                            let _ = self.profiles.publish_draft(scope, &saved.revision)?;
                        }
                        None => {
                            let _ = self.profiles.publish_draft(scope, &expected_revision)?;
                        }
                    }
                    // Keep `enabled` orthogonal: publishing a draft on a disabled/new script
                    // must not silently flip execution from Off to On.
                    if !was_enabled && previous_enabled.is_none() {
                        self.profiles
                            .set_script_enabled_override(scope, Some(false))?;
                    }
                    if was_enabled {
                        self.apply_profile_changes(scope, &mut runtime)?;
                    }
                    Ok(())
                })();
                if let Err(cause) = apply_result {
                    self.profiles.restore_script_state(scope, &previous_state)?;
                    self.profiles
                        .set_script_enabled_override(scope, previous_enabled)?;
                    self.restore_script_runtime(runtime)?;
                    return Err(cause);
                }
                AppCommandOutput::ProfileScript(self.profiles.script(scope)?)
            }
            AppCommand::SetProfileScript { id, source } => {
                if source.is_some() && self.profiles.list().is_empty() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "Import a profile before enabling a script",
                    ));
                }
                let scope = id.as_ref();
                let previous_state = self.profiles.load_script_state(scope)?;
                let previous_enabled = self.profiles.script_enabled_override(scope);
                let mut runtime = None;
                let apply_result = (|| -> Result<(), AppError> {
                    match &source {
                        None => {
                            // Orthogonal 3-state switch: keep both `*.js` and `*.draft.js` untouched.
                            self.profiles.set_script_enabled(scope, false)?;
                        }
                        Some(src) => {
                            if src.trim().is_empty() {
                                return Err(AppError::new(
                                    ErrorCode::InvalidInput,
                                    "Script is empty",
                                ));
                            }
                            if previous_state.published.as_deref() == Some(src.as_str()) {
                                // Enabling an already-published script without altering any draft.
                                self.profiles.set_script_enabled(scope, true)?;
                            } else {
                                let saved = self.profiles.save_draft(scope, src)?;
                                let _ = self.profiles.publish_draft(scope, &saved.revision)?;
                                self.profiles.set_script_enabled(scope, true)?;
                            }
                        }
                    }
                    self.apply_profile_changes(scope, &mut runtime)
                })();
                if let Err(cause) = apply_result {
                    self.profiles.restore_script_state(scope, &previous_state)?;
                    self.profiles
                        .set_script_enabled_override(scope, previous_enabled)?;
                    self.restore_script_runtime(runtime)?;
                    return Err(cause);
                }
                AppCommandOutput::ProfileScript(self.profiles.script(scope)?)
            }
            AppCommand::UpdateProfileDetails {
                id,
                name,
                source,
                update_policy,
                user_agent,
            } => {
                let previous = self
                    .profiles
                    .list()
                    .iter()
                    .find(|p| p.id == id)
                    .cloned()
                    .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Profile not found"))?;
                let name_affects_script = previous.name != name.trim()
                    && (self.profiles.script(None)?.active.is_some()
                        || self.profiles.script(Some(&id))?.active.is_some());
                let mut runtime = None;
                self.profiles
                    .update_details(&id, name, source, update_policy, user_agent, now)?;
                if name_affects_script
                    && let Err(cause) = self.apply_profile_changes(Some(&id), &mut runtime)
                {
                    self.profiles.restore_profile_details(previous)?;
                    self.restore_script_runtime(runtime)?;
                    return Err(cause);
                }
                self.refresh_sensitive_values();
                AppCommandOutput::Profiles {
                    profiles: self.profiles.list().to_vec(),
                    selected: self.profiles.selected().cloned(),
                }
            }
            _ => {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "Invalid script command",
                ));
            }
        };
        Ok(AppCommandResult {
            output,
            summary: "Profile changes completed".into(),
        })
    }

    fn validate_scoped_profiles(
        &self,
        scope: Option<&ProfileId>,
        capture_selected: Option<&ProfileId>,
    ) -> Result<Option<(ProfileId, crate::config::CandidateConfig)>, AppError> {
        let mut captured = None;
        for profile in self.profiles.list() {
            if scope.is_none_or(|id| &profile.id == id) {
                let yaml = self.profiles.yaml(&profile.id)?;
                let candidate = self.validate_offline_yaml_candidate(&profile.id, &yaml)?;
                if capture_selected == Some(&profile.id) {
                    captured = Some((profile.id.clone(), candidate));
                }
            }
        }
        Ok(captured)
    }

    fn commit_and_apply_script_candidate<C: CoreControl>(
        profiles: &FileProfileStore,
        core: &mut C,
        selected: &ProfileId,
        candidate: crate::config::CandidateConfig,
        rollback_runtime: &mut Option<ScriptRuntimeRollback>,
    ) -> Result<(), AppError> {
        let previous_bytes = profiles.snapshot_runtime_artifact()?;
        let path = profiles.commit_runtime_candidate(candidate)?;
        // Validation and inactive-profile edits leave the running core untouched.
        // Restore it only once committing the validated candidate has replaced its configuration.
        *rollback_runtime = Some(ScriptRuntimeRollback {
            selected: selected.clone(),
            previous_bytes,
        });
        core.apply_config(&path)?;
        core.health()
    }

    fn restore_script_runtime_with_core<C: CoreControl>(
        profiles: &FileProfileStore,
        core: &mut C,
        controller: SocketAddr,
        secret: &str,
        rollback: ScriptRuntimeRollback,
    ) -> Result<(), AppError> {
        let path = match profiles.restore_runtime_snapshot(rollback.previous_bytes.as_deref())? {
            Some(path) => path,
            None => profiles.materialize_runtime(&rollback.selected, controller, secret)?,
        };
        core.apply_config(&path)?;
        core.health()
    }

    fn apply_profile_changes(
        &mut self,
        scope: Option<&ProfileId>,
        rollback_runtime: &mut Option<ScriptRuntimeRollback>,
    ) -> Result<(), AppError> {
        let selected = self.profiles.selected().cloned();
        let capture_selected = if self.engine.is_some()
            && selected
                .as_ref()
                .is_some_and(|sel| scope.is_none_or(|id| id == sel))
        {
            selected.as_ref()
        } else {
            None
        };
        if capture_selected.is_some() {
            self.ensure_tun_recovery_idle()?;
        }
        let validated_selected = self.validate_scoped_profiles(scope, capture_selected)?;
        if let Some((selected_id, candidate)) = validated_selected {
            {
                let engine = self.engine.as_mut().expect("engine was checked above");
                let mut core =
                    SupervisorControl::new(&mut engine.supervisor, Duration::from_secs(5));
                Self::commit_and_apply_script_candidate(
                    &self.profiles,
                    &mut core,
                    &selected_id,
                    candidate,
                    rollback_runtime,
                )?;
            }
            self.synchronize_owned_proxy()?;
        }
        Ok(())
    }

    fn restore_script_runtime(
        &mut self,
        rollback: Option<ScriptRuntimeRollback>,
    ) -> Result<(), AppError> {
        if let Some(rollback) = rollback
            && self.engine.is_some()
        {
            {
                let engine = self.engine.as_mut().expect("engine was checked above");
                let mut core =
                    SupervisorControl::new(&mut engine.supervisor, Duration::from_secs(5));
                Self::restore_script_runtime_with_core(
                    &self.profiles,
                    &mut core,
                    self.config.controller,
                    &self.config.secret,
                    rollback,
                )?;
            }
            self.synchronize_owned_proxy()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{ProfileSource, UpdatePolicy};

    #[test]
    fn offline_edits_validate_and_failed_script_activation_restores_previous_version() {
        let directory = crate::config::tests::TestDir::new("offline-script");
        let config = BackendConfig {
            channel: crate::identity::AppChannel::Dev,
            binary: super::super::tests::test_validator_binary(&directory.0, true),
            manifest: directory.0.join("unused-manifest"),
            controller: "127.0.0.1:9090".parse().unwrap(),
            secret: "test".into(),
            services: vec![],
            recovery_path: directory.0.join("recovery.json"),
            helper_socket: directory.0.join("helper.sock"),
            data_dir: directory.0.clone(),
        };
        let mut backend = Backend::new(config).unwrap();
        let id = ProfileId::parse("test").unwrap();
        backend
            .execute_profile(AppCommand::ImportProfile {
                id: id.clone(),
                name: "Test".into(),
                yaml: "mode: rule\n".into(),
                source: ProfileSource::Local,
                update_policy: UpdatePolicy::Manual,
            })
            .unwrap();
        backend
            .execute_profile(AppCommand::UpdateProfileYaml {
                id: id.clone(),
                yaml: "mode: global\n".into(),
            })
            .unwrap();
        assert_eq!(backend.profiles.yaml(&id).unwrap(), "mode: global\n");
        assert!(backend.engine.is_none());
        let source = "function main(c){c.test=1;return c}";
        backend
            .execute_profile(AppCommand::SetProfileScript {
                id: Some(id.clone()),
                source: Some(source.into()),
            })
            .unwrap();
        backend
            .execute_profile(AppCommand::SaveScriptDraft {
                id: Some(id.clone()),
                source: "bad draft".into(),
            })
            .unwrap();
        assert!(
            backend
                .execute_profile(AppCommand::SetProfileScript {
                    id: Some(id.clone()),
                    source: Some("throw new Error('private-subscription')".into())
                })
                .is_err()
        );
        let saved = backend.profiles.script(Some(&id)).unwrap();
        assert_eq!(saved.active.as_deref(), Some(source));
        assert_eq!(saved.draft, "bad draft");
        assert!(
            backend
                .execute_profile(AppCommand::UpdateProfileYaml {
                    id: id.clone(),
                    yaml: "[invalid".into()
                })
                .is_err()
        );
        assert_eq!(backend.profiles.yaml(&id).unwrap(), "mode: global\n");
        backend.config.binary = super::super::tests::test_validator_binary(&directory.0, false);
        assert!(
            backend
                .execute_profile(AppCommand::UpdateProfileYaml {
                    id: id.clone(),
                    yaml: "mode: direct\n".into()
                })
                .is_err()
        );
        assert_eq!(backend.profiles.yaml(&id).unwrap(), "mode: global\n");
    }

    #[test]
    fn orthogonal_enable_toggle_never_publishes_draft_and_publish_enforces_cas() {
        let directory = crate::config::tests::TestDir::new("daemon-script-3state");
        let (mut backend, _) = super::super::tests::test_backend("daemon-script-3state");
        backend.config.binary = super::super::tests::test_validator_binary(&directory.0, true);
        let id = ProfileId::parse("main").unwrap();
        backend
            .execute_profile(AppCommand::ImportProfile {
                id: id.clone(),
                name: "Main".into(),
                yaml: "mode: rule\n".into(),
                source: ProfileSource::Local,
                update_policy: UpdatePolicy::Manual,
            })
            .unwrap();

        // 1. Save a draft without publishing: Enable toggle MUST fail instead of publishing draft.
        let v1 = "function main(c){c.tag='v1';return c}";
        backend
            .execute_profile(AppCommand::SaveScriptDraft {
                id: Some(id.clone()),
                source: v1.into(),
            })
            .unwrap();
        let enable_without_published = backend
            .execute_profile(AppCommand::SetScriptEnabled {
                id: Some(id.clone()),
                enabled: true,
            })
            .unwrap_err();
        assert_eq!(enable_without_published.code, ErrorCode::InvalidInput);
        let st = backend.profiles.load_script_state(Some(&id)).unwrap();
        assert_eq!(st.published, None);
        assert_eq!(st.draft.as_deref(), Some(v1));

        // 2. Stale CAS revision is rejected with Conflict.
        let stale_err = backend
            .execute_profile(AppCommand::PublishScriptDraft {
                id: Some(id.clone()),
                source: None,
                expected_revision: "stale-rev".into(),
            })
            .unwrap_err();
        assert_eq!(stale_err.code, ErrorCode::Conflict);

        // 3. Valid CAS publish writes script.js and keeps disabled state orthogonal.
        backend
            .execute_profile(AppCommand::PublishScriptDraft {
                id: Some(id.clone()),
                source: None,
                expected_revision: st.revision.clone(),
            })
            .unwrap();
        assert!(!backend.profiles.script_enabled(Some(&id)).unwrap());
        assert_eq!(
            backend
                .profiles
                .load_script_state(Some(&id))
                .unwrap()
                .published
                .as_deref(),
            Some(v1)
        );

        // 4. Save an unpublished v2 draft while disabled, then toggle Enable ON:
        // MUST run published v1 and NEVER publish v2 draft!
        let v2_draft = "function main(c){c.tag='v2-draft';return c}";
        backend
            .execute_profile(AppCommand::SaveScriptDraft {
                id: Some(id.clone()),
                source: v2_draft.into(),
            })
            .unwrap();
        backend
            .execute_profile(AppCommand::SetScriptEnabled {
                id: Some(id.clone()),
                enabled: true,
            })
            .unwrap();
        let after_enable = backend.profiles.load_script_state(Some(&id)).unwrap();
        assert_eq!(after_enable.published.as_deref(), Some(v1));
        assert_eq!(after_enable.draft.as_deref(), Some(v2_draft));
        assert!(backend.profiles.script_enabled(Some(&id)).unwrap());
        let merged = backend.profiles.merged_yaml(&id).unwrap();
        assert!(merged.contains("tag: v1"));
        assert!(!merged.contains("v2-draft"));
    }

    #[test]
    fn script_apply_commits_exact_validated_pipeline_js_bytes_and_restores_on_failure() {
        #[derive(Default)]
        struct FakeScriptCore {
            fail_health_once: bool,
            applied_bytes: Vec<Vec<u8>>,
        }

        impl CoreControl for FakeScriptCore {
            fn validate_candidate(&mut self, _path: &std::path::Path) -> Result<(), AppError> {
                Ok(())
            }

            fn apply_config(&mut self, path: &std::path::Path) -> Result<(), AppError> {
                self.applied_bytes.push(fs::read(path).unwrap());
                Ok(())
            }

            fn start(&mut self) -> Result<(), AppError> {
                Ok(())
            }

            fn health(&mut self) -> Result<(), AppError> {
                if self.fail_health_once {
                    self.fail_health_once = false;
                    Err(AppError::new(ErrorCode::CoreUnavailable, "health failed"))
                } else {
                    Ok(())
                }
            }

            fn stop(&mut self) -> Result<(), AppError> {
                Ok(())
            }
        }

        let directory = crate::config::tests::TestDir::new("daemon-script-pipeline-js");
        let (mut backend, data_dir) =
            super::super::tests::test_backend("daemon-script-pipeline-js");
        backend.config.binary = super::super::tests::test_validator_binary(&directory.0, true);
        let id = ProfileId::parse("main").unwrap();
        backend
            .execute_profile(AppCommand::ImportProfile {
                id: id.clone(),
                name: "Main".into(),
                yaml: "mode: rule\n".into(),
                source: ProfileSource::Local,
                update_policy: UpdatePolicy::Manual,
            })
            .unwrap();
        backend.profiles.select(&id).unwrap();
        backend
            .profiles
            .set_profile_merge_yaml(
                &id,
                "version: 1\nsteps:\n  - id: rand\n    name: Random\n    op: js\n    with:\n      code: |\n        function main(c){c.nonce=Math.random();return c}\n",
            )
            .unwrap();

        let runtime_path = backend
            .profiles
            .materialize_runtime(&id, backend.config.controller, &backend.config.secret)
            .unwrap();
        let initial_bytes = fs::read(&runtime_path).unwrap();

        // 1. Validated candidate bytes are committed atomically and passed verbatim to apply_config.
        let (_, candidate) = backend
            .validate_scoped_profiles(Some(&id), Some(&id))
            .unwrap()
            .expect("selected candidate should be captured");
        let validated_bytes = fs::read(candidate.path()).unwrap();
        let mut core = FakeScriptCore::default();
        let mut rollback = None;
        Backend::commit_and_apply_script_candidate(
            &backend.profiles,
            &mut core,
            &id,
            candidate,
            &mut rollback,
        )
        .unwrap();
        assert_eq!(core.applied_bytes.len(), 1);
        assert_eq!(core.applied_bytes[0], validated_bytes);
        assert_eq!(fs::read(&runtime_path).unwrap(), validated_bytes);
        assert_eq!(
            rollback.as_ref().and_then(|r| r.previous_bytes.as_deref()),
            Some(initial_bytes.as_slice())
        );

        // 2. On health failure, rollback restores the exact prior runtime artifact without re-running JS.
        let before_failed_apply = fs::read(&runtime_path).unwrap();
        assert_eq!(before_failed_apply, initial_bytes);
        let updated = backend
            .profiles
            .profile_merge_yaml(&id)
            .unwrap()
            .replace("c.nonce=", "c.revision=2;c.nonce=");
        backend
            .profiles
            .set_profile_merge_yaml(&id, &updated)
            .unwrap();
        let (_, candidate2) = backend
            .validate_scoped_profiles(Some(&id), Some(&id))
            .unwrap()
            .expect("selected candidate should be captured");
        let validated_bytes2 = fs::read(candidate2.path()).unwrap();
        assert_ne!(validated_bytes2, before_failed_apply);
        core.fail_health_once = true;
        let mut rollback2 = None;
        let err = Backend::commit_and_apply_script_candidate(
            &backend.profiles,
            &mut core,
            &id,
            candidate2,
            &mut rollback2,
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::CoreUnavailable);
        assert_eq!(core.applied_bytes[1], validated_bytes2);
        Backend::restore_script_runtime_with_core(
            &backend.profiles,
            &mut core,
            backend.config.controller,
            &backend.config.secret,
            rollback2.expect("rollback snapshot must be recorded"),
        )
        .unwrap();
        assert_eq!(fs::read(&runtime_path).unwrap(), before_failed_apply);
        assert_eq!(core.applied_bytes[2], before_failed_apply);
        drop(backend);
        fs::remove_dir_all(data_dir).unwrap();
    }
}
