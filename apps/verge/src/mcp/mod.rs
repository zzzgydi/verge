//! Local Streamable HTTP Model Context Protocol (MCP) server for Verge powered by `rmcp`.
//!
//! Binds strictly to `127.0.0.1:<port>`, exposes OAuth 2.1 (PKCE S256 + DCR + CIMD)
//! alongside optional static Bearer Token authentication, and executes all Verge
//! diagnostics and controlled actions directly through the local daemon pipeline.

pub mod backend;
mod http;
mod oauth;
pub mod security;
pub mod server;
pub mod state;
pub mod undo;

#[cfg(test)]
mod tests;

use std::{
    net::{Ipv4Addr, SocketAddr, TcpListener as StdTcpListener},
    sync::Arc,
    thread::{self, JoinHandle},
    time::Duration,
};

use tokio_util::sync::CancellationToken;

use crate::{
    config::FileMcpStore,
    domain::{AppError, ErrorCode, McpSettings, McpSnapshot},
};

use self::{
    backend::McpBackend,
    state::{ActivityCallback, AuthPendingCallback, ClientsChangedCallback, McpSharedState},
};

struct RunningServer {
    port: u16,
    shutdown: CancellationToken,
    thread: JoinHandle<()>,
}

pub struct McpServerHandle {
    state: Arc<McpSharedState>,
    backend: Option<Arc<dyn McpBackend>>,
    running: Option<RunningServer>,
}

impl McpServerHandle {
    pub fn new(
        store: FileMcpStore,
        on_activity: Option<ActivityCallback>,
        on_auth_pending: Option<AuthPendingCallback>,
        on_clients_changed: Option<ClientsChangedCallback>,
    ) -> Self {
        Self {
            state: Arc::new(McpSharedState::new(
                store,
                on_activity,
                on_auth_pending,
                on_clients_changed,
            )),
            backend: None,
            running: None,
        }
    }

    #[cfg(test)]
    pub fn new_for_test(
        store: FileMcpStore,
        cimd_resolver: self::state::CimdResolver,
        backend: Arc<dyn McpBackend>,
        on_activity: Option<ActivityCallback>,
        on_auth_pending: Option<AuthPendingCallback>,
        on_clients_changed: Option<ClientsChangedCallback>,
    ) -> Self {
        Self {
            state: Arc::new(McpSharedState::with_cimd_resolver(
                store,
                cimd_resolver,
                on_activity,
                on_auth_pending,
                on_clients_changed,
            )),
            backend: Some(backend),
            running: None,
        }
    }

    pub fn attach_backend(&mut self, backend: Arc<dyn McpBackend>) {
        self.backend = Some(backend);
    }

    pub fn shared_state(&self) -> Arc<McpSharedState> {
        self.state.clone()
    }

    pub fn snapshot(&self) -> McpSnapshot {
        self.state.snapshot()
    }

    pub fn update_settings(&mut self, settings: McpSettings) -> Result<McpSnapshot, AppError> {
        self.state.update_settings(settings)?;
        self.reconcile();
        Ok(self.snapshot())
    }

    pub fn rotate_static_token(&mut self) -> Result<McpSnapshot, AppError> {
        self.state.rotate_static_token()?;
        Ok(self.snapshot())
    }

    pub fn revoke_client(&mut self, client_id: &str) -> Result<McpSnapshot, AppError> {
        self.state.revoke_client(client_id)?;
        Ok(self.snapshot())
    }

    pub fn clear_audit_log(&mut self) -> McpSnapshot {
        self.state.clear_audit_log();
        self.snapshot()
    }

    pub fn resolve_auth_request(
        &mut self,
        request_id: &str,
        approved: bool,
        grant_write: bool,
    ) -> Result<McpSnapshot, AppError> {
        self.state
            .resolve_auth_request(request_id, approved, grant_write)
    }

    pub fn reconcile(&mut self) {
        let settings = self.state.settings();
        if !settings.enabled {
            self.stop_server();
            self.state.set_runtime_status(None, None);
            return;
        }
        let _ = self.state.ensure_static_token();
        if let Some(running) = &self.running
            && running.port == settings.port
        {
            self.state.set_runtime_status(Some(running.port), None);
            return;
        }
        self.stop_server();
        if let Err(error) = self.start_on_port(settings.port) {
            self.state.set_runtime_status(None, Some(error.message));
        }
    }

    pub fn start_on_port(&mut self, requested_port: u16) -> Result<u16, AppError> {
        let backend = self.backend.clone().ok_or_else(|| {
            AppError::new(
                ErrorCode::Conflict,
                "MCP backend is not attached to this daemon instance",
            )
        })?;
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, requested_port));
        let std_listener = StdTcpListener::bind(addr).map_err(|error| {
            AppError::new(
                ErrorCode::PlatformFailed,
                format!("Failed to bind MCP server on 127.0.0.1:{requested_port}: {error}"),
            )
        })?;
        std_listener
            .set_nonblocking(true)
            .map_err(|error| AppError::new(ErrorCode::PlatformFailed, error.to_string()))?;
        let actual_port = std_listener
            .local_addr()
            .map_err(|error| AppError::new(ErrorCode::PlatformFailed, error.to_string()))?
            .port();
        let shutdown = CancellationToken::new();
        let server_shutdown = shutdown.clone();
        let state = self.state.clone();
        let thread = thread::Builder::new()
            .name(format!("verge-mcp-{actual_port}"))
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build();
                let Ok(runtime) = runtime else {
                    state.set_runtime_status(
                        None,
                        Some("Failed to create Tokio runtime for MCP HTTP server".into()),
                    );
                    return;
                };
                runtime.block_on(async move {
                    let listener = match tokio::net::TcpListener::from_std(std_listener) {
                        Ok(listener) => listener,
                        Err(error) => {
                            state.set_runtime_status(
                                None,
                                Some(format!("Failed to register MCP listener: {error}")),
                            );
                            return;
                        }
                    };
                    http::serve_listener(listener, actual_port, state, backend, server_shutdown)
                        .await;
                });
                runtime.shutdown_timeout(Duration::from_millis(500));
            })
            .map_err(|error| AppError::new(ErrorCode::PlatformFailed, error.to_string()))?;
        self.state.bump_listener_generation();
        self.state.set_runtime_status(Some(actual_port), None);
        self.running = Some(RunningServer {
            port: actual_port,
            shutdown,
            thread,
        });
        Ok(actual_port)
    }

    pub fn stop_server(&mut self) {
        self.state.bump_listener_generation();
        if let Some(running) = self.running.take() {
            running.shutdown.cancel();
            let _ = running.thread.join();
        }
        self.state.set_runtime_status(None, None);
    }

    pub fn shutdown(&mut self) {
        self.stop_server();
    }
}

impl Drop for McpServerHandle {
    fn drop(&mut self) {
        self.stop_server();
    }
}
