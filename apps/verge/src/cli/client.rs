use std::{
    env,
    io::{BufReader, BufWriter, ErrorKind},
    path::{Path, PathBuf},
    time::Duration,
};

use crate::domain::{
    AppCommand, AppCommandResult, AppError, CommandActor, CommandApproval, CommandContext,
    ErrorCode, RuntimeCommand, RuntimeCommandResult, SystemProxyCommand, SystemProxyCommandResult,
};
use crate::ipc::{
    ClientMessage, DaemonMessage, InitialSnapshot, IpcStream, PROTOCOL_VERSION, frame,
    protocol::CLI_MCP_V1,
};
use crate::ui::{UiRequest, UiRequestEnvelope, UiResponse};

const DEFAULT_IO_TIMEOUT: Duration = Duration::from_secs(15);
const WRITE_IO_TIMEOUT: Duration = Duration::from_secs(60);

pub fn resolve_socket_path(explicit: Option<&Path>) -> Result<PathBuf, AppError> {
    if let Some(path) = explicit {
        return Ok(path.to_path_buf());
    }
    if let Some(env_socket) = env::var_os("VERGE_DAEMON_SOCKET")
        && !env_socket.is_empty()
    {
        return Ok(PathBuf::from(env_socket));
    }
    let data_dir = crate::daemon::data_directory()?;
    Ok(crate::platform::daemon_socket_path(&data_dir))
}

pub struct DaemonClient {
    reader: BufReader<IpcStream>,
    writer: BufWriter<IpcStream>,
    initial: InitialSnapshot,
    next_id: u64,
}

impl DaemonClient {
    pub fn connect(socket_path: &Path) -> Result<Self, AppError> {
        let stream = IpcStream::connect(socket_path).map_err(|error| {
            if matches!(
                error.kind(),
                ErrorKind::NotFound | ErrorKind::ConnectionRefused
            ) {
                AppError::new(
                    ErrorCode::CoreUnavailable,
                    format!(
                        "Verge daemon is not running at {}. Start Verge first.",
                        socket_path.display()
                    ),
                )
            } else {
                AppError::new(
                    ErrorCode::PlatformFailed,
                    format!("failed to connect to {}: {error}", socket_path.display()),
                )
            }
        })?;
        stream
            .set_read_timeout(Some(DEFAULT_IO_TIMEOUT))
            .map_err(|e| AppError::new(ErrorCode::PlatformFailed, e.to_string()))?;
        stream
            .set_write_timeout(Some(DEFAULT_IO_TIMEOUT))
            .map_err(|e| AppError::new(ErrorCode::PlatformFailed, e.to_string()))?;
        let reader_stream = stream
            .try_clone()
            .map_err(|e| AppError::new(ErrorCode::PlatformFailed, e.to_string()))?;
        let mut reader = BufReader::new(reader_stream);
        let mut writer = BufWriter::new(stream);

        frame::write_message(
            &mut writer,
            &DaemonMessage::Hello {
                protocol_version: PROTOCOL_VERSION,
                app_version: env!("CARGO_PKG_VERSION").into(),
                maintenance: false,
                channel: crate::identity::AppChannel::current().id().into(),
                agent: true,
                hotkey_events: false,
                network_events: false,
            },
        )
        .map_err(|e| {
            AppError::new(
                ErrorCode::PlatformFailed,
                format!("IPC handshake failed: {e}"),
            )
        })?;

        let initial = match frame::read_message::<ClientMessage>(&mut reader).map_err(|e| {
            AppError::new(
                ErrorCode::PlatformFailed,
                format!("IPC handshake failed: {e}"),
            )
        })? {
            ClientMessage::Welcome {
                protocol_version,
                initial,
            } if protocol_version == PROTOCOL_VERSION => initial,
            ClientMessage::Welcome {
                protocol_version, ..
            } => {
                return Err(AppError::new(
                    ErrorCode::Conflict,
                    format!(
                        "daemon protocol version mismatch: server={protocol_version}, client={PROTOCOL_VERSION}"
                    ),
                ));
            }
            ClientMessage::Closed { reason } => {
                return Err(AppError::new(ErrorCode::CoreUnavailable, reason));
            }
            other => {
                return Err(AppError::new(
                    ErrorCode::PlatformFailed,
                    format!("unexpected daemon handshake response: {other:?}"),
                ));
            }
        };

        if !initial
            .capabilities
            .iter()
            .any(|capability| capability == CLI_MCP_V1)
        {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "running Verge daemon does not support cli_mcp_v1; restart Verge to upgrade",
            ));
        }

        Ok(Self {
            reader,
            writer,
            initial: *initial,
            next_id: 1,
        })
    }

    pub fn initial(&self) -> &InitialSnapshot {
        &self.initial
    }

    pub fn request_with_timeout(
        &mut self,
        request: UiRequest,
        approval: Option<CommandApproval>,
        timeout: Duration,
    ) -> Result<UiResponse, AppError> {
        let _ = self.reader.get_mut().set_read_timeout(Some(timeout));
        let result = self.request(request, approval);
        let _ = self
            .reader
            .get_mut()
            .set_read_timeout(Some(DEFAULT_IO_TIMEOUT));
        result
    }

    pub fn request(
        &mut self,
        request: UiRequest,
        approval: Option<CommandApproval>,
    ) -> Result<UiResponse, AppError> {
        let is_write = approval.is_some();
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let envelope = UiRequestEnvelope {
            request_id: id,
            operation_id: id,
            operation_index: 0,
            operation_len: 1,
            context: CommandContext {
                actor: CommandActor::Agent,
                approval,
            },
            request,
        };
        frame::write_message(
            &mut self.writer,
            &DaemonMessage::Request(Box::new(envelope)),
        )
        .map_err(|e| AppError::new(ErrorCode::CoreUnavailable, format!("IPC write failed: {e}")))?;

        loop {
            match frame::read_message::<ClientMessage>(&mut self.reader).map_err(|e| {
                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) {
                    if is_write {
                        AppError::new(
                            ErrorCode::RequestTimeout,
                            "write outcome unknown: timed out waiting for Verge daemon; the daemon may still apply or roll back the change — inspect current state before retrying",
                        )
                    } else {
                        AppError::new(ErrorCode::RequestTimeout, "timed out waiting for Verge daemon")
                    }
                } else if is_write {
                    AppError::new(
                        ErrorCode::CoreUnavailable,
                        format!(
                            "write outcome unknown: IPC read failed ({e}); inspect current state before retrying"
                        ),
                    )
                } else {
                    AppError::new(ErrorCode::CoreUnavailable, format!("IPC read failed: {e}"))
                }
            })? {
                ClientMessage::Response(envelope) if envelope.request_id == Some(id) => {
                    return Ok(envelope.response);
                }
                ClientMessage::Closed { reason } => {
                    return Err(AppError::new(ErrorCode::CoreUnavailable, reason));
                }
                ClientMessage::Response(_)
                | ClientMessage::RealtimeBatch(_)
                | ClientMessage::ActivateWindow
                | ClientMessage::HideWindow
                | ClientMessage::Duplicate
                | ClientMessage::Welcome { .. } => continue,
            }
        }
    }

    pub fn profile_read(&mut self, command: AppCommand) -> Result<AppCommandResult, AppError> {
        match self.request(UiRequest::Profile(command), None)? {
            UiResponse::Profile { result, .. } => result,
            other => Err(AppError::new(
                ErrorCode::PlatformFailed,
                format!("unexpected response: {other:?}"),
            )),
        }
    }

    pub fn profile_write(&mut self, command: AppCommand) -> Result<AppCommandResult, AppError> {
        let risk = command.risk();
        match self.request_with_timeout(
            UiRequest::Profile(command),
            Some(CommandApproval { max_risk: risk }),
            WRITE_IO_TIMEOUT,
        )? {
            UiResponse::Profile { result, .. } => result,
            other => Err(AppError::new(
                ErrorCode::PlatformFailed,
                format!("unexpected response: {other:?}"),
            )),
        }
    }

    pub fn try_runtime_read(
        &mut self,
        command: RuntimeCommand,
    ) -> Result<Result<RuntimeCommandResult, AppError>, AppError> {
        match self.request(UiRequest::Runtime(command), None)? {
            UiResponse::Runtime { result, .. } => Ok(result),
            other => Err(AppError::new(
                ErrorCode::PlatformFailed,
                format!("unexpected response: {other:?}"),
            )),
        }
    }

    pub fn runtime_read(
        &mut self,
        command: RuntimeCommand,
    ) -> Result<RuntimeCommandResult, AppError> {
        self.try_runtime_read(command)?
    }

    pub fn runtime_write(
        &mut self,
        command: RuntimeCommand,
        timeout: Option<Duration>,
    ) -> Result<RuntimeCommandResult, AppError> {
        let risk = command.risk();
        let approval = Some(CommandApproval { max_risk: risk });
        let response = match timeout {
            Some(timeout) => {
                self.request_with_timeout(UiRequest::Runtime(command), approval, timeout)?
            }
            None => self.request(UiRequest::Runtime(command), approval)?,
        };
        match response {
            UiResponse::Runtime { result, .. } => result,
            other => Err(AppError::new(
                ErrorCode::PlatformFailed,
                format!("unexpected response: {other:?}"),
            )),
        }
    }

    pub fn system_proxy_state(&mut self) -> Result<SystemProxyCommandResult, AppError> {
        match self.request(UiRequest::SystemProxy(SystemProxyCommand::GetState), None)? {
            UiResponse::SystemProxy { result, .. } => result,
            other => Err(AppError::new(
                ErrorCode::PlatformFailed,
                format!("unexpected response: {other:?}"),
            )),
        }
    }

    pub fn optimization_state(&mut self) -> Result<crate::optimization::Snapshot, AppError> {
        match self.request(
            UiRequest::Optimization(crate::optimization::Command::GetState),
            None,
        )? {
            UiResponse::Optimization { result, .. } => result,
            other => Err(AppError::new(
                ErrorCode::PlatformFailed,
                format!("unexpected response: {other:?}"),
            )),
        }
    }
}
