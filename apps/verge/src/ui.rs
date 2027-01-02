#[cfg(test)]
use crate::domain::ProxyGroup;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use crate::domain::{
    AppCommand, AppCommandOutput, AppCommandResult, AppError, AppUpdateStatus, ApplicationSettings,
    ApplicationSettingsSnapshot, CommandContext, CommandRisk, ConnectionSnapshot,
    DesktopCapabilities, ErrorCode, GlobalHotkeyStatus, HelperStatus, IpProviderSettings, LogEvent,
    LogSource, MemoryEvent, NetworkSettings, NetworkTestCommand, NetworkTestCommandOutput,
    NetworkTestSite, Profile, ProfileId, ProfileSource, ProviderKind, ProviderSummary,
    ProxySnapshot, RealtimeEvent, RealtimeTopic, RuleEntry, RunMode, RuntimeCommand,
    RuntimeCommandOutput, RuntimeCommandResult, RuntimeSettings, SettingsImportPreview,
    SettingsScope, StartupConfigQuarantineNotice, SystemProxyCommand, SystemProxyCommandResult,
    SystemProxyState, TapCaptureConfig, TapCommand, TapCommandOutput, TapRuleset, TapSessionStatus,
    TrafficEvent, TunFailureAlert, UpdatePolicy, UpdateTarget,
};
#[cfg(test)]
use crate::tap::TapLogEntry;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Page {
    #[default]
    Home,
    Proxies,
    Profiles,
    Connections,
    Rules,
    Test,
    Mitm,
    Logs,
    Settings,
}

#[cfg(test)]
mod envelope_tests {
    use super::*;
    use crate::domain::{CommandActor, CommandContext};

    #[test]
    fn proxy_switching_waits_for_its_response_and_clears_on_failure_or_disconnect() {
        let mut state = UiState::default();
        let read = UiRequestEnvelope {
            request: UiRequest::SystemProxy(SystemProxyCommand::GetState),
            ..envelope(1)
        };
        state.begin_envelope(&read);
        assert!(!state.system_proxy_switching());
        let write = UiRequestEnvelope {
            request: UiRequest::SystemProxy(SystemProxyCommand::SetEnabled { enabled: true }),
            ..envelope(2)
        };
        state.begin_envelope(&write);
        assert!(state.system_proxy_switching());
        assert!(
            !state.system_proxy_enabled(),
            "do not claim success before verification"
        );
        state.apply_response_envelope(UiResponseEnvelope::realtime(UiResponse::SystemProxy {
            request: SystemProxyCommand::GetState,
            result: Ok(SystemProxyCommandResult {
                state: SystemProxyState {
                    services: vec![],
                    recovery_pending: false,
                },
                summary: "refresh".into(),
            }),
        }));
        assert!(
            state.system_proxy_switching(),
            "background refresh must not complete the write"
        );
        state.apply_response_envelope(UiResponseEnvelope::for_request(
            &write,
            UiResponse::SystemProxy {
                request: SystemProxyCommand::SetEnabled { enabled: true },
                result: Err(AppError::new(ErrorCode::PlatformFailed, "failed")),
            },
        ));
        assert!(!state.system_proxy_switching());
        assert!(state.last_error.is_some());
        state.begin_envelope(&write);
        state.disconnect("disconnected".into());
        assert!(!state.system_proxy_switching());
    }

    fn envelope(request_id: u64) -> UiRequestEnvelope {
        UiRequestEnvelope {
            request_id,
            operation_id: request_id,
            operation_index: 0,
            operation_len: 1,
            context: CommandContext {
                actor: CommandActor::UserInterface,
                approval: None,
            },
            request: UiRequest::Runtime(RuntimeCommand::GetMode),
        }
    }

    fn mode_response(request_id: u64, mode: RunMode) -> UiResponseEnvelope {
        UiResponseEnvelope {
            request_id: Some(request_id),
            operation_id: Some(request_id),
            response: UiResponse::Runtime {
                request: RuntimeCommand::GetMode,
                result: Ok(RuntimeCommandResult {
                    output: RuntimeCommandOutput::Mode(mode),
                    summary: "loaded".into(),
                }),
            },
        }
    }

    #[test]
    fn disconnect_clears_pending_and_rejects_old_session_results() {
        let mut state = UiState {
            page: Page::Profiles,
            profile_yaml: Some((ProfileId::parse("draft").unwrap(), "draft: true".into())),
            ..Default::default()
        };
        state.begin_envelope(&envelope(1));
        state.disconnect("reconnecting".into());
        state.apply_response_envelope(mode_response(1, RunMode::Global));
        assert_eq!(state.mode, None);
        assert!(state.pending.is_empty());
        assert_eq!(state.page, Page::Profiles);
        assert_eq!(state.profile_yaml.as_ref().unwrap().1, "draft: true");
        state.begin_envelope(&envelope(2));
        state.apply_response_envelope(mode_response(2, RunMode::Rule));
        assert_eq!(state.mode, Some(RunMode::Rule));
    }

    #[test]
    fn duplicate_pending_requests_remain_pending_until_all_finish() {
        let mut state = UiState::default();
        state.begin_envelope(&envelope(1));
        state.begin_envelope(&envelope(2));

        state.apply_response_envelope(mode_response(1, RunMode::Rule));
        assert!(state.pending.contains("mode"));
        assert_eq!(
            state.mode, None,
            "stale read must not overwrite newer intent"
        );

        state.apply_response_envelope(mode_response(2, RunMode::Global));
        assert!(!state.pending.contains("mode"));
        assert_eq!(state.mode, Some(RunMode::Global));
    }

    #[test]
    fn concurrent_delay_results_are_independent_and_same_node_retries_ignore_stale_results() {
        let request = |id, proxy: &str| UiRequestEnvelope {
            request: UiRequest::Runtime(RuntimeCommand::TestProxyDelay {
                provider: None,
                proxy: proxy.into(),
                url: "https://example.invalid".into(),
                timeout_ms: 5000,
            }),
            ..envelope(id)
        };
        let a = request(1, "A");
        let b = request(2, "B");
        let retry = request(3, "A");
        let reply = |request: &UiRequestEnvelope, result| {
            let UiRequest::Runtime(command) = &request.request else {
                unreachable!()
            };
            UiResponseEnvelope::for_request(
                request,
                UiResponse::Runtime {
                    request: command.clone(),
                    result,
                },
            )
        };
        let success = |ms| {
            Ok(RuntimeCommandResult {
                output: RuntimeCommandOutput::Delay(ms),
                summary: "tested".into(),
            })
        };
        let mut state = UiState {
            core_status: CoreStatus::Running,
            ..Default::default()
        };
        state.begin_envelope(&a);
        state.begin_envelope(&b);
        state.apply_response_envelope(reply(&a, success(42)));
        assert_eq!(state.delays.get("A"), Some(&42));
        assert!(!state.delay_pending.contains("A"));
        assert!(state.delay_pending.contains("B"));
        state.apply_response_envelope(reply(
            &b,
            Err(AppError::new(ErrorCode::RequestTimeout, "timeout")),
        ));
        assert_eq!(state.delay_errors["B"].code, ErrorCode::RequestTimeout);
        assert!(state.delay_pending.is_empty());
        assert!(!state.pending.contains("delay"));
        assert_eq!(state.core_status, CoreStatus::Running);
        assert!(state.last_error.is_none());

        state.begin_envelope(&a);
        state.begin_envelope(&retry);
        state.apply_response_envelope(reply(&a, success(99)));
        assert_eq!(state.delays.get("A"), Some(&42));
        assert!(state.delay_pending.contains("A"));
        state.apply_response_envelope(reply(&retry, success(21)));
        assert_eq!(state.delays.get("A"), Some(&21));
        assert!(state.delay_pending.is_empty());
        assert!(state.latest_delay_requests.is_empty());
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CoreStatus {
    #[default]
    Unknown,
    Running,
    Offline,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum UiRequest {
    Optimization(crate::optimization::Command),
    NetworkTest(NetworkTestCommand),
    Profile(AppCommand),
    Runtime(RuntimeCommand),
    SystemProxy(SystemProxyCommand),
    Tap(TapCommand),
}

impl UiRequest {
    pub fn risk(&self) -> CommandRisk {
        match self {
            Self::Optimization(crate::optimization::Command::GetState) => CommandRisk::ReadOnly,
            Self::Optimization(_) => CommandRisk::LowRiskWrite,
            Self::NetworkTest(command) => command.risk(),
            Self::Profile(command) => command.risk(),
            Self::Runtime(command) => command.risk(),
            Self::SystemProxy(command) => command.risk(),
            Self::Tap(TapCommand::GetStatus | TapCommand::GetLogs | TapCommand::GetRules) => {
                CommandRisk::ReadOnly
            }
            Self::Tap(TapCommand::InstallCaCert | TapCommand::UpdateCore { .. }) => {
                CommandRisk::PrivilegedWrite
            }
            Self::Tap(_) => CommandRisk::LowRiskWrite,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct UiRequestEnvelope {
    pub request_id: u64,
    pub operation_id: u64,
    pub operation_index: usize,
    pub operation_len: usize,
    pub context: CommandContext,
    pub request: UiRequest,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum UiResponse {
    Optimization {
        command: crate::optimization::Command,
        result: Result<crate::optimization::Snapshot, AppError>,
    },
    NetworkTest {
        request: NetworkTestCommand,
        result: Result<NetworkTestCommandOutput, AppError>,
    },
    Profile {
        request: AppCommand,
        result: Result<AppCommandResult, AppError>,
    },
    Runtime {
        request: RuntimeCommand,
        result: Result<RuntimeCommandResult, AppError>,
    },
    SystemProxy {
        request: SystemProxyCommand,
        result: Result<SystemProxyCommandResult, AppError>,
    },
    Tap {
        request: TapCommand,
        result: Result<TapCommandOutput, AppError>,
    },
    Realtime(RealtimeEvent),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct UiResponseEnvelope {
    pub request_id: Option<u64>,
    pub operation_id: Option<u64>,
    pub response: UiResponse,
}

impl UiResponseEnvelope {
    pub fn for_request(request: &UiRequestEnvelope, response: UiResponse) -> Self {
        Self {
            request_id: Some(request.request_id),
            operation_id: Some(request.operation_id),
            response,
        }
    }

    pub fn realtime(response: UiResponse) -> Self {
        Self {
            request_id: None,
            operation_id: None,
            response,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UiAction {
    Optimization(crate::optimization::Command),
    Navigate(Page),
    RefreshHome,
    RefreshLogSettings,
    RefreshProxies,
    RefreshRules,
    RefreshProfiles,
    RefreshSettings,
    UpdateSettings(ApplicationSettings),
    UpdateSystemProxySettings(Box<crate::domain::SystemProxySettings>),
    UpdateNetworkScenes(Vec<crate::domain::NetworkSceneRule>),
    UpdateTailRemoteTargets(Vec<crate::domain::TailRemoteTarget>),
    UpdateNetworkSettings(NetworkSettings),
    CheckTailscale,
    UpdateCoreNetworkSettings(crate::domain::CoreNetworkSettings),
    ExportApplicationSettings {
        destination: String,
    },
    PreviewSettingsImport {
        source: String,
    },
    ImportApplicationSettings {
        source: String,
    },
    ResetSettingsScope(SettingsScope),
    ExportDiagnostics {
        destination: String,
    },
    UpdateMihomo(String),
    UpdateGeoData(crate::domain::GeoDataKind),
    ImportGeoData(String),
    MoveProfile {
        id: ProfileId,
        up: bool,
    },
    /// 检查应用自身更新（只读，返回当前/最新版本与是否有更新）。
    CheckUpdate(UpdateTarget),
    /// 下载并替换当前 .app（高权限写入，需确认弹窗 + 显式授权；重启后生效）。
    UpdateApplication(String),
    /// 重启应用使更新生效（高权限写入，需确认弹窗 + 显式授权）。
    RestartApplication,
    /// 安装/修复特权 helper（高权限写入，提权由系统授权弹窗完成）。
    InstallHelper,
    /// 卸载特权 helper（破坏性系统变更，需确认弹窗 + 显式授权）。
    UninstallHelper,
    LoadProfileYaml(ProfileId),
    ImportProfile {
        id: ProfileId,
        name: String,
        yaml: String,
        source: ProfileSource,
        update_policy: UpdatePolicy,
    },
    ImportRemoteProfile {
        id: ProfileId,
        name: String,
        url: String,
        update_policy: UpdatePolicy,
        user_agent: Option<String>,
    },
    SelectProfile(ProfileId),
    UpdateProfileYaml {
        id: ProfileId,
        yaml: String,
    },
    ProfileScript(AppCommand),
    UpdateProfileDetails {
        id: ProfileId,
        name: String,
        source: ProfileSource,
        update_policy: UpdatePolicy,
        user_agent: Option<String>,
    },
    LoadMergeConfig,
    SaveMergeConfig {
        yaml: String,
    },
    SetMergeEnabled(bool),
    LoadProfileMergeConfig(ProfileId),
    SaveProfileMergeConfig {
        id: ProfileId,
        yaml: String,
    },
    SetProfileMergeEnabled {
        id: ProfileId,
        enabled: bool,
    },
    PreviewProfileMergeConfig {
        id: ProfileId,
        yaml: String,
    },
    PinConnectionRule(crate::domain::PinRuleRequest),
    UndoLastPinnedRule,
    LoadMergedYaml(ProfileId),
    LoadRuntimeConfigYaml,
    LoadEffectiveDns,
    LoadNodeYaml {
        node_ref: String,
        name: String,
    },
    RevealRuntimeConfig,
    PreviewMergeConfig {
        id: ProfileId,
        yaml: String,
    },
    DeleteProfile(ProfileId),
    UpdateRemoteProfile(ProfileId),
    // A batch refreshes the list once after all independent writes finish.
    UpdateSubscriptionInBatch(ProfileId),
    SetProfileUpdatePolicy {
        id: ProfileId,
        update_policy: UpdatePolicy,
    },
    SetMode(RunMode),
    SetSystemProxy {
        enabled: bool,
    },
    SelectProxy {
        group: String,
        proxy: String,
    },
    TestDelay {
        provider: Option<String>,
        proxy: String,
        url: String,
        timeout_ms: u32,
    },
    CloseConnection(String),
    CloseAllConnections,
    UpdateProvider {
        kind: ProviderKind,
        name: String,
    },
    LoadMcpSnapshot,
    UpdateMcpSettings(crate::domain::McpSettings),
    RotateMcpStaticToken,
    RevokeMcpClient(String),
    ClearMcpAuditLog,
    DismissTunFailureAlert,
    DismissStartupConfigQuarantine,
    ResolveMcpAuthRequest {
        request_id: String,
        approved: bool,
        grant_write: bool,
    },
    RefreshTapStatus,
    RefreshTapLogs,
    ClearTapLogs,
    LoadTapRules,
    UpdateTapRules {
        ruleset: TapRuleset,
    },
    StartTap {
        config: TapCaptureConfig,
    },
    StopTap,
    TakeOverTap(String),
    StopTapInstance(String),
    SetTapPaused {
        paused: bool,
    },
    UpdateTapConfig {
        config: TapCaptureConfig,
    },
    InstallTapCaCert,
    ExportTapCaCert {
        destination: String,
    },
    UpdateTapCore(String),
    LoadNetworkTestCache,
    SaveNetworkTestCache(Box<crate::domain::NetworkTestCacheSnapshot>),
    LoadNetworkTestConfig,
    AddCustomTestSite {
        name: String,
        url: String,
    },
    RemoveCustomTestSite {
        site_id: String,
    },
    UpdateIpProviderSettings(IpProviderSettings),
    ListNodes {
        source: String,
        include_hidden: bool,
        profile_id: Option<ProfileId>,
    },
    UpsertManualNode {
        node_id: Option<String>,
        display_name: Option<String>,
        tags: Option<Vec<String>>,
        uri: Option<String>,
        yaml: Option<String>,
        proxy: Option<serde_json::Value>,
        expected_revision: Option<u64>,
        include_hidden: bool,
    },
    SetNodeHidden {
        node_id: Option<String>,
        node_ref: Option<String>,
        hidden: bool,
        expected_revision: Option<u64>,
        include_hidden: bool,
    },
    DeleteManualNode {
        node_id: String,
        expected_revision: Option<u64>,
        include_hidden: bool,
    },
    CompareNodeRoutes {
        node_id: String,
        relays: Vec<String>,
    },
    ProbeNodeIp {
        node_ids: Vec<String>,
        node_refs: Vec<String>,
        timeout_secs: Option<u64>,
    },
    TestNodeDelay {
        node_refs: Vec<String>,
        url: String,
        timeout_ms: u32,
    },
    ApplyWithPendingRules(Box<UiAction>),
    ListRuleSets,
    SaveRuleSet(Box<crate::domain::RuleSet>),
    DeleteRuleSet(String),
    EditComposition(ProfileId),
    PreviewComposition {
        recipe: crate::domain::ComposedRecipe,
    },
    ComposeProfile {
        id: Option<ProfileId>,
        name: String,
        recipe: crate::domain::ComposedRecipe,
    },
    RegenerateComposedProfile {
        id: ProfileId,
    },
    GetPipelineConfig {
        id: Option<ProfileId>,
    },
    SavePipelineConfig {
        id: Option<ProfileId>,
        yaml: String,
        enabled: Option<bool>,
        expected_revision: Option<String>,
    },
}

fn subscribe_realtime() -> UiRequest {
    UiRequest::Runtime(RuntimeCommand::StartRealtime {
        topics: vec![
            RealtimeTopic::Traffic,
            RealtimeTopic::Memory,
            RealtimeTopic::Connections,
            RealtimeTopic::Logs,
        ],
    })
}

impl UiAction {
    pub fn requests(self) -> Vec<UiRequest> {
        match self {
            Self::Optimization(command) => vec![UiRequest::Optimization(command)],
            Self::Navigate(_) => Vec::new(),
            Self::RefreshLogSettings => {
                vec![UiRequest::Profile(AppCommand::GetCoreNetworkSettings)]
            }
            Self::RefreshHome => vec![
                UiRequest::Profile(AppCommand::GetRuntimeSettings),
                UiRequest::Profile(AppCommand::GetCoreNetworkSettings),
                UiRequest::Profile(AppCommand::ListProfiles),
                UiRequest::Runtime(RuntimeCommand::ListProxyGroups),
                UiRequest::Runtime(RuntimeCommand::ListRules),
                UiRequest::Runtime(RuntimeCommand::ListProviders),
                UiRequest::Runtime(RuntimeCommand::GetNetworkSettings),
                UiRequest::Runtime(RuntimeCommand::GetMode),
                UiRequest::SystemProxy(SystemProxyCommand::GetState),
                subscribe_realtime(),
            ],
            Self::RefreshProxies => vec![
                UiRequest::Runtime(RuntimeCommand::ListProxyGroups),
                UiRequest::Runtime(RuntimeCommand::GetMode),
            ],
            Self::RefreshRules => vec![
                UiRequest::Runtime(RuntimeCommand::ListRules),
                UiRequest::Runtime(RuntimeCommand::ListProviders),
            ],
            Self::RefreshProfiles => vec![
                UiRequest::Profile(AppCommand::ListProfiles),
                UiRequest::Profile(AppCommand::GetMergeConfig),
            ],
            Self::RefreshSettings => vec![
                UiRequest::Profile(AppCommand::GetCoreNetworkSettings),
                UiRequest::Profile(AppCommand::GetApplicationSettings),
                UiRequest::Profile(AppCommand::GetHelperStatus),
                UiRequest::Profile(AppCommand::GetMcpSnapshot),
                UiRequest::Profile(AppCommand::GetRuntimeSettings),
                UiRequest::Runtime(RuntimeCommand::GetNetworkSettings),
                UiRequest::SystemProxy(SystemProxyCommand::GetState),
            ],
            Self::CheckTailscale => vec![UiRequest::Profile(AppCommand::CheckTailscale)],
            Self::UpdateCoreNetworkSettings(settings) => vec![
                UiRequest::Profile(AppCommand::UpdateCoreNetworkSettings { settings }),
                UiRequest::Profile(AppCommand::GetRuntimeSettings),
                // Saving a free port can bring up the core for the first time.
                subscribe_realtime(),
                UiRequest::Runtime(RuntimeCommand::GetMode),
                UiRequest::Runtime(RuntimeCommand::GetNetworkSettings),
                UiRequest::Runtime(RuntimeCommand::ListProxyGroups),
                UiRequest::SystemProxy(SystemProxyCommand::GetState),
            ],
            Self::UpdateSystemProxySettings(settings) => vec![
                UiRequest::Profile(AppCommand::UpdateSystemProxySettings { settings }),
                UiRequest::Profile(AppCommand::GetApplicationSettings),
                UiRequest::Profile(AppCommand::GetRuntimeSettings),
                UiRequest::SystemProxy(SystemProxyCommand::GetState),
            ],
            Self::UpdateSettings(settings) => vec![
                UiRequest::Profile(AppCommand::UpdateApplicationSettings { settings }),
                UiRequest::Profile(AppCommand::GetApplicationSettings),
            ],
            Self::UpdateNetworkScenes(scenes) => vec![
                UiRequest::Profile(AppCommand::UpdateNetworkScenes { scenes }),
                UiRequest::Profile(AppCommand::GetApplicationSettings),
            ],
            Self::UpdateTailRemoteTargets(targets) => vec![
                UiRequest::Profile(AppCommand::UpdateTailRemoteTargets { targets }),
                UiRequest::Profile(AppCommand::GetApplicationSettings),
            ],
            Self::UpdateNetworkSettings(settings) => {
                vec![UiRequest::Runtime(RuntimeCommand::SetNetworkSettings {
                    settings,
                })]
            }
            Self::ExportDiagnostics { destination } => {
                vec![UiRequest::Profile(AppCommand::ExportDiagnostics {
                    destination,
                })]
            }
            Self::ExportApplicationSettings { destination } => {
                vec![UiRequest::Profile(AppCommand::ExportApplicationSettings {
                    destination,
                })]
            }
            // 导入先预览差异,由用户确认后再发 ImportApplicationSettings。
            Self::PreviewSettingsImport { source } => {
                vec![UiRequest::Profile(
                    AppCommand::PreviewApplicationSettingsImport { source },
                )]
            }
            Self::ImportApplicationSettings { source } => {
                vec![UiRequest::Profile(AppCommand::ImportApplicationSettings {
                    source,
                })]
            }
            Self::ResetSettingsScope(scope) => {
                vec![UiRequest::Profile(
                    AppCommand::ResetApplicationSettingsScope { scope },
                )]
            }
            Self::MoveProfile { id, up } => {
                vec![UiRequest::Profile(AppCommand::MoveProfile { id, up })]
            }
            Self::ImportGeoData(source) => {
                vec![UiRequest::Profile(AppCommand::ImportGeoData { source })]
            }
            Self::UpdateGeoData(kind) => {
                vec![UiRequest::Profile(AppCommand::UpdateGeoData { kind })]
            }
            Self::UpdateMihomo(version) => {
                vec![UiRequest::Profile(AppCommand::UpdateMihomo { version })]
            }
            Self::CheckUpdate(target) => {
                vec![UiRequest::Profile(AppCommand::CheckUpdate { target })]
            }
            // 更新与重启是单命令事务；失败时错误 toast 已足够，不做跟随刷新。
            Self::UpdateApplication(version) => {
                vec![UiRequest::Profile(AppCommand::UpdateApplication {
                    version,
                })]
            }
            Self::RestartApplication => {
                vec![UiRequest::Profile(AppCommand::RestartApplication)]
            }
            // 安装/卸载完成后立刻刷新 Helper 状态行。
            Self::InstallHelper => vec![
                UiRequest::Profile(AppCommand::InstallHelper),
                UiRequest::Profile(AppCommand::GetHelperStatus),
            ],
            Self::UninstallHelper => vec![
                UiRequest::Profile(AppCommand::UninstallHelper),
                UiRequest::Profile(AppCommand::GetHelperStatus),
            ],
            Self::LoadProfileYaml(id) => {
                vec![UiRequest::Profile(AppCommand::GetProfileYaml { id })]
            }
            Self::ImportProfile {
                id,
                name,
                yaml,
                source,
                update_policy,
            } => vec![
                UiRequest::Profile(AppCommand::ImportProfile {
                    id,
                    name,
                    yaml,
                    source,
                    update_policy,
                }),
                UiRequest::Profile(AppCommand::ListProfiles),
            ],
            Self::ImportRemoteProfile {
                id,
                name,
                url,
                update_policy,
                user_agent,
            } => vec![
                UiRequest::Profile(AppCommand::ImportRemoteProfile {
                    id,
                    name,
                    url,
                    update_policy,
                    user_agent,
                }),
                UiRequest::Profile(AppCommand::ListProfiles),
            ],
            Self::SelectProfile(id) => vec![
                UiRequest::Profile(AppCommand::SelectProfile { id }),
                UiRequest::Profile(AppCommand::ListProfiles),
                UiRequest::Profile(AppCommand::GetRuntimeSettings),
                // The first activation must also establish the GUI's subscription.
                subscribe_realtime(),
                // 启用后主动确认 Mihomo 控制链路，并立即刷新运行模式和内核状态。
                UiRequest::Runtime(RuntimeCommand::GetMode),
            ],
            Self::UpdateProfileYaml { id, yaml } => vec![
                UiRequest::Profile(AppCommand::UpdateProfileYaml { id, yaml }),
                UiRequest::Profile(AppCommand::ListProfiles),
            ],
            Self::ProfileScript(command) => vec![UiRequest::Profile(command)],
            Self::UpdateProfileDetails {
                id,
                name,
                source,
                update_policy,
                user_agent,
            } => vec![
                UiRequest::Profile(AppCommand::UpdateProfileDetails {
                    id,
                    name,
                    source,
                    update_policy,
                    user_agent,
                }),
                UiRequest::Profile(AppCommand::ListProfiles),
            ],
            Self::LoadMergeConfig => vec![UiRequest::Profile(AppCommand::GetMergeConfig)],
            Self::SaveMergeConfig { yaml } => vec![
                UiRequest::Profile(AppCommand::UpdateMergeConfig { yaml }),
                UiRequest::Profile(AppCommand::GetMergeConfig),
            ],
            Self::SetMergeEnabled(enabled) => {
                vec![UiRequest::Profile(AppCommand::SetMergeEnabled { enabled })]
            }
            Self::LoadProfileMergeConfig(id) => {
                vec![UiRequest::Profile(AppCommand::GetProfileMergeConfig { id })]
            }
            Self::SaveProfileMergeConfig { id, yaml } => vec![
                UiRequest::Profile(AppCommand::UpdateProfileMergeConfig {
                    id: id.clone(),
                    yaml,
                }),
                UiRequest::Profile(AppCommand::GetProfileMergeConfig { id }),
            ],
            Self::SetProfileMergeEnabled { id, enabled } => {
                vec![UiRequest::Profile(AppCommand::SetProfileMergeEnabled {
                    id,
                    enabled,
                })]
            }
            Self::PreviewProfileMergeConfig { id, yaml } => {
                vec![UiRequest::Profile(AppCommand::PreviewProfileMergeConfig {
                    id,
                    yaml,
                })]
            }
            Self::PinConnectionRule(request) => vec![
                UiRequest::Profile(AppCommand::PinConnectionRule { request }),
                UiRequest::Runtime(RuntimeCommand::ListRules),
                UiRequest::Profile(AppCommand::GetMergeConfig),
            ],
            Self::UndoLastPinnedRule => vec![
                UiRequest::Profile(AppCommand::UndoLastPinnedRule),
                UiRequest::Runtime(RuntimeCommand::ListRules),
                UiRequest::Profile(AppCommand::GetMergeConfig),
            ],
            Self::PreviewMergeConfig { id, yaml } => {
                vec![UiRequest::Profile(AppCommand::PreviewMergeConfig {
                    id,
                    yaml,
                })]
            }
            Self::LoadMergedYaml(id) => {
                vec![UiRequest::Profile(AppCommand::GetMergedProfileYaml { id })]
            }
            Self::LoadNodeYaml { node_ref, name } => {
                vec![UiRequest::Profile(AppCommand::GetNodeYaml {
                    node_ref,
                    name,
                })]
            }
            Self::LoadRuntimeConfigYaml => {
                vec![UiRequest::Profile(AppCommand::GetRuntimeConfigYaml)]
            }
            Self::LoadEffectiveDns => {
                vec![UiRequest::Profile(AppCommand::InspectEffectiveDns)]
            }
            Self::RevealRuntimeConfig => {
                vec![UiRequest::Profile(AppCommand::RevealRuntimeConfig)]
            }
            Self::DeleteProfile(id) => vec![
                UiRequest::Profile(AppCommand::DeleteProfile { id }),
                UiRequest::Profile(AppCommand::ListProfiles),
            ],
            Self::UpdateSubscriptionInBatch(id) => {
                vec![UiRequest::Profile(AppCommand::UpdateRemoteProfile { id })]
            }
            Self::UpdateRemoteProfile(id) => vec![
                UiRequest::Profile(AppCommand::UpdateRemoteProfile { id }),
                UiRequest::Profile(AppCommand::ListProfiles),
            ],
            Self::SetProfileUpdatePolicy { id, update_policy } => vec![
                UiRequest::Profile(AppCommand::SetProfileUpdatePolicy { id, update_policy }),
                UiRequest::Profile(AppCommand::ListProfiles),
            ],
            Self::SetMode(mode) => {
                vec![UiRequest::Runtime(RuntimeCommand::SetMode { mode })]
            }
            Self::SetSystemProxy { enabled } => {
                vec![UiRequest::SystemProxy(SystemProxyCommand::SetEnabled {
                    enabled,
                })]
            }
            Self::SelectProxy { group, proxy } => {
                vec![
                    UiRequest::Runtime(RuntimeCommand::SelectProxy { group, proxy }),
                    UiRequest::Runtime(RuntimeCommand::ListProxyGroups),
                ]
            }
            Self::TestDelay {
                provider,
                proxy,
                url,
                timeout_ms,
            } => vec![UiRequest::Runtime(RuntimeCommand::TestProxyDelay {
                provider,
                proxy,
                url,
                timeout_ms,
            })],
            Self::CloseAllConnections => {
                vec![UiRequest::Runtime(RuntimeCommand::CloseAllConnections)]
            }
            Self::CloseConnection(id) => {
                vec![UiRequest::Runtime(RuntimeCommand::CloseConnection { id })]
            }
            Self::UpdateProvider { kind, name } => vec![
                UiRequest::Runtime(RuntimeCommand::UpdateProvider { kind, name }),
                UiRequest::Runtime(RuntimeCommand::ListProviders),
            ],
            Self::LoadMcpSnapshot => vec![UiRequest::Profile(AppCommand::GetMcpSnapshot)],
            Self::UpdateMcpSettings(settings) => {
                vec![UiRequest::Profile(AppCommand::UpdateMcpSettings {
                    settings,
                })]
            }
            Self::RotateMcpStaticToken => {
                vec![UiRequest::Profile(AppCommand::RotateMcpStaticToken)]
            }
            Self::RevokeMcpClient(client_id) => {
                vec![UiRequest::Profile(AppCommand::RevokeMcpClient {
                    client_id,
                })]
            }
            Self::ClearMcpAuditLog => vec![UiRequest::Profile(AppCommand::ClearMcpAuditLog)],
            Self::DismissTunFailureAlert => {
                vec![UiRequest::Profile(AppCommand::DismissTunFailureAlert)]
            }
            Self::DismissStartupConfigQuarantine => {
                vec![UiRequest::Profile(
                    AppCommand::DismissStartupConfigQuarantine,
                )]
            }
            Self::ResolveMcpAuthRequest {
                request_id,
                approved,
                grant_write,
            } => vec![UiRequest::Profile(AppCommand::ResolveMcpAuthRequest {
                request_id,
                approved,
                grant_write,
            })],
            Self::RefreshTapStatus => vec![UiRequest::Tap(TapCommand::GetStatus)],
            Self::RefreshTapLogs => vec![UiRequest::Tap(TapCommand::GetLogs)],
            Self::ClearTapLogs => vec![UiRequest::Tap(TapCommand::ClearLogs)],
            Self::LoadTapRules => vec![UiRequest::Tap(TapCommand::GetRules)],
            Self::UpdateTapRules { ruleset } => {
                vec![UiRequest::Tap(TapCommand::UpdateRules { ruleset })]
            }
            Self::StartTap { config } => vec![UiRequest::Tap(TapCommand::Start { config })],
            Self::StopTap => vec![UiRequest::Tap(TapCommand::Stop)],
            Self::TakeOverTap(id) => vec![UiRequest::Tap(TapCommand::TakeOver { instance_id: id })],
            Self::StopTapInstance(id) => {
                vec![UiRequest::Tap(TapCommand::StopInstance { instance_id: id })]
            }
            Self::SetTapPaused { paused } => vec![UiRequest::Tap(TapCommand::SetPaused { paused })],
            Self::UpdateTapConfig { config } => {
                vec![UiRequest::Tap(TapCommand::UpdateConfig { config })]
            }
            Self::InstallTapCaCert => vec![UiRequest::Tap(TapCommand::InstallCaCert)],
            Self::ExportTapCaCert { destination } => {
                vec![UiRequest::Tap(TapCommand::ExportCaCert { destination })]
            }
            Self::UpdateTapCore(version) => {
                vec![UiRequest::Tap(TapCommand::UpdateCore { version })]
            }
            Self::LoadNetworkTestCache => {
                vec![UiRequest::Profile(AppCommand::GetNetworkTestCache)]
            }
            Self::SaveNetworkTestCache(snapshot) => {
                vec![UiRequest::Profile(AppCommand::SaveNetworkTestCache {
                    snapshot,
                })]
            }
            Self::LoadNetworkTestConfig => {
                vec![UiRequest::NetworkTest(NetworkTestCommand::GetState)]
            }
            Self::AddCustomTestSite { name, url } => {
                vec![UiRequest::NetworkTest(NetworkTestCommand::AddCustomSite {
                    name,
                    url,
                })]
            }
            Self::RemoveCustomTestSite { site_id } => vec![UiRequest::NetworkTest(
                NetworkTestCommand::RemoveCustomSite { site_id },
            )],
            Self::UpdateIpProviderSettings(settings) => vec![UiRequest::NetworkTest(
                NetworkTestCommand::UpdateIpProvider {
                    settings: Box::new(settings),
                },
            )],
            Self::ListNodes {
                source,
                include_hidden,
                profile_id,
            } => vec![UiRequest::Profile(AppCommand::ListNodes {
                source,
                include_hidden,
                profile_id,
            })],
            Self::UpsertManualNode {
                node_id,
                display_name,
                tags,
                uri,
                yaml,
                proxy,
                expected_revision,
                include_hidden,
            } => vec![
                UiRequest::Profile(AppCommand::UpsertManualNode {
                    node_id,
                    display_name,
                    tags,
                    uri,
                    yaml,
                    proxy: proxy.map(Box::new),
                    expected_revision,
                }),
                UiRequest::Profile(AppCommand::ListNodes {
                    source: "all".into(),
                    include_hidden,
                    profile_id: None,
                }),
            ],
            Self::SetNodeHidden {
                node_id,
                node_ref,
                hidden,
                expected_revision,
                include_hidden,
            } => vec![
                UiRequest::Profile(AppCommand::SetNodeHidden {
                    node_id,
                    node_ref,
                    hidden,
                    expected_revision,
                }),
                UiRequest::Profile(AppCommand::ListNodes {
                    source: "all".into(),
                    include_hidden,
                    profile_id: None,
                }),
            ],
            Self::DeleteManualNode {
                node_id,
                expected_revision,
                include_hidden,
            } => vec![
                UiRequest::Profile(AppCommand::DeleteManualNode {
                    node_id,
                    expected_revision,
                }),
                UiRequest::Profile(AppCommand::ListNodes {
                    source: "all".into(),
                    include_hidden,
                    profile_id: None,
                }),
            ],
            Self::CompareNodeRoutes { node_id, relays } => {
                vec![UiRequest::Profile(AppCommand::CompareNodeRoutes {
                    node_id,
                    relays,
                })]
            }
            Self::ProbeNodeIp {
                node_ids,
                node_refs,
                timeout_secs,
            } => vec![UiRequest::Profile(AppCommand::ProbeNodeIp {
                node_ids,
                node_refs,
                timeout_secs,
            })],
            Self::TestNodeDelay {
                node_refs,
                url,
                timeout_ms,
            } => vec![UiRequest::Profile(AppCommand::TestNodeDelay {
                node_refs,
                url,
                timeout_ms,
            })],
            Self::ApplyWithPendingRules(action) => {
                let mut requests = action.requests();
                if let Some(UiRequest::Profile(request)) = requests.first_mut() {
                    *request = AppCommand::ApplyWithPendingRules {
                        request: Box::new(request.clone()),
                    };
                }
                requests
            }
            Self::ListRuleSets => vec![UiRequest::Profile(AppCommand::ListRuleSets)],
            Self::SaveRuleSet(rule) => vec![UiRequest::Profile(AppCommand::SaveRuleSet { rule })],
            Self::DeleteRuleSet(id) => vec![UiRequest::Profile(AppCommand::DeleteRuleSet { id })],
            Self::EditComposition(id) => vec![
                UiRequest::Profile(AppCommand::ListNodes {
                    source: "all".into(),
                    include_hidden: true,
                    profile_id: None,
                }),
                UiRequest::Profile(AppCommand::ListRuleSets),
                UiRequest::Profile(AppCommand::GetComposition { id }),
            ],
            Self::PreviewComposition { recipe } => {
                vec![UiRequest::Profile(AppCommand::PreviewComposition {
                    recipe: Box::new(recipe),
                })]
            }
            Self::ComposeProfile { id, name, recipe } => vec![
                UiRequest::Profile(AppCommand::ComposeProfile {
                    id,
                    name,
                    recipe: Box::new(recipe),
                }),
                UiRequest::Profile(AppCommand::ListProfiles),
            ],
            Self::RegenerateComposedProfile { id } => vec![
                UiRequest::Profile(AppCommand::RegenerateComposedProfile { id }),
                UiRequest::Profile(AppCommand::ListProfiles),
            ],
            Self::GetPipelineConfig { id } => {
                vec![UiRequest::Profile(AppCommand::GetPipelineConfig { id })]
            }
            Self::SavePipelineConfig {
                id,
                yaml,
                enabled,
                expected_revision,
            } => vec![UiRequest::Profile(AppCommand::SavePipelineConfig {
                id,
                yaml,
                enabled,
                expected_revision,
            })],
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct LogBuffer {
    pub entries: VecDeque<LogEvent>,
    pub revision: u64,
    pub epoch: u64,
    bytes: usize,
}

impl LogBuffer {
    pub fn first_id(&self) -> u64 {
        self.revision.saturating_sub(self.entries.len() as u64)
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
        self.epoch = self.epoch.wrapping_add(1);
        self.revision = self.revision.wrapping_add(1);
    }

    fn push(&mut self, mut log: LogEvent, limit: usize) {
        // Both limits matter: a single noisy message may contain a large body.
        const MAX_LOG_BYTES: usize = 4 * 1024 * 1024;
        const MAX_LINE_BYTES: usize = 16 * 1024;
        if log.payload.len() > MAX_LINE_BYTES {
            let mut end = MAX_LINE_BYTES;
            while !log.payload.is_char_boundary(end) {
                end -= 1;
            }
            log.payload.truncate(end);
            log.payload.push_str(" …");
            log.payload.shrink_to_fit();
        }
        let bytes = log.level.len() + log.payload.len();
        while self.entries.len() >= limit || self.bytes + bytes > MAX_LOG_BYTES {
            let Some(old) = self.entries.pop_front() else {
                break;
            };
            self.bytes -= old.level.len() + old.payload.len();
        }
        self.bytes += bytes;
        self.entries.push_back(log);
        self.revision += 1;
    }
}

#[derive(Clone, Debug, Default)]
pub struct UiState {
    pub optimization: crate::optimization::Snapshot,
    pub daemon_capabilities: Vec<String>,
    /// Present while the daemon connection is unavailable; independent of command errors.
    pub connection_notice: Option<String>,
    /// Persistent TUN auto-recovery failure alert; stays visible across pages and window reopens
    /// until explicitly dismissed or TUN is toggled.
    pub tun_failure_alert: Option<TunFailureAlert>,
    /// Notice shown when incompatible persisted config files were quarantined on startup.
    pub startup_config_quarantine: Option<StartupConfigQuarantineNotice>,
    /// Platform desktop capabilities reported by the daemon (Linux GNOME/KDE/unknown detection).
    pub desktop_capabilities: DesktopCapabilities,
    /// Live global hotkey registration/authorization status reported by the daemon.
    pub global_hotkey_status: GlobalHotkeyStatus,
    discarded_request_id: u64,
    highest_request_id: u64,
    discarded_all_delay_request_id: u64,
    discarded_delay_request_ids: HashMap<String, u64>,
    pub page: Page,
    pub core_status: CoreStatus,
    pub mode: Option<RunMode>,
    pub traffic: Option<TrafficEvent>,
    pub memory: Option<MemoryEvent>,
    pub system_proxy: Option<SystemProxyState>,
    pub proxies: Arc<ProxySnapshot>,
    pub rules_revision: u64,
    pub proxy_revision: u64,
    /// Changes to routing and group membership, independent of delay samples.
    pub proxy_topology_revision: u64,
    pub rules: Arc<Vec<RuleEntry>>,
    pub providers_revision: u64,
    pub rule_sets: Vec<crate::domain::RuleSet>,
    pub rule_sets_revision: u64,
    pub rule_set_references: std::collections::BTreeMap<String, Vec<String>>,
    pub providers: Vec<ProviderSummary>,
    pub profiles: Vec<Profile>,
    pub selected_profile: Option<ProfileId>,
    pub profile_yaml: Option<(ProfileId, String)>,
    /// 全局 Merge 配置的 YAML 文本(供编辑)。
    pub merge_yaml: Option<String>,
    /// 全局 Merge 配置是否已加载并处于启用状态（`None` 表示尚未加载）。
    pub merge_config_enabled: Option<bool>,
    /// 各配置专属覆写（Profile Merge）的启用状态缓存。
    pub profile_merge_enabled: HashMap<ProfileId, bool>,
    /// 各配置最近一次从守护进程确认的 Profile Merge YAML 权威内容。
    pub authoritative_profile_merge: HashMap<ProfileId, String>,
    /// 自编辑器加载后被外部写操作（如固定分流/撤销）变更过的配置集合。
    pub profile_merge_externally_changed: HashSet<ProfileId>,
    /// 最近一次从连接页置顶的分流规则文本，用于展示撤销提示条。
    pub last_pinned_rule: Option<String>,
    /// 最近一次置顶规则所属的配置 ID，确保撤销与状态刷新只影响目标配置。
    pub last_pinned_profile: Option<ProfileId>,
    /// merge 增强后的合并结果预览(不含私有 controller 注入)。
    pub merged_yaml: Option<(ProfileId, String)>,
    pub runtime_settings: Option<RuntimeSettings>,
    pub application_settings: Option<ApplicationSettingsSnapshot>,
    pub network_settings: Option<NetworkSettings>,
    pub tailscale_status: crate::domain::TailscaleStatus,
    pub core_network_settings: Option<crate::domain::CoreNetworkSettings>,
    pub core_network_revision: u64,
    /// 最近一次检查得到的有效 DNS 配置与逐项来源（设置 → 网络 → DNS 弹窗展示）。
    pub effective_dns: Option<crate::domain::EffectiveDnsSnapshot>,
    pub effective_dns_error: Option<String>,
    pub helper_status: Option<HelperStatus>,
    pub mihomo_version: Option<String>,
    /// 最近一次应用更新检查结果（当前/最新版本与是否有更新）。
    pub update_checks: HashMap<UpdateTarget, Option<AppUpdateStatus>>,
    /// 已下载并就位、等待重启生效的应用版本。
    pub app_update_installed: Option<String>,
    pub last_diagnostic_path: Option<String>,
    /// 最近一次设置导入预览的结果,确认弹窗据此展示差异。
    pub settings_import_preview: Option<SettingsImportPreview>,
    /// 本地 MCP 服务配置、运行状态、客户端授权与近期调用快照（供设置页 S1 展示）。
    pub mcp_snapshot: Option<crate::domain::McpSnapshot>,
    /// 最近一条通过实时通道收到的 MCP 写操作记录（供 GUI 轻提示展示）。
    pub latest_mcp_activity: Option<crate::domain::McpAuditEntry>,
    /// 守护进程持有的测试页智能缓存快照（`None` 尚未请求，`Some(None)` 已查为空，`Some(Some(..))` 命中缓存）。
    pub network_test_cache: Option<Option<crate::domain::NetworkTestCacheSnapshot>>,
    /// 每次收到 `GetNetworkTestCache`/`SaveNetworkTestCache` 响应（或查询失败回退）时递增。
    pub network_test_cache_revision: u64,
    /// 守护进程持久化的网络测试自定义站点清单（由 `InitialSnapshot` 与 `UiResponse::NetworkTest` 同步）。
    pub network_test_sites: Vec<NetworkTestSite>,
    /// 守护进程持久化的 IP/ASN 检测源设置（由 `InitialSnapshot` 与 `UiResponse::NetworkTest` 同步）。
    pub ip_provider_settings: IpProviderSettings,
    /// 统一节点池（manual / subscription / provider）列表快照。
    pub nodes: Vec<crate::mcp::backend::McpNodeSummary>,
    pub nodes_revision: u64,
    pub nodes_include_hidden: bool,
    pub nodes_hidden_filtered_count: usize,
    pub nodes_loading: bool,
    pub node_probe_pending: bool,
    pub node_probe_remaining: usize,
    pub route_comparison: Vec<crate::config::NodeMetricsEntry>,
    /// 节点池按 `node_ref` 缓存的最近一次出口探测失败摘要（成功探测、重启探测、删除或断连时清空）。
    pub node_probe_errors: HashMap<String, String>,
    /// 已删除的手动节点 `node_ref`，用于忽略删除后迟到的 `NodeProbeCompleted` 事件。
    deleted_manual_node_refs: HashSet<String>,
    /// 节点池按 `node_ref` 独立缓存的延迟结果（严禁按显示名混用，与代理页 `delays` 隔离）。
    pub node_delays: HashMap<String, u32>,
    pub node_delay_errors: HashMap<String, AppError>,
    /// 节点池正在测速的 `node_ref` 集合。
    pub node_delay_pending: HashSet<String>,
    node_delay_pending_counts: HashMap<String, usize>,
    pub pipeline_revisions: HashMap<Option<ProfileId>, String>,
    pub pipeline_warnings_by_scope: HashMap<Option<ProfileId>, Vec<String>>,
    /// 每次测试页自定义站点或 IP 检测源配置从守护进程同步时递增。
    pub network_test_config_revision: u64,
    pub tap_status: TapSessionStatus,
    pub tap_busy: bool,
    pub tap_last_exported_path: Option<String>,
    pub connections: Option<Arc<ConnectionSnapshot>>,
    /// 从 daemon 初始快照加载的近期已关闭连接历史（最新在前）。
    pub closed_connections: Vec<crate::domain::ClosedConnectionEntry>,
    // Independent eviction, layout and clear state per LogSource.
    logs: [LogBuffer; 3],
    pub delays: HashMap<String, u32>,
    pub delay_errors: HashMap<String, AppError>,
    /// 正在测速的节点名，用于按节点渲染加载态。
    pub delay_pending: HashSet<String>,
    pub pending: HashSet<&'static str>,
    pending_requests: HashMap<u64, &'static str>,
    pending_proxy_writes: HashSet<u64>,
    pending_tap_writes: HashSet<u64>,
    /// Reads started since the last mutation can serve overlapping page refreshes.
    pending_refreshes: HashMap<u64, UiRequest>,
    /// Initial connect/reconnect refresh probes whose transient failures must not flash global errors.
    connect_refresh_requests: HashSet<u64>,
    in_connect_refresh: bool,
    latest_requests: HashMap<&'static str, u64>,
    latest_delay_requests: HashMap<String, u64>,
    pub last_error: Option<AppError>,
    last_error_from_write: bool,
}

impl UiState {
    pub(crate) fn set_selected_profile(&mut self, selected: Option<ProfileId>) {
        if self.selected_profile != selected {
            self.selected_profile = selected;
            self.proxy_topology_revision = self.proxy_topology_revision.wrapping_add(1);
        }
    }

    pub fn tailscale_settings(&self) -> Option<&crate::domain::TailscaleSettings> {
        self.core_network_settings
            .as_ref()
            .map(|settings| settings.tailscale.as_ref())
    }

    pub fn is_tailnet_only(&self, name: &str) -> bool {
        self.proxies.proxies.get(name).is_some_and(|detail| {
            crate::domain::tailscale_outbound_mode(name, detail, self.tailscale_settings())
                == crate::domain::TailscaleOutboundMode::TailnetOnly
        })
    }

    fn clear_proxy_delay_cache(&mut self, name: &str) {
        let fence = self
            .highest_request_id
            .max(self.latest_delay_requests.get(name).copied().unwrap_or(0));
        if fence > 0 {
            self.discarded_delay_request_ids
                .entry(name.to_owned())
                .and_modify(|existing| *existing = (*existing).max(fence))
                .or_insert(fence);
        }
        self.delays.remove(name);
        self.delay_errors.remove(name);
        self.delay_pending.remove(name);
        self.latest_delay_requests.remove(name);
    }

    fn clear_all_delay_caches(&mut self) {
        let max_delay = self
            .latest_delay_requests
            .values()
            .copied()
            .max()
            .unwrap_or(0);
        let fence = self.highest_request_id.max(max_delay);
        if fence > 0 {
            self.discarded_all_delay_request_id = self.discarded_all_delay_request_id.max(fence);
        }
        self.discarded_delay_request_ids.clear();
        self.delays.clear();
        self.delay_errors.clear();
        self.delay_pending.clear();
        self.latest_delay_requests.clear();
        self.proxy_revision = self.proxy_revision.wrapping_add(1);
    }

    fn clear_node_delay_ref(&mut self, node_ref: &str) {
        self.node_delays.remove(node_ref);
        self.node_delay_errors.remove(node_ref);
        self.node_probe_errors.remove(node_ref);
        self.node_delay_pending.remove(node_ref);
        self.node_delay_pending_counts.remove(node_ref);
    }

    fn clear_node_delay_prefix(&mut self, prefix: &str) {
        self.node_delays.retain(|key, _| !key.starts_with(prefix));
        self.node_delay_errors
            .retain(|key, _| !key.starts_with(prefix));
        self.node_probe_errors
            .retain(|key, _| !key.starts_with(prefix));
        self.node_delay_pending
            .retain(|key| !key.starts_with(prefix));
        self.node_delay_pending_counts
            .retain(|key, _| !key.starts_with(prefix));
    }

    pub(crate) fn is_deleted_manual_node_ref(&self, node_ref: &str) -> bool {
        self.deleted_manual_node_refs.contains(node_ref)
            || (node_ref.starts_with("manual:")
                && !self.nodes.is_empty()
                && !self.nodes.iter().any(|node| node.node_ref == node_ref))
    }

    fn clear_node_probe_targets(&mut self, node_ids: &[String], node_refs: &[String]) {
        if node_ids.is_empty() && node_refs.is_empty() {
            self.node_probe_errors.clear();
            return;
        }
        for node_ref in node_refs {
            let trimmed = node_ref.trim();
            if !trimmed.is_empty() {
                self.node_probe_errors.remove(trimmed);
            }
        }
        for node_id in node_ids {
            let trimmed = node_id.trim();
            if !trimmed.is_empty() {
                self.node_probe_errors.remove(&format!("manual:{trimmed}"));
            }
        }
    }

    fn finish_node_delay_pending(&mut self, node_ref: &str) {
        if let Some(count) = self.node_delay_pending_counts.get_mut(node_ref) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.node_delay_pending_counts.remove(node_ref);
                self.node_delay_pending.remove(node_ref);
            }
        } else {
            self.node_delay_pending.remove(node_ref);
        }
    }

    pub fn system_proxy_switching(&self) -> bool {
        !self.pending_proxy_writes.is_empty()
    }

    pub fn pending_request_count(&self) -> usize {
        self.pending_requests.len()
    }

    pub fn merge_config_enabled(&self) -> Option<bool> {
        self.merge_config_enabled.or_else(|| {
            self.merge_yaml
                .as_deref()
                .and_then(|yaml| crate::config::parse_merge_yaml(yaml).ok())
                .map(|config| !config.steps.is_empty())
        })
    }

    pub fn profile_merge_enabled(&self, id: &ProfileId) -> Option<bool> {
        self.profile_merge_enabled.get(id).copied()
    }

    pub fn pipeline_revision_for(&self, id: Option<&ProfileId>) -> Option<&str> {
        self.pipeline_revisions
            .get(&id.cloned())
            .map(String::as_str)
    }

    pub fn pipeline_warnings_for(&self, id: Option<&ProfileId>) -> &[String] {
        self.pipeline_warnings_by_scope
            .get(&id.cloned())
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn has_pending_refresh(&self, request: &UiRequest) -> bool {
        self.pending_refreshes
            .values()
            .any(|pending| pending == request)
    }

    pub fn disconnect(&mut self, message: String) {
        self.tailscale_status = Default::default();
        self.connection_notice = Some(message);
        self.discarded_request_id = self
            .discarded_request_id
            .max(self.pending_requests.keys().copied().max().unwrap_or(0));
        self.discarded_delay_request_ids.clear();
        self.pending.clear();
        self.pending_requests.clear();
        self.pending_proxy_writes.clear();
        self.pending_tap_writes.clear();
        self.tap_busy = false;
        self.pending_refreshes.clear();
        self.connect_refresh_requests.clear();
        self.in_connect_refresh = false;
        self.latest_requests.clear();
        self.latest_delay_requests.clear();
        self.delay_pending.clear();
        self.node_delay_pending.clear();
        self.node_delay_pending_counts.clear();
        self.nodes_loading = false;
        self.node_probe_remaining = 0;
        self.node_probe_pending = false;
        self.node_probe_errors.clear();
        self.deleted_manual_node_refs.clear();
        self.core_status = CoreStatus::Offline;
    }

    pub fn begin_connect_refresh(&mut self) {
        self.in_connect_refresh = true;
    }

    pub fn end_connect_refresh(&mut self) {
        self.in_connect_refresh = false;
    }

    pub fn begin_envelope(&mut self, envelope: &UiRequestEnvelope) {
        self.highest_request_id = self.highest_request_id.max(envelope.request_id);
        if self.in_connect_refresh {
            self.connect_refresh_requests.insert(envelope.request_id);
        }
        if matches!(&envelope.request, UiRequest::SystemProxy(command) if !matches!(command, SystemProxyCommand::GetState))
        {
            self.pending_proxy_writes.insert(envelope.request_id);
        }
        if matches!(
            &envelope.request,
            UiRequest::Tap(
                TapCommand::Start { .. }
                    | TapCommand::Stop
                    | TapCommand::TakeOver { .. }
                    | TapCommand::StopInstance { .. }
                    | TapCommand::SetPaused { .. }
                    | TapCommand::UpdateConfig { .. }
                    | TapCommand::InstallCaCert
            )
        ) {
            self.pending_tap_writes.insert(envelope.request_id);
            self.tap_busy = true;
        }
        let refresh_request = matches!(
            &envelope.request,
            UiRequest::Profile(
                AppCommand::GetRuntimeSettings
                    | AppCommand::GetCoreNetworkSettings
                    | AppCommand::GetApplicationSettings
                    | AppCommand::GetHelperStatus
                    | AppCommand::GetMcpSnapshot
                    | AppCommand::GetNetworkTestCache
                    | AppCommand::ListProfiles
                    | AppCommand::GetMergeConfig
                    | AppCommand::GetProfileMergeConfig { .. }
            ) | UiRequest::Runtime(
                RuntimeCommand::GetMode
                    | RuntimeCommand::GetNetworkSettings
                    | RuntimeCommand::ListProxyGroups
                    | RuntimeCommand::ListRules
                    | RuntimeCommand::ListProviders
                    | RuntimeCommand::StartRealtime { .. }
            ) | UiRequest::SystemProxy(SystemProxyCommand::GetState)
                | UiRequest::NetworkTest(NetworkTestCommand::GetState)
                | UiRequest::Tap(
                    TapCommand::GetStatus | TapCommand::GetLogs | TapCommand::GetRules
                )
        );
        if refresh_request {
            self.pending_refreshes
                .insert(envelope.request_id, envelope.request.clone());
        } else if envelope.request.risk() != CommandRisk::ReadOnly {
            // A refresh after a mutation must read the new state, even if an older
            // query is still running. Mutation commands themselves are never merged.
            self.pending_refreshes.clear();
        }
        let key = request_key(&envelope.request);
        self.pending_requests.insert(envelope.request_id, key);
        self.latest_requests.insert(key, envelope.request_id);
        if let UiRequest::Runtime(RuntimeCommand::TestProxyDelay { proxy, .. }) = &envelope.request
        {
            self.latest_delay_requests
                .insert(proxy.clone(), envelope.request_id);
        }
        self.begin(&envelope.request);
    }

    pub fn navigate(&mut self, page: Page) {
        self.page = page;
    }

    pub fn begin(&mut self, request: &UiRequest) {
        self.pending.insert(request_key(request));
        if matches!(request, UiRequest::Profile(AppCommand::ListNodes { .. })) {
            self.nodes_loading = true;
        }
        if let UiRequest::Profile(AppCommand::CheckUpdate { target }) = request {
            self.update_checks.remove(target);
        }
        if let UiRequest::Runtime(RuntimeCommand::TestProxyDelay { proxy, .. }) = request {
            self.delay_pending.insert(proxy.clone());
            self.delay_errors.remove(proxy);
        }
        if let UiRequest::Profile(AppCommand::ProbeNodeIp {
            node_ids,
            node_refs,
            ..
        }) = request
        {
            self.clear_node_probe_targets(node_ids, node_refs);
        }
        if let UiRequest::Profile(AppCommand::TestNodeDelay { node_refs, .. }) = request {
            let mut seen = HashSet::new();
            for node_ref in node_refs {
                let trimmed = node_ref.trim();
                if !trimmed.is_empty() && seen.insert(trimmed.to_owned()) {
                    let key = trimmed.to_owned();
                    *self
                        .node_delay_pending_counts
                        .entry(key.clone())
                        .or_insert(0) += 1;
                    self.node_delay_pending.insert(key.clone());
                    self.node_delay_errors.remove(&key);
                }
            }
        }
        if !matches!(
            request,
            UiRequest::Tap(TapCommand::GetLogs | TapCommand::GetRules)
                | UiRequest::Profile(AppCommand::CheckUpdate { .. })
        ) {
            self.last_error = None;
            self.last_error_from_write = false;
        }
    }

    pub fn set_error(&mut self, error: AppError) {
        self.last_error = Some(error);
        self.last_error_from_write = true;
    }

    pub fn clear_error(&mut self) {
        self.last_error = None;
        self.last_error_from_write = false;
    }

    fn clear_transient_read_error(&mut self) {
        if !self.last_error_from_write
            && self.last_error.as_ref().is_some_and(|error| {
                matches!(
                    error.code,
                    ErrorCode::CoreUnavailable
                        | ErrorCode::RequestTimeout
                        | ErrorCode::ConfigValidationAborted
                        | ErrorCode::ConfigValidationTimeout
                )
            })
        {
            self.last_error = None;
        }
    }

    pub fn fail(&mut self, request: &UiRequest, error: AppError) {
        self.fail_with_origin(request, error, false);
    }

    fn fail_with_origin(&mut self, request: &UiRequest, error: AppError, is_connect_refresh: bool) {
        self.pending.remove(request_key(request));
        if matches!(request, UiRequest::Profile(AppCommand::ListNodes { .. })) {
            self.nodes_loading = false;
        }
        if matches!(request, UiRequest::Profile(AppCommand::UndoLastPinnedRule))
            && error.code == ErrorCode::Conflict
        {
            self.last_pinned_rule = None;
            self.last_pinned_profile = None;
        }
        if matches!(request, UiRequest::Profile(AppCommand::CheckTailscale)) {
            self.tailscale_status = crate::domain::TailscaleStatus::Unconfirmed;
        }
        if matches!(request, UiRequest::Profile(AppCommand::GetRuntimeSettings)) {
            self.runtime_settings = None;
        }
        if matches!(request, UiRequest::Profile(AppCommand::GetNetworkTestCache)) {
            if self.network_test_cache.is_none() {
                self.network_test_cache = Some(None);
            }
            self.network_test_cache_revision = self.network_test_cache_revision.wrapping_add(1);
        }
        if let UiRequest::Runtime(RuntimeCommand::TestProxyDelay { proxy, .. }) = request {
            self.delay_pending.remove(proxy);
            self.delays.remove(proxy);
            if self.is_tailnet_only(proxy) {
                self.delay_errors.remove(proxy);
            } else {
                self.delay_errors.insert(proxy.clone(), error.clone());
            }
            self.proxy_revision = self.proxy_revision.wrapping_add(1);
            // A node's timeout/rejection says nothing about the health of the core.
            if error.code != ErrorCode::CoreUnavailable {
                return;
            }
        }
        if let UiRequest::Profile(AppCommand::TestNodeDelay { node_refs, .. }) = request {
            let mut seen = HashSet::new();
            for node_ref in node_refs {
                let trimmed = node_ref.trim();
                if !trimmed.is_empty() && seen.insert(trimmed.to_owned()) {
                    self.finish_node_delay_pending(trimmed);
                    self.node_delays.remove(trimmed);
                    self.node_delay_errors
                        .insert(trimmed.to_owned(), error.clone());
                }
            }
            if error.code != ErrorCode::CoreUnavailable {
                return;
            }
        }
        if (matches!(request, UiRequest::Runtime(_)) && error.code == ErrorCode::CoreUnavailable)
            || (matches!(
                request,
                UiRequest::Runtime(RuntimeCommand::GetMode | RuntimeCommand::GetNetworkSettings)
            ) && matches!(
                error.code,
                ErrorCode::ConfigValidationTimeout
                    | ErrorCode::ConfigValidationAborted
                    | ErrorCode::Conflict
            ))
        {
            self.core_status = CoreStatus::Offline;
        }
        if matches!(request, UiRequest::Tap(_)) && self.pending_tap_writes.is_empty() {
            self.tap_busy = false;
        }
        // Manual checks report failures in a toast. Background checks stay quiet.
        if matches!(request, UiRequest::Profile(AppCommand::CheckUpdate { .. }))
            || is_helper_user_canceled(request, &error)
        {
            return;
        }
        if is_suppressed_transient_probe_error(request, &error, is_connect_refresh) {
            return;
        }
        if is_write_request(request) {
            self.set_error(error);
        } else if !self.last_error_from_write {
            self.last_error = Some(error);
        }
    }

    pub fn apply_runtime(&mut self, request: &RuntimeCommand, result: RuntimeCommandResult) {
        self.pending
            .remove(request_key(&UiRequest::Runtime(request.clone())));
        self.core_status = CoreStatus::Running;
        self.clear_transient_read_error();
        if matches!(
            request,
            RuntimeCommand::ListProxyGroups
                | RuntimeCommand::SelectProxy { .. }
                | RuntimeCommand::TestProxyDelay { .. }
        ) {
            self.proxy_revision = self.proxy_revision.wrapping_add(1);
        }
        match result.output {
            RuntimeCommandOutput::None => {
                if let RuntimeCommand::SelectProxy { group, proxy } = request {
                    let group_index = self
                        .proxies
                        .groups
                        .iter()
                        .position(|entry| entry.name == *group);
                    let needs_selection =
                        |selected: &Option<String>| selected.as_ref() != Some(proxy);
                    if group_index
                        .is_some_and(|i| needs_selection(&self.proxies.groups[i].selected))
                        || self
                            .proxies
                            .proxies
                            .get(group)
                            .is_some_and(|entry| needs_selection(&entry.selected))
                    {
                        let snapshot = Arc::make_mut(&mut self.proxies);
                        if let Some(i) = group_index {
                            snapshot.groups[i].selected = Some(proxy.clone());
                        }
                        if let Some(entry) = snapshot.proxies.get_mut(group) {
                            entry.selected = Some(proxy.clone());
                        }
                        self.proxy_topology_revision = self.proxy_topology_revision.wrapping_add(1);
                    }
                }
            }
            RuntimeCommandOutput::Version(version) => {
                self.mihomo_version = Some(version);
            }
            RuntimeCommandOutput::Mode(mode) => self.mode = Some(mode),
            RuntimeCommandOutput::ProxyGroups(snapshot) => {
                let tailscale = self.tailscale_settings().cloned();
                let tailscale_ref = tailscale.as_ref();
                let mode_changed = |name: &str, next: &crate::domain::ProxyDetails| {
                    self.proxies.proxies.get(name).is_some_and(|prev| {
                        crate::domain::tailscale_outbound_mode(name, prev, tailscale_ref)
                            != crate::domain::tailscale_outbound_mode(name, next, tailscale_ref)
                    })
                };
                self.delays.retain(|name, _| {
                    snapshot.proxies.get(name).is_some_and(|detail| {
                        crate::domain::tailscale_outbound_mode(name, detail, tailscale_ref)
                            != crate::domain::TailscaleOutboundMode::TailnetOnly
                            && !mode_changed(name, detail)
                    })
                });
                self.delay_errors.retain(|name, _| {
                    snapshot.proxies.get(name).is_some_and(|detail| {
                        crate::domain::tailscale_outbound_mode(name, detail, tailscale_ref)
                            != crate::domain::TailscaleOutboundMode::TailnetOnly
                            && !mode_changed(name, detail)
                    })
                });
                self.delay_pending.retain(|name| {
                    snapshot.proxies.get(name).is_some_and(|detail| {
                        crate::domain::tailscale_outbound_mode(name, detail, tailscale_ref)
                            != crate::domain::TailscaleOutboundMode::TailnetOnly
                    })
                });
                for (name, proxy) in &snapshot.proxies {
                    if crate::domain::tailscale_outbound_mode(name, proxy, tailscale_ref)
                        == crate::domain::TailscaleOutboundMode::TailnetOnly
                    {
                        continue;
                    }
                    if let Some(delay) = proxy.delay {
                        self.delays.entry(name.clone()).or_insert(delay);
                    }
                }
                // Both maps are ordered. Ignore latency and transport capabilities here.
                if self.proxies.groups != snapshot.groups
                    || self.proxies.proxies.len() != snapshot.proxies.len()
                    || self.proxies.proxies.iter().zip(&snapshot.proxies).any(
                        |((name, prev), (next_name, next))| {
                            name != next_name
                                || prev.kind != next.kind
                                || prev.selected != next.selected
                                || prev.hidden != next.hidden
                                || prev.tailscale_exit_node != next.tailscale_exit_node
                        },
                    )
                {
                    self.proxy_topology_revision = self.proxy_topology_revision.wrapping_add(1);
                }
                self.proxies = Arc::new(snapshot);
            }
            RuntimeCommandOutput::Rules(rules) => {
                self.rules = Arc::new(rules);
                self.rules_revision = self.rules_revision.wrapping_add(1);
            }
            RuntimeCommandOutput::Providers(providers) => {
                self.providers = providers;
                self.providers_revision = self.providers_revision.wrapping_add(1);
            }
            RuntimeCommandOutput::Connections(snapshot) => {
                self.apply_realtime(RealtimeEvent::Connections(snapshot));
            }
            RuntimeCommandOutput::NetworkSettings(settings) => {
                if settings.tun_enabled
                    || matches!(request, RuntimeCommand::SetNetworkSettings { .. })
                {
                    self.tun_failure_alert = None;
                }
                self.network_settings = Some(settings);
            }
            RuntimeCommandOutput::Delay(delay) => {
                if let RuntimeCommand::TestProxyDelay { proxy, .. } = request {
                    self.delay_pending.remove(proxy);
                    self.delay_errors.remove(proxy);
                    if self.is_tailnet_only(proxy) {
                        self.delays.remove(proxy);
                    } else {
                        self.delays.insert(proxy.clone(), delay);
                    }
                }
            }
            RuntimeCommandOutput::Realtime(events) => {
                for event in events {
                    self.apply_realtime(event);
                }
            }
        }
    }

    pub fn apply_profile(&mut self, request: &AppCommand, result: AppCommandResult) {
        self.pending
            .remove(request_key(&UiRequest::Profile(request.clone())));
        match result.output {
            AppCommandOutput::Tailscale(status) => self.tailscale_status = status,
            AppCommandOutput::CoreNetworkSettings(settings) => {
                let is_update = matches!(request, AppCommand::UpdateCoreNetworkSettings { .. });
                let tailscale_changed = self
                    .core_network_settings
                    .as_ref()
                    .is_some_and(|prev| prev.tailscale != settings.tailscale);
                let mut exit_changed = self
                    .tailscale_settings()
                    .filter(|ts| ts.enabled)
                    .map(|ts| ts.exit_node)
                    != settings
                        .tailscale
                        .enabled
                        .then_some(settings.tailscale.exit_node);
                let verge_tailscale_tailnet_only =
                    settings.tailscale.enabled && settings.tailscale.exit_node.is_none();
                if is_update {
                    self.tailscale_status = Default::default();
                }
                if is_update || tailscale_changed || verge_tailscale_tailnet_only {
                    let had_cached = self.delays.contains_key(crate::domain::TAILSCALE_PROXY)
                        || self
                            .delay_errors
                            .contains_key(crate::domain::TAILSCALE_PROXY)
                        || self.delay_pending.contains(crate::domain::TAILSCALE_PROXY);
                    self.clear_proxy_delay_cache(crate::domain::TAILSCALE_PROXY);
                    let mut snapshot_touched = false;
                    if self
                        .proxies
                        .proxies
                        .contains_key(crate::domain::TAILSCALE_PROXY)
                    {
                        let snapshot = Arc::make_mut(&mut self.proxies);
                        if let Some(detail) =
                            snapshot.proxies.get_mut(crate::domain::TAILSCALE_PROXY)
                            && crate::domain::is_tailscale_proxy_kind(&detail.kind)
                        {
                            if is_update || tailscale_changed || verge_tailscale_tailnet_only {
                                detail.delay = None;
                            }
                            if settings.tailscale.enabled {
                                let has_exit = Some(settings.tailscale.exit_node.is_some());
                                exit_changed |= detail.tailscale_exit_node != has_exit;
                                detail.tailscale_exit_node = has_exit;
                            }
                            snapshot_touched = true;
                        }
                    }
                    if had_cached || snapshot_touched || tailscale_changed {
                        self.proxy_revision = self.proxy_revision.wrapping_add(1);
                    }
                }
                let buffer = &mut self.logs[LogSource::Mihomo as usize];
                let before = buffer.entries.len();
                buffer
                    .entries
                    .retain(|log| log_meets_level(&log.level, &settings.log_level));
                if before != buffer.entries.len() {
                    buffer.epoch = buffer.epoch.wrapping_add(1);
                    buffer.bytes = buffer
                        .entries
                        .iter()
                        .map(|log| log.level.len() + log.payload.len())
                        .sum();
                    buffer.revision += 1;
                }
                if exit_changed {
                    self.proxy_topology_revision = self.proxy_topology_revision.wrapping_add(1);
                }
                self.core_network_settings = Some(settings);
                if is_update {
                    self.core_network_revision = self.core_network_revision.wrapping_add(1);
                }
            }
            AppCommandOutput::RuntimeSettings(settings) => {
                self.runtime_settings = Some(settings);
            }
            AppCommandOutput::ApplicationSettings(settings) => {
                let channel_changed = self.application_settings.as_ref().is_some_and(|prev| {
                    prev.settings.update_channel != settings.settings.update_channel
                });
                if channel_changed {
                    self.update_checks.remove(&UpdateTarget::App);
                }
                self.application_settings = Some(*settings);
            }
            AppCommandOutput::HelperStatus(status) => {
                self.helper_status = Some(status);
            }
            AppCommandOutput::DiagnosticsExported { path } => {
                self.last_diagnostic_path = Some(path);
            }
            AppCommandOutput::ApplicationSettingsExported { path } => {
                self.last_diagnostic_path = Some(path);
            }
            AppCommandOutput::ApplicationSettingsImportPreview(preview) => {
                self.settings_import_preview = Some(preview);
            }
            AppCommandOutput::MihomoUpdated { version } => {
                self.mihomo_version = Some(version);
                self.update_checks.remove(&UpdateTarget::Mihomo);
            }
            AppCommandOutput::UpdateChecked(status) => {
                if let AppCommand::CheckUpdate { target } = request {
                    if *target == UpdateTarget::Mihomo {
                        self.mihomo_version =
                            status.as_ref().and_then(|s| s.current_version.clone());
                    }
                    self.update_checks.insert(*target, status);
                }
            }
            AppCommandOutput::ApplicationUpdated { version, .. } => {
                // 更新已就位：清掉检查快照，UI 改显示“重启生效”状态。
                self.app_update_installed = Some(version);
                self.update_checks.remove(&UpdateTarget::App);
            }
            AppCommandOutput::Profiles { profiles, selected } => {
                self.profiles = profiles;
                self.set_selected_profile(selected);
            }
            AppCommandOutput::ProfileYaml { id, yaml } => {
                self.profile_yaml = Some((id, yaml));
            }
            AppCommandOutput::ProfileScript(_) | AppCommandOutput::ScriptPreview(_) => {}
            AppCommandOutput::MergeConfigYaml { yaml, enabled } => {
                if let Some(enabled) = enabled {
                    self.merge_config_enabled = Some(enabled);
                } else if self.merge_config_enabled.is_none() {
                    self.merge_config_enabled = crate::config::parse_merge_yaml(&yaml)
                        .ok()
                        .map(|config| !config.steps.is_empty());
                }
                self.merge_yaml = Some(yaml);
            }
            AppCommandOutput::ProfileMergeConfigYaml { id, yaml, enabled } => {
                if let Some(enabled) = enabled {
                    self.profile_merge_enabled.insert(id.clone(), enabled);
                } else if !self.profile_merge_enabled.contains_key(&id)
                    && let Ok(config) = crate::config::parse_merge_yaml(&yaml)
                {
                    self.profile_merge_enabled
                        .insert(id.clone(), !config.steps.is_empty());
                }
                self.profile_merge_externally_changed.remove(&id);
                self.authoritative_profile_merge.insert(id, yaml);
            }
            AppCommandOutput::MergedProfileYaml { id, yaml } => {
                self.merged_yaml = Some((id, yaml));
            }
            AppCommandOutput::RuntimeConfigYaml(_) | AppCommandOutput::NodeYaml(_) => {}
            AppCommandOutput::EffectiveDns(snapshot) => {
                self.effective_dns = Some(*snapshot);
                self.effective_dns_error = None;
            }
            AppCommandOutput::PinnedRule {
                rule,
                profile_id,
                enabled,
            } => {
                if let Some(pid) = profile_id {
                    self.profile_merge_enabled
                        .insert(pid.clone(), enabled.unwrap_or(true));
                    self.profile_merge_externally_changed.insert(pid.clone());
                    if self.selected_profile.as_ref() == Some(&pid) {
                        self.last_pinned_rule = Some(rule);
                        self.last_pinned_profile = Some(pid);
                    }
                } else {
                    self.last_pinned_rule = Some(rule);
                    self.last_pinned_profile = self.selected_profile.clone();
                    if let Some(id) = self.selected_profile.clone() {
                        self.profile_merge_externally_changed.insert(id);
                    }
                }
            }
            AppCommandOutput::RecentLogs(_)
            | AppCommandOutput::PinRulePreview { .. }
            | AppCommandOutput::MergePreviewDiff(_)
            | AppCommandOutput::RuntimeConfigAudit(_) => {}
            AppCommandOutput::McpSnapshot(snapshot) => {
                self.mcp_snapshot = Some(snapshot);
            }
            AppCommandOutput::NetworkTestCache(snapshot) => {
                self.network_test_cache = Some(snapshot.map(|boxed| *boxed));
                self.network_test_cache_revision = self.network_test_cache_revision.wrapping_add(1);
            }
            AppCommandOutput::NodesList(out) => {
                for node in &out.nodes {
                    self.deleted_manual_node_refs.remove(&node.node_ref);
                    if node.metrics.as_ref().is_some_and(|m| m.revision_stale) {
                        self.node_delays.remove(&node.node_ref);
                    }
                }
                self.nodes = out.nodes;
                self.nodes_revision = out.revision;
                self.nodes_hidden_filtered_count = out.hidden_filtered_count;
                self.nodes_loading = false;
            }
            AppCommandOutput::ManualNodeUpserted(out) => {
                self.nodes_revision = self.nodes_revision.max(out.revision);
                if !out.node_id.is_empty() {
                    let node_ref = format!("manual:{}", out.node_id);
                    self.deleted_manual_node_refs.remove(&node_ref);
                    self.clear_node_delay_ref(&node_ref);
                }
                for id in &out.node_ids {
                    if !id.is_empty() {
                        let node_ref = format!("manual:{id}");
                        self.deleted_manual_node_refs.remove(&node_ref);
                        self.clear_node_delay_ref(&node_ref);
                    }
                }
            }
            AppCommandOutput::NodeHiddenUpdated(out) => {
                self.nodes_revision = self.nodes_revision.max(out.revision);
            }
            AppCommandOutput::ManualNodeDeleted {
                node_id, revision, ..
            } => {
                self.nodes_revision = self.nodes_revision.max(revision);
                self.node_probe_remaining = 0;
                self.node_probe_pending = false;
                let node_ref = format!("manual:{node_id}");
                self.deleted_manual_node_refs.insert(node_ref.clone());
                self.clear_node_delay_ref(&node_ref);
            }
            AppCommandOutput::NodeProbeStarted { requested, .. } => {
                self.node_probe_remaining = self.node_probe_remaining.saturating_add(requested);
                self.node_probe_pending = self.node_probe_remaining > 0;
                if let AppCommand::ProbeNodeIp {
                    node_ids,
                    node_refs,
                    ..
                } = request
                {
                    self.clear_node_probe_targets(node_ids, node_refs);
                } else {
                    self.node_probe_errors.clear();
                }
            }
            AppCommandOutput::NodeDelayStarted { .. } => {}
            AppCommandOutput::RuleSets {
                rules, references, ..
            } => {
                self.rule_sets_revision = self.rule_sets_revision.wrapping_add(1);
                self.rule_sets = rules;
                self.rule_set_references = references;
            }
            AppCommandOutput::Composition { .. }
            | AppCommandOutput::CompositionPreview { .. }
            | AppCommandOutput::CompositionReview { .. } => {}
            AppCommandOutput::ComposedProfile(result) => {
                self.nodes_revision = self.nodes_revision.max(result.revision);
            }
            AppCommandOutput::PipelineConfig {
                id,
                yaml,
                enabled,
                revision,
                steps: _,
                warnings,
            } => {
                match &id {
                    Some(profile_id) => {
                        if let Some(enabled) = enabled {
                            self.profile_merge_enabled
                                .insert(profile_id.clone(), enabled);
                        } else if !self.profile_merge_enabled.contains_key(profile_id)
                            && let Ok(config) = crate::config::parse_merge_yaml(&yaml)
                        {
                            self.profile_merge_enabled
                                .insert(profile_id.clone(), !config.steps.is_empty());
                        }
                        self.profile_merge_externally_changed.remove(profile_id);
                        self.authoritative_profile_merge
                            .insert(profile_id.clone(), yaml);
                    }
                    None => {
                        if let Some(enabled) = enabled {
                            self.merge_config_enabled = Some(enabled);
                        } else if self.merge_config_enabled.is_none() {
                            self.merge_config_enabled = crate::config::parse_merge_yaml(&yaml)
                                .ok()
                                .map(|config| !config.steps.is_empty());
                        }
                        self.merge_yaml = Some(yaml);
                    }
                }
                self.pipeline_revisions.insert(id.clone(), revision);
                self.pipeline_warnings_by_scope.insert(id, warnings);
            }
            AppCommandOutput::None => {
                if matches!(request, AppCommand::DismissTunFailureAlert) {
                    self.tun_failure_alert = None;
                }
                if matches!(request, AppCommand::DismissStartupConfigQuarantine) {
                    self.startup_config_quarantine = None;
                }
                // SelectProfile 本身已经是事务提交点；不要依赖后续 ListProfiles
                // 才更新选中态，否则跟随读取失败时会出现“成功但界面未启用”。
                if let AppCommand::SelectProfile { id } = request {
                    self.set_selected_profile(Some(id.clone()));
                    if self.last_pinned_profile.as_ref() != Some(id) {
                        self.last_pinned_rule = None;
                        self.last_pinned_profile = None;
                    }
                    self.clear_all_delay_caches();
                    self.clear_node_delay_prefix("provider:");
                } else if matches!(
                    request,
                    AppCommand::UpdateMergeConfig { .. }
                        | AppCommand::SetMergeEnabled { .. }
                        | AppCommand::SetProfileScript { .. }
                        | AppCommand::SetScriptEnabled { .. }
                        | AppCommand::PublishScriptDraft { .. }
                ) || matches!(
                    request,
                    AppCommand::UpdateProfileYaml { id, .. }
                        | AppCommand::UpdateProfileMergeConfig { id, .. }
                        | AppCommand::SetProfileMergeEnabled { id, .. }
                        | AppCommand::UpdateRemoteProfile { id, .. }
                        if self.selected_profile.as_ref() == Some(id)
                ) {
                    self.clear_all_delay_caches();
                }
                if let AppCommand::UpdateProfileYaml { id, .. }
                | AppCommand::UpdateRemoteProfile { id, .. }
                | AppCommand::DeleteProfile { id } = request
                {
                    self.clear_node_delay_prefix(&format!("sub:{}:", id.as_str()));
                    self.clear_node_delay_prefix(&format!("provider:{}:", id.as_str()));
                }
                if let AppCommand::SetMergeEnabled { enabled } = request {
                    self.merge_config_enabled = Some(*enabled);
                }
                if let AppCommand::SetProfileMergeEnabled { id, enabled } = request {
                    self.profile_merge_enabled.insert(id.clone(), *enabled);
                }
                if let AppCommand::UpdateProfileMergeConfig { id, yaml } = request {
                    self.profile_merge_externally_changed.remove(id);
                    self.authoritative_profile_merge
                        .insert(id.clone(), yaml.clone());
                    if self.last_pinned_profile.as_ref() == Some(id)
                        || (self.last_pinned_profile.is_none()
                            && self.selected_profile.as_ref() == Some(id))
                    {
                        self.last_pinned_rule = None;
                        self.last_pinned_profile = None;
                    }
                }
                if let AppCommand::DeleteProfile { id } = request {
                    self.profile_merge_enabled.remove(id);
                    self.pipeline_revisions.remove(&Some(id.clone()));
                    self.pipeline_warnings_by_scope.remove(&Some(id.clone()));
                    self.authoritative_profile_merge.remove(id);
                    self.profile_merge_externally_changed.remove(id);
                    if self.last_pinned_profile.as_ref() == Some(id) {
                        self.last_pinned_rule = None;
                        self.last_pinned_profile = None;
                    }
                }
                if matches!(request, AppCommand::UndoLastPinnedRule) {
                    self.last_pinned_rule = None;
                    if let Some(id) = self.last_pinned_profile.take() {
                        self.profile_merge_enabled.remove(&id);
                        self.profile_merge_externally_changed.insert(id);
                    }
                }
            }
        }
    }

    pub fn apply_system_proxy(
        &mut self,
        request: &SystemProxyCommand,
        result: SystemProxyCommandResult,
    ) {
        self.pending
            .remove(request_key(&UiRequest::SystemProxy(request.clone())));
        self.system_proxy = Some(result.state);
    }

    pub fn apply_tap(&mut self, request: &TapCommand, output: TapCommandOutput) {
        self.pending
            .remove(request_key(&UiRequest::Tap(request.clone())));
        if self.pending_tap_writes.is_empty() {
            self.tap_busy = false;
        }
        match output {
            TapCommandOutput::Status(status) => {
                self.tap_status = *status;
            }
            TapCommandOutput::Logs(logs) => {
                let buffer = &mut self.logs[LogSource::Tap as usize];
                let changed = buffer.entries.len() != logs.len()
                    || buffer
                        .entries
                        .iter()
                        .zip(&logs)
                        .any(|(a, b)| a.level != b.level || a.payload != b.payload);
                if changed {
                    // Tap supplies a complete snapshot bounded by the sidecar.
                    buffer.clear();
                    buffer.entries = logs.into_iter().map(LogEvent::from).collect();
                }
            }
            TapCommandOutput::Rules(_) => {}
            TapCommandOutput::Exported { path } => {
                self.tap_last_exported_path = Some(path);
                self.tap_status.last_error = None;
            }
            TapCommandOutput::CoreUpdate(result) => {
                if let Some(session) = result.session {
                    self.tap_status = *session;
                } else {
                    if let Some(version) = result.installed_version {
                        self.tap_status.version = Some(version);
                    }
                    if let Some(path) = result.binary_path {
                        self.tap_status.binary_available = true;
                        self.tap_status.binary_path = Some(path);
                    }
                }
                self.update_checks.remove(&UpdateTarget::Tap);
            }
            TapCommandOutput::NavigateMitm => {}
        }
    }

    pub fn logs_for(&self, source: LogSource) -> &LogBuffer {
        &self.logs[source as usize]
    }

    pub fn clear_logs(&mut self, source: LogSource) {
        self.logs[source as usize].clear();
    }

    fn push_log(&mut self, log: LogEvent) {
        if log.source == LogSource::Mihomo
            && self
                .core_network_settings
                .as_ref()
                .is_some_and(|settings| !log_meets_level(&log.level, &settings.log_level))
        {
            return;
        }
        let limit = self
            .application_settings
            .as_ref()
            .map_or(500, |snapshot| usize::from(snapshot.settings.log_limit));
        self.logs[log.source as usize].push(log, limit);
    }

    /// Replace both streams on reconnect. Tap is hydrated by its own polling request.
    pub fn seed_recent_logs(&mut self, logs: Vec<LogEvent>) {
        for source in [LogSource::Mihomo, LogSource::App] {
            self.clear_logs(source);
        }
        for log in logs {
            self.push_log(log);
        }
    }

    pub fn apply_realtime(&mut self, event: RealtimeEvent) {
        match event {
            RealtimeEvent::Traffic(traffic) => {
                self.traffic = Some(traffic);
                self.core_status = CoreStatus::Running;
                self.clear_transient_read_error();
            }
            RealtimeEvent::Memory(memory) => self.memory = Some(memory),
            RealtimeEvent::Connections(connections) => {
                self.connections = Some(Arc::new(connections))
            }
            RealtimeEvent::Log(log) => self.push_log(log),
            RealtimeEvent::Reconnecting { .. } => self.core_status = CoreStatus::Offline,
            RealtimeEvent::McpActivity(entry) => {
                self.latest_mcp_activity = Some(entry.clone());
                if let Some(snapshot) = self.mcp_snapshot.as_mut() {
                    snapshot
                        .recent_calls
                        .retain(|existing| existing.id != entry.id);
                    snapshot.recent_calls.insert(0, entry);
                    snapshot
                        .recent_calls
                        .truncate(crate::domain::MCP_AUDIT_LIMIT);
                }
            }
            RealtimeEvent::McpAuthPending(request) => {
                if let Some(snapshot) = self.mcp_snapshot.as_mut() {
                    snapshot
                        .pending_auth_requests
                        .retain(|existing| existing.request_id != request.request_id);
                    snapshot.pending_auth_requests.push(request);
                }
            }
            RealtimeEvent::McpClientsUpdated(clients) => {
                if let Some(snapshot) = self.mcp_snapshot.as_mut() {
                    snapshot.clients = clients;
                }
            }
            RealtimeEvent::TunFailureAlert(alert) => {
                self.tun_failure_alert = alert;
            }
            RealtimeEvent::GlobalHotkeyStatus(status) => {
                self.global_hotkey_status = status;
            }
            RealtimeEvent::NodeRoutesCompared(result) => {
                self.node_probe_remaining = 0;
                self.node_probe_pending = false;
                match result {
                    Ok(rows) => {
                        if let Some(direct) = rows.first()
                            && let Some(exit) = self
                                .nodes
                                .iter()
                                .find(|node| node.node_id.as_deref() == Some(&direct.node_id))
                        {
                            self.node_delays.remove(&exit.node_ref);
                            self.node_delay_errors.remove(&exit.node_ref);
                        }
                        self.route_comparison = rows;
                    }
                    Err(error) => self.set_error(error),
                }
            }
            RealtimeEvent::NodeProbeCompleted { revision, items } => {
                self.nodes_revision = self.nodes_revision.max(revision);
                self.node_probe_remaining = self.node_probe_remaining.saturating_sub(items.len());
                if self.node_probe_remaining == 0 {
                    self.node_probe_pending = false;
                }
                for item in &items {
                    if self.is_deleted_manual_node_ref(&item.node_ref) {
                        self.node_probe_errors.remove(&item.node_ref);
                        continue;
                    }
                    if item.ipv4.is_none() && item.ipv6.is_none() {
                        let summary = sanitize_node_probe_error(
                            item.ipv4_error.as_deref(),
                            item.ipv6_error.as_deref(),
                        )
                        .unwrap_or_else(|| "probe failed".to_owned());
                        self.node_probe_errors
                            .insert(item.node_ref.clone(), summary);
                    } else {
                        self.node_probe_errors.remove(&item.node_ref);
                    }
                }
            }
            RealtimeEvent::NodeDelayCompleted { items } => {
                for item in items {
                    if !self.node_delay_pending.contains(&item.node_ref) {
                        continue;
                    }
                    self.finish_node_delay_pending(&item.node_ref);
                    if let Some(delay_ms) = item.delay_ms.filter(|ms| *ms > 0) {
                        self.node_delay_errors.remove(&item.node_ref);
                        self.node_delays.insert(item.node_ref, delay_ms);
                    } else {
                        self.node_delays.remove(&item.node_ref);
                        let err = item.error.unwrap_or_else(|| {
                            AppError::new(
                                ErrorCode::ProxyDelayFailed,
                                "Delay test returned no valid latency",
                            )
                        });
                        self.node_delay_errors.insert(item.node_ref, err);
                    }
                }
            }
            RealtimeEvent::NetworkChanged => {}
        }
    }

    pub fn apply_response(&mut self, response: UiResponse) {
        self.apply_response_with_origin(response, false);
    }

    fn apply_network_test(
        &mut self,
        request: &NetworkTestCommand,
        output: NetworkTestCommandOutput,
    ) {
        self.pending
            .remove(request_key(&UiRequest::NetworkTest(request.clone())));
        match output {
            NetworkTestCommandOutput::State(snapshot) => {
                self.network_test_sites = snapshot.custom_sites;
                self.ip_provider_settings = snapshot.ip_provider;
            }
            NetworkTestCommandOutput::CustomSiteAdded { custom_sites, .. }
            | NetworkTestCommandOutput::CustomSiteRemoved { custom_sites, .. } => {
                self.network_test_sites = custom_sites;
            }
            NetworkTestCommandOutput::IpProviderUpdated(settings) => {
                self.ip_provider_settings = settings;
            }
        }
        self.network_test_config_revision = self.network_test_config_revision.wrapping_add(1);
        self.clear_transient_read_error();
    }

    fn apply_response_with_origin(&mut self, response: UiResponse, is_connect_refresh: bool) {
        match response {
            UiResponse::Optimization { result, .. } => match result {
                Ok(snapshot) if snapshot.revision >= self.optimization.revision => {
                    self.optimization = snapshot
                }
                Err(error) => self.optimization.error = Some(error.message),
                _ => {}
            },
            UiResponse::NetworkTest { request, result } => match result {
                Ok(output) => self.apply_network_test(&request, output),
                Err(error) => self.fail_with_origin(
                    &UiRequest::NetworkTest(request),
                    error,
                    is_connect_refresh,
                ),
            },
            UiResponse::Profile { request, result } => match result {
                Ok(result) => self.apply_profile(&request, result),
                Err(error) => {
                    if matches!(request, AppCommand::InspectEffectiveDns) {
                        self.effective_dns_error = Some(error.message.clone());
                    }
                    self.fail_with_origin(&UiRequest::Profile(request), error, is_connect_refresh)
                }
            },
            UiResponse::Runtime { request, result } => match result {
                Ok(result) => self.apply_runtime(&request, result),
                Err(error) => {
                    self.fail_with_origin(&UiRequest::Runtime(request), error, is_connect_refresh)
                }
            },
            UiResponse::SystemProxy { request, result } => match result {
                Ok(result) => self.apply_system_proxy(&request, result),
                Err(error) => self.fail_with_origin(
                    &UiRequest::SystemProxy(request),
                    error,
                    is_connect_refresh,
                ),
            },
            UiResponse::Tap { request, result } => match result {
                Ok(output) => self.apply_tap(&request, output),
                Err(error) => {
                    if !matches!(
                        request,
                        TapCommand::GetLogs | TapCommand::GetRules | TapCommand::UpdateRules { .. }
                    ) {
                        self.tap_status.last_error = Some(error.message.clone());
                    }
                    self.fail_with_origin(&UiRequest::Tap(request), error, is_connect_refresh);
                }
            },
            UiResponse::Realtime(event) => self.apply_realtime(event),
        }
    }

    /// Apply all request accounting, returning whether the root view needs a notification.
    pub(crate) fn apply_response_for_view(&mut self, envelope: UiResponseEnvelope) -> bool {
        let tap_log_poll = matches!(
            &envelope.response,
            UiResponse::Tap {
                request: TapCommand::GetLogs,
                result: Ok(TapCommandOutput::Logs(_)),
            }
        );
        // apply_tap already compares the complete snapshot and advances its revision on change.
        let revision = self.logs_for(LogSource::Tap).revision;
        let busy = self.tap_busy;
        self.apply_response_envelope(envelope);
        !tap_log_poll || self.logs_for(LogSource::Tap).revision != revision || self.tap_busy != busy
    }

    pub fn apply_response_envelope(&mut self, envelope: UiResponseEnvelope) {
        let Some(request_id) = envelope.request_id else {
            self.apply_response(envelope.response);
            return;
        };
        self.highest_request_id = self.highest_request_id.max(request_id);
        if request_id <= self.discarded_request_id {
            return;
        }
        let Some(request) = response_request(&envelope.response) else {
            self.apply_response(envelope.response);
            return;
        };
        let key = request_key(&request);
        let stale =
            if let UiRequest::Runtime(RuntimeCommand::TestProxyDelay { proxy, .. }) = &request {
                request_id <= self.discarded_all_delay_request_id
                    || self
                        .discarded_delay_request_ids
                        .get(proxy)
                        .is_some_and(|discarded| request_id <= *discarded)
                    || self
                        .latest_delay_requests
                        .get(proxy)
                        .is_some_and(|latest| *latest != request_id)
            } else if matches!(
                &request,
                UiRequest::Profile(AppCommand::TestNodeDelay { .. })
            ) {
                false
            } else {
                self.latest_requests
                    .get(key)
                    .is_some_and(|latest| *latest != request_id)
            };
        self.pending_requests.remove(&request_id);
        self.pending_proxy_writes.remove(&request_id);
        self.pending_tap_writes.remove(&request_id);
        self.tap_busy = !self.pending_tap_writes.is_empty();
        self.pending_refreshes.remove(&request_id);
        let is_connect_refresh = self.connect_refresh_requests.remove(&request_id);
        if !stale || is_write_request(&request) {
            self.apply_response_with_origin(envelope.response, is_connect_refresh);
        }
        if self
            .pending_requests
            .values()
            .any(|pending| *pending == key)
        {
            self.pending.insert(key);
        } else {
            self.pending.remove(key);
            self.latest_requests.remove(key);
            if key == "delay" {
                self.latest_delay_requests.clear();
            }
        }
    }

    pub fn system_proxy_enabled(&self) -> bool {
        self.system_proxy
            .as_ref()
            .is_some_and(SystemProxyState::unified_enabled)
    }
}

fn response_request(response: &UiResponse) -> Option<UiRequest> {
    match response {
        UiResponse::Optimization { command, .. } => Some(UiRequest::Optimization(command.clone())),
        UiResponse::NetworkTest { request, .. } => Some(UiRequest::NetworkTest(request.clone())),
        UiResponse::Profile { request, .. } => Some(UiRequest::Profile(request.clone())),
        UiResponse::Runtime { request, .. } => Some(UiRequest::Runtime(request.clone())),
        UiResponse::SystemProxy { request, .. } => Some(UiRequest::SystemProxy(request.clone())),
        UiResponse::Tap { request, .. } => Some(UiRequest::Tap(request.clone())),
        UiResponse::Realtime(_) => None,
    }
}

fn is_write_request(request: &UiRequest) -> bool {
    match request {
        UiRequest::SystemProxy(
            SystemProxyCommand::SetEnabled { .. } | SystemProxyCommand::RecoverPending,
        ) => true,
        UiRequest::Runtime(
            RuntimeCommand::SelectProxy { .. }
            | RuntimeCommand::SetMode { .. }
            | RuntimeCommand::SetNetworkSettings { .. }
            | RuntimeCommand::CloseConnection { .. }
            | RuntimeCommand::CloseAllConnections
            | RuntimeCommand::UpdateProvider { .. },
        ) => true,
        _ => request_key(request).ends_with("_write"),
    }
}

fn is_suppressed_transient_probe_error(
    request: &UiRequest,
    error: &AppError,
    is_connect_refresh: bool,
) -> bool {
    if is_write_request(request) {
        return false;
    }
    if matches!(
        request,
        UiRequest::Tap(TapCommand::GetLogs | TapCommand::GetRules)
    ) || matches!(
        request,
        UiRequest::Profile(
            AppCommand::GetNetworkTestCache | AppCommand::SaveNetworkTestCache { .. }
        )
    ) {
        return true;
    }
    let transient = matches!(
        error.code,
        ErrorCode::CoreUnavailable | ErrorCode::RequestTimeout
    );
    if matches!(request, UiRequest::Profile(AppCommand::CheckTailscale)) && transient {
        return true;
    }
    is_connect_refresh
        && (transient
            || (matches!(request, UiRequest::Profile(AppCommand::GetRuntimeSettings))
                && error.code == ErrorCode::NotFound))
}

const MAX_NODE_PROBE_ERROR_CHARS: usize = 120;

/// Produce a concise single-line failure summary from a node exit-IP probe's per-family errors.
pub(crate) fn sanitize_node_probe_error(
    ipv4_error: Option<&str>,
    ipv6_error: Option<&str>,
) -> Option<String> {
    let raw = [ipv4_error, ipv6_error]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty())?;
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let mut chars = collapsed.chars();
    let prefix: String = chars.by_ref().take(MAX_NODE_PROBE_ERROR_CHARS).collect();
    if chars.next().is_some() {
        let shortened: String = prefix
            .chars()
            .take(MAX_NODE_PROBE_ERROR_CHARS.saturating_sub(1))
            .collect();
        Some(format!("{shortened}…"))
    } else {
        Some(prefix)
    }
}

pub(crate) fn is_helper_user_canceled(request: &UiRequest, error: &AppError) -> bool {
    if !matches!(
        request,
        UiRequest::Profile(AppCommand::InstallHelper | AppCommand::UninstallHelper)
    ) || error.code != ErrorCode::PermissionDenied
    {
        return false;
    }
    let lower = error.message.to_ascii_lowercase();
    lower.contains("canceled")
        || lower.contains("cancelled")
        || lower.contains("-128")
        || lower.contains("code 126")
        || lower.contains("request dismissed")
}

impl UpdateTarget {
    pub(crate) fn check_key(self) -> &'static str {
        match self {
            Self::App => "app_update",
            Self::Mihomo => "mihomo_check",
            Self::Tap => "tap_check",
        }
    }
}

fn request_key(request: &UiRequest) -> &'static str {
    match request {
        UiRequest::Optimization(crate::optimization::Command::GetState) => "optimization_state",
        UiRequest::Optimization(_) => "optimization_write",
        UiRequest::NetworkTest(NetworkTestCommand::GetState) => "network_test_config",
        UiRequest::NetworkTest(_) => "network_test_config_write",
        UiRequest::Profile(AppCommand::GetRuntimeSettings) => "runtime_settings",
        UiRequest::Profile(AppCommand::CheckTailscale) => "tailscale_check",
        UiRequest::Profile(AppCommand::GetCoreNetworkSettings) => "core_network",
        UiRequest::Profile(AppCommand::UpdateCoreNetworkSettings { .. }) => "core_network_write",
        UiRequest::Profile(AppCommand::GetApplicationSettings) => "application_settings",
        UiRequest::Profile(AppCommand::GetHelperStatus) => "helper_status",
        UiRequest::Profile(AppCommand::GetMcpSnapshot) => "mcp_snapshot",
        UiRequest::Profile(AppCommand::GetNetworkTestCache) => "network_test_cache",
        UiRequest::Profile(AppCommand::SaveNetworkTestCache { .. }) => "network_test_cache_save",
        UiRequest::Profile(
            AppCommand::UpdateMcpSettings { .. }
            | AppCommand::RotateMcpStaticToken
            | AppCommand::RevokeMcpClient { .. }
            | AppCommand::ClearMcpAuditLog
            | AppCommand::ResolveMcpAuthRequest { .. },
        ) => "mcp_write",
        UiRequest::Profile(AppCommand::CheckUpdate { target }) => target.check_key(),
        UiRequest::Profile(AppCommand::UpdateMihomo { .. }) => "mihomo_write",
        UiRequest::Profile(
            AppCommand::UpdateApplication { .. } | AppCommand::RestartApplication,
        ) => "app_update_write",
        UiRequest::Profile(AppCommand::QuitApplication) => "application_lifecycle_write",
        UiRequest::Profile(AppCommand::InstallHelper | AppCommand::UninstallHelper) => {
            "helper_write"
        }
        UiRequest::Profile(AppCommand::DismissTunFailureAlert) => "tun_alert_write",
        UiRequest::Profile(AppCommand::DismissStartupConfigQuarantine) => {
            "startup_quarantine_write"
        }
        UiRequest::Profile(
            AppCommand::UpdateApplicationSettings { .. }
            | AppCommand::UpdateSystemProxySettings { .. }
            | AppCommand::UpdateNetworkScenes { .. }
            | AppCommand::UpdateTailRemoteTargets { .. }
            | AppCommand::ExportApplicationSettings { .. }
            | AppCommand::ImportApplicationSettings { .. }
            | AppCommand::ResetApplicationSettingsScope { .. }
            | AppCommand::ExportDiagnostics { .. },
        ) => "application_settings_write",
        UiRequest::Profile(AppCommand::UpdateGeoData { .. }) => "geo_download",
        UiRequest::Profile(AppCommand::ImportGeoData { .. }) => "geo_import",
        UiRequest::Profile(AppCommand::PreviewApplicationSettingsImport { .. }) => {
            "settings_import_preview"
        }
        UiRequest::Profile(AppCommand::ListProfiles) => "profiles",
        UiRequest::Profile(AppCommand::GetProfileYaml { .. }) => "profile_yaml",
        UiRequest::Profile(
            AppCommand::GetProfileScript { .. }
            | AppCommand::SaveScriptDraft { .. }
            | AppCommand::PreviewProfileScript { .. }
            | AppCommand::SetProfileScript { .. }
            | AppCommand::SetScriptEnabled { .. }
            | AppCommand::PublishScriptDraft { .. },
        ) => "profile_script",
        UiRequest::Profile(AppCommand::UpdateProfileDetails { .. }) => "profile_write",
        UiRequest::Profile(AppCommand::GetMergeConfig) => "merge_config",
        UiRequest::Profile(AppCommand::GetProfileMergeConfig { .. }) => "profile_merge_config",
        UiRequest::Profile(
            AppCommand::GetMergedProfileYaml { .. }
            | AppCommand::PreviewMergeConfig { .. }
            | AppCommand::PreviewProfileMergeConfig { .. }
            | AppCommand::PreviewMergeDiff { .. },
        ) => "merged_yaml",
        UiRequest::Profile(AppCommand::GetRuntimeConfigYaml) => "runtime_config_yaml",
        UiRequest::Profile(AppCommand::InspectEffectiveDns) => "effective_dns",
        UiRequest::Profile(AppCommand::RevealRuntimeConfig) => "reveal_runtime_config",
        UiRequest::Profile(AppCommand::PreviewPinConnectionRule { .. }) => "pin_rule_preview",
        UiRequest::Profile(AppCommand::AuditRuntimeConfig) => "runtime_config_audit",
        UiRequest::Profile(AppCommand::GetRecentLogs { .. }) => "recent_logs",
        UiRequest::Profile(AppCommand::GetNodeYaml { .. }) => "node_yaml",
        UiRequest::Profile(AppCommand::ListRuleSets) => "rule_sets",
        UiRequest::Profile(AppCommand::SaveRuleSet { .. } | AppCommand::DeleteRuleSet { .. }) => {
            "rule_set_write"
        }
        UiRequest::Profile(AppCommand::GetComposition { .. }) => "composition",
        UiRequest::Profile(AppCommand::PreviewComposition { .. }) => "composition_preview",
        UiRequest::Profile(AppCommand::ListNodes { .. }) => "nodes",
        UiRequest::Profile(AppCommand::TestNodeDelay { .. }) => "node_delay",
        UiRequest::Profile(
            AppCommand::UpsertManualNode { .. }
            | AppCommand::SetNodeHidden { .. }
            | AppCommand::DeleteManualNode { .. }
            | AppCommand::CompareNodeRoutes { .. }
            | AppCommand::ProbeNodeIp { .. },
        ) => "node_pool_write",
        UiRequest::Profile(AppCommand::GetPipelineConfig { .. }) => "pipeline_config",
        UiRequest::Profile(AppCommand::SavePipelineConfig { .. }) => "pipeline_config_write",
        UiRequest::Profile(
            AppCommand::MoveProfile { .. }
            | AppCommand::ImportProfile { .. }
            | AppCommand::ImportRemoteProfile { .. }
            | AppCommand::SelectProfile { .. }
            | AppCommand::UpdateProfileYaml { .. }
            | AppCommand::UpdateMergeConfig { .. }
            | AppCommand::SetMergeEnabled { .. }
            | AppCommand::UpdateProfileMergeConfig { .. }
            | AppCommand::SetProfileMergeEnabled { .. }
            | AppCommand::PinConnectionRule { .. }
            | AppCommand::UndoLastPinnedRule
            | AppCommand::UpdateRemoteProfile { .. }
            | AppCommand::SetProfileUpdatePolicy { .. }
            | AppCommand::DeleteProfile { .. }
            | AppCommand::ApplyWithPendingRules { .. }
            | AppCommand::ComposeProfile { .. }
            | AppCommand::RegenerateComposedProfile { .. },
        ) => "profile_write",
        UiRequest::Runtime(RuntimeCommand::GetMode | RuntimeCommand::SetMode { .. }) => "mode",
        UiRequest::Runtime(RuntimeCommand::GetVersion) => "version",
        UiRequest::Runtime(RuntimeCommand::ListProxyGroups) => "proxy_groups",
        UiRequest::Runtime(RuntimeCommand::ListRules) => "rules",
        UiRequest::Runtime(RuntimeCommand::ListProviders) => "providers",
        UiRequest::Runtime(RuntimeCommand::ListConnections) => "connections",
        UiRequest::Runtime(RuntimeCommand::UpdateProvider { .. }) => "provider_write",
        UiRequest::Runtime(RuntimeCommand::GetNetworkSettings) => "network_settings",
        UiRequest::Runtime(RuntimeCommand::SetNetworkSettings { .. }) => "network_settings_write",
        UiRequest::Runtime(RuntimeCommand::SelectProxy { .. }) => "select_proxy",
        UiRequest::Runtime(RuntimeCommand::TestProxyDelay { .. }) => "delay",
        UiRequest::Runtime(
            RuntimeCommand::CloseConnection { .. } | RuntimeCommand::CloseAllConnections,
        ) => "connections_write",
        UiRequest::Runtime(
            RuntimeCommand::StartRealtime { .. }
            | RuntimeCommand::StopRealtime
            | RuntimeCommand::DrainRealtime,
        ) => "realtime",
        UiRequest::SystemProxy(_) => "system_proxy",
        UiRequest::Tap(TapCommand::GetStatus) => "tap_status",
        UiRequest::Tap(TapCommand::GetLogs) => "tap_logs",
        UiRequest::Tap(TapCommand::ClearLogs) => "tap_clear_logs",
        UiRequest::Tap(TapCommand::GetRules) => "tap_rules",
        UiRequest::Tap(TapCommand::UpdateRules { .. }) => "tap_rules_write",
        UiRequest::Tap(TapCommand::UpdateCore { .. }) => "tap_core_update_write",
        UiRequest::Tap(_) => "tap_write",
    }
}

fn log_meets_level(level: &str, minimum: &str) -> bool {
    let rank = |level| match level {
        "debug" => 0,
        "info" => 1,
        "warning" | "warn" => 2,
        "error" => 3,
        "silent" => 4,
        _ => 1,
    };
    minimum != "silent" && rank(level) >= rank(minimum)
}

#[cfg(test)]
mod tests {
    use crate::domain::{
        ErrorCode, ProxyEndpoint, ProxyProtocolState, RuntimeCommandOutput, SystemProxyServiceState,
    };

    use super::*;

    #[test]
    fn log_settings_prune_old_debug_and_filter_late_events() {
        let mut state = UiState::default();
        for level in ["debug", "info", "warning", "error"] {
            state.apply_realtime(RealtimeEvent::Log(LogEvent {
                source: crate::domain::LogSource::Mihomo,
                level: level.into(),
                payload: "entry".into(),
            }));
        }
        state.apply_profile(
            &AppCommand::GetCoreNetworkSettings,
            AppCommandResult {
                output: AppCommandOutput::CoreNetworkSettings(Default::default()),
                summary: String::new(),
            },
        );
        assert_eq!(state.logs_for(LogSource::Mihomo).entries.len(), 3);
        state.apply_realtime(RealtimeEvent::Log(LogEvent {
            source: crate::domain::LogSource::Mihomo,
            level: "debug".into(),
            payload: "late".into(),
        }));
        assert_eq!(state.logs_for(LogSource::Mihomo).entries.len(), 3);
        assert_eq!(
            state.logs_for(LogSource::Mihomo).bytes,
            state
                .logs_for(LogSource::Mihomo)
                .entries
                .iter()
                .map(|l| l.level.len() + l.payload.len())
                .sum::<usize>()
        );
        let settings = crate::domain::CoreNetworkSettings {
            log_level: "silent".into(),
            ..Default::default()
        };
        state.apply_profile(
            &AppCommand::GetCoreNetworkSettings,
            AppCommandResult {
                output: AppCommandOutput::CoreNetworkSettings(settings),
                summary: String::new(),
            },
        );
        assert!(state.logs_for(LogSource::Mihomo).entries.is_empty());
        assert_eq!(state.logs_for(LogSource::Mihomo).bytes, 0);
    }

    #[test]
    fn home_refresh_only_dispatches_typed_application_commands() {
        assert_eq!(
            UiAction::RefreshHome.requests(),
            [
                UiRequest::Profile(AppCommand::GetRuntimeSettings),
                UiRequest::Profile(AppCommand::GetCoreNetworkSettings),
                UiRequest::Profile(AppCommand::ListProfiles),
                UiRequest::Runtime(RuntimeCommand::ListProxyGroups),
                UiRequest::Runtime(RuntimeCommand::ListRules),
                UiRequest::Runtime(RuntimeCommand::ListProviders),
                UiRequest::Runtime(RuntimeCommand::GetNetworkSettings),
                UiRequest::Runtime(RuntimeCommand::GetMode),
                UiRequest::SystemProxy(SystemProxyCommand::GetState),
                UiRequest::Runtime(RuntimeCommand::StartRealtime {
                    topics: vec![
                        RealtimeTopic::Traffic,
                        RealtimeTopic::Memory,
                        RealtimeTopic::Connections,
                        RealtimeTopic::Logs,
                    ]
                })
            ]
        );
    }

    #[test]
    fn runtime_results_update_stable_ui_state() {
        let mut state = UiState::default();
        let request = RuntimeCommand::GetMode;
        state.begin(&UiRequest::Runtime(request.clone()));
        state.apply_runtime(
            &request,
            RuntimeCommandResult {
                output: RuntimeCommandOutput::Mode(RunMode::Global),
                summary: "loaded".into(),
            },
        );
        state.apply_realtime(RealtimeEvent::Traffic(TrafficEvent { up: 10, down: 20 }));
        assert_eq!(state.mode, Some(RunMode::Global));
        assert_eq!(state.traffic, Some(TrafficEvent { up: 10, down: 20 }));
        assert_eq!(state.core_status, CoreStatus::Running);
        assert!(!state.pending.contains("mode"));
    }

    #[test]
    fn profile_results_update_list_selection_and_editor() {
        let id = ProfileId::parse("daily").unwrap();
        let profile = Profile::new(
            id.clone(),
            "Daily",
            ProfileSource::Local,
            UpdatePolicy::Manual,
            100,
            None,
        )
        .unwrap();
        let mut state = UiState::default();
        state.apply_profile(
            &AppCommand::ListProfiles,
            AppCommandResult {
                output: AppCommandOutput::Profiles {
                    profiles: vec![profile],
                    selected: Some(id.clone()),
                },
                summary: "loaded".into(),
            },
        );
        state.apply_profile(
            &AppCommand::GetProfileYaml { id: id.clone() },
            AppCommandResult {
                output: AppCommandOutput::ProfileYaml {
                    id: id.clone(),
                    yaml: "mode: rule\n".into(),
                },
                summary: "loaded".into(),
            },
        );
        assert_eq!(state.selected_profile, Some(id.clone()));
        assert_eq!(state.profiles.len(), 1);
        assert_eq!(state.profile_yaml, Some((id, "mode: rule\n".into())));
    }

    #[test]
    fn realtime_connections_and_logs_are_bounded_in_ui_state() {
        let mut state = UiState::default();
        state.apply_realtime(RealtimeEvent::Connections(ConnectionSnapshot {
            upload_total: 10,
            download_total: 20,
            connection_count: 2,
            connections: Vec::new(),
        }));
        for index in 0..501 {
            state.apply_realtime(RealtimeEvent::Log(LogEvent {
                source: crate::domain::LogSource::Mihomo,
                level: "info".into(),
                payload: index.to_string(),
            }));
        }
        assert_eq!(state.connections.as_ref().unwrap().connection_count, 2);
        assert_eq!(state.logs_for(LogSource::Mihomo).entries.len(), 500);
        assert_eq!(
            state
                .logs_for(LogSource::Mihomo)
                .entries
                .front()
                .unwrap()
                .payload,
            "1"
        );
        assert_eq!(
            state
                .logs_for(LogSource::Mihomo)
                .entries
                .back()
                .unwrap()
                .payload,
            "500"
        );
    }

    #[test]
    fn log_buffer_bounds_bytes_and_preserves_utf8() {
        let mut state = UiState::default();
        for _ in 0..1000 {
            state.apply_realtime(RealtimeEvent::Log(LogEvent {
                source: crate::domain::LogSource::Mihomo,
                level: "info".into(),
                payload: "日".repeat(20_000),
            }));
        }
        let bytes: usize = state
            .logs_for(LogSource::Mihomo)
            .entries
            .iter()
            .map(|log| log.level.len() + log.payload.len())
            .sum();
        assert!(bytes <= 4 * 1024 * 1024);
        assert_eq!(bytes, state.logs_for(LogSource::Mihomo).bytes);
        assert!(
            state
                .logs_for(LogSource::Mihomo)
                .entries
                .iter()
                .all(|log| log.payload.ends_with(" …"))
        );
        // Lowering the configured count must evict the old excess on the next event.
        state.application_settings = Some(ApplicationSettingsSnapshot {
            settings: ApplicationSettings {
                log_limit: 100,
                ..Default::default()
            },
            data_directory: String::new(),
            app_version: None,
            network_scene_status: Default::default(),
        });
        state.apply_realtime(RealtimeEvent::Log(LogEvent {
            source: crate::domain::LogSource::Mihomo,
            level: "info".into(),
            payload: "latest".into(),
        }));
        assert_eq!(state.logs_for(LogSource::Mihomo).entries.len(), 100);
        assert_eq!(
            state
                .logs_for(LogSource::Mihomo)
                .entries
                .back()
                .unwrap()
                .payload,
            "latest"
        );
    }

    #[test]
    fn proxy_refresh_preserves_local_results_and_seeds_new_nodes() {
        let mut state = UiState::default();
        state.delays.insert("A".into(), 21);
        state.delays.insert("removed".into(), 9);
        let mut snapshot = ProxySnapshot::default();
        for (name, delay) in [("A", Some(99)), ("B", Some(42))] {
            snapshot.proxies.insert(
                name.into(),
                crate::domain::ProxyDetails {
                    delay,
                    ..Default::default()
                },
            );
        }
        state.apply_runtime(
            &RuntimeCommand::ListProxyGroups,
            RuntimeCommandResult {
                output: RuntimeCommandOutput::ProxyGroups(snapshot),
                summary: String::new(),
            },
        );
        assert_eq!(state.delays.get("A"), Some(&21));
        assert_eq!(state.delays.get("B"), Some(&42));
        assert!(!state.delays.contains_key("removed"));
        assert_eq!(state.proxy_topology_revision, 1);
        let mut refreshed = (*state.proxies).clone();
        refreshed.proxies.get_mut("B").unwrap().delay = Some(17);
        state.apply_runtime(
            &RuntimeCommand::ListProxyGroups,
            RuntimeCommandResult {
                output: RuntimeCommandOutput::ProxyGroups(refreshed),
                summary: String::new(),
            },
        );
        assert_eq!(state.proxy_topology_revision, 1);
    }

    #[test]
    fn selected_proxy_and_delay_are_merged_without_reloading_the_page() {
        let mut state = UiState {
            proxies: Arc::new(ProxySnapshot {
                groups: vec![ProxyGroup {
                    name: "Select".into(),
                    kind: "Selector".into(),
                    selected: Some("A".into()),
                    members: vec!["A".into(), "B".into()],
                }],
                ..Default::default()
            }),
            ..UiState::default()
        };
        let selection = RuntimeCommand::SelectProxy {
            group: "Select".into(),
            proxy: "B".into(),
        };
        state.apply_runtime(
            &selection,
            RuntimeCommandResult {
                output: RuntimeCommandOutput::None,
                summary: "selected".into(),
            },
        );
        assert_eq!(state.proxy_topology_revision, 1);
        state.apply_runtime(
            &selection,
            RuntimeCommandResult {
                output: RuntimeCommandOutput::None,
                summary: String::new(),
            },
        );
        let delay = RuntimeCommand::TestProxyDelay {
            provider: None,
            proxy: "B".into(),
            url: "https://example.com".into(),
            timeout_ms: 5_000,
        };
        state.apply_runtime(
            &delay,
            RuntimeCommandResult {
                output: RuntimeCommandOutput::Delay(42),
                summary: "tested".into(),
            },
        );
        assert_eq!(state.proxies.groups[0].selected.as_deref(), Some("B"));
        assert_eq!(state.delays.get("B"), Some(&42));
        assert_eq!(state.proxy_topology_revision, 1);
        let revision = state.proxy_revision;
        state.fail(
            &UiRequest::Runtime(delay),
            AppError::new(ErrorCode::ProxyDelayFailed, "timeout"),
        );
        assert_eq!(state.proxy_topology_revision, 1);
        assert_ne!(state.proxy_revision, revision);
    }

    #[test]
    fn successful_profile_selection_updates_ui_before_follow_up_reads() {
        let id = ProfileId::parse("daily").unwrap();
        let mut state = UiState::default();
        state.apply_profile(
            &AppCommand::SelectProfile { id: id.clone() },
            AppCommandResult {
                output: AppCommandOutput::None,
                summary: "selected".into(),
            },
        );
        assert_eq!(state.selected_profile, Some(id));
        assert_eq!(state.proxy_topology_revision, 1);
        state.set_selected_profile(state.selected_profile.clone());
        assert_eq!(state.proxy_topology_revision, 1);
    }

    #[test]
    fn profile_selection_requests_runtime_confirmation() {
        let id = ProfileId::parse("daily").unwrap();
        let requests = UiAction::SelectProfile(id).requests();
        assert!(requests.iter().any(|request| matches!(request,
            UiRequest::Runtime(RuntimeCommand::StartRealtime { topics }) if topics.len() == 4)));
        assert!(matches!(
            requests.last(),
            Some(UiRequest::Runtime(RuntimeCommand::GetMode))
        ));
    }

    #[test]
    fn settings_transfer_actions_map_to_profile_commands() {
        let export = UiAction::ExportApplicationSettings {
            destination: "/tmp/settings.json".into(),
        }
        .requests();
        assert_eq!(
            export,
            [UiRequest::Profile(AppCommand::ExportApplicationSettings {
                destination: "/tmp/settings.json".into(),
            })]
        );

        let preview = UiAction::PreviewSettingsImport {
            source: "/tmp/settings.json".into(),
        }
        .requests();
        assert!(matches!(
            preview.as_slice(),
            [UiRequest::Profile(
                AppCommand::PreviewApplicationSettingsImport { .. }
            )]
        ));
        assert!(!is_write_request(&preview[0]));

        for action in [
            UiAction::ImportApplicationSettings {
                source: "/tmp/settings.json".into(),
            },
            UiAction::ResetSettingsScope(SettingsScope::Network),
        ] {
            let requests = action.requests();
            assert_eq!(requests.len(), 1);
            assert!(is_write_request(&requests[0]));
        }
    }

    #[test]
    fn settings_import_preview_is_stored_for_confirmation_dialog() {
        let mut state = UiState::default();
        let preview = SettingsImportPreview {
            settings: ApplicationSettings::default(),
            changes: vec![crate::domain::SettingsFieldChange {
                field: "theme".into(),
                old: "system".into(),
                new: "dark".into(),
            }],
        };
        state.apply_profile(
            &AppCommand::PreviewApplicationSettingsImport {
                source: "/tmp/settings.json".into(),
            },
            AppCommandResult {
                output: AppCommandOutput::ApplicationSettingsImportPreview(preview.clone()),
                summary: "preview".into(),
            },
        );
        assert_eq!(state.settings_import_preview, Some(preview));
    }

    #[test]
    fn settings_refresh_loads_system_proxy_state() {
        let requests = UiAction::RefreshSettings.requests();
        assert!(requests.contains(&UiRequest::SystemProxy(SystemProxyCommand::GetState)));
        assert!(requests.contains(&UiRequest::Profile(AppCommand::GetRuntimeSettings)));
    }

    #[test]
    fn app_update_actions_map_to_typed_commands_and_update_state() {
        assert_eq!(
            UiAction::CheckUpdate(UpdateTarget::App).requests(),
            [UiRequest::Profile(AppCommand::CheckUpdate {
                target: UpdateTarget::App
            })]
        );
        assert!(!is_write_request(
            &UiAction::CheckUpdate(UpdateTarget::App).requests()[0]
        ));
        for action in [
            UiAction::UpdateApplication("0.2.0".into()),
            UiAction::RestartApplication,
        ] {
            let requests = action.requests();
            assert_eq!(requests.len(), 1);
            assert_eq!(request_key(&requests[0]), "app_update_write");
            assert!(is_write_request(&requests[0]));
        }

        let mut state = UiState::default();
        state.apply_profile(
            &AppCommand::CheckUpdate { target: UpdateTarget::App },
            AppCommandResult {
                output: AppCommandOutput::UpdateChecked(Some(AppUpdateStatus {
                    release_notes: None,
                    current_version: Some("0.1.0".into()),
                    latest_version: "0.2.0".into(),
                    update_available: true,
                    asset_url: "https://github.com/zzzgydi/verge/releases/download/v0.2.0/Verge-macos-arm64.zip".into(),
                })),
                summary: "checked".into(),
            },
        );
        assert!(
            state.update_checks[&UpdateTarget::App]
                .as_ref()
                .unwrap()
                .update_available
        );
        state.apply_profile(
            &AppCommand::UpdateApplication {
                version: "0.2.0".into(),
            },
            AppCommandResult {
                output: AppCommandOutput::ApplicationUpdated {
                    version: "0.2.0".into(),
                    restart_required: true,
                },
                summary: "updated".into(),
            },
        );
        assert_eq!(state.app_update_installed.as_deref(), Some("0.2.0"));
        assert!(!state.update_checks.contains_key(&UpdateTarget::App));
    }

    #[test]
    fn helper_install_and_uninstall_actions_refresh_status_afterwards() {
        for (action, command) in [
            (UiAction::InstallHelper, AppCommand::InstallHelper),
            (UiAction::UninstallHelper, AppCommand::UninstallHelper),
        ] {
            let requests = action.requests();
            assert_eq!(
                requests,
                [
                    UiRequest::Profile(command),
                    UiRequest::Profile(AppCommand::GetHelperStatus)
                ]
            );
            assert_eq!(request_key(&requests[0]), "helper_write");
        }
    }

    #[test]
    fn helper_user_cancel_does_not_pollute_last_error() {
        for command in [AppCommand::InstallHelper, AppCommand::UninstallHelper] {
            let mut state = UiState::default();
            let req = UiRequest::Profile(command);
            state.begin(&req);
            state.fail(
                &req,
                AppError::new(
                    ErrorCode::PermissionDenied,
                    "helper uninstall canceled by user: osascript: User canceled. (-128)",
                ),
            );
            assert!(state.last_error.is_none());
            assert!(!state.pending.contains("helper_write"));

            state.begin(&req);
            state.fail(
                &req,
                AppError::new(ErrorCode::PlatformFailed, "helper uninstall failed: boom"),
            );
            assert_eq!(
                state.last_error.as_ref().map(|e| e.code),
                Some(ErrorCode::PlatformFailed)
            );
        }
    }

    #[test]
    fn system_proxy_requires_all_managed_protocols_to_match() {
        let endpoint = ProxyEndpoint::new("127.0.0.1", 7890).unwrap();
        let mut state = UiState::default();
        state.apply_system_proxy(
            &SystemProxyCommand::GetState,
            SystemProxyCommandResult {
                state: SystemProxyState {
                    services: vec![SystemProxyServiceState {
                        service: "Wi-Fi".into(),
                        web: ProxyProtocolState {
                            enabled: true,
                            endpoint: endpoint.clone(),
                        },
                        secure_web: ProxyProtocolState {
                            enabled: true,
                            endpoint,
                        },
                        socks: ProxyProtocolState {
                            enabled: false,
                            endpoint: ProxyEndpoint::new("127.0.0.1", 7891).unwrap(),
                        },
                        auto_proxy: crate::domain::AutoProxyState {
                            enabled: false,
                            url: None,
                        },
                        bypass: Vec::new(),
                    }],
                    recovery_pending: true,
                },
                summary: "loaded".into(),
            },
        );
        assert!(!state.system_proxy_enabled());
        let service = &mut state.system_proxy.as_mut().unwrap().services[0];
        service.socks = service.web.clone();
        assert!(state.system_proxy_enabled());
        let service = &mut state.system_proxy.as_mut().unwrap().services[0];
        service.auto_proxy.enabled = true;
        assert!(!state.system_proxy_enabled());
        let service = &mut state.system_proxy.as_mut().unwrap().services[0];
        service.web.enabled = false;
        service.secure_web.enabled = false;
        service.socks.enabled = false;
        assert!(!state.system_proxy_enabled());
        let service = &mut state.system_proxy.as_mut().unwrap().services[0];
        service.auto_proxy.url = Some("http://127.0.0.1/proxy.pac".into());
        assert!(state.system_proxy_enabled());
    }

    #[test]
    fn failed_runtime_request_marks_core_offline_and_keeps_error_code() {
        let mut state = UiState::default();
        let request = UiRequest::Runtime(RuntimeCommand::ListProxyGroups);
        state.begin(&request);
        state.fail(
            &request,
            AppError::new(ErrorCode::CoreUnavailable, "offline"),
        );
        assert_eq!(state.core_status, CoreStatus::Offline);
        assert_eq!(state.last_error.unwrap().code, ErrorCode::CoreUnavailable);
    }

    #[test]
    fn delay_pending_is_tracked_per_proxy() {
        let mut state = UiState::default();
        let test_a = UiRequest::Runtime(RuntimeCommand::TestProxyDelay {
            provider: None,
            proxy: "A".into(),
            url: "https://example.com".into(),
            timeout_ms: 5_000,
        });
        let test_b = UiRequest::Runtime(RuntimeCommand::TestProxyDelay {
            provider: None,
            proxy: "B".into(),
            url: "https://example.com".into(),
            timeout_ms: 5_000,
        });
        state.begin(&test_a);
        state.begin(&test_b);
        assert!(state.delay_pending.contains("A"));
        assert!(state.delay_pending.contains("B"));

        state.apply_response(UiResponse::Runtime {
            request: RuntimeCommand::TestProxyDelay {
                provider: None,
                proxy: "A".into(),
                url: "https://example.com".into(),
                timeout_ms: 5_000,
            },
            result: Ok(RuntimeCommandResult {
                output: RuntimeCommandOutput::Delay(42),
                summary: "tested".into(),
            }),
        });
        assert!(!state.delay_pending.contains("A"));
        assert_eq!(state.delays.get("A"), Some(&42));
        assert!(state.delay_pending.contains("B"));

        state.fail(
            &test_b,
            AppError::new(ErrorCode::CoreUnavailable, "offline"),
        );
        assert!(!state.delay_pending.contains("B"));
        assert_eq!(state.delays.get("B"), None);
    }

    #[test]
    fn node_delay_failure_preserves_core_health_and_recovers_on_retry() {
        for code in [ErrorCode::RequestTimeout, ErrorCode::ProxyDelayFailed] {
            let mut state = UiState {
                core_status: CoreStatus::Running,
                ..Default::default()
            };
            let command = RuntimeCommand::TestProxyDelay {
                provider: None,
                proxy: "Node".into(),
                url: "https://example.invalid".into(),
                timeout_ms: 5000,
            };
            let request = UiRequest::Runtime(command.clone());
            state.delays.insert("Node".into(), 42);
            state.begin(&request);
            state.fail(&request, AppError::new(code, "test failed"));
            assert_eq!(state.core_status, CoreStatus::Running);
            assert!(state.last_error.is_none());
            assert!(state.delays.is_empty());
            assert!(state.delay_pending.is_empty());
            assert_eq!(state.delay_errors["Node"].code, code);
            state.begin(&request);
            assert!(state.delay_errors.is_empty());
            state.apply_runtime(
                &command,
                RuntimeCommandResult {
                    output: RuntimeCommandOutput::Delay(25),
                    summary: "tested".into(),
                },
            );
            assert_eq!(state.delays["Node"], 25);
            assert!(state.delay_pending.is_empty());
        }
    }

    #[test]
    fn read_failure_does_not_mask_earlier_write_failure() {
        let id = ProfileId::parse("daily").unwrap();
        let write = UiRequest::Profile(AppCommand::SelectProfile { id });
        let follow_up = UiRequest::Profile(AppCommand::GetRuntimeSettings);
        let mut state = UiState::default();
        state.begin(&write);
        state.begin(&follow_up);
        state.fail(
            &write,
            AppError::new(ErrorCode::ValidationFailed, "sidecar missing"),
        );
        state.fail(
            &follow_up,
            AppError::new(ErrorCode::NotFound, "no active profile"),
        );
        assert_eq!(
            state.last_error.as_ref().unwrap().message,
            "sidecar missing",
            "secondary read failure must not overwrite the write failure"
        );

        state.clear_error();
        state.fail(
            &follow_up,
            AppError::new(ErrorCode::NotFound, "no active profile"),
        );
        assert_eq!(
            state.last_error.unwrap().message,
            "no active profile",
            "read failure is shown when no write failure is pending"
        );
    }

    #[test]
    fn background_responses_share_one_reducer_path() {
        let mut state = UiState::default();
        let request = RuntimeCommand::GetMode;
        state.begin(&UiRequest::Runtime(request.clone()));
        state.apply_response(UiResponse::Runtime {
            request,
            result: Ok(RuntimeCommandResult {
                output: RuntimeCommandOutput::Mode(RunMode::Direct),
                summary: "loaded".into(),
            }),
        });
        assert_eq!(state.mode, Some(RunMode::Direct));
        assert_eq!(state.core_status, CoreStatus::Running);
    }

    #[test]
    fn merge_actions_map_to_typed_commands_and_update_state() {
        let save = UiAction::SaveMergeConfig {
            yaml: "rules: []\n".into(),
        }
        .requests();
        assert!(matches!(
            save.as_slice(),
            [
                UiRequest::Profile(AppCommand::UpdateMergeConfig { .. }),
                UiRequest::Profile(AppCommand::GetMergeConfig)
            ]
        ));
        assert!(is_write_request(&save[0]));

        let id = ProfileId::parse("daily").unwrap();
        let preview = UiAction::LoadMergedYaml(id.clone()).requests();
        assert!(matches!(
            preview.as_slice(),
            [UiRequest::Profile(AppCommand::GetMergedProfileYaml {
                id: _
            })]
        ));

        let mut state = UiState::default();
        state.apply_profile(
            &AppCommand::GetMergeConfig,
            AppCommandResult {
                output: AppCommandOutput::MergeConfigYaml {
                    yaml: "rules: []\n".into(),
                    enabled: None,
                },
                summary: "loaded".into(),
            },
        );
        state.apply_profile(
            &AppCommand::GetMergedProfileYaml { id: id.clone() },
            AppCommandResult {
                output: AppCommandOutput::MergedProfileYaml {
                    id: id.clone(),
                    yaml: "mode: global\n".into(),
                },
                summary: "loaded".into(),
            },
        );
        assert_eq!(state.merge_yaml.as_deref(), Some("rules: []\n"));
        assert_eq!(state.merged_yaml, Some((id, "mode: global\n".into())));
    }

    #[test]
    fn pinned_rule_and_undo_update_only_matching_profile_merge_status() {
        let mut state = UiState::default();
        let prof_a = ProfileId::parse("prof_a").unwrap();
        let prof_b = ProfileId::parse("prof_b").unwrap();
        state.selected_profile = Some(prof_b.clone());
        state.profile_merge_enabled.insert(prof_b.clone(), false);

        // A late PinnedRule response for prof_a arriving after switching to prof_b must ONLY update
        // prof_a and must NOT flip prof_b's status or show a banner under prof_b.
        state.apply_profile(
            &AppCommand::PinConnectionRule {
                request: crate::domain::PinRuleRequest {
                    match_kind: crate::domain::PinMatchKind::Domain,
                    pattern: "a.example.com".into(),
                    target: "DIRECT".into(),
                },
            },
            AppCommandResult {
                output: AppCommandOutput::PinnedRule {
                    rule: "DOMAIN,a.example.com,DIRECT".into(),
                    profile_id: Some(prof_a.clone()),
                    enabled: Some(true),
                },
                summary: "Pinned".into(),
            },
        );
        assert_eq!(state.profile_merge_enabled(&prof_a), Some(true));
        assert_eq!(state.profile_merge_enabled(&prof_b), Some(false));
        assert_eq!(state.last_pinned_rule, None);

        // Pinning while prof_a is selected records prof_a; undoing clears only prof_a without
        // corrupting prof_b's status.
        state.selected_profile = Some(prof_a.clone());
        state.apply_profile(
            &AppCommand::PinConnectionRule {
                request: crate::domain::PinRuleRequest {
                    match_kind: crate::domain::PinMatchKind::Domain,
                    pattern: "a2.example.com".into(),
                    target: "DIRECT".into(),
                },
            },
            AppCommandResult {
                output: AppCommandOutput::PinnedRule {
                    rule: "DOMAIN,a2.example.com,DIRECT".into(),
                    profile_id: Some(prof_a.clone()),
                    enabled: Some(true),
                },
                summary: "Pinned".into(),
            },
        );
        assert_eq!(
            state.last_pinned_rule.as_deref(),
            Some("DOMAIN,a2.example.com,DIRECT")
        );
        assert_eq!(state.last_pinned_profile.as_ref(), Some(&prof_a));
        state.apply_profile(
            &AppCommand::UndoLastPinnedRule,
            AppCommandResult {
                output: AppCommandOutput::None,
                summary: "Undone".into(),
            },
        );
        assert_eq!(state.profile_merge_enabled(&prof_a), None);
        assert_eq!(state.profile_merge_enabled(&prof_b), Some(false));
        assert_eq!(state.last_pinned_rule, None);
    }

    #[test]
    fn authoritative_merge_enabled_survives_non_empty_save_and_undo_after_reconnect() {
        let mut state = UiState::default();
        let prof_a = ProfileId::parse("prof_a").unwrap();
        // Simulated reconnect snapshot: both Global Merge and Profile Merge are explicitly Off.
        state.merge_config_enabled = Some(false);
        state.profile_merge_enabled.insert(prof_a.clone(), false);

        // Saving a non-empty Global Merge draft must NOT flip the switch to On via YAML inference.
        let non_empty = "prepend-rules:\n  - DOMAIN,keep-off.example,DIRECT\n".to_owned();
        state.apply_profile(
            &AppCommand::UpdateMergeConfig {
                yaml: non_empty.clone(),
            },
            AppCommandResult {
                output: AppCommandOutput::None,
                summary: "saved".into(),
            },
        );
        assert_eq!(state.merge_config_enabled, Some(false));
        state.apply_profile(
            &AppCommand::GetMergeConfig,
            AppCommandResult {
                output: AppCommandOutput::MergeConfigYaml {
                    yaml: non_empty.clone(),
                    enabled: Some(false),
                },
                summary: "loaded".into(),
            },
        );
        assert_eq!(state.merge_config_enabled, Some(false));

        // Saving a non-empty Profile Merge draft while Off also stays Off.
        state.apply_profile(
            &AppCommand::UpdateProfileMergeConfig {
                id: prof_a.clone(),
                yaml: non_empty.clone(),
            },
            AppCommandResult {
                output: AppCommandOutput::None,
                summary: "saved".into(),
            },
        );
        assert_eq!(state.profile_merge_enabled(&prof_a), Some(false));
        state.apply_profile(
            &AppCommand::GetProfileMergeConfig { id: prof_a.clone() },
            AppCommandResult {
                output: AppCommandOutput::ProfileMergeConfigYaml {
                    id: prof_a.clone(),
                    yaml: non_empty.clone(),
                    enabled: Some(false),
                },
                summary: "loaded".into(),
            },
        );
        assert_eq!(state.profile_merge_enabled(&prof_a), Some(false));

        // Undoing a pin over a previously-disabled non-empty draft restores Off when refreshed.
        state.selected_profile = Some(prof_a.clone());
        state.apply_profile(
            &AppCommand::PinConnectionRule {
                request: crate::domain::PinRuleRequest {
                    match_kind: crate::domain::PinMatchKind::Domain,
                    pattern: "pin.example".into(),
                    target: "DIRECT".into(),
                },
            },
            AppCommandResult {
                output: AppCommandOutput::PinnedRule {
                    rule: "DOMAIN,pin.example,DIRECT".into(),
                    profile_id: Some(prof_a.clone()),
                    enabled: Some(true),
                },
                summary: "Pinned".into(),
            },
        );
        assert_eq!(state.profile_merge_enabled(&prof_a), Some(true));
        state.apply_profile(
            &AppCommand::UndoLastPinnedRule,
            AppCommandResult {
                output: AppCommandOutput::None,
                summary: "Undone".into(),
            },
        );
        state.apply_profile(
            &AppCommand::GetProfileMergeConfig { id: prof_a.clone() },
            AppCommandResult {
                output: AppCommandOutput::ProfileMergeConfigYaml {
                    id: prof_a.clone(),
                    yaml: non_empty,
                    enabled: Some(false),
                },
                summary: "loaded".into(),
            },
        );
        assert_eq!(state.profile_merge_enabled(&prof_a), Some(false));
    }

    #[test]
    fn updating_tailscale_exit_node_clears_stale_delay_cache_and_requests_proxy_refresh() {
        let mut with_exit = crate::domain::CoreNetworkSettings::default();
        *with_exit.tailscale =
            crate::domain::TailscaleSettings::from_inputs("verge", "", "100.64.1.2").unwrap();
        let requests = UiAction::UpdateCoreNetworkSettings(with_exit.clone()).requests();
        assert!(requests.contains(&subscribe_realtime()));
        assert!(requests.contains(&UiRequest::Runtime(RuntimeCommand::GetMode)));
        assert!(requests.contains(&UiRequest::Runtime(RuntimeCommand::ListProxyGroups)));

        let mut snapshot = crate::domain::ProxySnapshot::default();
        snapshot.proxies.insert(
            crate::domain::TAILSCALE_PROXY.into(),
            crate::domain::ProxyDetails {
                kind: "Tailscale".into(),
                delay: Some(0),
                tailscale_exit_node: Some(true),
                ..Default::default()
            },
        );
        let mut state = UiState {
            core_network_settings: Some(with_exit.clone()),
            proxies: Arc::new(snapshot),
            ..Default::default()
        };
        state
            .delays
            .insert(crate::domain::TAILSCALE_PROXY.into(), 88);
        state.delay_errors.insert(
            crate::domain::TAILSCALE_PROXY.into(),
            AppError::new(ErrorCode::ProxyDelayFailed, "exit node offline"),
        );

        let mut no_exit = crate::domain::CoreNetworkSettings::default();
        *no_exit.tailscale =
            crate::domain::TailscaleSettings::from_inputs("verge", "", "").unwrap();
        let prev_rev = state.proxy_revision;
        state.apply_profile(
            &AppCommand::UpdateCoreNetworkSettings {
                settings: no_exit.clone(),
            },
            AppCommandResult {
                output: AppCommandOutput::CoreNetworkSettings(no_exit),
                summary: "saved".into(),
            },
        );
        assert!(!state.delays.contains_key(crate::domain::TAILSCALE_PROXY));
        assert!(
            !state
                .delay_errors
                .contains_key(crate::domain::TAILSCALE_PROXY)
        );
        assert_eq!(
            state.proxies.proxies[crate::domain::TAILSCALE_PROXY].delay,
            None
        );
        assert_eq!(
            state.proxies.proxies[crate::domain::TAILSCALE_PROXY].tailscale_exit_node,
            Some(false)
        );
        assert_ne!(state.proxy_revision, prev_rev);
        assert_eq!(state.proxy_topology_revision, 1);

        // Late failure for a tailnet-only node must not re-populate delay_errors.
        state.fail(
            &UiRequest::Runtime(RuntimeCommand::TestProxyDelay {
                provider: None,
                proxy: crate::domain::TAILSCALE_PROXY.into(),
                url: "https://www.gstatic.com/generate_204".into(),
                timeout_ms: 5_000,
            }),
            AppError::new(ErrorCode::ProxyDelayFailed, "503"),
        );
        assert!(
            !state
                .delay_errors
                .contains_key(crate::domain::TAILSCALE_PROXY)
        );

        // Re-enabling an exit node updates metadata and clears any stale state.
        state.apply_profile(
            &AppCommand::UpdateCoreNetworkSettings {
                settings: with_exit.clone(),
            },
            AppCommandResult {
                output: AppCommandOutput::CoreNetworkSettings(with_exit),
                summary: "saved".into(),
            },
        );
        assert_eq!(
            state.proxies.proxies[crate::domain::TAILSCALE_PROXY].tailscale_exit_node,
            Some(true)
        );
        assert!(!state.is_tailnet_only(crate::domain::TAILSCALE_PROXY));
    }

    #[test]
    fn in_flight_delay_failure_from_previous_exit_node_or_profile_is_discarded() {
        let mut exit_a = crate::domain::CoreNetworkSettings::default();
        *exit_a.tailscale =
            crate::domain::TailscaleSettings::from_inputs("verge", "", "100.64.1.1").unwrap();
        let mut exit_b = crate::domain::CoreNetworkSettings::default();
        *exit_b.tailscale =
            crate::domain::TailscaleSettings::from_inputs("verge", "", "100.64.1.2").unwrap();

        let mut snapshot = crate::domain::ProxySnapshot::default();
        snapshot.proxies.insert(
            crate::domain::TAILSCALE_PROXY.into(),
            crate::domain::ProxyDetails {
                kind: "Tailscale".into(),
                tailscale_exit_node: Some(true),
                ..Default::default()
            },
        );
        snapshot.proxies.insert(
            "Custom-Exit".into(),
            crate::domain::ProxyDetails {
                kind: "Tailscale".into(),
                tailscale_exit_node: Some(true),
                ..Default::default()
            },
        );
        let mut state = UiState {
            core_network_settings: Some(exit_a),
            selected_profile: Some(ProfileId::parse("first").unwrap()),
            proxies: Arc::new(snapshot),
            ..Default::default()
        };

        let req_envelope =
            |request_id: u64, operation_id: u64, request: UiRequest| UiRequestEnvelope {
                request_id,
                operation_id,
                operation_index: 0,
                operation_len: 1,
                context: CommandContext {
                    actor: crate::domain::CommandActor::UserInterface,
                    approval: None,
                },
                request,
            };

        let delay_a = req_envelope(
            10,
            1,
            UiRequest::Runtime(RuntimeCommand::TestProxyDelay {
                provider: None,
                proxy: crate::domain::TAILSCALE_PROXY.into(),
                url: "https://www.gstatic.com/generate_204".into(),
                timeout_ms: 5_000,
            }),
        );
        state.begin_envelope(&delay_a);

        let switch_to_b = req_envelope(
            11,
            2,
            UiRequest::Profile(AppCommand::UpdateCoreNetworkSettings {
                settings: exit_b.clone(),
            }),
        );
        state.begin_envelope(&switch_to_b);
        state.apply_response_envelope(UiResponseEnvelope::for_request(
            &switch_to_b,
            UiResponse::Profile {
                request: AppCommand::UpdateCoreNetworkSettings {
                    settings: exit_b.clone(),
                },
                result: Ok(AppCommandResult {
                    output: AppCommandOutput::CoreNetworkSettings(exit_b),
                    summary: "saved".into(),
                }),
            },
        ));

        // Late timeout response from Exit Node A must be discarded even though Exit Node B is testable.
        state.apply_response_envelope(UiResponseEnvelope::for_request(
            &delay_a,
            UiResponse::Runtime {
                request: RuntimeCommand::TestProxyDelay {
                    provider: None,
                    proxy: crate::domain::TAILSCALE_PROXY.into(),
                    url: "https://www.gstatic.com/generate_204".into(),
                    timeout_ms: 5_000,
                },
                result: Err(AppError::new(ErrorCode::RequestTimeout, "exit A timed out")),
            },
        ));
        assert!(
            !state
                .delay_errors
                .contains_key(crate::domain::TAILSCALE_PROXY)
        );
        assert!(!state.delay_pending.contains(crate::domain::TAILSCALE_PROXY));

        // A new test against Exit Node B (request_id > 11) succeeds normally.
        let delay_b = req_envelope(
            12,
            3,
            UiRequest::Runtime(RuntimeCommand::TestProxyDelay {
                provider: None,
                proxy: crate::domain::TAILSCALE_PROXY.into(),
                url: "https://www.gstatic.com/generate_204".into(),
                timeout_ms: 5_000,
            }),
        );
        state.begin_envelope(&delay_b);
        state.apply_response_envelope(UiResponseEnvelope::for_request(
            &delay_b,
            UiResponse::Runtime {
                request: RuntimeCommand::TestProxyDelay {
                    provider: None,
                    proxy: crate::domain::TAILSCALE_PROXY.into(),
                    url: "https://www.gstatic.com/generate_204".into(),
                    timeout_ms: 5_000,
                },
                result: Ok(RuntimeCommandResult {
                    output: RuntimeCommandOutput::Delay(62),
                    summary: String::new(),
                }),
            },
        ));
        assert_eq!(state.delays.get(crate::domain::TAILSCALE_PROXY), Some(&62));

        // Switching profile clears cached delays for same-named custom nodes and fences in-flight probes.
        let custom_probe = req_envelope(
            13,
            4,
            UiRequest::Runtime(RuntimeCommand::TestProxyDelay {
                provider: None,
                proxy: "Custom-Exit".into(),
                url: "https://www.gstatic.com/generate_204".into(),
                timeout_ms: 5_000,
            }),
        );
        state.begin_envelope(&custom_probe);
        let select_second = req_envelope(
            14,
            5,
            UiRequest::Profile(AppCommand::SelectProfile {
                id: ProfileId::parse("second").unwrap(),
            }),
        );
        state.begin_envelope(&select_second);
        state.apply_response_envelope(UiResponseEnvelope::for_request(
            &select_second,
            UiResponse::Profile {
                request: AppCommand::SelectProfile {
                    id: ProfileId::parse("second").unwrap(),
                },
                result: Ok(AppCommandResult {
                    output: AppCommandOutput::None,
                    summary: "selected".into(),
                }),
            },
        ));
        assert!(state.delays.is_empty());
        state.apply_response_envelope(UiResponseEnvelope::for_request(
            &custom_probe,
            UiResponse::Runtime {
                request: RuntimeCommand::TestProxyDelay {
                    provider: None,
                    proxy: "Custom-Exit".into(),
                    url: "https://www.gstatic.com/generate_204".into(),
                    timeout_ms: 5_000,
                },
                result: Err(AppError::new(ErrorCode::ProxyDelayFailed, "old profile")),
            },
        ));
        assert!(!state.delay_errors.contains_key("Custom-Exit"));
    }

    #[test]
    fn tap_actions_and_busy_state_lifecycle() {
        assert_eq!(
            UiAction::RefreshTapStatus.requests(),
            [UiRequest::Tap(TapCommand::GetStatus)]
        );
        assert_eq!(
            UiAction::RefreshTapLogs.requests(),
            [UiRequest::Tap(TapCommand::GetLogs)]
        );
        assert_eq!(
            UiAction::ClearTapLogs.requests(),
            [UiRequest::Tap(TapCommand::ClearLogs)]
        );
        assert_eq!(
            UiAction::LoadTapRules.requests(),
            [UiRequest::Tap(TapCommand::GetRules)]
        );
        assert_eq!(
            UiAction::UpdateTapRules {
                ruleset: TapRuleset::default(),
            }
            .requests(),
            [UiRequest::Tap(TapCommand::UpdateRules {
                ruleset: TapRuleset::default(),
            })]
        );
        assert_eq!(
            UiRequest::Tap(TapCommand::GetRules).risk(),
            CommandRisk::ReadOnly
        );
        assert_eq!(
            UiRequest::Tap(TapCommand::UpdateRules {
                ruleset: TapRuleset::default(),
            })
            .risk(),
            CommandRisk::LowRiskWrite
        );
        assert_eq!(
            UiRequest::Tap(TapCommand::GetLogs).risk(),
            CommandRisk::ReadOnly
        );
        assert_eq!(
            UiRequest::Tap(TapCommand::ClearLogs).risk(),
            CommandRisk::LowRiskWrite
        );
        assert_eq!(
            UiAction::StartTap {
                config: TapCaptureConfig::default(),
            }
            .requests(),
            [UiRequest::Tap(TapCommand::Start {
                config: TapCaptureConfig::default(),
            })]
        );
        assert_eq!(
            UiAction::StopTap.requests(),
            [UiRequest::Tap(TapCommand::Stop)]
        );
        assert_eq!(
            UiAction::UpdateTapConfig {
                config: TapCaptureConfig::default(),
            }
            .requests(),
            [UiRequest::Tap(TapCommand::UpdateConfig {
                config: TapCaptureConfig::default(),
            })]
        );
        assert_eq!(
            UiAction::InstallTapCaCert.requests(),
            [UiRequest::Tap(TapCommand::InstallCaCert)]
        );
        assert_eq!(
            UiAction::ExportTapCaCert {
                destination: "/tmp/ca-cert.pem".into(),
            }
            .requests(),
            [UiRequest::Tap(TapCommand::ExportCaCert {
                destination: "/tmp/ca-cert.pem".into(),
            })]
        );
        assert_eq!(
            UiAction::SetTapPaused { paused: true }.requests(),
            [UiRequest::Tap(TapCommand::SetPaused { paused: true })]
        );
        assert_eq!(
            UiAction::UpdateTapCore("0.2.0".into()).requests(),
            [UiRequest::Tap(TapCommand::UpdateCore {
                version: "0.2.0".into()
            })]
        );

        let mut state = UiState::default();
        let req_envelope =
            |request_id: u64, operation_id: u64, request: UiRequest| UiRequestEnvelope {
                request_id,
                operation_id,
                operation_index: 0,
                operation_len: 1,
                context: CommandContext {
                    actor: crate::domain::CommandActor::UserInterface,
                    approval: None,
                },
                request,
            };
        let start_req = req_envelope(
            1,
            1,
            UiRequest::Tap(TapCommand::Start {
                config: TapCaptureConfig::default(),
            }),
        );
        state.begin_envelope(&start_req);
        assert!(state.tap_busy);
        state.apply_response_envelope(UiResponseEnvelope::for_request(
            &start_req,
            UiResponse::Tap {
                request: TapCommand::Start {
                    config: TapCaptureConfig::default(),
                },
                result: Ok(TapCommandOutput::Status(Box::new(TapSessionStatus {
                    running: true,
                    proxy_addr: Some("127.0.0.1:8787".into()),
                    ..TapSessionStatus::default()
                }))),
            },
        ));
        assert!(!state.tap_busy);
        assert!(state.tap_status.running);
        assert_eq!(
            state.tap_status.proxy_addr.as_deref(),
            Some("127.0.0.1:8787")
        );

        state.apply_realtime(RealtimeEvent::Log(LogEvent {
            source: crate::domain::LogSource::Mihomo,
            level: "info".into(),
            payload: "mihomo line".into(),
        }));
        state.apply_tap(
            &TapCommand::GetLogs,
            TapCommandOutput::Logs(vec![TapLogEntry {
                level: "warning".into(),
                payload: "tapd line".into(),
            }]),
        );
        let tap_rev = state.logs_for(LogSource::Tap).revision;
        assert_eq!(state.logs_for(LogSource::Tap).entries.len(), 1);
        assert_eq!(state.logs_for(LogSource::Mihomo).entries.len(), 1);
        // Identical snapshot does not bump tap_log_revision.
        state.apply_tap(
            &TapCommand::GetLogs,
            TapCommandOutput::Logs(vec![TapLogEntry {
                level: "warning".into(),
                payload: "tapd line".into(),
            }]),
        );
        assert_eq!(state.logs_for(LogSource::Tap).revision, tap_rev);
        // Clearing Tap logs never touches Mihomo logs, and vice versa.
        state.clear_logs(LogSource::Tap);
        assert!(state.logs_for(LogSource::Tap).entries.is_empty());
        assert_eq!(state.logs_for(LogSource::Mihomo).entries.len(), 1);
        state.apply_tap(
            &TapCommand::GetLogs,
            TapCommandOutput::Logs(vec![TapLogEntry {
                level: "error".into(),
                payload: "tapd err".into(),
            }]),
        );
        state.clear_logs(LogSource::Mihomo);
        assert!(state.logs_for(LogSource::Mihomo).entries.is_empty());
        assert_eq!(state.logs_for(LogSource::Tap).entries.len(), 1);

        let export_req = req_envelope(
            2,
            2,
            UiRequest::Tap(TapCommand::ExportCaCert {
                destination: "/tmp/ca-cert.pem".into(),
            }),
        );
        state.begin_envelope(&export_req);
        assert!(!state.tap_busy);
        state.apply_response_envelope(UiResponseEnvelope::for_request(
            &export_req,
            UiResponse::Tap {
                request: TapCommand::ExportCaCert {
                    destination: "/tmp/ca-cert.pem".into(),
                },
                result: Ok(TapCommandOutput::Exported {
                    path: "/tmp/ca-cert.pem".into(),
                }),
            },
        ));
        assert_eq!(
            state.tap_last_exported_path.as_deref(),
            Some("/tmp/ca-cert.pem")
        );

        let stop_req = req_envelope(3, 3, UiRequest::Tap(TapCommand::Stop));
        state.begin_envelope(&stop_req);
        assert!(state.tap_busy);
        state.apply_response_envelope(UiResponseEnvelope::for_request(
            &stop_req,
            UiResponse::Tap {
                request: TapCommand::Stop,
                result: Err(AppError::new(ErrorCode::PlatformFailed, "stop failed")),
            },
        ));
        assert!(!state.tap_busy);
        assert_eq!(state.tap_status.last_error.as_deref(), Some("stop failed"));
        assert_eq!(
            state.last_error.as_ref().map(|e| e.message.as_str()),
            Some("stop failed")
        );

        let install_req = req_envelope(4, 4, UiRequest::Tap(TapCommand::InstallCaCert));
        state.begin_envelope(&install_req);
        assert!(state.tap_busy);
        state.disconnect("lost connection".into());
        assert!(!state.tap_busy);
    }

    #[test]
    fn transient_connect_refresh_and_poll_failures_do_not_flash_last_error() {
        let mut state = UiState::default();
        let req_envelope =
            |request_id: u64, operation_id: u64, request: UiRequest| UiRequestEnvelope {
                request_id,
                operation_id,
                operation_index: 0,
                operation_len: 1,
                context: CommandContext {
                    actor: crate::domain::CommandActor::UserInterface,
                    approval: None,
                },
                request,
            };
        state.begin_connect_refresh();
        let mode_req = req_envelope(1, 1, UiRequest::Runtime(RuntimeCommand::GetMode));
        let runtime_req = req_envelope(2, 1, UiRequest::Profile(AppCommand::GetRuntimeSettings));
        state.begin_envelope(&mode_req);
        state.begin_envelope(&runtime_req);
        state.end_connect_refresh();

        state.apply_response_envelope(UiResponseEnvelope::for_request(
            &mode_req,
            UiResponse::Runtime {
                request: RuntimeCommand::GetMode,
                result: Err(AppError::new(ErrorCode::CoreUnavailable, "starting")),
            },
        ));
        assert_eq!(state.core_status, CoreStatus::Offline);
        assert!(
            state.last_error.is_none(),
            "transient connect refresh failure must not flash global error"
        );

        state.apply_response_envelope(UiResponseEnvelope::for_request(
            &runtime_req,
            UiResponse::Profile {
                request: AppCommand::GetRuntimeSettings,
                result: Err(AppError::new(ErrorCode::NotFound, "no active profile")),
            },
        ));
        assert!(state.last_error.is_none());

        // Background Tap log polling errors must never pollute global last_error.
        let poll_req = req_envelope(3, 2, UiRequest::Tap(TapCommand::GetLogs));
        state.begin_envelope(&poll_req);
        state.apply_response_envelope(UiResponseEnvelope::for_request(
            &poll_req,
            UiResponse::Tap {
                request: TapCommand::GetLogs,
                result: Err(AppError::new(ErrorCode::RequestTimeout, "poll timeout")),
            },
        ));
        assert!(state.last_error.is_none());

        // Outside connect refresh, a transient read error clears automatically when core recovers,
        // while an explicit write error stays until dismissed.
        let manual_read = req_envelope(4, 3, UiRequest::Runtime(RuntimeCommand::GetMode));
        state.begin_envelope(&manual_read);
        state.apply_response_envelope(UiResponseEnvelope::for_request(
            &manual_read,
            UiResponse::Runtime {
                request: RuntimeCommand::GetMode,
                result: Err(AppError::new(ErrorCode::RequestTimeout, "slow controller")),
            },
        ));
        assert!(state.last_error.is_some());
        state.apply_runtime(
            &RuntimeCommand::GetMode,
            RuntimeCommandResult {
                output: RuntimeCommandOutput::Mode(RunMode::Rule),
                summary: "ok".into(),
            },
        );
        assert!(
            state.last_error.is_none(),
            "runtime recovery should clear stale transient read error"
        );

        let write_req = req_envelope(
            5,
            4,
            UiRequest::Runtime(RuntimeCommand::SetMode {
                mode: RunMode::Global,
            }),
        );
        state.begin_envelope(&write_req);
        state.apply_response_envelope(UiResponseEnvelope::for_request(
            &write_req,
            UiResponse::Runtime {
                request: RuntimeCommand::SetMode {
                    mode: RunMode::Global,
                },
                result: Err(AppError::new(ErrorCode::CoreUnavailable, "write failed")),
            },
        ));
        assert!(state.last_error.is_some());
        state.apply_realtime(RealtimeEvent::Traffic(crate::domain::TrafficEvent {
            up: 1,
            down: 2,
        }));
        assert!(
            state.last_error.is_some(),
            "write failures must not be silently cleared by realtime telemetry"
        );
    }

    #[test]
    fn network_test_cache_actions_map_and_update_state_without_blocking_writes() {
        use crate::domain::{
            IpEndpointInfo, IpProviderSettings, NetworkTestCacheFingerprint,
            NetworkTestCacheSnapshot, OutboundIpPair,
        };

        let load_reqs = UiAction::LoadNetworkTestCache.requests();
        assert_eq!(
            load_reqs,
            [UiRequest::Profile(AppCommand::GetNetworkTestCache)]
        );
        assert_eq!(request_key(&load_reqs[0]), "network_test_cache");
        assert!(!is_write_request(&load_reqs[0]));

        let snap = NetworkTestCacheSnapshot {
            fingerprint: NetworkTestCacheFingerprint::build(
                Some("daily"),
                Some(RunMode::Rule),
                Some("HK-01"),
                "Wi-Fi · Office",
                &IpProviderSettings::default(),
            ),
            updated_at_ms: 1_700_000_000_000,
            direct: OutboundIpPair {
                ipv4: Some(IpEndpointInfo {
                    ip: "203.0.113.10".into(),
                    ..IpEndpointInfo::default()
                }),
                ..OutboundIpPair::default()
            },
            ..NetworkTestCacheSnapshot::default()
        };
        let save_reqs = UiAction::SaveNetworkTestCache(Box::new(snap.clone())).requests();
        assert_eq!(save_reqs.len(), 1);
        assert_eq!(request_key(&save_reqs[0]), "network_test_cache_save");
        assert!(!is_write_request(&save_reqs[0]));

        let mut state = UiState::default();
        assert_eq!(state.network_test_cache, None);
        assert_eq!(state.network_test_cache_revision, 0);

        state.apply_profile(
            &AppCommand::GetNetworkTestCache,
            AppCommandResult {
                output: AppCommandOutput::NetworkTestCache(Some(Box::new(snap.clone()))),
                summary: "Network test cache loaded".into(),
            },
        );
        assert_eq!(state.network_test_cache, Some(Some(snap)));
        assert_eq!(state.network_test_cache_revision, 1);

        let mut err_state = UiState::default();
        err_state.fail_with_origin(
            &UiRequest::Profile(AppCommand::GetNetworkTestCache),
            AppError::new(ErrorCode::CoreUnavailable, "daemon old"),
            false,
        );
        assert_eq!(err_state.network_test_cache, Some(None));
        assert_eq!(err_state.network_test_cache_revision, 1);
        assert_eq!(err_state.last_error, None);
    }

    #[test]
    fn app_log_window_survives_core_filtering_and_eviction() {
        let mut state = UiState::default();
        let entry = |source| LogEvent {
            source,
            level: "info".into(),
            payload: "same payload".into(),
        };
        state.seed_recent_logs(vec![entry(LogSource::App), entry(LogSource::Mihomo)]);
        for _ in 0..510 {
            state.apply_realtime(RealtimeEvent::Log(entry(LogSource::Mihomo)));
        }
        state.apply_profile(
            &AppCommand::GetCoreNetworkSettings,
            AppCommandResult {
                output: AppCommandOutput::CoreNetworkSettings(crate::domain::CoreNetworkSettings {
                    log_level: "silent".into(),
                    ..Default::default()
                }),
                summary: String::new(),
            },
        );
        state.apply_realtime(RealtimeEvent::Log(entry(LogSource::App)));
        assert!(state.logs_for(LogSource::Mihomo).entries.is_empty());
        assert_eq!(state.logs_for(LogSource::App).entries.len(), 2);
        state.seed_recent_logs(Vec::new());
        assert!(state.logs_for(LogSource::App).entries.is_empty());
    }

    #[test]
    fn seed_recent_logs_hydrates_sliding_window_and_survives_page_navigation() {
        let mut state = UiState::default();
        let initial_logs: Vec<LogEvent> = (0..520)
            .map(|i| LogEvent {
                source: crate::domain::LogSource::Mihomo,
                level: "info".into(),
                payload: format!("line-{i}"),
            })
            .collect();
        state.seed_recent_logs(initial_logs);
        assert_eq!(state.logs_for(LogSource::Mihomo).entries.len(), 500);
        assert_eq!(
            state
                .logs_for(LogSource::Mihomo)
                .entries
                .front()
                .unwrap()
                .payload,
            "line-20"
        );
        assert_eq!(
            state
                .logs_for(LogSource::Mihomo)
                .entries
                .back()
                .unwrap()
                .payload,
            "line-519"
        );
        assert_eq!(state.logs_for(LogSource::Mihomo).epoch, 1);

        // Navigating away from Logs and back preserves retained logs.
        state.page = Page::Logs;
        state.page = Page::Connections;
        state.page = Page::Logs;
        assert_eq!(state.logs_for(LogSource::Mihomo).entries.len(), 500);

        // Explicit clear wipes GUI buffer cleanly.
        state.clear_logs(LogSource::Mihomo);
        assert!(state.logs_for(LogSource::Mihomo).entries.is_empty());
    }

    #[test]
    fn take_over_tap_tracks_busy_state_and_applies_taken_over_status() {
        let requests = UiAction::TakeOverTap("a1b2c3d4".into()).requests();
        assert_eq!(
            requests,
            vec![UiRequest::Tap(TapCommand::TakeOver {
                instance_id: "a1b2c3d4".into()
            })]
        );

        let mut state = UiState::default();
        let envelope = UiRequestEnvelope {
            request_id: 7,
            operation_id: 7,
            operation_index: 0,
            operation_len: 1,
            context: CommandContext {
                actor: crate::domain::CommandActor::UserInterface,
                approval: None,
            },
            request: UiRequest::Tap(TapCommand::TakeOver {
                instance_id: "a1b2c3d4".into(),
            }),
        };
        state.begin_envelope(&envelope);
        assert!(state.tap_busy);
        assert!(state.pending.contains("tap_write"));

        let next_status = TapSessionStatus {
            running: true,
            instance_id: Some("a1b2c3d4".into()),
            diagnosis: Some(crate::tap::TapDiagnosisStatus {
                owner: "Claude Code".into(),
                remaining_secs: 0,
                max_remaining_secs: 0,
                taken_over: true,
            }),
            ..TapSessionStatus::default()
        };
        state.apply_response_envelope(UiResponseEnvelope::for_request(
            &envelope,
            UiResponse::Tap {
                request: TapCommand::TakeOver {
                    instance_id: "a1b2c3d4".into(),
                },
                result: Ok(TapCommandOutput::Status(Box::new(next_status.clone()))),
            },
        ));
        assert!(!state.tap_busy);
        assert!(!state.pending.contains("tap_write"));
        assert_eq!(state.tap_status, next_status);
    }

    #[test]
    fn tun_failure_alert_persists_across_events_and_clears_on_dismiss_or_tun_toggle() {
        let mut state = UiState::default();
        let alert = TunFailureAlert {
            id: 1,
            reason: crate::domain::TunFailureReason::StateVerificationFailed,
            initial_detail: "Mihomo did not start the leased TUN listener".into(),
            last_error: "TUN state verification failed".into(),
            attempts: 3,
            backoff_seconds: vec![1, 3, 5],
            occurred_at: 1_735_280_000,
            diagnostics: "Verge TUN Recovery Failure Diagnostics (Redacted)\n".into(),
        };
        state.apply_realtime(RealtimeEvent::TunFailureAlert(Some(alert.clone())));
        assert_eq!(state.tun_failure_alert.as_ref(), Some(&alert));

        // Ordinary realtime traffic/log events must not clear the persistent alert.
        state.apply_realtime(RealtimeEvent::Traffic(TrafficEvent { up: 100, down: 200 }));
        state.apply_realtime(RealtimeEvent::Log(LogEvent {
            source: crate::domain::LogSource::Mihomo,
            level: "info".into(),
            payload: "still running".into(),
        }));
        assert_eq!(state.tun_failure_alert.as_ref(), Some(&alert));

        // DismissTunFailureAlert maps cleanly and clears the alert.
        assert_eq!(
            UiAction::DismissTunFailureAlert.requests(),
            vec![UiRequest::Profile(AppCommand::DismissTunFailureAlert)]
        );
        state.apply_response(UiResponse::Profile {
            request: AppCommand::DismissTunFailureAlert,
            result: Ok(AppCommandResult {
                output: AppCommandOutput::None,
                summary: "TUN failure alert dismissed".into(),
            }),
        });
        assert!(state.tun_failure_alert.is_none());

        // Re-applying alert and toggling TUN clears the alert when SetNetworkSettings succeeds.
        state.apply_realtime(RealtimeEvent::TunFailureAlert(Some(alert)));
        assert!(state.tun_failure_alert.is_some());
        state.apply_response(UiResponse::Runtime {
            request: RuntimeCommand::SetNetworkSettings {
                settings: NetworkSettings {
                    tun_enabled: true,
                    dns_enabled: true,
                    ipv6_enabled: false,
                },
            },
            result: Ok(RuntimeCommandResult {
                output: RuntimeCommandOutput::NetworkSettings(NetworkSettings {
                    tun_enabled: true,
                    dns_enabled: true,
                    ipv6_enabled: false,
                }),
                summary: "TUN enabled".into(),
            }),
        });
        assert!(state.tun_failure_alert.is_none());
    }

    #[test]
    fn network_test_config_actions_and_responses_update_ui_state_and_revision() {
        let mut state = UiState::default();
        assert_eq!(state.network_test_config_revision, 0);
        assert!(state.network_test_sites.is_empty());

        assert_eq!(
            UiAction::LoadNetworkTestConfig.requests(),
            vec![UiRequest::NetworkTest(NetworkTestCommand::GetState)]
        );
        assert_eq!(
            UiRequest::NetworkTest(NetworkTestCommand::GetState).risk(),
            CommandRisk::ReadOnly
        );
        assert_eq!(
            UiRequest::NetworkTest(NetworkTestCommand::AddCustomSite {
                name: "Claude".into(),
                url: "https://claude.ai".into(),
            })
            .risk(),
            CommandRisk::LowRiskWrite
        );

        let added = NetworkTestSite {
            id: "custom-1".into(),
            name: "Claude".into(),
            url: "https://claude.ai".into(),
            custom: true,
        };
        state.apply_response(UiResponse::NetworkTest {
            request: NetworkTestCommand::AddCustomSite {
                name: "Claude".into(),
                url: "https://claude.ai".into(),
            },
            result: Ok(NetworkTestCommandOutput::CustomSiteAdded {
                added: added.clone(),
                custom_sites: vec![added.clone()],
            }),
        });
        assert_eq!(state.network_test_sites, vec![added]);
        assert_eq!(state.network_test_config_revision, 1);

        let next_provider = IpProviderSettings {
            active: crate::domain::IpProviderKind::Cloudflare,
            custom: crate::domain::CustomIpProviderConfig::default(),
        };
        state.apply_response(UiResponse::NetworkTest {
            request: NetworkTestCommand::UpdateIpProvider {
                settings: Box::new(next_provider.clone()),
            },
            result: Ok(NetworkTestCommandOutput::IpProviderUpdated(
                next_provider.clone(),
            )),
        });
        assert_eq!(state.ip_provider_settings, next_provider);
        assert_eq!(state.network_test_config_revision, 2);

        state.apply_response(UiResponse::NetworkTest {
            request: NetworkTestCommand::RemoveCustomSite {
                site_id: "custom-1".into(),
            },
            result: Ok(NetworkTestCommandOutput::CustomSiteRemoved {
                site_id: "custom-1".into(),
                custom_sites: Vec::new(),
            }),
        });
        assert!(state.network_test_sites.is_empty());
        assert_eq!(state.network_test_config_revision, 3);
    }

    #[test]
    fn node_delay_state_caches_by_node_ref_isolates_proxies_page_and_tracks_loading_errors() {
        let mut state = UiState::default();
        let url = "https://www.gstatic.com/generate_204".to_owned();

        // Action mapping & risk classification.
        let manual_ref = "manual:nd_hk".to_owned();
        let sub_ref = "sub:p1:HK-01".to_owned();
        let prov_ref = "provider:p1:hk:HK-01".to_owned();
        let batch_cmd = AppCommand::TestNodeDelay {
            node_refs: vec![manual_ref.clone(), sub_ref.clone()],
            url: url.clone(),
            timeout_ms: 5_000,
        };
        assert_eq!(
            UiAction::TestNodeDelay {
                node_refs: vec![manual_ref.clone(), sub_ref.clone()],
                url: url.clone(),
                timeout_ms: 5_000,
            }
            .requests(),
            vec![UiRequest::Profile(batch_cmd.clone())]
        );
        assert_eq!(
            UiRequest::Profile(batch_cmd.clone()).risk(),
            CommandRisk::LowRiskWrite
        );

        // Proxies page TestDelay remains completely isolated in `delays` / `delay_pending`.
        let proxy_req = UiRequest::Runtime(RuntimeCommand::TestProxyDelay {
            provider: None,
            proxy: "HK-01".into(),
            url: url.clone(),
            timeout_ms: 5_000,
        });
        state.begin(&proxy_req);
        assert!(state.delay_pending.contains("HK-01"));
        assert!(state.node_delay_pending.is_empty());
        state.apply_response(UiResponse::Runtime {
            request: RuntimeCommand::TestProxyDelay {
                provider: None,
                proxy: "HK-01".into(),
                url: url.clone(),
                timeout_ms: 5_000,
            },
            result: Ok(RuntimeCommandResult {
                output: RuntimeCommandOutput::Delay(999),
                summary: "999ms".into(),
            }),
        });
        assert_eq!(state.delays.get("HK-01"), Some(&999));
        assert!(state.node_delays.is_empty());

        // Parallel overlapping TestNodeDelay requests use refcounted pending and are NOT dropped as stale.
        let env1 = UiRequestEnvelope {
            request_id: 10,
            operation_id: 10,
            operation_index: 0,
            operation_len: 1,
            context: CommandContext {
                actor: crate::domain::CommandActor::UserInterface,
                approval: None,
            },
            request: UiRequest::Profile(batch_cmd.clone()),
        };
        let second_cmd = AppCommand::TestNodeDelay {
            node_refs: vec![manual_ref.clone(), prov_ref.clone()],
            url: url.clone(),
            timeout_ms: 5_000,
        };
        let env2 = UiRequestEnvelope {
            request_id: 11,
            operation_id: 11,
            operation_index: 0,
            operation_len: 1,
            context: CommandContext {
                actor: crate::domain::CommandActor::UserInterface,
                approval: None,
            },
            request: UiRequest::Profile(second_cmd.clone()),
        };
        state.begin_envelope(&env1);
        state.begin_envelope(&env2);
        assert!(state.node_delay_pending.contains(&manual_ref));
        assert!(state.node_delay_pending.contains(&sub_ref));
        assert!(state.node_delay_pending.contains(&prov_ref));

        // Even if env1 fails after env2 started, env1 is NOT dropped as stale: sub_ref gets the error,
        // while manual_ref stays pending because env2 is still in flight.
        state.apply_response_envelope(UiResponseEnvelope::for_request(
            &env1,
            UiResponse::Profile {
                request: batch_cmd,
                result: Err(AppError::new(ErrorCode::Conflict, "busy")),
            },
        ));
        assert!(state.node_delay_pending.contains(&manual_ref));
        assert!(!state.node_delay_pending.contains(&sub_ref));
        assert_eq!(
            state.node_delay_errors.get(&sub_ref).map(|e| e.code),
            Some(ErrorCode::Conflict)
        );

        // env2 acknowledges NodeDelayStarted (keeps pending until realtime event arrives).
        state.apply_response_envelope(UiResponseEnvelope::for_request(
            &env2,
            UiResponse::Profile {
                request: second_cmd,
                result: Ok(AppCommandResult {
                    output: AppCommandOutput::NodeDelayStarted {
                        requested: 2,
                        summary: "started".into(),
                    },
                    summary: "started".into(),
                }),
            },
        ));
        assert!(state.node_delay_pending.contains(&manual_ref));
        assert!(state.node_delay_pending.contains(&prov_ref));

        // Realtime completion: manual succeeds (45ms), provider reports 0ms (treated as error).
        state.apply_realtime(RealtimeEvent::NodeDelayCompleted {
            items: vec![
                crate::domain::NodeDelayCompletedItem {
                    node_ref: manual_ref.clone(),
                    delay_ms: Some(45),
                    error: None,
                },
                crate::domain::NodeDelayCompletedItem {
                    node_ref: prov_ref.clone(),
                    delay_ms: Some(0),
                    error: None,
                },
            ],
        });
        assert!(!state.node_delay_pending.contains(&manual_ref));
        assert!(!state.node_delay_pending.contains(&prov_ref));
        assert_eq!(state.node_delays.get(&manual_ref), Some(&45));
        assert!(!state.node_delays.contains_key(&sub_ref));
        assert!(!state.node_delays.contains_key(&prov_ref));
        assert_eq!(
            state.node_delay_errors.get(&prov_ref).map(|e| e.code),
            Some(ErrorCode::ProxyDelayFailed)
        );
        // Proxies page cache stayed untouched.
        assert_eq!(state.delays.get("HK-01"), Some(&999));

        // SelectProfile clears provider: cache only, preserving manual & sub entries.
        state.node_delays.insert(sub_ref.clone(), 66);
        state.node_delays.insert(prov_ref.clone(), 22);
        let p2 = ProfileId::parse("p2").unwrap();
        state.apply_response(UiResponse::Profile {
            request: AppCommand::SelectProfile { id: p2 },
            result: Ok(AppCommandResult {
                output: AppCommandOutput::None,
                summary: "selected".into(),
            }),
        });
        assert_eq!(state.node_delays.get(&manual_ref), Some(&45));
        assert_eq!(state.node_delays.get(&sub_ref), Some(&66));
        assert!(!state.node_delays.contains_key(&prov_ref));
        assert!(!state.node_delay_errors.contains_key(&prov_ref));

        // ManualNodeDeleted clears that manual node's cached delay.
        state.apply_response(UiResponse::Profile {
            request: AppCommand::DeleteManualNode {
                node_id: "nd_hk".into(),
                expected_revision: None,
            },
            result: Ok(AppCommandResult {
                output: AppCommandOutput::ManualNodeDeleted {
                    node_id: "nd_hk".into(),
                    revision: 2,
                    summary: "deleted".into(),
                },
                summary: "deleted".into(),
            }),
        });
        assert!(!state.node_delays.contains_key(&manual_ref));
        assert_eq!(state.node_delays.get(&sub_ref), Some(&66));

        // DeleteProfile clears sub:<id>: cache for that profile.
        let p1 = ProfileId::parse("p1").unwrap();
        state.apply_response(UiResponse::Profile {
            request: AppCommand::DeleteProfile { id: p1 },
            result: Ok(AppCommandResult {
                output: AppCommandOutput::None,
                summary: "deleted".into(),
            }),
        });
        assert!(!state.node_delays.contains_key(&sub_ref));

        // Disconnect clears in-flight node delay pending markers.
        state.begin(&UiRequest::Profile(AppCommand::TestNodeDelay {
            node_refs: vec![manual_ref.clone()],
            url,
            timeout_ms: 5_000,
        }));
        assert!(state.node_delay_pending.contains(&manual_ref));
        state.disconnect("Disconnected".into());
        assert!(state.node_delay_pending.is_empty());
    }

    #[test]
    fn streaming_probe_chunks_account_for_overlapping_requests() {
        let mut state = UiState::default();
        let start = |state: &mut UiState, requested| {
            state.apply_profile(
                &AppCommand::ProbeNodeIp {
                    node_ids: vec![],
                    node_refs: vec![],
                    timeout_secs: None,
                },
                AppCommandResult {
                    output: AppCommandOutput::NodeProbeStarted {
                        requested,
                        summary: String::new(),
                    },
                    summary: String::new(),
                },
            );
        };
        let chunk = |count: usize| RealtimeEvent::NodeProbeCompleted {
            revision: 1,
            items: (0..count)
                .map(|i| crate::domain::NodeProbeCompletedItem {
                    node_ref: format!("sub:example:{i}"),
                    node_id: i.to_string(),
                    dialers: Vec::new(),
                    ipv4: None,
                    ipv6: None,
                    ipv4_error: Some("timeout".into()),
                    ipv6_error: None,
                    probed_at: 100,
                    provider_id: "auto".into(),
                    revision: "rev1".into(),
                })
                .collect(),
        };
        start(&mut state, 0);
        assert!(!state.node_probe_pending);
        start(&mut state, 3);
        start(&mut state, 2);
        state.apply_realtime(chunk(2));
        assert_eq!(state.node_probe_remaining, 3);
        assert!(state.node_probe_pending);
        state.apply_realtime(chunk(1));
        assert!(state.node_probe_pending);
        state.apply_realtime(chunk(2));
        assert_eq!(state.node_probe_remaining, 0);
        assert!(!state.node_probe_pending);
        state.node_probe_pending = true;
        state.apply_realtime(chunk(1));
        assert!(!state.node_probe_pending);
        start(&mut state, 2);
        state.apply_realtime(RealtimeEvent::NodeRoutesCompared(Ok(Vec::new())));
        assert_eq!(state.node_probe_remaining, 0);
        start(&mut state, 2);
        state.disconnect("offline".into());
        assert_eq!(state.node_probe_remaining, 0);
        assert!(!state.node_probe_pending);
    }

    #[test]
    fn node_probe_errors_track_sanitized_failures_and_clear_on_success_restart_delete_and_disconnect()
     {
        let mut state = UiState::default();
        let long_err = format!("  dial tcp\n\t10.0.0.1:443: {}  ", "timeout ".repeat(30));
        state.apply_realtime(RealtimeEvent::NodeProbeCompleted {
            revision: 3,
            items: vec![
                crate::domain::NodeProbeCompletedItem {
                    node_ref: "manual:nd_fail".into(),
                    node_id: "nd_fail".into(),
                    dialers: Vec::new(),
                    ipv4: None,
                    ipv6: None,
                    ipv4_error: Some(long_err),
                    ipv6_error: Some("ipv6 unused".into()),
                    probed_at: 100,
                    provider_id: "auto".into(),
                    revision: "rev1".into(),
                },
                crate::domain::NodeProbeCompletedItem {
                    node_ref: "sub:p1:hk".into(),
                    node_id: "hk".into(),
                    dialers: Vec::new(),
                    ipv4: None,
                    ipv6: None,
                    ipv4_error: Some("   ".into()),
                    ipv6_error: Some("  connect refused\nretry later ".into()),
                    probed_at: 100,
                    provider_id: "auto".into(),
                    revision: "rev1".into(),
                },
            ],
        });
        let manual_err = state
            .node_probe_errors
            .get("manual:nd_fail")
            .expect("manual probe error stored");
        assert!(!manual_err.contains('\n'));
        assert!(manual_err.ends_with('…'));
        assert!(manual_err.chars().count() <= MAX_NODE_PROBE_ERROR_CHARS);
        assert_eq!(
            state.node_probe_errors.get("sub:p1:hk").map(String::as_str),
            Some("connect refused retry later")
        );

        // Partial success removes the succeeded ref while preserving still-failed refs.
        state.apply_realtime(RealtimeEvent::NodeProbeCompleted {
            revision: 4,
            items: vec![crate::domain::NodeProbeCompletedItem {
                node_ref: "sub:p1:hk".into(),
                node_id: "hk".into(),
                dialers: Vec::new(),
                ipv4: Some(crate::config::IpFamilyObservation {
                    ip: "1.2.3.4".into(),
                    country: Some("HK".into()),
                    country_code: Some("HK".into()),
                    region: None,
                    city: None,
                    asn: None,
                    org: None,
                    ip_type: None,
                    probed_at: 101,
                    provider_id: "auto".into(),
                }),
                ipv6: None,
                ipv4_error: None,
                ipv6_error: Some("no ipv6".into()),
                probed_at: 101,
                provider_id: "auto".into(),
                revision: "rev1".into(),
            }],
        });
        assert!(!state.node_probe_errors.contains_key("sub:p1:hk"));
        assert!(state.node_probe_errors.contains_key("manual:nd_fail"));

        // NodeProbeStarted clears only the targeted refs.
        state
            .node_probe_errors
            .insert("sub:p1:jp".into(), "old error".into());
        state.apply_response(UiResponse::Profile {
            request: AppCommand::ProbeNodeIp {
                node_ids: vec!["nd_fail".into()],
                node_refs: Vec::new(),
                timeout_secs: None,
            },
            result: Ok(AppCommandResult {
                output: AppCommandOutput::NodeProbeStarted {
                    requested: 1,
                    summary: "started".into(),
                },
                summary: "started".into(),
            }),
        });
        assert!(!state.node_probe_errors.contains_key("manual:nd_fail"));
        assert!(state.node_probe_errors.contains_key("sub:p1:jp"));

        // ManualNodeDeleted clears that manual node's probe error.
        state
            .node_probe_errors
            .insert("manual:nd_del".into(), "boom".into());
        state.apply_response(UiResponse::Profile {
            request: AppCommand::DeleteManualNode {
                node_id: "nd_del".into(),
                expected_revision: None,
            },
            result: Ok(AppCommandResult {
                output: AppCommandOutput::ManualNodeDeleted {
                    node_id: "nd_del".into(),
                    revision: 5,
                    summary: "deleted".into(),
                },
                summary: "deleted".into(),
            }),
        });
        assert!(!state.node_probe_errors.contains_key("manual:nd_del"));
        assert!(state.node_probe_errors.contains_key("sub:p1:jp"));

        // Disconnect clears all cached probe errors.
        state.disconnect("Disconnected".into());
        assert!(state.node_probe_errors.is_empty());
    }

    #[test]
    fn late_node_probe_completed_for_deleted_manual_node_is_ignored() {
        let mut state = UiState::default();

        // 1) Start probe targeting two nodes: a manual node that will be deleted and a live sibling.
        state.apply_response(UiResponse::Profile {
            request: AppCommand::ProbeNodeIp {
                node_ids: vec!["nd_gone".into()],
                node_refs: vec!["sub:p1:live".into()],
                timeout_secs: None,
            },
            result: Ok(AppCommandResult {
                output: AppCommandOutput::NodeProbeStarted {
                    requested: 2,
                    summary: "started".into(),
                },
                summary: "started".into(),
            }),
        });
        assert!(state.node_probe_pending);

        // 2) Delete the manual node while the probe is still in flight.
        state.apply_response(UiResponse::Profile {
            request: AppCommand::DeleteManualNode {
                node_id: "nd_gone".into(),
                expected_revision: None,
            },
            result: Ok(AppCommandResult {
                output: AppCommandOutput::ManualNodeDeleted {
                    node_id: "nd_gone".into(),
                    revision: 10,
                    summary: "deleted".into(),
                },
                summary: "deleted".into(),
            }),
        });
        assert!(state.is_deleted_manual_node_ref("manual:nd_gone"));

        // 3) Late failed NodeProbeCompleted arrives for both nodes: deleted manual node must be ignored.
        state.apply_realtime(RealtimeEvent::NodeProbeCompleted {
            revision: 10,
            items: vec![
                crate::domain::NodeProbeCompletedItem {
                    node_ref: "manual:nd_gone".into(),
                    node_id: "nd_gone".into(),
                    dialers: Vec::new(),
                    ipv4: None,
                    ipv6: None,
                    ipv4_error: Some("probe timeout".into()),
                    ipv6_error: None,
                    probed_at: 200,
                    provider_id: "auto".into(),
                    revision: "rev1".into(),
                },
                crate::domain::NodeProbeCompletedItem {
                    node_ref: "sub:p1:live".into(),
                    node_id: "live".into(),
                    dialers: Vec::new(),
                    ipv4: None,
                    ipv6: None,
                    ipv4_error: Some("dial failed".into()),
                    ipv6_error: None,
                    probed_at: 200,
                    provider_id: "auto".into(),
                    revision: "rev1".into(),
                },
            ],
        });
        assert!(
            !state.node_probe_errors.contains_key("manual:nd_gone"),
            "late probe failure for deleted manual node must not repopulate node_probe_errors"
        );
        assert_eq!(
            state
                .node_probe_errors
                .get("sub:p1:live")
                .map(String::as_str),
            Some("dial failed")
        );
    }

    #[test]
    fn dismiss_startup_config_quarantine_maps_and_clears_state() {
        let mut state = UiState {
            startup_config_quarantine: Some(StartupConfigQuarantineNotice {
                backup_dir: "/tmp/verge/backups/incompatible-20261230-120000".into(),
                files: vec!["profiles/profiles.json".into()],
            }),
            ..Default::default()
        };
        assert_eq!(
            UiAction::DismissStartupConfigQuarantine.requests(),
            vec![UiRequest::Profile(
                AppCommand::DismissStartupConfigQuarantine
            )]
        );
        state.apply_response(UiResponse::Profile {
            request: AppCommand::DismissStartupConfigQuarantine,
            result: Ok(AppCommandResult {
                output: AppCommandOutput::None,
                summary: "Startup config quarantine notice dismissed".into(),
            }),
        });
        assert!(state.startup_config_quarantine.is_none());
    }
}
