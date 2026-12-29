//! One exclusive proxy transaction at a time; the daemon keeps draining UI/realtime events.
use super::*;

pub(super) enum Origin {
    Tray(u64),
    Ipc {
        conn_id: u64,
        envelope: Box<UiRequestEnvelope>,
    },
}

pub(super) struct Completion {
    origin: Origin,
    command: SystemProxyCommand,
    settings: FileSettingsStore,
    session: system_proxy::ProxySession,
    result: Result<SystemProxyCommandResult, AppError>,
    elapsed: Duration,
}

pub(super) fn start(
    backend: &mut Backend,
    command: SystemProxyCommand,
    origin: Origin,
    events: &Sender<DaemonEvent>,
) -> Result<(), AppError> {
    let prepare = (|| {
        if backend.proxy_job_running {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "System proxy is already switching",
            ));
        }
        backend.check_dev_request(&UiRequest::SystemProxy(command.clone()))?;
        if backend.optimization.verifying() {
            return Err(crate::optimization::error("optimization.verifying"));
        }
        let target = if matches!(command, SystemProxyCommand::SetEnabled { enabled: true }) {
            backend.refresh_managed_services();
            let settings = backend.settings.get().system_proxy.clone();
            Some(backend.proxy_target(&settings)?)
        } else {
            None
        };
        Ok(target)
    })();
    let target = prepare?;
    let mut proxy = PlatformSystemProxy::new(
        MacSystemProxy::system_with_helper(
            &backend.config.recovery_path,
            &backend.config.helper_socket,
        )
        .with_log_sender(backend.proxy_log_tx.clone()),
        backend.system_proxy.managed_services().to_vec(),
    )
    .expect("validated services");
    let transaction = command.clone();
    dispatch(
        backend,
        command,
        origin,
        events,
        move |settings, session| {
            match &transaction {
                SystemProxyCommand::SetEnabled { enabled: true } => {
                    let target = target.expect("enable target prepared");
                    match system_proxy::enable_and_remember(&mut proxy, settings, &target) {
                        Ok(state) => {
                            session.target = Some(target);
                            session.sync_recovery_watcher();
                            Ok(state)
                        }
                        Err(error) => {
                            if session.target.is_none() {
                                session.pac = None;
                            }
                            Err(error)
                        }
                    }
                }
                SystemProxyCommand::SetEnabled { enabled: false } => {
                    system_proxy::disable_and_remember(&mut proxy, settings, session)
                }
                SystemProxyCommand::RecoverPending => {
                    session.target = None;
                    proxy.recover_pending().inspect(|_| {
                        session.pac = None;
                        session.disarm_recovery_watcher();
                    })
                }
                SystemProxyCommand::GetState => unreachable!("reads are not proxy jobs"),
            }
            .map(|state| SystemProxyCommandResult {
                state,
                summary: "System proxy updated".into(),
            })
        },
    );
    Ok(())
}

fn dispatch(
    backend: &mut Backend,
    command: SystemProxyCommand,
    origin: Origin,
    events: &Sender<DaemonEvent>,
    apply: impl FnOnce(
        &mut FileSettingsStore,
        &mut system_proxy::ProxySession,
    ) -> Result<SystemProxyCommandResult, AppError>
    + Send
    + 'static,
) {
    let mut session = std::mem::take(&mut backend.proxy_session);
    let mut settings = backend.settings.clone();
    backend.proxy_job_running = true;
    backend.proxy_job_operation = match &origin {
        Origin::Ipc { conn_id, envelope } => Some((*conn_id, envelope.operation_id)),
        Origin::Tray(_) => None,
    };
    backend.optimization.invalidate();
    let events = events.clone();
    std::thread::spawn(move || {
        let started = Instant::now();
        let result = apply(&mut settings, &mut session);
        session.last_guard = Some(Instant::now());
        let _ = events.send(DaemonEvent::ProxyCompleted(Box::new(Completion {
            origin,
            command,
            settings,
            session,
            result,
            elapsed: started.elapsed(),
        })));
    });
}

pub(super) fn finish(
    backend: &mut Backend,
    server: &IpcServer,
    buses: &mut std::collections::HashMap<u64, CommandBus>,
    tray: &mut tray::TrayState,
    completed: Completion,
) {
    let Completion {
        origin,
        command,
        settings,
        session,
        result,
        elapsed,
    } = completed;
    backend.settings = settings;
    backend.proxy_session = session;
    backend.proxy_job_running = false;
    backend.proxy_job_operation = None;
    if result.is_ok() {
        backend.refresh_pac_script();
    }
    let operation = match command {
        SystemProxyCommand::SetEnabled { enabled: true } => "enable",
        SystemProxyCommand::SetEnabled { enabled: false } => "disable",
        _ => "recover",
    };
    backend.log_app(
        "info",
        format!(
            "System proxy {operation}: success={}, services={}, elapsed_ms={}",
            result.is_ok(),
            backend.system_proxy.managed_services().len(),
            elapsed.as_millis()
        ),
    );
    respond(backend, server, buses, tray, origin, command, result);
}

pub(super) fn respond(
    backend: &mut Backend,
    server: &IpcServer,
    buses: &mut std::collections::HashMap<u64, CommandBus>,
    tray: &mut tray::TrayState,
    origin: Origin,
    command: SystemProxyCommand,
    result: Result<SystemProxyCommandResult, AppError>,
) {
    tray.invalidate_system_proxy();
    if let Ok(result) = &result {
        tray.accept_system_proxy(result.state.clone());
    }
    let success = result.is_ok();
    let response = UiResponse::SystemProxy {
        request: command,
        result,
    };
    match origin {
        Origin::Tray(id) => {
            if let UiResponse::SystemProxy {
                result: Err(error), ..
            } = &response
            {
                backend.log_app("error", format!("托盘操作失败: {}", error.message));
                let error = error.clone();
                let language = backend.settings.get().language.clone();
                std::thread::spawn(move || {
                    if let Err(error) = notify_proxy_failure(
                        |title, body| {
                            crate::platform::MacNotifier::new(ProcessRunner).notify(title, body)
                        },
                        &language,
                        &error,
                    ) {
                        eprintln!("[verge] proxy failure notification: {}", error.message);
                    }
                });
            }
            tray.complete_system_proxy_request(id);
            tray::send_response(server, response);
        }
        Origin::Ipc { conn_id, envelope } => {
            if let Some(bus) = buses.get_mut(&conn_id) {
                bus.complete(
                    envelope.operation_id,
                    envelope.request.risk(),
                    success,
                    envelope.operation_index + 1 == envelope.operation_len,
                );
                let _ = server.send(
                    conn_id,
                    ClientMessage::Response(Box::new(UiResponseEnvelope::for_request(
                        &envelope, response,
                    ))),
                );
            }
        }
    }
}

fn notify_proxy_failure(
    notify: impl FnOnce(&str, &str) -> Result<(), AppError>,
    language: &str,
    error: &AppError,
) -> Result<(), AppError> {
    // Command failures can contain multiline stderr, which MacNotifier intentionally rejects.
    let detail: String = error
        .message
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let detail = detail.split_whitespace().collect::<Vec<_>>().join(" ");
    let body = crate::i18n::fmt(
        crate::i18n::Lang::from_code(language),
        "tray.system_proxy_failed",
        &[("error", &detail)],
    );
    notify(crate::identity::AppChannel::current().name(), &body)
}

pub(super) fn deferred(event: &DaemonEvent, operation: Option<(u64, u64)>) -> bool {
    if let DaemonEvent::Ipc(IpcServerEvent::Request { conn_id, envelope }) = event
        && operation == Some((*conn_id, envelope.operation_id))
        && !matches!(
            envelope.request,
            UiRequest::Profile(AppCommand::QuitApplication)
        )
    {
        return true;
    }
    match event {
        DaemonEvent::ProxyCompleted(_)
        | DaemonEvent::TunRecoveryAttemptDone(_)
        | DaemonEvent::RealtimeTick
        | DaemonEvent::TrayRefreshed(_)
        | DaemonEvent::WorkerDone { .. }
        | DaemonEvent::ProviderUpdateDone { .. }
        | DaemonEvent::McpActivity(_)
        | DaemonEvent::McpAuthPending(_)
        | DaemonEvent::McpClientsUpdated(_)
        | DaemonEvent::Ipc(
            IpcServerEvent::Connected { .. } | IpcServerEvent::Disconnected { .. },
        )
        | DaemonEvent::Tray(TrayCommand::ShowMainWindow | TrayCommand::Quit) => false,
        #[cfg(target_os = "macos")]
        DaemonEvent::HotkeyPressed => false,
        DaemonEvent::McpCommit(commit)
            if matches!(
                commit.as_ref(),
                super::mcp::DaemonMcpCommit::FinishSystemProxy { .. }
                    | super::mcp::DaemonMcpCommit::FinishRevertSystemProxy { .. }
            ) =>
        {
            false
        }
        DaemonEvent::Ipc(IpcServerEvent::Request { envelope, .. }) => !matches!(
            envelope.request,
            UiRequest::Profile(AppCommand::QuitApplication)
                | UiRequest::Runtime(
                    RuntimeCommand::GetVersion
                        | RuntimeCommand::GetMode
                        | RuntimeCommand::ListProxyGroups
                        | RuntimeCommand::ListRules
                        | RuntimeCommand::ListProviders
                        | RuntimeCommand::ListConnections
                        | RuntimeCommand::GetNetworkSettings
                        | RuntimeCommand::StartRealtime { .. }
                        | RuntimeCommand::StopRealtime
                        | RuntimeCommand::DrainRealtime
                )
                | UiRequest::Optimization(crate::optimization::Command::GetState)
                | UiRequest::Profile(AppCommand::GetRecentLogs { .. })
        ),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_failure_notifies_with_localized_context_even_for_multiline_errors() {
        for (language, expected) in [
            (
                "en",
                "Could not switch the system proxy. write failed permission denied",
            ),
            ("zh-CN", "系统代理切换失败。write failed permission denied"),
        ] {
            let mut notification = None;
            let error = AppError::new(
                ErrorCode::PlatformFailed,
                "write failed\n\tpermission\0denied",
            );
            notify_proxy_failure(
                |title, body| {
                    notification = Some((title.to_owned(), body.to_owned()));
                    Ok(())
                },
                language,
                &error,
            )
            .unwrap();
            let (title, body) = notification.expect("proxy failure must notify the user");
            assert_eq!(title, crate::identity::AppChannel::current().name());
            assert_eq!(body, expected);
        }
    }

    fn request(request: UiRequest, operation_id: u64) -> DaemonEvent {
        DaemonEvent::Ipc(IpcServerEvent::Request {
            conn_id: 1,
            envelope: Box::new(UiRequestEnvelope {
                request_id: 1,
                operation_id,
                operation_index: 0,
                operation_len: 1,
                context: crate::domain::CommandContext {
                    actor: crate::domain::CommandActor::UserInterface,
                    approval: None,
                },
                request,
            }),
        })
    }

    #[test]
    fn pending_transaction_allows_realtime_queries_and_quit_but_serializes_mutations() {
        assert!(!deferred(&DaemonEvent::RealtimeTick, None));
        assert!(!deferred(
            &DaemonEvent::Tray(TrayCommand::ShowMainWindow),
            None
        ));
        assert!(!deferred(&DaemonEvent::Tray(TrayCommand::Quit), None));
        assert!(deferred(&DaemonEvent::PollTick, None));
        assert!(deferred(&DaemonEvent::Tray(TrayCommand::RestartCore), None));
        assert!(deferred(
            &request(
                UiRequest::SystemProxy(SystemProxyCommand::SetEnabled { enabled: false }),
                2
            ),
            None
        ));
        let query = request(UiRequest::Runtime(RuntimeCommand::GetMode), 2);
        assert!(!deferred(&query, None));
        assert!(
            deferred(&query, Some((1, 2))),
            "dependent query must wait for operation result"
        );
        assert!(!deferred(&query, Some((1, 3))));
        assert!(!deferred(
            &request(UiRequest::Profile(AppCommand::QuitApplication), 2),
            Some((1, 2))
        ));
    }

    #[test]
    fn recovery_io_is_off_thread_and_shutdown_waits_for_completion() {
        // Missing record returns before any OS write, so this exercises production
        // dispatch/completion without touching the user's network settings.
        let (mut backend, directory) = super::super::tests::test_backend("proxy-job");
        backend.settings.set_system_proxy_enabled(true).unwrap();
        let (tx, rx) = mpsc::channel();
        assert!(
            start(
                &mut backend,
                SystemProxyCommand::RecoverPending,
                Origin::Tray(1),
                &tx
            )
            .is_ok()
        );
        assert!(backend.proxy_job_running);
        assert!(
            start(
                &mut backend,
                SystemProxyCommand::RecoverPending,
                Origin::Tray(2),
                &tx
            )
            .is_err()
        );
        let response = backend.execute(UiRequest::Profile(AppCommand::QuitApplication));
        assert!(response_succeeded(&response));
        assert!(backend.quit_requested);
        assert!(
            backend.proxy_job_running,
            "quit must not abandon in-flight restore"
        );
        let DaemonEvent::ProxyCompleted(mut completion) =
            rx.recv_timeout(Duration::from_secs(2)).unwrap()
        else {
            panic!("missing completion")
        };
        assert_eq!(
            completion.result.as_ref().unwrap_err().code,
            ErrorCode::NotFound
        );
        // Use a disconnected IPC origin to verify state is merged even without a client.
        completion.origin = match request(
            UiRequest::SystemProxy(SystemProxyCommand::RecoverPending),
            1,
        ) {
            DaemonEvent::Ipc(IpcServerEvent::Request { conn_id, envelope }) => {
                Origin::Ipc { conn_id, envelope }
            }
            _ => unreachable!(),
        };
        let socket = super::super::tests::temp_socket_dir()
            .join(format!("verge-proxy-job-{}.sock", std::process::id()));
        let (server, _) = IpcServer::bind(&socket).unwrap();
        finish(
            &mut backend,
            &server,
            &mut Default::default(),
            &mut tray::TrayState::new(),
            *completion,
        );
        assert!(!backend.proxy_job_running);
        assert!(backend.settings.system_proxy_enabled());
        assert!(backend.quit_requested);
        server.shutdown();
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn blocked_proxy_worker_does_not_block_realtime_or_quit_and_merges_saved_intent() {
        let (mut backend, directory) = super::super::tests::test_backend("proxy-job-blocked");
        let (events, rx) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let target = crate::domain::SystemProxyTarget::Pac {
            url: "http://localhost/test.pac".into(),
        };
        let expected = target.clone();
        dispatch(
            &mut backend,
            SystemProxyCommand::SetEnabled { enabled: true },
            Origin::Tray(1),
            &events,
            move |settings, session| {
                wait.recv_timeout(Duration::from_secs(5)).unwrap();
                settings.set_system_proxy_enabled(true)?;
                session.target = Some(target);
                Ok(SystemProxyCommandResult {
                    state: crate::domain::SystemProxyState {
                        services: vec![],
                        recovery_pending: true,
                    },
                    summary: "fake transaction completed".into(),
                })
            },
        );
        assert!(backend.proxy_job_running);
        backend.log_app("info", "realtime still works");
        assert!(!backend.drain_realtime_events().is_empty());
        assert!(response_succeeded(
            &backend.execute(UiRequest::Profile(AppCommand::QuitApplication))
        ));
        assert!(backend.quit_requested && backend.proxy_job_running);
        assert!(
            rx.try_recv().is_err(),
            "worker should still be held by test latch"
        );
        release.send(()).unwrap();
        let DaemonEvent::ProxyCompleted(completed) =
            rx.recv_timeout(Duration::from_secs(2)).unwrap()
        else {
            panic!("completion missing")
        };
        let socket = super::super::tests::temp_socket_dir()
            .join(format!("verge-proxy-blocked-{}.sock", std::process::id()));
        let (server, _) = IpcServer::bind(&socket).unwrap();
        let mut tray = tray::TrayState::new();
        finish(
            &mut backend,
            &server,
            &mut Default::default(),
            &mut tray,
            *completed,
        );
        assert!(!backend.proxy_job_running);
        assert!(backend.settings.system_proxy_enabled());
        assert_eq!(backend.proxy_session.target, Some(expected));
        assert!(backend.quit_requested);
        assert!(
            FileSettingsStore::open(&directory)
                .unwrap()
                .system_proxy_enabled()
        );
        let mut snapshot = None;
        tray.publish(&backend, |state| snapshot = Some(state));
        assert_eq!(snapshot.unwrap().completed_system_proxy_request, 1);
        server.shutdown();
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn worker_rejects_dev_and_invalid_enable_before_os_mutation() {
        let (mut backend, directory) = super::super::tests::test_backend("proxy-job-reject");
        let (tx, _) = mpsc::channel();
        assert!(
            start(
                &mut backend,
                SystemProxyCommand::SetEnabled { enabled: true },
                Origin::Tray(1),
                &tx
            )
            .is_err()
        );
        assert!(!backend.proxy_job_running);
        backend.config.channel = crate::identity::AppChannel::Dev;
        assert!(
            start(
                &mut backend,
                SystemProxyCommand::RecoverPending,
                Origin::Tray(2),
                &tx
            )
            .is_err()
        );
        assert!(!backend.proxy_job_running);
        fs::remove_dir_all(directory).unwrap();
    }
}
