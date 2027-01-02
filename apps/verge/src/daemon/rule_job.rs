//! Only the daemon writes profile state. A worker validates the exact runtime
//! candidate while the event loop continues serving queries and realtime events.
use super::*;
use crate::config::{CandidateConfig, ComposedYamlOutput};
use crate::domain::{CommandContext, CommandRisk, ComposedRecipe};
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) enum Composition {
    Review(Box<AppCommandResult>),
    Ready(ProfileId, ComposedYamlOutput),
}

type McpReply = Box<
    dyn FnOnce(
            &mut Backend,
            &Arc<IpcServer>,
            &mut tray::TrayState,
            Result<AppCommandResult, AppError>,
        ) + Send,
>;

pub(super) enum Origin {
    Startup,
    Ipc {
        conn_id: u64,
        envelope: Box<UiRequestEnvelope>,
    },
    Tray(ProfileId),
    Mcp {
        auth: crate::mcp::state::AuthContext,
        reply: McpReply,
    },
}

pub(super) struct Pending {
    origin: Origin,
    plan: Result<Plan, AppError>,
    cancelled: Arc<AtomicBool>,
}

enum Plan {
    Review(Box<AppCommandResult>),
    Apply {
        runtime: CandidateConfig,
        action: Action,
    },
}

enum Action {
    Select,
    Edit(CandidateConfig),
    RecoverNetwork(NetworkChange),
    Upgrade(updates::Candidate, String),
    Compose {
        name: String,
        recipe: Box<ComposedRecipe>,
        output: ComposedYamlOutput,
    },
}

enum NetworkChange {
    Update(Box<crate::domain::CoreNetworkSettings>),
    Import(Box<crate::config::PortableSettingsBundle>, CommandContext),
    Reset,
}

pub(super) fn recovering_port(backend: &Backend) -> bool {
    backend.engine.is_none()
        && backend
            .runtime_error
            .as_ref()
            .is_some_and(|err| err.code == ErrorCode::Conflict)
        && backend
            .profiles
            .selected()
            .is_some_and(|id| backend.is_composed(id))
}

pub(super) fn required(backend: &Backend, command: &AppCommand) -> bool {
    match command {
        AppCommand::SelectProfile { id } => backend.is_composed(id),
        AppCommand::UpdateCoreNetworkSettings { .. }
        | AppCommand::ImportApplicationSettings { .. }
        | AppCommand::ResetApplicationSettingsScope {
            scope: crate::domain::SettingsScope::Network,
        } => recovering_port(backend),
        AppCommand::ComposeProfile { id: Some(id), .. }
        | AppCommand::RegenerateComposedProfile { id }
        | AppCommand::UpdateProfileYaml { id, .. } => {
            backend.engine.is_some()
                && backend.profiles.selected() == Some(id)
                && backend.is_composed(id)
        }
        _ => false,
    }
}

fn prepare(
    backend: &Backend,
    command: &AppCommand,
    context: CommandContext,
) -> Result<Plan, AppError> {
    backend.check_dev_request(&UiRequest::Profile(command.clone()))?;
    if backend.optimization.verifying() {
        return Err(crate::optimization::error("optimization.verifying"));
    }
    backend.ensure_tun_recovery_idle()?;
    let profiles = &backend.profiles;
    let compile = |id: &ProfileId, source: &str| {
        profiles.prepare_runtime_candidate(
            id,
            source,
            backend.config.controller,
            &backend.config.secret,
        )
    };
    let (id, name, recipe) = match command {
        AppCommand::SelectProfile { id } => {
            if backend.engine.is_none() {
                let manifest = SidecarManifest::load(&backend.config.manifest)?;
                manifest
                    .target(sidecar_target()?)?
                    .verify_executable(&backend.config.binary)?;
            }
            return Ok(Plan::Apply {
                runtime: compile(id, &profiles.yaml(id)?)?,
                action: Action::Select,
            });
        }
        AppCommand::UpdateCoreNetworkSettings { .. }
        | AppCommand::ImportApplicationSettings { .. }
        | AppCommand::ResetApplicationSettingsScope {
            scope: crate::domain::SettingsScope::Network,
        } => {
            let id = profiles
                .selected()
                .ok_or_else(|| AppError::new(ErrorCode::NotFound, "No selected profile"))?;
            let (network, action) = match command {
                AppCommand::UpdateCoreNetworkSettings { settings } => (
                    settings.clone(),
                    NetworkChange::Update(Box::new(settings.clone())),
                ),
                AppCommand::ImportApplicationSettings { source } => {
                    let bundle = crate::config::parse_portable_settings(
                        &backend.read_settings_import(source)?,
                    )?;
                    (
                        bundle.network.apply_to(&profiles.network_settings()?),
                        NetworkChange::Import(Box::new(bundle), context),
                    )
                }
                _ => (
                    crate::domain::CoreNetworkSettings::default(),
                    NetworkChange::Reset,
                ),
            };
            return Ok(Plan::Apply {
                runtime: profiles.prepare_network_restart(
                    id,
                    network,
                    backend.config.controller,
                    &backend.config.secret,
                )?,
                action: Action::RecoverNetwork(action),
            });
        }
        AppCommand::UpdateProfileYaml { id, yaml } => {
            let source = profiles.prepare_candidate(id, yaml)?;
            return Ok(Plan::Apply {
                runtime: compile(id, yaml)?,
                action: Action::Edit(source),
            });
        }
        AppCommand::ComposeProfile {
            id: Some(id),
            name,
            recipe,
        } => {
            if context.actor == crate::domain::CommandActor::Agent {
                profiles.validate_agent_composed_profile_write(Some(id), recipe)?;
            }
            (id, name.clone(), recipe.clone())
        }
        AppCommand::RegenerateComposedProfile { id } => {
            let profile = profiles
                .list()
                .iter()
                .find(|p| &p.id == id)
                .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Profile not found"))?;
            let recipe = profiles.composed_recipe(id)?;
            if context.actor == crate::domain::CommandActor::Agent {
                profiles.validate_agent_composed_profile_write(Some(id), &recipe)?;
            }
            (id, profile.name.clone(), Box::new(recipe))
        }
        _ => unreachable!("only composed runtime changes require readiness checks"),
    };
    match backend.prepare_composition(Some(id.clone()), &name, &recipe, context)? {
        Composition::Review(result) => Ok(Plan::Review(result)),
        Composition::Ready(_, output) => Ok(Plan::Apply {
            runtime: profiles.prepare_runtime_candidate_with_name(
                id,
                &name,
                &output.yaml,
                backend.config.controller,
                &backend.config.secret,
            )?,
            action: Action::Compose {
                name,
                recipe,
                output,
            },
        }),
    }
}

pub(super) fn start(
    backend: &mut Backend,
    events: &Sender<DaemonEvent>,
    command: &AppCommand,
    context: CommandContext,
    origin: Origin,
) {
    let plan = prepare(backend, command, context);
    if let (AppCommand::SelectProfile { id }, Err(error)) = (command, &plan)
        && backend.engine.is_none()
        && backend.profiles.selected() == Some(id)
    {
        backend.runtime_error = Some(error.clone());
    }
    launch(backend, events, origin, plan, backend.config.binary.clone());
}

pub(super) fn start_upgrade(
    backend: &mut Backend,
    events: &Sender<DaemonEvent>,
    id: ProfileId,
    candidate: updates::Candidate,
    version: String,
    origin: Origin,
) {
    let binary = candidate.binary.clone();
    let plan = (|| {
        SidecarManifest::load(&candidate.manifest)?
            .target(sidecar_target()?)?
            .verify_executable(&binary)?;
        // Installing a binary releases the current TUN lease. Compile for the
        // post-stop state so the new process never receives a stale descriptor.
        let mut profiles = backend.profiles.clone();
        profiles.set_tun_device(None);
        let runtime = profiles.prepare_runtime_candidate(
            &id,
            &profiles.yaml(&id)?,
            backend.config.controller,
            &backend.config.secret,
        )?;
        Ok(Plan::Apply {
            runtime,
            action: Action::Upgrade(candidate, version),
        })
    })();
    launch(backend, events, origin, plan, binary);
}

fn launch(
    backend: &mut Backend,
    events: &Sender<DaemonEvent>,
    origin: Origin,
    plan: Result<Plan, AppError>,
    binary: PathBuf,
) {
    assert!(backend.rule_job.is_none(), "profile writes are serialized");
    backend.optimization.invalidate();
    let cancelled = Arc::new(AtomicBool::new(false));
    let path = match &plan {
        Ok(Plan::Apply { runtime, .. }) => Some(runtime.path().to_owned()),
        _ => None,
    };
    backend.rule_job = Some(Pending {
        origin,
        plan,
        cancelled: cancelled.clone(),
    });
    let Some(path) = path else {
        let _ = events.send(DaemonEvent::RulesChecked(Ok(())));
        return;
    };
    let paths = backend.config.paths();
    let tx = events.clone();
    let startup_lang = backend
        .engine
        .is_none()
        .then(|| crate::i18n::Lang::from_code(&backend.settings.get().language));
    let worker = std::thread::Builder::new()
        .name("verge-rule-check".into())
        .spawn(move || {
            let result = (|| {
                let dir = paths.mihomo_work_dir();
                DataPaths::ensure_private_dir(&dir)
                    .map_err(|e| AppError::new(ErrorCode::StorageFailed, e.to_string()))?;
                if let Some(lang) = startup_lang {
                    crate::mihomo::check_startup_proxy_port(&path, lang)?;
                }
                crate::mihomo::validate_config_file_with_timeout(
                    &binary,
                    &dir,
                    &path,
                    Duration::from_secs(10),
                    &cancelled,
                )?;
                crate::mihomo::ensure_rule_sets(&binary, &dir, &path, &cancelled)
            })();
            let _ = tx.send(DaemonEvent::RulesChecked(result));
        });
    if let Err(error) = worker {
        let _ = events.send(DaemonEvent::RulesChecked(Err(AppError::new(
            ErrorCode::PlatformFailed,
            error.to_string(),
        ))));
    }
}

fn commit(backend: &mut Backend, plan: Plan) -> Result<AppCommandResult, AppError> {
    let (runtime, action) = match plan {
        Plan::Review(result) => return Ok(*result),
        Plan::Apply { runtime, action } => (runtime, action),
    };
    let id = runtime.id().clone();
    let now = unix_timestamp()?;
    backend.ensure_tun_recovery_idle()?;
    if let Some(engine) = backend.engine.as_mut() {
        let mut core = SupervisorControl::new(&mut engine.supervisor, Duration::from_secs(5));
        let credentials = RuntimeCredentials {
            controller: backend.config.controller,
            secret: backend.config.secret.clone(),
        };
        match action {
            Action::Upgrade(candidate, version) => {
                let version =
                    backend.install_mihomo_candidate(candidate, version, Some(runtime))?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::MihomoUpdated { version },
                    summary: "Mihomo update installed".into(),
                });
            }
            Action::RecoverNetwork(_) => {
                return Err(AppError::new(
                    ErrorCode::Conflict,
                    "The core already restarted",
                ));
            }
            Action::Compose {
                name,
                recipe,
                output,
            } => {
                let (profile, output) = Backend::commit_validated_composition(
                    &mut backend.profiles,
                    &mut core,
                    runtime,
                    credentials.controller,
                    &credentials.secret,
                    move |profiles| {
                        profiles.persist_composed_profile(id, name, *recipe, output, now)
                    },
                )?;
                return backend.composition_result(profile, output, true);
            }
            Action::Select => {
                ConfigCommandHandler::with_runtime_credentials(
                    &mut backend.profiles,
                    &mut core,
                    credentials,
                )
                .select_validated(&id, Some(runtime))
                .map_err(|e| e.cause)?;
            }
            Action::Edit(source) => {
                ConfigCommandHandler::with_runtime_credentials(
                    &mut backend.profiles,
                    &mut core,
                    credentials,
                )
                .commit_validated_yaml(source, Some(runtime), now, None)
                .map_err(|e| e.cause)?;
            }
        }
    } else if let Action::RecoverNetwork(change) = action {
        let (output, summary) = match change {
            NetworkChange::Update(settings) => {
                backend.update_network_with_candidate(*settings, Some(runtime))?;
                (
                    AppCommandOutput::CoreNetworkSettings(backend.profiles.network_settings()?),
                    "Network overrides saved and applied",
                )
            }
            NetworkChange::Import(bundle, context) => {
                backend.apply_settings_bundle(*bundle, context, Some(runtime))?;
                (
                    AppCommandOutput::ApplicationSettings(Box::new(backend.settings_snapshot())),
                    "Application settings imported",
                )
            }
            NetworkChange::Reset => {
                let mut settings = backend.settings_snapshot().settings;
                settings.reset_scope(crate::domain::SettingsScope::Network);
                backend.persist_settings_with_network(
                    &settings,
                    Some(crate::domain::CoreNetworkSettings::default()),
                    Some(runtime),
                )?;
                (
                    AppCommandOutput::ApplicationSettings(Box::new(backend.settings_snapshot())),
                    "Application settings scope reset to defaults",
                )
            }
        };
        return Ok(AppCommandResult {
            output,
            summary: summary.into(),
        });
    } else if matches!(action, Action::Select) {
        backend.select_and_start(&id, Some(runtime))?;
    } else {
        return Err(AppError::new(
            ErrorCode::Conflict,
            "The active core stopped during rule validation",
        ));
    }
    backend.synchronize_owned_proxy()?;
    backend.refresh_sensitive_values();
    Ok(AppCommandResult {
        output: AppCommandOutput::None,
        summary: "Profile command completed".into(),
    })
}

pub(super) fn finish(
    backend: &mut Backend,
    server: &Arc<IpcServer>,
    buses: &mut std::collections::HashMap<u64, CommandBus>,
    tray_state: &mut tray::TrayState,
    events: &Sender<DaemonEvent>,
    isolated_jobs: &mut usize,
    checked: Result<(), AppError>,
) {
    let Some(Pending {
        origin,
        plan,
        cancelled,
    }) = backend.rule_job.take()
    else {
        return;
    };
    if cancelled.load(Ordering::Relaxed) {
        return;
    }
    if let (
        Err(error),
        Ok(Plan::Apply {
            runtime,
            action: Action::Select,
        }),
    ) = (&checked, &plan)
        && backend.engine.is_none()
        && backend.profiles.selected() == Some(runtime.id())
    {
        backend.runtime_error = Some(error.clone());
    }
    let result = checked.and_then(|()| {
        if let Origin::Mcp { auth, .. } = &origin {
            backend.mcp.shared_state().revalidate_write(auth)?;
        }
        commit(backend, plan?)
    });
    tray_state.invalidate();
    match origin {
        Origin::Ipc { conn_id, envelope } => {
            if let Some(bus) = buses.get_mut(&conn_id) {
                let UiRequest::Profile(request) = envelope.request.clone() else {
                    unreachable!()
                };
                finish_queued_ipc_operation(
                    backend,
                    server,
                    bus,
                    events,
                    conn_id,
                    *envelope,
                    UiResponse::Profile { request, result },
                    isolated_jobs,
                );
            }
        }
        Origin::Mcp { reply, .. } => reply(backend, server, tray_state, result),
        Origin::Tray(id) => {
            tray::finish_profile_action(backend, server, AppCommand::SelectProfile { id }, result)
        }
        Origin::Startup => {
            if let Err(error) = result {
                backend.log_app("error", format!("选中配置启动内核失败: {}", error.message));
                backend.runtime_error = Some(error);
                backend.clear_update_resume();
            } else {
                backend.resume_on_startup();
                if backend.tun_lease.is_some() {
                    tray::send_response(
                        server,
                        backend.execute(UiRequest::Runtime(RuntimeCommand::GetNetworkSettings)),
                    );
                }
                if let Some(alert) = backend.tun_failure_alert.clone() {
                    server.broadcast_gui_realtime(RealtimeEvent::TunFailureAlert(Some(alert)));
                }
            }
            for request in [AppCommand::ListProfiles, AppCommand::GetRuntimeSettings] {
                tray::send_response(server, backend.execute(UiRequest::Profile(request)));
            }
        }
    }
}

impl Pending {
    pub(super) fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub(super) fn deferred(&self, event: &DaemonEvent) -> bool {
        match event {
            DaemonEvent::RulesChecked(_) => false,
            DaemonEvent::Ipc(IpcServerEvent::Request { conn_id, envelope }) => {
                if matches!(
                    envelope.request,
                    UiRequest::Profile(
                        AppCommand::QuitApplication
                            | AppCommand::RevokeMcpClient { .. }
                            | AppCommand::RotateMcpStaticToken
                    )
                ) {
                    return false;
                }
                // Tap reads can reap an expired capture and rewrite the runtime candidate.
                if matches!(
                    &envelope.request,
                    UiRequest::Tap(_)
                        | UiRequest::Profile(AppCommand::CheckUpdate {
                            target: crate::domain::UpdateTarget::Tap
                        })
                ) {
                    return true;
                }
                if matches!(self.origin, Origin::Startup)
                    && matches!(&envelope.request, UiRequest::Runtime(_))
                {
                    return true;
                }
                if let Origin::Ipc {
                    conn_id: owner,
                    envelope: request,
                } = &self.origin
                    && conn_id == owner
                    && envelope.operation_id == request.operation_id
                {
                    return true;
                }
                envelope.request.risk() != CommandRisk::ReadOnly
                    && tun::deferred_while_in_flight(event)
            }
            DaemonEvent::McpTask(task) => !matches!(
                task.as_ref(),
                mcp::DaemonMcpTask::Status(_)
                    | mcp::DaemonMcpTask::Profiles(_)
                    | mcp::DaemonMcpTask::Proxies(_)
                    | mcp::DaemonMcpTask::Rules { .. }
                    | mcp::DaemonMcpTask::RulesSummary(_)
                    | mcp::DaemonMcpTask::Logs { .. }
                    | mcp::DaemonMcpTask::Connections { .. }
                    | mcp::DaemonMcpTask::NodesList { .. }
                    | mcp::DaemonMcpTask::GetAppSettings(_)
                    | mcp::DaemonMcpTask::GetProfileDetail { .. }
            ),
            _ => tun::deferred_while_in_flight(event),
        }
    }
}

#[test]
fn composed_rename_uses_pending_name_for_pipeline_scripts_and_cache() {
    use crate::domain::{CommandActor, ComposedNode};

    let (mut backend, dir) = super::tests::test_backend("composition-rename");
    let profiles = &mut backend.profiles;
    let node = crate::config::parse_proxy_uri("socks5://192.0.2.1:1080#Exit").unwrap();
    let node = profiles.upsert_manual_node(node.into(), None, 100).unwrap();
    let recipe = ComposedRecipe {
        nodes: vec![ComposedNode {
            node_id: node.node_id,
            alias: None,
            dialer: None,
        }],
        ..Default::default()
    };
    let id = ProfileId::parse("rename").unwrap();
    profiles
        .compose_profile(id.clone(), "Original".into(), recipe.clone(), 100)
        .unwrap();
    profiles.select(&id).unwrap();
    profiles
        .set_merge_yaml(
            r#"version: 1
steps:
  - id: name
    name: Record name
    op: js
    with:
      code: 'function main(c, name) { c.pipeline_name = name; return c; }'
"#,
        )
        .unwrap();
    let script = "function main(c, name) { c.script_name = name; return c; }";
    profiles
        .set_script(
            Some(&id),
            &crate::script::ProfileScript {
                draft: script.into(),
                active: Some(script.into()),
                ..Default::default()
            },
        )
        .unwrap();

    // The recipe and generated YAML stay identical. Only the name should invalidate the cache.
    let original = profiles.effective_value(&id).unwrap();
    assert_eq!(original["pipeline_name"], "Original");
    for actor in [CommandActor::UserInterface, CommandActor::Agent] {
        let command = AppCommand::ComposeProfile {
            id: Some(id.clone()),
            name: "Renamed".into(),
            recipe: Box::new(recipe.clone()),
        };
        let context = CommandContext {
            actor,
            approval: None,
        };
        let Plan::Apply { runtime, .. } = prepare(&backend, &command, context).unwrap() else {
            panic!("expected an active composition candidate");
        };
        let yaml: serde_yaml::Value =
            serde_yaml::from_slice(&fs::read(runtime.path()).unwrap()).unwrap();
        assert_eq!(yaml["pipeline_name"], "Renamed");
        assert_eq!(yaml["script_name"], "Renamed");
        assert_eq!(backend.profiles.list()[0].name, "Original");
        assert_eq!(backend.profiles.effective_value(&id).unwrap(), original);
    }
    fs::remove_dir_all(dir).unwrap();
}
