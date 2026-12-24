use serde::{Deserialize, Serialize};

use super::{AppError, ErrorCode};

pub const DEFAULT_MCP_PORT: u16 = 31415;
pub const MIN_MCP_PORT: u16 = 1024;
pub const MAX_MCP_PORT: u16 = 65535;
pub const MCP_SCOPE_READ: &str = "verge:read";
pub const MCP_SCOPE_WRITE: &str = "verge:write";
pub const MCP_AUDIT_LIMIT: usize = 100;
pub const MAX_AI_UNDO_SNAPSHOTS: usize = 5;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpAccessMode {
    #[default]
    ReadOnly,
    ReadWrite,
}

fn default_mcp_port() -> u16 {
    DEFAULT_MCP_PORT
}

fn default_static_token_enabled() -> bool {
    true
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct McpSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_mcp_port")]
    pub port: u16,
    #[serde(default)]
    pub access_mode: McpAccessMode,
    #[serde(default = "default_static_token_enabled")]
    pub static_token_enabled: bool,
}

impl Default for McpSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_MCP_PORT,
            access_mode: McpAccessMode::ReadOnly,
            static_token_enabled: true,
        }
    }
}

impl McpSettings {
    pub fn validate(&self) -> Result<(), AppError> {
        if !(MIN_MCP_PORT..=MAX_MCP_PORT).contains(&self.port) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("MCP port must be between {MIN_MCP_PORT} and {MAX_MCP_PORT}"),
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpAuthKind {
    OAuth,
    StaticToken,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpCallKind {
    Tool,
    Resource,
    Prompt,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct McpClientGrant {
    pub client_id: String,
    pub client_name: String,
    pub scopes: Vec<String>,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<i64>,
    #[serde(default)]
    pub revoked: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct McpAuditEntry {
    pub id: u64,
    pub timestamp: i64,
    pub client_name: String,
    pub auth_kind: McpAuthKind,
    pub kind: McpCallKind,
    pub target: String,
    pub write_action: bool,
    pub ok: bool,
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PendingMcpAuthRequest {
    pub request_id: String,
    pub client_id: String,
    pub client_name: String,
    pub redirect_uri: String,
    pub requested_scopes: Vec<String>,
    pub created_at: i64,
    pub expires_at: i64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct McpUndoSnapshotSummary {
    pub snapshot_id: String,
    pub change_kind: String,
    pub target: String,
    pub summary: String,
    pub created_at: i64,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct McpSnapshot {
    pub settings: McpSettings,
    pub running: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub static_token: Option<String>,
    #[serde(default)]
    pub clients: Vec<McpClientGrant>,
    #[serde(default)]
    pub recent_calls: Vec<McpAuditEntry>,
    #[serde(default)]
    pub pending_auth_requests: Vec<PendingMcpAuthRequest>,
    #[serde(default)]
    pub undo_history_count: usize,
    #[serde(default)]
    pub undo_history: Vec<McpUndoSnapshotSummary>,
}

pub type McpRuntimeStatus = McpSnapshot;
