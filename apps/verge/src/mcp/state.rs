use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use tokio::sync::Semaphore;
use url::Url;

use crate::{
    config::{FileMcpStore, RegisteredOAuthClient, StoredOAuthToken},
    domain::{
        AppError, ErrorCode, MCP_AUDIT_LIMIT, MCP_SCOPE_READ, MCP_SCOPE_WRITE, McpAccessMode,
        McpAuditEntry, McpAuthKind, McpCallKind, McpClientGrant, McpSettings, McpSnapshot,
        PendingMcpAuthRequest,
    },
};

use super::security::{
    CIMD_MAX_CONCURRENT_FETCHES, CimdClientMetadata, canonical_issuer_uri, canonical_resource_uri,
    constant_time_eq, fetch_cimd_document, generate_random_token, sha256_hex,
};
use super::undo::{McpUndoBuffer, McpUndoEntry, McpUndoPayload};

pub const PENDING_AUTH_TTL_SECS: i64 = 300;
pub const AUTH_CODE_TTL_SECS: i64 = 120;
pub const ACCESS_TOKEN_TTL_SECS: i64 = 3600;
pub const REFRESH_TOKEN_TTL_SECS: i64 = 30 * 24 * 3600;
const MAX_PENDING_AUTHS: usize = 16;
const MAX_AUTH_CODES: usize = 64;

pub type CimdResolver = Arc<dyn Fn(&str, &str) -> Result<CimdClientMetadata, String> + Send + Sync>;
pub type ActivityCallback = Arc<dyn Fn(McpAuditEntry) + Send + Sync>;
pub type AuthPendingCallback = Arc<dyn Fn(PendingMcpAuthRequest) + Send + Sync>;
pub type ClientsChangedCallback = Arc<dyn Fn(Vec<McpClientGrant>) + Send + Sync>;

#[derive(Clone, Debug)]
pub struct AuthContext {
    pub client_id: Option<String>,
    pub client_name: String,
    pub auth_kind: McpAuthKind,
    pub scopes: Vec<String>,
    pub token_has_write: bool,
    pub effective_write: bool,
    pub global_access_mode: McpAccessMode,
    pub token_sha256: String,
    pub listener_generation: u64,
}

#[derive(Clone, Debug)]
pub struct NewPendingAuth {
    pub port: u16,
    pub client_id: String,
    pub client_name: String,
    pub redirect_uri: String,
    pub code_challenge: String,
    pub requested_scopes: Vec<String>,
    pub state: Option<String>,
    pub resource: Option<String>,
}

#[derive(Clone, Debug)]
enum PendingAuthResolution {
    Pending,
    Approved { redirect_url: String },
    Denied { redirect_url: String },
}

#[derive(Clone, Debug)]
struct PendingAuthEntry {
    request_id: String,
    poll_token: String,
    port: u16,
    client_id: String,
    client_name: String,
    redirect_uri: String,
    code_challenge: String,
    requested_scopes: Vec<String>,
    state: Option<String>,
    resource: Option<String>,
    created_at: i64,
    expires_at: i64,
    resolution: PendingAuthResolution,
}

impl PendingAuthEntry {
    fn to_public(&self) -> PendingMcpAuthRequest {
        PendingMcpAuthRequest {
            request_id: self.request_id.clone(),
            client_id: self.client_id.clone(),
            client_name: self.client_name.clone(),
            redirect_uri: self.redirect_uri.clone(),
            requested_scopes: self.requested_scopes.clone(),
            created_at: self.created_at,
            expires_at: self.expires_at,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PendingAuthPollStatus {
    Pending,
    Approved { redirect_url: String },
    Denied { redirect_url: String },
    Expired,
    Forbidden,
}

#[derive(Clone, Debug)]
pub struct CreatedPendingAuth {
    pub request_id: String,
    pub poll_token: String,
    pub request: PendingMcpAuthRequest,
}

#[derive(Clone, Debug)]
pub struct IssuedAuthCode {
    pub code: String,
    pub client_id: String,
    pub client_name: String,
    pub redirect_uri: String,
    pub code_challenge: String,
    pub scopes: Vec<String>,
    pub resource: Option<String>,
    pub expires_at: i64,
}

struct McpInner {
    store: FileMcpStore,
    bound_port: Option<u16>,
    listener_generation: u64,
    last_error: Option<String>,
    pending_auths: HashMap<String, PendingAuthEntry>,
    auth_codes: HashMap<String, IssuedAuthCode>,
    audit_log: VecDeque<McpAuditEntry>,
    next_audit_id: u64,
    undo_buffer: McpUndoBuffer,
}

impl McpInner {
    fn enabled_static_token(&self) -> Option<String> {
        if self.store.settings().static_token_enabled {
            self.store.static_token().map(str::to_owned)
        } else {
            None
        }
    }
}

pub struct McpSharedState {
    inner: Mutex<McpInner>,
    cimd_resolver: CimdResolver,
    cimd_semaphore: Arc<Semaphore>,
    on_activity: Option<ActivityCallback>,
    on_auth_pending: Option<AuthPendingCallback>,
    on_clients_changed: Option<ClientsChangedCallback>,
}

impl McpSharedState {
    pub fn new(
        store: FileMcpStore,
        on_activity: Option<ActivityCallback>,
        on_auth_pending: Option<AuthPendingCallback>,
        on_clients_changed: Option<ClientsChangedCallback>,
    ) -> Self {
        Self::with_cimd_resolver(
            store,
            Arc::new(fetch_cimd_document),
            on_activity,
            on_auth_pending,
            on_clients_changed,
        )
    }

    pub fn with_cimd_resolver(
        store: FileMcpStore,
        cimd_resolver: CimdResolver,
        on_activity: Option<ActivityCallback>,
        on_auth_pending: Option<AuthPendingCallback>,
        on_clients_changed: Option<ClientsChangedCallback>,
    ) -> Self {
        Self {
            inner: Mutex::new(McpInner {
                store,
                bound_port: None,
                listener_generation: 0,
                last_error: None,
                pending_auths: HashMap::new(),
                auth_codes: HashMap::new(),
                audit_log: VecDeque::new(),
                next_audit_id: 1,
                undo_buffer: McpUndoBuffer::default(),
            }),
            cimd_resolver,
            cimd_semaphore: Arc::new(Semaphore::new(CIMD_MAX_CONCURRENT_FETCHES)),
            on_activity,
            on_auth_pending,
            on_clients_changed,
        }
    }

    fn notify_clients_changed(&self, clients: Vec<McpClientGrant>) {
        if let Some(callback) = &self.on_clients_changed {
            callback(clients);
        }
    }

    pub fn now_unix() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64
    }

    pub fn settings(&self) -> McpSettings {
        self.inner.lock().unwrap().store.settings().clone()
    }

    pub fn bound_port(&self) -> Option<u16> {
        self.inner.lock().unwrap().bound_port
    }

    pub fn listener_generation(&self) -> u64 {
        self.inner.lock().unwrap().listener_generation
    }

    pub fn bump_listener_generation(&self) -> u64 {
        let mut inner = self.inner.lock().unwrap();
        inner.listener_generation = inner.listener_generation.wrapping_add(1);
        inner.listener_generation
    }

    pub fn cimd_semaphore(&self) -> Arc<Semaphore> {
        self.cimd_semaphore.clone()
    }

    pub fn set_runtime_status(&self, bound_port: Option<u16>, last_error: Option<String>) {
        let mut inner = self.inner.lock().unwrap();
        inner.bound_port = bound_port;
        inner.last_error = last_error;
    }

    pub fn static_token(&self) -> Option<String> {
        self.inner.lock().unwrap().enabled_static_token()
    }

    pub fn undo_history_count(&self) -> usize {
        self.inner.lock().unwrap().undo_buffer.len()
    }

    pub fn snapshot(&self) -> McpSnapshot {
        let now = Self::now_unix();
        let mut inner = self.inner.lock().unwrap();
        inner.pending_auths.retain(|_, item| item.expires_at > now);
        let settings = inner.store.settings().clone();
        let running = inner.bound_port.is_some();
        let bound_url = inner.bound_port.map(canonical_resource_uri);
        let static_token = inner.enabled_static_token();
        let recent_calls = inner.audit_log.iter().rev().cloned().collect();
        let mut pending_auth_requests: Vec<PendingMcpAuthRequest> = inner
            .pending_auths
            .values()
            .filter(|entry| matches!(entry.resolution, PendingAuthResolution::Pending))
            .map(PendingAuthEntry::to_public)
            .collect();
        pending_auth_requests.sort_by_key(|item| item.created_at);
        let undo_history_count = inner.undo_buffer.len();
        let undo_history = inner.undo_buffer.summaries();
        McpSnapshot {
            settings,
            running,
            bound_url,
            last_error: inner.last_error.clone(),
            static_token,
            clients: inner.store.grants().to_vec(),
            recent_calls,
            pending_auth_requests,
            undo_history_count,
            undo_history,
        }
    }

    pub fn push_undo_snapshot(
        &self,
        change_kind: impl Into<String>,
        target: impl Into<String>,
        summary: impl Into<String>,
        after_fingerprint: impl Into<String>,
        payload: McpUndoPayload,
    ) -> Option<String> {
        let now = Self::now_unix();
        self.inner.lock().unwrap().undo_buffer.push(
            now,
            change_kind,
            target,
            summary,
            after_fingerprint,
            payload,
        )
    }

    pub fn get_undo_snapshot(&self, snapshot_id: Option<&str>) -> Option<McpUndoEntry> {
        self.inner.lock().unwrap().undo_buffer.get(snapshot_id)
    }

    pub fn remove_undo_snapshot(&self, snapshot_id: &str) -> usize {
        let mut inner = self.inner.lock().unwrap();
        inner.undo_buffer.remove(snapshot_id);
        inner.undo_buffer.len()
    }

    pub fn update_settings(&self, settings: McpSettings) -> Result<McpSettings, AppError> {
        let mut inner = self.inner.lock().unwrap();
        inner.store.update_settings(settings)?;
        Ok(inner.store.settings().clone())
    }

    pub fn ensure_static_token(&self) -> Result<Option<String>, AppError> {
        self.inner.lock().unwrap().store.ensure_static_token()
    }

    pub fn rotate_static_token(&self) -> Result<String, AppError> {
        self.inner.lock().unwrap().store.rotate_static_token()
    }

    pub fn revoke_client(&self, client_id: &str) -> Result<bool, AppError> {
        let trimmed = client_id.trim();
        if trimmed.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "client_id must not be empty",
            ));
        }
        let (revoked, updated_clients) = {
            let mut inner = self.inner.lock().unwrap();
            let revoked = inner.store.revoke_client(trimmed)?;
            inner.auth_codes.retain(|_, code| code.client_id != trimmed);
            inner
                .pending_auths
                .retain(|_, pending| pending.client_id != trimmed);
            let clients = revoked.then(|| inner.store.grants().to_vec());
            (revoked, clients)
        };
        if let Some(clients) = updated_clients {
            self.notify_clients_changed(clients);
        }
        Ok(revoked)
    }

    pub fn clear_audit_log(&self) {
        self.inner.lock().unwrap().audit_log.clear();
    }

    pub fn register_client(
        &self,
        client_name: String,
        redirect_uris: Vec<String>,
    ) -> Result<RegisteredOAuthClient, AppError> {
        let now = Self::now_unix();
        let client = RegisteredOAuthClient {
            client_id: generate_random_token("vrg_cli_", 18)?,
            client_name,
            redirect_uris,
            created_at: now,
        };
        self.inner
            .lock()
            .unwrap()
            .store
            .register_client(client.clone())?;
        Ok(client)
    }

    pub fn registered_client(&self, client_id: &str) -> Option<RegisteredOAuthClient> {
        self.inner
            .lock()
            .unwrap()
            .store
            .registered_client(client_id)
            .cloned()
    }

    pub fn resolve_cimd_client(
        &self,
        client_id: &str,
        redirect_uri: &str,
    ) -> Result<CimdClientMetadata, String> {
        (self.cimd_resolver)(client_id, redirect_uri)
    }

    pub fn create_pending_auth(
        &self,
        input: NewPendingAuth,
    ) -> Result<CreatedPendingAuth, AppError> {
        let now = Self::now_unix();
        let request_id = generate_random_token("vrg_req_", 18)?;
        let poll_token = generate_random_token("vrg_poll_", 24)?;
        let entry = PendingAuthEntry {
            request_id: request_id.clone(),
            poll_token: poll_token.clone(),
            port: input.port,
            client_id: input.client_id,
            client_name: input.client_name,
            redirect_uri: input.redirect_uri,
            code_challenge: input.code_challenge,
            requested_scopes: input.requested_scopes,
            state: input.state,
            resource: input.resource,
            created_at: now,
            expires_at: now + PENDING_AUTH_TTL_SECS,
            resolution: PendingAuthResolution::Pending,
        };
        let public_request = entry.to_public();
        {
            let mut inner = self.inner.lock().unwrap();
            inner.pending_auths.retain(|_, item| item.expires_at > now);
            while inner.pending_auths.len() >= MAX_PENDING_AUTHS {
                if let Some(oldest_key) = inner
                    .pending_auths
                    .iter()
                    .min_by_key(|(_, item)| item.created_at)
                    .map(|(key, _)| key.clone())
                {
                    inner.pending_auths.remove(&oldest_key);
                } else {
                    break;
                }
            }
            inner.pending_auths.insert(request_id.clone(), entry);
        }
        if let Some(callback) = &self.on_auth_pending {
            callback(public_request.clone());
        }
        Ok(CreatedPendingAuth {
            request_id,
            poll_token,
            request: public_request,
        })
    }

    pub fn poll_pending_auth(&self, request_id: &str, poll_token: &str) -> PendingAuthPollStatus {
        let now = Self::now_unix();
        let mut inner = self.inner.lock().unwrap();
        inner.pending_auths.retain(|_, item| item.expires_at > now);
        let Some(entry) = inner.pending_auths.get(request_id) else {
            return PendingAuthPollStatus::Expired;
        };
        if !constant_time_eq(&entry.poll_token, poll_token) {
            return PendingAuthPollStatus::Forbidden;
        }
        match &entry.resolution {
            PendingAuthResolution::Pending => PendingAuthPollStatus::Pending,
            PendingAuthResolution::Approved { redirect_url } => PendingAuthPollStatus::Approved {
                redirect_url: redirect_url.clone(),
            },
            PendingAuthResolution::Denied { redirect_url } => PendingAuthPollStatus::Denied {
                redirect_url: redirect_url.clone(),
            },
        }
    }

    pub fn resolve_auth_request(
        &self,
        request_id: &str,
        approved: bool,
        grant_write: bool,
    ) -> Result<McpSnapshot, AppError> {
        let trimmed = request_id.trim();
        if trimmed.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "request_id must not be empty",
            ));
        }
        let now = Self::now_unix();
        let updated_clients = {
            let mut inner = self.inner.lock().unwrap();
            inner.pending_auths.retain(|_, item| item.expires_at > now);
            let access_mode = inner.store.settings().access_mode;
            let snapshot_entry = inner
                .pending_auths
                .get(trimmed)
                .filter(|entry| matches!(entry.resolution, PendingAuthResolution::Pending))
                .cloned()
                .ok_or_else(|| {
                    AppError::new(
                        ErrorCode::NotFound,
                        "Authorization request not found, expired, or already resolved",
                    )
                })?;
            let mut clients_changed = false;
            let resolution = if approved {
                let granted_scopes = if grant_write && access_mode == McpAccessMode::ReadWrite {
                    vec![MCP_SCOPE_READ.to_owned(), MCP_SCOPE_WRITE.to_owned()]
                } else {
                    vec![MCP_SCOPE_READ.to_owned()]
                };
                clients_changed = inner.store.invalidate_client_tokens_on_reauth(
                    &snapshot_entry.client_id,
                    &granted_scopes,
                )?;
                let code = generate_random_token("vrg_code_", 24)?;
                let bound_resource = snapshot_entry
                    .resource
                    .clone()
                    .unwrap_or_else(|| canonical_resource_uri(snapshot_entry.port));
                let issued = IssuedAuthCode {
                    code: code.clone(),
                    client_id: snapshot_entry.client_id.clone(),
                    client_name: snapshot_entry.client_name.clone(),
                    redirect_uri: snapshot_entry.redirect_uri.clone(),
                    code_challenge: snapshot_entry.code_challenge.clone(),
                    scopes: granted_scopes,
                    resource: Some(bound_resource),
                    expires_at: now + AUTH_CODE_TTL_SECS,
                };
                inner.auth_codes.retain(|_, item| {
                    item.expires_at > now && item.client_id != snapshot_entry.client_id
                });
                if inner.auth_codes.len() >= MAX_AUTH_CODES
                    && let Some(oldest_key) = inner
                        .auth_codes
                        .iter()
                        .min_by_key(|(_, item)| item.expires_at)
                        .map(|(key, _)| key.clone())
                {
                    inner.auth_codes.remove(&oldest_key);
                }
                inner.auth_codes.insert(code.clone(), issued);
                let redirect_url = build_approved_redirect_url(
                    &snapshot_entry.redirect_uri,
                    snapshot_entry.port,
                    &code,
                    snapshot_entry.state.as_deref(),
                )?;
                PendingAuthResolution::Approved { redirect_url }
            } else {
                let redirect_url = build_denied_redirect_url(
                    &snapshot_entry.redirect_uri,
                    snapshot_entry.port,
                    snapshot_entry.state.as_deref(),
                )?;
                PendingAuthResolution::Denied { redirect_url }
            };
            if let Some(entry) = inner.pending_auths.get_mut(trimmed) {
                entry.resolution = resolution;
            }
            clients_changed.then(|| inner.store.grants().to_vec())
        };
        if let Some(clients) = updated_clients {
            self.notify_clients_changed(clients);
        }
        Ok(self.snapshot())
    }

    pub fn consume_auth_code(&self, code: &str) -> Option<IssuedAuthCode> {
        let now = Self::now_unix();
        let mut inner = self.inner.lock().unwrap();
        inner.auth_codes.retain(|_, item| item.expires_at > now);
        inner.auth_codes.remove(code)
    }

    pub fn issue_oauth_tokens(
        &self,
        client_id: String,
        client_name: String,
        scopes: Vec<String>,
        resource: Option<String>,
    ) -> Result<(String, String, i64), AppError> {
        let now = Self::now_unix();
        let access_token = generate_random_token("vrg_at_", 32)?;
        let family_id = generate_random_token("", 16)?;
        let refresh_token = format_refresh_token(&family_id, 1)?;
        let stored = StoredOAuthToken {
            access_token_sha256: sha256_hex(&access_token),
            refresh_token_sha256: sha256_hex(&refresh_token),
            refresh_family_sha256: Some(sha256_hex(&family_id)),
            refresh_generation: 1,
            client_id,
            client_name,
            scopes,
            resource,
            issued_at: now,
            access_expires_at: now + ACCESS_TOKEN_TTL_SECS,
            refresh_expires_at: now + REFRESH_TOKEN_TTL_SECS,
            revoked: false,
        };
        let updated_clients = {
            let mut inner = self.inner.lock().unwrap();
            inner.store.upsert_grant_and_store_token(stored, now)?;
            inner.store.grants().to_vec()
        };
        self.notify_clients_changed(updated_clients);
        Ok((access_token, refresh_token, ACCESS_TOKEN_TTL_SECS))
    }

    pub fn refresh_oauth_tokens(
        &self,
        refresh_token: &str,
        expected_client_id: Option<&str>,
        expected_resource: Option<&str>,
        current_port: u16,
    ) -> Result<(String, String, Vec<String>, i64), &'static str> {
        let now = Self::now_unix();
        let hash = sha256_hex(refresh_token);
        let parsed_family = parse_refresh_token_family(refresh_token);
        let current_resource = canonical_resource_uri(current_port);
        let mut inner = self.inner.lock().unwrap();
        let replayed_client_id = inner
            .store
            .find_consumed_refresh_client(&hash)
            .map(str::to_owned)
            .or_else(|| {
                let (family_id, _) = parsed_family?;
                let family_sha256 = sha256_hex(family_id);
                inner
                    .store
                    .find_mismatched_refresh_family_client(&family_sha256, &hash)
                    .map(str::to_owned)
            });
        if let Some(replayed_client_id) = replayed_client_id {
            inner
                .auth_codes
                .retain(|_, code| code.client_id != replayed_client_id);
            inner
                .pending_auths
                .retain(|_, pending| pending.client_id != replayed_client_id);
            let revoke_result = inner
                .store
                .revoke_grant_on_refresh_replay(&replayed_client_id);
            let updated_clients = inner.store.grants().to_vec();
            drop(inner);
            self.notify_clients_changed(updated_clients);
            revoke_result.map_err(|_| "server_error")?;
            return Err("invalid_grant");
        }
        let existing = inner
            .store
            .find_token_by_refresh_hash(&hash)
            .cloned()
            .ok_or("invalid_grant")?;
        if existing.refresh_expires_at <= now || inner.store.is_client_revoked(&existing.client_id)
        {
            let _ = inner.store.revoke_token_hash(&hash);
            return Err("invalid_grant");
        }
        if let Some(client_id) = expected_client_id
            && client_id != existing.client_id
        {
            return Err("invalid_grant");
        }
        if existing.resource.as_deref() != Some(current_resource.as_str()) {
            return Err("invalid_grant");
        }
        if let Some(resource) = expected_resource
            && resource != current_resource
        {
            return Err("invalid_grant");
        }
        let access_token = generate_random_token("vrg_at_", 32).map_err(|_| "server_error")?;
        let (next_family_id, next_generation) = match parsed_family {
            Some((family_id, generation))
                if existing.refresh_family_sha256.as_deref()
                    == Some(sha256_hex(family_id).as_str()) =>
            {
                (
                    family_id.to_owned(),
                    existing
                        .refresh_generation
                        .max(generation)
                        .saturating_add(1),
                )
            }
            _ => (
                generate_random_token("", 16).map_err(|_| "server_error")?,
                existing.refresh_generation.saturating_add(1).max(1),
            ),
        };
        let next_refresh_token =
            format_refresh_token(&next_family_id, next_generation).map_err(|_| "server_error")?;
        let rotated = StoredOAuthToken {
            access_token_sha256: sha256_hex(&access_token),
            refresh_token_sha256: sha256_hex(&next_refresh_token),
            refresh_family_sha256: Some(sha256_hex(&next_family_id)),
            refresh_generation: next_generation,
            client_id: existing.client_id,
            client_name: existing.client_name,
            scopes: existing.scopes.clone(),
            resource: Some(current_resource),
            issued_at: now,
            access_expires_at: now + ACCESS_TOKEN_TTL_SECS,
            refresh_expires_at: now + REFRESH_TOKEN_TTL_SECS,
            revoked: false,
        };
        inner
            .store
            .rotate_oauth_token(&hash, rotated, now)
            .map_err(|_| "server_error")?;
        let updated_clients = inner.store.grants().to_vec();
        drop(inner);
        self.notify_clients_changed(updated_clients);
        Ok((
            access_token,
            next_refresh_token,
            existing.scopes,
            ACCESS_TOKEN_TTL_SECS,
        ))
    }

    pub fn revoke_token(&self, token: &str) -> Result<bool, AppError> {
        let hash = sha256_hex(token);
        self.inner.lock().unwrap().store.revoke_token_hash(&hash)
    }

    pub fn authenticate_bearer(&self, bearer_token: &str) -> Option<AuthContext> {
        let token = bearer_token.trim();
        if token.is_empty() {
            return None;
        }
        let now = Self::now_unix();
        let hash = sha256_hex(token);
        let mut inner = self.inner.lock().unwrap();
        let settings = inner.store.settings().clone();
        let global_allows_write = settings.access_mode == McpAccessMode::ReadWrite;
        let current_port = inner.bound_port.unwrap_or(settings.port);
        let expected_resource = canonical_resource_uri(current_port);
        let listener_generation = inner.listener_generation;

        if let Some(stored) = inner.store.find_token_by_access_hash(&hash).cloned() {
            if stored.access_expires_at <= now
                || inner.store.is_client_revoked(&stored.client_id)
                || stored.resource.as_deref() != Some(expected_resource.as_str())
            {
                return None;
            }
            let should_touch = inner
                .store
                .grants()
                .iter()
                .find(|grant| grant.client_id == stored.client_id)
                .and_then(|grant| grant.last_used_at)
                .is_none_or(|last| now.saturating_sub(last) >= 30);
            if should_touch {
                let _ = inner.store.touch_client_used(&stored.client_id, now);
            }
            let token_has_write = stored.scopes.iter().any(|scope| scope == MCP_SCOPE_WRITE);
            return Some(AuthContext {
                client_id: Some(stored.client_id),
                client_name: stored.client_name,
                auth_kind: McpAuthKind::OAuth,
                scopes: stored.scopes,
                token_has_write,
                effective_write: token_has_write && global_allows_write,
                global_access_mode: settings.access_mode,
                token_sha256: hash,
                listener_generation,
            });
        }

        if settings.static_token_enabled
            && let Some(static_token) = inner.store.static_token()
            && constant_time_eq(token, static_token)
        {
            let scopes = if global_allows_write {
                vec![MCP_SCOPE_READ.into(), MCP_SCOPE_WRITE.into()]
            } else {
                vec![MCP_SCOPE_READ.into()]
            };
            return Some(AuthContext {
                client_id: None,
                client_name: "Static Bearer Token".into(),
                auth_kind: McpAuthKind::StaticToken,
                scopes,
                token_has_write: true,
                effective_write: global_allows_write,
                global_access_mode: settings.access_mode,
                token_sha256: hash,
                listener_generation,
            });
        }
        None
    }

    pub fn revalidate_write(&self, auth: &AuthContext) -> Result<(), AppError> {
        self.revalidate_scope(auth, MCP_SCOPE_WRITE)
    }

    pub fn revalidate_read(&self, auth: &AuthContext) -> Result<(), AppError> {
        self.revalidate_scope(auth, MCP_SCOPE_READ)
    }

    fn revalidate_scope(&self, auth: &AuthContext, required_scope: &str) -> Result<(), AppError> {
        let now = Self::now_unix();
        let inner = self.inner.lock().unwrap();
        let settings = inner.store.settings();
        if !settings.enabled
            || inner.bound_port.is_none()
            || inner.listener_generation != auth.listener_generation
        {
            return Err(AppError::new(
                ErrorCode::PermissionDenied,
                "MCP server was disabled, stopped, or restarted since this request began",
            ));
        }
        if required_scope == MCP_SCOPE_WRITE && settings.access_mode != McpAccessMode::ReadWrite {
            return Err(AppError::new(
                ErrorCode::PermissionDenied,
                "Verge MCP is currently in read-only mode; enable ReadWrite access in Verge Settings to run write tools.",
            ));
        }
        let expected_resource = canonical_resource_uri(inner.bound_port.unwrap_or(settings.port));
        match auth.auth_kind {
            McpAuthKind::StaticToken => {
                let valid = settings.static_token_enabled
                    && inner.store.static_token().is_some_and(|current| {
                        constant_time_eq(&sha256_hex(current), &auth.token_sha256)
                    });
                if !valid {
                    return Err(AppError::new(
                        ErrorCode::PermissionDenied,
                        "Static Bearer token has been disabled or rotated",
                    ));
                }
            }
            McpAuthKind::OAuth => {
                let Some(stored) = inner.store.find_token_by_access_hash(&auth.token_sha256) else {
                    return Err(AppError::new(
                        ErrorCode::PermissionDenied,
                        "OAuth access token has been revoked or superseded",
                    ));
                };
                if stored.revoked
                    || stored.access_expires_at <= now
                    || inner.store.is_client_revoked(&stored.client_id)
                    || stored.resource.as_deref() != Some(expected_resource.as_str())
                {
                    return Err(AppError::new(
                        ErrorCode::PermissionDenied,
                        "OAuth authorization is no longer valid",
                    ));
                }
                if !stored.scopes.iter().any(|scope| scope == required_scope) {
                    return Err(AppError::new(
                        ErrorCode::PermissionDenied,
                        format!(
                            "Insufficient OAuth scope: {required_scope} is required for this tool."
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn record_audit(
        &self,
        auth: &AuthContext,
        kind: McpCallKind,
        target: impl Into<String>,
        write_action: bool,
        ok: bool,
        summary: impl Into<String>,
    ) -> McpAuditEntry {
        let entry = {
            let mut inner = self.inner.lock().unwrap();
            let id = inner.next_audit_id;
            inner.next_audit_id += 1;
            let entry = McpAuditEntry {
                id,
                timestamp: Self::now_unix(),
                client_name: auth.client_name.clone(),
                auth_kind: auth.auth_kind,
                kind,
                target: target.into(),
                write_action,
                ok,
                summary: summary.into(),
            };
            if inner.audit_log.len() >= MCP_AUDIT_LIMIT {
                inner.audit_log.pop_front();
            }
            inner.audit_log.push_back(entry.clone());
            entry
        };
        if let Some(callback) = &self.on_activity {
            callback(entry.clone());
        }
        entry
    }
}

fn format_refresh_token(family_id: &str, generation: u64) -> Result<String, AppError> {
    let secret = generate_random_token("", 32)?;
    Ok(format!("vrg_rt_{family_id}.{generation}.{secret}"))
}

fn parse_refresh_token_family(token: &str) -> Option<(&str, u64)> {
    let body = token.strip_prefix("vrg_rt_")?;
    let mut parts = body.splitn(3, '.');
    let family_id = parts.next().filter(|value| !value.is_empty())?;
    let generation = parts.next()?.parse::<u64>().ok()?;
    let _secret = parts.next().filter(|value| !value.is_empty())?;
    Some((family_id, generation))
}

fn build_approved_redirect_url(
    redirect_uri: &str,
    port: u16,
    code: &str,
    state: Option<&str>,
) -> Result<String, AppError> {
    let mut location = Url::parse(redirect_uri)
        .map_err(|error| AppError::new(ErrorCode::InvalidInput, error.to_string()))?;
    {
        let mut pairs = location.query_pairs_mut();
        pairs.append_pair("code", code);
        if let Some(st) = state {
            pairs.append_pair("state", st);
        }
        pairs.append_pair("iss", &canonical_issuer_uri(port));
    }
    Ok(location.to_string())
}

fn build_denied_redirect_url(
    redirect_uri: &str,
    port: u16,
    state: Option<&str>,
) -> Result<String, AppError> {
    let mut location = Url::parse(redirect_uri)
        .map_err(|error| AppError::new(ErrorCode::InvalidInput, error.to_string()))?;
    {
        let mut pairs = location.query_pairs_mut();
        pairs.append_pair("error", "access_denied");
        pairs.append_pair("error_description", "User denied authorization");
        if let Some(st) = state {
            pairs.append_pair("state", st);
        }
        pairs.append_pair("iss", &canonical_issuer_uri(port));
    }
    Ok(location.to_string())
}
