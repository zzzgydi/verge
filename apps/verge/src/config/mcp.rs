use std::path::{Path, PathBuf};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};

use super::{atomic_write_private, storage_error};
use crate::domain::{AppError, ErrorCode, McpClientGrant, McpSettings};

const MCP_STORE_VERSION: u32 = 1;
const MCP_STATE_FILE_LIMIT: usize = 2 * 1024 * 1024;
const MCP_STATE_WRITE_LIMIT: usize = 1024 * 1024;
const MAX_REGISTERED_CLIENTS: usize = 128;
pub const MAX_CLIENT_REDIRECT_URIS: usize = 8;
pub const MAX_CLIENT_NAME_CHARS: usize = 128;
pub const MAX_CLIENT_METADATA_BYTES: usize = 8 * 1024;
const MAX_STORED_TOKENS: usize = 512;
const MAX_CONSUMED_REFRESH_HASHES_PER_GRANT: usize = 64;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RegisteredOAuthClient {
    pub client_id: String,
    pub client_name: String,
    pub redirect_uris: Vec<String>,
    pub created_at: i64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct StoredOAuthToken {
    pub access_token_sha256: String,
    pub refresh_token_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_family_sha256: Option<String>,
    #[serde(default)]
    pub refresh_generation: u64,
    pub client_id: String,
    pub client_name: String,
    pub scopes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    pub issued_at: i64,
    pub access_expires_at: i64,
    pub refresh_expires_at: i64,
    #[serde(default)]
    pub revoked: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct ConsumedRefreshRecord {
    client_id: String,
    #[serde(default)]
    refresh_hashes: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct McpStateFile {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    settings: McpSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    static_token: Option<String>,
    #[serde(default)]
    registered_clients: Vec<RegisteredOAuthClient>,
    #[serde(default)]
    grants: Vec<McpClientGrant>,
    #[serde(default)]
    tokens: Vec<StoredOAuthToken>,
    #[serde(default)]
    consumed_refresh_tokens: Vec<ConsumedRefreshRecord>,
}

fn default_version() -> u32 {
    MCP_STORE_VERSION
}

impl Default for McpStateFile {
    fn default() -> Self {
        Self {
            version: MCP_STORE_VERSION,
            settings: McpSettings::default(),
            static_token: None,
            registered_clients: Vec::new(),
            grants: Vec::new(),
            tokens: Vec::new(),
            consumed_refresh_tokens: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct FileMcpStore {
    dir: PathBuf,
    path: PathBuf,
    state: McpStateFile,
}

impl FileMcpStore {
    fn load_state_typed(path: &Path) -> Result<McpStateFile, super::ConfigLoadError> {
        #[derive(Deserialize)]
        struct McpVersionHeader {
            #[serde(default = "default_version")]
            version: u32,
        }
        let Some(bytes) = super::read_bounded_config(path, MCP_STATE_FILE_LIMIT)? else {
            return Ok(McpStateFile::default());
        };
        let header: McpVersionHeader = serde_json::from_slice(&bytes).map_err(|error| {
            super::ConfigLoadError::Incompatible(AppError::new(
                ErrorCode::StorageFailed,
                super::format_serde_json_error("mcp-state.json", &error),
            ))
        })?;
        if header.version != MCP_STORE_VERSION {
            return Err(super::ConfigLoadError::Incompatible(storage_error(
                format!("unsupported mcp state version {}", header.version),
            )));
        }
        let parsed: McpStateFile = serde_json::from_slice(&bytes).map_err(|error| {
            super::ConfigLoadError::Incompatible(AppError::new(
                ErrorCode::StorageFailed,
                super::format_serde_json_error("mcp-state.json", &error),
            ))
        })?;
        parsed
            .settings
            .validate()
            .map_err(super::ConfigLoadError::Incompatible)?;
        Ok(parsed)
    }

    pub fn open(data_directory: impl AsRef<Path>) -> Result<Self, AppError> {
        let paths = super::DataPaths::new(data_directory.as_ref());
        let dir = paths.runtime_dir();
        let path = paths.mcp_state_file();
        let state =
            Self::load_state_typed(&path).map_err(super::ConfigLoadError::into_app_error)?;
        Ok(Self { dir, path, state })
    }

    pub(crate) fn open_with_quarantine(
        data_directory: impl AsRef<Path>,
        quarantine: &mut super::StartupQuarantineSession,
    ) -> Result<Self, AppError> {
        let paths = super::DataPaths::new(data_directory.as_ref());
        let dir = paths.runtime_dir();
        let path = paths.mcp_state_file();
        let state =
            quarantine.load_or_quarantine(&path, Self::load_state_typed, McpStateFile::default)?;
        Ok(Self { dir, path, state })
    }

    pub fn settings(&self) -> &McpSettings {
        &self.state.settings
    }

    pub fn static_token(&self) -> Option<&str> {
        self.state.static_token.as_deref()
    }

    pub fn grants(&self) -> &[McpClientGrant] {
        &self.state.grants
    }

    pub fn registered_client(&self, client_id: &str) -> Option<&RegisteredOAuthClient> {
        self.state
            .registered_clients
            .iter()
            .find(|client| client.client_id == client_id)
    }

    pub fn is_client_revoked(&self, client_id: &str) -> bool {
        self.state
            .grants
            .iter()
            .find(|grant| grant.client_id == client_id)
            .is_some_and(|grant| grant.revoked)
    }

    pub fn find_token_by_access_hash(&self, access_sha256: &str) -> Option<&StoredOAuthToken> {
        self.state
            .tokens
            .iter()
            .find(|token| !token.revoked && token.access_token_sha256 == access_sha256)
    }

    pub fn find_token_by_refresh_hash(&self, refresh_sha256: &str) -> Option<&StoredOAuthToken> {
        self.state
            .tokens
            .iter()
            .find(|token| !token.revoked && token.refresh_token_sha256 == refresh_sha256)
    }

    pub fn find_consumed_refresh_client(&self, refresh_sha256: &str) -> Option<&str> {
        self.state
            .consumed_refresh_tokens
            .iter()
            .find_map(|record| {
                record
                    .refresh_hashes
                    .iter()
                    .any(|hash| hash == refresh_sha256)
                    .then_some(record.client_id.as_str())
            })
    }

    pub fn find_mismatched_refresh_family_client(
        &self,
        family_sha256: &str,
        refresh_sha256: &str,
    ) -> Option<&str> {
        self.state.tokens.iter().find_map(|token| {
            (!token.revoked
                && token.refresh_family_sha256.as_deref() == Some(family_sha256)
                && token.refresh_token_sha256 != refresh_sha256)
                .then_some(token.client_id.as_str())
        })
    }

    pub fn update_settings(&mut self, settings: McpSettings) -> Result<(), AppError> {
        settings.validate()?;
        let mut candidate = self.state.clone();
        candidate.settings = settings;
        if candidate.settings.enabled
            && candidate.settings.static_token_enabled
            && candidate.static_token.is_none()
        {
            candidate.static_token = Some(generate_static_token()?);
        }
        self.commit_candidate(candidate)
    }

    pub fn ensure_static_token(&mut self) -> Result<Option<String>, AppError> {
        if !self.state.settings.static_token_enabled {
            return Ok(self.state.static_token.clone());
        }
        if self.state.static_token.is_none() {
            let mut candidate = self.state.clone();
            candidate.static_token = Some(generate_static_token()?);
            self.commit_candidate(candidate)?;
        }
        Ok(self.state.static_token.clone())
    }

    pub fn rotate_static_token(&mut self) -> Result<String, AppError> {
        let token = generate_static_token()?;
        let mut candidate = self.state.clone();
        candidate.static_token = Some(token.clone());
        self.commit_candidate(candidate)?;
        Ok(token)
    }

    pub fn register_client(&mut self, client: RegisteredOAuthClient) -> Result<(), AppError> {
        validate_registered_client_bounds(&client)?;
        let mut candidate = self.state.clone();
        if let Some(existing) = self
            .state
            .registered_clients
            .iter()
            .position(|entry| entry.client_id == client.client_id)
        {
            candidate.registered_clients[existing] = client;
        } else {
            if candidate.registered_clients.len() >= MAX_REGISTERED_CLIENTS {
                candidate.registered_clients.remove(0);
            }
            candidate.registered_clients.push(client);
        }
        self.commit_candidate(candidate)
    }

    pub fn upsert_grant_and_store_token(
        &mut self,
        token: StoredOAuthToken,
        now: i64,
    ) -> Result<(), AppError> {
        let mut candidate = self.state.clone();
        if let Some(grant) = candidate
            .grants
            .iter_mut()
            .find(|grant| grant.client_id == token.client_id)
        {
            grant.client_name = token.client_name.clone();
            grant.scopes = token.scopes.clone();
            grant.last_used_at = Some(now);
            grant.revoked = false;
        } else {
            candidate.grants.push(McpClientGrant {
                client_id: token.client_id.clone(),
                client_name: token.client_name.clone(),
                scopes: token.scopes.clone(),
                created_at: now,
                last_used_at: Some(now),
                revoked: false,
            });
        }
        // Re-authorizing the same client invalidates any previously issued tokens so the
        // effective authorization matches the latest approved scopes (e.g. scope downgrade).
        candidate
            .tokens
            .retain(|existing| existing.client_id != token.client_id);
        candidate
            .consumed_refresh_tokens
            .retain(|record| record.client_id != token.client_id);
        prune_tokens_in(&mut candidate, now);
        candidate.tokens.push(token);
        self.commit_candidate(candidate)
    }

    pub fn rotate_oauth_token(
        &mut self,
        old_refresh_sha256: &str,
        new_token: StoredOAuthToken,
        now: i64,
    ) -> Result<(), AppError> {
        let mut candidate = self.state.clone();
        candidate
            .tokens
            .retain(|entry| entry.refresh_token_sha256 != old_refresh_sha256);
        if let Some(grant) = candidate
            .grants
            .iter_mut()
            .find(|grant| grant.client_id == new_token.client_id)
        {
            grant.last_used_at = Some(now);
        }
        if let Some(record) = candidate
            .consumed_refresh_tokens
            .iter_mut()
            .find(|record| record.client_id == new_token.client_id)
        {
            if !record
                .refresh_hashes
                .iter()
                .any(|h| h == old_refresh_sha256)
            {
                if record.refresh_hashes.len() >= MAX_CONSUMED_REFRESH_HASHES_PER_GRANT {
                    record.refresh_hashes.remove(0);
                }
                record.refresh_hashes.push(old_refresh_sha256.to_owned());
            }
        } else {
            candidate
                .consumed_refresh_tokens
                .push(ConsumedRefreshRecord {
                    client_id: new_token.client_id.clone(),
                    refresh_hashes: vec![old_refresh_sha256.to_owned()],
                });
        }
        prune_tokens_in(&mut candidate, now);
        candidate.tokens.push(new_token);
        self.commit_candidate(candidate)
    }

    pub fn invalidate_client_tokens_on_reauth(
        &mut self,
        client_id: &str,
        next_scopes: &[String],
    ) -> Result<bool, AppError> {
        let mut candidate = self.state.clone();
        let before_tokens = candidate.tokens.len();
        candidate
            .tokens
            .retain(|existing| existing.client_id != client_id);
        let before_consumed = candidate.consumed_refresh_tokens.len();
        candidate
            .consumed_refresh_tokens
            .retain(|record| record.client_id != client_id);
        let mut grant_changed = false;
        if let Some(grant) = candidate
            .grants
            .iter_mut()
            .find(|grant| grant.client_id == client_id && !grant.revoked)
            && grant.scopes != next_scopes
        {
            grant.scopes = next_scopes.to_vec();
            grant_changed = true;
        }
        let changed = candidate.tokens.len() != before_tokens
            || candidate.consumed_refresh_tokens.len() != before_consumed
            || grant_changed;
        if changed {
            self.commit_candidate(candidate)?;
        }
        Ok(changed)
    }

    pub fn revoke_grant_on_refresh_replay(&mut self, client_id: &str) -> Result<(), AppError> {
        let mut candidate = self.state.clone();
        for grant in &mut candidate.grants {
            if grant.client_id == client_id {
                grant.revoked = true;
            }
        }
        candidate
            .tokens
            .retain(|token| token.client_id != client_id);
        if let Err(error) = self.commit_candidate(candidate.clone()) {
            self.state = candidate;
            return Err(error);
        }
        Ok(())
    }

    pub fn touch_client_used(&mut self, client_id: &str, now: i64) -> Result<(), AppError> {
        let needs_update = self
            .state
            .grants
            .iter()
            .find(|grant| grant.client_id == client_id)
            .is_some_and(|grant| grant.last_used_at != Some(now));
        if !needs_update {
            return Ok(());
        }
        let mut candidate = self.state.clone();
        if let Some(grant) = candidate
            .grants
            .iter_mut()
            .find(|grant| grant.client_id == client_id)
        {
            grant.last_used_at = Some(now);
        }
        self.commit_candidate(candidate)
    }

    pub fn revoke_client(&mut self, client_id: &str) -> Result<bool, AppError> {
        let mut candidate = self.state.clone();
        let mut found = false;
        for grant in &mut candidate.grants {
            if grant.client_id == client_id {
                grant.revoked = true;
                found = true;
            }
        }
        let before = candidate.tokens.len();
        candidate
            .tokens
            .retain(|token| token.client_id != client_id);
        if candidate.tokens.len() != before {
            found = true;
        }
        candidate
            .consumed_refresh_tokens
            .retain(|record| record.client_id != client_id);
        if found {
            self.commit_candidate(candidate)?;
        }
        Ok(found)
    }

    pub fn revoke_token_hash(&mut self, token_sha256: &str) -> Result<bool, AppError> {
        let mut candidate = self.state.clone();
        let before = candidate.tokens.len();
        candidate.tokens.retain(|token| {
            token.access_token_sha256 != token_sha256 && token.refresh_token_sha256 != token_sha256
        });
        let changed = candidate.tokens.len() != before;
        if changed {
            self.commit_candidate(candidate)?;
        }
        Ok(changed)
    }

    fn commit_candidate(&mut self, candidate: McpStateFile) -> Result<(), AppError> {
        let bytes = serde_json::to_vec_pretty(&candidate)
            .map_err(|error| AppError::new(ErrorCode::StorageFailed, error.to_string()))?;
        if bytes.len() > MCP_STATE_WRITE_LIMIT {
            return Err(AppError::new(
                ErrorCode::StorageFailed,
                format!(
                    "MCP state exceeds maximum allowed size of {} bytes",
                    MCP_STATE_WRITE_LIMIT
                ),
            ));
        }
        super::DataPaths::ensure_private_dir(&self.dir).map_err(storage_error)?;
        atomic_write_private(&self.path, &bytes).map_err(storage_error)?;
        self.state = candidate;
        Ok(())
    }
}

fn prune_tokens_in(state: &mut McpStateFile, now: i64) {
    state
        .tokens
        .retain(|token| !token.revoked && token.refresh_expires_at > now);
    if state.tokens.len() >= MAX_STORED_TOKENS {
        let drop_count = state.tokens.len() + 1 - MAX_STORED_TOKENS;
        state.tokens.drain(0..drop_count);
    }
}

pub fn validate_registered_client_bounds(client: &RegisteredOAuthClient) -> Result<(), AppError> {
    if client.client_name.chars().count() > MAX_CLIENT_NAME_CHARS {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("client_name exceeds {MAX_CLIENT_NAME_CHARS} characters"),
        ));
    }
    if client.redirect_uris.is_empty() || client.redirect_uris.len() > MAX_CLIENT_REDIRECT_URIS {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("redirect_uris must contain between 1 and {MAX_CLIENT_REDIRECT_URIS} URIs"),
        ));
    }
    let encoded = serde_json::to_vec(client)
        .map_err(|error| AppError::new(ErrorCode::InvalidInput, error.to_string()))?;
    if encoded.len() > MAX_CLIENT_METADATA_BYTES {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("client metadata exceeds {MAX_CLIENT_METADATA_BYTES} byte limit"),
        ));
    }
    Ok(())
}

pub fn generate_static_token() -> Result<String, AppError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|error| AppError::new(ErrorCode::PlatformFailed, error.to_string()))?;
    Ok(format!("vrg_{}", URL_SAFE_NO_PAD.encode(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn state_file_enforces_one_mib_write_cap_without_mutating_memory() {
        let dir = std::env::temp_dir().join(format!(
            "verge-mcp-size-cap-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let mut store = FileMcpStore::open(&dir).unwrap();
        // Fill 128 clients near the 8 KiB per-client cap (~960 KiB) plus tokens until > 1 MiB.
        let pad = "a".repeat(3700);
        for idx in 0..MAX_REGISTERED_CLIENTS {
            let client = RegisteredOAuthClient {
                client_id: format!("vrg_cli_{idx:03}"),
                client_name: format!("Client {idx}"),
                redirect_uris: vec![
                    format!("http://127.0.0.1:41000/{pad}"),
                    format!("http://127.0.0.1:41001/{pad}"),
                ],
                created_at: 1_700_000_000 + idx as i64,
            };
            store.register_client(client).unwrap();
        }
        let mut hit_limit = false;
        for idx in 0..MAX_STORED_TOKENS {
            let before_grants = store.grants().len();
            let res = store.upsert_grant_and_store_token(
                StoredOAuthToken {
                    access_token_sha256: format!("{idx:064x}"),
                    refresh_token_sha256: format!("{:064x}", idx + 10_000),
                    refresh_family_sha256: None,
                    refresh_generation: 0,
                    client_id: format!("grant_client_{idx:04}"),
                    client_name: format!("Grant Client {idx:04}"),
                    scopes: vec!["verge:read".into()],
                    resource: Some("http://127.0.0.1:31415/mcp".into()),
                    issued_at: 1_700_000_000,
                    access_expires_at: 1_900_000_000,
                    refresh_expires_at: 1_900_000_000,
                    revoked: false,
                },
                1_700_000_000,
            );
            if let Err(err) = res {
                assert_eq!(err.code, ErrorCode::StorageFailed);
                assert_eq!(
                    store.grants().len(),
                    before_grants,
                    "rejected oversized state must not mutate in-memory grants"
                );
                hit_limit = true;
                break;
            }
        }
        assert!(hit_limit, "expected 1 MiB write limit to trigger");
        // Store on disk must remain readable and strictly below 1 MiB write cap (and 2 MiB read cap).
        let state_path = crate::config::DataPaths::new(&dir).mcp_state_file();
        assert_eq!(state_path, dir.join("runtime/mcp-state.json"));
        let meta = fs::metadata(&state_path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        }
        let disk_len = meta.len() as usize;
        assert!(disk_len <= MCP_STATE_WRITE_LIMIT);
        assert!(FileMcpStore::open(&dir).is_ok());
        let _ = fs::remove_dir_all(dir);
    }
}
