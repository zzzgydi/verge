//! Daemon-side tray projection. Slow OS/controller reads never run on traffic ticks.
use super::*;
use crate::config::TrayMetadataCache;
use crate::domain::{ProfileSource, ProxySnapshot, RunMode, SystemProxyState};
use crate::platform::{TrayDirectory, TrayIndicator, TrayMenuState, TraySnapshot};

pub(super) struct RefreshResult {
    generation: u64,
    mode: Option<RunMode>,
    proxies: ProxySnapshot,
    system_proxy: Option<SystemProxyState>,
}

pub(super) struct TrayState {
    metadata: TrayMetadataCache,
    generation: u64,
    in_flight: bool,
    next_refresh: Instant,
    next_system_refresh: Instant,
    mode: Option<RunMode>,
    proxies: ProxySnapshot,
    system_proxy: Option<SystemProxyState>,
    menu: Arc<TrayMenuState>,
    menu_dirty: bool,
    last_sent: Option<TraySnapshot>,
    completed_system_proxy_request: u64,
}

impl TrayState {
    pub(super) fn new() -> Self {
        Self {
            metadata: None,
            generation: 0,
            in_flight: false,
            next_refresh: Instant::now(),
            next_system_refresh: Instant::now(),
            mode: None,
            proxies: ProxySnapshot::default(),
            system_proxy: None,
            menu: Arc::default(),
            menu_dirty: true,
            last_sent: None,
            completed_system_proxy_request: 0,
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.metadata = None;
        self.menu_dirty = true;
        self.last_sent = None;
        self.generation = self.generation.wrapping_add(1);
        self.next_refresh = Instant::now();
        self.next_system_refresh = Instant::now();
    }

    pub(super) fn accept_system_proxy(&mut self, state: crate::domain::SystemProxyState) {
        // Reject any older in-flight OS read; this state was already verified.
        self.generation = self.generation.wrapping_add(1);
        let enabled = state.unified_enabled();
        if self.menu.system_proxy_enabled != enabled {
            Arc::make_mut(&mut self.menu).system_proxy_enabled = enabled;
        }
        self.system_proxy = Some(state);
        self.next_system_refresh = Instant::now() + Duration::from_secs(30);
    }

    pub(super) fn invalidate_system_proxy(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.next_refresh = Instant::now();
        self.next_system_refresh = Instant::now();
    }

    pub(super) fn complete_system_proxy_request(&mut self, request_id: u64) {
        self.completed_system_proxy_request = request_id;
    }

    pub(super) fn refresh(&mut self, backend: &Backend, events: &Sender<DaemonEvent>) {
        if self.in_flight || Instant::now() < self.next_refresh {
            return;
        }
        let runtime = backend.query_runtime().ok();
        let read_system = Instant::now() >= self.next_system_refresh;
        let services = backend.system_proxy.managed_services().to_vec();
        let recovery = backend.config.recovery_path.clone();
        let metadata = runtime
            .as_ref()
            .and_then(|_| backend.profiles.tray_metadata(&mut self.metadata).ok())
            .unwrap_or_default();
        let generation = self.generation;
        let events = events.clone();
        self.in_flight = true;
        self.next_refresh = Instant::now() + Duration::from_secs(5);
        if read_system {
            self.next_system_refresh = Instant::now() + Duration::from_secs(30);
        }
        std::thread::spawn(move || {
            let mut mode = None;
            let mut proxies = ProxySnapshot::default();
            if let Some(mut runtime) = runtime {
                let mut handler = RuntimeCommandHandler::new(&mut runtime);
                if let Ok(result) = handler.execute(RuntimeCommand::GetMode)
                    && let RuntimeCommandOutput::Mode(value) = result.output
                {
                    mode = Some(value);
                }
                if mode.is_some()
                    && let Ok(result) = handler.execute(RuntimeCommand::ListProxyGroups)
                    && let RuntimeCommandOutput::ProxyGroups(value) = result.output
                {
                    proxies = value;
                }
            }
            let indices: std::collections::HashMap<_, _> = metadata
                .group_order
                .iter()
                .enumerate()
                .map(|(i, name)| (name.as_str(), i))
                .collect();
            proxies
                .groups
                .sort_by_key(|g| indices.get(g.name.as_str()).copied().unwrap_or(usize::MAX));
            crate::domain::apply_tailscale_exit_nodes(&mut proxies, &metadata.tailscale_exit_nodes);
            let system_proxy = read_system
                .then(|| MacSystemProxy::system(recovery).state(&services).ok())
                .flatten();
            let _ = events.send(DaemonEvent::TrayRefreshed(Box::new(RefreshResult {
                generation,
                mode,
                proxies,
                system_proxy,
            })));
        });
    }

    pub(super) fn accept(&mut self, result: RefreshResult, server: &IpcServer) {
        self.in_flight = false;
        // An OS read started before a write must never overwrite its newer state.
        if result.generation != self.generation {
            return;
        }
        if let Some(state) = result.system_proxy
            && self.system_proxy.as_ref() != Some(&state)
        {
            send_response(
                server,
                UiResponse::SystemProxy {
                    request: SystemProxyCommand::GetState,
                    result: Ok(SystemProxyCommandResult {
                        state: state.clone(),
                        summary: "System proxy state refreshed".into(),
                    }),
                },
            );
            self.system_proxy = Some(state);
            self.menu_dirty = true;
        }
        let mode_changed = self.mode != result.mode;
        if mode_changed && let Some(mode) = result.mode {
            send_response(
                server,
                UiResponse::Runtime {
                    request: RuntimeCommand::GetMode,
                    result: Ok(crate::domain::RuntimeCommandResult {
                        output: RuntimeCommandOutput::Mode(mode),
                        summary: "Mode refreshed".into(),
                    }),
                },
            );
        }
        if mode_changed || self.proxies != result.proxies {
            self.menu_dirty = true;
            self.mode = result.mode;
            self.proxies = result.proxies;
        }
    }

    pub(super) fn publish(&mut self, backend: &Backend, send: impl FnOnce(TraySnapshot)) {
        #[cfg(target_os = "macos")]
        let tun_enabled = {
            let state = (!backend.config.channel.is_dev()
                && backend.engine.is_some()
                && !backend.tun_recovery_active())
            .then_some(backend.tun_lease.is_some());
            self.menu_dirty |= self.menu.tun_enabled != state;
            state
        };
        let mitm_running = backend.tap.is_running_snapshot();
        let mitm_paused = backend.tap.is_paused();
        if self.menu.mitm_running != mitm_running || self.menu.mitm_paused != mitm_paused {
            self.menu_dirty = true;
        }
        if self.menu_dirty {
            let selected_profile = backend.profiles.selected().cloned();
            let runtime = backend.runtime_settings_snapshot();
            let menu = TrayMenuState {
                #[cfg(target_os = "macos")]
                tun_enabled,
                language: backend.settings.get().language.clone(),
                system_proxy_enabled: self
                    .system_proxy
                    .as_ref()
                    .is_some_and(SystemProxyState::unified_enabled),
                can_enable_system_proxy: backend.desktop_capabilities.system_proxy_supported
                    && backend.engine.is_some()
                    && runtime
                        .as_ref()
                        .is_some_and(RuntimeSettings::supports_system_proxy),
                proxy_env_command: runtime
                    .as_ref()
                    .and_then(crate::format::proxy_env_command_for_runtime),
                can_restart_application: cfg!(not(target_os = "macos"))
                    || current_app_bundle().is_some(),
                mode: self.mode,
                profiles: backend
                    .profiles
                    .list()
                    .iter()
                    .map(|p| (p.id.clone(), p.name.clone()))
                    .collect(),
                selected_profile: selected_profile.clone(),
                can_update_profile: backend.engine.is_some()
                    && backend.profiles.list().iter().any(|p| {
                        Some(&p.id) == selected_profile.as_ref()
                            && matches!(p.source, ProfileSource::Remote { .. })
                    }),
                groups: self
                    .proxies
                    .groups
                    .iter()
                    .filter(|g| !self.proxies.proxies.get(&g.name).is_some_and(|p| p.hidden))
                    .cloned()
                    .collect(),
                mitm_running,
                mitm_paused,
                can_start_mitm: backend.engine.is_some()
                    && selected_profile.is_some()
                    && self.mode != Some(RunMode::Global)
                    && backend.tap.binary_available_snapshot(
                        &backend.config.data_dir,
                        bundled_resources_directory().as_deref(),
                    ),
            };
            if *self.menu != menu {
                self.menu = Arc::new(menu);
            }
            self.menu_dirty = false;
        }
        // Only the macOS status item displays traffic rates.
        let traffic = if cfg!(target_os = "macos") {
            backend.last_traffic.as_ref()
        } else {
            None
        };
        let snapshot = TraySnapshot {
            menu: self.menu.clone(),
            indicator: TrayIndicator::from_state(
                self.system_proxy
                    .as_ref()
                    .is_some_and(SystemProxyState::unified_enabled),
                backend.engine.is_some()
                    && backend
                        .tun_lease
                        .as_ref()
                        .is_some_and(crate::platform::TunLease::connected),
            ),
            upload_bytes_per_second: traffic.map_or(0, |t| t.up),
            download_bytes_per_second: traffic.map_or(0, |t| t.down),
            completed_system_proxy_request: self.completed_system_proxy_request,
        };
        if self.last_sent.as_ref() != Some(&snapshot) {
            self.last_sent = Some(snapshot.clone());
            send(snapshot);
        }
    }
}

pub(super) fn send_response(server: &IpcServer, response: UiResponse) {
    // Unsolicited tray changes only need the resulting native state.
    let response = match response {
        UiResponse::SystemProxy { result, .. } => UiResponse::SystemProxy {
            request: SystemProxyCommand::GetState,
            result,
        },
        other => other,
    };
    if let Some(primary) = server.primary() {
        let _ = server.send(
            primary,
            ClientMessage::Response(Box::new(UiResponseEnvelope::realtime(response))),
        );
    }
}

pub(super) fn execute(
    backend: &mut Backend,
    server: &IpcServer,
    command: TrayCommand,
) -> Option<SystemProxyState> {
    let result = execute_inner(backend, server, command);
    match result {
        Ok(state) => state,
        Err(error) => {
            notify_error(backend, &error);
            None
        }
    }
}

pub(super) fn notify_error(backend: &mut Backend, error: &AppError) {
    backend.log_app("error", format!("托盘操作失败: {}", error.message));
    let message = error.message.clone();
    std::thread::spawn(move || {
        let _ = crate::platform::MacNotifier::new(ProcessRunner).notify("Verge", &message);
    });
}

pub(super) fn finish_profile_update(
    backend: &mut Backend,
    server: &IpcServer,
    id: crate::domain::ProfileId,
    result: Result<AppCommandResult, AppError>,
) {
    finish_profile_action(
        backend,
        server,
        AppCommand::UpdateRemoteProfile { id },
        result,
    )
}

pub(super) fn finish_profile_action(
    backend: &mut Backend,
    server: &IpcServer,
    request: AppCommand,
    result: Result<AppCommandResult, AppError>,
) {
    let error = result.as_ref().err().cloned();
    send_response(server, UiResponse::Profile { request, result });
    if let Some(error) = error {
        notify_error(backend, &error);
        return;
    }
    for command in [AppCommand::ListProfiles, AppCommand::GetRuntimeSettings] {
        send_response(server, backend.execute(UiRequest::Profile(command)));
    }
    if server.primary().is_some() {
        for command in [
            RuntimeCommand::GetMode,
            RuntimeCommand::ListProxyGroups,
            RuntimeCommand::ListRules,
        ] {
            let mut response = backend.execute(UiRequest::Runtime(command));
            backend.order_proxy_groups(&mut response);
            send_response(server, response);
        }
    }
}

pub(super) fn execute_inner(
    backend: &mut Backend,
    server: &IpcServer,
    command: TrayCommand,
) -> Result<Option<SystemProxyState>, AppError> {
    let request = match command {
        TrayCommand::SetMode(mode) => UiRequest::Runtime(RuntimeCommand::SetMode { mode }),
        TrayCommand::SelectProxy { group, proxy } => {
            UiRequest::Runtime(RuntimeCommand::SelectProxy { group, proxy })
        }
        TrayCommand::SelectProfile(id) => UiRequest::Profile(AppCommand::SelectProfile { id }),
        TrayCommand::UpdateCurrentProfile => UiRequest::Profile(AppCommand::UpdateRemoteProfile {
            id: backend
                .profiles
                .selected()
                .cloned()
                .ok_or_else(|| AppError::new(ErrorCode::NotFound, "no active profile"))?,
        }),
        TrayCommand::RestartCore => UiRequest::Profile(AppCommand::SelectProfile {
            // Selecting the active profile validates then restarts the supervisor,
            // waits for health and restores the previous runtime on failure.
            id: backend
                .profiles
                .selected()
                .cloned()
                .ok_or_else(|| AppError::new(ErrorCode::NotFound, "no active profile"))?,
        }),
        TrayCommand::RestartApplication => UiRequest::Profile(AppCommand::RestartApplication),
        TrayCommand::StartMitm => UiRequest::Tap(crate::tap::TapCommand::Start {
            config: backend.settings.get().tap.clone(),
        }),
        TrayCommand::StopMitm => UiRequest::Tap(crate::tap::TapCommand::Stop),
        TrayCommand::SetMitmPaused { paused } => {
            UiRequest::Tap(crate::tap::TapCommand::SetPaused { paused })
        }
        TrayCommand::OpenMitmPage => {
            if let Some(primary) = server.primary() {
                if server.send(primary, ClientMessage::ActivateWindow).is_ok() {
                    send_response(
                        server,
                        UiResponse::Tap {
                            request: crate::tap::TapCommand::GetStatus,
                            result: Ok(crate::tap::TapCommandOutput::NavigateMitm),
                        },
                    );
                    return Ok(None);
                }
                server.release_primary(primary);
            }
            if let Err(error) = spawn_gui_process() {
                return Err(AppError::new(ErrorCode::PlatformFailed, error.to_string()));
            }
            return Ok(None);
        }
        #[cfg(target_os = "macos")]
        TrayCommand::SetTun { enabled } => {
            backend.ensure_tun_recovery_idle()?;
            if backend.config.channel.is_dev() {
                return Err(crate::identity::dev_restriction());
            }
            if enabled == backend.tun_lease.is_some() {
                return Ok(None);
            }
            let settings = backend.tun_toggle_settings(enabled)?;
            UiRequest::Runtime(RuntimeCommand::SetNetworkSettings { settings })
        }
        TrayCommand::SetSystemProxy { enabled, .. } => {
            UiRequest::SystemProxy(SystemProxyCommand::SetEnabled { enabled })
        }
        TrayCommand::CopyProxyEnv => {
            let lang = crate::i18n::Lang::from_code(&backend.settings.get().language);
            let command = proxy_env_command_for_backend(backend).ok_or_else(|| {
                AppError::new(
                    ErrorCode::ValidationFailed,
                    crate::i18n::tr(lang, "proxy_env.unavailable"),
                )
            })?;
            crate::platform::TrayService::write_clipboard_text(&command)?;
            backend.log_app("info", format!("已复制代理环境变量: {command}"));
            let title = crate::identity::AppChannel::current().name();
            let message = crate::i18n::tr(lang, "proxy_env.copied").to_owned();
            std::thread::spawn(move || {
                let _ = crate::platform::MacNotifier::new(ProcessRunner).notify(title, &message);
            });
            return Ok(None);
        }

        TrayCommand::OpenDirectory(directory) => {
            let paths = backend.config.paths();
            let path = match directory {
                TrayDirectory::Data => paths.root().to_path_buf(),
                TrayDirectory::Profiles => paths.profiles_dir(),
                TrayDirectory::Logs => paths.logs_dir(),
            };
            fs::create_dir_all(&path)
                .map_err(|e| AppError::new(ErrorCode::StorageFailed, e.to_string()))?;
            #[cfg(target_os = "macos")]
            let status = std::process::Command::new("/usr/bin/open")
                .arg(&path)
                .status()
                .map_err(|e| AppError::new(ErrorCode::PlatformFailed, e.to_string()))?;
            #[cfg(target_os = "linux")]
            let status = std::process::Command::new("xdg-open")
                .arg(&path)
                .status()
                .map_err(|e| AppError::new(ErrorCode::PlatformFailed, e.to_string()))?;
            #[cfg(target_os = "windows")]
            let status = std::process::Command::new("explorer")
                .arg(&path)
                .status()
                .map_err(|e| AppError::new(ErrorCode::PlatformFailed, e.to_string()))?;
            #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
            return Err(AppError::new(
                ErrorCode::PlatformFailed,
                "opening directories is not supported on this platform",
            ));
            return if status.success() {
                Ok(None)
            } else {
                Err(AppError::new(
                    ErrorCode::PlatformFailed,
                    "could not open directory",
                ))
            };
        }
        TrayCommand::ShowMainWindow | TrayCommand::Quit => unreachable!("handled by daemon loop"),
    };
    let refresh_profiles = matches!(request, UiRequest::Profile(_));
    let response = backend.execute(request);
    let proxy_state = response_system_proxy(&response);
    let error = match &response {
        UiResponse::Profile { result: Err(e), .. }
        | UiResponse::Runtime { result: Err(e), .. }
        | UiResponse::SystemProxy { result: Err(e), .. }
        | UiResponse::Tap { result: Err(e), .. } => Some(e.clone()),
        _ => None,
    };
    send_response(server, response);
    if let Some(error) = error {
        return Err(error);
    }
    if refresh_profiles {
        for command in [AppCommand::ListProfiles, AppCommand::GetRuntimeSettings] {
            send_response(server, backend.execute(UiRequest::Profile(command)));
        }
        if server.primary().is_some() {
            for command in [
                RuntimeCommand::GetMode,
                RuntimeCommand::ListProxyGroups,
                RuntimeCommand::ListRules,
            ] {
                let mut response = backend.execute(UiRequest::Runtime(command));
                backend.order_proxy_groups(&mut response);
                send_response(server, response);
            }
        }
    }
    Ok(proxy_state)
}

pub(super) fn response_system_proxy(response: &UiResponse) -> Option<SystemProxyState> {
    match response {
        UiResponse::SystemProxy {
            result: Ok(result), ..
        } => Some(result.state.clone()),
        _ => None,
    }
}

pub(super) fn changes_menu(request: &UiRequest) -> bool {
    match request {
        UiRequest::Optimization(crate::optimization::Command::Apply { .. }) => true,
        UiRequest::Optimization(crate::optimization::Command::RevertFailover { .. }) => true,
        UiRequest::Optimization(_) => false,
        UiRequest::NetworkTest(_) => false,
        UiRequest::SystemProxy(command) => !matches!(command, SystemProxyCommand::GetState),
        UiRequest::Runtime(command) => matches!(
            command,
            RuntimeCommand::SetMode { .. }
                | RuntimeCommand::SelectProxy { .. }
                | RuntimeCommand::SetNetworkSettings { .. }
                | RuntimeCommand::UpdateProvider { .. }
        ),
        UiRequest::Profile(
            AppCommand::SaveNetworkTestCache { .. }
            | AppCommand::DismissTunFailureAlert
            | AppCommand::DismissStartupConfigQuarantine,
        ) => false,
        UiRequest::Profile(command) => command.risk() != crate::domain::CommandRisk::ReadOnly,
        UiRequest::Tap(command) => matches!(
            command,
            crate::tap::TapCommand::Start { .. }
                | crate::tap::TapCommand::Stop
                | crate::tap::TapCommand::SetPaused { .. }
                | crate::tap::TapCommand::UpdateCore { .. }
        ),
    }
}

fn proxy_env_command_for_backend(backend: &Backend) -> Option<String> {
    backend
        .runtime_settings_snapshot()
        .as_ref()
        .and_then(crate::format::proxy_env_command_for_runtime)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRAY_YAML: &str = "proxy-groups: [{name: One, type: select, proxies: [DIRECT]}]\n";

    fn tray_profile(backend: &mut Backend) -> crate::domain::ProfileId {
        let id = crate::domain::ProfileId::parse("tray-cache").unwrap();
        let profile = crate::domain::Profile::new(
            id.clone(),
            "Tray",
            ProfileSource::Local,
            crate::domain::UpdatePolicy::Manual,
            100,
            None,
        )
        .unwrap();
        backend.profiles.import(profile, TRAY_YAML).unwrap();
        backend.profiles.select(&id).unwrap();
        id
    }

    #[test]
    fn stable_tray_metadata_is_shared_until_invalidated() {
        let (mut backend, directory) = super::super::tests::test_backend("tray-cache");
        let id = tray_profile(&mut backend);
        let path = backend.profiles.yaml_path(&id).unwrap();
        let mut state = TrayState::new();
        let (tx, rx) = mpsc::channel();
        state.next_system_refresh = Instant::now() + Duration::from_secs(30);
        state.refresh(&backend, &tx);
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            DaemonEvent::TrayRefreshed(_)
        ));
        assert!(state.metadata.is_none());
        let read = |state: &mut TrayState| backend.profiles.tray_metadata(&mut state.metadata);
        let first = read(&mut state).unwrap();
        assert_eq!(first.group_order, ["One"]);
        assert!(Arc::ptr_eq(&first, &read(&mut state).unwrap()));
        state.invalidate();
        assert!(!Arc::ptr_eq(&first, &read(&mut state).unwrap()));
        fs::write(&path, TRAY_YAML.replace("One", "Two")).unwrap();
        assert_eq!(read(&mut state).unwrap().group_order, ["Two"]);
        fs::write(&path, "[").unwrap();
        assert!(read(&mut state).is_err());
        assert!(state.metadata.is_none());
        fs::remove_file(&path).unwrap();
        assert!(read(&mut state).is_err());
        fs::write(&path, TRAY_YAML).unwrap();
        assert_eq!(read(&mut state).unwrap().group_order, ["One"]);
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn tray_metadata_tracks_network_and_script_changes() {
        let (mut backend, directory) = super::super::tests::test_backend("tray-inputs");
        let id = tray_profile(&mut backend);
        let mut cache = None;
        let mut read = |backend: &Backend| backend.profiles.tray_metadata(&mut cache).unwrap();
        assert!(read(&backend).tailscale_exit_nodes.is_empty());
        let mut settings = crate::domain::CoreNetworkSettings::default();
        settings.tailscale.enabled = true;
        settings.tailscale.exit_node = Some("100.64.0.10".parse().unwrap());
        backend
            .profiles
            .set_network_override(Some(settings))
            .unwrap();
        let updated = read(&backend);
        assert!(updated.tailscale_exit_nodes.values().any(|&exit| exit));
        assert_eq!(
            *updated,
            backend.profiles.proxy_snapshot_metadata().unwrap()
        );
        backend.profiles.set_network_override(None).unwrap();
        for scope in [None, Some(&id)] {
            let mut script = backend.profiles.load_script_state(scope).unwrap();
            script.published =
                Some("function main(c){c['proxy-groups'][0].name='New';return c}".into());
            backend
                .profiles
                .restore_script_state(scope, &script)
                .unwrap();
            assert_eq!(read(&backend).group_order, ["New"]);
            script.published = None;
            backend
                .profiles
                .restore_script_state(scope, &script)
                .unwrap();
            assert_eq!(read(&backend).group_order, ["One"]);
        }
        backend.profiles.set_profile_merge_yaml(&id,
            "version: 1\nsteps:\n  - id: change\n    name: Change\n    op: js\n    with:\n      code: \"function main(c){c['proxy-groups'][0].name='JS';return c}\"",
        ).unwrap();
        assert_eq!(read(&backend).group_order, ["JS"]);
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn identical_refresh_keeps_the_menu_clean_until_state_changes() {
        let (server, _) = IpcServer::bind(
            &super::super::tests::temp_socket_dir()
                .join(format!("verge-tray-refresh-{}.sock", std::process::id())),
        )
        .unwrap();
        let mut state = TrayState::new();
        let refresh = || RefreshResult {
            generation: 0,
            mode: Some(RunMode::Rule),
            proxies: ProxySnapshot::default(),
            system_proxy: Some(SystemProxyState {
                services: vec![],
                recovery_pending: false,
            }),
        };
        state.accept(refresh(), &server);
        state.menu_dirty = false;
        state.accept(refresh(), &server);
        assert!(!state.menu_dirty);

        let mut changed = refresh();
        changed
            .proxies
            .proxies
            .insert("node".into(), Default::default());
        state.accept(changed, &server);
        assert!(state.menu_dirty);
        server.shutdown();
    }

    #[test]
    fn traffic_changes_only_trigger_tray_updates_on_macos() {
        let (mut backend, directory) = super::super::tests::test_backend("tray-traffic");
        let mut state = TrayState::new();
        state.publish(&backend, |_| {});
        backend.last_traffic = Some(TrafficEvent { up: 10, down: 20 });
        let mut update = None;
        state.publish(&backend, |snapshot| update = Some(snapshot));
        #[cfg(target_os = "macos")]
        {
            let snapshot = update.unwrap();
            assert_eq!(snapshot.upload_bytes_per_second, 10);
            assert_eq!(snapshot.download_bytes_per_second, 20);
        }
        #[cfg(not(target_os = "macos"))]
        assert!(update.is_none());

        drop(backend);
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn completed_proxy_write_updates_tray_without_waiting_for_os_refresh() {
        let (backend, directory) = super::super::tests::test_backend("tray-proxy-result");
        let (server, _) = IpcServer::bind(
            &super::super::tests::temp_socket_dir()
                .join(format!("verge-tray-result-{}.sock", std::process::id())),
        )
        .unwrap();
        let mut state = TrayState::new();
        state.publish(&backend, |_| {});
        let original_menu = state.menu.clone();
        let older_generation = state.generation;
        state.in_flight = true;
        let protocol = crate::domain::ProxyProtocolState {
            enabled: true,
            endpoint: crate::domain::ProxyEndpoint::new("127.0.0.1", 7897).unwrap(),
        };
        let actual = SystemProxyState {
            services: vec![crate::domain::SystemProxyServiceState {
                service: "Wi-Fi".into(),
                web: protocol.clone(),
                secure_web: protocol.clone(),
                socks: protocol,
                auto_proxy: crate::domain::AutoProxyState {
                    enabled: false,
                    url: None,
                },
                bypass: vec![],
            }],
            recovery_pending: true,
        };
        state.accept_system_proxy(actual.clone());
        assert!(
            !state.menu_dirty,
            "proxy-only completion skips config/menu projection"
        );
        assert_eq!(state.menu.groups, original_menu.groups);
        assert!(state.next_system_refresh > Instant::now());
        state.accept(
            RefreshResult {
                generation: older_generation,
                mode: None,
                proxies: Default::default(),
                system_proxy: Some(SystemProxyState {
                    services: vec![],
                    recovery_pending: false,
                }),
            },
            &server,
        );
        assert_eq!(state.system_proxy, Some(actual));
        assert!(!state.in_flight);
        let (tx, rx) = mpsc::sync_channel(1);
        state.publish(&backend, |snapshot| tx.send(snapshot).unwrap());
        let snapshot = rx.recv().unwrap();
        assert!(snapshot.menu.system_proxy_enabled);
        assert_eq!(snapshot.indicator, TrayIndicator::SystemProxy);
        server.shutdown();
        drop(backend);
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn failed_proxy_response_cannot_supply_a_successful_tray_state() {
        assert!(
            response_system_proxy(&UiResponse::SystemProxy {
                request: SystemProxyCommand::SetEnabled { enabled: true },
                result: Err(AppError::new(ErrorCode::PlatformFailed, "failed")),
            })
            .is_none()
        );
    }

    #[test]
    fn failed_tray_proxy_action_publishes_completion_without_rebuilding_menu() {
        let (mut backend, directory) = super::super::tests::test_backend("tray-proxy-failure");
        let (server, _) = IpcServer::bind(
            &super::super::tests::temp_socket_dir()
                .join(format!("verge-tray-fail-{}.sock", std::process::id())),
        )
        .unwrap();
        let mut state = TrayState::new();
        let (tx, rx) = mpsc::channel();
        state.publish(&backend, |snapshot| tx.send(snapshot).unwrap());
        let first = rx.recv().unwrap();
        state.invalidate_system_proxy();
        // No core is available: enabling must fail before any OS query/write.
        let error = execute_inner(
            &mut backend,
            &server,
            TrayCommand::SetSystemProxy {
                enabled: true,
                request_id: 1,
            },
        )
        .unwrap_err();
        assert_eq!(error.code, backend.runtime_unavailable().code);
        state.complete_system_proxy_request(1);
        state.publish(&backend, |snapshot| tx.send(snapshot).unwrap());
        let failed = rx.recv().unwrap();
        assert_eq!(failed.completed_system_proxy_request, 1);
        assert_eq!(failed.indicator, first.indicator);
        assert!(Arc::ptr_eq(&first.menu, &failed.menu));
        assert!(!state.menu_dirty);
        assert!(state.next_system_refresh <= Instant::now());
        server.shutdown();
        drop(backend);
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn stale_refresh_cannot_override_completed_write() {
        let (backend, directory) = super::super::tests::test_backend("tray-stale");
        let (server, _) = IpcServer::bind(
            &super::super::tests::temp_socket_dir()
                .join(format!("verge-tray-test-{}.sock", std::process::id())),
        )
        .unwrap();
        let mut state = TrayState::new();
        state.in_flight = true;
        state.mode = Some(RunMode::Global);
        state.invalidate();
        state.accept(
            RefreshResult {
                generation: 0,
                mode: Some(RunMode::Rule),
                proxies: ProxySnapshot::default(),
                system_proxy: None,
            },
            &server,
        );
        assert_eq!(state.mode, Some(RunMode::Global));
        assert!(!state.in_flight);
        let (tx, rx) = mpsc::sync_channel(1);
        state.publish(&backend, |snapshot| tx.send(snapshot).unwrap());
        let first = rx.recv().unwrap();
        state.publish(&backend, |snapshot| tx.send(snapshot).unwrap());
        assert!(
            rx.try_recv().is_err(),
            "unchanged snapshots do not queue native updates"
        );
        assert!(Arc::ptr_eq(&first.menu, &state.menu));
        server.shutdown();
        drop(backend);
        let _ = fs::remove_dir_all(directory);
    }
    #[test]
    fn delay_queries_and_realtime_do_not_trigger_system_proxy_reads() {
        assert!(!changes_menu(&UiRequest::Runtime(
            RuntimeCommand::TestProxyDelay {
                provider: None,
                proxy: "A".into(),
                url: "https://example.invalid".into(),
                timeout_ms: 5000
            }
        )));
        assert!(!changes_menu(&UiRequest::Runtime(
            RuntimeCommand::DrainRealtime
        )));
        assert!(changes_menu(&UiRequest::Runtime(RuntimeCommand::SetMode {
            mode: RunMode::Rule
        })));
        assert!(changes_menu(&UiRequest::SystemProxy(
            SystemProxyCommand::SetEnabled { enabled: false }
        )));
    }

    const MIXED_PROXY_ENV: &str = if cfg!(windows) {
        "$env:https_proxy='http://127.0.0.1:7897'; $env:http_proxy='http://127.0.0.1:7897'; $env:all_proxy='socks5://127.0.0.1:7897'"
    } else {
        "export https_proxy=http://127.0.0.1:7897 http_proxy=http://127.0.0.1:7897 all_proxy=socks5://127.0.0.1:7897"
    };

    const SPLIT_PROXY_ENV: &str = if cfg!(windows) {
        "$env:https_proxy='http://127.0.0.1:7890'; $env:http_proxy='http://127.0.0.1:7890'; $env:all_proxy='socks5://127.0.0.1:7891'"
    } else {
        "export https_proxy=http://127.0.0.1:7890 http_proxy=http://127.0.0.1:7890 all_proxy=socks5://127.0.0.1:7891"
    };

    #[test]
    fn tray_proxy_env_command_tracks_profile_ports_and_rejects_unavailable_copy() {
        let (mut backend, directory) = super::super::tests::test_backend("tray-proxy-env");
        let (server, _) = IpcServer::bind(
            &super::super::tests::temp_socket_dir()
                .join(format!("verge-tray-proxy-env-{}.sock", std::process::id())),
        )
        .unwrap();
        assert_eq!(proxy_env_command_for_backend(&backend), None);
        let error = execute_inner(&mut backend, &server, TrayCommand::CopyProxyEnv).unwrap_err();
        assert_eq!(error.code, ErrorCode::ValidationFailed);

        let mixed_id = crate::domain::ProfileId::parse("mixed-env").unwrap();
        backend
            .profiles
            .import(
                crate::domain::Profile::new(
                    mixed_id.clone(),
                    "Mixed",
                    ProfileSource::Local,
                    crate::domain::UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mixed-port: 7897\n",
            )
            .unwrap();
        backend.profiles.select(&mixed_id).unwrap();
        assert_eq!(
            proxy_env_command_for_backend(&backend).as_deref(),
            Some(MIXED_PROXY_ENV)
        );

        let split_id = crate::domain::ProfileId::parse("split-env").unwrap();
        backend
            .profiles
            .import(
                crate::domain::Profile::new(
                    split_id.clone(),
                    "Split",
                    ProfileSource::Local,
                    crate::domain::UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mixed-port: 0\nport: 7890\nsocks-port: 7891\n",
            )
            .unwrap();
        backend.profiles.select(&split_id).unwrap();
        assert_eq!(
            proxy_env_command_for_backend(&backend).as_deref(),
            Some(SPLIT_PROXY_ENV)
        );

        let mut state = TrayState::new();
        let (tx, rx) = mpsc::sync_channel(1);
        state.publish(&backend, |snapshot| tx.send(snapshot).unwrap());
        let snapshot = rx.recv().unwrap();
        assert_eq!(
            snapshot.menu.proxy_env_command.as_deref(),
            Some(SPLIT_PROXY_ENV)
        );
        assert!(!snapshot.menu.can_enable_system_proxy);
        let split_runtime = backend.runtime_settings_snapshot().unwrap();
        assert!(!split_runtime.supports_system_proxy());
        assert_eq!(
            crate::pages::settings::network::resolve_proxy_env_command(Some(&split_runtime))
                .as_deref(),
            proxy_env_command_for_backend(&backend).as_deref()
        );

        let no_port_id = crate::domain::ProfileId::parse("no-port-env").unwrap();
        backend
            .profiles
            .import(
                crate::domain::Profile::new(
                    no_port_id.clone(),
                    "NoPort",
                    ProfileSource::Local,
                    crate::domain::UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mixed-port: 0
mode: rule
",
            )
            .unwrap();
        backend.profiles.select(&no_port_id).unwrap();
        assert!(backend.runtime_settings_snapshot().is_none());
        assert_eq!(proxy_env_command_for_backend(&backend), None);
        assert_eq!(
            crate::pages::settings::network::resolve_proxy_env_command(
                backend.runtime_settings_snapshot().as_ref()
            ),
            None
        );

        server.shutdown();
        drop(backend);
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn tray_disables_system_proxy_on_unsupported_desktop_while_keeping_copy_env() {
        let (mut backend, directory) = super::super::tests::test_backend("tray-unsupported-de");
        let mixed_id = crate::domain::ProfileId::parse("mixed-de").unwrap();
        backend
            .profiles
            .import(
                crate::domain::Profile::new(
                    mixed_id.clone(),
                    "Mixed",
                    ProfileSource::Local,
                    crate::domain::UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mixed-port: 7897\n",
            )
            .unwrap();
        backend.profiles.select(&mixed_id).unwrap();
        backend.desktop_capabilities = crate::domain::DesktopCapabilities {
            system_proxy_supported: false,
            desktop_kind: crate::domain::DesktopEnvironmentKind::Unknown,
            detected_desktop: Some("sway".into()),
            global_hotkey_uses_portal: true,
        };

        let mut state = TrayState::new();
        let (tx, rx) = mpsc::sync_channel(1);
        state.publish(&backend, |snapshot| tx.send(snapshot).unwrap());
        let snapshot = rx.recv().unwrap();
        assert!(!snapshot.menu.can_enable_system_proxy);
        assert_eq!(
            snapshot.menu.proxy_env_command.as_deref(),
            Some(MIXED_PROXY_ENV)
        );

        drop(backend);
        let _ = fs::remove_dir_all(directory);
    }
}
