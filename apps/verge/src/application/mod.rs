#[cfg(test)]
use crate::domain::ProxyGroup;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fmt, fs,
    io::{Cursor, Read},
    net::SocketAddr,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use crate::config::{FileProfileStore, ProfileUpdateJob, UpdateScheduler};
use crate::domain::{
    AppCommand, AppCommandOutput, AppCommandResult, AppError, CommandActor, CommandContext,
    CommandRisk, ConnectionSnapshot, ErrorCode, NetworkSettings, Profile, ProfileId, ProviderKind,
    ProviderSummary, ProxySnapshot, RealtimeEvent, RealtimeTopic, RuleEntry, RunMode,
    RuntimeCommand, RuntimeCommandOutput, RuntimeCommandResult, SubscriptionUsage,
    SystemProxyCommand, SystemProxyCommandResult, SystemProxyState,
};
use crate::mihomo::{
    ControllerTransport, CoreSupervisor, MihomoClient, RealtimeOptions, RealtimeSubscription,
    SidecarTarget, install_verified_artifact,
};
use crate::platform::SystemProxyPlatform;

pub mod app_update;
pub mod geodata;
#[cfg(target_os = "macos")]
pub(crate) mod mac_trial;
mod network;
#[cfg(any(windows, target_os = "linux"))]
pub mod portable_update;
#[cfg(test)]
mod shutdown_tests;
pub mod signed_update;

#[derive(Clone, Copy, Debug, Default)]
pub struct CommandPolicy;

impl CommandPolicy {
    pub fn authorize(&self, context: CommandContext, risk: CommandRisk) -> Result<(), AppError> {
        let implicitly_allowed = match context.actor {
            CommandActor::UserInterface | CommandActor::Tray => {
                !matches!(risk, CommandRisk::Destructive)
            }
            CommandActor::Agent => matches!(risk, CommandRisk::ReadOnly),
            CommandActor::Scheduler => {
                matches!(risk, CommandRisk::ReadOnly | CommandRisk::LowRiskWrite)
            }
        };
        if implicitly_allowed
            || context
                .approval
                .is_some_and(|approval| risk_allowed(approval.max_risk, risk))
        {
            return Ok(());
        }
        Err(AppError::new(
            ErrorCode::PermissionDenied,
            format!(
                "{:?} command requires an explicit approval for {:?}",
                context.actor, risk
            ),
        ))
    }
}

fn risk_allowed(granted: CommandRisk, requested: CommandRisk) -> bool {
    let rank = |risk| match risk {
        CommandRisk::ReadOnly => 0,
        CommandRisk::LowRiskWrite => 1,
        CommandRisk::PrivilegedWrite => 2,
        CommandRisk::Destructive => 3,
    };
    rank(granted) >= rank(requested)
}

#[derive(Default)]
pub struct CommandBus {
    policy: CommandPolicy,
    failed_operations: HashSet<u64>,
}

impl CommandBus {
    pub fn authorize(
        &self,
        operation_id: u64,
        context: CommandContext,
        risk: CommandRisk,
    ) -> Result<(), AppError> {
        if self.failed_operations.contains(&operation_id) {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "operation aborted because an earlier command failed",
            ));
        }
        self.policy.authorize(context, risk)
    }

    pub fn complete(
        &mut self,
        operation_id: u64,
        risk: CommandRisk,
        succeeded: bool,
        last_in_operation: bool,
    ) {
        if !succeeded && !matches!(risk, CommandRisk::ReadOnly) {
            self.failed_operations.insert(operation_id);
        }
        if last_in_operation {
            self.failed_operations.remove(&operation_id);
        }
    }
}

#[cfg(test)]
mod command_bus_tests {
    use super::*;
    use crate::domain::{CommandApproval, CommandContext};

    #[test]
    fn destructive_commands_require_explicit_user_approval() {
        let policy = CommandPolicy;
        let context = CommandContext {
            actor: CommandActor::UserInterface,
            approval: None,
        };
        assert_eq!(
            policy
                .authorize(context, CommandRisk::Destructive)
                .unwrap_err()
                .code,
            ErrorCode::PermissionDenied
        );
        policy
            .authorize(
                CommandContext {
                    approval: Some(CommandApproval {
                        max_risk: CommandRisk::Destructive,
                    }),
                    ..context
                },
                CommandRisk::Destructive,
            )
            .unwrap();
    }

    #[test]
    fn agent_writes_require_a_grant_and_failed_batches_short_circuit() {
        let mut bus = CommandBus::default();
        let agent = CommandContext {
            actor: CommandActor::Agent,
            approval: None,
        };
        assert_eq!(
            bus.authorize(7, agent, CommandRisk::LowRiskWrite)
                .unwrap_err()
                .code,
            ErrorCode::PermissionDenied
        );
        bus.complete(7, CommandRisk::LowRiskWrite, false, false);
        assert_eq!(
            bus.authorize(7, agent, CommandRisk::ReadOnly)
                .unwrap_err()
                .code,
            ErrorCode::Conflict
        );
        bus.complete(7, CommandRisk::ReadOnly, false, true);
        bus.authorize(7, agent, CommandRisk::ReadOnly).unwrap();
    }
}

pub trait SystemProxyControl {
    fn recovery_pending(&self) -> bool;
    fn state(&mut self) -> Result<SystemProxyState, AppError>;
    fn disable(&mut self) -> Result<SystemProxyState, AppError>;
    fn recover_pending(&mut self) -> Result<SystemProxyState, AppError>;
    fn recover_owned(&mut self) -> Result<SystemProxyState, AppError> {
        self.recover_pending()
    }
    fn recover_stale_on_startup(&mut self) -> Result<SystemProxyState, AppError> {
        self.recover_pending()
    }
}

pub struct PlatformSystemProxy<P> {
    platform: P,
    services: Vec<String>,
}

impl<P: SystemProxyPlatform> PlatformSystemProxy<P> {
    pub fn new(platform: P, services: Vec<String>) -> Result<Self, AppError> {
        if services.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "at least one system proxy service is required",
            ));
        }
        Ok(Self { platform, services })
    }

    pub fn configure(
        &mut self,
        target: &crate::domain::SystemProxyTarget,
    ) -> Result<SystemProxyState, AppError> {
        self.platform.configure(&self.services, target)
    }
    pub fn restore_snapshot(&mut self, state: &SystemProxyState) -> Result<(), AppError> {
        self.platform.restore_snapshot(state)
    }

    pub fn configure_with_snapshot(
        &mut self,
        target: &crate::domain::SystemProxyTarget,
    ) -> Result<(SystemProxyState, SystemProxyState), AppError> {
        self.platform
            .configure_with_snapshot(&self.services, target)
    }

    pub fn managed_services(&self) -> &[String] {
        &self.services
    }

    pub fn set_managed_services(&mut self, services: Vec<String>) {
        if !services.is_empty() {
            self.services = services;
        }
    }
}

impl<P: SystemProxyPlatform> SystemProxyControl for PlatformSystemProxy<P> {
    fn recovery_pending(&self) -> bool {
        self.platform.recovery_pending()
    }

    fn state(&mut self) -> Result<SystemProxyState, AppError> {
        self.platform.state(&self.services)
    }

    fn disable(&mut self) -> Result<SystemProxyState, AppError> {
        self.platform.disable(&self.services)
    }

    fn recover_pending(&mut self) -> Result<SystemProxyState, AppError> {
        self.platform.recover_pending()
    }

    fn recover_owned(&mut self) -> Result<SystemProxyState, AppError> {
        self.platform.recover_owned()
    }

    fn recover_stale_on_startup(&mut self) -> Result<SystemProxyState, AppError> {
        self.platform.recover_stale_on_startup()
    }
}

pub struct SystemProxyCommandHandler<'a, C> {
    proxy: &'a mut C,
}

impl<'a, C: SystemProxyControl> SystemProxyCommandHandler<'a, C> {
    pub fn new(proxy: &'a mut C) -> Self {
        Self { proxy }
    }

    pub fn execute(
        &mut self,
        command: SystemProxyCommand,
    ) -> Result<SystemProxyCommandResult, AppError> {
        let (state, summary) = match command {
            SystemProxyCommand::GetState => (self.proxy.state()?, "System proxy state loaded"),
            SystemProxyCommand::SetEnabled { .. } => {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "configured system proxy must be applied by the daemon",
                ));
            }
            SystemProxyCommand::RecoverPending => (
                self.proxy.recover_pending()?,
                "Pending system proxy recovery applied",
            ),
        };
        Ok(SystemProxyCommandResult {
            state,
            summary: summary.into(),
        })
    }
}

pub trait RuntimeControl {
    fn version(&mut self) -> Result<String, AppError>;
    fn mode(&mut self) -> Result<RunMode, AppError>;
    fn set_mode(&mut self, mode: RunMode) -> Result<(), AppError>;
    fn proxy_groups(&mut self) -> Result<ProxySnapshot, AppError>;
    fn rules(&mut self) -> Result<Vec<RuleEntry>, AppError>;
    fn providers(&mut self) -> Result<Vec<ProviderSummary>, AppError>;
    fn proxy_provider_nodes(&mut self) -> Result<Vec<crate::domain::LiveProviderNode>, AppError>;
    fn update_provider(&mut self, kind: ProviderKind, name: &str) -> Result<(), AppError>;
    fn connections(&mut self) -> Result<ConnectionSnapshot, AppError>;
    fn network_settings(&mut self) -> Result<NetworkSettings, AppError>;
    fn set_network_settings(&mut self, settings: &NetworkSettings) -> Result<(), AppError>;
    fn select_proxy(&mut self, group: &str, proxy: &str) -> Result<(), AppError>;
    fn delay(&mut self, proxy: &str, url: &str, timeout_ms: u32) -> Result<u32, AppError>;
    fn delay_with_provider(
        &mut self,
        provider: Option<&str>,
        proxy: &str,
        url: &str,
        timeout_ms: u32,
    ) -> Result<u32, AppError> {
        match provider {
            Some(provider) => self.provider_proxy_delay(provider, proxy, url, timeout_ms),
            None => self.delay(proxy, url, timeout_ms),
        }
    }
    fn provider_proxy_delay(
        &mut self,
        provider: &str,
        proxy: &str,
        url: &str,
        timeout_ms: u32,
    ) -> Result<u32, AppError>;
    fn close_connection(&mut self, id: &str) -> Result<(), AppError>;
    fn close_all_connections(&mut self) -> Result<(), AppError>;
    fn start_realtime(&mut self, topics: &[RealtimeTopic]) -> Result<(), AppError>;
    fn stop_realtime(&mut self);
    fn drain_realtime(&mut self) -> Vec<RealtimeEvent>;
}

pub struct MihomoRuntime<T> {
    client: MihomoClient<T>,
    controller: crate::mihomo::ControllerEndpoint,
    secret: String,
    realtime_options: RealtimeOptions,
    subscriptions: HashMap<RealtimeTopic, RealtimeSubscription>,
    sensitive_values: Vec<String>,
}

impl<T> MihomoRuntime<T> {
    fn stop_subscriptions(&mut self) {
        // Signal every worker before joining: otherwise idle read timeouts add up.
        for subscription in self.subscriptions.values() {
            subscription.cancel();
        }
        for (_, mut subscription) in self.subscriptions.drain() {
            subscription.stop();
        }
    }
}

impl<T: ControllerTransport> MihomoRuntime<T> {
    pub fn new(
        client: MihomoClient<T>,
        controller: SocketAddr,
        secret: impl Into<String>,
        realtime_options: RealtimeOptions,
    ) -> Result<Self, AppError> {
        if !controller.ip().is_loopback() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Mihomo runtime controller must use a loopback address",
            ));
        }
        let secret = secret.into();
        if secret.is_empty() || secret.chars().any(char::is_control) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Mihomo runtime secret is empty or contains control characters",
            ));
        }
        Ok(Self {
            client,
            controller: controller.into(),
            secret,
            realtime_options,
            subscriptions: HashMap::new(),
            sensitive_values: std::env::var("HOME")
                .or_else(|_| std::env::var("USERPROFILE"))
                .into_iter()
                .collect(),
        })
    }

    #[cfg(unix)]
    pub fn set_internal_socket(&mut self, path: PathBuf) {
        self.controller = crate::mihomo::ControllerEndpoint::Unix(path);
    }

    pub(crate) fn verify_tun(&mut self, device: &str) -> Result<(), AppError> {
        self.client.verify_tun(device)
    }

    pub fn set_sensitive_values(&mut self, values: impl IntoIterator<Item = String>) {
        self.sensitive_values = std::env::var("HOME")
            .or_else(|_| std::env::var("USERPROFILE"))
            .into_iter()
            .chain(values)
            .filter(|value| !value.is_empty())
            .collect();
        self.sensitive_values
            .sort_by_key(|value| std::cmp::Reverse(value.len()));
        self.sensitive_values.dedup();
    }
}

impl<T: ControllerTransport> RuntimeControl for MihomoRuntime<T> {
    fn version(&mut self) -> Result<String, AppError> {
        self.client.version()
    }

    fn mode(&mut self) -> Result<RunMode, AppError> {
        self.client.mode()
    }

    fn set_mode(&mut self, mode: RunMode) -> Result<(), AppError> {
        self.client.set_mode(mode)
    }

    fn proxy_groups(&mut self) -> Result<ProxySnapshot, AppError> {
        self.client.proxy_groups()
    }

    fn rules(&mut self) -> Result<Vec<RuleEntry>, AppError> {
        self.client.rules()
    }

    fn providers(&mut self) -> Result<Vec<ProviderSummary>, AppError> {
        self.client.providers()
    }

    fn proxy_provider_nodes(&mut self) -> Result<Vec<crate::domain::LiveProviderNode>, AppError> {
        self.client.proxy_provider_nodes()
    }

    fn update_provider(&mut self, kind: ProviderKind, name: &str) -> Result<(), AppError> {
        self.client.update_provider(kind, name)
    }

    fn connections(&mut self) -> Result<ConnectionSnapshot, AppError> {
        self.client.connections()
    }

    fn network_settings(&mut self) -> Result<NetworkSettings, AppError> {
        self.client.network_settings()
    }

    fn set_network_settings(&mut self, settings: &NetworkSettings) -> Result<(), AppError> {
        self.client.set_network_settings(settings)
    }

    fn select_proxy(&mut self, group: &str, proxy: &str) -> Result<(), AppError> {
        self.client.select_proxy(group, proxy)
    }

    fn delay(&mut self, proxy: &str, url: &str, timeout_ms: u32) -> Result<u32, AppError> {
        self.client.delay(proxy, url, timeout_ms)
    }

    fn provider_proxy_delay(
        &mut self,
        provider: &str,
        proxy: &str,
        url: &str,
        timeout_ms: u32,
    ) -> Result<u32, AppError> {
        self.client
            .provider_proxy_delay(provider, proxy, url, timeout_ms)
    }

    fn close_connection(&mut self, id: &str) -> Result<(), AppError> {
        self.client.close_connection(id)
    }
    fn close_all_connections(&mut self) -> Result<(), AppError> {
        self.client.close_all_connections()
    }

    fn start_realtime(&mut self, topics: &[RealtimeTopic]) -> Result<(), AppError> {
        let mut started = Vec::new();
        for topic in topics.iter().copied() {
            if self.subscriptions.contains_key(&topic) {
                continue;
            }
            match RealtimeSubscription::spawn(
                self.controller.clone(),
                &self.secret,
                topic,
                self.realtime_options.clone(),
            ) {
                Ok(subscription) => {
                    self.subscriptions.insert(topic, subscription);
                    started.push(topic);
                }
                Err(error) => {
                    for topic in started {
                        if let Some(mut subscription) = self.subscriptions.remove(&topic) {
                            subscription.stop();
                        }
                    }
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    fn stop_realtime(&mut self) {
        self.stop_subscriptions();
    }

    fn drain_realtime(&mut self) -> Vec<RealtimeEvent> {
        self.subscriptions
            .values()
            .flat_map(RealtimeSubscription::drain)
            .map(|event| redact_realtime_event(event, &self.secret, &self.sensitive_values))
            .collect()
    }
}

pub fn redact_sensitive_text<'a>(
    text: &'a str,
    secret: &str,
    sensitive_values: &[&str],
) -> std::borrow::Cow<'a, str> {
    if text.contains("login.tailscale.com/a/") || text.contains("tskey-") {
        return std::borrow::Cow::Owned("[REDACTED TAILSCALE CREDENTIAL]".into());
    }
    let mut out: std::borrow::Cow<'a, str> = std::borrow::Cow::Borrowed(text);
    if !secret.is_empty() && out.contains(secret) {
        out = std::borrow::Cow::Owned(out.replace(secret, "[REDACTED_SECRET]"));
    }
    for &value in sensitive_values {
        if !value.is_empty() && out.contains(value) {
            out = std::borrow::Cow::Owned(out.replace(value, "[REDACTED]"));
        }
    }
    for marker in ["Authorization: Bearer ", "Proxy-Authorization: "] {
        if !out.contains(marker) {
            continue;
        }
        let mut redacted = out.into_owned();
        let mut search_from = 0;
        while let Some(relative) = redacted
            .get(search_from..)
            .and_then(|rest| rest.find(marker))
        {
            let value_start = search_from + relative + marker.len();
            let value_end = redacted[value_start..]
                .find(char::is_whitespace)
                .map_or(redacted.len(), |offset| value_start + offset);
            redacted.replace_range(value_start..value_end, "[REDACTED]");
            search_from = value_start + "[REDACTED]".len();
        }
        out = std::borrow::Cow::Owned(redacted);
    }
    if out.contains("://")
        && let Some(redacted_urls) = redact_sensitive_urls(&out)
    {
        out = std::borrow::Cow::Owned(redacted_urls);
    }
    out
}

fn is_sensitive_url_query_key(key: &str) -> bool {
    let compact: String = key
        .bytes()
        .filter(|byte| !matches!(byte, b'-' | b'_' | b' '))
        .map(|byte| byte.to_ascii_lowercase() as char)
        .collect();
    compact.ends_with("token")
        || compact.ends_with("secret")
        || compact.ends_with("password")
        || compact.ends_with("passwd")
        || compact.ends_with("key")
        || matches!(
            compact.as_str(),
            "pass"
                | "pwd"
                | "auth"
                | "authorization"
                | "uuid"
                | "sig"
                | "signature"
                | "credential"
                | "credentials"
                | "session"
                | "cookie"
                | "jwt"
                | "bearer"
                | "sub"
        )
}

fn redact_single_url(url: &str) -> Option<String> {
    let scheme_end = url.find("://")?;
    let after_scheme = scheme_end + 3;
    let rest = &url[after_scheme..];
    let authority_len = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_len];
    let mut changed = false;
    let mut rebuilt = String::with_capacity(url.len());
    rebuilt.push_str(&url[..after_scheme]);
    if let Some(at_pos) = authority.rfind('@') {
        let userinfo = &authority[..at_pos];
        if !userinfo.is_empty() && userinfo != "[REDACTED]" {
            rebuilt.push_str("[REDACTED]");
            rebuilt.push_str(&authority[at_pos..]);
            changed = true;
        } else {
            rebuilt.push_str(authority);
        }
    } else {
        rebuilt.push_str(authority);
    }
    let tail = &rest[authority_len..];
    if let Some(q_pos) = tail.find('?') {
        rebuilt.push_str(&tail[..=q_pos]);
        let after_q = &tail[q_pos + 1..];
        let (query, fragment) = match after_q.find('#') {
            Some(hash_pos) => (&after_q[..hash_pos], &after_q[hash_pos..]),
            None => (after_q, ""),
        };
        for (index, part) in query.split('&').enumerate() {
            if index > 0 {
                rebuilt.push('&');
            }
            if let Some((key, value)) = part.split_once('=') {
                if !value.is_empty() && value != "[REDACTED]" && is_sensitive_url_query_key(key) {
                    rebuilt.push_str(key);
                    rebuilt.push_str("=[REDACTED]");
                    changed = true;
                } else {
                    rebuilt.push_str(part);
                }
            } else {
                rebuilt.push_str(part);
            }
        }
        rebuilt.push_str(fragment);
    } else {
        rebuilt.push_str(tail);
    }
    changed.then_some(rebuilt)
}

fn redact_sensitive_urls(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut result = String::new();
    let mut last_copied = 0;
    let mut search_from = 0;
    let mut any_changed = false;
    while let Some(rel) = text.get(search_from..).and_then(|rest| rest.find("://")) {
        let sep = search_from + rel;
        let mut scheme_start = sep;
        while scheme_start > 0 {
            let b = bytes[scheme_start - 1];
            if b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.') {
                scheme_start -= 1;
            } else {
                break;
            }
        }
        let valid_scheme = scheme_start < sep && bytes[scheme_start].is_ascii_alphabetic();
        if !valid_scheme {
            search_from = sep + 3;
            continue;
        }
        let after_sep = sep + 3;
        let url_end = text[after_sep..]
            .find(|ch: char| {
                ch.is_whitespace()
                    || matches!(
                        ch,
                        '"' | '\'' | '`' | ')' | ']' | '}' | '>' | '<' | ',' | ';'
                    )
            })
            .map_or(text.len(), |offset| after_sep + offset);
        let candidate = &text[scheme_start..url_end];
        if let Some(redacted) = redact_single_url(candidate) {
            if !any_changed {
                result.reserve(text.len());
                any_changed = true;
            }
            result.push_str(&text[last_copied..scheme_start]);
            result.push_str(&redacted);
            last_copied = url_end;
        }
        search_from = url_end;
    }
    if any_changed {
        result.push_str(&text[last_copied..]);
        Some(result)
    } else {
        None
    }
}

fn redact_realtime_event(
    event: RealtimeEvent,
    secret: &str,
    sensitive_values: &[String],
) -> RealtimeEvent {
    let RealtimeEvent::Log(mut log) = event else {
        return event;
    };
    let refs: Vec<&str> = sensitive_values.iter().map(String::as_str).collect();
    if let std::borrow::Cow::Owned(redacted) = redact_sensitive_text(&log.payload, secret, &refs) {
        log.payload = redacted;
    }
    RealtimeEvent::Log(log)
}

impl<T> Drop for MihomoRuntime<T> {
    fn drop(&mut self) {
        self.stop_subscriptions();
    }
}

pub struct RuntimeCommandHandler<'a, C> {
    runtime: &'a mut C,
}

impl<'a, C: RuntimeControl> RuntimeCommandHandler<'a, C> {
    pub fn new(runtime: &'a mut C) -> Self {
        Self { runtime }
    }

    pub fn execute(&mut self, command: RuntimeCommand) -> Result<RuntimeCommandResult, AppError> {
        let (output, summary) = match command {
            RuntimeCommand::GetVersion => (
                RuntimeCommandOutput::Version(self.runtime.version()?),
                "Core version loaded",
            ),
            RuntimeCommand::GetMode => (
                RuntimeCommandOutput::Mode(self.runtime.mode()?),
                "Current mode loaded",
            ),
            RuntimeCommand::SetMode { mode } => {
                self.runtime.set_mode(mode)?;
                (RuntimeCommandOutput::Mode(mode), "Mode changed")
            }
            RuntimeCommand::ListProxyGroups => (
                RuntimeCommandOutput::ProxyGroups(self.runtime.proxy_groups()?),
                "Proxy groups loaded",
            ),
            RuntimeCommand::ListRules => (
                RuntimeCommandOutput::Rules(self.runtime.rules()?),
                "Rules loaded",
            ),
            RuntimeCommand::ListProviders => (
                RuntimeCommandOutput::Providers(self.runtime.providers()?),
                "Providers loaded",
            ),
            RuntimeCommand::UpdateProvider { kind, name } => {
                self.runtime.update_provider(kind, &name)?;
                (RuntimeCommandOutput::None, "Provider updated")
            }
            RuntimeCommand::ListConnections => (
                RuntimeCommandOutput::Connections(self.runtime.connections()?),
                "Connections loaded",
            ),
            RuntimeCommand::GetNetworkSettings => (
                RuntimeCommandOutput::NetworkSettings(self.runtime.network_settings()?),
                "Network settings loaded",
            ),
            RuntimeCommand::SetNetworkSettings { settings } => {
                self.runtime.set_network_settings(&settings)?;
                (
                    RuntimeCommandOutput::NetworkSettings(settings),
                    "Network settings changed",
                )
            }
            RuntimeCommand::SelectProxy { group, proxy } => {
                self.runtime.select_proxy(&group, &proxy)?;
                (RuntimeCommandOutput::None, "Proxy selected")
            }
            RuntimeCommand::TestProxyDelay {
                provider,
                proxy,
                url,
                timeout_ms,
            } => (
                RuntimeCommandOutput::Delay(self.runtime.delay_with_provider(
                    provider.as_deref(),
                    &proxy,
                    &url,
                    timeout_ms,
                )?),
                "Proxy delay tested",
            ),
            RuntimeCommand::CloseAllConnections => {
                self.runtime.close_all_connections()?;
                (RuntimeCommandOutput::None, "All connections closed")
            }
            RuntimeCommand::CloseConnection { id } => {
                self.runtime.close_connection(&id)?;
                (RuntimeCommandOutput::None, "Connection closed")
            }
            RuntimeCommand::StartRealtime { topics } => {
                self.runtime.start_realtime(&topics)?;
                (RuntimeCommandOutput::None, "Realtime subscriptions started")
            }
            RuntimeCommand::StopRealtime => {
                self.runtime.stop_realtime();
                (RuntimeCommandOutput::None, "Realtime subscriptions stopped")
            }
            RuntimeCommand::DrainRealtime => (
                RuntimeCommandOutput::Realtime(self.runtime.drain_realtime()),
                "Realtime events drained",
            ),
        };
        Ok(RuntimeCommandResult {
            output,
            summary: summary.into(),
        })
    }
}

pub trait CoreControl {
    fn validate_candidate(&mut self, path: &Path) -> Result<(), AppError>;
    fn apply_config(&mut self, path: &Path) -> Result<(), AppError>;
    fn start(&mut self) -> Result<(), AppError>;
    fn health(&mut self) -> Result<(), AppError>;
    fn stop(&mut self) -> Result<(), AppError>;
}

pub fn update_mihomo_artifact<C: CoreControl>(
    core: &mut C,
    candidate: &Path,
    active: &Path,
    expected_sha256: &str,
) -> Result<(), CommandFailure> {
    core.stop().map_err(no_recovery)?;
    let install = match install_verified_artifact(candidate, active, expected_sha256) {
        Ok(install) => install,
        Err(cause) => {
            let recovery = restart_core(core);
            return Err(CommandFailure { cause, recovery });
        }
    };

    if let Err(cause) = core.start().and_then(|()| core.health()) {
        let mut recovery_errors = Vec::new();
        if let Err(error) = core.stop() {
            recovery_errors.push(error);
        }
        if let Err(error) = install.rollback() {
            recovery_errors.push(error);
        }
        if let Err(error) = core.start().and_then(|()| core.health()) {
            recovery_errors.push(error);
        }
        return Err(CommandFailure {
            cause,
            recovery: recovery_status(recovery_errors),
        });
    }

    install.commit().map_err(no_recovery)
}

pub fn update_geo_artifact<C: CoreControl>(
    core: &mut C,
    candidate: &Path,
    active: &Path,
    expected_sha256: &str,
    active_config: &Path,
) -> Result<(), CommandFailure> {
    let install =
        install_verified_artifact(candidate, active, expected_sha256).map_err(no_recovery)?;
    if let Err(cause) = core
        .validate_candidate(active_config)
        .and_then(|()| core.apply_config(active_config))
        .and_then(|()| core.health())
    {
        let mut recovery_errors = Vec::new();
        if let Err(error) = install.rollback() {
            recovery_errors.push(error);
        }
        if let Err(error) = core
            .apply_config(active_config)
            .and_then(|()| core.health())
        {
            recovery_errors.push(error);
        }
        return Err(CommandFailure {
            cause,
            recovery: recovery_status(recovery_errors),
        });
    }
    install.commit().map_err(no_recovery)
}

fn restart_core<C: CoreControl>(core: &mut C) -> RecoveryStatus {
    core.start()
        .and_then(|()| core.health())
        .map(|()| RecoveryStatus::Restored)
        .unwrap_or_else(|error| RecoveryStatus::Failed { error })
}

fn recovery_status(mut errors: Vec<AppError>) -> RecoveryStatus {
    if errors.is_empty() {
        RecoveryStatus::Restored
    } else {
        RecoveryStatus::Failed {
            error: errors.remove(0),
        }
    }
}

pub struct SupervisorControl<'a> {
    supervisor: &'a mut CoreSupervisor,
    health_timeout: Duration,
}

impl<'a> SupervisorControl<'a> {
    pub fn new(supervisor: &'a mut CoreSupervisor, health_timeout: Duration) -> Self {
        Self {
            supervisor,
            health_timeout,
        }
    }
}

impl CoreControl for SupervisorControl<'_> {
    fn validate_candidate(&mut self, path: &Path) -> Result<(), AppError> {
        self.supervisor.validate_candidate(path)
    }

    fn apply_config(&mut self, path: &Path) -> Result<(), AppError> {
        self.supervisor.apply_config(path)
    }

    fn start(&mut self) -> Result<(), AppError> {
        self.supervisor.start()
    }

    fn health(&mut self) -> Result<(), AppError> {
        let deadline = Instant::now() + self.health_timeout;
        let mut consecutive_conflicts = 0_u32;
        loop {
            match self.supervisor.health(Duration::from_millis(250)) {
                Ok(_) => return Ok(()),
                Err(error) if Instant::now() >= deadline => return Err(error),
                Err(error) if error.code == ErrorCode::Conflict => {
                    consecutive_conflicts += 1;
                    if consecutive_conflicts >= 4 {
                        return Err(error);
                    }
                    thread::sleep(Duration::from_millis(50));
                }
                Err(_) => {
                    consecutive_conflicts = 0;
                    thread::sleep(Duration::from_millis(50));
                }
            }
        }
    }

    fn stop(&mut self) -> Result<(), AppError> {
        self.supervisor.stop()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LifecycleFailure {
    pub cause: AppError,
    pub cleanup_errors: Vec<AppError>,
}

impl fmt::Display for LifecycleFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.cause)
    }
}

impl std::error::Error for LifecycleFailure {}

pub struct ApplicationLifecycle<'a, C, R, P> {
    core: &'a mut C,
    runtime: &'a mut R,
    system_proxy: &'a mut P,
}

impl<'a, C, R, P> ApplicationLifecycle<'a, C, R, P>
where
    C: CoreControl,
    R: RuntimeControl,
    P: SystemProxyControl,
{
    pub fn new(core: &'a mut C, runtime: &'a mut R, system_proxy: &'a mut P) -> Self {
        Self {
            core,
            runtime,
            system_proxy,
        }
    }

    pub fn start(&mut self) -> Result<(), LifecycleFailure> {
        if self.system_proxy.recovery_pending() {
            self.system_proxy
                .recover_pending()
                .map_err(lifecycle_failure)?;
        }
        self.core.start().map_err(lifecycle_failure)?;
        if let Err(cause) = self.core.health() {
            let cleanup_errors = self.core.stop().err().into_iter().collect();
            return Err(LifecycleFailure {
                cause,
                cleanup_errors,
            });
        }
        let topics = [
            RealtimeTopic::Traffic,
            RealtimeTopic::Memory,
            RealtimeTopic::Connections,
            RealtimeTopic::Logs,
        ];
        if let Err(cause) = self.runtime.start_realtime(&topics) {
            self.runtime.stop_realtime();
            let cleanup_errors = self.core.stop().err().into_iter().collect();
            return Err(LifecycleFailure {
                cause,
                cleanup_errors,
            });
        }
        Ok(())
    }

    pub fn shutdown(&mut self) -> Result<(), LifecycleFailure> {
        self.shutdown_with_progress(|_, _, _| {})
    }

    pub(crate) fn shutdown_with_progress(
        &mut self,
        mut progress: impl FnMut(&'static str, Duration, bool),
    ) -> Result<(), LifecycleFailure> {
        let started = Instant::now();
        self.runtime.stop_realtime();
        progress("realtime", started.elapsed(), true);
        let mut errors = Vec::new();
        let started = Instant::now();
        if self.system_proxy.recovery_pending()
            && let Err(error) = self.system_proxy.recover_owned()
        {
            errors.push(error);
        }
        progress("system_proxy", started.elapsed(), errors.is_empty());
        let started = Instant::now();
        let previous_errors = errors.len();
        if let Err(error) = self.core.stop() {
            errors.push(error);
        }
        progress("core", started.elapsed(), errors.len() == previous_errors);
        if errors.is_empty() {
            Ok(())
        } else {
            Err(LifecycleFailure {
                cause: errors.remove(0),
                cleanup_errors: errors,
            })
        }
    }
}

fn lifecycle_failure(cause: AppError) -> LifecycleFailure {
    LifecycleFailure {
        cause,
        cleanup_errors: Vec::new(),
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RecoveryStatus {
    NotNeeded,
    Restored,
    Failed { error: AppError },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ApplyProfileResult {
    pub selected: ProfileId,
    pub recovery: RecoveryStatus,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandFailure {
    pub cause: AppError,
    pub recovery: RecoveryStatus,
}

impl fmt::Display for CommandFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.cause)
    }
}

impl std::error::Error for CommandFailure {}

#[derive(Clone, Copy)]
pub(crate) enum MergeTarget<'a> {
    Global,
    Profile(&'a ProfileId),
}

pub(crate) enum MergeChange<'a> {
    Yaml(&'a str, Option<bool>),
    Enabled(bool),
}

pub(crate) struct MergeRollback<'a> {
    target: MergeTarget<'a>,
    previous_yaml: Option<String>,
    previous_override: Option<bool>,
    restore_override: bool,
}

impl<'a> MergeTarget<'a> {
    fn set_yaml(self, profiles: &mut FileProfileStore, yaml: &str) -> Result<(), AppError> {
        match self {
            Self::Global => profiles.set_merge_yaml(yaml),
            Self::Profile(id) => profiles.set_profile_merge_yaml(id, yaml),
        }
    }

    fn set_override(
        self,
        profiles: &mut FileProfileStore,
        value: Option<bool>,
    ) -> Result<(), AppError> {
        match self {
            Self::Global => profiles.set_merge_enabled_override(value),
            Self::Profile(id) => profiles.set_profile_merge_enabled_override(id, value),
        }
    }

    pub(crate) fn write(
        self,
        profiles: &mut FileProfileStore,
        change: MergeChange<'_>,
    ) -> Result<MergeRollback<'a>, CommandFailure> {
        let (previous_yaml, enabled_override) = match change {
            MergeChange::Yaml(_, value) => {
                let previous = match self {
                    Self::Global => profiles.merge_yaml(),
                    Self::Profile(id) => profiles.profile_merge_yaml(id),
                }
                .map_err(no_recovery)?;
                (Some(previous), value)
            }
            MergeChange::Enabled(enabled) => (None, Some(enabled)),
        };
        let previous_override = match self {
            Self::Global => profiles.global_merge_enabled_override(),
            Self::Profile(id) => profiles.profile_merge_enabled_override(id),
        };
        let mut rollback = MergeRollback {
            target: self,
            previous_yaml,
            previous_override,
            restore_override: false,
        };
        if let MergeChange::Yaml(yaml, _) = change {
            self.set_yaml(profiles, yaml).map_err(no_recovery)?;
            if enabled_override == previous_override {
                return Ok(rollback);
            }
        }
        if let Err(cause) = self.set_override(profiles, enabled_override) {
            return Err(rollback.restore(profiles, cause));
        }
        rollback.restore_override = true;
        Ok(rollback)
    }
}

impl MergeRollback<'_> {
    pub(crate) fn restore(
        &self,
        profiles: &mut FileProfileStore,
        cause: AppError,
    ) -> CommandFailure {
        if self.previous_yaml.is_none() && !self.restore_override {
            return no_recovery(cause);
        }
        let mut result = self
            .previous_yaml
            .as_deref()
            .map_or(Ok(()), |yaml| self.target.set_yaml(profiles, yaml));
        if self.restore_override {
            // Attempt both writes even if restoring YAML failed, retaining the first error.
            let override_result = self.target.set_override(profiles, self.previous_override);
            result = result.and(override_result);
        }
        let recovery = result
            .map(|()| RecoveryStatus::Restored)
            .unwrap_or_else(|error| RecoveryStatus::Failed { error });
        CommandFailure { cause, recovery }
    }
}

pub struct ConfigCommandHandler<'a, C> {
    profiles: &'a mut FileProfileStore,
    core: &'a mut C,
    runtime_credentials: Option<RuntimeCredentials>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RuntimeCredentials {
    pub controller: SocketAddr,
    pub secret: String,
}

impl<'a, C: CoreControl> ConfigCommandHandler<'a, C> {
    pub fn new(profiles: &'a mut FileProfileStore, core: &'a mut C) -> Self {
        Self {
            profiles,
            core,
            runtime_credentials: None,
        }
    }

    pub fn with_runtime_credentials(
        profiles: &'a mut FileProfileStore,
        core: &'a mut C,
        runtime_credentials: RuntimeCredentials,
    ) -> Self {
        Self {
            profiles,
            core,
            runtime_credentials: Some(runtime_credentials),
        }
    }

    pub fn apply_profile_yaml(
        &mut self,
        id: &ProfileId,
        yaml: &str,
        now: i64,
    ) -> Result<ApplyProfileResult, CommandFailure> {
        let (candidate, runtime_candidate) = self.validate_profile_yaml(id, yaml)?;
        self.commit_validated_yaml(candidate, runtime_candidate, now, None)
    }

    fn validate_profile_yaml(
        &mut self,
        id: &ProfileId,
        yaml: &str,
    ) -> Result<
        (
            crate::config::CandidateConfig,
            Option<crate::config::CandidateConfig>,
        ),
        CommandFailure,
    > {
        let candidate = self
            .profiles
            .prepare_candidate(id, yaml)
            .map_err(no_recovery)?;
        let runtime_candidate = self
            .runtime_credentials
            .as_ref()
            .map(|credentials| {
                self.profiles.prepare_runtime_candidate(
                    id,
                    yaml,
                    credentials.controller,
                    &credentials.secret,
                )
            })
            .transpose()
            .map_err(no_recovery)?;
        self.core
            .validate_candidate(
                runtime_candidate
                    .as_ref()
                    .map_or_else(|| candidate.path(), |candidate| candidate.path()),
            )
            .map_err(no_recovery)?;
        Ok((candidate, runtime_candidate))
    }

    pub(crate) fn commit_validated_yaml(
        &mut self,
        candidate: crate::config::CandidateConfig,
        runtime_candidate: Option<crate::config::CandidateConfig>,
        now: i64,
        subscription: Option<SubscriptionUsage>,
    ) -> Result<ApplyProfileResult, CommandFailure> {
        let previous_selected = self.profiles.selected().cloned();
        let profile_id = candidate.id().clone();
        let id = &profile_id;
        let previous_runtime = self.snapshot_runtime().map_err(no_recovery)?;
        // Compare the compiled output, not the subscription body. A script or
        // network override can change the runtime even when the source is identical.
        if previous_selected.as_ref() == Some(id)
            && let (Some(active), Some(next)) = (&previous_runtime, &runtime_candidate)
            && self.profiles.list().iter().any(|profile| {
                profile.id == *id
                    && matches!(profile.source, crate::domain::ProfileSource::Remote { .. })
            })
            && fs::read(next.path())
                .map_err(|e| no_recovery(AppError::new(ErrorCode::StorageFailed, e.to_string())))?
                == *active
            && self.core.health().is_ok()
        {
            // Still rotate the source, update the lock and advance the schedule.
            self.profiles
                .commit_candidate_with_snapshot(candidate, now, subscription)
                .map_err(no_recovery)?;
            return Ok(ApplyProfileResult {
                selected: profile_id,
                recovery: RecoveryStatus::NotNeeded,
            });
        }
        let previous_source = self
            .profiles
            .commit_candidate_with_snapshot(candidate, now, subscription)
            .map_err(no_recovery)?;

        let active_path = match runtime_candidate {
            Some(runtime_candidate) => self.profiles.commit_runtime_candidate(runtime_candidate),
            None => self.profiles.yaml_path(id),
        };
        let active_path = match active_path {
            Ok(path) => path,
            Err(cause) => {
                let recovery = self
                    .profiles
                    .restore_profile_source_snapshot(&previous_source)
                    .and_then(|()| {
                        if self.runtime_credentials.is_some() {
                            self.profiles
                                .restore_runtime_snapshot(previous_runtime.as_deref())?;
                        }
                        Ok(())
                    })
                    .map(|()| RecoveryStatus::Restored)
                    .unwrap_or_else(|error| RecoveryStatus::Failed { error });
                return Err(CommandFailure { cause, recovery });
            }
        };
        if let Err(cause) = self.core.apply_config(&active_path) {
            return Err(self.recover(
                cause,
                &previous_source,
                previous_selected.as_ref(),
                previous_runtime.as_deref(),
            ));
        }
        if let Err(cause) = self.core.health() {
            return Err(self.recover(
                cause,
                &previous_source,
                previous_selected.as_ref(),
                previous_runtime.as_deref(),
            ));
        }
        if let Err(cause) = self.profiles.select(id) {
            return Err(self.recover(
                cause,
                &previous_source,
                previous_selected.as_ref(),
                previous_runtime.as_deref(),
            ));
        }

        Ok(ApplyProfileResult {
            selected: id.clone(),
            recovery: RecoveryStatus::NotNeeded,
        })
    }

    pub fn select_profile(
        &mut self,
        id: &ProfileId,
        _now: i64,
    ) -> Result<ApplyProfileResult, CommandFailure> {
        let runtime_candidate = if let Some(credentials) = &self.runtime_credentials {
            let source = self.profiles.yaml(id).map_err(no_recovery)?;
            let candidate = self
                .profiles
                .prepare_runtime_candidate(id, &source, credentials.controller, &credentials.secret)
                .map_err(no_recovery)?;
            self.core
                .validate_candidate(candidate.path())
                .map_err(no_recovery)?;
            Some(candidate)
        } else {
            let path = self.profiles.yaml_path(id).map_err(no_recovery)?;
            self.core.validate_candidate(&path).map_err(no_recovery)?;
            None
        };
        self.select_validated(id, runtime_candidate)
    }

    pub(crate) fn select_validated(
        &mut self,
        id: &ProfileId,
        runtime_candidate: Option<crate::config::CandidateConfig>,
    ) -> Result<ApplyProfileResult, CommandFailure> {
        let previous_selected = self.profiles.selected().cloned();
        let previous_runtime = self.snapshot_runtime().map_err(no_recovery)?;
        let active_path = match runtime_candidate {
            Some(candidate) => self.profiles.commit_runtime_candidate(candidate),
            None => self.profiles.yaml_path(id),
        }
        .map_err(no_recovery)?;
        if let Err(cause) = self.core.apply_config(&active_path) {
            return Err(self.recover_runtime(
                cause,
                previous_selected.as_ref(),
                previous_runtime.as_deref(),
            ));
        }
        if let Err(cause) = self.core.health() {
            return Err(self.recover_runtime(
                cause,
                previous_selected.as_ref(),
                previous_runtime.as_deref(),
            ));
        }
        if let Err(cause) = self.profiles.select(id) {
            return Err(self.recover_runtime(
                cause,
                previous_selected.as_ref(),
                previous_runtime.as_deref(),
            ));
        }
        Ok(ApplyProfileResult {
            selected: id.clone(),
            recovery: RecoveryStatus::NotNeeded,
        })
    }

    pub fn update_profile_yaml(
        &mut self,
        id: &ProfileId,
        yaml: &str,
        now: i64,
    ) -> Result<(), CommandFailure> {
        self.update_profile_source(id, yaml, now, None)
    }

    pub(crate) fn update_profile_source(
        &mut self,
        id: &ProfileId,
        yaml: &str,
        now: i64,
        subscription: Option<SubscriptionUsage>,
    ) -> Result<(), CommandFailure> {
        let (candidate, runtime_candidate) = self.validate_profile_yaml(id, yaml)?;
        if self.profiles.selected() == Some(id) {
            self.commit_validated_yaml(candidate, runtime_candidate, now, subscription)?;
        } else {
            self.profiles
                .commit_candidate_with_snapshot(candidate, now, subscription)
                .map_err(no_recovery)?;
        }
        Ok(())
    }

    /// 更新全局 Merge 配置。存在激活配置时,与 UpdateProfileYaml 走相同的
    /// 候选校验/应用路径;校验或健康检查失败时恢复上一份 merge 配置。
    pub fn update_merge_config(&mut self, yaml: &str, now: i64) -> Result<(), CommandFailure> {
        let keep_override = self.profiles.global_merge_enabled_override();
        self.update_merge_config_with_enabled(yaml, keep_override, now)
    }

    /// 原子更新全局 Merge YAML 及清单中的启用覆盖标记；校验、重载或健康检查失败时，
    /// 在重新生成并重载 Mihomo 运行配置之前同时恢复先前的 YAML 与启用覆盖标记。
    pub fn update_merge_config_with_enabled(
        &mut self,
        yaml: &str,
        enabled_override: Option<bool>,
        now: i64,
    ) -> Result<(), CommandFailure> {
        self.apply_merge_change(
            MergeTarget::Global,
            MergeChange::Yaml(yaml, enabled_override),
            now,
        )
    }

    /// 校验并置顶一条分流规则：统一写入当前激活配置的 Profile Merge（`profile-merges/<id>.yaml`），
    /// 在脚本执行前校验置顶优先级；若已启用的脚本在规则顶部追加了其它规则，仍正常保存重载并返回提示标记。
    pub fn pin_connection_rule(
        &mut self,
        request: &crate::domain::PinRuleRequest,
        now: i64,
    ) -> Result<(ProfileId, String, String, String, bool), CommandFailure> {
        let rule = request.build_rule().map_err(no_recovery)?;
        let selected =
            resolve_pin_target_profile(self.profiles, &request.target).map_err(no_recovery)?;
        let previous_yaml = self
            .profiles
            .profile_merge_yaml(&selected)
            .map_err(no_recovery)?;
        let next_yaml =
            crate::config::upsert_pinned_rule(&previous_yaml, &rule).map_err(no_recovery)?;
        let check =
            verify_profile_merge_pin_precedence(self.profiles, &selected, &next_yaml, &rule)
                .map_err(no_recovery)?;
        // v0.2.0 invariant: pinning a rule writes to reserved step `verge-pinned-routes`
        // and NEVER auto-enables a profile pipeline that was effectively disabled (whether
        // explicitly `Some(false)` or implicitly `None` with an empty pipeline).
        let previous_override = self.profiles.profile_merge_enabled_override(&selected);
        let was_pipeline_enabled = self.profiles.profile_merge_enabled(&selected);
        let next_override = match previous_override {
            Some(flag) => Some(flag),
            None if !was_pipeline_enabled => Some(false),
            None => None,
        };
        self.update_profile_merge_config_with_enabled(&selected, &next_yaml, next_override, now)?;
        Ok((
            selected,
            rule,
            previous_yaml,
            next_yaml,
            check.script_prepended_ahead,
        ))
    }

    /// 持久化单个配置的专属覆写（Profile Merge）；始终用内核校验编译产物，
    /// 若该配置当前已激活则热重载并健康检查，失败时自动回滚。
    pub fn update_profile_merge_config(
        &mut self,
        id: &ProfileId,
        yaml: &str,
        now: i64,
    ) -> Result<(), CommandFailure> {
        let keep_override = self.profiles.profile_merge_enabled_override(id);
        self.update_profile_merge_config_with_enabled(id, yaml, keep_override, now)
    }

    /// 原子更新单个配置的专属覆写 YAML 及启用覆盖标记；校验、重载或健康检查失败时，
    /// 在重新生成并重载 Mihomo 运行配置之前同时恢复先前的 YAML 与启用覆盖标记。
    pub fn update_profile_merge_config_with_enabled(
        &mut self,
        id: &ProfileId,
        yaml: &str,
        enabled_override: Option<bool>,
        now: i64,
    ) -> Result<(), CommandFailure> {
        self.apply_merge_change(
            MergeTarget::Profile(id),
            MergeChange::Yaml(yaml, enabled_override),
            now,
        )
    }

    /// Upsert a manual node in `NodeStore` without invoking core validation,
    /// compiling affected profiles, or reloading Mihomo; the next normal
    /// profile compilation reads the updated node.
    ///
    /// Returns `(saved_record, reloaded_core)` where `reloaded_core` is always `false`.
    pub fn upsert_manual_node(
        &mut self,
        input: crate::config::UpsertManualNodeInput,
        expected_revision: Option<u64>,
        now: i64,
    ) -> Result<(crate::config::ManualNodeRecord, bool), CommandFailure> {
        let record = self
            .profiles
            .upsert_manual_node(input, expected_revision, now)
            .map_err(no_recovery)?;
        Ok((record, false))
    }

    /// Restore manual node pool contents (for MCP UndoRing v2) without invoking
    /// core validation, compiling affected profiles, or reloading Mihomo.
    ///
    /// Returns `(revision, reloaded_core)` where `reloaded_core` is always `false`.
    pub fn restore_nodes_contents(
        &mut self,
        nodes: Vec<crate::config::ManualNodeRecord>,
        hidden_refs: Vec<String>,
    ) -> Result<(u64, bool), CommandFailure> {
        let revision = self
            .profiles
            .restore_nodes_contents(nodes, hidden_refs)
            .map_err(no_recovery)?;
        Ok((revision, false))
    }

    /// 独立切换全局覆写（Global Merge）启用状态；存在激活配置时校验并热重载，失败自动回滚。
    pub fn set_merge_enabled(&mut self, enabled: bool, now: i64) -> Result<(), CommandFailure> {
        self.apply_merge_change(MergeTarget::Global, MergeChange::Enabled(enabled), now)
    }

    /// 独立切换单个配置专属覆写（Profile Merge）启用状态；校验并在激活时热重载，失败自动回滚。
    pub fn set_profile_merge_enabled(
        &mut self,
        id: &ProfileId,
        enabled: bool,
        now: i64,
    ) -> Result<(), CommandFailure> {
        self.apply_merge_change(MergeTarget::Profile(id), MergeChange::Enabled(enabled), now)
    }

    pub(crate) fn apply_merge_change(
        &mut self,
        target: MergeTarget<'_>,
        change: MergeChange<'_>,
        _now: i64,
    ) -> Result<(), CommandFailure> {
        let rollback = target.write(self.profiles, change)?;
        let selected = self.profiles.selected().cloned();
        let id = match target {
            MergeTarget::Global => {
                // Compile the active pipeline only once, through the candidate path below.
                for profile in self.profiles.list() {
                    if selected.as_ref() != Some(&profile.id)
                        && let Err(cause) = self.profiles.merged_yaml(&profile.id)
                    {
                        return Err(rollback.restore(self.profiles, cause));
                    }
                }
                let Some(id) = selected.as_ref() else {
                    return Ok(());
                };
                id
            }
            MergeTarget::Profile(id) => id,
        };
        let source = self
            .profiles
            .yaml(id)
            .map_err(|cause| rollback.restore(self.profiles, cause))?;
        let candidate = match &self.runtime_credentials {
            Some(credentials) => self.profiles.prepare_runtime_candidate(
                id,
                &source,
                credentials.controller,
                &credentials.secret,
            ),
            None => self.profiles.prepare_merge_candidate(id),
        }
        .map_err(|cause| rollback.restore(self.profiles, cause))?;
        self.core
            .validate_candidate(candidate.path())
            .map_err(|cause| rollback.restore(self.profiles, cause))?;
        if selected.as_ref() != Some(id) {
            return Ok(());
        }
        let previous_runtime = self
            .snapshot_runtime()
            .map_err(|cause| rollback.restore(self.profiles, cause))?;
        let active_path = self
            .commit_validated_candidate(id, candidate)
            .map_err(|cause| rollback.restore(self.profiles, cause))?;
        self.core
            .apply_config(&active_path)
            .and_then(|()| self.core.health())
            .map_err(|cause| {
                let failure = rollback.restore(self.profiles, cause);
                if failure.recovery == RecoveryStatus::Restored {
                    self.recover_runtime(failure.cause, Some(id), previous_runtime.as_deref())
                } else {
                    failure
                }
            })
    }

    fn snapshot_runtime(&self) -> Result<Option<Vec<u8>>, AppError> {
        if self.runtime_credentials.is_some() {
            self.profiles.snapshot_runtime_artifact()
        } else {
            Ok(None)
        }
    }

    fn commit_validated_candidate(
        &self,
        id: &ProfileId,
        candidate: crate::config::CandidateConfig,
    ) -> Result<std::path::PathBuf, AppError> {
        if self.runtime_credentials.is_some() {
            self.profiles.commit_runtime_candidate(candidate)
        } else {
            drop(candidate);
            self.profiles.yaml_path(id)
        }
    }

    fn restore_runtime_path(
        &self,
        id: &ProfileId,
        previous_runtime: Option<&[u8]>,
    ) -> Result<std::path::PathBuf, AppError> {
        if self.runtime_credentials.is_some() {
            match self.profiles.restore_runtime_snapshot(previous_runtime)? {
                Some(path) => Ok(path),
                None => self.active_path(id),
            }
        } else {
            self.profiles.yaml_path(id)
        }
    }

    fn active_path(&self, id: &ProfileId) -> Result<std::path::PathBuf, AppError> {
        match &self.runtime_credentials {
            Some(credentials) => {
                self.profiles
                    .materialize_runtime(id, credentials.controller, &credentials.secret)
            }
            None => self.profiles.yaml_path(id),
        }
    }

    fn recover_runtime(
        &mut self,
        cause: AppError,
        previous_selected: Option<&ProfileId>,
        previous_runtime: Option<&[u8]>,
    ) -> CommandFailure {
        let recovery = match previous_selected {
            Some(previous) => self
                .restore_runtime_path(previous, previous_runtime)
                .and_then(|path| self.core.apply_config(&path))
                .and_then(|()| self.core.health())
                .map(|()| RecoveryStatus::Restored)
                .unwrap_or_else(|error| RecoveryStatus::Failed { error }),
            None => {
                let restored = if self.runtime_credentials.is_some() {
                    self.profiles
                        .restore_runtime_snapshot(previous_runtime)
                        .map(|_| ())
                } else {
                    Ok(())
                };
                restored
                    .and_then(|()| self.core.stop())
                    .map(|()| RecoveryStatus::Restored)
                    .unwrap_or_else(|error| RecoveryStatus::Failed { error })
            }
        };
        CommandFailure { cause, recovery }
    }

    fn recover(
        &mut self,
        cause: AppError,
        previous_source: &crate::config::ProfileSourceSnapshot,
        previous_selected: Option<&ProfileId>,
        previous_runtime: Option<&[u8]>,
    ) -> CommandFailure {
        let recovery = self
            .restore_file_and_runtime(previous_source, previous_selected, previous_runtime)
            .map(|()| RecoveryStatus::Restored)
            .unwrap_or_else(|error| RecoveryStatus::Failed { error });
        CommandFailure { cause, recovery }
    }

    fn restore_file_and_runtime(
        &mut self,
        previous_source: &crate::config::ProfileSourceSnapshot,
        previous_selected: Option<&ProfileId>,
        previous_runtime: Option<&[u8]>,
    ) -> Result<(), AppError> {
        self.profiles
            .restore_profile_source_snapshot(previous_source)?;
        match previous_selected {
            Some(previous) => {
                let path = self.restore_runtime_path(previous, previous_runtime)?;
                self.core.apply_config(&path)?;
                self.core.health()?;
                self.profiles.select(previous)
            }
            None => {
                if self.runtime_credentials.is_some() {
                    self.profiles.restore_runtime_snapshot(previous_runtime)?;
                }
                self.core.stop()
            }
        }
    }
}

pub struct ProfileCommandHandler<'a, C> {
    profiles: &'a mut FileProfileStore,
    core: &'a mut C,
    runtime_credentials: Option<RuntimeCredentials>,
}

#[derive(Debug)]
pub struct FetchedProfile {
    pub yaml: String,
    pub subscription: SubscriptionUsage,
}

#[cfg(test)]
impl From<&str> for FetchedProfile {
    fn from(yaml: &str) -> Self {
        Self {
            yaml: yaml.to_owned(),
            subscription: SubscriptionUsage::default(),
        }
    }
}

fn subscription_usage(headers: &reqwest::header::HeaderMap) -> SubscriptionUsage {
    let mut upload = None;
    let mut download = None;
    let mut usage = SubscriptionUsage::default();
    for header in headers.get_all("subscription-userinfo") {
        let Ok(value) = header.to_str() else { continue };
        for field in value.split(';') {
            let Some((name, value)) = field.split_once('=') else {
                continue;
            };
            let Ok(n) = value.trim().parse::<u64>() else {
                continue;
            };
            match name.trim().to_ascii_lowercase().as_str() {
                "upload" => upload = Some(n),
                "download" => download = Some(n),
                "total" if n > 0 => usage.total_bytes = Some(n),
                // The header uses Unix seconds. Ignore zero and out-of-range dates.
                "expire" if (1..=253_402_300_799).contains(&n) => usage.expires_at = Some(n as i64),
                _ => {}
            }
        }
    }
    // Avoid inventing a total if one counter is malformed or absent.
    usage.used_bytes = upload
        .zip(download)
        .and_then(|(up, down)| up.checked_add(down));
    usage
}

pub trait ProfileFetcher {
    /// 拉取订阅内容。`user_agent` 覆盖客户端默认 UA（None 用默认值）。
    fn fetch(&mut self, url: &str, user_agent: Option<&str>) -> Result<FetchedProfile, AppError>;
}

pub const DEFAULT_PROFILE_USER_AGENT: &str = "clash-verge/v2.2.3 mihomo/1.19";
const PROFILE_ACCEPT_HEADER: &str = "application/yaml, text/yaml, text/plain, */*;q=0.8";

const CLASH_MAPPING_KEYS: &[&str] = &[
    "proxies",
    "proxy-groups",
    "proxy-providers",
    "rules",
    "rule-providers",
    "sub-rules",
    "mode",
    "port",
    "mixed-port",
    "socks-port",
    "redir-port",
    "tproxy-port",
    "dns",
    "tun",
    "listeners",
    "hosts",
    "sniffer",
];

const PROXY_URI_PREFIXES: &[&str] = &[
    "vmess://",
    "vless://",
    "ss://",
    "ssr://",
    "trojan://",
    "hysteria://",
    "hysteria2://",
    "hy2://",
    "tuic://",
    "anytls://",
    "wireguard://",
];

pub struct ReqwestProfileFetcher {
    timeout: Duration,
    max_bytes: u64,
    #[cfg(test)]
    test_root_cert_der: Option<Vec<u8>>,
}

impl ReqwestProfileFetcher {
    pub fn new(timeout: Duration, max_bytes: u64) -> Result<Self, AppError> {
        if timeout.is_zero() || max_bytes == 0 {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "profile fetch timeout and size limit must be greater than zero",
            ));
        }
        Ok(Self {
            timeout,
            max_bytes,
            #[cfg(test)]
            test_root_cert_der: None,
        })
    }

    #[cfg(test)]
    fn with_test_root_cert_der(mut self, cert_der: Vec<u8>) -> Self {
        self.test_root_cert_der = Some(cert_der);
        self
    }

    fn build_client(&self, parsed: &reqwest::Url) -> Result<reqwest::blocking::Client, AppError> {
        let mut builder = reqwest::blocking::Client::builder().timeout(self.timeout);
        if is_loopback_host(parsed.host_str()) {
            builder = builder.no_proxy();
        }
        #[cfg(test)]
        if let Some(cert_der) = self.test_root_cert_der.as_deref() {
            let cert = reqwest::Certificate::from_der(cert_der).map_err(reqwest_fetch_error)?;
            builder = builder.tls_certs_only([cert]);
        }
        builder.build().map_err(reqwest_fetch_error)
    }
}

impl ProfileFetcher for ReqwestProfileFetcher {
    fn fetch(&mut self, url: &str, user_agent: Option<&str>) -> Result<FetchedProfile, AppError> {
        let parsed = reqwest::Url::parse(url)
            .map_err(|_| AppError::new(ErrorCode::InvalidInput, "订阅链接格式无效"))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "profile URL must use HTTP or HTTPS",
            ));
        }
        let client = self.build_client(&parsed)?;
        let effective_ua = user_agent
            .map(str::trim)
            .filter(|ua| !ua.is_empty())
            .unwrap_or(DEFAULT_PROFILE_USER_AGENT);
        let mut response = client
            .get(parsed)
            .header(reqwest::header::USER_AGENT, effective_ua)
            .header(reqwest::header::ACCEPT, PROFILE_ACCEPT_HEADER)
            .send()
            .map_err(reqwest_fetch_error)?;
        let status = response.status();
        if !status.is_success() {
            let status_text = match status.canonical_reason() {
                Some(reason) if !reason.is_empty() => format!("HTTP {} {reason}", status.as_u16()),
                _ => format!("HTTP {}", status.as_u16()),
            };
            return Err(AppError::new(
                ErrorCode::CoreUnavailable,
                format!("订阅请求失败（{status_text}），请检查订阅链接是否有效或网络代理设置"),
            ));
        }
        let content_encoding = response
            .headers()
            .get(reqwest::header::CONTENT_ENCODING)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        if response
            .content_length()
            .is_some_and(|length| length > self.max_bytes)
        {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "remote profile exceeds the configured size limit",
            ));
        }
        let mut bytes = Vec::new();
        response
            .by_ref()
            .take(self.max_bytes + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| {
                AppError::new(
                    ErrorCode::CoreUnavailable,
                    format!("读取订阅响应失败：{}", error.kind()),
                )
            })?;
        if bytes.len() as u64 > self.max_bytes {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "remote profile exceeds the configured size limit",
            ));
        }
        let is_gzip = content_encoding
            .split(',')
            .any(|encoding| encoding.trim().eq_ignore_ascii_case("gzip"))
            || bytes.starts_with(&[0x1f, 0x8b]);
        let payload = if is_gzip {
            let mut decoded = Vec::new();
            flate2::read::GzDecoder::new(Cursor::new(bytes))
                .take(self.max_bytes + 1)
                .read_to_end(&mut decoded)
                .map_err(|_| {
                    AppError::new(
                        ErrorCode::ValidationFailed,
                        "订阅返回的 gzip 压缩数据损坏，无法解析为 Clash YAML",
                    )
                })?;
            if decoded.len() as u64 > self.max_bytes {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    "remote profile exceeds the configured size limit",
                ));
            }
            decoded
        } else {
            bytes
        };
        let text = String::from_utf8(payload).map_err(|_| {
            AppError::new(
                ErrorCode::ValidationFailed,
                "订阅返回了非 UTF-8 二进制内容，无法解析为 Clash YAML",
            )
        })?;
        let body = text.strip_prefix('\u{FEFF}').unwrap_or(&text).to_owned();
        validate_fetched_profile_body(&body)?;
        Ok(FetchedProfile {
            yaml: body,
            subscription: subscription_usage(response.headers()),
        })
    }
}

fn is_loopback_host(host: Option<&str>) -> bool {
    let Some(host) = host else {
        return false;
    };
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let trimmed = host.trim_start_matches('[').trim_end_matches(']');
    trimmed
        .parse::<std::net::IpAddr>()
        .is_ok_and(|address| address.is_loopback())
}

fn looks_like_html(trimmed: &str) -> bool {
    let prefix: String = trimmed.chars().take(128).collect();
    let lower = prefix.to_ascii_lowercase();
    let markers = [
        "<!doctype html",
        "<html",
        "<head",
        "<body",
        "<script",
        "<title",
    ];
    markers.iter().any(|marker| lower.starts_with(marker))
        || (lower.starts_with("<!--") && markers.iter().any(|marker| lower.contains(marker)))
}

fn looks_like_proxy_uri_list(trimmed: &str) -> bool {
    let Some(first_line) = trimmed.lines().map(str::trim).find(|line| !line.is_empty()) else {
        return false;
    };
    let lower = first_line.to_ascii_lowercase();
    PROXY_URI_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
}

fn looks_like_base64_subscription(trimmed: &str) -> bool {
    if !trimmed.bytes().all(|byte| {
        byte.is_ascii_alphanumeric()
            || matches!(byte, b'+' | b'/' | b'=' | b'-' | b'_' | b'\r' | b'\n')
    }) {
        return false;
    }
    let mut compact_len = 0usize;
    let mut has_upper = false;
    let mut has_lower = false;
    let mut has_digit_or_symbol = false;
    for byte in trimmed.bytes() {
        if matches!(byte, b'\r' | b'\n') {
            continue;
        }
        compact_len += 1;
        has_upper |= byte.is_ascii_uppercase();
        has_lower |= byte.is_ascii_lowercase();
        has_digit_or_symbol |=
            byte.is_ascii_digit() || matches!(byte, b'+' | b'/' | b'=' | b'-' | b'_');
    }
    compact_len >= 24 && (has_digit_or_symbol || (has_upper && has_lower))
}

fn validate_fetched_profile_body(body: &str) -> Result<(), AppError> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "订阅返回内容为空，请确认订阅链接有效且未过期",
        ));
    }
    if looks_like_html(trimmed) {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "订阅返回了 HTML 页面而非 Clash YAML（可能是登录拦截、WAF 验证或链接已失效）",
        ));
    }
    if looks_like_proxy_uri_list(trimmed) {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "订阅返回了原始节点 URI 列表而非 Clash YAML，请改用 Clash/Mihomo 格式订阅链接",
        ));
    }
    if looks_like_base64_subscription(trimmed) {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "订阅返回了 Base64 节点文本而非 Clash YAML，请确认链接为 Clash 格式或在编辑资料中调整 User-Agent",
        ));
    }
    let value: serde_yaml::Value = serde_yaml::from_str(trimmed).map_err(|_| {
        AppError::new(
            ErrorCode::ValidationFailed,
            "订阅返回内容不是有效的 Clash YAML 配置，请检查订阅格式或调整 User-Agent",
        )
    })?;
    if let Some(mapping) = value.as_mapping() {
        if CLASH_MAPPING_KEYS
            .iter()
            .any(|key| mapping.contains_key(serde_yaml::Value::String((*key).to_owned())))
        {
            return Ok(());
        }
        if trimmed.starts_with('{') && trimmed.ends_with('}') {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "订阅返回了非 Clash 配置的 JSON 响应，请检查订阅链接或账号状态",
            ));
        }
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "订阅返回内容缺少有效的 Clash/Mihomo 配置段，请检查订阅链接或账号状态",
        ));
    }
    if value.is_sequence() {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "订阅返回了 YAML 列表而非完整 Clash 配置（根节点须为键值对映射）",
        ));
    }
    Err(AppError::new(
        ErrorCode::ValidationFailed,
        "订阅返回了纯文本而非 Clash YAML 配置，请确认订阅链接有效或调整 User-Agent",
    ))
}

fn reqwest_fetch_error(error: reqwest::Error) -> AppError {
    let sanitized = error.without_url();
    let message = if sanitized.is_timeout() {
        "订阅请求超时，请检查网络连接或代理设置".to_owned()
    } else if sanitized.is_connect() {
        "无法连接到订阅服务器，请检查网络连接或代理设置".to_owned()
    } else if sanitized.is_redirect() {
        "订阅请求重定向失败，请检查订阅链接是否有效".to_owned()
    } else if sanitized.is_decode() {
        "订阅响应解码失败，请检查订阅链接或服务端压缩设置".to_owned()
    } else {
        format!("订阅请求失败：{sanitized}")
    };
    AppError::new(ErrorCode::CoreUnavailable, message)
}

const ARTIFACT_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const ARTIFACT_RETRY_DELAY: Duration = Duration::from_millis(250);

fn profile_fetch_error(error: impl fmt::Display) -> AppError {
    AppError::new(ErrorCode::StorageFailed, error.to_string())
}

fn artifact_http_status_error(host: Option<&str>, status: reqwest::StatusCode) -> AppError {
    let status_text = match status.canonical_reason() {
        Some(reason) if !reason.is_empty() => format!("HTTP {} {reason}", status.as_u16()),
        _ => format!("HTTP {}", status.as_u16()),
    };
    let message = match host {
        Some(host) => format!(
            "download failed from {host} ({status_text}); check your network or proxy settings and retry"
        ),
        None => format!(
            "download failed ({status_text}); check your network or proxy settings and retry"
        ),
    };
    let code = if host == Some("api.github.com") && status == reqwest::StatusCode::NOT_FOUND {
        ErrorCode::NotFound
    } else {
        ErrorCode::PlatformFailed
    };
    AppError::new(code, message)
}

fn artifact_reqwest_error(error: reqwest::Error) -> AppError {
    let host = error
        .url()
        .and_then(|url| url.host_str())
        .map(str::to_owned);
    let status = error.status();
    let sanitized = error.without_url();
    if sanitized.is_timeout() {
        let message = match host {
            Some(host) => format!("download timed out while contacting {host}"),
            None => "download timed out".to_owned(),
        };
        return AppError::new(ErrorCode::RequestTimeout, message);
    }
    if let Some(status) = status {
        return artifact_http_status_error(host.as_deref(), status);
    }
    let message = if sanitized.is_connect() {
        match host {
            Some(host) => format!(
                "unable to reach {host} for download; check your network or proxy settings and retry"
            ),
            None => {
                "unable to reach download server; check your network or proxy settings and retry"
                    .to_owned()
            }
        }
    } else if sanitized.is_redirect() {
        format!("download redirect failed: {sanitized}")
    } else {
        match host {
            Some(host) => format!(
                "download failed from {host} ({sanitized}); check your network or proxy settings and retry"
            ),
            None => format!(
                "download failed ({sanitized}); check your network or proxy settings and retry"
            ),
        }
    };
    AppError::new(ErrorCode::PlatformFailed, message)
}

fn artifact_io_error(error: std::io::Error) -> AppError {
    if error.kind() == std::io::ErrorKind::TimedOut {
        return AppError::new(
            ErrorCode::RequestTimeout,
            "download timed out while reading response body",
        );
    }
    AppError::new(
        ErrorCode::PlatformFailed,
        format!(
            "download interrupted while reading response ({}); check your network or proxy settings and retry",
            error.kind()
        ),
    )
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum ArtifactProxyMode {
    LocalProxy(String),
    SystemDefault,
    Direct,
}

struct ArtifactFetchAttemptError {
    error: AppError,
    retryable: bool,
    allow_fallback: bool,
}

fn build_artifact_client(
    timeout: Duration,
    allowed_hosts: &BTreeSet<String>,
    proxy_mode: ArtifactProxyMode,
) -> Result<reqwest::blocking::Client, AppError> {
    let redirect_hosts = allowed_hosts.clone();
    let mut builder = reqwest::blocking::Client::builder()
        .connect_timeout(timeout.min(ARTIFACT_CONNECT_TIMEOUT))
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= 5 {
                return attempt.error("too many artifact redirects");
            }
            let url = attempt.url();
            if url.scheme() == "https"
                && url
                    .host_str()
                    .is_some_and(|host| redirect_hosts.contains(host))
                && url.username().is_empty()
                && url.password().is_none()
            {
                attempt.follow()
            } else {
                attempt.error("artifact redirect left the HTTPS host allowlist")
            }
        }))
        .user_agent("Verge/0.1 artifact-updater");
    builder = match proxy_mode {
        ArtifactProxyMode::LocalProxy(proxy_url) => {
            let proxy = reqwest::Proxy::all(&proxy_url).map_err(|error| {
                AppError::new(
                    ErrorCode::InvalidInput,
                    format!("invalid local proxy URL for artifact download: {error}"),
                )
            })?;
            builder.proxy(proxy)
        }
        ArtifactProxyMode::SystemDefault => builder,
        ArtifactProxyMode::Direct => builder.no_proxy(),
    };
    builder.build().map_err(|error| {
        AppError::new(
            ErrorCode::PlatformFailed,
            format!("failed to initialize download HTTP client: {error}"),
        )
    })
}

fn fetch_artifact_once(
    client: &reqwest::blocking::Client,
    parsed: &reqwest::Url,
    max_bytes: u64,
) -> Result<Vec<u8>, ArtifactFetchAttemptError> {
    let mut response = client.get(parsed.clone()).send().map_err(|error| {
        let retryable = !error.is_builder() && !error.is_redirect();
        ArtifactFetchAttemptError {
            error: artifact_reqwest_error(error),
            retryable,
            allow_fallback: retryable,
        }
    })?;
    let status = response.status();
    if !status.is_success() {
        let retryable = status.is_server_error()
            || matches!(
                status,
                reqwest::StatusCode::REQUEST_TIMEOUT | reqwest::StatusCode::TOO_MANY_REQUESTS
            );
        let allow_fallback =
            retryable || status == reqwest::StatusCode::PROXY_AUTHENTICATION_REQUIRED;
        return Err(ArtifactFetchAttemptError {
            error: artifact_http_status_error(response.url().host_str(), status),
            retryable,
            allow_fallback,
        });
    }
    if response
        .content_length()
        .is_some_and(|length| length > max_bytes)
    {
        return Err(ArtifactFetchAttemptError {
            error: AppError::new(
                ErrorCode::ValidationFailed,
                "remote artifact exceeds the configured size limit",
            ),
            retryable: false,
            allow_fallback: false,
        });
    }
    let mut bytes = Vec::new();
    response
        .by_ref()
        .take(max_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| ArtifactFetchAttemptError {
            error: artifact_io_error(error),
            retryable: true,
            allow_fallback: true,
        })?;
    if bytes.len() as u64 > max_bytes {
        return Err(ArtifactFetchAttemptError {
            error: AppError::new(
                ErrorCode::ValidationFailed,
                "remote artifact exceeds the configured size limit",
            ),
            retryable: false,
            allow_fallback: false,
        });
    }
    Ok(bytes)
}

pub trait ArtifactFetcher {
    fn fetch(&mut self, url: &str) -> Result<Vec<u8>, AppError>;
}

pub struct ReqwestArtifactFetcher {
    primary: reqwest::blocking::Client,
    fallback: Option<reqwest::blocking::Client>,
    max_bytes: u64,
    allowed_hosts: BTreeSet<String>,
    retry_delay: Duration,
}

impl ReqwestArtifactFetcher {
    pub fn new(
        timeout: Duration,
        max_bytes: u64,
        allowed_hosts: impl IntoIterator<Item = String>,
    ) -> Result<Self, AppError> {
        Self::with_local_proxy(timeout, max_bytes, allowed_hosts, None)
    }

    pub fn with_local_proxy(
        timeout: Duration,
        max_bytes: u64,
        allowed_hosts: impl IntoIterator<Item = String>,
        local_proxy: Option<String>,
    ) -> Result<Self, AppError> {
        let allowed_hosts = allowed_hosts.into_iter().collect::<BTreeSet<_>>();
        if timeout.is_zero() || max_bytes == 0 || allowed_hosts.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "artifact fetch timeout, size limit, and host allowlist are required",
            ));
        }
        if allowed_hosts
            .iter()
            .any(|host| host.is_empty() || host.contains('/') || host.contains(':'))
        {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "artifact host allowlist contains an invalid host",
            ));
        }
        let local_proxy = local_proxy
            .map(|proxy| proxy.trim().to_owned())
            .filter(|proxy| !proxy.is_empty());
        let primary_mode = match local_proxy {
            Some(proxy_url) => ArtifactProxyMode::LocalProxy(proxy_url),
            None => ArtifactProxyMode::SystemDefault,
        };
        let primary = build_artifact_client(timeout, &allowed_hosts, primary_mode)?;
        let fallback = Some(build_artifact_client(
            timeout,
            &allowed_hosts,
            ArtifactProxyMode::Direct,
        )?);
        Ok(Self {
            primary,
            fallback,
            max_bytes,
            allowed_hosts,
            retry_delay: ARTIFACT_RETRY_DELAY,
        })
    }

    #[cfg(test)]
    fn direct_for_test(
        timeout: Duration,
        max_bytes: u64,
        allowed_hosts: impl IntoIterator<Item = String>,
    ) -> Result<Self, AppError> {
        let allowed_hosts = allowed_hosts.into_iter().collect::<BTreeSet<_>>();
        let primary = build_artifact_client(timeout, &allowed_hosts, ArtifactProxyMode::Direct)?;
        Ok(Self {
            primary,
            fallback: None,
            max_bytes,
            allowed_hosts,
            retry_delay: Duration::ZERO,
        })
    }

    fn validate_url(&self, url: &str) -> Result<reqwest::Url, AppError> {
        let parsed = reqwest::Url::parse(url)
            .map_err(|_| AppError::new(ErrorCode::InvalidInput, "invalid artifact URL"))?;
        let host = parsed
            .host_str()
            .ok_or_else(|| AppError::new(ErrorCode::InvalidInput, "artifact URL has no host"))?;
        if parsed.scheme() != "https" || !self.allowed_hosts.contains(host) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "artifact URL must use HTTPS and an allowlisted host",
            ));
        }
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "artifact URL must not contain credentials",
            ));
        }
        Ok(parsed)
    }

    fn fetch_url(&self, parsed: &reqwest::Url) -> Result<Vec<u8>, AppError> {
        let err = match fetch_artifact_once(&self.primary, parsed, self.max_bytes) {
            Ok(bytes) => return Ok(bytes),
            Err(err) => err,
        };
        let last_err = if err.retryable {
            if !self.retry_delay.is_zero() {
                thread::sleep(self.retry_delay);
            }
            match fetch_artifact_once(&self.primary, parsed, self.max_bytes) {
                Ok(bytes) => return Ok(bytes),
                Err(retry_err) => retry_err,
            }
        } else {
            err
        };
        if last_err.allow_fallback
            && let Some(fallback) = &self.fallback
        {
            match fetch_artifact_once(fallback, parsed, self.max_bytes) {
                Ok(bytes) => return Ok(bytes),
                Err(fallback_err) => return Err(fallback_err.error),
            }
        }
        Err(last_err.error)
    }
}

impl ArtifactFetcher for ReqwestArtifactFetcher {
    fn fetch(&mut self, url: &str) -> Result<Vec<u8>, AppError> {
        let parsed = self.validate_url(url)?;
        self.fetch_url(&parsed)
    }
}

const MAX_MIHOMO_EXECUTABLE_BYTES: usize = 128 * 1024 * 1024;

fn is_zip_sidecar_asset(target: &SidecarTarget) -> bool {
    target.asset.to_ascii_lowercase().ends_with(".zip")
        || target
            .download_url
            .split(['?', '#'])
            .next()
            .is_some_and(|url| url.to_ascii_lowercase().ends_with(".zip"))
}

fn read_u16_le(bytes: &[u8], offset: usize) -> Result<u16, AppError> {
    let slice = bytes.get(offset..offset + 2).ok_or_else(|| {
        AppError::new(ErrorCode::ValidationFailed, "truncated Mihomo zip archive")
    })?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Result<u32, AppError> {
    let slice = bytes.get(offset..offset + 4).ok_or_else(|| {
        AppError::new(ErrorCode::ValidationFailed, "truncated Mihomo zip archive")
    })?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn validate_zip_entry_name(raw: &[u8]) -> Result<&str, AppError> {
    let name = std::str::from_utf8(raw).map_err(|_| {
        AppError::new(
            ErrorCode::ValidationFailed,
            "Mihomo zip archive contains a non-UTF-8 entry name",
        )
    })?;
    if name.is_empty() || name.chars().any(char::is_control) {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "Mihomo zip archive contains an invalid entry name",
        ));
    }
    if name.starts_with('/') || name.starts_with('\\') {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("Mihomo zip archive contains an absolute path entry: {name}"),
        ));
    }
    let bytes = name.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("Mihomo zip archive contains a drive-qualified path entry: {name}"),
        ));
    }
    if name.split(['/', '\\']).any(|segment| segment == "..") {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("Mihomo zip archive contains a path traversal entry: {name}"),
        ));
    }
    Ok(name)
}

/// Safely extract the single Windows `.exe` executable from a SHA-256-verified
/// Mihomo `.zip` archive in memory without invoking external shell tools.
fn extract_mihomo_zip_executable(archive: &[u8], max_bytes: usize) -> Result<Vec<u8>, AppError> {
    const EOCD_SIG: u32 = 0x0605_4b50;
    const CD_SIG: u32 = 0x0201_4b50;
    const LOCAL_SIG: u32 = 0x0403_4b50;
    const EOCD_MIN_LEN: usize = 22;
    const MAX_COMMENT_LEN: usize = 65_535;

    if archive.len() < EOCD_MIN_LEN {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "Mihomo zip archive is truncated",
        ));
    }

    let search_start = archive.len().saturating_sub(EOCD_MIN_LEN + MAX_COMMENT_LEN);
    let mut eocd_offset = None;
    for pos in (search_start..=archive.len() - EOCD_MIN_LEN).rev() {
        if read_u32_le(archive, pos)? == EOCD_SIG {
            let comment_len = usize::from(read_u16_le(archive, pos + 20)?);
            if pos + EOCD_MIN_LEN + comment_len == archive.len() {
                eocd_offset = Some(pos);
                break;
            }
        }
    }
    let eocd_offset = eocd_offset.ok_or_else(|| {
        AppError::new(
            ErrorCode::ValidationFailed,
            "Mihomo zip archive is missing its central directory record",
        )
    })?;

    let disk_num = read_u16_le(archive, eocd_offset + 4)?;
    let cd_disk = read_u16_le(archive, eocd_offset + 6)?;
    let entries_on_disk = read_u16_le(archive, eocd_offset + 8)?;
    let total_entries = read_u16_le(archive, eocd_offset + 10)?;
    let cd_size = read_u32_le(archive, eocd_offset + 12)?;
    let cd_offset = read_u32_le(archive, eocd_offset + 16)?;
    if disk_num != 0
        || cd_disk != 0
        || entries_on_disk != total_entries
        || total_entries == 0
        || total_entries == u16::MAX
        || cd_size == u32::MAX
        || cd_offset == u32::MAX
    {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "unsupported or malformed Mihomo zip archive structure",
        ));
    }
    let cd_start = cd_offset as usize;
    let cd_end = cd_start.checked_add(cd_size as usize).ok_or_else(|| {
        AppError::new(
            ErrorCode::ValidationFailed,
            "zip central directory overflow",
        )
    })?;
    if cd_end > eocd_offset {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "zip central directory extends past archive end",
        ));
    }

    struct ZipCandidate {
        method: u16,
        crc32: u32,
        compressed_size: usize,
        uncompressed_size: usize,
        local_header_offset: usize,
    }

    let mut cursor = cd_start;
    let mut executables: Vec<ZipCandidate> = Vec::new();
    for _ in 0..total_entries {
        if cursor + 46 > cd_end || read_u32_le(archive, cursor)? != CD_SIG {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "invalid central directory header in Mihomo zip archive",
            ));
        }
        let version_made_by = read_u16_le(archive, cursor + 4)?;
        let flags = read_u16_le(archive, cursor + 8)?;
        let method = read_u16_le(archive, cursor + 10)?;
        let crc32 = read_u32_le(archive, cursor + 16)?;
        let compressed_size = read_u32_le(archive, cursor + 20)?;
        let uncompressed_size = read_u32_le(archive, cursor + 24)?;
        let name_len = usize::from(read_u16_le(archive, cursor + 28)?);
        let extra_len = usize::from(read_u16_le(archive, cursor + 30)?);
        let comment_len = usize::from(read_u16_le(archive, cursor + 32)?);
        let external_attrs = read_u32_le(archive, cursor + 38)?;
        let local_header_offset = read_u32_le(archive, cursor + 42)?;

        let name_start = cursor + 46;
        let name_end = name_start + name_len;
        let next_cursor = name_end
            .checked_add(extra_len)
            .and_then(|v| v.checked_add(comment_len))
            .ok_or_else(|| {
                AppError::new(ErrorCode::ValidationFailed, "zip entry metadata overflow")
            })?;
        if next_cursor > cd_end {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "truncated central directory entry in Mihomo zip archive",
            ));
        }

        let name = validate_zip_entry_name(&archive[name_start..name_end])?;
        let unix_mode = (external_attrs >> 16) & 0o170_000;
        if (version_made_by >> 8) == 3 && unix_mode == 0o120_000 {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("Mihomo zip archive must not contain symlinks: {name}"),
            ));
        }
        if compressed_size == u32::MAX
            || uncompressed_size == u32::MAX
            || local_header_offset == u32::MAX
        {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                "Zip64 entries are not supported in Mihomo zip archives",
            ));
        }

        let is_dir = name.ends_with('/') || name.ends_with('\\');
        if !is_dir && name.to_ascii_lowercase().ends_with(".exe") {
            if (flags & 0x0001) != 0 {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    "encrypted Mihomo zip entries are not supported",
                ));
            }
            executables.push(ZipCandidate {
                method,
                crc32,
                compressed_size: compressed_size as usize,
                uncompressed_size: uncompressed_size as usize,
                local_header_offset: local_header_offset as usize,
            });
        }
        cursor = next_cursor;
    }

    if executables.len() != 1 {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!(
                "expected exactly one .exe inside Mihomo zip archive, found {}",
                executables.len()
            ),
        ));
    }
    let entry = &executables[0];
    if entry.uncompressed_size > max_bytes {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "decompressed Mihomo executable exceeds the size limit",
        ));
    }

    let local_start = entry.local_header_offset;
    if local_start + 30 > cd_start || read_u32_le(archive, local_start)? != LOCAL_SIG {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "invalid local file header in Mihomo zip archive",
        ));
    }
    let local_flags = read_u16_le(archive, local_start + 6)?;
    let local_method = read_u16_le(archive, local_start + 8)?;
    if (local_flags & 0x0001) != 0 || local_method != entry.method {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "inconsistent local header flags or compression method in Mihomo zip archive",
        ));
    }
    let local_name_len = usize::from(read_u16_le(archive, local_start + 26)?);
    let local_extra_len = usize::from(read_u16_le(archive, local_start + 28)?);
    let data_start = local_start
        .checked_add(30)
        .and_then(|v| v.checked_add(local_name_len))
        .and_then(|v| v.checked_add(local_extra_len))
        .ok_or_else(|| AppError::new(ErrorCode::ValidationFailed, "zip local header overflow"))?;
    let data_end = data_start
        .checked_add(entry.compressed_size)
        .ok_or_else(|| AppError::new(ErrorCode::ValidationFailed, "zip payload range overflow"))?;
    if data_end > cd_start {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "Mihomo zip payload extends past central directory",
        ));
    }

    let compressed = &archive[data_start..data_end];
    let executable = match entry.method {
        0 => {
            if entry.compressed_size != entry.uncompressed_size {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    "stored Mihomo zip entry size mismatch",
                ));
            }
            compressed.to_vec()
        }
        8 => {
            let mut decoder = flate2::read::DeflateDecoder::new(Cursor::new(compressed));
            let mut out = Vec::with_capacity(entry.uncompressed_size.min(4 * 1024 * 1024));
            decoder
                .by_ref()
                .take(max_bytes as u64 + 1)
                .read_to_end(&mut out)
                .map_err(|error| {
                    AppError::new(
                        ErrorCode::ValidationFailed,
                        format!("failed to decompress Mihomo zip archive: {error}"),
                    )
                })?;
            if out.len() > max_bytes {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    "decompressed Mihomo executable exceeds the size limit",
                ));
            }
            if out.len() != entry.uncompressed_size {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    "decompressed Mihomo zip entry size does not match header",
                ));
            }
            out
        }
        other => {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("unsupported Mihomo zip compression method: {other}"),
            ));
        }
    };

    let mut crc = flate2::Crc::new();
    crc.update(&executable);
    if crc.sum() != entry.crc32 {
        return Err(AppError::new(
            ErrorCode::ValidationFailed,
            "Mihomo zip entry CRC-32 mismatch",
        ));
    }

    Ok(executable)
}

pub fn download_mihomo_candidate<F: ArtifactFetcher>(
    fetcher: &mut F,
    target: &SidecarTarget,
    staging_directory: &Path,
) -> Result<PathBuf, AppError> {
    fs::create_dir_all(staging_directory).map_err(profile_fetch_error)?;
    let is_zip = is_zip_sidecar_asset(target);
    let archive_path = staging_directory.join(if is_zip {
        "mihomo-download.zip"
    } else {
        "mihomo-download.gz"
    });
    let candidate_path = staging_directory.join("verge-mihomo-candidate");
    let _ = fs::remove_file(&candidate_path);

    let archive = fetcher.fetch(&target.download_url)?;
    fs::write(&archive_path, &archive).map_err(profile_fetch_error)?;
    if let Err(error) = target.verify_archive(&archive_path) {
        let _ = fs::remove_file(&archive_path);
        return Err(error);
    }

    let extracted = if is_zip {
        if !archive.starts_with(b"PK\x03\x04") {
            Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("expected a .zip archive for {}", target.asset),
            ))
        } else {
            extract_mihomo_zip_executable(&archive, MAX_MIHOMO_EXECUTABLE_BYTES)
        }
    } else if archive.starts_with(b"PK\x03\x04") {
        Err(AppError::new(
            ErrorCode::ValidationFailed,
            format!("unexpected .zip payload for gzip asset {}", target.asset),
        ))
    } else {
        let mut decoder = flate2::read::GzDecoder::new(Cursor::new(archive));
        let mut executable = Vec::new();
        decoder
            .by_ref()
            .take(MAX_MIHOMO_EXECUTABLE_BYTES as u64 + 1)
            .read_to_end(&mut executable)
            .map_err(profile_fetch_error)?;
        if executable.len() > MAX_MIHOMO_EXECUTABLE_BYTES {
            Err(AppError::new(
                ErrorCode::ValidationFailed,
                "decompressed Mihomo executable exceeds the size limit",
            ))
        } else {
            Ok(executable)
        }
    };
    let _ = fs::remove_file(&archive_path);
    let executable = extracted?;

    fs::write(&candidate_path, executable).map_err(profile_fetch_error)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(error) = fs::set_permissions(&candidate_path, fs::Permissions::from_mode(0o755))
        {
            let _ = fs::remove_file(&candidate_path);
            return Err(profile_fetch_error(error));
        }
    }
    if let Err(error) = target.verify_executable(&candidate_path) {
        let _ = fs::remove_file(&candidate_path);
        return Err(error);
    }
    Ok(candidate_path)
}

pub struct ProfileUpdateCoordinator<'a, C, F> {
    profiles: &'a mut FileProfileStore,
    core: &'a mut C,
    scheduler: &'a mut UpdateScheduler,
    fetcher: &'a mut F,
    runtime_credentials: Option<RuntimeCredentials>,
}

pub type ProfileUpdateOutcome = (ProfileId, Result<(), CommandFailure>);

impl<'a, C: CoreControl, F: ProfileFetcher> ProfileUpdateCoordinator<'a, C, F> {
    pub fn new(
        profiles: &'a mut FileProfileStore,
        core: &'a mut C,
        scheduler: &'a mut UpdateScheduler,
        fetcher: &'a mut F,
        runtime_credentials: Option<RuntimeCredentials>,
    ) -> Self {
        Self {
            profiles,
            core,
            scheduler,
            fetcher,
            runtime_credentials,
        }
    }

    pub fn update_manual(&mut self, id: &ProfileId, now: i64) -> Result<(), CommandFailure> {
        let job = self
            .scheduler
            .claim_manual(self.profiles, id)
            .map_err(no_recovery)?;
        self.run_job(job, now)
    }

    fn run_job(&mut self, job: ProfileUpdateJob, now: i64) -> Result<(), CommandFailure> {
        let fetched = self.fetcher.fetch(&job.url, job.user_agent.as_deref());
        let result = match fetched {
            Ok(fetched) => self.config().update_profile_source(
                &job.id,
                &fetched.yaml,
                now,
                Some(fetched.subscription),
            ),
            Err(cause) => Err(no_recovery(cause)),
        };
        let persistence_error = result.as_ref().err().and_then(|failure| {
            self.profiles
                .mark_update_failed(&job.id, now, &failure.cause)
                .err()
                .map(|error| CommandFailure {
                    cause: failure.cause.clone(),
                    recovery: RecoveryStatus::Failed { error },
                })
        });
        self.scheduler.finish(&job.id);
        if let Some(error) = persistence_error {
            return Err(error);
        }
        result
    }

    fn config(&mut self) -> ConfigCommandHandler<'_, C> {
        match self.runtime_credentials.clone() {
            Some(credentials) => ConfigCommandHandler::with_runtime_credentials(
                self.profiles,
                self.core,
                credentials,
            ),
            None => ConfigCommandHandler::new(self.profiles, self.core),
        }
    }
}

impl<'a, C: CoreControl> ProfileCommandHandler<'a, C> {
    pub fn new(
        profiles: &'a mut FileProfileStore,
        core: &'a mut C,
        runtime_credentials: Option<RuntimeCredentials>,
    ) -> Self {
        Self {
            profiles,
            core,
            runtime_credentials,
        }
    }

    pub fn execute(
        &mut self,
        command: AppCommand,
        now: i64,
    ) -> Result<AppCommandResult, CommandFailure> {
        let output = match command {
            AppCommand::GetProfileScript { .. }
            | AppCommand::SaveScriptDraft { .. }
            | AppCommand::PreviewProfileScript { .. }
            | AppCommand::SetProfileScript { .. }
            | AppCommand::SetScriptEnabled { .. }
            | AppCommand::PublishScriptDraft { .. }
            | AppCommand::UpdateProfileDetails { .. }
            | AppCommand::CheckTailscale
            | AppCommand::GetCoreNetworkSettings
            | AppCommand::UpdateCoreNetworkSettings { .. }
            | AppCommand::GetRuntimeSettings
            | AppCommand::GetApplicationSettings
            | AppCommand::GetHelperStatus
            | AppCommand::InstallHelper
            | AppCommand::UninstallHelper
            | AppCommand::UpdateApplicationSettings { .. }
            | AppCommand::UpdateSystemProxySettings { .. }
            | AppCommand::UpdateNetworkScenes { .. }
            | AppCommand::UpdateTailRemoteTargets { .. }
            | AppCommand::GetNetworkTestCache
            | AppCommand::SaveNetworkTestCache { .. }
            | AppCommand::GetRuntimeConfigYaml
            | AppCommand::RevealRuntimeConfig
            | AppCommand::GetMcpSnapshot
            | AppCommand::UpdateMcpSettings { .. }
            | AppCommand::RotateMcpStaticToken
            | AppCommand::RevokeMcpClient { .. }
            | AppCommand::ClearMcpAuditLog
            | AppCommand::ResolveMcpAuthRequest { .. }
            | AppCommand::ExportApplicationSettings { .. }
            | AppCommand::PreviewApplicationSettingsImport { .. }
            | AppCommand::ImportApplicationSettings { .. }
            | AppCommand::ResetApplicationSettingsScope { .. }
            | AppCommand::ExportDiagnostics { .. }
            | AppCommand::UpdateGeoData { .. }
            | AppCommand::ImportGeoData { .. }
            | AppCommand::UpdateMihomo { .. }
            | AppCommand::CheckUpdate { .. }
            | AppCommand::UpdateApplication { .. }
            | AppCommand::RestartApplication
            | AppCommand::QuitApplication
            | AppCommand::DismissTunFailureAlert
            | AppCommand::DismissStartupConfigQuarantine
            | AppCommand::GetNodeYaml { .. }
            | AppCommand::ListNodes { .. }
            | AppCommand::UpsertManualNode { .. }
            | AppCommand::SetNodeHidden { .. }
            | AppCommand::DeleteManualNode { .. }
            | AppCommand::CompareNodeRoutes { .. }
            | AppCommand::ProbeNodeIp { .. }
            | AppCommand::TestNodeDelay { .. }
            | AppCommand::ApplyWithPendingRules { .. }
            | AppCommand::ListRuleSets
            | AppCommand::SaveRuleSet { .. }
            | AppCommand::DeleteRuleSet { .. }
            | AppCommand::GetComposition { .. }
            | AppCommand::PreviewComposition { .. }
            | AppCommand::ComposeProfile { .. }
            | AppCommand::RegenerateComposedProfile { .. }
            | AppCommand::GetPipelineConfig { .. }
            | AppCommand::SavePipelineConfig { .. } => {
                return Err(no_recovery(AppError::new(
                    ErrorCode::InvalidInput,
                    "application settings are owned by the application backend",
                )));
            }
            AppCommand::MoveProfile { id, up } => {
                self.profiles.move_profile(&id, up).map_err(no_recovery)?;
                AppCommandOutput::Profiles {
                    profiles: self.profiles.list().to_vec(),
                    selected: self.profiles.selected().cloned(),
                }
            }
            AppCommand::ListProfiles => AppCommandOutput::Profiles {
                profiles: self.profiles.list().to_vec(),
                selected: self.profiles.selected().cloned(),
            },
            AppCommand::GetProfileYaml { id } => AppCommandOutput::ProfileYaml {
                yaml: self.profiles.yaml(&id).map_err(no_recovery)?,
                id,
            },
            AppCommand::ImportProfile {
                id,
                name,
                yaml,
                source,
                update_policy,
            } => {
                let profile = Profile::new(id, name, source, update_policy, now, None)
                    .map_err(no_recovery)?;
                self.profiles.import(profile, &yaml).map_err(no_recovery)?;
                AppCommandOutput::None
            }
            AppCommand::ImportRemoteProfile { .. } | AppCommand::UpdateRemoteProfile { .. } => {
                return Err(no_recovery(AppError::new(
                    ErrorCode::InvalidInput,
                    "remote profile commands require a profile fetcher",
                )));
            }
            AppCommand::SetProfileUpdatePolicy { id, update_policy } => {
                self.profiles
                    .set_update_policy(&id, update_policy, now)
                    .map_err(no_recovery)?;
                AppCommandOutput::None
            }
            AppCommand::SelectProfile { id } => {
                self.config().select_profile(&id, now)?;
                AppCommandOutput::None
            }
            AppCommand::UpdateProfileYaml { id, yaml } => {
                self.config().update_profile_yaml(&id, &yaml, now)?;
                AppCommandOutput::None
            }
            AppCommand::GetMergeConfig => AppCommandOutput::MergeConfigYaml {
                yaml: self.profiles.merge_yaml().map_err(no_recovery)?,
                enabled: Some(self.profiles.global_merge_enabled()),
            },
            AppCommand::GetProfileMergeConfig { id } => AppCommandOutput::ProfileMergeConfigYaml {
                yaml: self.profiles.profile_merge_yaml(&id).map_err(no_recovery)?,
                enabled: Some(self.profiles.profile_merge_enabled(&id)),
                id,
            },
            AppCommand::PreviewMergeConfig { id, yaml } => AppCommandOutput::MergedProfileYaml {
                yaml: self
                    .profiles
                    .preview_merge(&id, &yaml)
                    .map_err(no_recovery)?,
                id,
            },
            AppCommand::PreviewProfileMergeConfig { id, yaml } => {
                AppCommandOutput::MergedProfileYaml {
                    yaml: self
                        .profiles
                        .preview_profile_merge(&id, &yaml)
                        .map_err(no_recovery)?,
                    id,
                }
            }
            AppCommand::PreviewMergeDiff { id, yaml } => AppCommandOutput::MergePreviewDiff(
                self.profiles
                    .preview_merge_diff(&id, &yaml, "", &[])
                    .map_err(no_recovery)?,
            ),
            AppCommand::PreviewPinConnectionRule { request } => {
                let rule = request.build_rule().map_err(no_recovery)?;
                let selected = resolve_pin_target_profile(self.profiles, &request.target)
                    .map_err(no_recovery)?;
                let current_merge = self
                    .profiles
                    .profile_merge_yaml(&selected)
                    .map_err(no_recovery)?;
                let next_merge_yaml = crate::config::upsert_pinned_rule(&current_merge, &rule)
                    .map_err(no_recovery)?;
                let check = verify_profile_merge_pin_precedence(
                    self.profiles,
                    &selected,
                    &next_merge_yaml,
                    &rule,
                )
                .map_err(no_recovery)?;
                let mut summary = if check.script_prepended_ahead {
                    format!(
                        "Dry-run succeeded; active profile pipeline was not modified ({})",
                        crate::domain::SCRIPT_PRECEDENCE_NOTE
                    )
                } else {
                    "Dry-run succeeded; active profile pipeline was not modified".into()
                };
                if !self.profiles.profile_merge_enabled(&selected) {
                    summary.push_str(
                        " (Note: this profile's pipeline is currently disabled; the pinned rule will take effect once the pipeline is enabled.)",
                    );
                }
                return Ok(AppCommandResult {
                    output: AppCommandOutput::PinRulePreview {
                        rule,
                        next_merge_yaml,
                        profile_id: Some(selected),
                    },
                    summary,
                });
            }
            AppCommand::GetMergedProfileYaml { id } => AppCommandOutput::MergedProfileYaml {
                yaml: self.profiles.merged_yaml(&id).map_err(no_recovery)?,
                id,
            },
            AppCommand::AuditRuntimeConfig => AppCommandOutput::RuntimeConfigAudit(None),
            AppCommand::GetRecentLogs { .. } => AppCommandOutput::RecentLogs(Vec::new()),
            AppCommand::UpdateMergeConfig { yaml } => {
                self.config().update_merge_config(&yaml, now)?;
                AppCommandOutput::None
            }
            AppCommand::SetMergeEnabled { enabled } => {
                self.config().set_merge_enabled(enabled, now)?;
                AppCommandOutput::None
            }
            AppCommand::UpdateProfileMergeConfig { id, yaml } => {
                self.config().update_profile_merge_config(&id, &yaml, now)?;
                AppCommandOutput::None
            }
            AppCommand::SetProfileMergeEnabled { id, enabled } => {
                self.config().set_profile_merge_enabled(&id, enabled, now)?;
                AppCommandOutput::None
            }
            AppCommand::PinConnectionRule { request } => {
                let (selected, rule, _, _, script_prepended_ahead) =
                    self.config().pin_connection_rule(&request, now)?;
                let pipeline_enabled = self.profiles.profile_merge_enabled(&selected);
                let mut summary = if script_prepended_ahead {
                    format!(
                        "Pinned connection rule to active profile pipeline ({})",
                        crate::domain::SCRIPT_PRECEDENCE_NOTE
                    )
                } else {
                    "Pinned connection rule to active profile pipeline".into()
                };
                if !pipeline_enabled {
                    summary.push_str(
                        " (Note: this profile's pipeline is currently disabled; the rule was saved to verge-pinned-routes and will take effect once the pipeline is enabled.)",
                    );
                }
                let enabled = Some(pipeline_enabled);
                return Ok(AppCommandResult {
                    output: AppCommandOutput::PinnedRule {
                        rule,
                        profile_id: Some(selected),
                        enabled,
                    },
                    summary,
                });
            }
            AppCommand::UndoLastPinnedRule => {
                return Err(no_recovery(AppError::new(
                    ErrorCode::InvalidInput,
                    "undo last pinned rule is owned by the daemon session",
                )));
            }
            AppCommand::DeleteProfile { id } => {
                if self.profiles.selected() == Some(&id) {
                    return Err(no_recovery(AppError::new(
                        ErrorCode::Conflict,
                        "select another profile before deleting the active profile",
                    )));
                }
                self.profiles.delete(&id).map_err(no_recovery)?;
                AppCommandOutput::None
            }
        };
        Ok(AppCommandResult {
            output,
            summary: "Profile command completed".into(),
        })
    }

    fn config(&mut self) -> ConfigCommandHandler<'_, C> {
        match self.runtime_credentials.clone() {
            Some(credentials) => ConfigCommandHandler::with_runtime_credentials(
                self.profiles,
                self.core,
                credentials,
            ),
            None => ConfigCommandHandler::new(self.profiles, self.core),
        }
    }
}

fn no_recovery(cause: AppError) -> CommandFailure {
    CommandFailure {
        cause,
        recovery: RecoveryStatus::NotNeeded,
    }
}

pub(crate) fn yaml_has_proxy_target(yaml: &str, target: &str) -> bool {
    let Ok(doc) = serde_yaml::from_str::<serde_yaml::Value>(yaml) else {
        return false;
    };
    for section in ["proxy-groups", "proxies"] {
        if let Some(entries) = doc[section].as_sequence()
            && entries.iter().any(|entry| {
                entry
                    .get("name")
                    .and_then(serde_yaml::Value::as_str)
                    .is_some_and(|name| name == target)
            })
        {
            return true;
        }
    }
    false
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct PinPrecedenceCheck {
    /// True when an enabled Global Script or Profile Script prepended or reordered rules ahead of
    /// the newly pinned rule in the post-script compiled YAML. This is a soft informational warning
    /// and never blocks saving.
    pub script_prepended_ahead: bool,
}

/// Resolve and validate the target profile for `PinConnectionRule`.
/// All pinned rules (both built-in policies like `DIRECT`/`REJECT` and proxy groups) are written to
/// the currently active profile's Profile Merge (`profile-merges/<id>.yaml`) and validated solely
/// against the active profile.
pub(crate) fn resolve_pin_target_profile(
    profiles: &FileProfileStore,
    target: &str,
) -> Result<ProfileId, AppError> {
    let target = crate::domain::validate_rule_target(target)?;
    if profiles.list().is_empty() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "no profiles imported; import and select a profile before pinning a rule",
        ));
    }
    let selected = profiles.selected().cloned().ok_or_else(|| {
        AppError::new(
            ErrorCode::InvalidInput,
            "no active profile selected; activate a profile before pinning a rule",
        )
    })?;
    if crate::domain::is_builtin_rule_target(&target) {
        return Ok(selected);
    }
    let profile = profiles
        .list()
        .iter()
        .find(|item| item.id == selected)
        .ok_or_else(|| AppError::new(ErrorCode::NotFound, "active profile not found"))?;
    let merged_yaml = profiles.merged_yaml(&selected)?;
    if !yaml_has_proxy_target(&merged_yaml, &target) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!(
                "proxy target '{target}' is not defined in active profile '{}'",
                profile.name
            ),
        ));
    }
    Ok(selected)
}

/// Verify top precedence BEFORE scripts (`Subscription Source -> Global Merge -> Profile Merge`),
/// compile the full post-script preview to validate script execution, and return a non-blocking
/// warning flag if enabled scripts prepended other rules ahead of `expected_rule`.
pub(crate) fn verify_profile_merge_pin_precedence(
    profiles: &FileProfileStore,
    id: &ProfileId,
    next_profile_merge_yaml: &str,
    expected_rule: &str,
) -> Result<PinPrecedenceCheck, AppError> {
    let pre_script = profiles.preview_profile_merge_pre_script(id, next_profile_merge_yaml)?;
    if first_rule(&pre_script) != Some(expected_rule) {
        return Err(AppError::new(
            ErrorCode::Conflict,
            "pinned rule did not take top precedence in pre-script merged configuration",
        ));
    }
    let (post_script, _rendered) =
        profiles.preview_profile_merge_compiled(id, next_profile_merge_yaml)?;
    let has_enabled_script =
        profiles.script(None)?.active.is_some() || profiles.script(Some(id))?.active.is_some();
    let script_prepended_ahead =
        has_enabled_script && first_rule(&post_script) != Some(expected_rule);
    Ok(PinPrecedenceCheck {
        script_prepended_ahead,
    })
}

fn first_rule(doc: &serde_yaml::Value) -> Option<&str> {
    doc["rules"]
        .as_sequence()
        .and_then(|rules| rules.first())
        .and_then(serde_yaml::Value::as_str)
}

#[cfg(test)]
mod tests {
    use std::{
        collections::VecDeque,
        fs,
        io::Write as _,
        net::TcpListener,
        path::PathBuf,
        thread,
        time::{SystemTime, UNIX_EPOCH},
    };

    use crate::config::{Profile, ProfileSource, UpdatePolicy};
    use crate::domain::ErrorCode;

    use super::*;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "verge-application-{name}-{}-{nonce}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[derive(Default)]
    struct FakeCore {
        start: VecDeque<Result<(), AppError>>,
        stop: VecDeque<Result<(), AppError>>,
        validation: VecDeque<Result<(), AppError>>,
        apply: VecDeque<Result<(), AppError>>,
        health: VecDeque<Result<(), AppError>>,
        applied_yaml: Vec<String>,
        validated_yaml: Vec<String>,
        stop_calls: usize,
        start_calls: usize,
    }

    impl CoreControl for FakeCore {
        fn validate_candidate(&mut self, path: &Path) -> Result<(), AppError> {
            self.validation.pop_front().unwrap_or(Ok(()))?;
            self.validated_yaml.push(fs::read_to_string(path).unwrap());
            Ok(())
        }

        fn apply_config(&mut self, path: &Path) -> Result<(), AppError> {
            self.applied_yaml.push(fs::read_to_string(path).unwrap());
            self.apply.pop_front().unwrap_or(Ok(()))
        }

        fn start(&mut self) -> Result<(), AppError> {
            self.start_calls += 1;
            self.start.pop_front().unwrap_or(Ok(()))
        }

        fn health(&mut self) -> Result<(), AppError> {
            self.health.pop_front().unwrap_or(Ok(()))
        }

        fn stop(&mut self) -> Result<(), AppError> {
            self.stop_calls += 1;
            self.stop.pop_front().unwrap_or(Ok(()))
        }
    }

    fn failure(message: &str) -> AppError {
        AppError::new(ErrorCode::CoreUnavailable, message)
    }

    fn sha256(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        hex::encode(Sha256::digest(bytes))
    }

    #[test]
    fn mihomo_artifact_update_commits_only_after_health_check() {
        let directory = TestDir::new("mihomo-artifact-success");
        let candidate = directory.0.join("candidate");
        let active = directory.0.join("verge-mihomo");
        fs::write(&candidate, b"new binary").unwrap();
        fs::write(&active, b"old binary").unwrap();
        let mut core = FakeCore::default();

        update_mihomo_artifact(&mut core, &candidate, &active, &sha256(b"new binary")).unwrap();

        assert_eq!(fs::read(&active).unwrap(), b"new binary");
        assert!(!active.with_extension("previous").exists());
        assert_eq!(core.stop_calls, 1);
        assert_eq!(core.start_calls, 1);
    }

    #[test]
    fn unhealthy_mihomo_artifact_restores_and_restarts_previous_binary() {
        let directory = TestDir::new("mihomo-artifact-rollback");
        let candidate = directory.0.join("candidate");
        let active = directory.0.join("verge-mihomo");
        fs::write(&candidate, b"bad binary").unwrap();
        fs::write(&active, b"old binary").unwrap();
        let mut core = FakeCore::default();
        core.health.push_back(Err(failure("new binary unhealthy")));
        core.health.push_back(Ok(()));

        let error = update_mihomo_artifact(&mut core, &candidate, &active, &sha256(b"bad binary"))
            .unwrap_err();

        assert_eq!(error.cause.message, "new binary unhealthy");
        assert_eq!(error.recovery, RecoveryStatus::Restored);
        assert_eq!(fs::read(&active).unwrap(), b"old binary");
        assert_eq!(core.stop_calls, 2);
        assert_eq!(core.start_calls, 2);
    }

    #[test]
    fn rejected_mihomo_digest_restarts_untouched_binary() {
        let directory = TestDir::new("mihomo-artifact-digest");
        let candidate = directory.0.join("candidate");
        let active = directory.0.join("verge-mihomo");
        fs::write(&candidate, b"candidate").unwrap();
        fs::write(&active, b"old binary").unwrap();
        let mut core = FakeCore::default();

        let error =
            update_mihomo_artifact(&mut core, &candidate, &active, &"0".repeat(64)).unwrap_err();

        assert_eq!(error.cause.code, ErrorCode::ValidationFailed);
        assert_eq!(error.recovery, RecoveryStatus::Restored);
        assert_eq!(fs::read(&active).unwrap(), b"old binary");
        assert_eq!(core.start_calls, 1);
    }

    #[test]
    fn merge_draft_preview_does_not_save_or_change_runtime() {
        let directory = TestDir::new("merge-draft");
        let (store, first, _) = store_with_profiles(&directory.0);
        let saved = store.merge_yaml().unwrap();
        let draft = "mode: global\n";
        let preview: serde_yaml::Value =
            serde_yaml::from_str(&store.preview_merge(&first, draft).unwrap()).unwrap();
        assert_eq!(preview["mode"].as_str(), Some("global"));
        assert_eq!(store.merge_yaml().unwrap(), saved);
        let effective: serde_yaml::Value =
            serde_yaml::from_str(&store.merged_yaml(&first).unwrap()).unwrap();
        assert_eq!(effective["mode"].as_str(), Some("rule"));
        assert!(store.preview_merge(&first, "rules: [broken]").is_err());
    }

    #[test]
    fn profile_order_persists_and_preserves_selection() {
        let directory = TestDir::new("profile-order");
        let (mut store, first, second) = store_with_profiles(&directory.0);
        let selected = store.selected().cloned();
        store.move_profile(&second, true).unwrap();
        assert_eq!(store.list()[0].id, second);
        store.move_profile(&second, true).unwrap();
        let reopened = FileProfileStore::open(&directory.0).unwrap();
        assert_eq!(reopened.list()[0].id, second);
        assert_eq!(reopened.list()[1].id, first);
        assert_eq!(reopened.selected().cloned(), selected);
        assert!(
            store
                .move_profile(&ProfileId::parse("missing").unwrap(), true)
                .is_err()
        );
    }

    #[test]
    fn geo_artifact_reload_failure_restores_previous_data() {
        let directory = TestDir::new("geo-artifact-rollback");
        let candidate = directory.0.join("candidate.mmdb");
        let active = directory.0.join("Country.mmdb");
        let config = directory.0.join("config.yaml");
        fs::write(&candidate, b"bad geo").unwrap();
        fs::write(&active, b"old geo").unwrap();
        fs::write(&config, b"mode: rule\n").unwrap();
        let mut core = FakeCore::default();
        core.apply.push_back(Err(failure("reload failed")));
        core.apply.push_back(Ok(()));

        let error =
            update_geo_artifact(&mut core, &candidate, &active, &sha256(b"bad geo"), &config)
                .unwrap_err();

        assert_eq!(error.cause.message, "reload failed");
        assert_eq!(error.recovery, RecoveryStatus::Restored);
        assert_eq!(fs::read(&active).unwrap(), b"old geo");
        assert_eq!(core.applied_yaml.len(), 2);
    }

    fn store_with_profiles(directory: &Path) -> (FileProfileStore, ProfileId, ProfileId) {
        let mut store = FileProfileStore::open(directory).unwrap();
        let first = ProfileId::parse("first").unwrap();
        let second = ProfileId::parse("second").unwrap();
        for (id, name, yaml) in [
            (&first, "First", "mode: rule\n"),
            (&second, "Second", "mode: direct\n"),
        ] {
            let profile = Profile::new(
                id.clone(),
                name,
                ProfileSource::Local,
                UpdatePolicy::Manual,
                1_000,
                None,
            )
            .unwrap();
            store.import(profile, yaml).unwrap();
        }
        store.select(&first).unwrap();
        (store, first, second)
    }

    #[test]
    fn network_update_rolls_back_validation_health_and_proxy_failures() {
        for stage in ["validation", "health", "proxy"] {
            let directory = TestDir::new(stage);
            let (mut store, id, _) = store_with_profiles(&directory.0);
            let mut core = FakeCore::default();
            if stage == "validation" {
                core.validation.push_back(Err(failure("invalid candidate")));
            }
            if stage == "health" {
                core.health.push_back(Err(failure("unhealthy")));
            }
            let credentials = RuntimeCredentials {
                controller: "127.0.0.1:12345".parse().unwrap(),
                secret: "test".into(),
            };
            let original = store
                .materialize_runtime(&id, credentials.controller, &credentials.secret)
                .unwrap();
            let before = fs::read_to_string(&original).unwrap();
            let result =
                ConfigCommandHandler::with_runtime_credentials(&mut store, &mut core, credentials)
                    .update_network_settings(crate::domain::CoreNetworkSettings::default(), |_| {
                        if stage == "proxy" {
                            Err(failure("proxy remap failed"))
                        } else {
                            Ok(())
                        }
                    });
            assert!(result.is_err());
            assert!(store.network_override().is_none());
            assert!(
                FileProfileStore::open(&directory.0)
                    .unwrap()
                    .network_override()
                    .is_none()
            );
            assert_eq!(fs::read_to_string(original).unwrap(), before);
        }
    }

    #[test]
    fn script_candidates_validate_apply_and_rollback_without_rerunning_js() {
        let directory = TestDir::new("script-rollback");
        let (mut store, first, _) = store_with_profiles(&directory.0);
        let script = "function main(c){c.random=Math.random();return c}";
        store
            .set_script(
                Some(&first),
                &crate::script::ProfileScript {
                    draft: script.into(),
                    active: Some(script.into()),
                    ..Default::default()
                },
            )
            .unwrap();
        let credentials = RuntimeCredentials {
            controller: "127.0.0.1:9090".parse().unwrap(),
            secret: "test".into(),
        };
        let runtime = store
            .materialize_runtime(&first, credentials.controller, &credentials.secret)
            .unwrap();
        let previous = fs::read_to_string(&runtime).unwrap();
        let mut core = FakeCore::default();
        core.health.push_back(Err(failure("health failed")));
        let result = ConfigCommandHandler::with_runtime_credentials(
            &mut store,
            &mut core,
            credentials.clone(),
        )
        .update_profile_yaml(&first, "mode: global\n", 1);
        assert!(result.is_err());
        assert_eq!(core.validated_yaml[0], core.applied_yaml[0]);
        assert_eq!(core.applied_yaml[1], previous);
        // Many rejected source candidates must not evict the old runtime artifact.
        for i in 0..8 {
            core.validation.push_back(Err(failure("reject")));
            assert!(
                ConfigCommandHandler::with_runtime_credentials(
                    &mut store,
                    &mut core,
                    credentials.clone()
                )
                .update_profile_yaml(&first, &format!("mode: rule\nprobe: {i}\n"), 2)
                .is_err()
            );
        }
        let after = store
            .materialize_runtime(&first, credentials.controller, &credentials.secret)
            .unwrap();
        assert_eq!(fs::read_to_string(after).unwrap(), previous);
    }

    #[test]
    fn healthy_candidate_is_committed_and_selected() {
        let directory = TestDir::new("success");
        let (mut store, _, second) = store_with_profiles(&directory.0);
        let mut core = FakeCore::default();
        let mut handler = ConfigCommandHandler::new(&mut store, &mut core);

        let result = handler
            .apply_profile_yaml(&second, "mode: global\n", 2_000)
            .unwrap();

        assert_eq!(result.selected, second);
        assert_eq!(store.selected(), Some(&second));
        assert_eq!(store.yaml(&second).unwrap(), "mode: global\n");
    }

    #[test]
    fn profile_commands_list_import_and_read_yaml() {
        let directory = TestDir::new("profile-commands");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let mut core = FakeCore::default();
        let id = ProfileId::parse("local").unwrap();
        let mut handler = ProfileCommandHandler::new(&mut store, &mut core, None);

        handler
            .execute(
                AppCommand::ImportProfile {
                    id: id.clone(),
                    name: "Local".into(),
                    yaml: "mode: rule\n".into(),
                    source: crate::domain::ProfileSource::Local,
                    update_policy: crate::domain::UpdatePolicy::Manual,
                },
                100,
            )
            .unwrap();
        let listed = handler.execute(AppCommand::ListProfiles, 100).unwrap();
        assert!(matches!(
            listed.output,
            AppCommandOutput::Profiles { profiles, selected: None } if profiles.len() == 1
        ));
        let yaml = handler
            .execute(AppCommand::GetProfileYaml { id: id.clone() }, 100)
            .unwrap();
        assert!(matches!(
            yaml.output,
            AppCommandOutput::ProfileYaml { id: output_id, yaml }
                if output_id == id && yaml == "mode: rule\n"
        ));
    }

    #[test]
    fn application_owned_commands_are_rejected_by_profile_handler() {
        let directory = TestDir::new("app-owned-commands");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let mut core = FakeCore::default();
        let mut handler = ProfileCommandHandler::new(&mut store, &mut core, None);
        for command in [
            AppCommand::ExportApplicationSettings {
                destination: "/tmp/settings.json".into(),
            },
            AppCommand::PreviewApplicationSettingsImport {
                source: "/tmp/settings.json".into(),
            },
            AppCommand::ImportApplicationSettings {
                source: "/tmp/settings.json".into(),
            },
            AppCommand::ResetApplicationSettingsScope {
                scope: crate::domain::SettingsScope::Appearance,
            },
        ] {
            let error = handler.execute(command, 100).unwrap_err();
            assert_eq!(error.cause.code, ErrorCode::InvalidInput);
        }
    }

    #[test]
    fn profile_select_and_update_apply_injected_runtime_config() {
        let directory = TestDir::new("profile-runtime");
        let (mut store, _, second) = store_with_profiles(&directory.0);
        let mut core = FakeCore::default();
        let credentials = RuntimeCredentials {
            controller: "127.0.0.1:45678".parse().unwrap(),
            secret: "runtime-secret".into(),
        };
        let mut handler = ProfileCommandHandler::new(&mut store, &mut core, Some(credentials));

        handler
            .execute(AppCommand::SelectProfile { id: second.clone() }, 200)
            .unwrap();
        handler
            .execute(
                AppCommand::UpdateProfileYaml {
                    id: second.clone(),
                    yaml: "mode: global\n".into(),
                },
                201,
            )
            .unwrap();

        assert_eq!(store.selected(), Some(&second));
        assert_eq!(store.yaml(&second).unwrap(), "mode: global\n");
        assert!(core.applied_yaml.iter().all(|yaml| {
            yaml.contains("external-controller: 127.0.0.1:45678")
                && yaml.contains("secret: runtime-secret")
        }));
        assert!(core.validated_yaml.iter().all(|yaml| {
            yaml.contains("external-controller: 127.0.0.1:45678")
                && yaml.contains("secret: runtime-secret")
        }));
    }

    #[test]
    fn updating_inactive_profile_validates_without_switching_runtime() {
        let directory = TestDir::new("inactive-update");
        let (mut store, first, second) = store_with_profiles(&directory.0);
        let mut core = FakeCore::default();
        let mut handler = ProfileCommandHandler::new(
            &mut store,
            &mut core,
            Some(RuntimeCredentials {
                controller: "127.0.0.1:45678".parse().unwrap(),
                secret: "runtime-secret".into(),
            }),
        );

        handler
            .execute(
                AppCommand::UpdateProfileYaml {
                    id: second.clone(),
                    yaml: "mode: global\n".into(),
                },
                300,
            )
            .unwrap();

        assert_eq!(store.selected(), Some(&first));
        assert_eq!(store.yaml(&second).unwrap(), "mode: global\n");
        assert!(core.applied_yaml.is_empty());
        assert_eq!(core.validated_yaml.len(), 1);
        assert!(core.validated_yaml[0].contains("secret: runtime-secret"));
    }

    struct FakeFetcher {
        responses: VecDeque<Result<FetchedProfile, AppError>>,
    }

    impl ProfileFetcher for FakeFetcher {
        fn fetch(
            &mut self,
            _url: &str,
            _user_agent: Option<&str>,
        ) -> Result<FetchedProfile, AppError> {
            self.responses.pop_front().unwrap()
        }
    }

    #[test]
    fn remote_update_uses_same_transaction_and_records_retry_after_failure() {
        let directory = TestDir::new("remote-update");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("remote").unwrap();
        store
            .import(
                Profile::new(
                    id.clone(),
                    "Remote",
                    ProfileSource::Remote {
                        url: "https://example.com/profile.yaml".into(),
                    },
                    UpdatePolicy::Interval { seconds: 300 },
                    100,
                    None,
                )
                .unwrap(),
                "mode: rule\n",
            )
            .unwrap();
        let mut core = FakeCore::default();
        let mut scheduler = UpdateScheduler::default();
        let mut fetcher = FakeFetcher {
            responses: VecDeque::from([Err(failure("offline")), Ok("mode: global\n".into())]),
        };

        let first = ProfileUpdateCoordinator::new(
            &mut store,
            &mut core,
            &mut scheduler,
            &mut fetcher,
            None,
        )
        .update_manual(&id, 200)
        .unwrap_err();
        assert_eq!(first.cause.message, "offline");
        assert_eq!(store.list()[0].next_update_at, Some(260));

        ProfileUpdateCoordinator::new(&mut store, &mut core, &mut scheduler, &mut fetcher, None)
            .update_manual(&id, 201)
            .unwrap();
        assert_eq!(store.yaml(&id).unwrap(), "mode: global\n");
        assert_eq!(store.list()[0].consecutive_failures, 0);
        assert_eq!(store.list()[0].last_error, None);
    }

    fn serve_once(body: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 1024];
            let _ = stream.read(&mut request);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        });
        format!("http://{address}/profile.yaml")
    }

    #[test]
    fn http_profile_fetcher_enforces_protocol_and_size_limit() {
        let mut fetcher = ReqwestProfileFetcher::new(Duration::from_secs(2), 64).unwrap();
        assert_eq!(
            fetcher
                .fetch(&serve_once("mode: rule\n"), None)
                .unwrap()
                .yaml,
            "mode: rule\n"
        );
        assert_eq!(
            fetcher
                .fetch("file:///tmp/profile.yaml", None)
                .unwrap_err()
                .code,
            ErrorCode::InvalidInput
        );
        let mut limited = ReqwestProfileFetcher::new(Duration::from_secs(2), 4).unwrap();
        assert_eq!(
            limited
                .fetch(&serve_once("mode: rule\n"), None)
                .unwrap_err()
                .code,
            ErrorCode::ValidationFailed
        );
    }

    fn serve_custom_response(
        status_line: &'static str,
        extra_headers: &'static str,
        body: Vec<u8>,
    ) -> (String, std::sync::mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 4096];
            let read = stream.read(&mut request).unwrap_or(0);
            let _ = tx.send(String::from_utf8_lossy(&request[..read]).into_owned());
            let header = format!(
                "HTTP/1.1 {status_line}\r\n{extra_headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(header.as_bytes()).unwrap();
            stream.write_all(&body).unwrap();
        });
        (format!("http://{address}/profile.yaml"), rx)
    }

    #[test]
    fn fetch_subscription_usage_ignores_unknown_invalid_and_overflowing_fields() {
        let mut fetcher = ReqwestProfileFetcher::new(Duration::from_secs(2), 1024).unwrap();
        for (headers, used_bytes, total_bytes, expires_at) in [
            (
                "Subscription-Userinfo: Download=40; upload = 2; TOTAL=100; expire=1800000000; unknown=8\r\n",
                Some(42),
                Some(100),
                Some(1800000000),
            ),
            (
                "subscription-userinfo: upload=0; download=0; total=0; expire=0\r\n",
                Some(0),
                None,
                None,
            ),
            (
                "Subscription-Userinfo: upload=18446744073709551615; download=1; total=30; expire=1800000000000\r\n",
                None,
                Some(30),
                None,
            ),
            (
                "Subscription-Userinfo: upload=bad; download=3; total=-1; expire=1800000000\r\n",
                None,
                None,
                Some(1800000000),
            ),
            ("", None, None, None),
        ] {
            let (url, _) = serve_custom_response("200 OK", headers, b"mode: rule\n".to_vec());
            let fetch = fetcher.fetch(&url, None).unwrap();
            assert_eq!(fetch.yaml, "mode: rule\n");
            assert_eq!(
                fetch.subscription,
                SubscriptionUsage {
                    used_bytes,
                    total_bytes,
                    expires_at
                }
            );
        }
    }

    #[test]
    fn http_profile_fetcher_sends_clash_mihomo_headers_and_supports_custom_ua() {
        let mut fetcher = ReqwestProfileFetcher::new(Duration::from_secs(2), 1024).unwrap();

        let (url, rx) = serve_custom_response(
            "200 OK",
            "Content-Type: text/yaml; charset=utf-8\r\n",
            b"\xEF\xBB\xBFmode: rule\n".to_vec(),
        );
        assert_eq!(fetcher.fetch(&url, None).unwrap().yaml, "mode: rule\n");
        let req = rx.recv().unwrap().to_ascii_lowercase();
        assert!(req.contains("user-agent: clash-verge/v2.2.3 mihomo/1.19"));
        assert!(req.contains("accept: application/yaml"));

        let (url, rx) = serve_custom_response("200 OK", "", b"mode: global\n".to_vec());
        assert_eq!(
            fetcher
                .fetch(&url, Some("  CustomClash/3.0  "))
                .unwrap()
                .yaml,
            "mode: global\n"
        );
        let req = rx.recv().unwrap().to_ascii_lowercase();
        assert!(req.contains("user-agent: customclash/3.0"));
    }

    #[test]
    fn http_profile_fetcher_rejects_non_2xx_html_base64_empty_and_plain_text() {
        let mut fetcher = ReqwestProfileFetcher::new(Duration::from_secs(2), 4096).unwrap();

        let (url, _) = serve_custom_response("403 Forbidden", "", b"denied".to_vec());
        let err = fetcher.fetch(&url, None).unwrap_err();
        assert_eq!(err.code, ErrorCode::CoreUnavailable);
        assert!(err.message.contains("HTTP 403"));

        let (url, _) = serve_custom_response(
            "200 OK",
            "Content-Type: text/html; charset=utf-8\r\n",
            b"<!DOCTYPE html><html><body>Cloudflare</body></html>".to_vec(),
        );
        let err = fetcher.fetch(&url, None).unwrap_err();
        assert_eq!(err.code, ErrorCode::ValidationFailed);
        assert!(err.message.contains("HTML"));

        let (url, _) = serve_custom_response(
            "200 OK",
            "Content-Type: text/plain\r\n",
            b"dm1lc3M6Ly9leUoySWpvaU1pSXNJbkJ6SWpvaVZHVnpkQ0o5Cg==".to_vec(),
        );
        let err = fetcher.fetch(&url, None).unwrap_err();
        assert_eq!(err.code, ErrorCode::ValidationFailed);
        assert!(err.message.contains("Base64"));

        let (url, _) = serve_custom_response("200 OK", "", b"   \n".to_vec());
        let err = fetcher.fetch(&url, None).unwrap_err();
        assert_eq!(err.code, ErrorCode::ValidationFailed);
        assert!(err.message.contains("为空"));

        let (url, _) = serve_custom_response(
            "200 OK",
            "",
            b"Subscription expired (token=SECRET_BODY_SNIPPET_12345)".to_vec(),
        );
        let err = fetcher.fetch(&url, None).unwrap_err();
        assert_eq!(err.code, ErrorCode::ValidationFailed);
        assert!(err.message.contains("纯文本"));
        assert!(!err.message.contains("SECRET_BODY_SNIPPET_12345"));
        assert!(!err.message.contains("Subscription expired"));

        let (url, _) = serve_custom_response(
            "200 OK",
            "Content-Type: text/plain\r\n",
            b"error: invalid token SECRET_YAML_MAP_123\n".to_vec(),
        );
        let err = fetcher.fetch(&url, None).unwrap_err();
        assert_eq!(err.code, ErrorCode::ValidationFailed);
        assert!(err.message.contains("Clash/Mihomo"));
        assert!(!err.message.contains("SECRET_YAML_MAP_123"));

        // HTTP 200 JSON error objects must be rejected regardless of Content-Type (including text/plain & problem+json),
        // and must never echo response body fragments.
        for content_type in [
            "Content-Type: application/json\r\n",
            "Content-Type: text/plain\r\n",
            "Content-Type: application/problem+json\r\n",
        ] {
            let (url, _) = serve_custom_response(
                "200 OK",
                content_type,
                br#"{"code":403,"message":"invalid token SECRET_JSON_999"}"#.to_vec(),
            );
            let err = fetcher.fetch(&url, None).unwrap_err();
            assert_eq!(err.code, ErrorCode::ValidationFailed);
            assert!(err.message.contains("JSON"));
            assert!(!err.message.contains("SECRET_JSON_999"));
            assert!(!err.message.contains("invalid token"));
        }

        // Valid Clash YAML mislabeled as text/html must be accepted based on body structure.
        let (url, _) = serve_custom_response(
            "200 OK",
            "Content-Type: text/html; charset=utf-8\r\n",
            b"mode: rule\nproxies: []\n".to_vec(),
        );
        assert_eq!(
            fetcher.fetch(&url, None).unwrap().yaml,
            "mode: rule\nproxies: []\n"
        );

        // Failed reqwest transport errors must strip the subscription URL and query tokens.
        let unused_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let closed_addr = unused_listener.local_addr().unwrap();
        drop(unused_listener);
        let secret_url = format!("http://{closed_addr}/api/subscribe?token=SUPER_SECRET_TOKEN_XYZ");
        let err = fetcher.fetch(&secret_url, None).unwrap_err();
        assert_eq!(err.code, ErrorCode::CoreUnavailable);
        assert!(!err.message.contains("SUPER_SECRET_TOKEN_XYZ"));
        assert!(!err.message.contains("/api/subscribe"));
        assert!(!err.message.contains("token="));
    }

    #[test]
    fn http_profile_fetcher_decompresses_gzip_yaml() {
        use flate2::{Compression, write::GzEncoder};

        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(b"mode: rule\nproxies: []\n").unwrap();
        let compressed = encoder.finish().unwrap();
        let (url, _) = serve_custom_response("200 OK", "Content-Encoding: gzip\r\n", compressed);
        let mut fetcher = ReqwestProfileFetcher::new(Duration::from_secs(2), 4096).unwrap();
        assert_eq!(
            fetcher.fetch(&url, None).unwrap().yaml,
            "mode: rule\nproxies: []\n"
        );
    }

    // Static self-signed ECDSA P-256 test CA + IP:127.0.0.1 leaf certificate
    // (DER base64, valid 2027-01-02 to 2126-12-09) used only by local TLS 1.3 tests.
    const TEST_TLS13_CA_CERT_DER_B64: &str = concat!(
        "MIIBdjCCARygAwIBAgIUBDH1qZ8n/LQOLnf+kbK3jDCNMJkwCgYIKoZIzj0EAwIw",
        "GDEWMBQGA1UEAwwNdmVyZ2UtdGVzdC1jYTAgFw0yNzAxMDIwODU3MTVaGA8yMTI2",
        "MTIwOTA4NTcxNVowGDEWMBQGA1UEAwwNdmVyZ2UtdGVzdC1jYTBZMBMGByqGSM49",
        "AgEGCCqGSM49AwEHA0IABPnBXFhgTZJNRc2DeCWcmQeq+/pgBgge6Io2Qt4p1Wtk",
        "Rrh1lf5fp6MQ724R4FUiVYL+DC/4+nnewtqxSBjRcVqjQjBAMA8GA1UdEwEB/wQF",
        "MAMBAf8wDgYDVR0PAQH/BAQDAgEGMB0GA1UdDgQWBBTJ7VLJg05gS8G9aUBU0B62",
        "enfA4zAKBggqhkjOPQQDAgNIADBFAiEA+PErwLwlTlP1JXgrpWFlcrueR0USHtNs",
        "eNi+Ee3EiqMCIBHvLq3cxEKogmJPkZ+YA9vkBvzW8mKH56NoLY+0Ggow",
    );
    const TEST_TLS13_LEAF_CERT_DER_B64: &str = concat!(
        "MIIBdTCCARygAwIBAgIUOZvooDUXHCQg4lVLHCYmR8HcrW0wCgYIKoZIzj0EAwIw",
        "GDEWMBQGA1UEAwwNdmVyZ2UtdGVzdC1jYTAgFw0yNzAxMDIwODU3MTVaGA8yMTI2",
        "MTIwOTA4NTcxNVowFDESMBAGA1UEAwwJMTI3LjAuMC4xMFkwEwYHKoZIzj0CAQYI",
        "KoZIzj0DAQcDQgAEsfO9X4M7vjfya7xta7attiGGrPLJOpfESJW0oTFGWGorH+4G",
        "vnlbYqcxwrbnr7zm9d0HnNuVGIcw3QokHcwjYqNGMEQwDAYDVR0TAQH/BAIwADAO",
        "BgNVHQ8BAf8EBAMCB4AwEwYDVR0lBAwwCgYIKwYBBQUHAwEwDwYDVR0RBAgwBocE",
        "fwAAATAKBggqhkjOPQQDAgNHADBEAiAfcFkGv3z56XGh7/2WxuONJbnjlJcOZLwe",
        "MOLk2HY1tQIgcHVLkJwdHuVuF64agSV7w8ypLpa8t7ErTzuZbcOKYhQ=",
    );
    const TEST_TLS13_LEAF_KEY_PKCS8_DER_B64: &str = concat!(
        "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgjdyomIUPN3BYWCZg",
        "vVKn/vKMPvkRk4nlgmW25k5YTtWhRANCAASx871fgzu+N/JrvG1rtq22IYas8sk6",
        "l8RIlbShMUZYaisf7ga+eVtipzHCtuevvOb13Qec25UYhzDdCiQdzCNi",
    );

    fn serve_tls13_only_response(body: &'static str) -> (String, thread::JoinHandle<()>) {
        use base64::Engine as _;
        use rustls_pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
        use std::sync::Arc;

        let engine = base64::engine::general_purpose::STANDARD;
        let leaf_der = engine.decode(TEST_TLS13_LEAF_CERT_DER_B64).unwrap();
        let key_der = engine.decode(TEST_TLS13_LEAF_KEY_PKCS8_DER_B64).unwrap();
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let server_config = Arc::new(
            rustls::ServerConfig::builder_with_provider(provider)
                .with_protocol_versions(&[&rustls::version::TLS13])
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(
                    vec![CertificateDer::from(leaf_der)],
                    PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_der)),
                )
                .unwrap(),
        );
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            let (mut tcp, _) = listener.accept().unwrap();
            let _ = tcp.set_read_timeout(Some(Duration::from_secs(5)));
            let _ = tcp.set_write_timeout(Some(Duration::from_secs(5)));
            let mut conn = rustls::ServerConnection::new(server_config).unwrap();
            let mut tls = rustls::Stream::new(&mut conn, &mut tcp);
            let mut buf = [0u8; 4096];
            let mut request = Vec::new();
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                match tls.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => request.extend_from_slice(&buf[..n]),
                    Err(err) => panic!("TLS 1.3 test server failed reading request: {err}"),
                }
            }
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/yaml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            tls.write_all(response.as_bytes()).unwrap();
            let _ = tls.flush();
            assert_eq!(
                conn.protocol_version(),
                Some(rustls::ProtocolVersion::TLSv1_3)
            );
            conn.send_close_notify();
            let _ = conn.complete_io(&mut tcp);
        });
        (format!("https://{addr}/sub.yaml"), handle)
    }

    #[test]
    fn http_profile_fetcher_fetches_from_tls_1_3_only_server() {
        use base64::Engine as _;

        let expected_yaml = "mode: rule\nproxies: []\n";
        let (url, server) = serve_tls13_only_response(expected_yaml);
        let ca_der = base64::engine::general_purpose::STANDARD
            .decode(TEST_TLS13_CA_CERT_DER_B64)
            .unwrap();
        let mut fetcher = ReqwestProfileFetcher::new(Duration::from_secs(5), 4096)
            .unwrap()
            .with_test_root_cert_der(ca_der);
        let fetched = fetcher.fetch(&url, None).unwrap();
        assert_eq!(fetched.yaml, expected_yaml);
        server.join().unwrap();
    }

    struct FakeArtifactFetcher {
        bytes: Vec<u8>,
    }

    impl ArtifactFetcher for FakeArtifactFetcher {
        fn fetch(&mut self, _url: &str) -> Result<Vec<u8>, AppError> {
            Ok(self.bytes.clone())
        }
    }

    #[test]
    fn artifact_fetcher_rejects_non_https_credentials_and_unknown_hosts() {
        let fetcher =
            ReqwestArtifactFetcher::new(Duration::from_secs(2), 1024, ["github.com".to_owned()])
                .unwrap();
        assert!(
            fetcher
                .validate_url("https://github.com/owner/release")
                .is_ok()
        );
        for url in [
            "http://github.com/owner/release",
            "https://example.com/artifact",
            "https://user:secret@github.com/artifact",
        ] {
            assert_eq!(
                fetcher.validate_url(url).unwrap_err().code,
                ErrorCode::InvalidInput
            );
        }
    }

    #[test]
    fn artifact_fetcher_classifies_network_and_http_errors_without_core_unavailable() {
        // Windows can take just over two seconds to refuse a loopback connection.
        let fetcher = ReqwestArtifactFetcher::direct_for_test(
            Duration::from_secs(5),
            1024,
            ["github.com".to_owned()],
        )
        .unwrap();

        let unused_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let closed_addr = unused_listener.local_addr().unwrap();
        drop(unused_listener);
        let closed_url = reqwest::Url::parse(&format!("http://{closed_addr}/geoip.dat")).unwrap();
        let err = fetcher.fetch_url(&closed_url).unwrap_err();
        assert_ne!(err.code, ErrorCode::CoreUnavailable);
        assert_eq!(err.code, ErrorCode::PlatformFailed);

        let (not_found_url, _) = serve_custom_response("404 Not Found", "", b"missing".to_vec());
        let parsed = reqwest::Url::parse(&not_found_url).unwrap();
        let err = fetcher.fetch_url(&parsed).unwrap_err();
        assert_ne!(err.code, ErrorCode::CoreUnavailable);
        assert_eq!(err.code, ErrorCode::PlatformFailed);
        assert!(err.message.contains("HTTP 404"));

        let invalid_proxy = ReqwestArtifactFetcher::with_local_proxy(
            Duration::from_secs(2),
            1024,
            ["github.com".to_owned()],
            Some("://bad-proxy".to_owned()),
        );
        assert_eq!(invalid_proxy.err().unwrap().code, ErrorCode::InvalidInput);
    }

    #[test]
    fn artifact_fetcher_retries_transient_error_and_falls_back_from_dead_proxy() {
        // 1) Transient 502 on first attempt succeeds on retry.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            for (status, body) in [
                ("502 Bad Gateway", b"retry".as_slice()),
                ("200 OK", b"geo-ok".as_slice()),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut req = [0_u8; 4096];
                let _ = stream.read(&mut req);
                let header = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).unwrap();
                stream.write_all(body).unwrap();
            }
        });
        let fetcher = ReqwestArtifactFetcher::direct_for_test(
            Duration::from_secs(2),
            1024,
            ["github.com".to_owned()],
        )
        .unwrap();
        let parsed = reqwest::Url::parse(&format!("http://{address}/geoip.dat")).unwrap();
        assert_eq!(fetcher.fetch_url(&parsed).unwrap(), b"geo-ok");
        handle.join().unwrap();

        // 2) Dead local proxy falls back cleanly to direct connection.
        let dead_proxy_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let dead_proxy_addr = dead_proxy_listener.local_addr().unwrap();
        drop(dead_proxy_listener);
        let (direct_url, _) = serve_custom_response("200 OK", "", b"geo-direct".to_vec());
        let mut fallback_fetcher = ReqwestArtifactFetcher::with_local_proxy(
            Duration::from_secs(2),
            1024,
            ["github.com".to_owned()],
            Some(format!("http://{dead_proxy_addr}")),
        )
        .unwrap();
        fallback_fetcher.retry_delay = Duration::ZERO;
        let parsed = reqwest::Url::parse(&direct_url).unwrap();
        assert_eq!(fallback_fetcher.fetch_url(&parsed).unwrap(), b"geo-direct");

        // 3) Working local proxy is tried first before direct.
        let dead_origin_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let dead_origin_addr = dead_origin_listener.local_addr().unwrap();
        drop(dead_origin_listener);
        let (proxy_url, rx) = serve_custom_response("200 OK", "", b"geo-via-proxy".to_vec());
        let proxy_base = proxy_url.trim_end_matches("/profile.yaml").to_owned();
        let mut proxy_fetcher = ReqwestArtifactFetcher::with_local_proxy(
            Duration::from_secs(2),
            1024,
            ["github.com".to_owned()],
            Some(proxy_base),
        )
        .unwrap();
        proxy_fetcher.retry_delay = Duration::ZERO;
        let origin_url =
            reqwest::Url::parse(&format!("http://{dead_origin_addr}/geoip.dat")).unwrap();
        assert_eq!(
            proxy_fetcher.fetch_url(&origin_url).unwrap(),
            b"geo-via-proxy"
        );
        assert!(rx.recv().unwrap().contains("/geoip.dat"));
    }

    #[test]
    fn mihomo_download_verifies_archive_and_decompressed_executable() {
        use flate2::{Compression, write::GzEncoder};

        let directory = TestDir::new("mihomo-download");
        let executable = b"mihomo executable";
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(executable).unwrap();
        let archive = encoder.finish().unwrap();
        let target = SidecarTarget {
            asset: "mihomo.gz".into(),
            download_url: "https://github.com/MetaCubeX/mihomo/releases/download/v1/mihomo.gz"
                .into(),
            archive_sha256: sha256(&archive),
            executable_sha256: sha256(executable),
        };
        let mut fetcher = FakeArtifactFetcher { bytes: archive };

        let candidate = download_mihomo_candidate(&mut fetcher, &target, &directory.0).unwrap();

        assert_eq!(fs::read(candidate).unwrap(), executable);
    }

    #[test]
    fn mihomo_download_rejects_tampered_archive_before_extraction() {
        let directory = TestDir::new("mihomo-download-tampered");
        let target = SidecarTarget {
            asset: "mihomo.gz".into(),
            download_url: "https://github.com/MetaCubeX/mihomo/releases/download/v1/mihomo.gz"
                .into(),
            archive_sha256: "0".repeat(64),
            executable_sha256: "0".repeat(64),
        };
        let mut fetcher = FakeArtifactFetcher {
            bytes: b"not trusted".to_vec(),
        };

        assert!(download_mihomo_candidate(&mut fetcher, &target, &directory.0).is_err());
        assert!(!directory.0.join("verge-mihomo-candidate").exists());
    }

    fn build_test_zip(entries: &[(&str, &[u8], u16, u16, u32)]) -> Vec<u8> {
        use flate2::{Compression, Crc, write::DeflateEncoder};

        let mut out = Vec::new();
        let mut central = Vec::new();
        for &(name, data, method, version_made_by, external_attrs) in entries {
            let mut crc = Crc::new();
            crc.update(data);
            let crc32 = crc.sum();
            let compressed = match method {
                0 => data.to_vec(),
                8 => {
                    let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
                    enc.write_all(data).unwrap();
                    enc.finish().unwrap()
                }
                other => panic!("unsupported test zip method {other}"),
            };
            let local_offset = out.len() as u32;
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&crc32.to_le_bytes());
            out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&compressed);

            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&version_made_by.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&method.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&crc32.to_le_bytes());
            central.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&external_attrs.to_le_bytes());
            central.extend_from_slice(&local_offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn mihomo_download_extracts_and_verifies_windows_arm64_and_amd64_zip_archives() {
        for (asset, inner, method) in [
            (
                "mihomo-windows-arm64-v1.19.36.zip",
                "mihomo-windows-arm64-v1.19.36.exe",
                8u16,
            ),
            (
                "mihomo-windows-amd64-v1.19.36.zip",
                "mihomo-windows-amd64-v1.19.36.exe",
                0u16,
            ),
        ] {
            let directory = TestDir::new("mihomo-download-zip-ok");
            let executable = b"MZ-fake-mihomo-windows-executable-payload";
            let zip_bytes = build_test_zip(&[(inner, executable, method, 20, 0)]);
            let target = SidecarTarget {
                asset: asset.into(),
                download_url: format!(
                    "https://github.com/MetaCubeX/mihomo/releases/download/v1.19.36/{asset}"
                ),
                archive_sha256: sha256(&zip_bytes),
                executable_sha256: sha256(executable),
            };
            let mut fetcher = FakeArtifactFetcher { bytes: zip_bytes };

            let candidate = download_mihomo_candidate(&mut fetcher, &target, &directory.0).unwrap();
            assert_eq!(fs::read(&candidate).unwrap(), executable);
            assert!(!directory.0.join("mihomo-download.zip").exists());
        }
    }

    #[test]
    fn mihomo_download_rejects_unsafe_or_malformed_zip_archives() {
        let exe = b"MZ-payload";
        let cases: Vec<(&str, Vec<u8>)> = vec![
            (
                "path-traversal",
                build_test_zip(&[("../evil.exe", exe, 8, 20, 0)]),
            ),
            (
                "absolute-path",
                build_test_zip(&[("/evil.exe", exe, 8, 20, 0)]),
            ),
            (
                "drive-path",
                build_test_zip(&[("C:/evil.exe", exe, 8, 20, 0)]),
            ),
            (
                "unix-symlink",
                build_test_zip(&[("mihomo.exe", exe, 8, (3 << 8) | 20, 0o120_777u32 << 16)]),
            ),
            (
                "multiple-executables",
                build_test_zip(&[("a.exe", exe, 8, 20, 0), ("b.exe", exe, 8, 20, 0)]),
            ),
            (
                "no-executable",
                build_test_zip(&[("README.txt", b"hello", 8, 20, 0)]),
            ),
            ("corrupt-zip", b"PK\x03\x04fake-zip-archive".to_vec()),
        ];

        for (label, zip_bytes) in cases {
            let directory = TestDir::new(&format!("mihomo-zip-reject-{label}"));
            let target = SidecarTarget {
                asset: "mihomo-windows-arm64-v1.19.36.zip".into(),
                download_url:
                    "https://github.com/MetaCubeX/mihomo/releases/download/v1.19.36/mihomo-windows-arm64-v1.19.36.zip"
                        .into(),
                archive_sha256: sha256(&zip_bytes),
                executable_sha256: sha256(exe),
            };
            let mut fetcher = FakeArtifactFetcher { bytes: zip_bytes };
            let error = download_mihomo_candidate(&mut fetcher, &target, &directory.0).unwrap_err();
            assert_eq!(error.code, ErrorCode::ValidationFailed, "case={label}");
            assert!(!directory.0.join("verge-mihomo-candidate").exists());
            assert!(!directory.0.join("mihomo-download.zip").exists());
        }

        // Valid zip whose inner executable digest mismatches manifest executable_sha256.
        let directory = TestDir::new("mihomo-zip-bad-exe-sha");
        let zip_bytes = build_test_zip(&[("mihomo-windows-arm64-v1.19.36.exe", exe, 8, 20, 0)]);
        let target = SidecarTarget {
            asset: "mihomo-windows-arm64-v1.19.36.zip".into(),
            download_url:
                "https://github.com/MetaCubeX/mihomo/releases/download/v1.19.36/mihomo-windows-arm64-v1.19.36.zip"
                    .into(),
            archive_sha256: sha256(&zip_bytes),
            executable_sha256: "0".repeat(64),
        };
        let mut fetcher = FakeArtifactFetcher { bytes: zip_bytes };
        let error = download_mihomo_candidate(&mut fetcher, &target, &directory.0).unwrap_err();
        assert_eq!(error.code, ErrorCode::CoreUnavailable);
        assert!(!directory.0.join("verge-mihomo-candidate").exists());
    }

    #[test]
    fn realtime_logs_redact_secrets_subscriptions_headers_and_home_paths() {
        let event = RealtimeEvent::Log(crate::domain::LogEvent {
            source: crate::domain::LogSource::Mihomo,
            level: "info".into(),
            payload: "secret-value https://example.com/sub Authorization: Bearer token /Users/alice/config"
                .into(),
        });
        let redacted = redact_realtime_event(
            event,
            "secret-value",
            &["https://example.com/sub".into(), "/Users/alice".into()],
        );
        let RealtimeEvent::Log(log) = redacted else {
            panic!("expected log event");
        };
        assert!(!log.payload.contains("secret-value"));
        assert!(!log.payload.contains("example.com"));
        assert!(!log.payload.contains("token"));
        assert!(!log.payload.contains("/Users/alice"));
    }

    fn credentials() -> RuntimeCredentials {
        RuntimeCredentials {
            controller: "127.0.0.1:45678".parse().unwrap(),
            secret: "runtime-secret".into(),
        }
    }

    #[test]
    fn merge_update_validates_and_applies_merged_runtime_to_active_profile() {
        let directory = TestDir::new("merge-apply");
        let (mut store, first, _) = store_with_profiles(&directory.0);
        let mut core = FakeCore::default();
        let mut handler =
            ConfigCommandHandler::with_runtime_credentials(&mut store, &mut core, credentials());

        handler
            .update_merge_config(
                "version: 1\nsteps:\n  - id: stp-rule\n    name: Rule\n    enabled: true\n    op: prepend-rules\n    with:\n      rules:\n        - DOMAIN,example.com,REJECT\n",
                2_000,
            )
            .unwrap();

        assert_eq!(store.merge().steps.len(), 1);
        assert_eq!(store.selected(), Some(&first));
        // 源配置不变,内核收到的是合并后的运行配置。
        assert_eq!(store.yaml(&first).unwrap(), "mode: rule\n");
        assert_eq!(core.validated_yaml.len(), 1);
        assert!(core.validated_yaml[0].contains("DOMAIN,example.com,REJECT"));
        assert!(core.validated_yaml[0].contains("secret: runtime-secret"));
        assert_eq!(core.applied_yaml.len(), 1);
        assert!(core.applied_yaml[0].contains("DOMAIN,example.com,REJECT"));
    }

    #[test]
    fn pin_connection_rule_persists_validates_and_rolls_back_on_failure() {
        let directory = TestDir::new("pin-rule-apply");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("main").unwrap();
        store
            .import(
                Profile::new(
                    id.clone(),
                    "Main",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mode: rule\nproxy-groups:\n  - name: PROXY\n    type: select\n    proxies: [DIRECT]\nrules:\n  - MATCH,PROXY\n",
            )
            .unwrap();
        store.select(&id).unwrap();
        store.set_profile_merge_enabled(&id, true).unwrap();
        let mut core = FakeCore::default();
        let (_, rule, previous_yaml, _, script_note) =
            ConfigCommandHandler::with_runtime_credentials(&mut store, &mut core, credentials())
                .pin_connection_rule(
                    &crate::domain::PinRuleRequest {
                        match_kind: crate::domain::PinMatchKind::DomainSuffix,
                        pattern: "github.com".into(),
                        target: "DIRECT".into(),
                    },
                    2_000,
                )
                .unwrap();
        assert_eq!(rule, "DOMAIN-SUFFIX,github.com,DIRECT");
        assert!(!script_note);
        assert!(core.applied_yaml[0].contains("DOMAIN-SUFFIX,github.com,DIRECT"));
        assert!(!store.merge_yaml().unwrap().contains("github.com"));
        assert!(
            store
                .profile_merge_yaml(&id)
                .unwrap()
                .contains("github.com")
        );

        // Unknown proxy group must be rejected before touching Profile Merge.
        let err =
            ConfigCommandHandler::with_runtime_credentials(&mut store, &mut core, credentials())
                .pin_connection_rule(
                    &crate::domain::PinRuleRequest {
                        match_kind: crate::domain::PinMatchKind::Domain,
                        pattern: "api.github.com".into(),
                        target: "NONEXISTENT".into(),
                    },
                    2_001,
                )
                .unwrap_err();
        assert_eq!(err.cause.code, ErrorCode::InvalidInput);

        // Core validation failure rolls back active profile's Profile Merge cleanly.
        let before_failed_global = store.merge_yaml().unwrap();
        let before_failed_profile_merge = store.profile_merge_yaml(&id).unwrap();
        core.validation.push_back(Err(AppError::new(
            ErrorCode::CoreRejectedConfig,
            "rejected candidate",
        )));
        let fail =
            ConfigCommandHandler::with_runtime_credentials(&mut store, &mut core, credentials())
                .pin_connection_rule(
                    &crate::domain::PinRuleRequest {
                        match_kind: crate::domain::PinMatchKind::IpCidr,
                        pattern: "1.1.1.1".into(),
                        target: "PROXY".into(),
                    },
                    2_002,
                )
                .unwrap_err();
        assert_eq!(fail.recovery, RecoveryStatus::Restored);
        assert_eq!(store.merge_yaml().unwrap(), before_failed_global);
        assert_eq!(
            store.profile_merge_yaml(&id).unwrap(),
            before_failed_profile_merge
        );
        assert_ne!(before_failed_profile_merge, previous_yaml);
    }

    #[test]
    fn pin_proxy_group_targets_active_profile_without_breaking_other_profiles_and_survives_remote_update()
     {
        let directory = TestDir::new("pin-option-a-cross-profile");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let active_id = ProfileId::parse("dog1").unwrap();
        let inactive_id = ProfileId::parse("test_local").unwrap();

        store
            .import(
                Profile::new(
                    active_id.clone(),
                    "dog1",
                    ProfileSource::Remote {
                        url: "https://example.com/dog1.yaml".into(),
                    },
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mode: rule\nproxy-groups:\n  - name: 示例代理.example\n    type: select\n    proxies: [DIRECT]\nrules:\n  - MATCH,示例代理.example\n",
            )
            .unwrap();
        store
            .import(
                Profile::new(
                    inactive_id.clone(),
                    "test_local",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    101,
                    None,
                )
                .unwrap(),
                "mode: rule\nproxy-groups:\n  - name: LOCAL_GROUP\n    type: select\n    proxies: [DIRECT]\nrules:\n  - MATCH,LOCAL_GROUP\n",
            )
            .unwrap();
        store.select(&active_id).unwrap();
        store.set_profile_merge_enabled(&active_id, true).unwrap();

        let mut core = FakeCore::default();
        // Pinning a proxy group that exists ONLY in active profile `dog1` must succeed even though
        // `test_local` does not define `示例代理.example`.
        let (_, rule, _, _, script_note) =
            ConfigCommandHandler::with_runtime_credentials(&mut store, &mut core, credentials())
                .pin_connection_rule(
                    &crate::domain::PinRuleRequest {
                        match_kind: crate::domain::PinMatchKind::IpCidr,
                        pattern: "203.0.113.67/32".into(),
                        target: "示例代理.example".into(),
                    },
                    2_000,
                )
                .unwrap();
        assert_eq!(rule, "IP-CIDR,203.0.113.67/32,示例代理.example,no-resolve");
        assert!(!script_note);
        assert!(core.applied_yaml[0].contains(&rule));
        assert!(!store.merge_yaml().unwrap().contains("203.0.113.67"));
        assert!(
            !store
                .merged_yaml(&inactive_id)
                .unwrap()
                .contains("203.0.113.67")
        );

        // Pinning a group that only exists in inactive `test_local` must still be rejected.
        let missing_err =
            ConfigCommandHandler::with_runtime_credentials(&mut store, &mut core, credentials())
                .pin_connection_rule(
                    &crate::domain::PinRuleRequest {
                        match_kind: crate::domain::PinMatchKind::Domain,
                        pattern: "local.example".into(),
                        target: "LOCAL_GROUP".into(),
                    },
                    2_001,
                )
                .unwrap_err();
        assert_eq!(missing_err.cause.code, ErrorCode::InvalidInput);

        // Remote subscription update preserves Profile Merge pinned rules at rules[0].
        let mut scheduler = crate::config::UpdateScheduler::default();
        let mut fetcher = FakeFetcher {
            responses: VecDeque::from([Ok(
                "mode: rule\nproxy-groups:\n  - name: 示例代理.example\n    type: select\n    proxies: [DIRECT]\nrules:\n  - DOMAIN-SUFFIX,fresh.example,示例代理.example\n  - MATCH,示例代理.example\n".into(),
            )]),
        };
        ProfileUpdateCoordinator::new(
            &mut store,
            &mut core,
            &mut scheduler,
            &mut fetcher,
            Some(credentials()),
        )
        .update_manual(&active_id, 2_100)
        .unwrap();
        let after_update: serde_yaml::Value =
            serde_yaml::from_str(&store.merged_yaml(&active_id).unwrap()).unwrap();
        assert_eq!(after_update["rules"][0].as_str(), Some(rule.as_str()));
        assert_eq!(
            after_update["rules"][1].as_str(),
            Some("DOMAIN-SUFFIX,fresh.example,示例代理.example")
        );

        // Re-pinning the same CIDR to built-in DIRECT updates the active profile's Profile Merge
        // in place (deduplicating the old target) without touching Global Merge or `test_local`.
        let (_, direct_rule, _, _, script_note) =
            ConfigCommandHandler::with_runtime_credentials(&mut store, &mut core, credentials())
                .pin_connection_rule(
                    &crate::domain::PinRuleRequest {
                        match_kind: crate::domain::PinMatchKind::IpCidr,
                        pattern: "203.0.113.67/32".into(),
                        target: "DIRECT".into(),
                    },
                    2_200,
                )
                .unwrap();
        assert_eq!(direct_rule, "IP-CIDR,203.0.113.67/32,DIRECT,no-resolve");
        assert!(!script_note);
        assert!(!store.merge_yaml().unwrap().contains("203.0.113.67"));
        let active_after_direct: serde_yaml::Value =
            serde_yaml::from_str(&store.merged_yaml(&active_id).unwrap()).unwrap();
        assert_eq!(
            active_after_direct["rules"][0].as_str(),
            Some(direct_rule.as_str())
        );
        assert!(
            !store
                .profile_merge_yaml(&active_id)
                .unwrap()
                .contains("示例代理.example"),
            "same-identity rule should be deduplicated inside Profile Merge"
        );
        let inactive_after_direct: serde_yaml::Value =
            serde_yaml::from_str(&store.merged_yaml(&inactive_id).unwrap()).unwrap();
        assert_eq!(
            inactive_after_direct["rules"][0].as_str(),
            Some("MATCH,LOCAL_GROUP")
        );
    }

    #[test]
    fn pin_connection_rule_succeeds_with_soft_warning_when_global_script_unshifts_rules() {
        let directory = TestDir::new("pin-script-soft-warning");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let active_id = ProfileId::parse("dog1").unwrap();
        store
            .import(
                Profile::new(
                    active_id.clone(),
                    "dog1",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mode: rule\nproxy-groups:\n  - name: 示例代理.example\n    type: select\n    proxies: [DIRECT]\nrules:\n  - MATCH,示例代理.example\n",
            )
            .unwrap();
        store.select(&active_id).unwrap();
        store.set_profile_merge_enabled(&active_id, true).unwrap();
        let global_script = "function main(config) { config.rules.unshift('DOMAIN,script-top.example,DIRECT'); return config; }";
        store
            .set_script(
                None,
                &crate::script::ProfileScript {
                    draft: global_script.into(),
                    active: Some(global_script.into()),
                    ..Default::default()
                },
            )
            .unwrap();

        let mut core = FakeCore::default();
        let result = ProfileCommandHandler::new(&mut store, &mut core, Some(credentials()))
            .execute(
                AppCommand::PinConnectionRule {
                    request: crate::domain::PinRuleRequest {
                        match_kind: crate::domain::PinMatchKind::Domain,
                        pattern: "pinned.example.com".into(),
                        target: "示例代理.example".into(),
                    },
                },
                3_000,
            )
            .expect("enabled Global Script calling config.rules.unshift must NOT block pinning");
        assert_eq!(
            result.output,
            AppCommandOutput::PinnedRule {
                rule: "DOMAIN,pinned.example.com,示例代理.example".into(),
                profile_id: Some(active_id.clone()),
                enabled: Some(true),
            }
        );
        assert!(
            result
                .summary
                .contains(crate::domain::SCRIPT_PRECEDENCE_NOTE),
            "summary should include non-blocking script precedence note: {}",
            result.summary
        );
        assert_eq!(core.validated_yaml.len(), 1);
        assert_eq!(core.applied_yaml.len(), 1);
        // Pre-script merged YAML has the pinned rule at index 0.
        let pre_script = store
            .preview_profile_merge_pre_script(
                &active_id,
                &store.profile_merge_yaml(&active_id).unwrap(),
            )
            .unwrap();
        assert_eq!(
            pre_script["rules"][0].as_str(),
            Some("DOMAIN,pinned.example.com,示例代理.example")
        );
        // Final compiled YAML has script rule at index 0, pinned rule at index 1.
        let compiled: serde_yaml::Value =
            serde_yaml::from_str(&store.merged_yaml(&active_id).unwrap()).unwrap();
        assert_eq!(
            compiled["rules"][0].as_str(),
            Some("DOMAIN,script-top.example,DIRECT")
        );
        assert_eq!(
            compiled["rules"][1].as_str(),
            Some("DOMAIN,pinned.example.com,示例代理.example")
        );
    }

    #[test]
    fn pin_connection_rule_auto_enables_previously_disabled_profile_merge() {
        let directory = TestDir::new("pin-auto-enable-profile-merge");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let active_id = ProfileId::parse("daily").unwrap();
        store
            .import(
                Profile::new(
                    active_id.clone(),
                    "Daily",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mode: rule\nrules:\n  - MATCH,DIRECT\n",
            )
            .unwrap();
        store.select(&active_id).unwrap();
        store
            .set_profile_merge_yaml(
                &active_id,
                "prepend-rules:\n  - DOMAIN,existing.example,DIRECT\n",
            )
            .unwrap();
        store.set_profile_merge_enabled(&active_id, false).unwrap();
        assert!(!store.profile_merge_enabled(&active_id));

        let mut core = FakeCore::default();
        ProfileCommandHandler::new(&mut store, &mut core, Some(credentials()))
            .execute(
                AppCommand::PinConnectionRule {
                    request: crate::domain::PinRuleRequest {
                        match_kind: crate::domain::PinMatchKind::Domain,
                        pattern: "pinned.example.com".into(),
                        target: "DIRECT".into(),
                    },
                },
                3_000,
            )
            .unwrap();

        // v0.2.0 invariant: Pin writes verge-pinned-routes WITHOUT flipping pipeline_enabled to true.
        assert!(!store.profile_merge_enabled(&active_id));
        let saved_pipeline = store.profile_merge_yaml(&active_id).unwrap();
        assert!(saved_pipeline.contains("verge-pinned-routes"));
        assert!(saved_pipeline.contains("DOMAIN,pinned.example.com,DIRECT"));
        assert!(saved_pipeline.contains("DOMAIN,existing.example,DIRECT"));
        // Once the user explicitly enables the pipeline, both rules compile cleanly.
        store.set_profile_merge_enabled(&active_id, true).unwrap();
        let merged = store.merged_yaml(&active_id).unwrap();
        assert!(merged.contains("DOMAIN,pinned.example.com,DIRECT"));
        assert!(merged.contains("DOMAIN,existing.example,DIRECT"));
    }

    #[test]
    fn pin_and_merge_apply_rollback_restores_enabled_override_before_core_reload() {
        let directory = TestDir::new("atomic-merge-override-rollback");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let active_id = ProfileId::parse("daily").unwrap();
        store
            .import(
                Profile::new(
                    active_id.clone(),
                    "Daily",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mode: rule\nrules:\n  - MATCH,DIRECT\n",
            )
            .unwrap();
        store.select(&active_id).unwrap();
        store
            .set_profile_merge_yaml(
                &active_id,
                "prepend-rules:\n  - DOMAIN,disabled-draft.example,DIRECT\n",
            )
            .unwrap();
        store.set_profile_merge_enabled(&active_id, false).unwrap();

        // Fail the first health check so recover_profile_merge runs and reloads Mihomo.
        let mut core = FakeCore::default();
        core.health.push_back(Err(AppError::new(
            ErrorCode::CoreUnavailable,
            "health boom",
        )));
        core.health.push_back(Ok(()));
        let err =
            ConfigCommandHandler::with_runtime_credentials(&mut store, &mut core, credentials())
                .pin_connection_rule(
                    &crate::domain::PinRuleRequest {
                        match_kind: crate::domain::PinMatchKind::Domain,
                        pattern: "pinned.example.com".into(),
                        target: "DIRECT".into(),
                    },
                    3_000,
                )
                .unwrap_err();
        assert_eq!(err.recovery, RecoveryStatus::Restored);
        assert!(!store.profile_merge_enabled(&active_id));
        assert_eq!(
            store.profile_merge_enabled_override(&active_id),
            Some(false)
        );
        assert!(
            store
                .profile_merge_yaml(&active_id)
                .unwrap()
                .contains("disabled-draft.example")
        );
        // The last runtime-config.yaml reloaded into Mihomo during rollback MUST NOT contain
        // either the failed pinned rule OR the previously disabled draft!
        assert_eq!(core.applied_yaml.len(), 2);
        let reloaded_yaml = core.applied_yaml.last().unwrap();
        assert!(!reloaded_yaml.contains("pinned.example.com"));
        assert!(!reloaded_yaml.contains("disabled-draft.example"));

        // Same atomic rollback guarantee for Global Merge YAML + enabled override.
        store
            .set_merge_yaml("prepend-rules:\n  - DOMAIN,disabled-global.example,DIRECT\n")
            .unwrap();
        store.set_merge_enabled(false).unwrap();
        let mut global_core = FakeCore::default();
        global_core.health.push_back(Err(AppError::new(
            ErrorCode::CoreUnavailable,
            "health boom",
        )));
        global_core.health.push_back(Ok(()));
        let err = ConfigCommandHandler::with_runtime_credentials(
            &mut store,
            &mut global_core,
            credentials(),
        )
        .update_merge_config_with_enabled(
            "prepend-rules:\n  - DOMAIN,new-global.example,DIRECT\n",
            Some(true),
            4_000,
        )
        .unwrap_err();
        assert_eq!(err.recovery, RecoveryStatus::Restored);
        assert!(!store.global_merge_enabled());
        assert_eq!(store.global_merge_enabled_override(), Some(false));
        assert!(
            store
                .merge_yaml()
                .unwrap()
                .contains("disabled-global.example")
        );
        assert_eq!(global_core.applied_yaml.len(), 2);
        let reloaded_global = global_core.applied_yaml.last().unwrap();
        assert!(!reloaded_global.contains("new-global.example"));
        assert!(!reloaded_global.contains("disabled-global.example"));
    }

    #[test]
    fn merge_io_failure_restores_persisted_rules_before_core_apply() {
        for blocker in [
            "runtime/compiled/first.runtime.yaml",
            "runtime/runtime-config.yaml",
        ] {
            let directory = TestDir::new("merge-io-failure");
            let (mut store, first, _) = store_with_profiles(&directory.0);
            let previous = store.merge_yaml().unwrap();
            let blocker_path = directory.0.join(blocker);
            fs::create_dir_all(&blocker_path).unwrap();
            let mut core = FakeCore::default();
            let error = ConfigCommandHandler::with_runtime_credentials(
                &mut store,
                &mut core,
                credentials(),
            )
            .update_merge_config("mode: global\n", 2_000)
            .unwrap_err();

            assert_eq!(error.cause.code, ErrorCode::StorageFailed, "{blocker}");
            assert_eq!(error.recovery, RecoveryStatus::Restored, "{blocker}");
            assert_eq!(store.merge_yaml().unwrap(), previous, "{blocker}");
            assert_eq!(
                FileProfileStore::open(&directory.0)
                    .unwrap()
                    .merge_yaml()
                    .unwrap(),
                previous,
                "{blocker}"
            );
            assert_eq!(store.selected(), Some(&first));
            assert!(core.applied_yaml.is_empty());
        }
    }

    #[test]
    fn merge_update_without_selection_only_persists_config() {
        let directory = TestDir::new("merge-inactive");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        store
            .import(
                Profile::new(
                    ProfileId::parse("local").unwrap(),
                    "Local",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mode: rule\n",
            )
            .unwrap();
        let mut core = FakeCore::default();
        let mut handler = ConfigCommandHandler::new(&mut store, &mut core);

        handler
            .update_merge_config(
                "version: 1\nsteps:\n  - id: stp-mode\n    name: Mode\n    enabled: true\n    op: raw-yaml\n    with:\n      yaml: |\n        mode: global\n",
                2_000,
            )
            .unwrap();

        assert_eq!(store.merge().steps.len(), 1);
        assert!(core.validated_yaml.is_empty());
        assert!(core.applied_yaml.is_empty());
    }

    #[test]
    fn unhealthy_merge_candidate_restores_previous_merge_and_runtime() {
        let directory = TestDir::new("merge-rollback");
        let (mut store, first, _) = store_with_profiles(&directory.0);
        let mut core = FakeCore::default();
        core.health
            .push_back(Err(failure("merged config unhealthy")));
        core.health.push_back(Ok(()));
        let mut handler =
            ConfigCommandHandler::with_runtime_credentials(&mut store, &mut core, credentials());

        let error = handler
            .update_merge_config(
                "version: 1\nsteps:\n  - id: stp-mode\n    name: Mode\n    enabled: true\n    op: raw-yaml\n    with:\n      yaml: |\n        mode: global\n",
                2_000,
            )
            .unwrap_err();

        assert_eq!(error.cause.message, "merged config unhealthy");
        assert_eq!(error.recovery, RecoveryStatus::Restored);
        assert_eq!(store.merge(), &crate::config::PipelineConfig::default());
        assert_eq!(store.yaml(&first).unwrap(), "mode: rule\n");
        assert_eq!(core.applied_yaml.len(), 2);
        assert!(core.applied_yaml[0].contains("mode: global"));
        assert!(core.applied_yaml[1].contains("mode: rule"));
    }

    #[test]
    fn conflicting_merge_is_rejected_and_restored_before_core_apply() {
        let directory = TestDir::new("merge-conflict");
        let (mut store, first, _) = store_with_profiles(&directory.0);
        let mut core = FakeCore::default();
        let mut handler = ConfigCommandHandler::new(&mut store, &mut core);

        let error = handler
            .update_merge_config(
                "version: 1\nsteps:\n  - id: stp-conflict\n    name: Conflict\n    enabled: true\n    op: filter-group\n    with:\n      group: MissingGroup\n      remove:\n        - DIRECT\n",
                2_000,
            )
            .unwrap_err();

        assert_eq!(error.cause.code, ErrorCode::ValidationFailed);
        assert_eq!(error.recovery, RecoveryStatus::Restored);
        assert_eq!(store.merge(), &crate::config::PipelineConfig::default());
        assert_eq!(store.selected(), Some(&first));
        assert!(core.validated_yaml.is_empty());
        assert!(core.applied_yaml.is_empty());
    }

    #[test]
    fn profile_commands_route_merge_read_and_write() {
        let directory = TestDir::new("merge-commands");
        let (mut store, first, _) = store_with_profiles(&directory.0);
        let mut core = FakeCore::default();
        let mut handler = ProfileCommandHandler::new(&mut store, &mut core, Some(credentials()));

        let loaded = handler.execute(AppCommand::GetMergeConfig, 100).unwrap();
        assert!(matches!(
            loaded.output,
            AppCommandOutput::MergeConfigYaml { ref yaml, .. } if yaml.contains("steps: []")
        ));

        handler
            .execute(
                AppCommand::UpdateMergeConfig {
                    yaml: "mode: global\n".into(),
                },
                101,
            )
            .unwrap();

        let merged = handler
            .execute(AppCommand::GetMergedProfileYaml { id: first.clone() }, 102)
            .unwrap();
        assert!(matches!(
            merged.output,
            AppCommandOutput::MergedProfileYaml { ref id, ref yaml }
                if *id == first && yaml.contains("mode: global") && !yaml.contains("runtime-secret")
        ));
        drop(handler);
        assert!(core.applied_yaml[0].contains("mode: global"));
    }

    #[test]
    fn subscription_refresh_skips_only_healthy_identical_runtime() {
        let directory = TestDir::new("unchanged-subscription");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("example").unwrap();
        let profile = Profile::new(
            id.clone(),
            "Example",
            ProfileSource::Remote {
                url: "https://example.invalid/feed".into(),
            },
            UpdatePolicy::Interval { seconds: 3600 },
            100,
            None,
        )
        .unwrap();
        store.import(profile, "mode: rule\n").unwrap();
        store.select(&id).unwrap();
        let creds = credentials();
        store
            .materialize_runtime(&id, creds.controller, &creds.secret)
            .unwrap();
        let mut core = FakeCore::default();
        let refresh = |store: &mut FileProfileStore, core: &mut FakeCore, yaml, now| {
            ConfigCommandHandler::with_runtime_credentials(store, core, credentials())
                .update_profile_yaml(&id, yaml, now)
                .unwrap();
        };
        let edited = "# changed subscription comment\nmode: rule\n";
        refresh(&mut store, &mut core, edited, 200);
        assert_eq!(store.yaml(&id).unwrap(), edited);
        assert_eq!(store.list()[0].updated_at, 200);
        assert_eq!(store.list()[0].next_update_at, Some(3800));
        assert!(core.applied_yaml.is_empty());
        core.health.push_back(Err(failure("offline")));
        refresh(&mut store, &mut core, edited, 300);
        assert_eq!(core.applied_yaml.len(), 1);
        store.set_merge_yaml("mode: global\n").unwrap();
        refresh(&mut store, &mut core, edited, 400);
        assert_eq!(core.applied_yaml.len(), 2);
        assert!(core.applied_yaml[1].contains("mode: global"));
        assert_eq!(core.validated_yaml.len(), 3);
    }

    #[test]
    fn rejected_candidate_never_replaces_profile() {
        let directory = TestDir::new("rejected");
        let (mut store, first, second) = store_with_profiles(&directory.0);
        let mut core = FakeCore::default();
        core.validation.push_back(Err(failure("rejected")));
        let mut handler = ConfigCommandHandler::new(&mut store, &mut core);

        let error = handler
            .apply_profile_yaml(&second, "mode: global\n", 2_000)
            .unwrap_err();

        assert_eq!(error.recovery, RecoveryStatus::NotNeeded);
        assert_eq!(store.selected(), Some(&first));
        assert_eq!(store.yaml(&second).unwrap(), "mode: direct\n");
    }

    #[test]
    fn unhealthy_candidate_restores_file_and_previous_runtime() {
        let directory = TestDir::new("health-rollback");
        let (mut store, first, second) = store_with_profiles(&directory.0);
        let mut core = FakeCore::default();
        core.health.push_back(Err(failure("unhealthy")));
        core.health.push_back(Ok(()));
        let mut handler = ConfigCommandHandler::new(&mut store, &mut core);

        let error = handler
            .apply_profile_yaml(&second, "mode: global\n", 2_000)
            .unwrap_err();

        assert_eq!(error.recovery, RecoveryStatus::Restored);
        assert_eq!(store.selected(), Some(&first));
        assert_eq!(store.yaml(&second).unwrap(), "mode: direct\n");
        assert_eq!(core.applied_yaml, ["mode: global\n", "mode: rule\n"]);
    }

    #[test]
    fn failed_active_subscription_and_yaml_updates_restore_exact_lock_node_ids_hidden_and_refs() {
        let directory = TestDir::new("rollback-exact-lock-node-ids");
        let paths = crate::config::DataPaths::new(&directory.0);
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let sub_id = ProfileId::parse("airport").unwrap();
        let sub_v1 = r#"mode: rule
proxies:
  - name: "HK-Stay"
    type: ss
    server: 198.51.100.1
    port: 8388
    cipher: aes-128-gcm
    password: "hk-v1"
  - name: "US-Rotate"
    type: ss
    server: 198.51.100.2
    port: 8388
    cipher: aes-128-gcm
    password: "us-v1"
  - name: "JP-Drop"
    type: socks5
    server: 198.51.100.3
    port: 1080
    password: "jp-v1"
"#;
        // Rotates US-Rotate credentials (forcing a fresh node ID on commit) and removes JP-Drop.
        let sub_v2 = r#"mode: rule
proxies:
  - name: "HK-Stay"
    type: ss
    server: 198.51.100.1
    port: 8388
    cipher: aes-128-gcm
    password: "hk-v1"
  - name: "US-Rotate"
    type: ss
    server: 198.51.100.2
    port: 8388
    cipher: aes-128-gcm
    password: "us-v2"
"#;
        // Keeps all v1 nodes intact while adding SG-Extra so previous.yaml is populated.
        let sub_v1_b = r#"mode: rule
proxies:
  - name: "HK-Stay"
    type: ss
    server: 198.51.100.1
    port: 8388
    cipher: aes-128-gcm
    password: "hk-v1"
  - name: "US-Rotate"
    type: ss
    server: 198.51.100.2
    port: 8388
    cipher: aes-128-gcm
    password: "us-v1"
  - name: "JP-Drop"
    type: socks5
    server: 198.51.100.3
    port: 1080
    password: "jp-v1"
  - name: "SG-Extra"
    type: socks5
    server: 198.51.100.4
    port: 1080
    password: "sg-v1"
"#;

        store
            .import(
                Profile::new(
                    sub_id.clone(),
                    "Airport",
                    ProfileSource::Remote {
                        url: "https://example.com/airport.yaml".into(),
                    },
                    UpdatePolicy::Interval { seconds: 300 },
                    1_000,
                    None,
                )
                .unwrap(),
                sub_v1,
            )
            .unwrap();
        store.select(&sub_id).unwrap();

        let entries_v1 = store.subscription_nodes(Some(&sub_id)).unwrap();
        let hk_v1 = entries_v1
            .iter()
            .find(|entry| entry.name == "HK-Stay")
            .unwrap()
            .clone();
        let us_v1 = entries_v1
            .iter()
            .find(|entry| entry.name == "US-Rotate")
            .unwrap()
            .clone();
        let jp_v1 = entries_v1
            .iter()
            .find(|entry| entry.name == "JP-Drop")
            .unwrap()
            .clone();

        // Hide US-Rotate by its original unified node_id and reference both US-Rotate and JP-Drop
        // from another profile's pipeline.
        let (hidden_ref, changed) = store
            .set_pool_node_hidden(&us_v1.node_id, true, None, 1_100)
            .unwrap();
        assert_eq!(hidden_ref, us_v1.node_ref);
        assert!(changed);

        let consumer_id = ProfileId::parse("consumer").unwrap();
        store
            .import(
                Profile::new(
                    consumer_id.clone(),
                    "Consumer",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    1_100,
                    None,
                )
                .unwrap(),
                "mode: rule\nproxies: []\nproxy-groups:\n  - name: PROXY\n    type: select\n    proxies: [DIRECT]\n",
            )
            .unwrap();
        let pipeline_yaml = format!(
            "version: 1\nsteps:\n  - id: add-us\n    name: Add US\n    op: proxy-node\n    with:\n      target:\n        node-id: '{}'\n      groups: [PROXY]\n  - id: add-jp\n    name: Add JP\n    op: proxy-node\n    with:\n      target:\n        node-id: '{}'\n      groups: [PROXY]\n",
            us_v1.node_id, jp_v1.node_id
        );
        store
            .set_profile_merge_yaml(&consumer_id, &pipeline_yaml)
            .unwrap();
        let compiled_before = store.merged_yaml(&consumer_id).unwrap();
        assert!(compiled_before.contains("us-v1"));
        assert!(compiled_before.contains("jp-v1"));

        let lock_path = paths.profile_lock_file(sub_id.as_str());
        let previous_path = paths.profile_previous_file(sub_id.as_str());
        let orig_lock_bytes = fs::read(&lock_path).unwrap();
        let orig_lock = store.profile_lock(&sub_id).unwrap().unwrap();
        assert!(!previous_path.exists());

        let credentials = RuntimeCredentials {
            controller: "127.0.0.1:19091".parse().unwrap(),
            secret: "test-secret".into(),
        };
        let runtime_path = store
            .materialize_runtime(&sub_id, credentials.controller, &credentials.secret)
            .unwrap();
        let orig_runtime = fs::read_to_string(&runtime_path).unwrap();

        // 1) Active remote subscription update: new lock committed, then core health fails.
        //    Rollback must restore exact original lock.json and node IDs (never a third ID),
        //    remove newly rotated previous.yaml, and preserve hidden flag + pipeline references.
        let mut core = FakeCore::default();
        core.health.push_back(Err(failure("health check failed")));
        core.health.push_back(Ok(()));
        let mut scheduler = UpdateScheduler::default();
        let mut fetcher = FakeFetcher {
            responses: VecDeque::from([Ok(FetchedProfile {
                yaml: sub_v2.to_owned(),
                subscription: SubscriptionUsage {
                    total_bytes: Some(4096),
                    ..Default::default()
                },
            })]),
        };
        let err = ProfileUpdateCoordinator::new(
            &mut store,
            &mut core,
            &mut scheduler,
            &mut fetcher,
            Some(credentials.clone()),
        )
        .update_manual(&sub_id, 2_000)
        .unwrap_err();
        assert_eq!(err.recovery, RecoveryStatus::Restored);
        assert!(
            store
                .list()
                .iter()
                .find(|p| p.id == sub_id)
                .unwrap()
                .subscription
                .is_empty()
        );
        assert_eq!(store.selected(), Some(&sub_id));
        assert_eq!(store.yaml(&sub_id).unwrap(), sub_v1);
        assert_eq!(fs::read(&lock_path).unwrap(), orig_lock_bytes);
        assert_eq!(store.profile_lock(&sub_id).unwrap().unwrap(), orig_lock);
        assert!(!previous_path.exists());
        assert_eq!(fs::read_to_string(&runtime_path).unwrap(), orig_runtime);
        assert_eq!(core.applied_yaml.len(), 2);
        assert_eq!(core.applied_yaml[1], orig_runtime);

        let after_sub_rollback = store.subscription_nodes(Some(&sub_id)).unwrap();
        let hk_after = after_sub_rollback
            .iter()
            .find(|entry| entry.name == "HK-Stay")
            .unwrap();
        let us_after = after_sub_rollback
            .iter()
            .find(|entry| entry.name == "US-Rotate")
            .unwrap();
        let jp_after = after_sub_rollback
            .iter()
            .find(|entry| entry.name == "JP-Drop")
            .unwrap();
        assert_eq!(hk_after.node_id, hk_v1.node_id);
        assert_eq!(us_after.node_id, us_v1.node_id);
        assert!(us_after.hidden);
        assert_eq!(jp_after.node_id, jp_v1.node_id);
        assert!(
            store
                .node_yaml(&us_v1.node_ref, "US-Rotate")
                .unwrap()
                .contains("us-v1")
        );
        assert!(
            store
                .node_yaml(&jp_v1.node_ref, "JP-Drop")
                .unwrap()
                .contains("jp-v1")
        );
        let compiled_after_sub = store.merged_yaml(&consumer_id).unwrap();
        assert!(compiled_after_sub.contains("us-v1"));
        assert!(compiled_after_sub.contains("jp-v1"));

        let sub_meta_after_fail = store
            .list()
            .iter()
            .find(|profile| profile.id == sub_id)
            .unwrap();
        assert_eq!(sub_meta_after_fail.updated_at, 1_000);
        assert_eq!(sub_meta_after_fail.consecutive_failures, 1);

        // 2) Active YAML update when previous.yaml already exists and core.apply_config fails:
        //    must restore exact lock.json, prior previous.yaml, manifest entry, and runtime.
        let mut ok_core = FakeCore::default();
        ConfigCommandHandler::with_runtime_credentials(
            &mut store,
            &mut ok_core,
            credentials.clone(),
        )
        .update_profile_yaml(&sub_id, sub_v1_b, 2_500)
        .unwrap();
        let v1_b_lock_bytes = fs::read(&lock_path).unwrap();
        let v1_b_previous_bytes = fs::read(&previous_path).unwrap();
        let v1_b_profile = store
            .list()
            .iter()
            .find(|profile| profile.id == sub_id)
            .unwrap()
            .clone();
        let v1_b_runtime = fs::read_to_string(&runtime_path).unwrap();

        let mut fail_apply_core = FakeCore::default();
        fail_apply_core
            .apply
            .push_back(Err(failure("core apply failed")));
        fail_apply_core.apply.push_back(Ok(()));
        let err = ConfigCommandHandler::with_runtime_credentials(
            &mut store,
            &mut fail_apply_core,
            credentials,
        )
        .update_profile_yaml(&sub_id, sub_v2, 3_000)
        .unwrap_err();
        assert_eq!(err.recovery, RecoveryStatus::Restored);
        assert_eq!(store.yaml(&sub_id).unwrap(), sub_v1_b);
        assert_eq!(fs::read(&lock_path).unwrap(), v1_b_lock_bytes);
        assert_eq!(fs::read(&previous_path).unwrap(), v1_b_previous_bytes);
        assert_eq!(
            store
                .list()
                .iter()
                .find(|profile| profile.id == sub_id)
                .unwrap(),
            &v1_b_profile
        );
        assert_eq!(fs::read_to_string(&runtime_path).unwrap(), v1_b_runtime);

        let after_yaml_rollback = store.subscription_nodes(Some(&sub_id)).unwrap();
        let us_after_yaml = after_yaml_rollback
            .iter()
            .find(|entry| entry.name == "US-Rotate")
            .unwrap();
        let jp_after_yaml = after_yaml_rollback
            .iter()
            .find(|entry| entry.name == "JP-Drop")
            .unwrap();
        assert_eq!(us_after_yaml.node_id, us_v1.node_id);
        assert!(us_after_yaml.hidden);
        assert_eq!(jp_after_yaml.node_id, jp_v1.node_id);
        let compiled_after_yaml = store.merged_yaml(&consumer_id).unwrap();
        assert!(compiled_after_yaml.contains("us-v1"));
        assert!(compiled_after_yaml.contains("jp-v1"));

        store
            .set_profile_merge_yaml(&sub_id, &pipeline_yaml)
            .unwrap();
        let conflict = store.replace_yaml(&sub_id, sub_v2, 4_000).unwrap_err();
        assert_eq!(conflict.code, ErrorCode::Conflict);
        assert!(
            conflict.message.contains(&us_v1.node_id) || conflict.message.contains(&jp_v1.node_id)
        );
        assert_eq!(fs::read(&lock_path).unwrap(), v1_b_lock_bytes);
        assert_eq!(fs::read_to_string(&runtime_path).unwrap(), v1_b_runtime);
    }

    #[test]
    fn failed_yaml_update_rollback_without_runtime_credentials_skips_unrelated_runtime_artifact() {
        let directory = TestDir::new("rollback-skips-unrelated-runtime");
        let paths = crate::config::DataPaths::new(&directory.0);
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let id = ProfileId::parse("local-sub").unwrap();
        let yaml_v1 = r#"mode: rule
proxies:
  - name: "Node-A"
    type: ss
    server: 198.51.100.10
    port: 8388
    cipher: aes-128-gcm
    password: "p1"
"#;
        let yaml_v2 = r#"mode: rule
proxies:
  - name: "Node-A"
    type: ss
    server: 198.51.100.10
    port: 8388
    cipher: aes-128-gcm
    password: "p2"
"#;
        store
            .import(
                Profile::new(
                    id.clone(),
                    "Local Sub",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    1_000,
                    None,
                )
                .unwrap(),
                yaml_v1,
            )
            .unwrap();
        store.select(&id).unwrap();

        let lock_path = paths.profile_lock_file(id.as_str());
        let orig_lock_bytes = fs::read(&lock_path).unwrap();
        let orig_node_id = store.subscription_nodes(Some(&id)).unwrap()[0]
            .node_id
            .clone();

        // Placing a directory at runtime-config.yaml guarantees any accidental fs::read fails with EISDIR.
        fs::create_dir_all(paths.runtime_config_yaml()).unwrap();

        let mut core = FakeCore::default();
        core.health.push_back(Err(failure("unhealthy")));
        core.health.push_back(Ok(()));
        let err = ConfigCommandHandler::new(&mut store, &mut core)
            .update_profile_yaml(&id, yaml_v2, 2_000)
            .unwrap_err();
        assert_eq!(err.recovery, RecoveryStatus::Restored);
        assert_eq!(store.yaml(&id).unwrap(), yaml_v1);
        assert_eq!(fs::read(&lock_path).unwrap(), orig_lock_bytes);
        assert_eq!(
            store.subscription_nodes(Some(&id)).unwrap()[0].node_id,
            orig_node_id
        );
        assert!(paths.runtime_config_yaml().is_dir());
    }

    #[test]
    fn recovery_failure_is_reported_separately_from_primary_error() {
        let directory = TestDir::new("failed-recovery");
        let (mut store, _, second) = store_with_profiles(&directory.0);
        let mut core = FakeCore::default();
        core.apply.push_back(Err(failure("apply failed")));
        core.apply.push_back(Err(failure("restore failed")));
        let mut handler = ConfigCommandHandler::new(&mut store, &mut core);

        let error = handler
            .apply_profile_yaml(&second, "mode: global\n", 2_000)
            .unwrap_err();

        assert_eq!(error.cause.message, "apply failed");
        assert!(matches!(error.recovery, RecoveryStatus::Failed { .. }));
        assert_eq!(store.yaml(&second).unwrap(), "mode: direct\n");
    }

    #[test]
    fn failed_first_activation_restores_file_and_stops_core() {
        let directory = TestDir::new("first-activation");
        let mut store = FileProfileStore::open(&directory.0).unwrap();
        let second = ProfileId::parse("second").unwrap();
        store
            .import(
                Profile::new(
                    second.clone(),
                    "Second",
                    ProfileSource::Local,
                    UpdatePolicy::Manual,
                    1_000,
                    None,
                )
                .unwrap(),
                "mode: direct\n",
            )
            .unwrap();
        let mut core = FakeCore::default();
        core.health.push_back(Err(failure("unhealthy")));
        let mut handler = ConfigCommandHandler::new(&mut store, &mut core);

        let error = handler
            .apply_profile_yaml(&second, "mode: global\n", 2_000)
            .unwrap_err();

        assert_eq!(error.recovery, RecoveryStatus::Restored);
        assert!(store.selected().is_none());
        assert_eq!(store.yaml(&second).unwrap(), "mode: direct\n");
        assert_eq!(core.stop_calls, 1);
    }

    #[derive(Default)]
    struct FakeRuntime {
        mode: Option<RunMode>,
        groups: Vec<ProxyGroup>,
        events: Vec<RealtimeEvent>,
        calls: Vec<String>,
        failure: Option<AppError>,
    }

    impl RuntimeControl for FakeRuntime {
        fn version(&mut self) -> Result<String, AppError> {
            self.calls.push("version".into());
            self.failure
                .take()
                .map_or_else(|| Ok("1.19.0-fake".into()), Err)
        }

        fn mode(&mut self) -> Result<RunMode, AppError> {
            self.calls.push("mode".into());
            self.failure
                .take()
                .map_or_else(|| Ok(self.mode.unwrap()), Err)
        }

        fn set_mode(&mut self, mode: RunMode) -> Result<(), AppError> {
            self.calls.push(format!("set_mode:{mode:?}"));
            if let Some(error) = self.failure.take() {
                return Err(error);
            }
            self.mode = Some(mode);
            Ok(())
        }

        fn proxy_groups(&mut self) -> Result<ProxySnapshot, AppError> {
            self.calls.push("proxy_groups".into());
            self.failure.take().map_or_else(
                || {
                    Ok(ProxySnapshot {
                        groups: self.groups.clone(),
                        ..Default::default()
                    })
                },
                Err,
            )
        }

        fn rules(&mut self) -> Result<Vec<RuleEntry>, AppError> {
            self.calls.push("rules".into());
            self.failure.take().map_or(Ok(Vec::new()), Err)
        }

        fn providers(&mut self) -> Result<Vec<ProviderSummary>, AppError> {
            self.calls.push("providers".into());
            self.failure.take().map_or(Ok(Vec::new()), Err)
        }

        fn proxy_provider_nodes(
            &mut self,
        ) -> Result<Vec<crate::domain::LiveProviderNode>, AppError> {
            self.calls.push("proxy_provider_nodes".into());
            self.failure.take().map_or(Ok(Vec::new()), Err)
        }

        fn update_provider(&mut self, kind: ProviderKind, name: &str) -> Result<(), AppError> {
            self.calls.push(format!("update_provider:{kind:?}:{name}"));
            self.failure.take().map_or(Ok(()), Err)
        }

        fn connections(&mut self) -> Result<ConnectionSnapshot, AppError> {
            self.calls.push("connections".into());
            self.failure.take().map_or(
                Ok(ConnectionSnapshot {
                    upload_total: 0,
                    download_total: 0,
                    connection_count: 0,
                    connections: Vec::new(),
                }),
                Err,
            )
        }

        fn network_settings(&mut self) -> Result<NetworkSettings, AppError> {
            self.calls.push("network_settings".into());
            self.failure.take().map_or(
                Ok(NetworkSettings {
                    tun_enabled: false,
                    dns_enabled: true,
                    ipv6_enabled: false,
                }),
                Err,
            )
        }

        fn set_network_settings(&mut self, settings: &NetworkSettings) -> Result<(), AppError> {
            self.calls.push(format!(
                "set_network_settings:{}:{}:{}",
                settings.tun_enabled, settings.dns_enabled, settings.ipv6_enabled
            ));
            self.failure.take().map_or(Ok(()), Err)
        }

        fn select_proxy(&mut self, group: &str, proxy: &str) -> Result<(), AppError> {
            self.calls.push(format!("select:{group}:{proxy}"));
            self.failure.take().map_or(Ok(()), Err)
        }

        fn delay(&mut self, proxy: &str, url: &str, timeout_ms: u32) -> Result<u32, AppError> {
            self.calls.push(format!("delay:{proxy}:{url}:{timeout_ms}"));
            self.failure.take().map_or(Ok(42), Err)
        }

        fn provider_proxy_delay(
            &mut self,
            provider: &str,
            proxy: &str,
            url: &str,
            timeout_ms: u32,
        ) -> Result<u32, AppError> {
            self.calls.push(format!(
                "provider_proxy_delay:{provider}:{proxy}:{url}:{timeout_ms}"
            ));
            self.failure.take().map_or(Ok(57), Err)
        }

        fn close_all_connections(&mut self) -> Result<(), AppError> {
            self.calls.push("close_all_connections".into());
            Ok(())
        }
        fn close_connection(&mut self, id: &str) -> Result<(), AppError> {
            self.calls.push(format!("close_connection:{id}"));
            self.failure.take().map_or(Ok(()), Err)
        }

        fn start_realtime(&mut self, topics: &[RealtimeTopic]) -> Result<(), AppError> {
            self.calls.push(format!("start:{topics:?}"));
            self.failure.take().map_or(Ok(()), Err)
        }

        fn stop_realtime(&mut self) {
            self.calls.push("stop".into());
        }

        fn drain_realtime(&mut self) -> Vec<RealtimeEvent> {
            self.calls.push("drain".into());
            std::mem::take(&mut self.events)
        }
    }

    fn runtime() -> FakeRuntime {
        FakeRuntime {
            mode: Some(RunMode::Rule),
            groups: vec![ProxyGroup {
                name: "Select".into(),
                kind: "Selector".into(),
                selected: Some("Node".into()),
                members: vec!["Node".into(), "DIRECT".into()],
            }],
            events: vec![RealtimeEvent::Traffic(crate::domain::TrafficEvent {
                up: 1,
                down: 2,
            })],
            calls: Vec::new(),
            failure: None,
        }
    }

    #[test]
    fn runtime_handler_routes_reads_and_returns_typed_outputs() {
        let mut runtime = runtime();
        let mut handler = RuntimeCommandHandler::new(&mut runtime);

        assert_eq!(
            handler.execute(RuntimeCommand::GetMode).unwrap().output,
            RuntimeCommandOutput::Mode(RunMode::Rule)
        );
        assert!(matches!(
            handler
                .execute(RuntimeCommand::ListProxyGroups)
                .unwrap()
                .output,
            RuntimeCommandOutput::ProxyGroups(snapshot) if snapshot.groups.len() == 1
        ));
        assert!(matches!(
            handler.execute(RuntimeCommand::ListRules).unwrap().output,
            RuntimeCommandOutput::Rules(rules) if rules.is_empty()
        ));
        assert!(matches!(
            handler
                .execute(RuntimeCommand::ListProviders)
                .unwrap()
                .output,
            RuntimeCommandOutput::Providers(providers) if providers.is_empty()
        ));
        assert!(matches!(
            handler
                .execute(RuntimeCommand::GetNetworkSettings)
                .unwrap()
                .output,
            RuntimeCommandOutput::NetworkSettings(NetworkSettings {
                dns_enabled: true,
                ..
            })
        ));
        assert!(matches!(
            handler
                .execute(RuntimeCommand::DrainRealtime)
                .unwrap()
                .output,
            RuntimeCommandOutput::Realtime(events) if events.len() == 1
        ));
    }

    #[test]
    fn runtime_handler_routes_all_writes_without_bypassing_control() {
        let mut runtime = runtime();
        let mut handler = RuntimeCommandHandler::new(&mut runtime);

        handler
            .execute(RuntimeCommand::SetMode {
                mode: RunMode::Global,
            })
            .unwrap();
        handler
            .execute(RuntimeCommand::SelectProxy {
                group: "Select".into(),
                proxy: "Node".into(),
            })
            .unwrap();
        assert_eq!(
            handler
                .execute(RuntimeCommand::TestProxyDelay {
                    provider: None,
                    proxy: "Node".into(),
                    url: "https://example.com/generate_204".into(),
                    timeout_ms: 5_000,
                })
                .unwrap()
                .output,
            RuntimeCommandOutput::Delay(42)
        );
        assert_eq!(
            handler
                .execute(RuntimeCommand::TestProxyDelay {
                    provider: Some("Feed".into()),
                    proxy: "Remote".into(),
                    url: "https://example.invalid/check".into(),
                    timeout_ms: 3_000,
                })
                .unwrap()
                .output,
            RuntimeCommandOutput::Delay(57)
        );
        handler
            .execute(RuntimeCommand::CloseAllConnections)
            .unwrap();
        handler
            .execute(RuntimeCommand::CloseConnection { id: "abc".into() })
            .unwrap();
        handler
            .execute(RuntimeCommand::UpdateProvider {
                kind: ProviderKind::Rule,
                name: "ads".into(),
            })
            .unwrap();
        handler
            .execute(RuntimeCommand::SetNetworkSettings {
                settings: NetworkSettings {
                    tun_enabled: true,
                    dns_enabled: true,
                    ipv6_enabled: false,
                },
            })
            .unwrap();
        assert_eq!(runtime.mode, Some(RunMode::Global));
        assert!(runtime.calls.iter().any(|call| call.starts_with("select:")));
        assert!(
            runtime.calls.iter().any(|call| call
                == "provider_proxy_delay:Feed:Remote:https://example.invalid/check:3000")
        );
        assert!(runtime.calls.contains(&"close_connection:abc".to_owned()));
        assert!(runtime.calls.contains(&"close_all_connections".to_owned()));
        assert!(
            runtime
                .calls
                .contains(&"update_provider:Rule:ads".to_owned())
        );
        assert!(
            runtime
                .calls
                .contains(&"set_network_settings:true:true:false".to_owned())
        );
    }

    #[test]
    fn runtime_handler_owns_realtime_lifecycle() {
        let mut runtime = runtime();
        let mut handler = RuntimeCommandHandler::new(&mut runtime);
        handler
            .execute(RuntimeCommand::StartRealtime {
                topics: vec![RealtimeTopic::Traffic, RealtimeTopic::Logs],
            })
            .unwrap();
        handler.execute(RuntimeCommand::StopRealtime).unwrap();
        assert_eq!(
            runtime.calls,
            ["start:[Traffic, Logs]".to_owned(), "stop".to_owned()]
        );
    }

    #[test]
    fn runtime_handler_preserves_machine_readable_errors() {
        let mut runtime = runtime();
        runtime.failure = Some(AppError::new(ErrorCode::CoreUnavailable, "offline"));
        let mut handler = RuntimeCommandHandler::new(&mut runtime);

        let error = handler.execute(RuntimeCommand::GetMode).unwrap_err();
        assert_eq!(error.code, ErrorCode::CoreUnavailable);
        assert_eq!(error.message, "offline");
    }

    struct FakeSystemProxy {
        state: SystemProxyState,
        calls: Vec<String>,
        failure: Option<AppError>,
    }

    impl SystemProxyControl for FakeSystemProxy {
        fn recovery_pending(&self) -> bool {
            self.state.recovery_pending
        }

        fn state(&mut self) -> Result<SystemProxyState, AppError> {
            self.calls.push("state".into());
            self.failure
                .take()
                .map_or_else(|| Ok(self.state.clone()), Err)
        }

        fn disable(&mut self) -> Result<SystemProxyState, AppError> {
            self.calls.push("disable".into());
            self.failure
                .take()
                .map_or_else(|| Ok(self.state.clone()), Err)
        }

        fn recover_pending(&mut self) -> Result<SystemProxyState, AppError> {
            self.calls.push("recover".into());
            self.failure
                .take()
                .map_or_else(|| Ok(self.state.clone()), Err)
        }
    }

    fn fake_system_proxy() -> FakeSystemProxy {
        FakeSystemProxy {
            state: SystemProxyState {
                services: Vec::new(),
                recovery_pending: false,
            },
            calls: Vec::new(),
            failure: None,
        }
    }

    #[test]
    fn lifecycle_recovers_proxy_before_starting_core_and_realtime() {
        let mut core = FakeCore::default();
        let mut runtime = runtime();
        let mut proxy = fake_system_proxy();
        proxy.state.recovery_pending = true;

        ApplicationLifecycle::new(&mut core, &mut runtime, &mut proxy)
            .start()
            .unwrap();

        assert_eq!(proxy.calls, ["recover"]);
        assert_eq!(core.start_calls, 1);
        assert_eq!(core.stop_calls, 0);
        assert_eq!(
            runtime.calls,
            ["start:[Traffic, Memory, Connections, Logs]"]
        );
    }

    #[test]
    fn lifecycle_stops_core_when_health_check_fails() {
        let mut core = FakeCore {
            health: VecDeque::from([Err(failure("unhealthy"))]),
            ..FakeCore::default()
        };
        let mut runtime = runtime();
        let mut proxy = fake_system_proxy();

        let error = ApplicationLifecycle::new(&mut core, &mut runtime, &mut proxy)
            .start()
            .unwrap_err();

        assert_eq!(error.cause.message, "unhealthy");
        assert_eq!(core.start_calls, 1);
        assert_eq!(core.stop_calls, 1);
        assert!(runtime.calls.is_empty());
    }

    #[test]
    fn lifecycle_rolls_back_runtime_and_core_when_subscription_start_fails() {
        let mut core = FakeCore::default();
        let mut runtime = runtime();
        runtime.failure = Some(failure("websocket unavailable"));
        let mut proxy = fake_system_proxy();

        let error = ApplicationLifecycle::new(&mut core, &mut runtime, &mut proxy)
            .start()
            .unwrap_err();

        assert_eq!(error.cause.message, "websocket unavailable");
        assert_eq!(runtime.calls.last().map(String::as_str), Some("stop"));
        assert_eq!(core.stop_calls, 1);
    }

    #[test]
    fn lifecycle_shutdown_stops_realtime_recovers_proxy_and_stops_core() {
        let mut core = FakeCore::default();
        let mut runtime = runtime();
        let mut proxy = fake_system_proxy();
        proxy.state.recovery_pending = true;

        ApplicationLifecycle::new(&mut core, &mut runtime, &mut proxy)
            .shutdown()
            .unwrap();

        assert_eq!(runtime.calls, ["stop"]);
        assert_eq!(proxy.calls, ["recover"]);
        assert_eq!(core.stop_calls, 1);
    }

    #[test]
    fn lifecycle_shutdown_reports_each_stage_and_keeps_all_cleanup_errors() {
        let mut core = FakeCore::default();
        core.stop.push_back(Err(failure("core stop failed")));
        let mut runtime = runtime();
        let mut proxy = fake_system_proxy();
        proxy.state.recovery_pending = true;
        proxy.failure = Some(failure("proxy restore failed"));
        let mut stages = Vec::new();
        let failure = ApplicationLifecycle::new(&mut core, &mut runtime, &mut proxy)
            .shutdown_with_progress(|stage, _, success| stages.push((stage, success)))
            .unwrap_err();
        assert_eq!(
            stages,
            [("realtime", true), ("system_proxy", false), ("core", false)]
        );
        assert_eq!(failure.cause.message, "proxy restore failed");
        assert_eq!(failure.cleanup_errors[0].message, "core stop failed");
        assert_eq!(runtime.calls, ["stop"]);
        assert_eq!(core.stop_calls, 1);
        assert!(proxy.state.recovery_pending);
    }

    #[test]
    fn system_proxy_handler_routes_state_and_privileged_writes() {
        let mut proxy = fake_system_proxy();
        let mut handler = SystemProxyCommandHandler::new(&mut proxy);
        handler.execute(SystemProxyCommand::GetState).unwrap();
        handler.execute(SystemProxyCommand::RecoverPending).unwrap();
        assert_eq!(proxy.calls, ["state", "recover"]);
    }

    #[test]
    fn system_proxy_handler_preserves_platform_errors() {
        let mut proxy = fake_system_proxy();
        proxy.failure = Some(AppError::new(
            ErrorCode::PlatformFailed,
            "permission denied",
        ));
        let mut handler = SystemProxyCommandHandler::new(&mut proxy);
        let error = handler
            .execute(SystemProxyCommand::RecoverPending)
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::PlatformFailed);
    }

    #[test]
    fn pipeline_js_normal_paths_apply_exact_validated_bytes_and_restore_runtime_on_failure() {
        let directory = TestDir::new("pipeline-js-atomic-commit");
        let (mut store, first, second) = store_with_profiles(&directory.0);
        let credentials = RuntimeCredentials {
            controller: "127.0.0.1:19090".parse().unwrap(),
            secret: "test-secret".into(),
        };
        let rand_pipeline = "version: 1\nsteps:\n  - id: rand\n    name: Random\n    op: js\n    with:\n      code: |\n        function main(c){c.nonce=Math.random();return c}\n";
        store.set_merge_yaml(rand_pipeline).unwrap();
        let runtime_path = store
            .materialize_runtime(&first, credentials.controller, &credentials.secret)
            .unwrap();
        let initial_runtime = fs::read_to_string(&runtime_path).unwrap();

        // 1. Active profile update: validated == applied, and health failure restores exact previous runtime.
        let mut core = FakeCore::default();
        ConfigCommandHandler::with_runtime_credentials(&mut store, &mut core, credentials.clone())
            .update_profile_yaml(&first, "mode: global\n", 10)
            .unwrap();
        assert_eq!(core.validated_yaml.len(), 1);
        assert_eq!(core.applied_yaml.len(), 1);
        assert_eq!(core.validated_yaml[0], core.applied_yaml[0]);
        assert_eq!(
            fs::read_to_string(&runtime_path).unwrap(),
            core.applied_yaml[0]
        );
        assert_ne!(core.applied_yaml[0], initial_runtime);

        let before_failed_update = fs::read_to_string(&runtime_path).unwrap();
        let mut core = FakeCore::default();
        core.health.push_back(Err(failure("update unhealthy")));
        let err = ConfigCommandHandler::with_runtime_credentials(
            &mut store,
            &mut core,
            credentials.clone(),
        )
        .update_profile_yaml(&first, "mode: direct\n", 11)
        .unwrap_err();
        assert_eq!(err.recovery, RecoveryStatus::Restored);
        assert_eq!(core.validated_yaml[0], core.applied_yaml[0]);
        assert_eq!(core.applied_yaml[1], before_failed_update);
        assert_eq!(
            fs::read_to_string(&runtime_path).unwrap(),
            before_failed_update
        );

        // 2. Profile switch: validation failure leaves runtime untouched; success applies exact validated bytes;
        //    health failure restores exact previous runtime bytes.
        let mut core = FakeCore::default();
        core.validation.push_back(Err(failure("bad switch")));
        assert!(
            ConfigCommandHandler::with_runtime_credentials(
                &mut store,
                &mut core,
                credentials.clone(),
            )
            .select_profile(&second, 12)
            .is_err()
        );
        assert_eq!(
            fs::read_to_string(&runtime_path).unwrap(),
            before_failed_update
        );
        assert!(core.applied_yaml.is_empty());

        let mut core = FakeCore::default();
        core.health.push_back(Err(failure("switch unhealthy")));
        let err = ConfigCommandHandler::with_runtime_credentials(
            &mut store,
            &mut core,
            credentials.clone(),
        )
        .select_profile(&second, 13)
        .unwrap_err();
        assert_eq!(err.recovery, RecoveryStatus::Restored);
        assert_eq!(core.validated_yaml[0], core.applied_yaml[0]);
        assert_eq!(core.applied_yaml[1], before_failed_update);
        assert_eq!(
            fs::read_to_string(&runtime_path).unwrap(),
            before_failed_update
        );

        let mut core = FakeCore::default();
        ConfigCommandHandler::with_runtime_credentials(&mut store, &mut core, credentials.clone())
            .select_profile(&second, 14)
            .unwrap();
        assert_eq!(core.validated_yaml[0], core.applied_yaml[0]);
        assert_eq!(
            fs::read_to_string(&runtime_path).unwrap(),
            core.applied_yaml[0]
        );

        // 3. Global pipeline update & enable toggle: validated == applied, rollback restores exact bytes.
        let before_merge = fs::read_to_string(&runtime_path).unwrap();
        let global_v2 = "version: 1\nsteps:\n  - id: rand\n    name: Random\n    op: js\n    with:\n      code: |\n        function main(c){c.tag='g2';c.nonce=Math.random();return c}\n";
        let mut core = FakeCore::default();
        core.health.push_back(Err(failure("merge unhealthy")));
        assert!(
            ConfigCommandHandler::with_runtime_credentials(
                &mut store,
                &mut core,
                credentials.clone(),
            )
            .update_merge_config(global_v2, 15)
            .is_err()
        );
        assert_eq!(core.validated_yaml[0], core.applied_yaml[0]);
        assert_eq!(core.applied_yaml[1], before_merge);
        assert_eq!(fs::read_to_string(&runtime_path).unwrap(), before_merge);

        let mut core = FakeCore::default();
        ConfigCommandHandler::with_runtime_credentials(&mut store, &mut core, credentials.clone())
            .update_merge_config(global_v2, 16)
            .unwrap();
        assert_eq!(core.validated_yaml[0], core.applied_yaml[0]);
        assert_eq!(
            fs::read_to_string(&runtime_path).unwrap(),
            core.applied_yaml[0]
        );

        let before_toggle = fs::read_to_string(&runtime_path).unwrap();
        let mut core = FakeCore::default();
        core.health.push_back(Err(failure("toggle unhealthy")));
        assert!(
            ConfigCommandHandler::with_runtime_credentials(
                &mut store,
                &mut core,
                credentials.clone(),
            )
            .set_merge_enabled(false, 17)
            .is_err()
        );
        assert_eq!(core.validated_yaml[0], core.applied_yaml[0]);
        assert_eq!(core.applied_yaml[1], before_toggle);
        assert_eq!(fs::read_to_string(&runtime_path).unwrap(), before_toggle);

        // 4. Profile pipeline update & enable toggle: validated == applied, rollback restores exact bytes.
        let profile_v1 = "version: 1\nsteps:\n  - id: p-rand\n    name: Profile Random\n    op: js\n    with:\n      code: |\n        function main(c){c.ptag='p1';c.pnonce=Math.random();return c}\n";
        let mut core = FakeCore::default();
        ConfigCommandHandler::with_runtime_credentials(&mut store, &mut core, credentials.clone())
            .update_profile_merge_config(&second, profile_v1, 18)
            .unwrap();
        assert_eq!(core.validated_yaml[0], core.applied_yaml[0]);
        assert_eq!(
            fs::read_to_string(&runtime_path).unwrap(),
            core.applied_yaml[0]
        );

        let before_profile_toggle = fs::read_to_string(&runtime_path).unwrap();
        let mut core = FakeCore::default();
        core.health
            .push_back(Err(failure("profile toggle unhealthy")));
        assert!(
            ConfigCommandHandler::with_runtime_credentials(
                &mut store,
                &mut core,
                credentials.clone(),
            )
            .set_profile_merge_enabled(&second, false, 19)
            .is_err()
        );
        assert_eq!(core.validated_yaml[0], core.applied_yaml[0]);
        assert_eq!(core.applied_yaml[1], before_profile_toggle);
        assert_eq!(
            fs::read_to_string(&runtime_path).unwrap(),
            before_profile_toggle
        );

        // 5. Manual node upsert & restore_nodes_contents: never invoke core,
        //    never auto-reload or reject due to affected profiles; next normal
        //    compilation picks up the updated or restored node value.
        let proxy_a = serde_yaml::Value::Mapping(
            crate::config::parse_proxy_uri("socks5://u:p@198.51.100.10:1080#Exit-A")
                .unwrap()
                .proxy,
        );
        let proxy_b = serde_yaml::Value::Mapping(
            crate::config::parse_proxy_uri("socks5://u:p@198.51.100.20:1080#Exit-B")
                .unwrap()
                .proxy,
        );
        let (created_node, reloaded) = {
            let mut core = FakeCore::default();
            let res = ConfigCommandHandler::with_runtime_credentials(
                &mut store,
                &mut core,
                credentials.clone(),
            )
            .upsert_manual_node(
                crate::config::UpsertManualNodeInput {
                    node_id: None,
                    display_name: Some("Exit-A".into()),
                    hidden: None,
                    tags: None,
                    proxy: proxy_a,
                },
                None,
                20,
            )
            .unwrap();
            assert!(core.validated_yaml.is_empty());
            assert!(core.applied_yaml.is_empty());
            res
        };
        assert!(!reloaded);
        let node_id = created_node.node_id;
        let node_pipeline = format!(
            "version: 1\nsteps:\n  - id: add-node\n    name: Add Node\n    op: proxy-node\n    with:\n      target:\n        node-id: '{node_id}'\n  - id: p-rand\n    name: Profile Random\n    op: js\n    with:\n      code: |\n        function main(c){{c.pnonce=Math.random();return c}}\n"
        );
        let mut core = FakeCore::default();
        ConfigCommandHandler::with_runtime_credentials(&mut store, &mut core, credentials.clone())
            .update_profile_merge_config(&second, &node_pipeline, 21)
            .unwrap();
        assert_eq!(core.validated_yaml[0], core.applied_yaml[0]);

        let snapshot_before_node_edit = store.nodes().snapshot_file();
        let runtime_before_node_edit = fs::read_to_string(&runtime_path).unwrap();

        // Updating a referenced node persists in place without touching core or runtime.
        let mut core = FakeCore::default();
        core.health.push_back(Err(failure("node upsert unhealthy")));
        let (updated_node, reloaded) = ConfigCommandHandler::with_runtime_credentials(
            &mut store,
            &mut core,
            credentials.clone(),
        )
        .upsert_manual_node(
            crate::config::UpsertManualNodeInput {
                node_id: Some(node_id.clone()),
                display_name: Some("Exit-B".into()),
                hidden: None,
                tags: None,
                proxy: proxy_b,
            },
            None,
            22,
        )
        .unwrap();
        assert!(!reloaded);
        assert_eq!(updated_node.node_id, node_id);
        assert!(core.validated_yaml.is_empty());
        assert!(core.applied_yaml.is_empty());
        assert_eq!(
            fs::read_to_string(&runtime_path).unwrap(),
            runtime_before_node_edit
        );
        let compiled_after_edit = store.merged_yaml(&second).unwrap();
        assert!(compiled_after_edit.contains("Exit-B"));
        assert!(compiled_after_edit.contains("198.51.100.20"));
        assert!(!compiled_after_edit.contains("198.51.100.10"));

        // Restoring only hidden_refs skips core completely.
        let current_nodes = store.nodes().snapshot_file().nodes;
        let mut core = FakeCore::default();
        let (_, reloaded) = ConfigCommandHandler::with_runtime_credentials(
            &mut store,
            &mut core,
            credentials.clone(),
        )
        .restore_nodes_contents(current_nodes, vec!["sub:other:fp".into()])
        .unwrap();
        assert!(!reloaded);
        assert!(core.validated_yaml.is_empty());
        assert!(core.applied_yaml.is_empty());

        // Restoring the referenced node (Undo) is consistent: never invokes core or
        // reloads, and next normal compilation picks up the restored node value.
        let mut core = FakeCore::default();
        core.health.push_back(Err(failure("restore unhealthy")));
        let (_, reloaded) =
            ConfigCommandHandler::with_runtime_credentials(&mut store, &mut core, credentials)
                .restore_nodes_contents(
                    snapshot_before_node_edit.nodes,
                    snapshot_before_node_edit.hidden_refs,
                )
                .unwrap();
        assert!(!reloaded);
        assert!(core.validated_yaml.is_empty());
        assert!(core.applied_yaml.is_empty());
        assert_eq!(
            fs::read_to_string(&runtime_path).unwrap(),
            runtime_before_node_edit
        );
        let compiled_after_restore = store.merged_yaml(&second).unwrap();
        assert!(compiled_after_restore.contains("Exit-A"));
        assert!(compiled_after_restore.contains("198.51.100.10"));
        assert!(!compiled_after_restore.contains("198.51.100.20"));
    }
}
