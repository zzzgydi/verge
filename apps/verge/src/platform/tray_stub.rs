//! No-op tray service for platforms without a native tray implementation.

use std::sync::Arc;

use super::tray_types::{TrayCommand, TraySnapshot};
use crate::domain::{AppError, ErrorCode};

#[derive(Default)]
pub struct TrayService;

impl TrayService {
    pub fn new() -> Result<Self, AppError> {
        Ok(Self)
    }

    pub fn bind(self, _on_command: impl Fn(TrayCommand) + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(self)
    }

    pub fn write_clipboard_text(_text: &str) -> Result<(), AppError> {
        Err(AppError::new(
            ErrorCode::PlatformFailed,
            "system tray clipboard is only supported on macOS",
        ))
    }
}

#[derive(Clone)]
pub struct TrayUpdateSender {
    _tray: Arc<TrayService>,
}

impl TrayUpdateSender {
    pub fn new(tray: Arc<TrayService>) -> Self {
        Self { _tray: tray }
    }

    pub fn send(&self, _snapshot: TraySnapshot) {}

    pub fn begin_shutdown(&self) {}
}
