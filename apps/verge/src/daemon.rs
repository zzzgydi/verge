use std::fmt::Write as _;
use std::{
    env, fs,
    net::{SocketAddr, TcpListener},
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[cfg(target_os = "macos")]
use crate::application::app_update::APP_EXECUTABLE_NAME;
use crate::application::signed_update;
use crate::application::{
    ApplicationLifecycle, CommandBus, ConfigCommandHandler, FetchedProfile, MergeChange,
    MergeTarget, MihomoRuntime, PlatformSystemProxy, ProfileCommandHandler, ProfileFetcher,
    ProfileUpdateCoordinator, ReqwestArtifactFetcher, ReqwestProfileFetcher, RuntimeCommandHandler,
    RuntimeCredentials, SupervisorControl, SystemProxyCommandHandler, SystemProxyControl,
    download_mihomo_candidate,
};
use crate::config::{
    DataPaths, FileProfileStore, FileSettingsStore, ProfileUpdateJob, StartupQuarantineSession,
    UpdateScheduler, UpdateTrigger,
};
use crate::domain::{
    AppCommand, AppCommandOutput, AppCommandResult, AppError, ApplicationSettings,
    ApplicationSettingsSnapshot, ClosedConnectionEntry, Connection, ConnectionSnapshot, ErrorCode,
    IpProviderSettings, LogEvent, NetworkTestCacheSnapshot, NetworkTestCommand,
    NetworkTestCommandOutput, NetworkTestConfigSnapshot, NetworkTestSite, Profile, ProfileId,
    RealtimeEvent, RuntimeCommand, RuntimeCommandOutput, RuntimeSettings, SystemProxyCommand,
    SystemProxyCommandResult, TrafficEvent,
};
use crate::ipc::{
    ClientMessage, InitialSnapshot, IpcServer, IpcServerEvent, PROTOCOL_VERSION, ServerError,
};
use crate::mihomo::probe;
use crate::mihomo::{
    CoreSupervisor, MihomoClient, MihomoConfig, RealtimeOptions, SidecarManifest,
    TcpControllerTransport, install_verified_artifact, managed_sidecar_path,
    resolve_bundled_manifest, resolve_sidecar_binary,
};
use crate::platform::{
    HELPER_SOCKET_PATH, HelperInstallLayout, MacHelperInstaller,
    bundled_resources_directory as platform_bundled_resources, current_app_bundle, current_uid,
    discover_bundled_helper,
};
use crate::platform::{
    LoginItemService, LoginMode, MacHelperClient, MacSystemProxy, ProcessRunner, SingleInstance,
    StderrLog, TrayCommand, TrayService, TrayUpdateSender, daemon_socket_path,
    default_login_item_service, redirect_stderr_to_log,
};
use crate::ui::{UiRequest, UiRequestEnvelope, UiResponse, UiResponseEnvelope};

const TRAFFIC_HISTORY_CAP: usize = 60;
const CLOSED_CONNECTIONS_CAP: usize = 150;
const DAEMON_LOG_WINDOW_CAPACITY: usize = 500;

fn profile_worker_fetcher() -> Result<ReqwestProfileFetcher, AppError> {
    ReqwestProfileFetcher::new(Duration::from_secs(20), 8 * 1024 * 1024)
}

fn app_fetcher(proxy: Option<String>, download: bool) -> Result<ReqwestArtifactFetcher, AppError> {
    ReqwestArtifactFetcher::with_local_proxy(
        Duration::from_secs(if download { 300 } else { 15 }),
        (if download { 512 } else { 8 }) * 1024 * 1024,
        [
            "api.github.com",
            "github.com",
            "release-assets.githubusercontent.com",
            "objects.githubusercontent.com",
        ]
        .map(str::to_owned),
        proxy,
    )
}

fn mihomo_download_fetcher(
    local_proxy: Option<String>,
) -> Result<ReqwestArtifactFetcher, AppError> {
    ReqwestArtifactFetcher::with_local_proxy(
        Duration::from_secs(60),
        64 * 1024 * 1024,
        [
            "github.com".to_owned(),
            "release-assets.githubusercontent.com".to_owned(),
            "objects.githubusercontent.com".to_owned(),
        ],
        local_proxy,
    )
}

fn geo_download_fetcher(local_proxy: Option<String>) -> Result<ReqwestArtifactFetcher, AppError> {
    ReqwestArtifactFetcher::with_local_proxy(
        Duration::from_secs(60),
        64 * 1024 * 1024,
        [
            "api.github.com".to_owned(),
            "github.com".to_owned(),
            "release-assets.githubusercontent.com".to_owned(),
            "objects.githubusercontent.com".to_owned(),
        ],
        local_proxy,
    )
}

#[derive(Clone)]
struct BackendConfig {
    channel: crate::identity::AppChannel,
    data_dir: PathBuf,
    binary: PathBuf,
    manifest: PathBuf,
    controller: SocketAddr,
    secret: String,
    services: Vec<String>,
    recovery_path: PathBuf,
    helper_socket: PathBuf,
}

impl BackendConfig {
    fn paths(&self) -> DataPaths {
        DataPaths::new(&self.data_dir)
    }

    // Check before opening stores: opening creates the profile directory and
    // can quarantine a broken manifest, leaving an apparently empty library.
    fn is_first_run(&self) -> bool {
        let paths = self.paths();
        [
            paths.profiles_dir(),
            paths.settings_file(),
            paths.network_settings_file(),
            paths.backups_dir(),
        ]
        .iter()
        .all(|path| matches!(path.try_exists(), Ok(false)))
    }

    fn internal_socket(&self) -> PathBuf {
        self.paths().mihomo_control_socket()
    }

    fn controller_endpoint(&self) -> (crate::mihomo::ControllerEndpoint, String) {
        #[cfg(unix)]
        {
            (
                crate::mihomo::ControllerEndpoint::Unix(self.internal_socket()),
                String::new(),
            )
        }
        #[cfg(not(unix))]
        {
            (
                crate::mihomo::ControllerEndpoint::Tcp(self.controller),
                self.secret.clone(),
            )
        }
    }

    /// The primary runtime and background queries must use the same private controller.
    fn build_runtime(&self) -> Result<MihomoRuntime<TcpControllerTransport>, AppError> {
        let runtime_config_path = self.paths().runtime_config_yaml();
        #[cfg(unix)]
        {
            let socket = self.internal_socket();
            if socket.as_os_str().len() >= 104 {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "Verge data directory is too long for the internal controller socket",
                ));
            }
            let transport = TcpControllerTransport::unix(socket.clone(), Duration::from_secs(2))?;
            let mut runtime = MihomoRuntime::new(
                MihomoClient::new(transport).with_runtime_config_path(runtime_config_path),
                self.controller,
                self.secret.clone(),
                RealtimeOptions::default(),
            )?;
            runtime.set_internal_socket(socket);
            Ok(runtime)
        }
        #[cfg(not(unix))]
        {
            let transport =
                TcpControllerTransport::new(self.controller, &self.secret, Duration::from_secs(2))?;
            MihomoRuntime::new(
                MihomoClient::new(transport).with_runtime_config_path(runtime_config_path),
                self.controller,
                self.secret.clone(),
                RealtimeOptions::default(),
            )
        }
    }

    fn from_env() -> Result<Self, AppError> {
        let controller = match env::var("VERGE_CONTROLLER") {
            Ok(value) => value
                .parse::<SocketAddr>()
                .map_err(|error| AppError::new(ErrorCode::InvalidInput, error.to_string()))?,
            Err(_) => available_controller()?,
        };
        if !controller.ip().is_loopback() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "VERGE_CONTROLLER must use a loopback address",
            ));
        }
        let secret = env::var("VERGE_SECRET").unwrap_or(generate_secret()?);
        let services = env::var("VERGE_NETWORK_SERVICES")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|service| !service.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let data_dir = data_directory()?;
        let bundled_resources = bundled_resources_directory();
        let manifest = env::var_os("VERGE_MIHOMO_MANIFEST")
            .map(PathBuf::from)
            .or_else(|| {
                bundled_resources
                    .as_deref()
                    .and_then(resolve_bundled_manifest)
            })
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/mihomo/manifest.json")
            });
        let manifest = if env::var_os("VERGE_MIHOMO_MANIFEST").is_none()
            && env::var_os("VERGE_MIHOMO_BIN").is_none()
        {
            updates::active_manifest(manifest, &data_dir, sidecar_target().unwrap_or(""))
        } else {
            manifest
        };
        let binary = resolve_sidecar_binary(
            env::var_os("VERGE_MIHOMO_BIN").map(PathBuf::from),
            &data_dir,
            bundled_resources.as_deref(),
            &manifest,
            sidecar_target().unwrap_or(""),
        );
        Ok(Self {
            channel: crate::identity::AppChannel::current(),
            binary,
            manifest,
            controller,
            secret,
            services,
            recovery_path: DataPaths::new(&data_dir).system_proxy_recovery_file(),
            helper_socket: env::var_os("VERGE_HELPER_SOCKET")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(HELPER_SOCKET_PATH)),
            data_dir,
        })
    }
}

pub fn data_directory() -> Result<PathBuf, AppError> {
    let home = env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .ok_or_else(|| AppError::new(ErrorCode::InvalidInput, "no home directory"))?;
    let override_path = env::var_os("VERGE_DATA_DIR").map(PathBuf::from);
    crate::identity::AppChannel::current().data_directory(&home, override_path.as_deref())
}

fn bundled_resources_directory() -> Option<PathBuf> {
    let executable = env::current_exe().ok()?;
    let parent = executable.parent()?;
    if let Some(contents) = parent.parent()
        && parent.file_name().is_some_and(|name| name == "MacOS")
        && contents.file_name().is_some_and(|name| name == "Contents")
    {
        return Some(contents.join("Resources"));
    }
    Some(parent.to_path_buf())
}

/// Report the running build even when the bundle on disk has been replaced.
fn current_app_version() -> Option<String> {
    Some(env!("CARGO_PKG_VERSION").to_owned())
}

mod dev;
mod mcp;
mod optimization;
mod proxy_job;
mod rule_job;
mod scenes;
mod scripts;
mod system_proxy;
mod tap;
pub use dev::stop_dev_daemon;
mod tray;
mod tun;
mod update_resume;
mod updates;

struct Engine {
    supervisor: CoreSupervisor,
    runtime: MihomoRuntime<TcpControllerTransport>,
}

#[derive(Clone, Debug)]
struct PinnedRuleUndo {
    profile_id: ProfileId,
    previous_profile_merge_yaml: String,
    previous_merge_enabled_override: Option<bool>,
    applied_profile_merge_yaml: String,
    applied_merge_enabled: bool,
    rule: String,
}

#[derive(Default)]
struct SubscriptionSelections {
    generation: Option<u64>,
    groups: std::collections::BTreeMap<String, String>,
}

struct Backend {
    probes: crate::mihomo::probe::ProbeSupervisor,
    active_node_delay_jobs: Arc<std::sync::atomic::AtomicUsize>,
    optimization: crate::optimization::Service,
    optimization_connections: std::collections::HashMap<u64, u64>,
    agent_connections: std::collections::HashSet<u64>,
    mcp: crate::mcp::McpServerHandle,
    tap: tap::TapManager,
    geo_job_running: bool,
    provider_update_jobs: usize,
    rule_job: Option<rule_job::Pending>,
    pending_provider_ops: std::collections::HashMap<(u64, u64), Vec<UiRequestEnvelope>>,
    tun_lease: Option<crate::platform::TunLease>,
    tun_session: Option<tun::TunSessionContext>,
    tun_recovery: Option<tun::ActiveTunRecovery>,
    tun_recovery_generation: u64,
    startup_tun_profile: Option<ProfileId>,
    tun_alert_seq: u64,
    tun_failure_alert: Option<crate::domain::TunFailureAlert>,
    startup_config_quarantine: Option<crate::domain::StartupConfigQuarantineNotice>,
    last_pinned_rule: Option<PinnedRuleUndo>,
    network_context: Box<dyn crate::platform::NetworkContextProvider>,
    scene_engine: scenes::SceneEngine,
    last_scene_poll: Instant,
    network_watcher_active: bool,
    force_network_scene_poll: bool,
    config: BackendConfig,
    explicit_services: bool,
    profiles: FileProfileStore,
    settings: FileSettingsStore,
    engine: Option<Engine>,
    runtime_error: Option<AppError>,
    system_proxy: PlatformSystemProxy<MacSystemProxy<crate::platform::SystemProxyRunner>>,
    login_item: Box<dyn LoginItemService + Send>,
    proxy_session: system_proxy::ProxySession,
    proxy_job_running: bool,
    proxy_job_operation: Option<(u64, u64)>,
    update_scheduler: UpdateScheduler,
    profile_fetcher: ReqwestProfileFetcher,
    /// 应用自身更新专用下载器（host 白名单含 api.github.com，限额更大）。
    pending_install: Option<updates::Pending>,
    /// RestartApplication 请求重启，事件循环收尾后再拉起新进程。
    restart_requested: bool,
    /// QuitApplication 请求完整退出，事件循环收尾时恢复代理并停止内核。
    quit_requested: bool,
    startup_updates_pending: bool,
    last_update_poll: Instant,
    /// 后台持续维护的 60 秒流量滑动窗口，用于 GUI 开窗首帧即满曲线。
    traffic_history: std::collections::VecDeque<TrafficEvent>,
    /// 当前内核会话的峰值上传/下载速率（B/s）。
    traffic_peak_up: u64,
    traffic_peak_down: u64,
    /// 当前内核会话的累计上传/下载字节数。
    traffic_total_up: u64,
    traffic_total_down: u64,
    /// 上一帧活跃连接列表，用于轻量 diff 捕捉关窗期间断开的连接。
    last_active_connections: Vec<Connection>,
    /// 后台维护的近期已关闭连接滑动窗口（最新在前，上限 150 条）。
    closed_connections: std::collections::VecDeque<ClosedConnectionEntry>,
    /// 测试页（IP 与站点连通性）在守护进程内持有的智能缓存快照，关闭/重开 GUI 窗口后仍保留。
    network_test_cache: Option<NetworkTestCacheSnapshot>,
    /// 守护进程唯一管理的网络测试自定义站点清单（权威文件 `network-test-sites.json`）。
    network_test_sites: Vec<NetworkTestSite>,
    /// 守护进程唯一管理的 IP/ASN 检测源设置（权威文件 `ip-provider.json`）。
    ip_provider_settings: IpProviderSettings,
    /// 全局快捷键注册同步请求通道（守护主线程消费；测试中 None 表示未接线）。
    hotkey_sync: Option<Sender<Option<String>>>,
    /// 当前桌面能力（Linux GNOME/KDE 检测与 Wayland portal 标记）。
    desktop_capabilities: crate::domain::DesktopCapabilities,
    /// 当前全局快捷键运行状态（绑定/授权/拒绝/不支持）。
    global_hotkey_status: crate::domain::GlobalHotkeyStatus,
    /// 应用自身运行事件的有界缓冲（引擎状态、IPC、错误等），
    /// 经实时流发给 GUI 日志页显示（与 Mihomo 内核日志并列）。
    app_log_buffer: std::collections::VecDeque<LogEvent>,
    proxy_log_tx: mpsc::SyncSender<LogEvent>,
    proxy_log_rx: Receiver<LogEvent>,
    /// 供 CLI / MCP 只读查询的脱敏近期日志环形缓冲（最多 500 条）。
    recent_logs: std::collections::VecDeque<LogEvent>,
    supervisor_log_cursor: u64,
    last_supervisor_generation: u64,
    realtime_logs_for_generation: bool,
    /// 守护事件循环发送端（GUI 触发的后台节点探测完成后回传事件；测试中为 None）。
    event_tx: Option<Sender<DaemonEvent>>,
}

impl Backend {
    fn unified_probe_delay(&self) -> bool {
        // A broken selected profile must not prevent offline probes of other nodes.
        self.profiles
            .network_settings()
            .is_ok_and(|settings| settings.unified_delay)
    }

    fn probe_worker(&self) -> probe::ProbeWorker {
        #[cfg(windows)]
        if let Some(lease) = &self.tun_lease
            && self
                .profiles
                .network_override_ref()
                .is_none_or(|settings| settings.tun.auto_detect_interface)
        {
            return self.probes.worker.with_tun_device(&lease.device);
        }
        self.probes.worker.clone()
    }

    #[cfg(test)]
    fn new(config: BackendConfig) -> Result<Self, AppError> {
        Self::init(
            config,
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            None,
        )
    }

    fn init(
        mut config: BackendConfig,
        #[cfg(any(target_os = "windows", target_os = "linux"))] proxy_watch: Option<
            Arc<crate::platform::ProxyWatchController>,
        >,
    ) -> Result<Self, AppError> {
        let paths = config.paths();
        let mut quarantine = StartupQuarantineSession::new(&config.data_dir);
        #[cfg(unix)]
        let mut profiles = FileProfileStore::open_for_channel_with_quarantine(
            &config.data_dir,
            config.channel,
            &mut quarantine,
        )?;
        #[cfg(not(unix))]
        let profiles = FileProfileStore::open_for_channel_with_quarantine(
            &config.data_dir,
            config.channel,
            &mut quarantine,
        )?;
        paths
            .ensure_private_runtime_dir()
            .map_err(|e| AppError::new(ErrorCode::StorageFailed, e.to_string()))?;
        if let Err(error) = crate::mihomo::probe::cleanup_stale_probe_dirs(&paths.compiled_dir()) {
            eprintln!(
                "[verge] failed to clean up stale probe directories: {}",
                error.message
            );
        }
        #[cfg(unix)]
        {
            profiles.set_internal_socket(config.internal_socket());
        }
        let settings = FileSettingsStore::open_with_quarantine(&config.data_dir, &mut quarantine)?;
        let mcp_store =
            crate::config::FileMcpStore::open_with_quarantine(&config.data_dir, &mut quarantine)?;
        let network_test_sites = crate::config::network_test::load_custom_sites_with_quarantine(
            &paths.network_test_sites_file(),
            &mut quarantine,
        )?;
        let ip_provider_settings =
            crate::config::network_test::load_ip_provider_settings_with_quarantine(
                &paths.ip_provider_file(),
                &mut quarantine,
            )?;
        let optimization = crate::optimization::Service::new_with_quarantine(
            config.data_dir.clone(),
            &mut quarantine,
        )?;
        let startup_config_quarantine = quarantine.into_notice();
        let (proxy_log_tx, proxy_log_rx) = mpsc::sync_channel(DAEMON_LOG_WINDOW_CAPACITY);
        let mut platform = MacSystemProxy::system_with_helper(
            config.recovery_path.clone(),
            config.helper_socket.clone(),
        )
        .with_log_sender(proxy_log_tx.clone());
        if config.channel.is_dev() {
            platform.set_read_only();
        }
        let explicit_services = !config.services.is_empty();
        let services = if explicit_services {
            config.services.clone()
        } else {
            platform.active_network_services()?
        };
        config.services.clone_from(&services);
        let mut system_proxy = PlatformSystemProxy::new(platform, services)?;
        if system_proxy.recovery_pending() {
            system_proxy.recover_stale_on_startup()?;
        }
        let network_context: Box<dyn crate::platform::NetworkContextProvider> =
            Box::new(crate::platform::MacNetworkContextProvider);
        let initial_network_context = network_context.current();
        let desktop_capabilities = crate::platform::detect_desktop_capabilities();
        let global_hotkey_status = crate::domain::GlobalHotkeyStatus {
            backend: if desktop_capabilities.global_hotkey_uses_portal {
                crate::domain::GlobalHotkeyBackendKind::WaylandPortal
            } else if cfg!(target_os = "linux") {
                crate::domain::GlobalHotkeyBackendKind::X11
            } else {
                crate::domain::GlobalHotkeyBackendKind::Native
            },
            ..Default::default()
        };
        let mut backend = Self {
            probes: Default::default(),
            active_node_delay_jobs: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            optimization,
            optimization_connections: Default::default(),
            agent_connections: Default::default(),
            mcp: crate::mcp::McpServerHandle::new(mcp_store, None, None, None),
            tap: tap::TapManager::default(),
            geo_job_running: false,
            provider_update_jobs: 0,
            rule_job: None,
            pending_provider_ops: Default::default(),
            tun_lease: None,
            tun_session: None,
            tun_recovery: None,
            tun_recovery_generation: 0,
            startup_tun_profile: None,
            tun_alert_seq: 0,
            tun_failure_alert: None,
            startup_config_quarantine,
            last_pinned_rule: None,
            network_context,
            scene_engine: scenes::SceneEngine::new(
                initial_network_context,
                scenes::DEFAULT_SCENE_DEBOUNCE,
            ),
            last_scene_poll: Instant::now() - Duration::from_secs(5),
            network_watcher_active: false,
            force_network_scene_poll: false,
            config,
            explicit_services,
            profiles,
            settings,
            engine: None,
            runtime_error: None,
            system_proxy,
            login_item: default_login_item_service(),
            proxy_session: system_proxy::ProxySession {
                #[cfg(any(target_os = "windows", target_os = "linux"))]
                recovery_watcher: proxy_watch,
                ..Default::default()
            },
            proxy_job_running: false,
            proxy_job_operation: None,
            update_scheduler: UpdateScheduler::default(),
            profile_fetcher: ReqwestProfileFetcher::new(Duration::from_secs(20), 8 * 1024 * 1024)?,
            pending_install: None,
            restart_requested: false,
            quit_requested: false,
            startup_updates_pending: true,
            last_update_poll: Instant::now(),
            traffic_history: std::collections::VecDeque::with_capacity(TRAFFIC_HISTORY_CAP),
            traffic_peak_up: 0,
            traffic_peak_down: 0,
            traffic_total_up: 0,
            traffic_total_down: 0,
            last_active_connections: Vec::new(),
            closed_connections: std::collections::VecDeque::with_capacity(CLOSED_CONNECTIONS_CAP),
            network_test_cache: None,
            network_test_sites,
            ip_provider_settings,
            hotkey_sync: None,
            desktop_capabilities,
            global_hotkey_status,
            app_log_buffer: std::collections::VecDeque::new(),
            proxy_log_tx,
            proxy_log_rx,
            recent_logs: std::collections::VecDeque::with_capacity(DAEMON_LOG_WINDOW_CAPACITY),
            supervisor_log_cursor: 0,
            last_supervisor_generation: 0,
            realtime_logs_for_generation: false,
            event_tx: None,
        };
        backend.restore_tun_interruption_notice();
        backend.consume_tun_startup_record();
        if backend
            .profiles
            .selected()
            .is_some_and(|id| !backend.is_composed(id))
        {
            match backend.start_selected() {
                Ok(_) => backend.resume_on_startup(),
                Err(error) => {
                    backend.clear_update_resume();
                    backend.log_app("error", format!("选中配置启动内核失败: {}", error.message));
                    backend.runtime_error = Some(error);
                }
            }
        } else if backend.profiles.selected().is_none() {
            backend.clear_update_resume();
        }
        if let Some(notice) = &backend.startup_config_quarantine {
            backend.log_app(
                "warn",
                format!(
                    "已隔离 {} 个不兼容配置文件至备份目录: {}",
                    notice.files.len(),
                    notice.files.join(", ")
                ),
            );
        }
        backend.log_app("info", "守护进程后端就绪");
        Ok(backend)
    }

    /// Only seed an uninitialized library. An existing empty manifest or a
    /// quarantined configuration must not silently turn into a direct route.
    fn start_first_run_profile(&mut self) -> Result<(), AppError> {
        if !self.profiles.list().is_empty()
            || self.startup_config_quarantine.is_some()
            || self
                .config
                .paths()
                .profiles_manifest_file()
                .try_exists()
                .map_err(|e| AppError::new(ErrorCode::StorageFailed, e.to_string()))?
        {
            return Ok(());
        }
        let id = ProfileId::parse("default-direct")?;
        let lang = crate::i18n::Lang::from_code(&self.settings.get().language);
        let profile = Profile::new(
            id.clone(),
            crate::i18n::tr(lang, "profiles.default_direct"),
            crate::domain::ProfileSource::Local,
            crate::domain::UpdatePolicy::Manual,
            unix_timestamp()?,
            None,
        )?;
        let port = crate::domain::CoreNetworkSettings::default().mixed_port;
        self.profiles.import(
            profile,
            &format!("mixed-port: {port}\nallow-lan: false\nmode: rule\nproxies: []\nproxy-groups: []\nrules: ['MATCH,DIRECT']\n"),
        )?;
        // Keep the selection even on failure so saving a free port can retry startup.
        self.profiles.select(&id)?;
        self.start_selected()
    }

    fn is_composed(&self, id: &ProfileId) -> bool {
        self.profiles
            .list()
            .iter()
            .any(|profile| &profile.id == id && profile.is_composed())
    }

    fn build_engine(
        &self,
        profile: &crate::domain::ProfileId,
        validated: Option<crate::config::CandidateConfig>,
    ) -> Result<Engine, AppError> {
        let config = &self.config;
        let manifest = SidecarManifest::load(&config.manifest)?;
        let target = manifest.target(sidecar_target()?)?;
        target.verify_executable(&config.binary)?;
        let paths = config.paths();
        paths
            .ensure_private_runtime_dir()
            .map_err(|error| AppError::new(ErrorCode::StorageFailed, error.to_string()))?;
        let working_dir = paths.mihomo_work_dir();
        fs::create_dir_all(&working_dir)
            .map_err(|error| AppError::new(ErrorCode::StorageFailed, error.to_string()))?;
        let candidate = if let Some(candidate) = validated {
            candidate
        } else {
            let source = self.profiles.yaml(profile)?;
            let candidate = self.profiles.prepare_runtime_candidate(
                profile,
                &source,
                config.controller,
                &config.secret,
            )?;
            crate::mihomo::check_startup_proxy_port(
                candidate.path(),
                crate::i18n::Lang::from_code(&self.settings.get().language),
            )?;
            crate::mihomo::validate_config_file(&config.binary, &working_dir, candidate.path())?;
            candidate
        };
        let runtime_config = self.profiles.commit_runtime_candidate(candidate)?;
        let mut supervisor = CoreSupervisor::new(
            MihomoConfig {
                binary: config.binary.clone(),
                working_dir,
                controller: config.controller,
                secret: config.secret.clone(),
                max_restarts: 3,
                restart_backoff: Duration::from_secs(1),
                stop_timeout: Duration::from_secs(3),
                log_capacity: 2_000,
            },
            runtime_config,
        )?;
        supervisor.set_internal_socket(config.internal_socket());
        supervisor.set_error_language(crate::i18n::Lang::from_code(&self.settings.get().language));
        let mut runtime = config.build_runtime()?;
        runtime.set_sensitive_values(self.profiles.list().iter().filter_map(|profile| {
            match &profile.source {
                crate::domain::ProfileSource::Remote { url } => Some(url.clone()),
                crate::domain::ProfileSource::Local | crate::domain::ProfileSource::Composed => {
                    None
                }
            }
        }));
        Ok(Engine {
            supervisor,
            runtime,
        })
    }

    fn select_and_start(
        &mut self,
        id: &ProfileId,
        validated: Option<crate::config::CandidateConfig>,
    ) -> Result<(), AppError> {
        self.profiles.yaml(id)?;
        let previous = self.profiles.selected().cloned();
        self.profiles.select(id)?;
        if let Err(error) = self.start_selected_with_candidate(validated) {
            match previous {
                Some(previous) if &previous == id => self.runtime_error = Some(error.clone()),
                Some(previous) => self.profiles.select(&previous)?,
                None => self.profiles.clear_selection()?,
            }
            return Err(error);
        }
        Ok(())
    }

    fn start_selected(&mut self) -> Result<(), AppError> {
        self.start_selected_with_candidate(None)
    }

    fn start_selected_with_candidate(
        &mut self,
        validated: Option<crate::config::CandidateConfig>,
    ) -> Result<(), AppError> {
        let selected = self.profiles.selected().cloned().ok_or_else(|| {
            AppError::new(ErrorCode::NotFound, "no selected profile to start Mihomo")
        })?;
        self.log_app("info", format!("启动内核 (profile={})", selected.as_str()));
        let mut engine = self.build_engine(&selected, validated)?;
        let mut core = SupervisorControl::new(&mut engine.supervisor, Duration::from_secs(5));
        ApplicationLifecycle::new(&mut core, &mut engine.runtime, &mut self.system_proxy)
            .start()
            .map_err(|error| error.cause)?;
        self.engine = Some(engine);
        self.supervisor_log_cursor = 0;
        self.last_supervisor_generation = 0;
        self.realtime_logs_for_generation = false;
        self.reset_core_telemetry();
        self.refresh_sensitive_values();
        self.runtime_error = None;
        self.startup_updates_pending = true;
        self.resume_system_proxy();
        Ok(())
    }

    fn shutdown(&mut self) {
        let phase = Instant::now();
        self.probes = Default::default();
        self.mcp.shutdown();
        self.optimization.shutdown();
        self.shutdown_tap();
        self.log_app(
            "info",
            format!(
                "Shutdown background: elapsed_ms={}",
                phase.elapsed().as_millis()
            ),
        );
        self.stop_mihomo();
    }

    fn stop_mihomo(&mut self) {
        self.cancel_tun_recovery();
        let started = Instant::now();
        self.proxy_session.target = None;
        let mut errors = Vec::new();
        if let Some(mut engine) = self.engine.take() {
            let mut core = SupervisorControl::new(&mut engine.supervisor, Duration::from_secs(5));
            if let Err(failure) =
                ApplicationLifecycle::new(&mut core, &mut engine.runtime, &mut self.system_proxy)
                    .shutdown_with_progress(|stage, elapsed, success| {
                        eprintln!(
                            "[verge] [info] Shutdown {stage}: success={success}, elapsed_ms={}",
                            elapsed.as_millis()
                        );
                    })
            {
                errors.push(failure.cause);
                errors.extend(failure.cleanup_errors);
            }
        } else if self.system_proxy.recovery_pending()
            && let Err(error) = self.system_proxy.recover_owned()
        {
            errors.push(error);
        }
        if !self.system_proxy.recovery_pending() {
            self.proxy_session.disarm_recovery_watcher();
        }
        self.reset_core_telemetry();
        let phase = Instant::now();
        self.profiles.set_tun_device(None);
        if let Some(lease) = self.tun_lease.take()
            && let Err(error) = lease.release()
        {
            errors.push(error);
        }
        self.log_app(
            "info",
            format!("Shutdown tun: elapsed_ms={}", phase.elapsed().as_millis()),
        );
        for error in &errors {
            self.log_app(
                "error",
                format!(
                    "Shutdown cleanup failed: {}",
                    self.redact_text(&error.message)
                ),
            );
        }
        self.log_app(
            "info",
            format!(
                "Shutdown Mihomo: success={}, elapsed_ms={}",
                errors.is_empty(),
                started.elapsed().as_millis()
            ),
        );
    }

    fn fail_runtime(&mut self, error: AppError) {
        self.shutdown();
        self.runtime_error = Some(error);
    }

    fn poll_at(&mut self, now: Instant) -> Result<tun::TunPollAction, AppError> {
        self.reap_tap_if_exited();
        if self.optimization.verifying() {
            return Ok(tun::TunPollAction::None);
        }
        self.poll_tun_at(now)
    }

    /// 检查到期订阅并标记 `in_flight`；无到期项时直接早退，避免空跑全量哈希与代理同步。
    fn claim_due_profile_updates(&mut self) -> Result<Vec<ProfileUpdateJob>, AppError> {
        if self.engine.is_none()
            || self.tun_recovery_active()
            || (!self.startup_updates_pending
                && self.last_update_poll.elapsed() < Duration::from_secs(60))
        {
            return Ok(Vec::new());
        }
        let trigger = if self.startup_updates_pending {
            UpdateTrigger::Startup
        } else {
            UpdateTrigger::Scheduled
        };
        self.last_update_poll = Instant::now();
        self.startup_updates_pending = false;
        let now = unix_timestamp()?;
        if self.profiles.due_updates(now).is_empty() {
            return Ok(Vec::new());
        }
        self.update_scheduler
            .claim_due_available(&self.profiles, now, trigger)
    }

    /// 在守护主循环串行提交后台拉取完成的远程订阅内容，确保配置校验、写盘与重载原子一致。
    fn commit_remote_profile_update(
        &mut self,
        id: &ProfileId,
        fetched: Result<FetchedProfile, AppError>,
    ) -> Result<AppCommandResult, AppError> {
        let now = unix_timestamp()?;
        let previous_digest = self.profiles.preview_digest().ok();
        let changes_runtime = self.profiles.selected() == Some(id);
        if changes_runtime {
            self.ensure_tun_recovery_idle()?;
        }
        let previous_selections = if changes_runtime {
            self.snapshot_select_group_selections()
        } else {
            Default::default()
        };
        let update_result: Result<(), AppError> = match fetched {
            Ok(fetched) => {
                if let Some(engine) = &mut self.engine {
                    let mut core =
                        SupervisorControl::new(&mut engine.supervisor, Duration::from_secs(5));
                    let credentials = RuntimeCredentials {
                        controller: self.config.controller,
                        secret: self.config.secret.clone(),
                    };
                    ConfigCommandHandler::with_runtime_credentials(
                        &mut self.profiles,
                        &mut core,
                        credentials,
                    )
                    .update_profile_source(id, &fetched.yaml, now, Some(fetched.subscription))
                    .map_err(|failure| failure.cause)
                } else {
                    self.validate_offline_yaml(id, &fetched.yaml)
                        .and_then(|()| {
                            self.profiles
                                .replace_yaml_with_snapshot(
                                    id,
                                    &fetched.yaml,
                                    now,
                                    Some(fetched.subscription),
                                )
                                .map(|_| ())
                        })
                }
            }
            Err(cause) => Err(cause),
        };
        if let Err(cause) = update_result {
            if let Err(persistence) = self.profiles.mark_update_failed(id, now, &cause) {
                return Err(AppError::new(
                    cause.code,
                    format!(
                        "{}; failed to persist update status: {}",
                        cause.message, persistence.message
                    ),
                ));
            }
            return Err(cause);
        }
        if self.profiles.preview_digest().ok() != previous_digest {
            self.optimization.invalidate();
        }
        if changes_runtime {
            self.apply_subscription_refresh_reselections(id, &previous_selections);
            self.synchronize_owned_proxy()?;
        }
        self.refresh_sensitive_values();
        Ok(AppCommandResult {
            output: AppCommandOutput::None,
            summary: "Profile command completed".into(),
        })
    }

    #[cfg(any(target_os = "macos", test))]
    fn mark_network_change_triggered(&mut self, reason: crate::platform::NetworkChangeReason) {
        self.force_network_scene_poll = true;
        #[cfg(target_os = "macos")]
        if let Some(lease) = &mut self.tun_lease
            && let Err(err) = lease.network_changed()
        {
            self.log_app(
                "warning",
                format!("通知 Helper 刷新 TUN 路由失败: {}", err.message),
            );
        }
        if reason == crate::platform::NetworkChangeReason::SystemWake {
            self.log_app("info", "检测到系统休眠唤醒，已安排网络状态刷新");
            if self.proxy_session.target.is_some() {
                self.proxy_session.last_guard = None;
            }
        }
    }

    fn poll_network_scenes(&mut self) -> ScenePollOutcome {
        self.poll_network_scenes_at(Instant::now())
    }

    fn poll_network_scenes_at(&mut self, now: Instant) -> ScenePollOutcome {
        if self.optimization.verifying() || self.proxy_job_running {
            return ScenePollOutcome::default();
        }
        if !scene_poll_due(
            now,
            self.last_scene_poll,
            self.force_network_scene_poll,
            self.network_watcher_active,
            self.scene_engine.pending_confirmation_deadline(),
        ) {
            return ScenePollOutcome::default();
        }
        self.force_network_scene_poll = false;
        self.last_scene_poll = now;
        let before = self.scene_engine.status();
        let context = self.network_context.current();
        let rules = self.settings.get().network_scenes.clone();
        let Some(matched) = self.scene_engine.poll(now, context, &rules) else {
            return ScenePollOutcome {
                status_changed: self.scene_engine.status() != before,
                applied: false,
                system_proxy_changed: false,
            };
        };
        let error = scenes::apply_scene_action(self, &matched.action);
        let applied_at = unix_timestamp().unwrap_or(0).max(0) as u64;
        self.scene_engine
            .record_applied(&matched, applied_at, error.clone());
        if let Some(err) = error {
            self.log_app(
                "warning",
                format!("网络场景 '{}' 触发部分失败: {err}", matched.name),
            );
        } else {
            self.log_app("info", format!("网络场景 '{}' 已自动应用", matched.name));
        }
        ScenePollOutcome {
            status_changed: true,
            applied: true,
            system_proxy_changed: matched.action.system_proxy.is_some(),
        }
    }

    fn execute(&mut self, request: UiRequest) -> UiResponse {
        self.execute_with_context(
            request,
            crate::domain::CommandContext {
                actor: crate::domain::CommandActor::UserInterface,
                approval: None,
            },
        )
    }

    fn execute_with_context(
        &mut self,
        request: UiRequest,
        command_context: crate::domain::CommandContext,
    ) -> UiResponse {
        if let Err(error) = self.check_dev_request(&request) {
            return failed_response(request, error);
        }
        if self.optimization.verifying()
            && request.risk() != crate::domain::CommandRisk::ReadOnly
            && !matches!(
                request,
                UiRequest::Optimization(_)
                    | UiRequest::NetworkTest(_)
                    | UiRequest::Profile(
                        AppCommand::QuitApplication | AppCommand::SaveNetworkTestCache { .. }
                    )
            )
        {
            return failed_response(
                request,
                crate::optimization::error("optimization.verifying"),
            );
        }
        if request.risk() != crate::domain::CommandRisk::ReadOnly
            && !matches!(
                request,
                UiRequest::Optimization(_)
                    | UiRequest::NetworkTest(_)
                    | UiRequest::Profile(AppCommand::SaveNetworkTestCache { .. })
            )
        {
            self.optimization.invalidate();
        }
        match request {
            UiRequest::Optimization(command) => {
                if self.geo_job_running
                    && matches!(command, crate::optimization::Command::Apply { .. })
                {
                    return failed_response(
                        UiRequest::Optimization(command),
                        crate::optimization::error("optimization.busy"),
                    );
                }
                let context = self.optimization_context();
                let result = self.optimization.handle(command.clone(), context);
                UiResponse::Optimization { command, result }
            }
            UiRequest::Profile(request) => {
                let result = self.execute_profile_with_context(request.clone(), command_context);
                UiResponse::Profile { request, result }
            }
            UiRequest::Runtime(request) => {
                if let RuntimeCommand::SetNetworkSettings { settings } = &request {
                    let result = self.set_tun_network(settings);
                    return UiResponse::Runtime { request, result };
                }
                if matches!(
                    request,
                    RuntimeCommand::SetMode {
                        mode: crate::domain::RunMode::Global
                    }
                ) && self.tap.is_running()
                {
                    return UiResponse::Runtime {
                        request,
                        result: Err(AppError::new(
                            ErrorCode::Conflict,
                            "Stop MitM capture before switching to Global mode",
                        )),
                    };
                }
                if matches!(request, RuntimeCommand::StopRealtime) {
                    // Keep the daemon's single background Mihomo realtime hub running
                    // so traffic, closed-connection, and log sliding windows survive
                    // client disconnects or page changes; per-connection forwarding is
                    // cleared in `handle_request`.
                    let result = if self.engine.is_some() {
                        Ok(crate::domain::RuntimeCommandResult {
                            output: RuntimeCommandOutput::None,
                            summary: "Realtime subscriptions stopped".into(),
                        })
                    } else {
                        Err(self.runtime_unavailable())
                    };
                    return UiResponse::Runtime { request, result };
                }
                let unavailable = self.runtime_unavailable();
                let engine_request = match &request {
                    RuntimeCommand::StartRealtime { topics }
                        if !topics.contains(&crate::mihomo::RealtimeTopic::Logs) =>
                    {
                        let mut with_logs = topics.clone();
                        with_logs.push(crate::mihomo::RealtimeTopic::Logs);
                        RuntimeCommand::StartRealtime { topics: with_logs }
                    }
                    _ => request.clone(),
                };
                let result = match &mut self.engine {
                    Some(engine) => {
                        RuntimeCommandHandler::new(&mut engine.runtime).execute(engine_request)
                    }
                    None => Err(unavailable),
                };
                if result.is_ok() {
                    self.record_tun_runtime_selection(&request);
                }
                UiResponse::Runtime { request, result }
            }
            UiRequest::SystemProxy(request) => {
                if matches!(request, SystemProxyCommand::SetEnabled { enabled: true })
                    && self.engine.is_none()
                {
                    return UiResponse::SystemProxy {
                        request,
                        result: Err(self.runtime_unavailable()),
                    };
                }
                let result = self.execute_system_proxy(request.clone());
                UiResponse::SystemProxy { request, result }
            }
            UiRequest::NetworkTest(request) => {
                let result = self.execute_network_test(request.clone());
                UiResponse::NetworkTest { request, result }
            }
            UiRequest::Tap(request) => {
                let result = self.execute_tap(request.clone());
                UiResponse::Tap { request, result }
            }
        }
    }

    fn execute_network_test(
        &mut self,
        command: NetworkTestCommand,
    ) -> Result<NetworkTestCommandOutput, AppError> {
        let paths = self.config.paths();
        match command {
            NetworkTestCommand::GetState => {
                Ok(NetworkTestCommandOutput::State(NetworkTestConfigSnapshot {
                    custom_sites: self.network_test_sites.clone(),
                    ip_provider: self.ip_provider_settings.clone(),
                }))
            }
            NetworkTestCommand::AddCustomSite { name, url } => {
                let (added, custom_sites) = crate::config::network_test::add_custom_site_to(
                    &paths.network_test_sites_file(),
                    &name,
                    &url,
                )?;
                self.network_test_sites.clone_from(&custom_sites);
                Ok(NetworkTestCommandOutput::CustomSiteAdded {
                    added,
                    custom_sites,
                })
            }
            NetworkTestCommand::RemoveCustomSite { site_id } => {
                let custom_sites = crate::config::network_test::remove_custom_site_from(
                    &paths.network_test_sites_file(),
                    &site_id,
                )?;
                self.network_test_sites.clone_from(&custom_sites);
                Ok(NetworkTestCommandOutput::CustomSiteRemoved {
                    site_id,
                    custom_sites,
                })
            }
            NetworkTestCommand::UpdateIpProvider { settings } => {
                let saved = crate::config::network_test::save_ip_provider_settings_to(
                    &paths.ip_provider_file(),
                    &settings,
                )?;
                self.ip_provider_settings = saved.clone();
                Ok(NetworkTestCommandOutput::IpProviderUpdated(saved))
            }
        }
    }

    #[cfg(test)]
    fn execute_profile(&mut self, command: AppCommand) -> Result<AppCommandResult, AppError> {
        self.execute_profile_with_context(
            command,
            crate::domain::CommandContext {
                actor: crate::domain::CommandActor::UserInterface,
                approval: None,
            },
        )
    }

    fn execute_node_pool_upsert(
        &mut self,
        args: NodePoolUpsertArgs,
        now: i64,
        validate_agent: bool,
        caller: &str,
    ) -> Result<crate::mcp::backend::McpNodeUpsertOutput, AppError> {
        let NodePoolUpsertArgs {
            node_id,
            display_name,
            tags,
            uri,
            yaml,
            proxy,
            expected_revision,
        } = args;
        let provided_sources =
            usize::from(uri.is_some()) + usize::from(yaml.is_some()) + usize::from(proxy.is_some());
        if provided_sources > 1 {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("{caller} accepts at most one of 'uri', 'yaml', or 'proxy'"),
            ));
        }

        let single_yaml_imported = if let Some(raw_yaml) = yaml.as_deref() {
            let mut parsed = crate::config::parse_proxy_yaml(raw_yaml)?;
            if parsed.len() > 1 {
                if node_id.is_some() {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        format!(
                            "{caller} cannot batch-import {} YAML proxy entries when 'node_id' is set; omit 'node_id' to import multiple nodes or provide a single proxy entry to update an existing node",
                            parsed.len()
                        ),
                    ));
                }
                if display_name
                    .as_deref()
                    .is_some_and(|name| !name.trim().is_empty())
                {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        format!(
                            "{caller} cannot apply a single 'display_name' across {} imported YAML proxy entries; set per-node 'name' in YAML or omit 'display_name'",
                            parsed.len()
                        ),
                    ));
                }

                self.profiles.nodes().check_capacity(parsed.len())?;
                let tags = tags.map(crate::config::nodes::normalize_tags).transpose()?;
                let mut upsert_inputs = Vec::with_capacity(parsed.len());
                for (index, imported) in parsed.into_iter().enumerate() {
                    let mut proxy_val = serde_yaml::Value::Mapping(imported.proxy);
                    self.profiles
                        .nodes()
                        .restore_proxy_placeholders(None, &mut proxy_val)
                        .map_err(|err| {
                            AppError::new(
                                err.code,
                                format!("proxy YAML entry #{index}: {}", err.message),
                            )
                        })?;
                    if validate_agent {
                        crate::config::validate_agent_proxy_mapping(&proxy_val).map_err(|err| {
                            AppError::new(
                                err.code,
                                format!("proxy YAML entry #{index}: {}", err.message),
                            )
                        })?;
                    }
                    upsert_inputs.push(crate::config::UpsertManualNodeInput {
                        node_id: None,
                        display_name: imported.suggested_name,
                        hidden: None,
                        tags: tags.clone(),
                        proxy: proxy_val,
                    });
                }

                // Fresh random IDs cannot be referenced by an existing pipeline.
                let saved_nodes = self.profiles.upsert_manual_nodes_batch(
                    upsert_inputs,
                    expected_revision,
                    now,
                )?;
                self.refresh_sensitive_values();
                return Ok(build_node_upsert_output(
                    &saved_nodes,
                    self.profiles.nodes().revision(),
                    true,
                ));
            }
            Some(parsed.remove(0))
        } else {
            None
        };

        let existing_record = match node_id.as_deref() {
            Some(id) => Some(
                self.profiles
                    .nodes()
                    .get(id)
                    .ok_or_else(|| {
                        AppError::new(ErrorCode::NotFound, format!("manual node '{id}' not found"))
                    })?
                    .clone(),
            ),
            None => None,
        };
        if provided_sources == 0 && existing_record.is_none() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "{caller} requires one of 'uri', 'yaml', or 'proxy' when creating a new manual node"
                ),
            ));
        }
        let (mut proxy_val, suggested_name) = if let Some(raw_uri) = uri.as_deref() {
            if raw_uri.contains("[REDACTED") {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    "proxy URI contains unresolved redaction placeholder; supply real URI credentials or update via structured 'proxy' mapping",
                ));
            }
            let imported = crate::config::parse_proxy_uri(raw_uri)?;
            (
                serde_yaml::Value::Mapping(imported.proxy),
                imported.suggested_name,
            )
        } else if let Some(imported) = single_yaml_imported {
            (
                serde_yaml::Value::Mapping(imported.proxy),
                imported.suggested_name,
            )
        } else if let Some(proxy_json) = proxy {
            let mut yaml_val: serde_yaml::Value =
                serde_yaml::to_value(&proxy_json).map_err(|error| {
                    AppError::new(
                        ErrorCode::ValidationFailed,
                        format!("invalid proxy object: {error}"),
                    )
                })?;
            let extracted_name = yaml_val
                .as_mapping_mut()
                .and_then(|map| map.remove(serde_yaml::Value::String("name".to_owned())))
                .and_then(|v| v.as_str().map(str::to_owned));
            (yaml_val, extracted_name)
        } else {
            let existing = existing_record
                .as_ref()
                .expect("checked existing_record is_some when provided_sources == 0");
            (existing.proxy.clone(), None)
        };
        self.profiles
            .nodes()
            .restore_proxy_placeholders(node_id.as_deref(), &mut proxy_val)?;
        if validate_agent {
            crate::config::validate_agent_proxy_mapping(&proxy_val)?;
        }
        let effective_display_name = match display_name {
            Some(explicit) => Some(explicit),
            None => match (&suggested_name, &existing_record) {
                (Some(name), _) => Some(name.clone()),
                (None, Some(existing)) => existing.display_name.clone(),
                (None, None) => None,
            },
        };
        let created = existing_record.is_none();
        let upsert_input = crate::config::UpsertManualNodeInput {
            node_id,
            display_name: effective_display_name,
            hidden: None,
            tags,
            proxy: proxy_val,
        };
        let saved = self
            .profiles
            .upsert_manual_node(upsert_input, expected_revision, now)?;
        self.optimization.invalidate();
        self.refresh_sensitive_values();
        let revision = self.profiles.nodes().revision();
        Ok(build_node_upsert_output(
            std::slice::from_ref(&saved),
            revision,
            created,
        ))
    }

    fn execute_node_set_hidden(
        &mut self,
        node_id: Option<String>,
        node_ref: Option<String>,
        hidden: bool,
        expected_revision: Option<u64>,
        now: i64,
    ) -> Result<crate::mcp::backend::McpNodeSetHiddenOutput, AppError> {
        if node_id.is_some() == node_ref.is_some() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "set hidden requires exactly one of 'node_id' or 'node_ref'",
            ));
        }
        let (target, changed) = if let Some(id) = node_id
            .as_deref()
            .or_else(|| node_ref.as_deref()?.strip_prefix("manual:"))
        {
            self.profiles
                .set_pool_node_hidden(id, hidden, expected_revision, now)?
        } else {
            let raw_ref = node_ref.expect("checked exclusive node identifier");
            let changed = self
                .profiles
                .set_node_ref_hidden(&raw_ref, hidden, expected_revision)?;
            (raw_ref, changed)
        };
        let revision = self.profiles.nodes().revision();
        let summary = if changed {
            format!(
                "{} node '{target}' (revision {revision})",
                if hidden { "Hid" } else { "Unhid" }
            )
        } else {
            format!(
                "Node '{target}' was already {} (revision {revision})",
                if hidden { "hidden" } else { "visible" }
            )
        };
        Ok(crate::mcp::backend::McpNodeSetHiddenOutput {
            target,
            hidden,
            changed,
            revision,
            undo_snapshot_id: None,
            summary,
        })
    }

    fn execute_delete_manual_node(
        &mut self,
        node_id: &str,
        expected_revision: Option<u64>,
    ) -> Result<(String, u64, String), AppError> {
        let revision = self.profiles.nodes().revision();
        if let Some(expected) = expected_revision
            && expected != revision
        {
            return Err(AppError::new(
                ErrorCode::Conflict,
                format!("nodes.json revision mismatch: expected {expected}, actual {revision}"),
            ));
        }
        let record = self
            .profiles
            .nodes()
            .get(node_id)
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::NotFound,
                    format!("manual node '{node_id}' not found"),
                )
            })?
            .clone();
        let effective_name = record.effective_name();
        let references = self.profiles.find_detailed_node_references(node_id);
        if !references.is_empty() {
            let summary = references
                .iter()
                .map(|reference| format!("{}:{}", reference.scope, reference.step_id))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(AppError::new(
                ErrorCode::Conflict,
                format!(
                    "manual node '{effective_name}' ({node_id}) is referenced by {} pipeline step(s): {summary}",
                    references.len()
                ),
            ));
        }
        self.profiles
            .delete_manual_node(node_id, expected_revision)?;
        let new_revision = self.profiles.nodes().revision();
        let summary =
            format!("Deleted manual node '{effective_name}' ({node_id}) (revision {new_revision})");
        Ok((node_id.to_owned(), new_revision, summary))
    }

    fn compare_node_routes(
        &self,
        node_id: &str,
        relays: &[String],
    ) -> Result<AppCommandResult, AppError> {
        if relays.is_empty() || relays.len() >= 24 || relays.iter().any(|relay| relay == node_id) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Select 1–23 relays distinct from the exit node",
            ));
        }
        let event_tx = self.event_tx.clone().ok_or_else(|| {
            AppError::new(ErrorCode::CoreUnavailable, "Node probe worker unavailable")
        })?;
        let guard = try_acquire_node_delay_slot(&self.active_node_delay_jobs)?;
        let probed_at = unix_timestamp()?;
        let pool = self.profiles.pool_proxies()?;
        let mut dns_resolver = mcp::ProbeDnsResolver::new(&self.profiles);
        let mut rows = Vec::with_capacity(relays.len() + 1);
        let mut specs = Vec::with_capacity(relays.len() + 1);
        for dialers in std::iter::once(vec![]).chain(relays.iter().map(|relay| vec![relay.clone()]))
        {
            let mut target =
                mcp::prepare_route_from_pool(&pool, node_id, node_id.to_owned(), &dialers)?;
            target.spec.dns = dns_resolver.resolve_route_dns(None, node_id, &dialers, None);
            specs.push(target.spec);
            rows.push(crate::config::NodeMetricsEntry {
                node_id: node_id.to_owned(),
                dialers,
                revision: target.node_revision,
                probed_at,
                ipv4: None,
                ipv6: None,
                delay_ms: None,
            });
        }
        let worker = self.probe_worker();
        let unified_delay = self.unified_probe_delay();
        let binary = self.config.binary.clone();
        let compiled_dir = self.config.paths().compiled_dir();
        let provider = self.ip_provider_settings.clone();
        let requested = rows.len();
        std::thread::spawn(move || {
            let _guard = guard;
            let result = probe::run_probe_batch_with_concurrency(
                &worker,
                &binary,
                &compiled_dir,
                &specs,
                ip_probe_concurrency(&provider),
                |endpoint| {
                    crate::network_test::probe_route_delay_and_ip_via_proxy(
                        &endpoint.proxy_url,
                        &provider,
                        unified_delay,
                    )
                },
            )
            .map(|samples| {
                for (row, (delay, ip)) in rows.iter_mut().zip(samples) {
                    row.delay_ms = delay.ok();
                    if let Ok(ip) = ip {
                        row.ipv4 = ip.ipv4;
                        row.ipv6 = ip.ipv6;
                    }
                }
                rows
            });
            let _ = event_tx.send(DaemonEvent::NodeRoutesCompared(result));
        });
        let summary = format!("Comparing {requested} routes");
        Ok(AppCommandResult {
            output: AppCommandOutput::NodeProbeStarted {
                requested,
                summary: summary.clone(),
            },
            summary,
        })
    }

    fn execute_probe_node_ip(
        &mut self,
        node_ids: Vec<String>,
        node_refs: Vec<String>,
        timeout_secs: Option<u64>,
    ) -> Result<AppCommandOutput, AppError> {
        let input = crate::mcp::backend::McpNodeProbeIpInput {
            node_ids: if node_ids.is_empty() {
                None
            } else {
                Some(node_ids)
            },
            node_refs: if node_refs.is_empty() {
                None
            } else {
                Some(node_refs)
            },
            dialers: None,
            profile_id: None,
            timeout_secs,
        };
        let prepared = mcp::prepare_node_probe_batch(&self.profiles, &input)?;
        let requested = prepared.targets.len();
        let timeout_secs = prepared.timeout_secs;
        let summary =
            format!("Started exit IP probe for {requested} node(s) (timeout {timeout_secs}s)");
        if let Some(event_tx) = self.event_tx.clone() {
            let worker = self.probe_worker();
            let binary = self.config.binary.clone();
            let compiled_dir = self.config.paths().compiled_dir();
            let provider_settings = self.ip_provider_settings.clone();
            let provider_label =
                mcp::ip_provider_kind_label(self.ip_provider_settings.active).to_owned();
            let probed_at = unix_timestamp().unwrap_or(0);
            let targets = prepared.targets;
            std::thread::spawn(move || {
                let timeout = Duration::from_secs(timeout_secs);
                run_node_probe_chunks(
                    &worker,
                    &binary,
                    &compiled_dir,
                    &targets,
                    ip_probe_concurrency(&provider_settings),
                    |endpoint| {
                        crate::network_test::probe_exit_ip_via_proxy(
                            &endpoint.proxy_url,
                            &provider_settings,
                            timeout,
                        )
                    },
                    |batch, batch_error| {
                        let items = batch
                            .into_iter()
                            .map(|(target, result)| {
                                let probe = result.unwrap_or_else(|error| {
                                    crate::network_test::NodeIpProbeResult {
                                        ipv4_error: Some(error.message.clone()),
                                        ipv6_error: Some(error.message),
                                        provider_id: provider_label.clone(),
                                        ..Default::default()
                                    }
                                });
                                crate::domain::NodeProbeCompletedItem {
                                    node_ref: target.node_ref.clone(),
                                    node_id: target.node_id.clone(),
                                    dialers: target.dialers.clone(),
                                    ipv4: probe.ipv4,
                                    ipv6: probe.ipv6,
                                    ipv4_error: probe.ipv4_error,
                                    ipv6_error: probe.ipv6_error,
                                    probed_at,
                                    provider_id: probe.provider_id,
                                    revision: target.node_revision.clone(),
                                }
                            })
                            .collect();
                        let _ =
                            event_tx.send(DaemonEvent::NodeProbeCompleted { items, batch_error });
                    },
                );
            });
        }
        Ok(AppCommandOutput::NodeProbeStarted { requested, summary })
    }

    fn handle_node_probe_completed(
        &mut self,
        items: &[crate::domain::NodeProbeCompletedItem],
        batch_error: Option<&str>,
    ) {
        if let Some(batch_err) = batch_error {
            let redacted = self.redact_log_text(batch_err);
            self.log_app(
                "warning",
                format!(
                    "节点出口 IP 探测批次失败 (count={}): {}",
                    items.len(),
                    sanitize_probe_log_detail(&redacted)
                ),
            );
        } else {
            let failed_items: Vec<&crate::domain::NodeProbeCompletedItem> = items
                .iter()
                .filter(|item| item.ipv4.is_none() && item.ipv6.is_none())
                .collect();
            if !failed_items.is_empty() {
                let sample = failed_items
                    .iter()
                    .take(3)
                    .map(|item| {
                        let reason = item
                            .ipv4_error
                            .as_deref()
                            .or(item.ipv6_error.as_deref())
                            .unwrap_or("unknown error");
                        let redacted = self.redact_log_text(reason);
                        format!(
                            "{}: {}",
                            item.node_ref,
                            sanitize_probe_log_detail(&redacted)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("; ");
                self.log_app(
                    "warning",
                    format!(
                        "节点出口 IP 探测失败 ({}/{}): {sample}",
                        failed_items.len(),
                        items.len()
                    ),
                );
            }
        }

        let observations: Vec<crate::config::NodeMetricsEntry> = items
            .iter()
            .filter(|item| item.ipv4.is_some() || item.ipv6.is_some())
            .filter(|item| {
                !item.node_ref.starts_with("manual:")
                    || self.profiles.nodes().get(&item.node_id).is_some()
            })
            .map(|item| crate::config::NodeMetricsEntry {
                node_id: item.node_id.clone(),
                dialers: item.dialers.clone(),
                revision: item.revision.clone(),
                ipv4: item.ipv4.clone(),
                ipv6: item.ipv6.clone(),
                delay_ms: None,
                probed_at: item.probed_at,
            })
            .collect();
        if !observations.is_empty()
            && let Err(error) = self.profiles.record_node_metrics_batch(observations)
        {
            self.log_app("error", format!("保存节点探测指标失败: {}", error.message));
        }
    }

    fn execute_test_node_delay(
        &mut self,
        node_refs: Vec<String>,
        url: String,
        timeout_ms: u32,
    ) -> Result<AppCommandOutput, AppError> {
        let prepared = mcp::prepare_node_delay_batch(
            &self.profiles,
            &node_refs,
            &url,
            timeout_ms,
            self.engine.is_some(),
        )?;
        let requested = prepared.requested_count;
        let summary =
            format!("Started delay test for {requested} node(s) (timeout {timeout_ms}ms)");
        if let Some(event_tx) = self.event_tx.clone() {
            let job_guard = try_acquire_node_delay_slot(&self.active_node_delay_jobs)?;
            let worker = self.probe_worker();
            let unified_delay =
                !prepared.ephemeral_targets.is_empty() && self.unified_probe_delay();
            let binary = self.config.binary.clone();
            let compiled_dir = self.config.paths().compiled_dir();
            let config = self.config.clone();
            let test_url = prepared.url;
            let timeout_ms = prepared.timeout_ms;
            let probed_at = unix_timestamp().unwrap_or(0);
            let immediate_errors = prepared.immediate_errors;
            let provider_targets = prepared.provider_targets;
            let ephemeral_targets = prepared.ephemeral_targets;
            std::thread::spawn(move || {
                let _guard = job_guard;
                if !immediate_errors.is_empty() {
                    let _ = event_tx.send(DaemonEvent::NodeDelayCompleted {
                        items: immediate_errors,
                        metrics: Vec::new(),
                    });
                }
                if !provider_targets.is_empty() {
                    let items = probe::run_bounded_with_state(
                        &provider_targets,
                        probe::MAX_CONCURRENT_PROBE_REQUESTS,
                        || config.build_runtime(),
                        |runtime, target| {
                            let delay = runtime.as_mut().map_err(|error| error.clone()).and_then(
                                |runtime| {
                                    crate::application::RuntimeControl::provider_proxy_delay(
                                        runtime,
                                        &target.provider,
                                        &target.proxy,
                                        &test_url,
                                        timeout_ms,
                                    )
                                },
                            );
                            node_delay_item(&target.node_ref, delay)
                        },
                    );
                    let _ = event_tx.send(DaemonEvent::NodeDelayCompleted {
                        items,
                        metrics: Vec::new(),
                    });
                }
                run_node_probe_chunks(
                    &worker,
                    &binary,
                    &compiled_dir,
                    &ephemeral_targets,
                    probe::MAX_CONCURRENT_DELAY_REQUESTS,
                    |endpoint| {
                        crate::network_test::probe_node_delay_via_proxy(
                            &endpoint.delay_proxy_url(&test_url, unified_delay),
                            &test_url,
                            timeout_ms,
                            unified_delay,
                        )
                    },
                    |batch, _| {
                        let mut metrics = Vec::new();
                        let items = batch
                            .into_iter()
                            .map(|(target, result)| {
                                let item = node_delay_item(&target.node_ref, result);
                                if let Some(delay_ms) = item.delay_ms.filter(|&delay| delay > 0) {
                                    metrics.push((
                                        target.node_ref.starts_with("manual:"),
                                        crate::config::NodeMetricsEntry {
                                            node_id: target.node_id.clone(),
                                            dialers: target.dialers.clone(),
                                            revision: target.node_revision.clone(),
                                            ipv4: None,
                                            ipv6: None,
                                            delay_ms: Some(delay_ms),
                                            probed_at,
                                        },
                                    ));
                                }
                                item
                            })
                            .collect();
                        let _ = event_tx.send(DaemonEvent::NodeDelayCompleted { items, metrics });
                    },
                );
            });
        }
        Ok(AppCommandOutput::NodeDelayStarted { requested, summary })
    }

    fn commit_active_composed_transaction<C, F, T>(
        profiles: &mut FileProfileStore,
        core: &mut C,
        id: &ProfileId,
        name: &str,
        candidate_yaml: &str,
        config: &BackendConfig,
        persist: F,
    ) -> Result<T, AppError>
    where
        C: crate::application::CoreControl,
        F: FnOnce(&mut FileProfileStore) -> Result<T, AppError>,
    {
        // Compile and validate candidate once through the exact pipeline/script/network stack
        // before mutating any persisted profile or runtime artifact on disk.
        let candidate = profiles.prepare_runtime_candidate_with_name(
            id,
            name,
            candidate_yaml,
            config.controller,
            &config.secret,
        )?;
        core.validate_candidate(candidate.path())?;
        Self::commit_validated_composition(
            profiles,
            core,
            candidate,
            config.controller,
            &config.secret,
            persist,
        )
    }

    fn commit_validated_composition<C, F, T>(
        profiles: &mut FileProfileStore,
        core: &mut C,
        candidate: crate::config::CandidateConfig,
        controller: SocketAddr,
        secret: &str,
        persist: F,
    ) -> Result<T, AppError>
    where
        C: crate::application::CoreControl,
        F: FnOnce(&mut FileProfileStore) -> Result<T, AppError>,
    {
        let profile_id = candidate.id().clone();
        let id = &profile_id;
        let snapshot = profiles.snapshot_composed_profile(id)?;
        let mut apply_attempted = false;
        let outcome = (|| -> Result<T, AppError> {
            let persisted = persist(profiles)?;
            let runtime_path = profiles.commit_runtime_candidate(candidate)?;
            apply_attempted = true;
            core.apply_config(&runtime_path)?;
            core.health()?;
            Ok(persisted)
        })();

        match outcome {
            Ok(value) => Ok(value),
            Err(cause) => {
                let mut recovery_error =
                    profiles.restore_composed_profile_snapshot(&snapshot).err();
                if recovery_error.is_none() && apply_attempted {
                    let restore_core = (|| -> Result<(), AppError> {
                        let runtime_path = if snapshot.runtime_bytes.is_some() {
                            profiles.paths().runtime_config_yaml()
                        } else {
                            profiles.materialize_runtime(id, controller, secret)?
                        };
                        core.apply_config(&runtime_path)?;
                        core.health()
                    })();
                    if let Err(err) = restore_core {
                        recovery_error = Some(err);
                    }
                }
                if let Some(rec_err) = recovery_error {
                    Err(AppError::new(
                        cause.code,
                        format!(
                            "{} (rollback recovery also failed: {})",
                            cause.message, rec_err.message
                        ),
                    ))
                } else {
                    Err(cause)
                }
            }
        }
    }

    pub(super) fn rule_set_references(
        &self,
    ) -> (std::collections::BTreeMap<String, Vec<String>>, Vec<String>) {
        let mut unreadable = Vec::new();
        let mut references = std::collections::BTreeMap::<String, Vec<String>>::new();
        for profile in self
            .profiles
            .list()
            .iter()
            .filter(|profile| profile.is_composed())
        {
            let recipe = match self.profiles.composed_recipe(&profile.id) {
                Ok(recipe) => recipe,
                Err(error) => {
                    unreadable.push(format!("{}: {}", profile.name, error.message));
                    continue;
                }
            };
            let ids = recipe
                .routing
                .rules
                .into_iter()
                .filter_map(|route| route.ruleset)
                .map(|id| id.trim().to_owned())
                .filter(|id| !id.is_empty())
                .collect::<std::collections::BTreeSet<_>>();
            for id in ids {
                references.entry(id).or_default().push(profile.name.clone());
            }
        }
        (references, unreadable)
    }

    fn prepare_composition(
        &self,
        id: Option<ProfileId>,
        name: &str,
        recipe: &crate::domain::ComposedRecipe,
        context: crate::domain::CommandContext,
    ) -> Result<rule_job::Composition, AppError> {
        if name.trim().is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "profile name is empty",
            ));
        }
        let id = match id {
            Some(id) => id,
            None => mcp::generate_composed_profile_id(self)?,
        };
        let existing = self
            .profiles
            .list()
            .iter()
            .find(|profile| profile.id == id)
            .cloned();
        if let Some(existing) = &existing
            && !existing.is_composed()
        {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "profile already exists and is not composed",
            ));
        }
        let output =
            crate::config::compose_profile_yaml(recipe, self.profiles.nodes(), &self.profiles)?;

        if !output.warnings.is_empty() {
            if context.actor == crate::domain::CommandActor::UserInterface
                && context.approval.is_none()
            {
                return Ok(rule_job::Composition::Review(Box::new(AppCommandResult {
                    summary: "Review the composition before saving".into(),
                    output: AppCommandOutput::CompositionReview {
                        node_count: output.node_count,
                        warnings: output.warnings,
                    },
                })));
            }
            if context.actor == crate::domain::CommandActor::Agent {
                return Err(AppError::new(
                    ErrorCode::Conflict,
                    "Composition has unresolved warnings. Preview the recipe and correct it before saving.",
                ));
            }
        }
        Ok(rule_job::Composition::Ready(id, output))
    }

    fn execute_compose_profile(
        &mut self,
        id: Option<ProfileId>,
        name: String,
        recipe: crate::domain::ComposedRecipe,
        context: crate::domain::CommandContext,
        now: i64,
    ) -> Result<AppCommandResult, AppError> {
        let (id, output) = match self.prepare_composition(id, &name, &recipe, context)? {
            rule_job::Composition::Review(result) => return Ok(*result),
            rule_job::Composition::Ready(id, output) => (id, output),
        };
        let is_active_existing = self.engine.is_some() && self.profiles.selected() == Some(&id);
        let (profile, output) = if is_active_existing {
            self.ensure_tun_recovery_idle()?;
            let engine = self.engine.as_mut().expect("engine was checked above");
            let mut core = SupervisorControl::new(&mut engine.supervisor, Duration::from_secs(5));
            let candidate_yaml = output.yaml.clone();
            let id_clone = id.clone();
            Self::commit_active_composed_transaction(
                &mut self.profiles,
                &mut core,
                &id,
                &name,
                &candidate_yaml,
                &self.config,
                |profiles| {
                    profiles.persist_composed_profile(id_clone, name.clone(), recipe, output, now)
                },
            )?
        } else {
            self.profiles
                .persist_composed_profile(id, name, recipe, output, now)?
        };
        self.composition_result(profile, output, is_active_existing)
    }

    fn composition_result(
        &mut self,
        profile: Profile,
        output: crate::config::ComposedYamlOutput,
        is_active_existing: bool,
    ) -> Result<AppCommandResult, AppError> {
        if is_active_existing && let Err(error) = self.synchronize_owned_proxy() {
            self.log_app("error", format!("同步系统代理失败: {}", error.message));
        }
        self.refresh_sensitive_values();
        let summary = format!(
            "Composed profile '{}' ({}) saved",
            profile.name,
            profile.id.as_str()
        );
        let result = crate::domain::ComposedProfileResult {
            id: profile.id,
            name: profile.name,
            yaml: output.yaml,
            node_count: output.node_count,
            missing_node_ids: output.missing_node_ids,
            warnings: output.warnings,
            revision: self.profiles.nodes().revision(),
        };
        Ok(AppCommandResult {
            output: AppCommandOutput::ComposedProfile(Box::new(result)),
            summary,
        })
    }

    fn execute_get_pipeline_config(
        &self,
        id: Option<ProfileId>,
        actor: crate::domain::CommandActor,
    ) -> Result<AppCommandOutput, AppError> {
        let sensitive = self.sensitive_values();
        let sensitive_refs: Vec<&str> = sensitive
            .iter()
            .filter(|value| !value.is_empty())
            .map(String::as_str)
            .collect();
        let (raw_yaml, enabled, revision, draft) = match &id {
            None => {
                let raw_yaml = self.profiles.merge_yaml()?;
                let enabled = Some(self.profiles.global_merge_enabled());
                let revision = self.profiles.global_pipeline_revision();
                let draft = self.profiles.global_pipeline_draft().clone();
                (raw_yaml, enabled, revision, draft)
            }
            Some(profile_id) => {
                let raw_yaml = self.profiles.profile_merge_yaml(profile_id)?;
                let enabled = Some(self.profiles.profile_merge_enabled(profile_id));
                let revision = self.profiles.profile_pipeline_revision(profile_id)?;
                let draft = self.profiles.profile_merge_draft(profile_id);
                (raw_yaml, enabled, revision, draft)
            }
        };
        let yaml = if actor == crate::domain::CommandActor::Agent {
            crate::config::redact_merge_yaml_str(
                &raw_yaml,
                &self.config.secret,
                &sensitive_refs,
                usize::MAX,
            )?
        } else {
            raw_yaml
        };
        let mut pipeline_json = crate::config::pipeline::redact_pipeline_for_mcp(&draft);
        scrub_json_sensitive_values(&mut pipeline_json, &self.config.secret, &sensitive_refs);
        let steps = pipeline_json
            .get("steps")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default();
        let target_profile = match &id {
            Some(profile_id) => Some(profile_id.clone()),
            None => self.profiles.selected().cloned().or_else(|| {
                self.profiles
                    .list()
                    .first()
                    .map(|profile| profile.id.clone())
            }),
        };
        let warnings = match target_profile {
            Some(target_id) => {
                match self.profiles.preview_pipeline_diff_ephemeral(
                    id.as_ref(),
                    &target_id,
                    &draft,
                    &self.config.secret,
                    &sensitive_refs,
                ) {
                    Ok((_, _, raw_warnings)) => raw_warnings
                        .into_iter()
                        .map(|warning| {
                            let message = self.redact_log_text(&warning.message);
                            if warning.step_id.is_empty() {
                                message
                            } else {
                                format!("{}: {message}", warning.step_id)
                            }
                        })
                        .collect(),
                    Err(_) => Vec::new(),
                }
            }
            None => Vec::new(),
        };
        Ok(AppCommandOutput::PipelineConfig {
            id,
            yaml,
            enabled,
            revision,
            steps,
            warnings,
        })
    }

    fn execute_save_pipeline_config(
        &mut self,
        id: Option<ProfileId>,
        yaml: String,
        enabled: Option<bool>,
        expected_revision: Option<String>,
        actor: crate::domain::CommandActor,
        now: i64,
    ) -> Result<AppCommandOutput, AppError> {
        match &id {
            None => {
                let current_revision = self.profiles.global_pipeline_revision();
                if let Some(expected) = expected_revision.as_deref()
                    && expected != current_revision
                {
                    return Err(AppError::new(
                        ErrorCode::Conflict,
                        format!(
                            "pipeline revision mismatch (expected '{expected}', current '{current_revision}')"
                        ),
                    ));
                }
                if actor == crate::domain::CommandActor::Agent {
                    self.profiles.validate_agent_merge_update(&yaml)?;
                }
                let enabled_override =
                    enabled.or_else(|| self.profiles.global_merge_enabled_override());
                self.apply_merge_change(
                    MergeTarget::Global,
                    MergeChange::Yaml(&yaml, enabled_override),
                    now,
                )?;
                if let Err(error) = self.synchronize_owned_proxy() {
                    self.log_app(
                        "error",
                        format!("保存全局处理链后同步系统代理失败: {}", error.message),
                    );
                }
            }
            Some(profile_id) => {
                let current_revision = self.profiles.profile_pipeline_revision(profile_id)?;
                if let Some(expected) = expected_revision.as_deref()
                    && expected != current_revision
                {
                    return Err(AppError::new(
                        ErrorCode::Conflict,
                        format!(
                            "pipeline revision mismatch (expected '{expected}', current '{current_revision}')"
                        ),
                    ));
                }
                if actor == crate::domain::CommandActor::Agent {
                    self.profiles.validate_agent_profile_merge_update(
                        profile_id,
                        &yaml,
                        "agent profile pipeline write",
                    )?;
                }
                let enabled_override =
                    enabled.or_else(|| self.profiles.profile_merge_enabled_override(profile_id));
                self.apply_merge_change(
                    MergeTarget::Profile(profile_id),
                    MergeChange::Yaml(&yaml, enabled_override),
                    now,
                )?;
                if self
                    .last_pinned_rule
                    .as_ref()
                    .is_some_and(|undo| &undo.profile_id == profile_id)
                {
                    self.last_pinned_rule = None;
                }
                if self.profiles.selected() == Some(profile_id)
                    && let Err(error) = self.synchronize_owned_proxy()
                {
                    self.log_app(
                        "error",
                        format!("保存配置处理链后同步系统代理失败: {}", error.message),
                    );
                }
            }
        }
        self.refresh_sensitive_values();
        self.execute_get_pipeline_config(id, actor)
    }

    fn execute_profile_with_context(
        &mut self,
        command: AppCommand,
        command_context: crate::domain::CommandContext,
    ) -> Result<AppCommandResult, AppError> {
        let command = match command {
            AppCommand::ApplyWithPendingRules { request } => {
                if command_context.actor != crate::domain::CommandActor::UserInterface
                    || command_context.approval.is_none()
                    || !matches!(
                        *request,
                        AppCommand::SelectProfile { .. }
                            | AppCommand::ComposeProfile { .. }
                            | AppCommand::RegenerateComposedProfile { .. }
                    )
                {
                    return Err(AppError::new(
                        ErrorCode::PermissionDenied,
                        "Explicit desktop confirmation is required to proceed without rule sets",
                    ));
                }
                *request
            }
            other => other,
        };
        self.check_dev_request(&UiRequest::Profile(command.clone()))?;
        let now = unix_timestamp()?;
        let changes_runtime = matches!(
            &command,
            AppCommand::SelectProfile { .. }
                | AppCommand::UpdateProfileYaml { .. }
                | AppCommand::UpdateMergeConfig { .. }
                | AppCommand::SetMergeEnabled { .. }
                | AppCommand::UpdateProfileMergeConfig { .. }
                | AppCommand::SetProfileMergeEnabled { .. }
                | AppCommand::PinConnectionRule { .. }
                | AppCommand::UndoLastPinnedRule
                | AppCommand::UpdateRemoteProfile { .. }
        );
        if changes_runtime {
            self.ensure_tun_recovery_idle()?;
        }
        match &command {
            AppCommand::GetProfileScript { .. }
            | AppCommand::SaveScriptDraft { .. }
            | AppCommand::PreviewProfileScript { .. }
            | AppCommand::SetProfileScript { .. }
            | AppCommand::SetScriptEnabled { .. }
            | AppCommand::PublishScriptDraft { .. }
            | AppCommand::UpdateProfileDetails { .. } => {
                return self.execute_script_command(command, now);
            }
            AppCommand::GetNodeYaml { node_ref, name } => {
                if command_context.actor != crate::domain::CommandActor::UserInterface {
                    return Err(AppError::new(
                        ErrorCode::PermissionDenied,
                        "Only the desktop app can reveal a node configuration",
                    ));
                }
                let yaml = self.profiles.node_yaml(node_ref, name)?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::NodeYaml(yaml),
                    summary: "Node configuration loaded".into(),
                });
            }
            AppCommand::ListNodes {
                source,
                include_hidden,
                profile_id,
            } => {
                let output = mcp::handle_nodes_list(
                    self,
                    source,
                    profile_id.as_ref().map(ProfileId::as_str),
                    *include_hidden,
                )?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::NodesList(output),
                    summary: "Node pool listed".into(),
                });
            }
            AppCommand::UpsertManualNode {
                node_id,
                display_name,
                tags,
                uri,
                yaml,
                proxy,
                expected_revision,
            } => {
                let output = self.execute_node_pool_upsert(
                    NodePoolUpsertArgs {
                        node_id: node_id.clone(),
                        display_name: display_name.clone(),
                        tags: tags.clone(),
                        uri: uri.clone(),
                        yaml: yaml.clone(),
                        proxy: proxy.as_deref().cloned(),
                        expected_revision: *expected_revision,
                    },
                    now,
                    command_context.actor == crate::domain::CommandActor::Agent,
                    "node upsert",
                )?;
                let summary = if output.count > 1 {
                    format!("Imported {} manual nodes", output.count)
                } else {
                    "Manual node saved".into()
                };
                return Ok(AppCommandResult {
                    output: AppCommandOutput::ManualNodeUpserted(Box::new(output)),
                    summary,
                });
            }
            AppCommand::SetNodeHidden {
                node_id,
                node_ref,
                hidden,
                expected_revision,
            } => {
                let output = self.execute_node_set_hidden(
                    node_id.clone(),
                    node_ref.clone(),
                    *hidden,
                    *expected_revision,
                    now,
                )?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::NodeHiddenUpdated(output),
                    summary: "Node hidden state updated".into(),
                });
            }
            AppCommand::DeleteManualNode {
                node_id,
                expected_revision,
            } => {
                let (node_id, revision, summary) =
                    self.execute_delete_manual_node(node_id, *expected_revision)?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::ManualNodeDeleted {
                        node_id,
                        revision,
                        summary: summary.clone(),
                    },
                    summary,
                });
            }
            AppCommand::CompareNodeRoutes { node_id, relays } => {
                return self.compare_node_routes(node_id, relays);
            }
            AppCommand::ProbeNodeIp {
                node_ids,
                node_refs,
                timeout_secs,
            } => {
                let output =
                    self.execute_probe_node_ip(node_ids.clone(), node_refs.clone(), *timeout_secs)?;
                return Ok(AppCommandResult {
                    output,
                    summary: "Node IP probe started".into(),
                });
            }
            AppCommand::TestNodeDelay {
                node_refs,
                url,
                timeout_ms,
            } => {
                let output =
                    self.execute_test_node_delay(node_refs.clone(), url.clone(), *timeout_ms)?;
                return Ok(AppCommandResult {
                    output,
                    summary: "Node delay test started".into(),
                });
            }
            AppCommand::ApplyWithPendingRules { .. } => {
                unreachable!("confirmation was unwrapped above")
            }
            AppCommand::ListRuleSets
            | AppCommand::SaveRuleSet { .. }
            | AppCommand::DeleteRuleSet { .. } => {
                let paths = self.profiles.paths();
                let (references, unreadable) = self.rule_set_references();
                match &command {
                    AppCommand::SaveRuleSet { rule } => {
                        crate::config::rulesets::upsert(&paths, (**rule).clone())?
                    }
                    AppCommand::DeleteRuleSet { id } => {
                        if !unreadable.is_empty() {
                            return Err(AppError::new(
                                ErrorCode::Conflict,
                                format!(
                                    "Cannot verify rule set references: {}",
                                    unreadable.join(", ")
                                ),
                            ));
                        }
                        if let Some(names) = references.get(id) {
                            return Err(AppError::new(
                                ErrorCode::Conflict,
                                format!("Rule set {id} is used by {}", names.join(", ")),
                            ));
                        }
                        crate::config::rulesets::delete(&paths, id)?;
                    }
                    _ => {}
                }
                return Ok(AppCommandResult {
                    output: AppCommandOutput::RuleSets {
                        rules: crate::config::rulesets::load(&paths)?,
                        references,
                        unreadable,
                    },
                    summary: "Rule set catalog loaded".into(),
                });
            }
            AppCommand::GetComposition { id } => {
                let recipe = self.profiles.composed_recipe(id)?;
                let profile = self
                    .profiles
                    .list()
                    .iter()
                    .find(|profile| &profile.id == id)
                    .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Profile not found"))?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::Composition {
                        id: id.clone(),
                        name: profile.name.clone(),
                        recipe: Box::new(recipe),
                    },
                    summary: "Composition loaded".into(),
                });
            }
            AppCommand::PreviewComposition { recipe } => {
                if command_context.actor != crate::domain::CommandActor::UserInterface {
                    return Err(AppError::new(
                        ErrorCode::PermissionDenied,
                        "Only the desktop app can preview unredacted YAML",
                    ));
                }
                let preview = crate::config::compose_profile_yaml(
                    recipe,
                    self.profiles.nodes(),
                    &self.profiles,
                )?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::CompositionPreview {
                        yaml: preview.yaml,
                        warnings: preview.warnings,
                    },
                    summary: "Composition preview".into(),
                });
            }
            AppCommand::ComposeProfile { id, name, recipe } => {
                if command_context.actor == crate::domain::CommandActor::Agent {
                    self.profiles
                        .validate_agent_composed_profile_write(id.as_ref(), recipe)?;
                }
                return self.execute_compose_profile(
                    id.clone(),
                    name.clone(),
                    (**recipe).clone(),
                    command_context,
                    now,
                );
            }
            AppCommand::RegenerateComposedProfile { id } => {
                let existing = self
                    .profiles
                    .list()
                    .iter()
                    .find(|profile| &profile.id == id)
                    .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Profile not found"))?;
                let recipe = self.profiles.composed_recipe(id)?;
                if command_context.actor == crate::domain::CommandActor::Agent {
                    self.profiles
                        .validate_agent_composed_profile_write(Some(id), &recipe)?;
                }
                return self.execute_compose_profile(
                    Some(id.clone()),
                    existing.name.clone(),
                    recipe,
                    command_context,
                    now,
                );
            }
            AppCommand::GetPipelineConfig { id } => {
                let output = self.execute_get_pipeline_config(id.clone(), command_context.actor)?;
                return Ok(AppCommandResult {
                    output,
                    summary: "Pipeline config loaded".into(),
                });
            }
            AppCommand::SavePipelineConfig {
                id,
                yaml,
                enabled,
                expected_revision,
            } => {
                let output = self.execute_save_pipeline_config(
                    id.clone(),
                    yaml.clone(),
                    *enabled,
                    expected_revision.clone(),
                    command_context.actor,
                    now,
                )?;
                return Ok(AppCommandResult {
                    output,
                    summary: "Pipeline config saved".into(),
                });
            }
            AppCommand::MoveProfile { id, up } => {
                self.profiles.move_profile(id, *up)?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::Profiles {
                        profiles: self.profiles.list().to_vec(),
                        selected: self.profiles.selected().cloned(),
                    },
                    summary: "Profile order saved".into(),
                });
            }
            AppCommand::ImportGeoData { .. } => {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "Geo import requires the desktop worker",
                ));
            }
            AppCommand::UpdateGeoData { kind } => {
                self.update_geo_data(*kind)?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::None,
                    summary: "Geo data updated".into(),
                });
            }
            AppCommand::CheckTailscale => unreachable!("handled by the isolated query worker"),
            AppCommand::GetCoreNetworkSettings => {
                return Ok(AppCommandResult {
                    output: AppCommandOutput::CoreNetworkSettings(
                        self.profiles.network_settings()?,
                    ),
                    summary: "Network overrides loaded".into(),
                });
            }
            AppCommand::UpdateCoreNetworkSettings { settings } => {
                self.update_core_network(settings.clone())?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::CoreNetworkSettings(
                        self.profiles.network_settings()?,
                    ),
                    summary: "Network overrides saved and applied".into(),
                });
            }
            AppCommand::GetRuntimeSettings => {
                return Ok(AppCommandResult {
                    output: AppCommandOutput::RuntimeSettings(
                        self.runtime_settings_snapshot().ok_or_else(|| {
                            self.runtime_error.clone().unwrap_or_else(|| {
                                AppError::new(ErrorCode::NotFound, "no active profile")
                            })
                        })?,
                    ),
                    summary: "Runtime settings loaded".into(),
                });
            }
            AppCommand::GetApplicationSettings => {
                return Ok(AppCommandResult {
                    output: AppCommandOutput::ApplicationSettings(Box::new(
                        self.settings_snapshot(),
                    )),
                    summary: "Application settings loaded".into(),
                });
            }
            AppCommand::GetHelperStatus => {
                return Ok(AppCommandResult {
                    output: AppCommandOutput::HelperStatus(self.helper_status()),
                    summary: "Privileged helper status loaded".into(),
                });
            }
            AppCommand::InstallHelper => {
                let status = self.install_helper()?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::HelperStatus(status),
                    summary: "Privileged helper installed".into(),
                });
            }
            AppCommand::UninstallHelper => {
                let status = self.uninstall_helper()?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::HelperStatus(status),
                    summary: "Privileged helper uninstalled".into(),
                });
            }
            AppCommand::UpdateApplicationSettings { settings } => {
                // Proxy preferences and network scenes have their own commands; general settings saves must not overwrite them.
                let previous = self.settings.get().clone();
                let mut settings = settings.clone();
                settings.system_proxy.clone_from(&previous.system_proxy);
                settings.network_scenes.clone_from(&previous.network_scenes);
                settings
                    .tailremote_targets
                    .clone_from(&previous.tailremote_targets);
                settings.tap = previous.tap.clone();
                self.persist_settings(&settings)?;
                if settings == previous
                    && settings.global_hotkey.is_some()
                    && matches!(
                        self.global_hotkey_status.state,
                        crate::domain::GlobalHotkeyState::PermissionDenied
                            | crate::domain::GlobalHotkeyState::Unsupported
                            | crate::domain::GlobalHotkeyState::Failed
                    )
                {
                    self.queue_hotkey_sync(settings.global_hotkey.as_deref());
                }
            }
            AppCommand::UpdateSystemProxySettings { settings } => {
                self.update_system_proxy_settings(settings)?;
            }
            AppCommand::UpdateNetworkScenes { scenes } => {
                let mut settings = self.settings.get().clone();
                settings.network_scenes.clone_from(scenes);
                self.settings.update(settings)?;
            }
            AppCommand::UpdateTailRemoteTargets { targets } => {
                let mut settings = self.settings.get().clone();
                settings.tailremote_targets.clone_from(targets);
                self.settings.update(settings)?;
            }
            AppCommand::ExportApplicationSettings { destination } => {
                let path = self.export_application_settings(destination)?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::ApplicationSettingsExported { path },
                    summary: "Application settings exported".into(),
                });
            }
            AppCommand::PreviewApplicationSettingsImport { source } => {
                let preview = self.preview_settings_import(source)?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::ApplicationSettingsImportPreview(preview),
                    summary: "Application settings import preview loaded".into(),
                });
            }
            AppCommand::ImportApplicationSettings { source } => {
                self.import_application_settings(source, command_context)?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::ApplicationSettings(Box::new(
                        self.settings_snapshot(),
                    )),
                    summary: "Application settings imported".into(),
                });
            }
            AppCommand::ResetApplicationSettingsScope { scope } => {
                let mut settings = self.settings_snapshot().settings;
                settings.reset_scope(*scope);
                let network = matches!(scope, crate::domain::SettingsScope::Network)
                    .then(crate::domain::CoreNetworkSettings::default);
                self.persist_imported_settings(&settings, network)?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::ApplicationSettings(Box::new(
                        self.settings_snapshot(),
                    )),
                    summary: "Application settings scope reset to defaults".into(),
                });
            }
            AppCommand::ExportDiagnostics { destination } => {
                let path = self.export_diagnostics(destination)?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::DiagnosticsExported { path },
                    summary: "Redacted diagnostics exported".into(),
                });
            }
            AppCommand::UpdateMihomo { version } => {
                let candidate =
                    updates::stage_mihomo(&self.config, version, self.local_proxy_url())?;
                let version = self.apply_mihomo_candidate(candidate, version.clone())?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::MihomoUpdated { version },
                    summary: "Mihomo update installed".into(),
                });
            }
            AppCommand::CheckUpdate { target } => {
                let status = self.version_check(*target).run()?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::UpdateChecked(status),
                    summary: "Application update status loaded".into(),
                });
            }
            AppCommand::UpdateApplication { .. } => {
                // Installs are allowed only through the reviewed asynchronous IPC path.
                return Err(AppError::new(
                    ErrorCode::PlatformFailed,
                    "application update requires a packaged Verge.app or a supported desktop installation",
                ));
            }
            AppCommand::RestartApplication => {
                self.request_restart()?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::None,
                    summary: "Application restart initiated".into(),
                });
            }
            AppCommand::QuitApplication => {
                self.log_app("info", "收到退出请求，正在清理系统状态");
                self.cancel_tun_recovery_on_exit();
                self.quit_requested = true;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::None,
                    summary: "Application quit initiated".into(),
                });
            }
            AppCommand::DismissTunFailureAlert => {
                self.dismiss_tun_failure_alert();
                return Ok(AppCommandResult {
                    output: AppCommandOutput::None,
                    summary: "TUN failure alert dismissed".into(),
                });
            }
            AppCommand::DismissStartupConfigQuarantine => {
                self.startup_config_quarantine = None;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::None,
                    summary: "Startup config quarantine notice dismissed".into(),
                });
            }
            AppCommand::ListProfiles => {
                return Ok(AppCommandResult {
                    output: AppCommandOutput::Profiles {
                        profiles: self.profiles.list().to_vec(),
                        selected: self.profiles.selected().cloned(),
                    },
                    summary: "Profiles loaded".into(),
                });
            }
            AppCommand::GetProfileYaml { id } => {
                return Ok(AppCommandResult {
                    output: AppCommandOutput::ProfileYaml {
                        id: id.clone(),
                        yaml: self.profiles.yaml(id)?,
                    },
                    summary: "Profile YAML loaded".into(),
                });
            }
            AppCommand::GetMergeConfig => {
                let raw_yaml = self.profiles.merge_yaml()?;
                let yaml = if command_context.actor == crate::domain::CommandActor::Agent {
                    let sensitive = self.sensitive_values();
                    let refs: Vec<&str> = sensitive
                        .iter()
                        .filter(|v| !v.is_empty())
                        .map(String::as_str)
                        .collect();
                    crate::config::redact_merge_yaml_str(
                        &raw_yaml,
                        &self.config.secret,
                        &refs,
                        usize::MAX,
                    )?
                } else {
                    raw_yaml
                };
                return Ok(AppCommandResult {
                    output: AppCommandOutput::MergeConfigYaml {
                        yaml,
                        enabled: Some(self.profiles.global_merge_enabled()),
                    },
                    summary: "Merge config loaded".into(),
                });
            }
            AppCommand::GetProfileMergeConfig { id } => {
                let raw_yaml = self.profiles.profile_merge_yaml(id)?;
                let yaml = if command_context.actor == crate::domain::CommandActor::Agent {
                    let sensitive = self.sensitive_values();
                    let refs: Vec<&str> = sensitive
                        .iter()
                        .filter(|v| !v.is_empty())
                        .map(String::as_str)
                        .collect();
                    crate::config::redact_merge_yaml_str(
                        &raw_yaml,
                        &self.config.secret,
                        &refs,
                        usize::MAX,
                    )?
                } else {
                    raw_yaml
                };
                return Ok(AppCommandResult {
                    output: AppCommandOutput::ProfileMergeConfigYaml {
                        id: id.clone(),
                        yaml,
                        enabled: Some(self.profiles.profile_merge_enabled(id)),
                    },
                    summary: "Profile merge config loaded".into(),
                });
            }
            AppCommand::PreviewMergeConfig { id, yaml } => {
                return Ok(AppCommandResult {
                    output: AppCommandOutput::MergedProfileYaml {
                        id: id.clone(),
                        yaml: self.profiles.preview_merge(id, yaml)?,
                    },
                    summary: "Merge draft preview generated without saving".into(),
                });
            }
            AppCommand::PreviewProfileMergeConfig { id, yaml } => {
                return Ok(AppCommandResult {
                    output: AppCommandOutput::MergedProfileYaml {
                        id: id.clone(),
                        yaml: self.profiles.preview_profile_merge(id, yaml)?,
                    },
                    summary: "Profile merge draft preview generated without saving".into(),
                });
            }
            AppCommand::PreviewMergeDiff { id, yaml } => {
                let sensitive = self.sensitive_values();
                let refs: Vec<&str> = sensitive
                    .iter()
                    .filter(|v| !v.is_empty())
                    .map(String::as_str)
                    .collect();
                let diff =
                    self.profiles
                        .preview_merge_diff(id, yaml, &self.config.secret, &refs)?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::MergePreviewDiff(diff),
                    summary: "Redacted merge draft diff generated without saving".into(),
                });
            }
            AppCommand::PreviewPinConnectionRule { request } => {
                let rule = request.build_rule()?;
                let selected = crate::application::resolve_pin_target_profile(
                    &self.profiles,
                    &request.target,
                )?;
                let previous_merge_yaml = self.profiles.profile_merge_yaml(&selected)?;
                let next_merge_yaml =
                    crate::config::upsert_pinned_rule(&previous_merge_yaml, &rule)?;
                if command_context.actor == crate::domain::CommandActor::Agent {
                    self.profiles.validate_agent_profile_merge_update(
                        &selected,
                        &next_merge_yaml,
                        "agent pin rule preview",
                    )?;
                }
                let check = crate::application::verify_profile_merge_pin_precedence(
                    &self.profiles,
                    &selected,
                    &next_merge_yaml,
                    &rule,
                )?;
                let sensitive = self.sensitive_values();
                let refs: Vec<&str> = sensitive
                    .iter()
                    .filter(|v| !v.is_empty())
                    .map(String::as_str)
                    .collect();
                let redacted_merge_yaml = crate::config::redact_merge_yaml_str(
                    &next_merge_yaml,
                    &self.config.secret,
                    &refs,
                    usize::MAX,
                )?;
                let summary = if check.script_prepended_ahead {
                    format!(
                        "Dry-run succeeded; active profile merge was not modified ({})",
                        crate::domain::SCRIPT_PRECEDENCE_NOTE
                    )
                } else {
                    "Dry-run succeeded; active profile merge was not modified".into()
                };
                return Ok(AppCommandResult {
                    output: AppCommandOutput::PinRulePreview {
                        rule,
                        next_merge_yaml: redacted_merge_yaml,
                        profile_id: Some(selected),
                    },
                    summary,
                });
            }
            AppCommand::GetMergedProfileYaml { id } => {
                return Ok(AppCommandResult {
                    output: AppCommandOutput::MergedProfileYaml {
                        id: id.clone(),
                        yaml: self.profiles.merged_yaml(id)?,
                    },
                    summary: "Merged profile YAML loaded".into(),
                });
            }
            AppCommand::GetRuntimeConfigYaml => {
                let (yaml, modified_at, secret_redacted) =
                    self.profiles.read_runtime_yaml_redacted()?;
                let path = self.profiles.runtime_config_path().display().to_string();
                let profile_id = self.profiles.selected().cloned();
                let profile_name = profile_id
                    .as_ref()
                    .and_then(|id| self.profiles.list().iter().find(|p| &p.id == id))
                    .map(|p| p.name.clone());
                let core_running = self.engine.as_ref().is_some_and(|engine| {
                    matches!(
                        engine.supervisor.state(),
                        crate::mihomo::SupervisorState::Running { .. }
                    )
                });
                return Ok(AppCommandResult {
                    output: AppCommandOutput::RuntimeConfigYaml(
                        crate::domain::RuntimeConfigSnapshot {
                            yaml,
                            path,
                            modified_at,
                            profile_id,
                            profile_name,
                            core_running,
                            secret_redacted,
                        },
                    ),
                    summary: "Runtime configuration YAML loaded".into(),
                });
            }
            AppCommand::InspectEffectiveDns => {
                let snapshot = self.profiles.inspect_effective_dns(None)?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::EffectiveDns(Box::new(snapshot)),
                    summary: "Effective DNS configuration inspected".into(),
                });
            }
            AppCommand::RevealRuntimeConfig => {
                let path = self.profiles.runtime_config_path();
                if !path.is_file() {
                    return Err(AppError::new(
                        ErrorCode::NotFound,
                        "runtime-config.yaml has not been generated yet",
                    ));
                }
                #[cfg(target_os = "macos")]
                let status = std::process::Command::new("/usr/bin/open")
                    .arg("-R")
                    .arg(&path)
                    .status()
                    .map_err(|error| AppError::new(ErrorCode::PlatformFailed, error.to_string()))?;
                #[cfg(target_os = "linux")]
                let status = std::process::Command::new("xdg-open")
                    .arg(path.parent().unwrap_or(&path))
                    .status()
                    .map_err(|error| AppError::new(ErrorCode::PlatformFailed, error.to_string()))?;
                #[cfg(target_os = "windows")]
                let status = std::process::Command::new("explorer")
                    .arg(format!("/select,{}", path.display()))
                    .status()
                    .map_err(|error| AppError::new(ErrorCode::PlatformFailed, error.to_string()))?;
                #[cfg(not(any(
                    target_os = "macos",
                    target_os = "linux",
                    target_os = "windows"
                )))]
                return Err(AppError::new(
                    ErrorCode::PlatformFailed,
                    "revealing files is not supported on this platform",
                ));
                if !status.success() {
                    return Err(AppError::new(
                        ErrorCode::PlatformFailed,
                        "could not reveal runtime configuration in Finder",
                    ));
                }
                return Ok(AppCommandResult {
                    output: AppCommandOutput::None,
                    summary: "Runtime configuration revealed in Finder".into(),
                });
            }
            AppCommand::AuditRuntimeConfig => {
                let audit = self
                    .profiles
                    .runtime_bytes()
                    .ok()
                    .and_then(|bytes| serde_yaml::from_slice::<serde_yaml::Value>(&bytes).ok())
                    .map(|yaml| {
                        let (severity, detail) = crate::optimization::audit_runtime_yaml(
                            &yaml,
                            self.proxy_session.target.is_some(),
                        );
                        crate::domain::RuntimeConfigAudit {
                            severity: format!("{severity:?}").to_ascii_lowercase(),
                            detail,
                        }
                    });
                return Ok(AppCommandResult {
                    output: AppCommandOutput::RuntimeConfigAudit(audit),
                    summary: "Runtime configuration audit completed".into(),
                });
            }
            AppCommand::GetRecentLogs { level, limit } => {
                let logs = self.recent_logs(None, level.as_deref(), *limit)?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::RecentLogs(logs),
                    summary: "Recent logs loaded".into(),
                });
            }
            AppCommand::GetNetworkTestCache => {
                return Ok(AppCommandResult {
                    output: AppCommandOutput::NetworkTestCache(
                        self.network_test_cache.clone().map(Box::new),
                    ),
                    summary: "Network test cache loaded".into(),
                });
            }
            AppCommand::SaveNetworkTestCache { snapshot } => {
                self.network_test_cache = Some((**snapshot).clone());
                return Ok(AppCommandResult {
                    output: AppCommandOutput::NetworkTestCache(Some(snapshot.clone())),
                    summary: "Network test cache saved".into(),
                });
            }
            AppCommand::GetMcpSnapshot => {
                return Ok(AppCommandResult {
                    output: AppCommandOutput::McpSnapshot(self.mcp.snapshot()),
                    summary: "MCP snapshot loaded".into(),
                });
            }
            AppCommand::UpdateMcpSettings { settings } => {
                let snapshot = self.mcp.update_settings(settings.clone())?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::McpSnapshot(snapshot),
                    summary: "MCP settings updated".into(),
                });
            }
            AppCommand::RotateMcpStaticToken => {
                let snapshot = self.mcp.rotate_static_token()?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::McpSnapshot(snapshot),
                    summary: "MCP static Bearer token rotated".into(),
                });
            }
            AppCommand::RevokeMcpClient { client_id } => {
                let snapshot = self.mcp.revoke_client(client_id)?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::McpSnapshot(snapshot),
                    summary: "MCP OAuth client revoked".into(),
                });
            }
            AppCommand::ClearMcpAuditLog => {
                let snapshot = self.mcp.clear_audit_log();
                return Ok(AppCommandResult {
                    output: AppCommandOutput::McpSnapshot(snapshot),
                    summary: "MCP recent activity cleared".into(),
                });
            }
            AppCommand::ResolveMcpAuthRequest {
                request_id,
                approved,
                grant_write,
            } => {
                let snapshot =
                    self.mcp
                        .resolve_auth_request(request_id, *approved, *grant_write)?;
                return Ok(AppCommandResult {
                    output: AppCommandOutput::McpSnapshot(snapshot),
                    summary: if *approved {
                        "MCP OAuth request approved".into()
                    } else {
                        "MCP OAuth request denied".into()
                    },
                });
            }
            AppCommand::ImportProfile {
                id,
                name,
                yaml,
                source,
                update_policy,
            } => {
                let profile = Profile::new(
                    id.clone(),
                    name,
                    source.clone(),
                    update_policy.clone(),
                    now,
                    None,
                )?;
                self.profiles.import(profile, yaml)?;
            }
            AppCommand::ImportRemoteProfile {
                id,
                name,
                url,
                update_policy,
                user_agent,
            } => {
                let fetched = self.profile_fetcher.fetch(url, user_agent.as_deref())?;
                let mut profile = Profile::new(
                    id.clone(),
                    name,
                    crate::domain::ProfileSource::Remote { url: url.clone() },
                    update_policy.clone(),
                    now,
                    user_agent.clone(),
                )?;
                profile.subscription = fetched.subscription;
                self.profiles.import(profile, &fetched.yaml)?;
            }
            AppCommand::DeleteProfile { id } if self.profiles.selected() != Some(id) => {
                self.profiles.delete(id)?;
                if self
                    .last_pinned_rule
                    .as_ref()
                    .is_some_and(|undo| &undo.profile_id == id)
                {
                    self.last_pinned_rule = None;
                }
            }
            AppCommand::DeleteProfile { .. } => {
                return Err(AppError::new(
                    ErrorCode::Conflict,
                    "select another profile before deleting the active profile",
                ));
            }
            AppCommand::SetProfileUpdatePolicy { id, update_policy } => {
                self.profiles
                    .set_update_policy(id, update_policy.clone(), now)?;
            }
            AppCommand::SelectProfile { id } if self.engine.is_none() => {
                self.select_and_start(id, None)?;
            }
            AppCommand::UpdateProfileYaml { id, yaml } if self.engine.is_none() => {
                self.validate_offline_yaml(id, yaml)?;
                self.profiles.replace_yaml(id, yaml, now)?;
            }
            AppCommand::UpdateMergeConfig { yaml } if self.engine.is_none() => {
                let previous = self.profiles.merge_yaml()?;
                self.profiles.set_merge_yaml(yaml)?;
                if let Err(error) = self.validate_profiles_offline() {
                    self.profiles.set_merge_yaml(&previous)?;
                    return Err(error);
                }
            }
            AppCommand::SetMergeEnabled { enabled } => {
                self.apply_merge_change(MergeTarget::Global, MergeChange::Enabled(*enabled), now)?;
                let mut summary = if *enabled {
                    "Global merge enabled".to_owned()
                } else {
                    "Global merge disabled".to_owned()
                };
                if let Err(error) = self.synchronize_owned_proxy() {
                    self.log_app(
                        "error",
                        format!("切换全局覆写开关后同步系统代理失败: {}", error.message),
                    );
                    summary = format!("{summary} (system proxy sync failed: {})", error.message);
                }
                self.refresh_sensitive_values();
                return Ok(AppCommandResult {
                    output: AppCommandOutput::None,
                    summary,
                });
            }
            AppCommand::SetProfileMergeEnabled { id, enabled } => {
                self.apply_merge_change(
                    MergeTarget::Profile(id),
                    MergeChange::Enabled(*enabled),
                    now,
                )?;
                let mut summary = if *enabled {
                    "Profile merge enabled".to_owned()
                } else {
                    "Profile merge disabled".to_owned()
                };
                if self.profiles.selected() == Some(id)
                    && let Err(error) = self.synchronize_owned_proxy()
                {
                    self.log_app(
                        "error",
                        format!("切换配置覆写开关后同步系统代理失败: {}", error.message),
                    );
                    summary = format!("{summary} (system proxy sync failed: {})", error.message);
                }
                self.refresh_sensitive_values();
                return Ok(AppCommandResult {
                    output: AppCommandOutput::None,
                    summary,
                });
            }
            AppCommand::UpdateProfileMergeConfig { id, yaml } => {
                if command_context.actor == crate::domain::CommandActor::Agent {
                    self.profiles.validate_agent_profile_merge_update(
                        id,
                        yaml,
                        "agent profile merge write",
                    )?;
                }
                let keep_override = self.profiles.profile_merge_enabled_override(id);
                self.apply_merge_change(
                    MergeTarget::Profile(id),
                    MergeChange::Yaml(yaml, keep_override),
                    now,
                )?;
                if self
                    .last_pinned_rule
                    .as_ref()
                    .is_some_and(|undo| &undo.profile_id == id)
                {
                    self.last_pinned_rule = None;
                }
                let summary = if self.profiles.selected() == Some(id)
                    && let Err(error) = self.synchronize_owned_proxy()
                {
                    self.log_app(
                        "error",
                        format!("保存配置覆写后同步系统代理失败: {}", error.message),
                    );
                    format!(
                        "Profile merge config saved (system proxy sync failed: {})",
                        error.message
                    )
                } else {
                    "Profile merge config saved".to_owned()
                };
                self.refresh_sensitive_values();
                return Ok(AppCommandResult {
                    output: AppCommandOutput::None,
                    summary,
                });
            }
            AppCommand::PinConnectionRule { request } => {
                let rule = request.build_rule()?;
                let selected = crate::application::resolve_pin_target_profile(
                    &self.profiles,
                    &request.target,
                )?;
                let previous_profile_merge_yaml = self.profiles.profile_merge_yaml(&selected)?;
                let next_profile_merge_yaml =
                    crate::config::upsert_pinned_rule(&previous_profile_merge_yaml, &rule)?;
                if command_context.actor == crate::domain::CommandActor::Agent {
                    self.profiles.validate_agent_profile_merge_update(
                        &selected,
                        &next_profile_merge_yaml,
                        "agent pin rule",
                    )?;
                }
                let check = crate::application::verify_profile_merge_pin_precedence(
                    &self.profiles,
                    &selected,
                    &next_profile_merge_yaml,
                    &rule,
                )?;
                let previous_merge_enabled_override =
                    self.profiles.profile_merge_enabled_override(&selected);
                let was_pipeline_enabled = self.profiles.profile_merge_enabled(&selected);
                // v0.2.0 invariant: pinning a rule writes `verge-pinned-routes` and NEVER
                // auto-enables a profile pipeline that was effectively disabled (whether
                // explicitly `Some(false)` or implicitly `None` with an empty pipeline).
                let next_merge_enabled_override = match previous_merge_enabled_override {
                    Some(flag) => Some(flag),
                    None if !was_pipeline_enabled => Some(false),
                    None => None,
                };
                self.apply_merge_change(
                    MergeTarget::Profile(&selected),
                    MergeChange::Yaml(&next_profile_merge_yaml, next_merge_enabled_override),
                    now,
                )?;
                let pipeline_enabled = self.profiles.profile_merge_enabled(&selected);
                if command_context.actor == crate::domain::CommandActor::Agent {
                    // Agent pins use their own MCP undo stack and must invalidate any stale UI
                    // undo slot targeting the same profile so GUI Undo can never revert a newer
                    // agent-applied rule by mistake.
                    if self
                        .last_pinned_rule
                        .as_ref()
                        .is_some_and(|undo| undo.profile_id == selected)
                    {
                        self.last_pinned_rule = None;
                    }
                } else {
                    self.last_pinned_rule = Some(PinnedRuleUndo {
                        profile_id: selected.clone(),
                        previous_profile_merge_yaml,
                        previous_merge_enabled_override,
                        applied_profile_merge_yaml: next_profile_merge_yaml,
                        applied_merge_enabled: pipeline_enabled,
                        rule: rule.clone(),
                    });
                }
                let mut summary = if check.script_prepended_ahead {
                    format!(
                        "Pinned connection rule to active profile pipeline ({})",
                        crate::domain::SCRIPT_PRECEDENCE_NOTE
                    )
                } else {
                    "Pinned connection rule to active profile pipeline".to_owned()
                };
                if !pipeline_enabled {
                    summary.push_str(
                        " (Note: this profile's pipeline is currently disabled; the rule was saved to verge-pinned-routes and will take effect once the pipeline is enabled.)",
                    );
                }
                if changes_runtime && let Err(error) = self.synchronize_owned_proxy() {
                    self.log_app(
                        "error",
                        format!("固定分流规则后同步系统代理失败: {}", error.message),
                    );
                    summary = format!("{summary} (system proxy sync failed: {})", error.message);
                }
                self.refresh_sensitive_values();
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
                let undo = self.last_pinned_rule.clone().ok_or_else(|| {
                    AppError::new(ErrorCode::Conflict, "No pinned rule available to undo")
                })?;
                if self.profiles.selected() != Some(&undo.profile_id) {
                    self.last_pinned_rule = None;
                    return Err(AppError::new(
                        ErrorCode::Conflict,
                        format!(
                            "Active profile changed after pinning '{}'; cannot undo safely",
                            undo.rule
                        ),
                    ));
                }
                let current_merge_yaml = self
                    .profiles
                    .profile_merge_yaml(&undo.profile_id)
                    .map_err(|_| {
                        self.last_pinned_rule = None;
                        AppError::new(
                            ErrorCode::Conflict,
                            format!(
                                "Profile changed after pinning '{}'; cannot undo safely",
                                undo.rule
                            ),
                        )
                    })?;
                if current_merge_yaml != undo.applied_profile_merge_yaml
                    || self.profiles.profile_merge_enabled(&undo.profile_id)
                        != undo.applied_merge_enabled
                {
                    self.last_pinned_rule = None;
                    return Err(AppError::new(
                        ErrorCode::Conflict,
                        format!(
                            "Profile merge configuration changed after pinning '{}'; cannot undo safely",
                            undo.rule
                        ),
                    ));
                }
                self.apply_merge_change(
                    MergeTarget::Profile(&undo.profile_id),
                    MergeChange::Yaml(
                        &undo.previous_profile_merge_yaml,
                        undo.previous_merge_enabled_override,
                    ),
                    now,
                )?;
                self.last_pinned_rule = None;
                let summary = if changes_runtime && let Err(error) = self.synchronize_owned_proxy()
                {
                    self.log_app(
                        "error",
                        format!("撤销固定分流规则后同步系统代理失败: {}", error.message),
                    );
                    format!(
                        "Undid last pinned rule (system proxy sync failed: {})",
                        error.message
                    )
                } else {
                    "Undid last pinned rule".to_owned()
                };
                self.refresh_sensitive_values();
                return Ok(AppCommandResult {
                    output: AppCommandOutput::None,
                    summary,
                });
            }
            AppCommand::UpdateRemoteProfile { id } if self.engine.is_none() => {
                let profile = self
                    .profiles
                    .list()
                    .iter()
                    .find(|p| &p.id == id)
                    .ok_or_else(|| AppError::new(ErrorCode::NotFound, "Profile not found"))?;
                let crate::domain::ProfileSource::Remote { url } = &profile.source else {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        "Not a subscription profile",
                    ));
                };
                let fetched = self
                    .profile_fetcher
                    .fetch(url, profile.user_agent.as_deref())?;
                self.validate_offline_yaml(id, &fetched.yaml)?;
                self.profiles.replace_yaml_with_snapshot(
                    id,
                    &fetched.yaml,
                    now,
                    Some(fetched.subscription),
                )?;
            }
            AppCommand::UpdateRemoteProfile { id } => {
                let previous_selections = if changes_runtime {
                    self.snapshot_select_group_selections()
                } else {
                    Default::default()
                };
                {
                    let engine = self.engine.as_mut().expect("engine was checked above");
                    let mut core =
                        SupervisorControl::new(&mut engine.supervisor, Duration::from_secs(5));
                    let credentials = RuntimeCredentials {
                        controller: self.config.controller,
                        secret: self.config.secret.clone(),
                    };
                    ProfileUpdateCoordinator::new(
                        &mut self.profiles,
                        &mut core,
                        &mut self.update_scheduler,
                        &mut self.profile_fetcher,
                        Some(credentials),
                    )
                    .update_manual(id, now)
                    .map_err(|error| error.cause)?;
                }
                if changes_runtime {
                    self.apply_subscription_refresh_reselections(id, &previous_selections);
                }
            }
            AppCommand::SelectProfile { .. }
            | AppCommand::UpdateProfileYaml { .. }
            | AppCommand::UpdateMergeConfig { .. } => {
                let engine = self.engine.as_mut().expect("engine was checked above");
                let mut core =
                    SupervisorControl::new(&mut engine.supervisor, Duration::from_secs(5));
                let credentials = RuntimeCredentials {
                    controller: self.config.controller,
                    secret: self.config.secret.clone(),
                };
                ProfileCommandHandler::new(&mut self.profiles, &mut core, Some(credentials))
                    .execute(command, now)
                    .map_err(|error| error.cause)?;
            }
        }
        if changes_runtime {
            self.synchronize_owned_proxy()?;
        }
        self.refresh_sensitive_values();
        Ok(AppCommandResult {
            output: AppCommandOutput::None,
            summary: "Profile command completed".into(),
        })
    }

    fn apply_merge_change(
        &mut self,
        target: MergeTarget<'_>,
        change: MergeChange<'_>,
        now: i64,
    ) -> Result<(), AppError> {
        use crate::application::RuntimeControl as _;
        self.ensure_tun_recovery_idle()?;
        let Some(engine) = self.engine.as_mut() else {
            let rollback = target
                .write(&mut self.profiles, change)
                .map_err(|error| error.cause)?;
            let validation = match target {
                MergeTarget::Global => self.validate_profiles_offline(),
                MergeTarget::Profile(id) => {
                    self.validate_offline_yaml(id, &self.profiles.yaml(id)?)
                }
            };
            return validation.map_err(|cause| rollback.restore(&mut self.profiles, cause).cause);
        };
        let live_mode = engine.runtime.mode().ok();
        let live_tun = engine
            .runtime
            .network_settings()
            .ok()
            .map(|s| s.tun_enabled);
        if let Some(tun_enabled) = live_tun {
            self.profiles.preserve_runtime_tun(tun_enabled);
        }
        let mut core = SupervisorControl::new(&mut engine.supervisor, Duration::from_secs(5));
        let credentials = RuntimeCredentials {
            controller: self.config.controller,
            secret: self.config.secret.clone(),
        };
        ConfigCommandHandler::with_runtime_credentials(&mut self.profiles, &mut core, credentials)
            .apply_merge_change(target, change, now)
            .map_err(|error| error.cause)?;
        if let Some(mode) = live_mode
            && engine.runtime.mode().ok() != Some(mode)
            && let Err(error) = engine.runtime.set_mode(mode)
        {
            self.log_app(
                "warning",
                format!("规则重载后恢复运行模式失败: {}", error.message),
            );
        }
        Ok(())
    }

    pub(super) fn execute_mcp_merge_write(
        &mut self,
        yaml: &str,
        enabled_override: Option<bool>,
    ) -> Result<AppCommandResult, AppError> {
        self.execute_mcp_merge_change(MergeTarget::Global, MergeChange::Yaml(yaml, enabled_override))
    }

    pub(super) fn execute_mcp_merge_enabled(
        &mut self,
        enabled: bool,
    ) -> Result<AppCommandResult, AppError> {
        self.execute_mcp_merge_change(MergeTarget::Global, MergeChange::Enabled(enabled))
    }

    pub(super) fn execute_mcp_profile_merge_write(
        &mut self,
        id: &ProfileId,
        yaml: &str,
        enabled_override: Option<bool>,
    ) -> Result<AppCommandResult, AppError> {
        self.execute_mcp_merge_change(
            MergeTarget::Profile(id),
            MergeChange::Yaml(yaml, enabled_override),
        )
    }

    pub(super) fn execute_mcp_profile_merge_enabled(
        &mut self,
        id: &ProfileId,
        enabled: bool,
    ) -> Result<AppCommandResult, AppError> {
        self.execute_mcp_merge_change(MergeTarget::Profile(id), MergeChange::Enabled(enabled))
    }

    fn execute_mcp_merge_change(
        &mut self,
        target: MergeTarget<'_>,
        change: MergeChange<'_>,
    ) -> Result<AppCommandResult, AppError> {
        let command = match (target, &change) {
            (MergeTarget::Global, MergeChange::Yaml(yaml, _)) => AppCommand::UpdateMergeConfig {
                yaml: (*yaml).to_owned(),
            },
            (MergeTarget::Global, MergeChange::Enabled(enabled)) => {
                AppCommand::SetMergeEnabled { enabled: *enabled }
            }
            (MergeTarget::Profile(id), MergeChange::Yaml(yaml, _)) => {
                AppCommand::UpdateProfileMergeConfig {
                    id: id.clone(),
                    yaml: (*yaml).to_owned(),
                }
            }
            (MergeTarget::Profile(id), MergeChange::Enabled(enabled)) => {
                AppCommand::SetProfileMergeEnabled {
                    id: id.clone(),
                    enabled: *enabled,
                }
            }
        };
        self.check_dev_request(&UiRequest::Profile(command))?;
        if self.optimization.verifying() {
            return Err(crate::optimization::error("optimization.verifying"));
        }
        self.optimization.invalidate();
        let now = unix_timestamp()?;
        self.apply_merge_change(target, change, now)?;
        let (summary, label, sync_proxy) = match target {
            MergeTarget::Global => ("Global merge config saved", "全局覆写", true),
            MergeTarget::Profile(id) => {
                if self
                    .last_pinned_rule
                    .as_ref()
                    .is_some_and(|undo| &undo.profile_id == id)
                {
                    self.last_pinned_rule = None;
                }
                (
                    "Profile merge config saved",
                    "配置覆写",
                    self.profiles.selected() == Some(id),
                )
            }
        };
        let mut summary = summary.to_owned();
        if sync_proxy && let Err(error) = self.synchronize_owned_proxy() {
            self.log_app(
                "error",
                format!("保存{label}后同步系统代理失败: {}", error.message),
            );
            summary = format!("{summary} (system proxy sync failed: {})", error.message);
        }
        self.refresh_sensitive_values();
        Ok(AppCommandResult {
            output: AppCommandOutput::None,
            summary,
        })
    }

    fn update_core_network(
        &mut self,
        settings: crate::domain::CoreNetworkSettings,
    ) -> Result<(), AppError> {
        self.update_network_with_candidate(settings, None)
    }

    fn update_network_with_candidate(
        &mut self,
        settings: crate::domain::CoreNetworkSettings,
        validated: Option<crate::config::CandidateConfig>,
    ) -> Result<(), AppError> {
        settings.validate()?;
        let lang = crate::i18n::Lang::from_code(&self.settings.get().language);
        self.ensure_tun_recovery_idle()?;
        let Some(engine) = &mut self.engine else {
            // If a profile is already selected (e.g. initial startup failed due to a
            // proxy port conflict), changing the port in Settings → Network should
            // verify the new port and start the core immediately, rolling back on failure.
            if self.profiles.selected().is_some()
                && self
                    .runtime_error
                    .as_ref()
                    .is_some_and(|err| err.code == ErrorCode::Conflict)
            {
                crate::mihomo::check_proxy_port_available(
                    std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
                    settings.mixed_port,
                    lang,
                )?;
                if settings.external_controller.enabled {
                    let address: SocketAddr = settings
                        .external_controller
                        .address
                        .parse()
                        .expect("validated controller address");
                    std::net::TcpListener::bind(address).map_err(|_| {
                        AppError::new(
                            ErrorCode::Conflict,
                            format!("监听地址 {address} 不可用，请选择其他端口"),
                        )
                    })?;
                }
                let previous = self.profiles.network_override();
                self.profiles.set_network_override(Some(settings))?;
                if let Err(error) = self.start_selected_with_candidate(validated) {
                    let _ = self.profiles.set_network_override(previous);
                    return Err(error);
                }
                self.refresh_pac_script();
                self.refresh_sensitive_values();
                return Ok(());
            }
            // Persist even without a subscription; the next start uses the same overrides.
            return self.profiles.set_network_override(Some(settings));
        };
        use crate::application::RuntimeControl as _;
        let current = engine.runtime.network_settings()?;
        self.profiles.preserve_runtime_tun(current.tun_enabled);
        let selected = self.profiles.selected().cloned();
        let ports = selected
            .as_ref()
            .and_then(|id| self.profiles.listener_settings(id, true).ok());
        let loopback = |port| crate::domain::ProxyEndpoint::new("127.0.0.1", port).ok();
        let mut old_http = ports
            .as_ref()
            .and_then(|ports| ports.http())
            .and_then(loopback);
        let mut old_socks = ports
            .as_ref()
            .and_then(|ports| ports.socks())
            .and_then(loopback);
        let proxy_host = self.settings.get().system_proxy.host.clone();
        if let Some(crate::domain::SystemProxyTarget::Manual { endpoint, .. }) =
            &self.proxy_session.target
        {
            old_http = Some(endpoint.clone());
            old_socks = Some(endpoint.clone());
        }
        let services = self.system_proxy.managed_services().to_vec();
        let mut proxy = MacSystemProxy::system_with_helper(
            self.config.recovery_path.clone(),
            self.config.helper_socket.clone(),
        )
        .with_log_sender(self.proxy_log_tx.clone());
        if self.config.channel.is_dev() {
            proxy.set_read_only();
        }
        let mut core = SupervisorControl::new(&mut engine.supervisor, Duration::from_secs(5));
        let credentials = RuntimeCredentials {
            controller: self.config.controller,
            secret: self.config.secret.clone(),
        };
        crate::application::ConfigCommandHandler::with_runtime_credentials(
            &mut self.profiles,
            &mut core,
            credentials,
        )
        .update_network_settings_with_lang(settings, lang, |profiles| {
            if self.config.channel.is_dev() {
                return Ok(());
            }
            if let (Some(id), Some(old)) = (&selected, &old_http) {
                let port = profiles
                    .listener_settings(id, true)?
                    .http()
                    .ok_or_else(|| {
                        AppError::new(
                            ErrorCode::ValidationFailed,
                            "Missing HTTP proxy port after reload",
                        )
                    })?;
                let new = crate::domain::ProxyEndpoint::new(proxy_host.clone(), port)?;
                if &new != old || old_socks.as_ref().is_some_and(|s| s != &new) {
                    proxy.remap_endpoints(&services, old, old_socks.as_ref(), &new)?;
                }
            }
            Ok(())
        })?;
        if let Some(crate::domain::SystemProxyTarget::Manual { endpoint, .. }) =
            &mut self.proxy_session.target
        {
            endpoint.port = self.profiles.network_settings()?.mixed_port;
            self.proxy_session.sync_recovery_watcher();
        }
        self.refresh_pac_script();
        self.refresh_sensitive_values();
        Ok(())
    }

    /// 诊断导出的文本脱敏:controller secret、订阅地址、用户目录、认证头。
    /// 在写入 JSON 之前作用于各自由文本字段,保持结构与既有脱敏规则不变。
    fn redact_text(&self, text: &str) -> String {
        let mut sensitive = self
            .profiles
            .list()
            .iter()
            .filter_map(|profile| match &profile.source {
                crate::domain::ProfileSource::Remote { url } if !url.is_empty() => {
                    Some(url.as_str())
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        if let Some(settings) = self.profiles.network_override_ref()
            && !settings.external_controller.secret.is_empty()
        {
            sensitive.push(settings.external_controller.secret.as_str());
        }
        let home = env::var("HOME").or_else(|_| env::var("USERPROFILE")).ok();
        if let Some(home) = home.as_deref().filter(|value| !value.is_empty()) {
            sensitive.push(home);
        }
        sensitive.sort_by_key(|value| std::cmp::Reverse(value.len()));
        sensitive.dedup();
        crate::application::redact_sensitive_text(text, &self.config.secret, &sensitive)
            .into_owned()
    }

    fn helper_status(&self) -> crate::domain::HelperStatus {
        tun::helper_status_for_config(&self.config)
    }

    /// 安装/修复/升级特权 helper：已就绪且无需升级时直接返回；非打包运行给可读错误。
    /// 安装本身即“清残留 + 重装”，覆盖 NotInstalled、Incompatible 修复与旧版本显式升级。
    /// 提权前不停止现有代理或 TUN，确保用户拒绝授权时原有代理/TUN 完好保留。
    fn install_helper(&mut self) -> Result<crate::domain::HelperStatus, AppError> {
        if let status @ crate::domain::HelperStatus::Ready {
            protocol_version,
            upgrade_available: false,
            ..
        } = self.helper_status()
            && protocol_version == verge_helper_protocol::PROTOCOL_VERSION
        {
            return Ok(status);
        }
        let resources = platform_bundled_resources().ok_or_else(|| {
            AppError::new(
                ErrorCode::PlatformFailed,
                if cfg!(target_os = "macos") {
                    "helper installation requires a packaged Verge.app; run apps/verge/scripts/build-macos-app.sh first"
                } else if cfg!(windows) {
                    "helper installation requires a packaged Verge Windows release with helper\\verge-helper.exe"
                } else {
                    "helper installation requires a packaged Verge Linux release with helper/verge-helper"
                },
            )
        })?;
        let bundle = discover_bundled_helper(&resources)?;
        let mut installer =
            MacHelperInstaller::new(ProcessRunner, HelperInstallLayout::system(), current_uid())?;
        #[cfg(windows)]
        {
            let manifest = SidecarManifest::load(&self.config.manifest)?;
            let target = manifest.target(sidecar_target()?)?;
            installer.set_windows_core_target(
                self.config.binary.clone(),
                target.executable_sha256.clone(),
                self.config.data_dir.clone(),
            );
        }
        let session = self.tun_context_for_helper_change();
        // The installer also probes readiness after replacing the service. Its
        // failure can mean the old lease has already been disconnected.
        let result = installer
            .install(&bundle)
            .and_then(|()| self.installed_helper_status());
        self.finish_helper_upgrade(session, result)
    }

    fn installed_helper_status(&self) -> Result<crate::domain::HelperStatus, AppError> {
        use crate::domain::HelperStatus;
        match self.helper_status() {
            status @ HelperStatus::Ready {
                upgrade_available: false,
                ..
            } => Ok(status),
            HelperStatus::Ready {
                helper_version,
                bundled_version,
                upgrade_available: true,
                ..
            } => Err(AppError::new(
                ErrorCode::PlatformFailed,
                format!(
                    "helper upgraded but still reports version {} (expected {})",
                    helper_version.as_deref().unwrap_or("unknown"),
                    bundled_version
                        .as_deref()
                        .unwrap_or(crate::platform::BUNDLED_HELPER_VERSION),
                ),
            )),
            HelperStatus::Incompatible { message, .. } => Err(AppError::new(
                ErrorCode::PlatformFailed,
                format!("helper installed but incompatible: {message}"),
            )),
            HelperStatus::NotInstalled => Err(AppError::new(
                ErrorCode::PlatformFailed,
                "helper installed but did not become ready",
            )),
        }
    }

    /// 卸载前安全停用 TUN，提权取消或卸载失败时按原会话恢复。
    fn uninstall_helper(&mut self) -> Result<crate::domain::HelperStatus, AppError> {
        let mut installer =
            MacHelperInstaller::new(ProcessRunner, HelperInstallLayout::system(), current_uid())?;
        let session = self.tun_context_for_helper_change();
        if let Some(session) = &session {
            self.stop_tun_for_helper_change(session, None)?;
        }
        self.finish_helper_uninstall(session, installer.uninstall())?;
        Ok(self.helper_status())
    }

    fn current_portable_automation(&self) -> crate::config::PortableAutomation {
        let policy = self.optimization.automation_policy();
        crate::config::PortableAutomation {
            observe_enabled: policy.observe_enabled,
            active_probes_enabled: policy.active_probes_enabled,
            failover_policy: policy.failover_policy,
            network_scenes: self.settings.get().network_scenes.clone(),
        }
    }

    /// 导出明文设置文件(TransferFile v3,不含任何 Keychain 密钥或订阅凭据)。
    fn export_application_settings(&self, destination: &str) -> Result<String, AppError> {
        let destination = PathBuf::from(destination);
        if destination.as_os_str().is_empty() || !destination.is_absolute() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "settings export destination must be an absolute path",
            ));
        }
        let automation = self.current_portable_automation();
        let bytes = crate::config::export_portable_settings(
            self.settings.get(),
            &self.profiles.network_settings()?,
            &self.network_test_sites,
            &self.ip_provider_settings,
            &automation,
        )?;
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| AppError::new(ErrorCode::StorageFailed, error.to_string()))?;
        }
        fs::write(&destination, bytes)
            .map_err(|error| AppError::new(ErrorCode::StorageFailed, error.to_string()))?;
        Ok(destination.display().to_string())
    }

    fn read_settings_import(&self, source: &str) -> Result<Vec<u8>, AppError> {
        let source = PathBuf::from(source);
        if source.as_os_str().is_empty() || !source.is_absolute() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "settings import source must be an absolute path",
            ));
        }
        fs::read(&source)
            .map_err(|error| AppError::new(ErrorCode::StorageFailed, error.to_string()))
    }

    /// 导入前预览:解析校验 TransferFile v3,并给出与当前设置的逐字段差异。
    fn preview_settings_import(
        &mut self,
        source: &str,
    ) -> Result<crate::domain::SettingsImportPreview, AppError> {
        let bytes = self.read_settings_import(source)?;
        let automation = self.current_portable_automation();
        crate::config::portable_settings_preview(
            &self.settings_snapshot().settings,
            &self.profiles.network_settings()?,
            &self.network_test_sites,
            &self.ip_provider_settings,
            &automation,
            &bytes,
        )
    }

    /// 应用 TransferFile v3 导入:重新解析校验,再原子持久化 settings/network/test_sites/ip_providers/automation。
    fn import_application_settings(
        &mut self,
        source: &str,
        command_context: crate::domain::CommandContext,
    ) -> Result<crate::domain::ApplicationSettings, AppError> {
        let bytes = self.read_settings_import(source)?;
        let bundle = crate::config::parse_portable_settings(&bytes)?;
        self.apply_settings_bundle(bundle, command_context, None)
    }

    fn apply_settings_bundle(
        &mut self,
        bundle: crate::config::PortableSettingsBundle,
        command_context: crate::domain::CommandContext,
        validated: Option<crate::config::CandidateConfig>,
    ) -> Result<ApplicationSettings, AppError> {
        let previous_settings = self.settings_snapshot().settings;
        let mut settings = bundle.settings;
        settings.launch_in_tray = settings.launch_at_login && previous_settings.launch_in_tray;
        settings.restore_tun_on_startup = self.settings.get().restore_tun_on_startup;
        let effective_scenes = if bundle.automation.network_scenes != settings.network_scenes
            && !bundle.automation.network_scenes.is_empty()
        {
            bundle.automation.network_scenes.clone()
        } else {
            settings.network_scenes.clone()
        };
        settings.network_scenes.clone_from(&effective_scenes);
        if effective_scenes != self.settings.get().network_scenes
            && effective_scenes
                .iter()
                .any(|rule| rule.action.system_proxy.is_some())
        {
            crate::application::CommandPolicy
                .authorize(command_context, crate::domain::CommandRisk::PrivilegedWrite)?;
        }
        let current = self.profiles.network_settings()?;
        let previous_override = self.profiles.network_override();
        let previous_sites = self.network_test_sites.clone();
        let previous_providers = self.ip_provider_settings.clone();
        let previous_policy = self.optimization.automation_policy();

        self.persist_settings_with_network(
            &settings,
            Some(bundle.network.apply_to(&current)),
            validated,
        )?;

        let paths = self.config.paths();
        let mut apply_rest = || -> Result<(), AppError> {
            crate::config::network_test::save_custom_sites_to(
                &paths.network_test_sites_file(),
                &bundle.test_sites,
            )?;
            self.network_test_sites.clone_from(&bundle.test_sites);

            crate::config::network_test::save_ip_provider_settings_to(
                &paths.ip_provider_file(),
                &bundle.ip_providers,
            )?;
            self.ip_provider_settings = bundle.ip_providers.clone();

            self.optimization
                .set_automation_policy(crate::optimization::AutomationPolicyFile {
                    version: 1,
                    observe_enabled: bundle.automation.observe_enabled,
                    active_probes_enabled: bundle.automation.active_probes_enabled,
                    failover_policy: bundle.automation.failover_policy.clone(),
                    network_scenes: effective_scenes.clone(),
                })?;
            Ok(())
        };

        if let Err(error) = apply_rest() {
            let _ = crate::config::network_test::save_custom_sites_to(
                &paths.network_test_sites_file(),
                &previous_sites,
            );
            self.network_test_sites = previous_sites;
            let _ = crate::config::network_test::save_ip_provider_settings_to(
                &paths.ip_provider_file(),
                &previous_providers,
            );
            self.ip_provider_settings = previous_providers;
            let _ = self.optimization.set_automation_policy(previous_policy);
            let _ = self.persist_settings(&previous_settings);
            let _ = self
                .update_core_network(current)
                .and_then(|()| self.profiles.set_network_override(previous_override));
            return Err(error);
        }

        Ok(settings)
    }

    fn persist_imported_settings(
        &mut self,
        settings: &ApplicationSettings,
        network: Option<crate::domain::CoreNetworkSettings>,
    ) -> Result<(), AppError> {
        self.persist_settings_with_network(settings, network, None)
    }

    fn persist_settings_with_network(
        &mut self,
        settings: &ApplicationSettings,
        network: Option<crate::domain::CoreNetworkSettings>,
        validated: Option<crate::config::CandidateConfig>,
    ) -> Result<(), AppError> {
        settings.validate()?;
        let Some(network) = network else {
            return self.persist_settings(settings);
        };
        network.validate()?;
        let previous_override = self.profiles.network_override();
        let previous = self.profiles.network_settings()?;
        self.update_network_with_candidate(network, validated)?;
        if let Err(mut error) = self.persist_settings(settings) {
            if let Err(restore) = self
                .update_core_network(previous)
                .and_then(|()| self.profiles.set_network_override(previous_override))
            {
                write!(
                    error.message,
                    "; network recovery failed: {}",
                    restore.message
                )
                .unwrap();
            }
            return Err(error);
        }
        Ok(())
    }

    /// 设置落盘前先同步系统侧副作用（登录启动）。副作用失败则整体失败、
    /// 设置不落盘，保持持久化设置与系统状态一致。
    fn persist_settings(&mut self, settings: &ApplicationSettings) -> Result<(), AppError> {
        self.persist_system_settings(settings)
    }

    /// 请求守护主线程同步全局快捷键注册（None = 禁用）。未接线时（测试）静默跳过。
    fn queue_hotkey_sync(&self, desired: Option<&str>) {
        if self.config.channel.is_dev() {
            return;
        }
        if let Some(tx) = &self.hotkey_sync {
            let _ = tx.send(desired.map(str::to_owned));
        }
    }

    fn export_diagnostics(&mut self, destination: &str) -> Result<String, AppError> {
        let destination = PathBuf::from(destination);
        if destination.as_os_str().is_empty() || !destination.is_absolute() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "diagnostic destination must be an absolute path",
            ));
        }
        let profiles = self
            .profiles
            .list()
            .iter()
            .map(|profile| {
                serde_json::json!({
                    "id": profile.id.as_str(),
                    "name": self.redact_text(&profile.name),
                    "source": match profile.source {
                        crate::domain::ProfileSource::Local => "local",
                        crate::domain::ProfileSource::Composed => "composed",
                        crate::domain::ProfileSource::Remote { .. } => "remote_redacted",
                    },
                    "updated_at": profile.updated_at,
                    "next_update_at": profile.next_update_at,
                    "consecutive_failures": profile.consecutive_failures,
                    "last_error": profile.last_error.as_deref().map(|error| self.redact_text(error)),
                })
            })
            .collect::<Vec<_>>();
        // helper/系统代理/内核版本都是尽力而为的快照,失败只记录脱敏后的错误文本。
        let helper = self.helper_status();
        let helper_status = match serde_json::to_value(&helper) {
            Ok(mut value) => {
                if let Some(message) = value.get_mut("message").and_then(|m| m.as_str()) {
                    let redacted = self.redact_text(message);
                    value["message"] = serde_json::Value::String(redacted);
                }
                value
            }
            Err(_) => serde_json::json!({ "state": "unknown" }),
        };
        let system_proxy = match self.system_proxy.state() {
            Ok(state) => serde_json::to_value(&state)
                .unwrap_or_else(|_| serde_json::json!({ "error": "serialization failed" })),
            Err(error) => serde_json::json!({ "error": self.redact_text(&error.message) }),
        };
        let mihomo_version = SidecarManifest::load(&self.config.manifest)
            .map(|manifest| manifest.version)
            .ok();
        let merge = self.profiles.merge();
        let report = serde_json::json!({
            "schema_version": 2,
            "generated_at": unix_timestamp()?,
            "app_version": env!("CARGO_PKG_VERSION"),
            "platform": std::env::consts::OS,
            "architecture": std::env::consts::ARCH,
            "core_running": self.engine.is_some(),
            "runtime_error": self.runtime_error.as_ref().map(|error| self.redact_text(&error.message)),
            "helper_status": helper_status,
            "tun_failure_alert": self.tun_failure_alert,
            "system_proxy": system_proxy,
            "mihomo_version": mihomo_version,
            "merge_config": {
                "enabled": self.profiles.global_merge_enabled(),
                "rule_count": merge.steps.len(),
            },
            "selected_profile": self.profiles.selected().map(|id| id.as_str()),
            "profiles": profiles,
            "settings": self.settings.get(),
        });
        let bytes = serde_json::to_vec_pretty(&report)
            .map_err(|error| AppError::new(ErrorCode::StorageFailed, error.to_string()))?;
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| AppError::new(ErrorCode::StorageFailed, error.to_string()))?;
        }
        fs::write(&destination, bytes)
            .map_err(|error| AppError::new(ErrorCode::StorageFailed, error.to_string()))?;
        Ok(destination.display().to_string())
    }

    fn geo_update_target(
        &self,
        kind: crate::domain::GeoDataKind,
    ) -> Result<(&'static str, PathBuf), AppError> {
        self.ensure_tun_recovery_idle()?;
        let directory = self.config.paths().mihomo_work_dir();
        DataPaths::ensure_private_dir(&directory)
            .map_err(|e| AppError::new(ErrorCode::StorageFailed, e.to_string()))?;
        crate::application::geodata::geo_asset(kind, &directory)
    }

    fn update_geo_data(&mut self, kind: crate::domain::GeoDataKind) -> Result<(), AppError> {
        let (asset, _) = self.geo_update_target(kind)?;
        let paths = self.config.paths();
        let staging = paths.updates_dir().join("geodata");
        let mut fetcher = geo_download_fetcher(self.local_proxy_url())?;
        let (candidate, digest) =
            crate::application::geodata::download_geo_candidate(&mut fetcher, asset, &staging)?;
        let result = self.apply_geo_candidate(kind, asset, &candidate, &digest);
        let _ = fs::remove_file(candidate);
        result
    }

    fn apply_geo_candidate(
        &mut self,
        kind: crate::domain::GeoDataKind,
        asset: &str,
        candidate: &std::path::Path,
        digest: &str,
    ) -> Result<(), AppError> {
        let (current_asset, active) = self.geo_update_target(kind)?;
        if current_asset != asset {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "Geo target changed during download; retry",
            ));
        }
        let Some(engine) = self.engine.as_mut() else {
            // Validation can itself need Geo data before there is a core to reload.
            return install_verified_artifact(candidate, &active, digest)?.commit();
        };
        let selected = self
            .profiles
            .selected()
            .cloned()
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "no active profile"))?;
        let config = self.profiles.materialize_runtime(
            &selected,
            self.config.controller,
            &self.config.secret,
        )?;
        let mut core = SupervisorControl::new(&mut engine.supervisor, Duration::from_secs(5));
        crate::application::update_geo_artifact(&mut core, candidate, &active, digest, &config)
            .map_err(|failure| {
                let mut error = failure.cause;
                if let crate::application::RecoveryStatus::Failed { error: recovery } =
                    failure.recovery
                {
                    write!(error.message, "; Geo recovery failed: {}", recovery.message).unwrap();
                }
                error
            })
    }

    fn apply_mihomo_candidate(
        &mut self,
        candidate: updates::Candidate,
        version: String,
    ) -> Result<String, AppError> {
        self.install_mihomo_candidate(candidate, version, None)
    }

    fn restore_after_upgrade(&mut self, previous: Option<&[u8]>) -> Result<(), AppError> {
        let validated = match (self.profiles.selected(), previous) {
            (Some(id), Some(bytes)) => Some(self.profiles.stage_runtime_candidate(id, bytes)?),
            _ => None,
        };
        self.start_selected_with_candidate(validated)
    }

    fn install_mihomo_candidate(
        &mut self,
        candidate: updates::Candidate,
        version: String,
        validated: Option<crate::config::CandidateConfig>,
    ) -> Result<String, AppError> {
        self.ensure_tun_recovery_idle()?;
        let old_manifest = self.config.manifest.clone();
        let manifest = self.config.paths().bin_dir().join("mihomo-manifest.json");
        let restart = self.engine.is_some();
        let managed_binary = managed_sidecar_path(&self.config.data_dir);
        let old_binary = self.config.binary.clone();

        // Recovery must use the last running bytes, even for non-deterministic scripts.
        let previous = if validated.is_some() && self.tun_lease.is_none() {
            self.profiles.snapshot_runtime_artifact()?
        } else {
            None
        };
        if restart {
            self.stop_mihomo();
        }
        let install = match install_verified_artifact(
            &candidate.binary,
            &managed_binary,
            &candidate.digest,
        ) {
            Ok(install) => install,
            Err(error) => {
                if restart && let Err(recovery) = self.restore_after_upgrade(previous.as_deref()) {
                    return Err(AppError::new(
                        ErrorCode::CoreUnavailable,
                        format!(
                            "Mihomo install failed: {}. Restoring the previous core failed: {}",
                            error.message, recovery.message
                        ),
                    ));
                }
                return Err(error);
            }
        };
        self.config.binary = managed_binary;
        self.config.manifest.clone_from(&candidate.manifest);
        let activate = if restart {
            self.start_selected_with_candidate(validated)
        } else {
            Ok(())
        };
        if let Err(error) = activate.and_then(|()| {
            fs::rename(&candidate.manifest, &manifest)
                .map_err(|e| AppError::new(ErrorCode::StorageFailed, e.to_string()))
        }) {
            if restart {
                self.stop_mihomo();
            }
            self.config.binary = old_binary;
            self.config.manifest = old_manifest;
            let rollback_error = install.rollback().err();
            let restart_error = if restart {
                self.restore_after_upgrade(previous.as_deref()).err()
            } else {
                None
            };
            return Err(match rollback_error.or(restart_error) {
                Some(recovery) => AppError::new(
                    ErrorCode::CoreUnavailable,
                    format!(
                        "updated Mihomo failed health check: {}; recovery failed: {}",
                        error.message, recovery.message
                    ),
                ),
                None => error,
            });
        }
        self.config.manifest = manifest;
        install.commit()?;
        let _ = fs::remove_file(candidate.binary);
        Ok(version)
    }

    /// 应用设置快照：附带运行实例版本（非 .app 运行为 None，UI 据此提示）。
    fn settings_snapshot(&mut self) -> ApplicationSettingsSnapshot {
        let mut settings = self.settings.get().clone();
        if self.config.channel.is_dev() {
            settings.launch_at_login = false;
            settings.launch_in_tray = false;
            settings.global_hotkey = None;
        }
        // Respect changes made in system settings; reading never registers an item.
        if !self.config.channel.is_dev()
            && let Ok(mode) = self.login_item.status()
        {
            settings.launch_at_login = mode.enabled();
            settings.launch_in_tray = mode == LoginMode::Tray;
        }
        ApplicationSettingsSnapshot {
            settings,
            data_directory: self.config.data_dir.display().to_string(),
            app_version: current_app_version(),
            network_scene_status: self.scene_engine.status(),
        }
    }

    /// 校验重启目标并标记退出。事件循环清理内核与 IPC 后再启动 GUI，
    /// 避免新进程连接旧守护、被判定为重复实例后退出。
    fn request_restart(&mut self) -> Result<(), AppError> {
        #[cfg(target_os = "macos")]
        {
            let bundle = current_app_bundle().ok_or_else(|| {
                AppError::new(
                    ErrorCode::PlatformFailed,
                    "application restart requires a packaged Verge.app",
                )
            })?;
            let executable = bundle.join("Contents/MacOS").join(APP_EXECUTABLE_NAME);
            if !executable.is_file() {
                return Err(AppError::new(
                    ErrorCode::PlatformFailed,
                    format!("bundle executable is missing: {}", executable.display()),
                ));
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let executable = std::env::current_exe().map_err(|error| {
                AppError::new(
                    ErrorCode::PlatformFailed,
                    format!("cannot resolve Verge executable for restart: {error}"),
                )
            })?;
            if !executable.is_file() {
                return Err(AppError::new(
                    ErrorCode::PlatformFailed,
                    format!("Verge executable is missing: {}", executable.display()),
                ));
            }
        }
        self.log_app("info", "准备重启，先清理旧实例再拉起新窗口");
        self.cancel_tun_recovery_on_exit();
        self.restart_requested = true;
        Ok(())
    }

    fn subscription_selectors(&mut self) -> Vec<crate::domain::ProxyGroup> {
        let Some(engine) = &mut self.engine else {
            return Vec::new();
        };
        let Ok(snapshot) = crate::application::RuntimeControl::proxy_groups(&mut engine.runtime)
        else {
            return Vec::new();
        };
        snapshot
            .groups
            .into_iter()
            .filter(|group| {
                (group.kind.eq_ignore_ascii_case("Selector")
                    || group.kind.eq_ignore_ascii_case("select"))
                    && !group.name.eq_ignore_ascii_case("GLOBAL")
            })
            .collect()
    }

    /// Snapshot manual selections before applying a refreshed subscription.
    fn snapshot_select_group_selections(&mut self) -> SubscriptionSelections {
        SubscriptionSelections {
            generation: self.engine.as_ref().map(|e| e.supervisor.generation()),
            groups: self
                .subscription_selectors()
                .into_iter()
                .filter_map(|group| group.selected.map(|selected| (group.name, selected)))
                .collect(),
        }
    }

    fn apply_subscription_refresh_reselections(
        &mut self,
        id: &ProfileId,
        before: &SubscriptionSelections,
    ) -> Vec<crate::config::SelectorReselection> {
        let previous_selections = &before.groups;
        let restarted =
            before.generation != self.engine.as_ref().map(|e| e.supervisor.generation());
        let diff = match self.profiles.profile_subscription_diff(id) {
            Ok(Some(diff)) => diff,
            Ok(None) => return Vec::new(),
            Err(error) => {
                self.log_app(
                    "warning",
                    format!(
                        "subscription diff skipped for profile '{}': {}",
                        id.as_str(),
                        error.message
                    ),
                );
                return Vec::new();
            }
        };

        if !diff.ambiguous_fingerprints.is_empty() {
            self.log_app(
                "warning",
                format!(
                    "subscription refresh for '{}' skipped auto-reselect for {} ambiguous duplicate proxy fingerprint(s): {}",
                    id.as_str(),
                    diff.ambiguous_fingerprints.len(),
                    diff.ambiguous_fingerprints.join(", ")
                ),
            );
        }

        if previous_selections.is_empty() || (!restarted && diff.renamed.is_empty()) {
            return Vec::new();
        }

        let mut reselections = Vec::new();
        let mut rename_candidates = std::collections::BTreeMap::new();
        for group in self.subscription_selectors() {
            let Some(previous) = previous_selections.get(&group.name) else {
                continue;
            };
            if group.selected.as_ref() == Some(previous) {
                continue;
            }
            if !group.members.contains(previous) {
                rename_candidates.insert(group.name, group.members);
                continue;
            }
            // With no restart a switch to the first member can be intentional.
            if restarted && group.selected.as_ref() == group.members.first() {
                reselections.push(crate::config::SelectorReselection {
                    group: group.name,
                    previous_selected: previous.clone(),
                    next_selected: previous.clone(),
                });
            }
        }
        reselections.extend(crate::config::compute_selector_reselections(
            previous_selections,
            &rename_candidates,
            &diff,
        ));
        let mut applied = Vec::new();
        for item in reselections {
            let select_result = {
                let Some(engine) = &mut self.engine else {
                    break;
                };
                crate::application::RuntimeControl::select_proxy(
                    &mut engine.runtime,
                    &item.group,
                    &item.next_selected,
                )
            };
            match select_result {
                Ok(()) => {
                    self.log_app(
                        "info",
                        format!(
                            "auto-reselected group '{}' to '{}' after subscription refresh",
                            item.group, item.next_selected
                        ),
                    );
                    applied.push(item);
                }
                Err(error) => {
                    self.log_app(
                        "warning",
                        format!(
                            "failed to auto-reselect group '{}' to '{}': {}",
                            item.group, item.next_selected, error.message
                        ),
                    );
                }
            }
        }
        applied
    }

    /// Fetch live read-only provider proxy nodes from Mihomo `/providers/proxies`
    /// when the core engine is running.
    pub(crate) fn live_provider_nodes(
        &mut self,
    ) -> Result<Vec<crate::domain::LiveProviderNode>, AppError> {
        let Some(engine) = &mut self.engine else {
            return Err(self.runtime_unavailable());
        };
        crate::application::RuntimeControl::proxy_provider_nodes(&mut engine.runtime)
    }

    fn restore_node_pool(
        &mut self,
        nodes: Vec<crate::config::ManualNodeRecord>,
        hidden_refs: Vec<String>,
    ) -> Result<u64, AppError> {
        let revision = self.profiles.restore_nodes_contents(nodes, hidden_refs)?;
        self.optimization.invalidate();
        self.refresh_sensitive_values();
        Ok(revision)
    }

    fn refresh_sensitive_values(&mut self) {
        let mut values =
            self.profiles
                .list()
                .iter()
                .filter_map(|profile| match &profile.source {
                    crate::domain::ProfileSource::Remote { url } => Some(url.clone()),
                    crate::domain::ProfileSource::Local
                    | crate::domain::ProfileSource::Composed => None,
                })
                .collect::<Vec<_>>();
        if let Some(settings) = self.profiles.network_override() {
            values.push(settings.external_controller.secret);
        }
        if let Some(engine) = &mut self.engine {
            engine.runtime.set_sensitive_values(values);
        }
    }

    fn runtime_unavailable(&self) -> AppError {
        self.runtime_error.clone().unwrap_or_else(|| {
            AppError::new(
                ErrorCode::CoreUnavailable,
                "select a profile to start Mihomo",
            )
        })
    }

    fn order_proxy_groups(&self, response: &mut UiResponse) {
        let UiResponse::Runtime {
            result: Ok(result), ..
        } = response
        else {
            return;
        };
        let RuntimeCommandOutput::ProxyGroups(snapshot) = &mut result.output else {
            return;
        };
        if let Ok(meta) = self.profiles.proxy_snapshot_metadata() {
            let indices: std::collections::HashMap<_, _> = meta
                .group_order
                .iter()
                .enumerate()
                .map(|(i, name)| (name.as_str(), i))
                .collect();
            snapshot.groups.sort_by_key(|group| {
                indices
                    .get(group.name.as_str())
                    .copied()
                    .unwrap_or(usize::MAX)
            });
            crate::domain::apply_tailscale_exit_nodes(snapshot, &meta.tailscale_exit_nodes);
        }
    }

    fn query_runtime(&self) -> Result<MihomoRuntime<TcpControllerTransport>, AppError> {
        if self.engine.is_none() {
            return Err(self.runtime_unavailable());
        }
        self.config.build_runtime()
    }

    /// 记录一条应用运行事件：写 stderr（已重定向到日志文件），并推入有界缓冲
    /// 以便经实时流显示在 GUI 日志页。
    fn log_app(&mut self, level: &'static str, message: impl std::fmt::Display) {
        self.drain_proxy_logs();
        let line = self.redact_log_text(&format!("[{level}] {message}"));
        eprintln!("[verge] {line}");
        let event = LogEvent {
            source: crate::domain::LogSource::App,
            level: level.to_owned(),
            payload: line,
        };
        self.buffer_app_log(event);
    }

    fn drain_proxy_logs(&mut self) {
        while let Ok(mut event) = self.proxy_log_rx.try_recv() {
            // The platform already emitted its disk copy, including during shutdown.
            event.payload = self.redact_log_text(&event.payload);
            self.buffer_app_log(event);
        }
    }

    fn buffer_app_log(&mut self, event: LogEvent) {
        self.app_log_buffer.push_back(event.clone());
        while self.app_log_buffer.len() > DAEMON_LOG_WINDOW_CAPACITY {
            self.app_log_buffer.pop_front();
        }
        self.push_recent_log(event);
    }

    fn push_recent_log(&mut self, event: LogEvent) {
        self.recent_logs.push_back(event);
        while self.recent_logs.len() > DAEMON_LOG_WINDOW_CAPACITY {
            self.recent_logs.pop_front();
        }
    }

    fn reset_core_telemetry(&mut self) {
        self.traffic_history.clear();
        self.traffic_peak_up = 0;
        self.traffic_peak_down = 0;
        self.traffic_total_up = 0;
        self.traffic_total_down = 0;
        self.last_active_connections.clear();
    }

    fn record_traffic_sample(&mut self, traffic: TrafficEvent) {
        self.traffic_peak_up = self.traffic_peak_up.max(traffic.up);
        self.traffic_peak_down = self.traffic_peak_down.max(traffic.down);
        if self.traffic_history.len() == TRAFFIC_HISTORY_CAP {
            self.traffic_history.pop_front();
        }
        self.traffic_history.push_back(traffic);
    }

    fn record_connections_snapshot(&mut self, snapshot: &ConnectionSnapshot) {
        self.traffic_total_up = snapshot.upload_total;
        self.traffic_total_down = snapshot.download_total;
        if !self.last_active_connections.is_empty() {
            let active_ids: std::collections::HashSet<&str> = snapshot
                .connections
                .iter()
                .map(|conn| conn.id.as_str())
                .collect();
            let newly_closed: Vec<Connection> = self
                .last_active_connections
                .iter()
                .filter(|conn| !active_ids.contains(conn.id.as_str()))
                .cloned()
                .collect();
            if !newly_closed.is_empty() {
                let closed_at = chrono::Utc::now().timestamp();
                let new_ids: std::collections::HashSet<&str> =
                    newly_closed.iter().map(|conn| conn.id.as_str()).collect();
                self.closed_connections
                    .retain(|existing| !new_ids.contains(existing.connection.id.as_str()));
                for conn in newly_closed.into_iter().rev() {
                    self.closed_connections.push_front(ClosedConnectionEntry {
                        connection: conn,
                        closed_at: Some(closed_at),
                    });
                }
                while self.closed_connections.len() > CLOSED_CONNECTIONS_CAP {
                    self.closed_connections.pop_back();
                }
            }
        }
        self.last_active_connections
            .clone_from(&snapshot.connections);
    }

    fn sensitive_values(&self) -> Vec<String> {
        let mut sensitive: Vec<String> = env::var("HOME")
            .or_else(|_| env::var("USERPROFILE"))
            .into_iter()
            .collect();
        for profile in self.profiles.list() {
            if let crate::domain::ProfileSource::Remote { url } = &profile.source {
                sensitive.push(url.clone());
            }
        }
        if let Some(settings) = self.profiles.network_override()
            && !settings.external_controller.secret.is_empty()
        {
            sensitive.push(settings.external_controller.secret);
        }
        if let Some(token) = self.mcp.shared_state().static_token() {
            sensitive.push(token);
        }
        sensitive
    }

    fn redact_log_text(&self, text: &str) -> String {
        let sensitive = self.sensitive_values();
        let refs: Vec<&str> = sensitive
            .iter()
            .filter(|v| !v.is_empty())
            .map(String::as_str)
            .collect();
        crate::application::redact_sensitive_text(text, &self.config.secret, &refs).into_owned()
    }

    fn sync_supervisor_logs(&mut self) {
        let Some((generation, lines, next_cursor)) = self.engine.as_ref().map(|engine| {
            let generation = engine.supervisor.generation();
            let (lines, next_cursor) = engine.supervisor.logs_since(self.supervisor_log_cursor);
            (generation, lines, next_cursor)
        }) else {
            return;
        };
        if generation != self.last_supervisor_generation {
            if self.last_supervisor_generation > 0 {
                self.reset_core_telemetry();
            }
            self.last_supervisor_generation = generation;
            self.realtime_logs_for_generation = false;
        }
        self.supervisor_log_cursor = next_cursor;
        let realtime_active = self.realtime_logs_for_generation;
        for line in lines {
            let inferred = infer_core_log_level(&line);
            if !realtime_active
                || matches!(line.stream, crate::mihomo::LogStream::Stderr)
                || inferred == "error"
            {
                let payload = self.redact_log_text(&line.message);
                self.push_recent_log(LogEvent {
                    source: crate::domain::LogSource::Mihomo,
                    level: inferred.to_owned(),
                    payload,
                });
            }
        }
    }

    fn recent_logs(
        &mut self,
        source: Option<crate::domain::LogSource>,
        level: Option<&str>,
        limit: usize,
    ) -> Result<Vec<LogEvent>, AppError> {
        const MAX_LOG_LIMIT: usize = DAEMON_LOG_WINDOW_CAPACITY;
        if limit == 0 || limit > MAX_LOG_LIMIT {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("log limit must be between 1 and {MAX_LOG_LIMIT}"),
            ));
        }
        let min_level = match level {
            None => None,
            Some(raw) => match raw.trim().to_ascii_lowercase().as_str() {
                "debug" => Some("debug"),
                "info" => Some("info"),
                "warn" | "warning" => Some("warning"),
                "error" => Some("error"),
                other => {
                    return Err(AppError::new(
                        ErrorCode::InvalidInput,
                        format!(
                            "unsupported log level '{other}'; expected debug, info, warning, or error"
                        ),
                    ));
                }
            },
        };
        self.drain_proxy_logs();
        let mut logs: Vec<LogEvent> = if source == Some(crate::domain::LogSource::Tap) {
            self.redacted_tap_logs()
                .into_iter()
                .rev()
                .filter(|entry| {
                    min_level.is_none_or(|level| daemon_log_meets_level(&entry.level, level))
                })
                .take(limit)
                .map(LogEvent::from)
                .collect()
        } else {
            self.sync_supervisor_logs();
            self.recent_logs
                .iter()
                .rev()
                .filter(|entry| source.is_none_or(|wanted| entry.source == wanted))
                .filter(|entry| {
                    min_level.is_none_or(|level| daemon_log_meets_level(&entry.level, level))
                })
                .take(limit)
                .cloned()
                .collect()
        };
        logs.reverse();
        Ok(logs)
    }

    fn drain_realtime_events(&mut self) -> Vec<RealtimeEvent> {
        self.drain_proxy_logs();
        // 先把应用自身事件带出去（不依赖引擎）。
        let app_logs: Vec<RealtimeEvent> = self
            .app_log_buffer
            .drain(..)
            .map(RealtimeEvent::Log)
            .collect();
        self.sync_supervisor_logs();
        let Some(engine) = self.engine.as_mut() else {
            return app_logs;
        };
        let result = RuntimeCommandHandler::new(&mut engine.runtime)
            .execute(RuntimeCommand::DrainRealtime)
            .ok();
        match result {
            Some(result) => match result.output {
                RuntimeCommandOutput::Realtime(events) => {
                    let mut realtime_logs = Vec::new();
                    for event in &events {
                        if let RealtimeEvent::Traffic(traffic) = event {
                            self.record_traffic_sample(traffic.clone());
                        } else if let RealtimeEvent::Connections(snapshot) = event {
                            self.record_connections_snapshot(snapshot);
                        } else if let RealtimeEvent::Log(log) = event {
                            realtime_logs.push(log.clone());
                        }
                    }
                    if !realtime_logs.is_empty() {
                        self.realtime_logs_for_generation = true;
                        for log in realtime_logs {
                            self.push_recent_log(log);
                        }
                    }
                    let mut merged = app_logs;
                    merged.extend(events);
                    merged
                }
                _ => app_logs,
            },
            None => app_logs,
        }
    }

    /// 组装 IPC 握手快照：一次拉全可重建的领域态。
    fn initial_snapshot(&mut self) -> InitialSnapshot {
        self.drain_proxy_logs();
        let mut snapshot = InitialSnapshot {
            capabilities: vec![
                crate::ipc::protocol::CLOSE_ALL_CONNECTIONS.into(),
                crate::ipc::protocol::GEO_DATA_UPDATE.into(),
                crate::ipc::protocol::GEO_DATA_IMPORT.into(),
                crate::ipc::protocol::PROFILE_ORDER.into(),
                crate::ipc::protocol::MERGE_PREVIEW.into(),
                crate::ipc::protocol::PIN_ROUTE.into(),
                crate::ipc::protocol::AUTOMATION_V1.into(),
                crate::ipc::protocol::CLI_MCP_V1.into(),
                crate::ipc::protocol::MCP_HTTP_V1.into(),
                crate::ipc::protocol::TAP_MITM_V1.into(),
                crate::ipc::protocol::TUN_RECOVERY_V1.into(),
                crate::ipc::protocol::TUN_STARTUP.into(),
                crate::ipc::protocol::DNS_INSPECT_V1.into(),
                crate::script::CAPABILITY.into(),
                crate::optimization::CAPABILITY.into(),
            ],
            profiles: self.profiles.list().to_vec(),
            selected_profile: self.profiles.selected().cloned(),
            application_settings: self.settings_snapshot(),
            runtime_settings: self.runtime_settings_snapshot(),
            mihomo_version: SidecarManifest::load(&self.config.manifest)
                .ok()
                .map(|manifest| manifest.version),
            global_script_enabled: self
                .profiles
                .script(None)
                .ok()
                .map(|script| script.active.is_some()),
            active_profile_script_enabled: self
                .profiles
                .selected()
                .and_then(|id| self.profiles.script(Some(id)).ok())
                .map(|script| script.active.is_some()),
            global_merge_enabled: Some(self.profiles.global_merge_enabled()),
            active_profile_merge_enabled: self
                .profiles
                .selected()
                .map(|id| self.profiles.profile_merge_enabled(id)),
            profile_merges_enabled: Some(
                self.profiles
                    .list()
                    .iter()
                    .filter(|profile| self.profiles.profile_merge_enabled(&profile.id))
                    .map(|profile| profile.id.clone())
                    .collect(),
            ),
            traffic_history: self.traffic_history.iter().cloned().collect(),
            traffic_peak_up: self.traffic_peak_up,
            traffic_peak_down: self.traffic_peak_down,
            traffic_total_up: self.traffic_total_up,
            traffic_total_down: self.traffic_total_down,
            closed_connections: self.closed_connections.iter().cloned().collect(),
            recent_logs: self.recent_logs.iter().cloned().collect(),
            tun_failure_alert: self.tun_failure_alert.clone(),
            startup_config_quarantine: self.startup_config_quarantine.clone(),
            desktop_capabilities: self.desktop_capabilities.clone(),
            global_hotkey_status: self.global_hotkey_status.clone(),
            network_test_sites: self.network_test_sites.clone(),
            ip_provider_settings: self.ip_provider_settings.clone(),
        };
        if self.config.channel.is_dev() {
            snapshot.capabilities.push("dev_instance_v1".into());
        }
        snapshot
    }

    /// 当前选中配置对应的运行时监听端点（无选中配置或无任何有效监听端口时为 None）。
    fn runtime_settings_snapshot(&self) -> Option<RuntimeSettings> {
        // Never offer an unrelated listener as a working proxy after startup failed.
        if self.engine.is_none() && self.runtime_error.is_some() {
            return None;
        }
        let selected = self.profiles.selected()?;
        let system_proxy = &self.settings.get().system_proxy;
        let ports = self
            .profiles
            .listener_settings(selected, self.engine.is_some())
            .ok()?;
        let system_proxy_unified = ports.mixed().is_some();
        let http_endpoint = ports
            .http()
            .and_then(|port| system_proxy.endpoint(port).ok());
        let socks_endpoint = ports
            .socks()
            .and_then(|port| system_proxy.endpoint(port).ok());
        if http_endpoint.is_none() && socks_endpoint.is_none() {
            return None;
        }
        let system_proxy_endpoint = http_endpoint.unwrap_or_else(|| crate::domain::ProxyEndpoint {
            host: system_proxy.host.clone(),
            port: 0,
        });
        Some(RuntimeSettings {
            system_proxy_services: self.system_proxy.managed_services().to_vec(),
            system_proxy_endpoint,
            system_proxy_socks_endpoint: socks_endpoint,
            system_proxy_unified,
        })
    }

    /// 当前运行中的本机 Mihomo 代理地址（用于优先走本机代理下载外部资产）。
    fn local_proxy_url(&self) -> Option<String> {
        self.engine.as_ref()?;
        crate::network_test::resolve_local_proxy_url(self.runtime_settings_snapshot().as_ref())
    }
}

/// 守护进程入口。`main()` 以 `--daemon` 参数分叉到此处。
///
/// 线程模型：
/// - 主线程：无窗口 NSApplication 事件循环（accessory，无 Dock 图标），
///   通过 GCD 主队列定时器消费托盘状态更新（事件驱动，非轮询）；
/// - backend 线程：消费统一事件队列（IPC 请求、worker 结果、托盘命令、
///   实时聚合 tick、健康/调度 tick），阻塞等待，零忙等。
const DAEMON_STARTUP_ERROR_LIMIT: usize = 2048;
const STDERR_EXIT_FLUSH_TIMEOUT: Duration = Duration::from_millis(500);

pub(crate) fn record_daemon_startup_error(data_dir: &std::path::Path, message: &str) {
    let paths = DataPaths::new(data_dir);
    if paths.ensure_private_runtime_dir().is_err() {
        return;
    }
    let sanitized = crate::config::quarantine::sanitize_log_reason(message);
    let _ = crate::config::atomic_write_private(
        &paths.daemon_startup_error_file(),
        sanitized.as_bytes(),
    );
}

pub(crate) fn clear_daemon_startup_error(data_dir: &std::path::Path) {
    let _ = fs::remove_file(DataPaths::new(data_dir).daemon_startup_error_file());
}

pub(crate) fn read_daemon_startup_error(data_dir: &std::path::Path) -> Option<String> {
    use std::io::Read as _;
    let path = DataPaths::new(data_dir).daemon_startup_error_file();
    let file = crate::config::open_regular_file_nonblocking(&path).ok()??;
    let metadata = file.metadata().ok()?;
    if metadata.len() > DAEMON_STARTUP_ERROR_LIMIT as u64 {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(DAEMON_STARTUP_ERROR_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > DAEMON_STARTUP_ERROR_LIMIT {
        return None;
    }
    let text = String::from_utf8(bytes).ok()?;
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn flush_stderr_and_exit(stderr_log: Option<StderrLog>, code: i32) -> ! {
    if let Some(log) = stderr_log {
        let _ = log.flush(STDERR_EXIT_FLUSH_TIMEOUT);
    }
    std::process::exit(code);
}

fn flush_shared_stderr(stderr_log: &Arc<std::sync::Mutex<Option<StderrLog>>>, timeout: Duration) {
    if let Ok(mut guard) = stderr_log.lock()
        && let Some(log) = guard.take()
    {
        // Never let a stuck disk or another process's log lock block quit.
        // Do not report failure through the same possibly stalled stderr.
        let _ = log.flush(timeout);
    }
}

pub fn run_daemon() {
    let config = match BackendConfig::from_env() {
        Ok(config) => config,
        Err(error) => {
            if let Ok(dir) = data_directory() {
                record_daemon_startup_error(&dir, &error.message);
            }
            eprintln!(
                "Verge daemon failed to resolve configuration: {}",
                error.message
            );
            std::process::exit(1);
        }
    };
    // 双击启动没有终端：先把 stderr 重定向到数据目录日志，daemon 的运行日志落盘可查。
    let stderr_log = match redirect_stderr_to_log(&config.data_dir) {
        Ok(log) => Some(log),
        Err(error) => {
            eprintln!("failed to redirect daemon stderr to log: {error}");
            None
        }
    };
    eprintln!(
        "[verge] daemon starting, data_dir={}",
        config.data_dir.display()
    );
    let socket = daemon_socket_path(&config.data_dir);
    let single_instance = match SingleInstance::acquire(&config.data_dir) {
        Ok(instance) => instance,
        Err(error) if error.code == ErrorCode::Conflict => {
            eprintln!("Verge daemon is already running: {}", error.message);
            flush_stderr_and_exit(stderr_log, 1);
        }
        Err(error) => {
            let safe = crate::config::quarantine::sanitize_log_reason(&error.message);
            let reason = format!("Verge daemon failed to acquire instance lock: {safe}");
            record_daemon_startup_error(&config.data_dir, &reason);
            eprintln!("{reason}");
            flush_stderr_and_exit(stderr_log, 1);
        }
    };
    clear_daemon_startup_error(&config.data_dir);
    let (server, server_events) = match IpcServer::bind(&socket) {
        Ok(pair) => pair,
        Err(ServerError::AlreadyRunning) => {
            eprintln!("Verge daemon is already running (IPC socket in use)");
            flush_stderr_and_exit(stderr_log, 1);
        }
        Err(ServerError::Io(error)) => {
            let reason = format!("Verge daemon failed to bind IPC socket: {error}");
            record_daemon_startup_error(&config.data_dir, &reason);
            eprintln!("{reason}");
            flush_stderr_and_exit(stderr_log, 1);
        }
    };
    server.spawn_accept();
    let (tray_tx, tray_rx) = mpsc::channel::<TrayCommand>();
    #[cfg(any(windows, target_os = "linux"))]
    {
        let quit = tray_tx.clone();
        crate::application::portable_update::watch_trial_shutdown(move || {
            let _ = quit.send(TrayCommand::Quit);
        });
    }
    #[cfg(target_os = "macos")]
    crate::application::mac_trial::watch_shutdown(tray_tx.clone());
    // NSApplication holds its delegate weakly. Keep it alive for the entire event loop.
    #[cfg(target_os = "macos")]
    let _app_delegate = initialize_daemon_appkit(tray_tx.clone());
    let tray = match TrayService::new() {
        Ok(tray) => tray,
        Err(error) => {
            let reason = format!("Verge daemon failed to initialize tray: {}", error.message);
            record_daemon_startup_error(&config.data_dir, &reason);
            eprintln!("{reason}");
            drop(server);
            drop(single_instance);
            flush_stderr_and_exit(stderr_log, 1);
        }
    };
    #[cfg(target_os = "windows")]
    let (proxy_watch, windows_shutdown_done) = {
        let controller = (!config.channel.is_dev()).then(|| {
            Arc::new(crate::platform::ProxyWatchController::new(
                config.recovery_path.clone(),
            ))
        });
        let shutdown_done = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        let session_controller = controller.clone();
        let session_done = Arc::clone(&shutdown_done);
        let session_quit_tx = tray_tx.clone();
        tray.set_session_end_handler(move || {
            if let Some(controller) = &session_controller {
                controller.handle_session_end();
            }
            let _ = session_quit_tx.send(TrayCommand::Quit);
            let (lock, cvar) = &*session_done;
            let guard = lock.lock().unwrap();
            let _ = cvar.wait_timeout_while(guard, Duration::from_millis(1500), |done| !*done);
        });
        (controller, shutdown_done)
    };
    #[cfg(target_os = "linux")]
    let proxy_watch = (!config.channel.is_dev()).then(|| {
        Arc::new(crate::platform::ProxyWatchController::new(
            config.recovery_path.clone(),
        ))
    });
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        #[cfg(target_os = "linux")]
        let signal_controller = proxy_watch.clone();
        let signal_quit_tx = tray_tx.clone();
        if let Err(error) = crate::platform::spawn_termination_watcher(move || {
            #[cfg(target_os = "linux")]
            if let Some(controller) = &signal_controller {
                controller.handle_session_end();
            }
            let _ = signal_quit_tx.send(TrayCommand::Quit);
        }) {
            eprintln!("[verge] failed to install termination signal handler: {error}");
        }
    }
    let tray = tray.bind(move |command| {
        let _ = tray_tx.send(command);
    });
    let tray_updates_tx = TrayUpdateSender::new(tray.clone());
    // 全局快捷键：backend 线程发注册同步请求，主线程消费（GlobalHotKeyManager
    // 必须在主线程创建和调用）；backend 收尾完成后经 shutdown channel 请求
    // 主线程终止 AppKit 循环，守护进程真正退出。
    let (hotkey_sync_tx, hotkey_sync_rx) = mpsc::channel::<Option<String>>();
    #[cfg(target_os = "linux")]
    let (linux_hotkey_tx, linux_hotkey_rx) = mpsc::channel::<LinuxHotkeyEvent>();
    let (shutdown_tx, shutdown_rx) = mpsc::channel::<()>();
    #[cfg(target_os = "macos")]
    let (released, wait_release) = mpsc::channel();
    #[cfg(target_os = "macos")]
    let network_watch = {
        let marker =
            objc2::MainThreadMarker::new().expect("daemon main must run on the main thread");
        let signal = Arc::new(crate::platform::NetworkWatchSignal::new());
        let watcher = crate::platform::MacNetworkWatcher::register_on_main_runloop(
            Arc::clone(&signal),
            marker,
        );
        let watcher_active = watcher.is_dynamic_store_active();
        MacNetworkWatchBridge {
            signal,
            watcher_active,
            watcher: Some(dispatch2::MainThreadBound::new(watcher, marker)),
        }
    };
    let shared_stderr_log = Arc::new(std::sync::Mutex::new(stderr_log));
    let shutdown_stderr_log = Arc::clone(&shared_stderr_log);
    let backend_io = DaemonBackendIo {
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        proxy_watch,
        server,
        server_events,
        tray_rx,
        tray_updates: tray_updates_tx,
        hotkey_sync: hotkey_sync_tx,
        #[cfg(target_os = "linux")]
        linux_hotkey_events: linux_hotkey_rx,
        #[cfg(target_os = "macos")]
        network_watch,
        stderr_log: shared_stderr_log,
    };
    let backend_thread = std::thread::spawn(move || {
        run_daemon_backend(config, backend_io, move |restart, installed| {
            #[cfg(target_os = "macos")]
            if installed.is_some() || restart {
                let _ = wait_release.recv_timeout(Duration::from_secs(3));
            }
            drop(single_instance);
            if let Some(installed) = installed {
                if let Err(error) = installed.relaunch() {
                    eprintln!("Verge update restart failed: {}", error.message);
                }
            } else if restart {
                // The socket and primary GUI must be gone before starting the replacement.
                // Otherwise it handshakes with this daemon and exits as a duplicate.
                if let Err(error) = spawn_gui_process() {
                    eprintln!("failed to restart Verge: {error}");
                }
            }
            flush_shared_stderr(&shutdown_stderr_log, Duration::from_millis(200));
            #[cfg(target_os = "windows")]
            {
                let (lock, cvar) = &*windows_shutdown_done;
                *lock.lock().unwrap() = true;
                cvar.notify_all();
            }
            if restart {
                std::process::exit(0);
            }
            let _ = shutdown_tx.send(());
        });
    });
    #[cfg(target_os = "linux")]
    run_daemon_appkit(tray, hotkey_sync_rx, linux_hotkey_tx, shutdown_rx);
    #[cfg(not(target_os = "linux"))]
    run_daemon_appkit(
        tray,
        hotkey_sync_rx,
        shutdown_rx,
        #[cfg(target_os = "macos")]
        released,
    );
    // 主线程返回只发生在 AppKit 终止之后；backend 已完成清理。
    let _ = backend_thread.join();
}

/// Initialize AppKit before constructing any tray/menu objects.
///
/// AppKit uses CoreGraphics when creating the status item. A daemon
/// spawned directly from the executable has not gone through LaunchServices, so
/// creating the tray before `NSApplication` aborts in `CGSConnectionByID`.
#[cfg(target_os = "macos")]
fn initialize_daemon_appkit(
    tray_tx: Sender<TrayCommand>,
) -> objc2::rc::Retained<impl objc2_app_kit::NSApplicationDelegate> {
    use objc2::{
        DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained,
        runtime::ProtocolObject,
    };
    use objc2_app_kit::{NSApplication, NSApplicationDelegate};
    use objc2_foundation::{NSObject, NSObjectProtocol};

    define_class!(
        // SAFETY: NSObject has no subclassing requirements. AppKit calls this on the main thread.
        #[unsafe(super = NSObject)]
        #[thread_kind = MainThreadOnly]
        #[ivars = Sender<TrayCommand>]
        struct VergeDaemonDelegate;

        unsafe impl NSObjectProtocol for VergeDaemonDelegate {}

        unsafe impl NSApplicationDelegate for VergeDaemonDelegate {
            // When the last GPUI window closes, Launch Services can deliver the
            // next Finder/Dock reopen to the daemon in the same app bundle.
            #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
            fn reopen(&self, app: &NSApplication, _has_visible_windows: bool) -> bool {
                TrayService::ensure_accessory_policy(app);
                let _ = self.ivars().send(TrayCommand::ShowMainWindow);
                false
            }
        }
    );

    let marker = MainThreadMarker::new().expect("daemon main must run on the main thread");
    let app = NSApplication::sharedApplication(marker);
    TrayService::ensure_accessory_policy(&app);
    let delegate = VergeDaemonDelegate::alloc(marker).set_ivars(tray_tx);
    // SAFETY: NSObject's init initializes the allocated delegate with its Rust ivars.
    let delegate: Retained<VergeDaemonDelegate> = unsafe { msg_send![super(delegate), init] };
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    delegate
}

// A queued operation's reads must observe its write even if another transaction is active.
fn follows_queued_write(
    event: &DaemonEvent,
    deferred: &std::collections::VecDeque<DaemonEvent>,
) -> bool {
    let DaemonEvent::Ipc(IpcServerEvent::Request { conn_id, envelope }) = event else {
        return false;
    };
    if envelope.operation_index == 0
        || matches!(
            envelope.request,
            UiRequest::Profile(AppCommand::QuitApplication)
        )
    {
        return false;
    }
    deferred.iter().any(|queued| {
        let DaemonEvent::Ipc(IpcServerEvent::Request {
            conn_id: owner,
            envelope: earlier,
        }) = queued
        else {
            return false;
        };
        owner == conn_id
            && earlier.operation_id == envelope.operation_id
            && earlier.operation_index < envelope.operation_index
    })
}

const SCENE_POLL_INTERVAL_POLLING: Duration = Duration::from_secs(2);
const SCENE_POLL_INTERVAL_WATCHER_FALLBACK: Duration = Duration::from_secs(30);

fn scene_poll_due(
    now: Instant,
    last_poll: Instant,
    force: bool,
    watcher_active: bool,
    pending_deadline: Option<Instant>,
) -> bool {
    if force {
        return true;
    }
    if !watcher_active {
        return now.saturating_duration_since(last_poll) >= SCENE_POLL_INTERVAL_POLLING;
    }
    if let Some(deadline) = pending_deadline {
        return now >= deadline;
    }
    now.saturating_duration_since(last_poll) >= SCENE_POLL_INTERVAL_WATCHER_FALLBACK
}

#[cfg(target_os = "macos")]
struct MacNetworkWatchBridge {
    signal: Arc<crate::platform::NetworkWatchSignal>,
    watcher_active: bool,
    watcher: Option<dispatch2::MainThreadBound<crate::platform::MacNetworkWatcher>>,
}

#[cfg(target_os = "macos")]
impl MacNetworkWatchBridge {
    fn release(&mut self) {
        self.watcher = None;
    }
}

struct DaemonBackendIo {
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    proxy_watch: Option<Arc<crate::platform::ProxyWatchController>>,
    server: Arc<IpcServer>,
    server_events: Receiver<IpcServerEvent>,
    tray_rx: Receiver<TrayCommand>,
    tray_updates: TrayUpdateSender,
    hotkey_sync: Sender<Option<String>>,
    #[cfg(target_os = "linux")]
    linux_hotkey_events: Receiver<LinuxHotkeyEvent>,
    #[cfg(target_os = "macos")]
    network_watch: MacNetworkWatchBridge,
    stderr_log: Arc<std::sync::Mutex<Option<StderrLog>>>,
}

/// backend 事件循环：所有事件源投递到统一队列，单线程阻塞消费。
fn run_daemon_backend(
    config: BackendConfig,
    io: DaemonBackendIo,
    finish_shutdown: impl FnOnce(bool, Option<updates::Installed>),
) {
    let DaemonBackendIo {
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        proxy_watch,
        server,
        server_events,
        tray_rx,
        tray_updates,
        hotkey_sync,
        #[cfg(target_os = "linux")]
        linux_hotkey_events,
        #[cfg(target_os = "macos")]
        mut network_watch,
        stderr_log,
    } = io;
    let first_run = config.is_first_run();
    let startup_data_dir = config.data_dir.clone();
    let mut backend = match Backend::init(
        config,
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        proxy_watch,
    ) {
        Ok(backend) => {
            clear_daemon_startup_error(&startup_data_dir);
            backend
        }
        Err(error) => {
            let safe = crate::config::quarantine::sanitize_log_reason(&error.message);
            record_daemon_startup_error(&startup_data_dir, &safe);
            eprintln!("Verge daemon backend failed to start: {safe}");
            drop(server);
            flush_shared_stderr(&stderr_log, STDERR_EXIT_FLUSH_TIMEOUT);
            std::process::exit(1);
        }
    };
    if first_run && let Err(error) = backend.start_first_run_profile() {
        backend.log_app("error", format!("默认直连配置启动失败: {}", error.message));
        backend.runtime_error = Some(error);
    }
    #[cfg(target_os = "macos")]
    let mut network_coalescer = crate::platform::NetworkChangeCoalescer::new();
    #[cfg(target_os = "macos")]
    {
        backend.network_watcher_active = network_watch.watcher_active;
        // Perform one initial reconcile after watcher registration so changes between
        // `Backend::init` and RunLoop watcher registration are never missed.
        if network_watch.watcher_active {
            backend.force_network_scene_poll = true;
        }
    }
    backend.hotkey_sync = Some(hotkey_sync);
    // 启动即按已持久化设置同步一次全局快捷键注册。
    backend.queue_hotkey_sync(backend.settings.get().global_hotkey.as_deref());
    let (event_tx, event_rx) = mpsc::channel::<DaemonEvent>();
    backend.event_tx = Some(event_tx.clone());
    if let Some(id) = backend.profiles.selected().cloned()
        && backend.is_composed(&id)
    {
        rule_job::start(
            &mut backend,
            &event_tx,
            &AppCommand::SelectProfile { id },
            crate::domain::CommandContext {
                actor: crate::domain::CommandActor::Scheduler,
                approval: None,
            },
            rule_job::Origin::Startup,
        );
    }
    {
        let activity_tx = event_tx.clone();
        let auth_pending_tx = event_tx.clone();
        let clients_changed_tx = event_tx.clone();
        let mcp_store =
            crate::config::FileMcpStore::open(&backend.config.data_dir).unwrap_or_else(|_| {
                panic!(
                    "MCP store already opened for {}",
                    backend.config.data_dir.display()
                )
            });
        backend.mcp = crate::mcp::McpServerHandle::new(
            mcp_store,
            Some(Arc::new(move |entry| {
                let _ = activity_tx.send(DaemonEvent::McpActivity(entry));
            })),
            Some(Arc::new(move |request| {
                let _ = auth_pending_tx.send(DaemonEvent::McpAuthPending(request));
            })),
            Some(Arc::new(move |clients| {
                let _ = clients_changed_tx.send(DaemonEvent::McpClientsUpdated(clients));
            })),
        );
        backend
            .mcp
            .attach_backend(Arc::new(mcp::DaemonMcpBackend::new(event_tx.clone())));
        backend.mcp.reconcile();
    }
    let mut tray_state = tray::TrayState::new();
    tray_state.publish(&backend, |snapshot| tray_updates.send(snapshot));

    // 全局快捷键按下事件转发线程（global-hotkey 全局 channel 的消费端）。
    // Linux Wayland 使用 XDG GlobalShortcuts Portal，事件由 portal worker 直接上报。
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        let hotkey_tx = event_tx.clone();
        crate::platform::spawn_hotkey_listener(move || {
            let _ = hotkey_tx.send(DaemonEvent::HotkeyPressed);
        });
    }
    #[cfg(target_os = "linux")]
    {
        if !backend.desktop_capabilities.global_hotkey_uses_portal {
            let hotkey_tx = event_tx.clone();
            crate::platform::spawn_hotkey_listener(move || {
                let _ = hotkey_tx.send(DaemonEvent::HotkeyPressed);
            });
        }
        let linux_tx = event_tx.clone();
        std::thread::spawn(move || {
            while let Ok(event) = linux_hotkey_events.recv() {
                let mapped = match event {
                    LinuxHotkeyEvent::Pressed => DaemonEvent::HotkeyPressed,
                    LinuxHotkeyEvent::StatusChanged(status) => {
                        DaemonEvent::GlobalHotkeyStatusChanged(status)
                    }
                };
                if linux_tx.send(mapped).is_err() {
                    break;
                }
            }
        });
    }

    // IPC 事件转发线程。
    let ipc_tx = event_tx.clone();
    std::thread::spawn(move || {
        while let Ok(event) = server_events.recv() {
            if ipc_tx.send(DaemonEvent::Ipc(event)).is_err() {
                break;
            }
        }
    });
    // 托盘命令转发线程（muda 全局 channel 的消费端）。
    let tray_forward_tx = event_tx.clone();
    std::thread::spawn(move || {
        while let Ok(command) = tray_rx.recv() {
            if tray_forward_tx.send(DaemonEvent::Tray(command)).is_err() {
                break;
            }
        }
    });
    // 实时聚合 tick：100ms 一次，drain 实时缓冲并批量转发。
    let realtime_tx = event_tx.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(100));
            if realtime_tx.send(DaemonEvent::RealtimeTick).is_err() {
                break;
            }
        }
    });
    // 健康/调度 tick：1s 一次（supervisor 轮询 + profile 更新调度）。
    let poll_tx = event_tx.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(1));
            if poll_tx.send(DaemonEvent::PollTick).is_err() {
                break;
            }
        }
    });

    let mut command_buses = std::collections::HashMap::<u64, CommandBus>::new();
    let mut isolated_jobs = 0_usize;
    let mut quit = false;
    let mut deferred = std::collections::VecDeque::new();
    while !quit
        || backend.proxy_job_running
        || backend.tun_recovery_in_flight()
        || backend.rule_job.is_some()
    {
        let next = if !backend.proxy_job_running
            && !backend.tun_recovery_in_flight()
            && backend.rule_job.is_none()
        {
            deferred.pop_front()
        } else {
            None
        };
        let Ok(event) = next.map(Ok).unwrap_or_else(|| event_rx.recv()) else {
            break;
        };
        let serialized = backend.proxy_job_running
            || backend.tun_recovery_in_flight()
            || backend.rule_job.is_some();
        if (serialized
            && (matches!(event, DaemonEvent::ProviderUpdateDone { .. })
                || follows_queued_write(&event, &deferred)))
            || (backend.proxy_job_running
                && proxy_job::deferred(&event, backend.proxy_job_operation))
            || backend
                .rule_job
                .as_ref()
                .is_some_and(|job| job.deferred(&event))
        {
            // A long transaction must not accumulate periodic guard/update work.
            if !matches!(event, DaemonEvent::PollTick)
                || !deferred.iter().any(|e| matches!(e, DaemonEvent::PollTick))
            {
                deferred.push_back(event);
            }
            continue;
        }
        if backend.tun_recovery_in_flight() {
            if tun::cancels_in_flight_recovery(&event)
                && !matches!(&event, DaemonEvent::Ipc(IpcServerEvent::Request { conn_id, .. })
                    if backend.agent_connections.contains(conn_id))
            {
                // Windows session end sends TrayCommand::Quit and may terminate
                // the process before a blocked validation worker returns.
                if matches!(event, DaemonEvent::Tray(TrayCommand::Quit)) {
                    backend.record_tun_interruption_on_exit();
                }
                // The worker still owns the engine. Return it before handling the
                // user's stop request, even if a lease was acquired concurrently.
                backend.interrupt_tun_attempt();
                deferred.push_front(event);
                continue;
            }
            if tun::deferred_while_in_flight(&event) {
                if !matches!(event, DaemonEvent::PollTick)
                    || !deferred.iter().any(|e| matches!(e, DaemonEvent::PollTick))
                {
                    deferred.push_back(event);
                }
                continue;
            }
        }
        match event {
            DaemonEvent::RulesChecked(result) => {
                rule_job::finish(
                    &mut backend,
                    &server,
                    &mut command_buses,
                    &mut tray_state,
                    &event_tx,
                    &mut isolated_jobs,
                    result,
                );
            }
            DaemonEvent::ProxyCompleted(completed) => {
                proxy_job::finish(
                    &mut backend,
                    &server,
                    &mut command_buses,
                    &mut tray_state,
                    *completed,
                );
            }
            DaemonEvent::Ipc(IpcServerEvent::Connected {
                conn_id,
                protocol_version,
                maintenance,
                channel,
                agent,
                ..
            }) => {
                let client_kind = if agent { "CLI/MCP" } else { "GUI" };
                backend.log_app(
                    "info",
                    format!("{client_kind} 连接 (conn={conn_id}, protocol={protocol_version})"),
                );
                handle_daemon_connected(
                    &server,
                    &mut backend,
                    conn_id,
                    protocol_version,
                    maintenance,
                    &channel,
                    agent,
                );
            }
            DaemonEvent::Ipc(IpcServerEvent::Request { conn_id, envelope }) => {
                if matches!(envelope.request, UiRequest::SystemProxy(ref command) if !matches!(command, SystemProxyCommand::GetState))
                {
                    tray_state.invalidate_system_proxy();
                } else if tray::changes_menu(&envelope.request) {
                    tray_state.invalidate();
                }
                let proxy_state = handle_daemon_request(
                    &mut backend,
                    &server,
                    command_buses.entry(conn_id).or_default(),
                    &event_tx,
                    conn_id,
                    *envelope,
                    &mut isolated_jobs,
                );
                if let Some(state) = proxy_state {
                    tray_state.accept_system_proxy(state);
                }
            }
            DaemonEvent::Ipc(IpcServerEvent::Disconnected { conn_id }) => {
                server.close(conn_id);
                command_buses.remove(&conn_id);
                backend.optimization_connections.remove(&conn_id);
                backend.agent_connections.remove(&conn_id);
                backend
                    .pending_provider_ops
                    .retain(|(id, _), _| *id != conn_id);
            }
            DaemonEvent::GeoDownloaded {
                conn_id,
                envelope,
                kind,
                asset,
                result,
            } => {
                backend.geo_job_running = false;
                let Some(command_bus) = command_buses.get_mut(&conn_id) else {
                    if let Ok((candidate, _)) = result {
                        let _ = fs::remove_file(candidate);
                    }
                    continue;
                };
                let result = result.and_then(|(candidate, digest)| {
                    backend.optimization.invalidate();
                    let result = backend.apply_geo_candidate(kind, &asset, &candidate, &digest);
                    let _ = fs::remove_file(candidate);
                    result.map(|()| AppCommandResult {
                        output: AppCommandOutput::None,
                        summary: "Geo data updated".into(),
                    })
                });
                let UiRequest::Profile(request) = &envelope.request else {
                    unreachable!("Geo updates are profile commands");
                };
                let response = UiResponse::Profile {
                    request: request.clone(),
                    result,
                };
                command_bus.complete(
                    envelope.operation_id,
                    envelope.request.risk(),
                    response_succeeded(&response),
                    envelope.operation_index + 1 == envelope.operation_len,
                );
                let _ = server.send(
                    conn_id,
                    ClientMessage::Response(Box::new(UiResponseEnvelope::for_request(
                        &envelope, response,
                    ))),
                );
            }
            DaemonEvent::TapDownloaded {
                conn_id,
                envelope,
                version,
                result,
            } => {
                backend.geo_job_running = false;
                let Some(command_bus) = command_buses.get_mut(&conn_id) else {
                    if let Ok(crate::tap::sidecar::TapCoreDownloadOutcome::Downloaded {
                        staging_dir,
                        ..
                    }) = result
                    {
                        let _ = fs::remove_dir_all(staging_dir);
                    }
                    continue;
                };
                let result = result.and_then(|outcome| {
                    backend.optimization.invalidate();
                    backend
                        .apply_tap_update(outcome)
                        .map(crate::tap::TapCommandOutput::CoreUpdate)
                });
                tray_state.invalidate();
                let response = UiResponse::Tap {
                    request: crate::tap::TapCommand::UpdateCore { version },
                    result,
                };
                finish_queued_ipc_operation(
                    &mut backend,
                    &server,
                    command_bus,
                    &event_tx,
                    conn_id,
                    envelope,
                    response,
                    &mut isolated_jobs,
                );
            }
            DaemonEvent::MihomoDownloaded {
                conn_id,
                envelope,
                version,
                result,
            } => {
                backend.geo_job_running = false;
                let Some(command_bus) = command_buses.get_mut(&conn_id) else {
                    if let Ok(candidate) = result {
                        let _ = fs::remove_file(candidate.binary);
                    }
                    continue;
                };
                if backend.engine.is_some()
                    && let Some(id) = backend
                        .profiles
                        .selected()
                        .filter(|id| backend.is_composed(id))
                        .cloned()
                    && let Ok(candidate) = result
                {
                    rule_job::start_upgrade(
                        &mut backend,
                        &event_tx,
                        id,
                        candidate,
                        version,
                        rule_job::Origin::Ipc {
                            conn_id,
                            envelope: Box::new(envelope),
                        },
                    );
                    continue;
                }
                let result = result.and_then(|candidate| {
                    backend.optimization.invalidate();
                    let applied = backend.apply_mihomo_candidate(candidate, version.clone());
                    applied.map(|version| AppCommandResult {
                        output: AppCommandOutput::MihomoUpdated { version },
                        summary: "Mihomo update installed".into(),
                    })
                });
                if result.is_ok() {
                    tray_state.invalidate();
                }
                let response = UiResponse::Profile {
                    request: AppCommand::UpdateMihomo { version },
                    result,
                };
                finish_queued_ipc_operation(
                    &mut backend,
                    &server,
                    command_bus,
                    &event_tx,
                    conn_id,
                    envelope,
                    response,
                    &mut isolated_jobs,
                );
            }
            DaemonEvent::UpdateChecked {
                target,
                conn_id,
                envelope,
                result,
            } => {
                let Some(command_bus) = command_buses.get_mut(&conn_id) else {
                    continue;
                };
                let response = UiResponse::Profile {
                    request: AppCommand::CheckUpdate { target },
                    result: result.map(|status| AppCommandResult {
                        output: AppCommandOutput::UpdateChecked(status),
                        summary: "Application update status loaded".into(),
                    }),
                };
                finish_queued_ipc_operation(
                    &mut backend,
                    &server,
                    command_bus,
                    &event_tx,
                    conn_id,
                    envelope,
                    response,
                    &mut isolated_jobs,
                );
            }
            DaemonEvent::AppUpdateStaged {
                version,
                conn_id,
                envelope,
                result,
            } => {
                backend.geo_job_running = false;
                let Some(command_bus) = command_buses.get_mut(&conn_id) else {
                    continue;
                };
                let result = result.and_then(|staged| {
                    if backend.settings.get().update_channel != staged.channel {
                        return Err(AppError::new(
                            ErrorCode::Conflict,
                            "Update channel changed. Check for updates again.",
                        ));
                    }
                    backend.optimization.invalidate();
                    backend.record_update_resume(&version)?;
                    backend.pending_install = Some(staged);
                    backend.quit_requested = true;
                    Ok(AppCommandResult {
                        output: AppCommandOutput::ApplicationUpdated {
                            version: version.clone(),
                            restart_required: false,
                        },
                        summary: "Restarting to finish the verified update".into(),
                    })
                });
                let response = UiResponse::Profile {
                    request: AppCommand::UpdateApplication { version },
                    result,
                };
                finish_queued_ipc_operation(
                    &mut backend,
                    &server,
                    command_bus,
                    &event_tx,
                    conn_id,
                    envelope,
                    response,
                    &mut isolated_jobs,
                );
            }
            DaemonEvent::RemoteProfileFetched {
                origin,
                job,
                result,
            } => {
                backend.update_scheduler.finish(&job.id);
                match origin {
                    ProfileFetchOrigin::Ipc { conn_id, envelope } => {
                        let Some(command_bus) = command_buses.get_mut(&conn_id) else {
                            backend
                                .pending_provider_ops
                                .remove(&(conn_id, envelope.operation_id));
                            continue;
                        };
                        let commit = if backend.optimization.verifying() {
                            Err(crate::optimization::error("optimization.verifying"))
                        } else {
                            backend.commit_remote_profile_update(&job.id, result)
                        };
                        if commit.is_ok() {
                            tray_state.invalidate();
                        }
                        let response = UiResponse::Profile {
                            request: AppCommand::UpdateRemoteProfile { id: job.id },
                            result: commit,
                        };
                        finish_queued_ipc_operation(
                            &mut backend,
                            &server,
                            command_bus,
                            &event_tx,
                            conn_id,
                            *envelope,
                            response,
                            &mut isolated_jobs,
                        );
                    }
                    ProfileFetchOrigin::Tray => {
                        let commit = if backend.optimization.verifying() {
                            Err(crate::optimization::error("optimization.verifying"))
                        } else {
                            backend.commit_remote_profile_update(&job.id, result)
                        };
                        if commit.is_ok() {
                            tray_state.invalidate();
                        }
                        tray::finish_profile_update(&mut backend, &server, job.id, commit);
                    }
                    ProfileFetchOrigin::Scheduled => {
                        if backend.optimization.verifying() {
                            continue;
                        }
                        match backend.commit_remote_profile_update(&job.id, result) {
                            Ok(_) => {
                                tray_state.invalidate();
                                tray::send_response(
                                    &server,
                                    backend.execute(UiRequest::Profile(AppCommand::ListProfiles)),
                                );
                            }
                            Err(error) => {
                                let message = backend.redact_text(&error.message);
                                backend.log_app(
                                    "warning",
                                    format!("订阅自动更新失败（{}）: {message}", job.id.as_str()),
                                );
                            }
                        }
                    }
                }
            }
            DaemonEvent::RemoteProfileImported {
                conn_id,
                envelope,
                id,
                name,
                url,
                update_policy,
                user_agent,
                result,
            } => {
                let Some(command_bus) = command_buses.get_mut(&conn_id) else {
                    backend
                        .pending_provider_ops
                        .remove(&(conn_id, envelope.operation_id));
                    continue;
                };
                let commit = if backend.optimization.verifying() {
                    Err(crate::optimization::error("optimization.verifying"))
                } else {
                    result.and_then(|fetched| {
                        let now = unix_timestamp()?;
                        let mut profile = Profile::new(
                            id.clone(),
                            &name,
                            crate::domain::ProfileSource::Remote { url: url.clone() },
                            update_policy.clone(),
                            now,
                            user_agent.clone(),
                        )?;
                        profile.subscription = fetched.subscription;
                        backend.profiles.import(profile, &fetched.yaml)?;
                        backend.optimization.invalidate();
                        backend.refresh_sensitive_values();
                        Ok(AppCommandResult {
                            output: AppCommandOutput::None,
                            summary: "Profile command completed".into(),
                        })
                    })
                };
                if commit.is_ok() {
                    tray_state.invalidate();
                }
                let response = UiResponse::Profile {
                    request: AppCommand::ImportRemoteProfile {
                        id,
                        name,
                        url,
                        update_policy,
                        user_agent,
                    },
                    result: commit,
                };
                finish_queued_ipc_operation(
                    &mut backend,
                    &server,
                    command_bus,
                    &event_tx,
                    conn_id,
                    envelope,
                    response,
                    &mut isolated_jobs,
                );
            }
            DaemonEvent::WorkerDone {
                conn_id,
                envelope,
                mut response,
            } => {
                backend.order_proxy_groups(&mut response);
                isolated_jobs = isolated_jobs.saturating_sub(1);
                let risk = envelope.request.risk();
                let last_in_operation = envelope.operation_index + 1 == envelope.operation_len;
                let Some(command_bus) = command_buses.get_mut(&conn_id) else {
                    continue;
                };
                command_bus.complete(
                    envelope.operation_id,
                    risk,
                    response_succeeded(&response),
                    last_in_operation,
                );
                let _ = server.send(
                    conn_id,
                    ClientMessage::Response(Box::new(UiResponseEnvelope::for_request(
                        &envelope, *response,
                    ))),
                );
            }
            DaemonEvent::ProviderUpdateDone {
                conn_id,
                envelope,
                response,
            } => {
                if response_succeeded(&response) {
                    tray_state.invalidate();
                }
                if let Some(command_bus) = command_buses.get_mut(&conn_id) {
                    finish_provider_update(
                        &mut backend,
                        &server,
                        command_bus,
                        &event_tx,
                        conn_id,
                        envelope,
                        *response,
                        &mut isolated_jobs,
                    );
                } else {
                    backend.provider_update_jobs = backend.provider_update_jobs.saturating_sub(1);
                    backend
                        .pending_provider_ops
                        .remove(&(conn_id, envelope.operation_id));
                }
            }
            // 全局快捷键按下 = 托盘"Show Verge"：唤醒主 GUI 或拉起 GUI 进程。
            DaemonEvent::Tray(TrayCommand::ShowMainWindow) => {
                show_main_window(&server);
            }
            #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
            DaemonEvent::HotkeyPressed => {
                show_main_window(&server);
            }
            #[cfg(target_os = "linux")]
            DaemonEvent::GlobalHotkeyStatusChanged(status) => {
                let changed = backend.global_hotkey_status != status;
                backend.global_hotkey_status = status.clone();
                if changed {
                    let lang = crate::i18n::Lang::from_code(&backend.settings.get().language);
                    match status.state {
                        crate::domain::GlobalHotkeyState::PermissionDenied => {
                            let msg = crate::i18n::tr(lang, "settings.global_hotkey.status.denied");
                            backend.log_app("warning", msg);
                            let mut notifier = crate::platform::MacNotifier::new(ProcessRunner);
                            let _ =
                                notifier.notify(crate::identity::AppChannel::current().name(), msg);
                        }
                        crate::domain::GlobalHotkeyState::Unsupported => {
                            let msg =
                                crate::i18n::tr(lang, "settings.global_hotkey.status.unsupported");
                            backend.log_app("warning", msg);
                            let mut notifier = crate::platform::MacNotifier::new(ProcessRunner);
                            let _ =
                                notifier.notify(crate::identity::AppChannel::current().name(), msg);
                        }
                        crate::domain::GlobalHotkeyState::Failed => {
                            let sanitized_detail = status.detail.as_deref().map(|err| {
                                err.chars()
                                    .map(|ch| if ch.is_control() { ' ' } else { ch })
                                    .collect::<String>()
                            });
                            let msg = sanitized_detail
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map_or_else(
                                    || {
                                        crate::i18n::tr(
                                            lang,
                                            "settings.global_hotkey.status.failed",
                                        )
                                        .to_owned()
                                    },
                                    |err| {
                                        crate::i18n::fmt(
                                            lang,
                                            "settings.global_hotkey.status.failed_detail",
                                            &[("error", err)],
                                        )
                                    },
                                );
                            backend.log_app("error", &msg);
                            let mut notifier = crate::platform::MacNotifier::new(ProcessRunner);
                            let _ = notifier
                                .notify(crate::identity::AppChannel::current().name(), &msg);
                        }
                        _ => {}
                    }
                    server.broadcast_gui_realtime(RealtimeEvent::GlobalHotkeyStatus(status));
                }
            }
            DaemonEvent::Tray(TrayCommand::Quit) => {
                backend.log_app("info", "收到托盘退出请求，正在清理系统状态");
                backend.cancel_tun_recovery_on_exit();
                quit = true;
            }
            DaemonEvent::Tray(TrayCommand::SetSystemProxy {
                request_id,
                enabled,
            }) => {
                tray_state.invalidate_system_proxy();
                let command = SystemProxyCommand::SetEnabled { enabled };
                if let Err(error) = proxy_job::start(
                    &mut backend,
                    command.clone(),
                    proxy_job::Origin::Tray(request_id),
                    &event_tx,
                ) {
                    proxy_job::respond(
                        &mut backend,
                        &server,
                        &mut command_buses,
                        &mut tray_state,
                        proxy_job::Origin::Tray(request_id),
                        command,
                        Err(error),
                    );
                }
            }
            DaemonEvent::Tray(TrayCommand::UpdateCurrentProfile) => {
                let claimed = (|| {
                    if backend.optimization.verifying() {
                        return Err(crate::optimization::error("optimization.verifying"));
                    }
                    let id =
                        backend.profiles.selected().cloned().ok_or_else(|| {
                            AppError::new(ErrorCode::NotFound, "no active profile")
                        })?;
                    backend
                        .update_scheduler
                        .claim_manual(&backend.profiles, &id)
                })();
                match claimed {
                    Ok(job) => spawn_remote_profile_fetch(job, ProfileFetchOrigin::Tray, &event_tx),
                    Err(error) => tray::notify_error(&mut backend, &error),
                }
            }
            DaemonEvent::Tray(command) => {
                tray_state.invalidate();
                let selection = match &command {
                    TrayCommand::SelectProfile(id) => Some(id),
                    TrayCommand::RestartCore => backend.profiles.selected(),
                    _ => None,
                };
                if let Some(id) = selection.filter(|id| backend.is_composed(id)).cloned() {
                    rule_job::start(
                        &mut backend,
                        &event_tx,
                        &AppCommand::SelectProfile { id: id.clone() },
                        crate::domain::CommandContext {
                            actor: crate::domain::CommandActor::Tray,
                            approval: None,
                        },
                        rule_job::Origin::Tray(id),
                    );
                } else if let Some(state) = tray::execute(&mut backend, &server, command) {
                    tray_state.accept_system_proxy(state);
                }
            }
            DaemonEvent::TrayRefreshed(result) => {
                tray_state.accept(*result, &server);
            }
            DaemonEvent::McpTask(task) => {
                mcp::handle_task(&mut backend, &server, &mut tray_state, &event_tx, *task);
            }
            DaemonEvent::McpCommit(commit) => {
                mcp::handle_commit(&mut backend, &server, &mut tray_state, *commit);
            }
            DaemonEvent::NodeRoutesCompared(result) => {
                if let Ok(rows) = &result
                    && let Err(error) = backend.profiles.save_route_comparison(rows.clone())
                {
                    backend.log_app("error", format!("保存线路指标失败: {}", error.message));
                }
                server.broadcast_gui_realtime(RealtimeEvent::NodeRoutesCompared(result));
            }
            DaemonEvent::NodeProbeCompleted { items, batch_error } => {
                backend.handle_node_probe_completed(&items, batch_error.as_deref());
                let revision = backend.profiles.nodes().revision();
                server
                    .broadcast_gui_realtime(RealtimeEvent::NodeProbeCompleted { revision, items });
            }
            DaemonEvent::NodeDelayCompleted { items, metrics } => {
                let observations: Vec<crate::config::NodeMetricsEntry> = metrics
                    .into_iter()
                    .filter(|(is_manual, entry)| {
                        !is_manual || backend.profiles.nodes().get(&entry.node_id).is_some()
                    })
                    .map(|(_, entry)| entry)
                    .collect();
                if !observations.is_empty()
                    && let Err(error) = backend.profiles.record_node_metrics_batch(observations)
                {
                    backend.log_app("error", format!("保存节点延迟指标失败: {}", error.message));
                }
                server.broadcast_gui_realtime(RealtimeEvent::NodeDelayCompleted { items });
            }
            DaemonEvent::McpActivity(entry) => {
                server.broadcast_gui_realtime(RealtimeEvent::McpActivity(entry));
            }
            DaemonEvent::McpAuthPending(request) => {
                server.broadcast_gui_realtime(RealtimeEvent::McpAuthPending(request));
            }
            DaemonEvent::McpClientsUpdated(clients) => {
                server.broadcast_gui_realtime(RealtimeEvent::McpClientsUpdated(clients));
            }
            DaemonEvent::TunRecoveryAttemptDone(completion) => {
                match backend.finish_tun_recovery_attempt(*completion, Instant::now()) {
                    tun::TunRecoveryOutcome::None | tun::TunRecoveryOutcome::RetryScheduled => {}
                    tun::TunRecoveryOutcome::Recovered(settings) => {
                        tray_state.invalidate();
                        tray::send_response(
                            &server,
                            UiResponse::Runtime {
                                request: RuntimeCommand::GetNetworkSettings,
                                result: Ok(crate::domain::RuntimeCommandResult {
                                    output: RuntimeCommandOutput::NetworkSettings(settings),
                                    summary: "TUN recovered".into(),
                                }),
                            },
                        );
                        server.broadcast_gui_realtime(RealtimeEvent::TunFailureAlert(None));
                    }
                    tun::TunRecoveryOutcome::Exhausted {
                        alert,
                        network_settings,
                    } => {
                        tray_state.invalidate();
                        if let Some(settings) = network_settings {
                            tray::send_response(
                                &server,
                                UiResponse::Runtime {
                                    request: RuntimeCommand::GetNetworkSettings,
                                    result: Ok(crate::domain::RuntimeCommandResult {
                                        output: RuntimeCommandOutput::NetworkSettings(settings),
                                        summary: "TUN disabled after recovery failure".into(),
                                    }),
                                },
                            );
                        }
                        server.broadcast_gui_realtime(RealtimeEvent::TunFailureAlert(Some(
                            alert.clone(),
                        )));
                        backend.notify_tun_recovery_failed(&alert);
                    }
                }
            }
            DaemonEvent::RealtimeTick => {
                #[cfg(target_os = "macos")]
                {
                    let now = Instant::now();
                    network_coalescer.ingest(now, &network_watch.signal);
                    if !serialized
                        && !quit
                        && !backend.quit_requested
                        && !backend.restart_requested
                        && let Some(reason) = network_coalescer.take_ready(now)
                    {
                        backend.mark_network_change_triggered(reason);
                        server.broadcast_gui_realtime(RealtimeEvent::NetworkChanged);
                        let _ = event_tx.send(DaemonEvent::PollTick);
                    }
                }
                let revision = backend.optimization.revision();
                for (&conn, seen) in &mut backend.optimization_connections {
                    if *seen != revision {
                        let response = UiResponse::Optimization {
                            command: crate::optimization::Command::GetState,
                            result: Ok(backend.optimization.snapshot()),
                        };
                        if server
                            .send(
                                conn,
                                ClientMessage::Response(Box::new(UiResponseEnvelope::realtime(
                                    response,
                                ))),
                            )
                            .is_ok()
                        {
                            *seen = revision;
                        }
                    }
                }
                let events = backend.drain_realtime_events();
                if !events.is_empty() {
                    backend.optimization.observe_batch(&events);
                    server.broadcast_realtime(&events);
                }
            }
            DaemonEvent::PollTick => {
                if let Some((errors, connections)) = backend.optimization.poll_scheduled() {
                    let mut context = backend.optimization_context();
                    context.errors = errors;
                    context.connections = connections;
                    backend.optimization.start_scheduled_check(context);
                }
                if backend.optimization.poll_failover_due() {
                    let context = backend.optimization_context();
                    backend.optimization.start_failover_cycle(context);
                }
                let scene_outcome = backend.poll_network_scenes();
                if scene_outcome.status_changed || scene_outcome.applied {
                    let response = UiResponse::Profile {
                        request: AppCommand::GetApplicationSettings,
                        result: Ok(AppCommandResult {
                            output: AppCommandOutput::ApplicationSettings(Box::new(
                                backend.settings_snapshot(),
                            )),
                            summary: "Network scene applied".into(),
                        }),
                    };
                    tray::send_response(&server, response);
                }
                if scene_outcome.applied {
                    tray_state.invalidate();
                    if backend.engine.is_some() {
                        let mode_response =
                            backend.execute(UiRequest::Runtime(RuntimeCommand::GetMode));
                        if response_succeeded(&mode_response) {
                            tray::send_response(&server, mode_response);
                        }
                        let mut proxies_response =
                            backend.execute(UiRequest::Runtime(RuntimeCommand::ListProxyGroups));
                        backend.order_proxy_groups(&mut proxies_response);
                        if response_succeeded(&proxies_response) {
                            tray::send_response(&server, proxies_response);
                        }
                    }
                    if scene_outcome.system_proxy_changed {
                        tray_state.invalidate_system_proxy();
                        let proxy_response =
                            backend.execute(UiRequest::SystemProxy(SystemProxyCommand::GetState));
                        if let Some(state) = tray::response_system_proxy(&proxy_response) {
                            tray_state.accept_system_proxy(state);
                        }
                        tray::send_response(&server, proxy_response);
                    }
                }
                match backend.poll_at(Instant::now()) {
                    Ok(tun::TunPollAction::None) => {}
                    Ok(tun::TunPollAction::RecoveryScheduled) => {
                        tray_state.invalidate();
                    }
                    Ok(tun::TunPollAction::LaunchRecoveryAttempt) => {
                        backend.spawn_tun_recovery_attempt(&event_tx);
                    }
                    Err(error) => {
                        backend.log_app("error", format!("内核轮询失败: {}", error.message));
                        backend.fail_runtime(error);
                        tray_state.invalidate();
                    }
                }
                match backend.claim_due_profile_updates() {
                    Ok(jobs) => {
                        for job in jobs {
                            spawn_remote_profile_fetch(
                                job,
                                ProfileFetchOrigin::Scheduled,
                                &event_tx,
                            );
                        }
                    }
                    Err(error) => {
                        backend.log_app(
                            "warning",
                            format!("调度订阅自动更新失败: {}", error.message),
                        );
                    }
                }
                if let Some(result) = backend.guard_system_proxy() {
                    if let Err(error) = &result {
                        backend.log_app("error", format!("系统代理守卫: {}", error.message));
                    }
                    tray_state.invalidate_system_proxy();
                    if let Ok(result) = &result {
                        tray_state.accept_system_proxy(result.state.clone());
                    }
                    tray::send_response(
                        &server,
                        UiResponse::SystemProxy {
                            request: SystemProxyCommand::GetState,
                            result,
                        },
                    );
                }
            }
        }
        // 重启或退出请求已受理：随本次事件一起收尾退出。
        if quit || backend.restart_requested || backend.quit_requested {
            if let Some(job) = &backend.rule_job {
                job.cancel();
            }
            tray_updates.begin_shutdown();
            quit = true;
        } else {
            tray_state.publish(&backend, |snapshot| tray_updates.send(snapshot));
            if !backend.proxy_job_running {
                tray_state.refresh(&backend, &event_tx);
            }
        }
    }
    backend.optimization.cancel();
    // 立刻通知已连接的 GUI 关闭窗口退出，再执行后台代理恢复与内核停机。
    server.disconnect_clients();
    if backend.pending_install.is_none() {
        backend.clear_update_resume();
    }
    backend.shutdown();
    let ipc_started = Instant::now();
    server.shutdown();
    backend.log_app(
        "info",
        format!(
            "Shutdown ipc: elapsed_ms={}",
            ipc_started.elapsed().as_millis()
        ),
    );
    backend.hotkey_sync.take();
    #[cfg(target_os = "macos")]
    network_watch.release();
    let installed = backend
        .pending_install
        .take()
        .and_then(|pending| match pending.apply() {
            Ok(install) => Some(install),
            Err(error) => {
                backend.clear_update_resume();
                eprintln!("Verge update failed: {}", error.message);
                let _ = crate::platform::MacNotifier::new(ProcessRunner)
                    .notify("Verge", &error.message);
                backend.restart_requested = true;
                None
            }
        });
    finish_shutdown(backend.restart_requested, installed);
}

/// 托盘"显示 Verge"与守护侧全局快捷键共用：有主 GUI 则激活其窗口，
/// 否则拉起新的 GUI 进程（它会经 IPC 连接本守护）。
fn show_main_window(server: &Arc<IpcServer>) {
    if let Some(primary) = server.primary() {
        if server.send(primary, ClientMessage::ActivateWindow).is_ok() {
            return;
        }
        server.release_primary(primary);
    }
    if let Err(error) = spawn_gui_process() {
        eprintln!("failed to show Verge: {error}");
        let _ = crate::platform::MacNotifier::new(ProcessRunner).notify(
            crate::identity::AppChannel::current().name(),
            &error.to_string(),
        );
    }
}

/// 新连接完成握手后的处理：版本校验、主实例裁定、初始快照。
fn handle_daemon_connected(
    server: &Arc<IpcServer>,
    backend: &mut Backend,
    conn_id: u64,
    protocol_version: u32,
    maintenance: bool,
    channel: &str,
    agent: bool,
) {
    if protocol_version != PROTOCOL_VERSION {
        let _ = server.send(
            conn_id,
            ClientMessage::Closed {
                reason: format!(
                    "protocol version mismatch: daemon={PROTOCOL_VERSION}, client={protocol_version}"
                ),
            },
        );
        server.close(conn_id);
        return;
    }
    if channel != backend.config.channel.id()
        || (maintenance && !backend.config.channel.is_dev())
        || (maintenance && agent)
    {
        let _ = server.send(
            conn_id,
            ClientMessage::Closed {
                reason:
                    "daemon belongs to a different app channel or does not support Dev maintenance"
                        .into(),
            },
        );
        server.close(conn_id);
        return;
    }
    if agent {
        backend.agent_connections.insert(conn_id);
    } else if !maintenance && !server.try_claim_primary(conn_id) {
        if let Some(primary) = server.primary() {
            let _ = server.send(primary, ClientMessage::ActivateWindow);
        }
        let _ = server.send(conn_id, ClientMessage::Duplicate);
        server.close(conn_id);
        return;
    }
    backend.sync_supervisor_logs();
    let initial = backend.initial_snapshot();
    // The primary GUI just received these App events in its welcome snapshot.
    // Agent and maintenance connections must not consume the GUI's live queue.
    if !agent && !maintenance {
        backend.app_log_buffer.clear();
    }
    let _ = server.send(
        conn_id,
        ClientMessage::Welcome {
            protocol_version: PROTOCOL_VERSION,
            initial: Box::new(initial),
        },
    );
}

/// Server-side allowlist of commands permitted over `agent: true` (CLI / MCP) IPC connections.
/// High-risk host/app operations (helper install/uninstall, system proxy toggle, TUN/core network
/// mutation, profile deletion, app update/quit, script execution, optimization writes) are
/// explicitly excluded and rejected regardless of any client-supplied approval grant.
fn is_agent_allowed(request: &UiRequest) -> bool {
    matches!(
        request,
        UiRequest::Profile(
            AppCommand::GetApplicationSettings
                | AppCommand::GetRuntimeSettings
                | AppCommand::GetCoreNetworkSettings
                | AppCommand::GetHelperStatus
                | AppCommand::ListProfiles
                | AppCommand::GetMergeConfig
                | AppCommand::PreviewMergeDiff { .. }
                | AppCommand::PreviewPinConnectionRule { .. }
                | AppCommand::AuditRuntimeConfig
                | AppCommand::GetRecentLogs { .. }
                | AppCommand::PinConnectionRule { .. }
                | AppCommand::UpdateMergeConfig { .. }
        ) | UiRequest::Runtime(
            RuntimeCommand::GetVersion
                | RuntimeCommand::GetMode
                | RuntimeCommand::ListProxyGroups
                | RuntimeCommand::ListRules
                | RuntimeCommand::ListProviders
                | RuntimeCommand::ListConnections
                | RuntimeCommand::GetNetworkSettings
                | RuntimeCommand::TestProxyDelay { .. }
                | RuntimeCommand::SelectProxy { .. }
                | RuntimeCommand::SetMode { .. }
        ) | UiRequest::SystemProxy(SystemProxyCommand::GetState)
            | UiRequest::Optimization(crate::optimization::Command::GetState)
    )
}

fn infer_core_log_level(line: &crate::mihomo::CoreLogLine) -> &'static str {
    let lower = line.message.to_ascii_lowercase();
    if lower.contains("level=error") || lower.contains("level=fatal") || lower.contains("[error]") {
        "error"
    } else if lower.contains("level=warning")
        || lower.contains("level=warn")
        || lower.contains("[warn")
    {
        "warning"
    } else if lower.contains("level=debug") || lower.contains("[debug]") {
        "debug"
    } else if matches!(line.stream, crate::mihomo::LogStream::Stderr) {
        "warning"
    } else {
        "info"
    }
}

fn daemon_log_meets_level(level: &str, minimum: &str) -> bool {
    let rank = |value: &str| match value.trim().to_ascii_lowercase().as_str() {
        "debug" => 0,
        "info" => 1,
        "warn" | "warning" => 2,
        "error" => 3,
        _ => 1,
    };
    rank(level) >= rank(minimum)
}

/// 处理一条 IPC 请求：隔离执行或同步执行，响应回给发起连接。
fn handle_daemon_request(
    backend: &mut Backend,
    server: &Arc<IpcServer>,
    command_bus: &mut CommandBus,
    event_tx: &Sender<DaemonEvent>,
    conn_id: u64,
    mut envelope: UiRequestEnvelope,
    isolated_jobs: &mut usize,
) -> Option<crate::domain::SystemProxyState> {
    // A rejected Hello may already have pipelined requests in the event queue.
    if !server.is_connected(conn_id) {
        return None;
    }
    if !matches!(
        envelope.request,
        UiRequest::Profile(AppCommand::QuitApplication)
    ) && let Some(queued) = backend
        .pending_provider_ops
        .get_mut(&(conn_id, envelope.operation_id))
    {
        queued.push(envelope);
        return None;
    }
    let is_agent_conn = backend.agent_connections.contains(&conn_id);
    if is_agent_conn {
        envelope.context.actor = crate::domain::CommandActor::Agent;
        if !is_agent_allowed(&envelope.request) {
            let response = failed_response(
                envelope.request.clone(),
                AppError::new(
                    ErrorCode::PermissionDenied,
                    "this command is not permitted on CLI/MCP agent connections",
                ),
            );
            let _ = server.send(
                conn_id,
                ClientMessage::Response(Box::new(UiResponseEnvelope::for_request(
                    &envelope, response,
                ))),
            );
            return None;
        }
        if let UiRequest::Profile(AppCommand::UpdateMergeConfig { yaml }) = &envelope.request
            && let Err(error) = backend.profiles.validate_agent_merge_update(yaml)
        {
            let response = failed_response(envelope.request.clone(), error);
            let _ = server.send(
                conn_id,
                ClientMessage::Response(Box::new(UiResponseEnvelope::for_request(
                    &envelope, response,
                ))),
            );
            return None;
        }
    }
    let request = envelope.request.clone();
    if matches!(request, UiRequest::Optimization(_)) {
        let agent_read_only = matches!(
            request,
            UiRequest::Optimization(crate::optimization::Command::GetState)
        ) && envelope.context.actor == crate::domain::CommandActor::Agent;
        if !agent_read_only && envelope.context.actor != crate::domain::CommandActor::UserInterface
        {
            let response = failed_response(
                request,
                crate::optimization::error("optimization.user_only"),
            );
            let _ = server.send(
                conn_id,
                ClientMessage::Response(Box::new(UiResponseEnvelope::for_request(
                    &envelope, response,
                ))),
            );
            return None;
        }
        if !agent_read_only {
            backend
                .optimization_connections
                .entry(conn_id)
                .or_insert(u64::MAX);
        }
    }
    let risk = request.risk();
    let last_in_operation = envelope.operation_index + 1 == envelope.operation_len;
    if backend.optimization.verifying()
        && risk != crate::domain::CommandRisk::ReadOnly
        && !matches!(
            request,
            UiRequest::Optimization(_)
                | UiRequest::NetworkTest(_)
                | UiRequest::Profile(
                    AppCommand::QuitApplication | AppCommand::SaveNetworkTestCache { .. }
                )
        )
    {
        let response = failed_response(
            request,
            crate::optimization::error("optimization.verifying"),
        );
        let _ = server.send(
            conn_id,
            ClientMessage::Response(Box::new(UiResponseEnvelope::for_request(
                &envelope, response,
            ))),
        );
        return None;
    }
    if let UiRequest::Profile(command) = &request
        && rule_job::required(backend, command)
    {
        if let Err(error) = command_bus.authorize(envelope.operation_id, envelope.context, risk) {
            command_bus.complete(envelope.operation_id, risk, false, last_in_operation);
            let _ = server.send(
                conn_id,
                ClientMessage::Response(Box::new(UiResponseEnvelope::for_request(
                    &envelope,
                    failed_response(request, error),
                ))),
            );
            return None;
        }
        if !last_in_operation {
            backend
                .pending_provider_ops
                .entry((conn_id, envelope.operation_id))
                .or_default();
        }
        rule_job::start(
            backend,
            event_tx,
            command,
            envelope.context,
            rule_job::Origin::Ipc {
                conn_id,
                envelope: Box::new(envelope),
            },
        );
        return None;
    }
    if let UiRequest::Profile(
        command @ (AppCommand::UpdateGeoData { .. } | AppCommand::ImportGeoData { .. }),
    ) = &request
    {
        let prepare = command_bus
            .authorize(envelope.operation_id, envelope.context, risk)
            .and_then(|()| {
                if backend.geo_job_running {
                    return Err(AppError::new(
                        ErrorCode::Conflict,
                        "A Geo update is already running",
                    ));
                }
                let (kind, local) = match command {
                    AppCommand::ImportGeoData { source } => {
                        let path = PathBuf::from(source);
                        (crate::application::geodata::import_kind(&path)?, Some(path))
                    }
                    AppCommand::UpdateGeoData { kind } => (*kind, None),
                    _ => unreachable!(),
                };
                let (asset, _) = backend.geo_update_target(kind)?;
                Ok((kind, asset, local))
            });
        match prepare {
            Err(error) => {
                command_bus.complete(envelope.operation_id, risk, false, last_in_operation);
                let _ = server.send(
                    conn_id,
                    ClientMessage::Response(Box::new(UiResponseEnvelope::for_request(
                        &envelope,
                        failed_response(request, error),
                    ))),
                );
            }
            Ok((kind, asset, local)) => {
                backend.geo_job_running = true;
                let staging = backend.config.paths().updates_dir().join("geodata");
                let local_proxy = backend.local_proxy_url();
                let tx = event_tx.clone();
                std::thread::spawn(move || {
                    use crate::application::geodata;
                    let result = match local {
                        Some(path) => geodata::import_geo_candidate(&path, asset, &staging),
                        None => geo_download_fetcher(local_proxy).and_then(|mut fetcher| {
                            geodata::download_geo_candidate(&mut fetcher, asset, &staging)
                        }),
                    };
                    let _ = tx.send(DaemonEvent::GeoDownloaded {
                        conn_id,
                        envelope,
                        kind,
                        asset: asset.into(),
                        result,
                    });
                });
            }
        }
        return None;
    }
    if let UiRequest::Profile(AppCommand::UpdateRemoteProfile { id }) = &request {
        let id = id.clone();
        let prepare = command_bus
            .authorize(envelope.operation_id, envelope.context, risk)
            .and_then(|()| backend.check_dev_request(&request))
            .and_then(|()| {
                backend
                    .update_scheduler
                    .claim_manual(&backend.profiles, &id)
            });
        match prepare {
            Err(error) => {
                command_bus.complete(envelope.operation_id, risk, false, last_in_operation);
                let _ = server.send(
                    conn_id,
                    ClientMessage::Response(Box::new(UiResponseEnvelope::for_request(
                        &envelope,
                        failed_response(request, error),
                    ))),
                );
            }
            Ok(job) => {
                if !last_in_operation {
                    backend
                        .pending_provider_ops
                        .entry((conn_id, envelope.operation_id))
                        .or_default();
                }
                spawn_remote_profile_fetch(
                    job,
                    ProfileFetchOrigin::Ipc {
                        conn_id,
                        envelope: Box::new(envelope),
                    },
                    event_tx,
                );
            }
        }
        return None;
    }
    if let UiRequest::Profile(AppCommand::ImportRemoteProfile {
        id,
        name,
        url,
        update_policy,
        user_agent,
    }) = &request
    {
        let id = id.clone();
        let name = name.clone();
        let url = url.clone();
        let update_policy = update_policy.clone();
        let user_agent = user_agent.clone();
        let prepare = command_bus
            .authorize(envelope.operation_id, envelope.context, risk)
            .and_then(|()| backend.check_dev_request(&request))
            .and_then(|()| {
                if backend.profiles.list().iter().any(|item| item.id == id) {
                    return Err(AppError::new(ErrorCode::Conflict, "profile already exists"));
                }
                let now = unix_timestamp()?;
                Profile::new(
                    id.clone(),
                    &name,
                    crate::domain::ProfileSource::Remote { url: url.clone() },
                    update_policy.clone(),
                    now,
                    user_agent.clone(),
                )
                .map(|_| ())
            });
        match prepare {
            Err(error) => {
                command_bus.complete(envelope.operation_id, risk, false, last_in_operation);
                let _ = server.send(
                    conn_id,
                    ClientMessage::Response(Box::new(UiResponseEnvelope::for_request(
                        &envelope,
                        failed_response(request, error),
                    ))),
                );
            }
            Ok(()) => {
                if !last_in_operation {
                    backend
                        .pending_provider_ops
                        .entry((conn_id, envelope.operation_id))
                        .or_default();
                }
                let tx = event_tx.clone();
                std::thread::spawn(move || {
                    let result = profile_worker_fetcher()
                        .and_then(|mut fetcher| fetcher.fetch(&url, user_agent.as_deref()));
                    let _ = tx.send(DaemonEvent::RemoteProfileImported {
                        conn_id,
                        envelope,
                        id,
                        name,
                        url,
                        update_policy,
                        user_agent,
                        result,
                    });
                });
            }
        }
        return None;
    }
    if let UiRequest::Profile(AppCommand::CheckUpdate { target }) = request {
        let prepare = command_bus
            .authorize(envelope.operation_id, envelope.context, risk)
            .and_then(|()| backend.check_dev_request(&request));
        match prepare {
            Err(error) => {
                command_bus.complete(envelope.operation_id, risk, false, last_in_operation);
                let _ = server.send(
                    conn_id,
                    ClientMessage::Response(Box::new(UiResponseEnvelope::for_request(
                        &envelope,
                        failed_response(request, error),
                    ))),
                );
            }
            Ok(()) => {
                if !last_in_operation {
                    backend
                        .pending_provider_ops
                        .entry((conn_id, envelope.operation_id))
                        .or_default();
                }
                let check = backend.version_check(target);
                let tx = event_tx.clone();
                std::thread::spawn(move || {
                    let result = check.run();
                    let _ = tx.send(DaemonEvent::UpdateChecked {
                        target,
                        conn_id,
                        envelope,
                        result,
                    });
                });
            }
        }
        return None;
    }
    if let UiRequest::Profile(AppCommand::UpdateMihomo { ref version })
    | UiRequest::Tap(crate::tap::TapCommand::UpdateCore { ref version }) = request
    {
        let tap = matches!(&request, UiRequest::Tap(_));
        let prepare = command_bus
            .authorize(envelope.operation_id, envelope.context, risk)
            .and_then(|()| backend.check_dev_request(&request))
            .and_then(|()| {
                if backend.geo_job_running {
                    return Err(AppError::new(
                        ErrorCode::Conflict,
                        "Another update job is already running",
                    ));
                }
                if tap {
                    backend.reap_tap_if_exited();
                    backend.tap.require_regular()?;
                }
                Ok(())
            });
        match prepare {
            Err(error) => {
                command_bus.complete(envelope.operation_id, risk, false, last_in_operation);
                let _ = server.send(
                    conn_id,
                    ClientMessage::Response(Box::new(UiResponseEnvelope::for_request(
                        &envelope,
                        failed_response(request, error),
                    ))),
                );
            }
            Ok(()) => {
                let version = version.clone();
                backend.geo_job_running = true;
                if !last_in_operation {
                    backend
                        .pending_provider_ops
                        .entry((conn_id, envelope.operation_id))
                        .or_default();
                }
                let tx = event_tx.clone();
                if tap {
                    let data_dir = backend.config.data_dir.clone();
                    let current = backend.tap_status().version;
                    std::thread::spawn(move || {
                        let result = crate::tap::sidecar::prepare_tap_core_update(
                            &data_dir,
                            current.as_deref(),
                            Some(&version),
                        );
                        let _ = tx.send(DaemonEvent::TapDownloaded {
                            conn_id,
                            envelope,
                            version,
                            result,
                        });
                    });
                    return None;
                }
                let config = backend.config.clone();
                let local_proxy = backend.local_proxy_url();
                std::thread::spawn(move || {
                    let result = updates::stage_mihomo(&config, &version, local_proxy);
                    let _ = tx.send(DaemonEvent::MihomoDownloaded {
                        conn_id,
                        envelope,
                        version,
                        result,
                    });
                });
            }
        }
        return None;
    }
    if let UiRequest::Profile(AppCommand::UpdateApplication { ref version }) = request {
        let prepare = command_bus
            .authorize(envelope.operation_id, envelope.context, risk)
            .and_then(|()| backend.check_dev_request(&request))
            .and_then(|()| {
                if backend.geo_job_running {
                    return Err(AppError::new(
                        ErrorCode::Conflict,
                        "Another update job is already running",
                    ));
                }
                updates::verify_install_location()
            });
        match prepare {
            Err(error) => {
                command_bus.complete(envelope.operation_id, risk, false, last_in_operation);
                let _ = server.send(
                    conn_id,
                    ClientMessage::Response(Box::new(UiResponseEnvelope::for_request(
                        &envelope,
                        failed_response(request, error),
                    ))),
                );
            }
            Ok(()) => {
                backend.geo_job_running = true;
                backend.log_app("info", "开始下载并校验应用更新…");
                if !last_in_operation {
                    backend
                        .pending_provider_ops
                        .entry((conn_id, envelope.operation_id))
                        .or_default();
                }
                let staging = backend.config.paths().updates_dir().join("app");
                let version = version.clone();
                let channel = backend.settings.get().update_channel;
                let proxy = backend.local_proxy_url();
                let tx = event_tx.clone();
                std::thread::spawn(move || {
                    let result = updates::stage(channel, proxy, &version, &staging);
                    let _ = tx.send(DaemonEvent::AppUpdateStaged {
                        version,
                        conn_id,
                        envelope,
                        result,
                    });
                });
            }
        }
        return None;
    }
    if matches!(
        &request,
        UiRequest::Runtime(RuntimeCommand::UpdateProvider { .. })
    ) {
        const MAX_PROVIDER_UPDATE_JOBS: usize = 8;
        if backend.provider_update_jobs >= MAX_PROVIDER_UPDATE_JOBS {
            let response = failed_response(
                request,
                AppError::new(
                    ErrorCode::Conflict,
                    "too many provider updates are already running",
                ),
            );
            command_bus.complete(envelope.operation_id, risk, false, last_in_operation);
            let _ = server.send(
                conn_id,
                ClientMessage::Response(Box::new(UiResponseEnvelope::for_request(
                    &envelope, response,
                ))),
            );
            return None;
        }
        let runtime = match command_bus
            .authorize(envelope.operation_id, envelope.context, risk)
            .and_then(|()| backend.check_dev_request(&request))
            .and_then(|()| backend.query_runtime())
        {
            Ok(runtime) => runtime,
            Err(error) => {
                let response = failed_response(request, error);
                command_bus.complete(envelope.operation_id, risk, false, last_in_operation);
                let _ = server.send(
                    conn_id,
                    ClientMessage::Response(Box::new(UiResponseEnvelope::for_request(
                        &envelope, response,
                    ))),
                );
                return None;
            }
        };
        backend.optimization.invalidate();
        backend.provider_update_jobs += 1;
        if !last_in_operation {
            backend
                .pending_provider_ops
                .entry((conn_id, envelope.operation_id))
                .or_default();
        }
        let worker_tx = event_tx.clone();
        std::thread::spawn(move || {
            let response = execute_isolated_runtime(request, runtime);
            let _ = worker_tx.send(DaemonEvent::ProviderUpdateDone {
                conn_id,
                envelope,
                response: Box::new(response),
            });
        });
        return None;
    }
    let check_tailscale = matches!(request, UiRequest::Profile(AppCommand::CheckTailscale));
    if check_tailscale || is_isolated_runtime_request(&request) {
        if *isolated_jobs >= 8 {
            let response = failed_response(
                request,
                AppError::new(
                    ErrorCode::Conflict,
                    "too many Mihomo queries are already running",
                ),
            );
            command_bus.complete(envelope.operation_id, risk, false, last_in_operation);
            let _ = server.send(
                conn_id,
                ClientMessage::Response(Box::new(UiResponseEnvelope::for_request(
                    &envelope, response,
                ))),
            );
            return None;
        }
        let runtime = match command_bus
            .authorize(envelope.operation_id, envelope.context, risk)
            .and_then(|()| backend.query_runtime())
        {
            Ok(runtime) => runtime,
            Err(error) => {
                let response = failed_response(request, error);
                command_bus.complete(envelope.operation_id, risk, false, last_in_operation);
                let _ = server.send(
                    conn_id,
                    ClientMessage::Response(Box::new(UiResponseEnvelope::for_request(
                        &envelope, response,
                    ))),
                );
                return None;
            }
        };
        *isolated_jobs += 1;
        let worker_tx = event_tx.clone();
        let tailscale = backend
            .engine
            .as_ref()
            .filter(|_| {
                check_tailscale
                    && backend
                        .profiles
                        .network_override_ref()
                        .is_some_and(|s| s.tailscale.enabled)
            })
            .map(|engine| {
                (
                    backend.config.controller_endpoint(),
                    engine.supervisor.tailscale_monitor(),
                )
            });
        std::thread::spawn(move || {
            let response = if check_tailscale {
                UiResponse::Profile {
                    request: AppCommand::CheckTailscale,
                    result: probe_tailscale(runtime, tailscale),
                }
            } else {
                execute_isolated_runtime(request, runtime)
            };
            let _ = worker_tx.send(DaemonEvent::WorkerDone {
                conn_id,
                envelope,
                response: Box::new(response),
            });
        });
        return None;
    }
    if let UiRequest::SystemProxy(command) = &request
        && !matches!(command, SystemProxyCommand::GetState)
    {
        let result = command_bus
            .authorize(envelope.operation_id, envelope.context, risk)
            .and_then(|()| {
                proxy_job::start(
                    backend,
                    command.clone(),
                    proxy_job::Origin::Ipc {
                        conn_id,
                        envelope: Box::new(envelope.clone()),
                    },
                    event_tx,
                )
            });
        if let Err(error) = result {
            command_bus.complete(envelope.operation_id, risk, false, last_in_operation);
            let _ = server.send(
                conn_id,
                ClientMessage::Response(Box::new(UiResponseEnvelope::for_request(
                    &envelope,
                    failed_response(request, error),
                ))),
            );
        }
        return None;
    }
    let had_tun_alert = backend.tun_failure_alert.is_some();
    let response = match command_bus.authorize(envelope.operation_id, envelope.context, risk) {
        Ok(()) => {
            let response = backend.execute_with_context(request, envelope.context);
            if had_tun_alert && backend.tun_failure_alert.is_none() {
                server.broadcast_gui_realtime(RealtimeEvent::TunFailureAlert(None));
            }
            // 实时订阅由 StartRealtime/StopRealtime 命令驱动，同步维护订阅表。
            if let UiResponse::Runtime {
                request: RuntimeCommand::StartRealtime { topics },
                result: Ok(_),
            } = &response
            {
                server.set_subscriptions(conn_id, topics.clone());
            }
            if let UiResponse::Runtime {
                request: RuntimeCommand::StopRealtime,
                result: Ok(_),
            } = &response
            {
                server.clear_subscriptions(conn_id);
            }
            response
        }
        Err(error) => failed_response(request, error),
    };
    command_bus.complete(
        envelope.operation_id,
        risk,
        response_succeeded(&response),
        last_in_operation,
    );
    let proxy_state = tray::response_system_proxy(&response);
    let reverted_failover = matches!(
        &response,
        UiResponse::Optimization {
            command: crate::optimization::Command::RevertFailover { .. },
            result: Ok(_),
        }
    );
    let agent_sync_kind = if is_agent_conn && response_succeeded(&response) {
        match &response {
            UiResponse::Runtime {
                request: RuntimeCommand::SetMode { .. },
                ..
            } => Some("mode"),
            UiResponse::Runtime {
                request: RuntimeCommand::SelectProxy { .. },
                ..
            } => Some("proxies"),
            UiResponse::Profile {
                request: AppCommand::PinConnectionRule { .. } | AppCommand::UpdateMergeConfig { .. },
                ..
            } => Some("merge"),
            _ => None,
        }
    } else {
        None
    };
    let _ = server.send(
        conn_id,
        ClientMessage::Response(Box::new(UiResponseEnvelope::for_request(
            &envelope, response,
        ))),
    );
    if reverted_failover && backend.engine.is_some() {
        let mut proxies_response =
            backend.execute(UiRequest::Runtime(RuntimeCommand::ListProxyGroups));
        backend.order_proxy_groups(&mut proxies_response);
        if response_succeeded(&proxies_response) {
            tray::send_response(server, proxies_response);
        }
    }
    if let Some(kind) = agent_sync_kind
        && server.primary().is_some()
    {
        match kind {
            "mode" if backend.engine.is_some() => {
                let mode_resp = backend.execute(UiRequest::Runtime(RuntimeCommand::GetMode));
                if response_succeeded(&mode_resp) {
                    tray::send_response(server, mode_resp);
                }
            }
            "proxies" if backend.engine.is_some() => {
                let mut proxies_resp =
                    backend.execute(UiRequest::Runtime(RuntimeCommand::ListProxyGroups));
                backend.order_proxy_groups(&mut proxies_resp);
                if response_succeeded(&proxies_resp) {
                    tray::send_response(server, proxies_resp);
                }
            }
            "merge" => {
                let merge_resp = backend.execute(UiRequest::Profile(AppCommand::GetMergeConfig));
                if response_succeeded(&merge_resp) {
                    tray::send_response(server, merge_resp);
                }

                if backend.engine.is_some() {
                    let rules_resp = backend.execute(UiRequest::Runtime(RuntimeCommand::ListRules));
                    if response_succeeded(&rules_resp) {
                        tray::send_response(server, rules_resp);
                    }
                }
            }
            _ => {}
        }
    }
    proxy_state
}

/// 守护进程主线程：无窗口 AppKit 事件循环 + 托盘状态刷新 + 全局快捷键注册。
///
/// TrayService 与 HotkeyRegistration 都通过 `MainThreadBound` 绑定主线程
/// （`GlobalHotKeyManager` 同样要求主线程创建和调用）；backend 线程的请求
/// 托盘使用合并更新的 run-loop block，菜单跟踪期间也能更新；快捷键请求
/// 经 channel 和 `get_on_main` 派发。消费线程阻塞 `recv`，事件驱动、零轮询。
/// 快捷键注册失败没有 toast 能力，
/// 用 OS 通知（osascript）告知用户。
#[cfg(target_os = "macos")]
fn run_daemon_appkit(
    _tray: Arc<dispatch2::MainThreadBound<TrayService>>,
    hotkey_sync: Receiver<Option<String>>,
    shutdown: Receiver<()>,
    released: Sender<()>,
) {
    use crate::platform::{GlobalHotKeyBackend, HotkeyRegistration, MacNotifier};
    use dispatch2::MainThreadBound;
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;

    let marker = MainThreadMarker::new().expect("daemon main must run on the main thread");
    let app = NSApplication::sharedApplication(marker);
    match GlobalHotKeyBackend::new() {
        Ok(backend) => {
            // MainThreadBound 只提供 &T 访问；注册变更多路复用互斥锁保护。
            let registration = MainThreadBound::new(
                std::sync::Mutex::new(HotkeyRegistration::new(backend)),
                marker,
            );
            std::thread::spawn(move || {
                let mut notifier = MacNotifier::new(ProcessRunner);
                while let Ok(desired) = hotkey_sync.recv() {
                    let result = registration.get_on_main(|registration| {
                        registration
                            .lock()
                            .expect("hotkey registration mutex poisoned")
                            .sync(desired.as_deref())
                    });
                    if let Err(error) = result {
                        eprintln!("[verge] [error] 全局快捷键同步失败: {}", error.message);
                        let _ = notifier.notify(
                            crate::identity::AppChannel::current().name(),
                            &error.message,
                        );
                    }
                }
                registration.get_on_main(|state| {
                    let _ = state
                        .lock()
                        .expect("hotkey registration mutex poisoned")
                        .sync(None);
                });
                let _ = released.send(());
            });
        }
        Err(error) => {
            eprintln!(
                "[verge] [error] global hotkey is unavailable: {}",
                error.message
            );
        }
    }
    // backend 收尾完成后的退出请求：terminate 结束 app.run()，进程随 main 返回退出。
    let app_for_shutdown = MainThreadBound::new(app.clone(), marker);
    std::thread::spawn(move || {
        if shutdown.recv().is_ok() {
            app_for_shutdown.get_on_main(|app| app.terminate(None));
        }
    });
    app.run();
}

/// Windows 守护主线程：驱动 Win32 系统托盘消息循环与全局快捷键注册。
#[cfg(target_os = "windows")]
fn run_daemon_appkit(
    tray: Arc<TrayService>,
    hotkey_sync: Receiver<Option<String>>,
    shutdown: Receiver<()>,
) {
    tray.run_event_loop(hotkey_sync, shutdown);
}

/// Linux 守护主线程：
/// - Wayland 会话通过 XDG GlobalShortcuts Portal (v1+) 完成授权、绑定与触发（无需提权）；
/// - X11 会话保留原有 `global-hotkey` 路径。
#[cfg(target_os = "linux")]
fn run_daemon_appkit(
    _tray: Arc<TrayService>,
    hotkey_sync: Receiver<Option<String>>,
    hotkey_events: Sender<LinuxHotkeyEvent>,
    shutdown: Receiver<()>,
) {
    use crate::domain::{GlobalHotkeyBackendKind, GlobalHotkeyState, GlobalHotkeyStatus};
    use crate::platform::{GlobalHotKeyBackend, HotkeyRegistration};

    if crate::platform::is_wayland_session() {
        let pressed_tx = hotkey_events.clone();
        let status_tx = hotkey_events;
        crate::platform::run_wayland_portal_loop(
            hotkey_sync,
            shutdown,
            move || {
                let _ = pressed_tx.send(LinuxHotkeyEvent::Pressed);
            },
            move |status| {
                let _ = status_tx.send(LinuxHotkeyEvent::StatusChanged(status));
            },
        );
        return;
    }

    match GlobalHotKeyBackend::new() {
        Ok(backend) => {
            std::thread::spawn(move || {
                let mut registration = HotkeyRegistration::new(backend);
                while let Ok(desired) = hotkey_sync.recv() {
                    match registration.sync(desired.as_deref()) {
                        Ok(()) => {
                            let status = match desired {
                                Some(value) => GlobalHotkeyStatus {
                                    backend: GlobalHotkeyBackendKind::X11,
                                    state: GlobalHotkeyState::Active,
                                    active_trigger: Some(value),
                                    detail: None,
                                },
                                None => GlobalHotkeyStatus {
                                    backend: GlobalHotkeyBackendKind::X11,
                                    state: GlobalHotkeyState::Disabled,
                                    active_trigger: None,
                                    detail: None,
                                },
                            };
                            let _ = hotkey_events.send(LinuxHotkeyEvent::StatusChanged(status));
                        }
                        Err(error) => {
                            eprintln!(
                                "[verge] [error] global hotkey sync failed: {}",
                                error.message
                            );
                            let _ = hotkey_events.send(LinuxHotkeyEvent::StatusChanged(
                                GlobalHotkeyStatus {
                                    backend: GlobalHotkeyBackendKind::X11,
                                    state: GlobalHotkeyState::Failed,
                                    active_trigger: None,
                                    detail: Some(error.message),
                                },
                            ));
                        }
                    }
                }
            });
        }
        Err(error) => {
            eprintln!(
                "[verge] global hotkey unavailable on Linux X11: {}",
                error.message
            );
            let reason = error.message;
            std::thread::spawn(move || {
                while let Ok(desired) = hotkey_sync.recv() {
                    if desired.is_some() {
                        let _ = hotkey_events.send(LinuxHotkeyEvent::StatusChanged(
                            GlobalHotkeyStatus {
                                backend: GlobalHotkeyBackendKind::X11,
                                state: GlobalHotkeyState::Unsupported,
                                active_trigger: None,
                                detail: Some(reason.clone()),
                            },
                        ));
                    }
                }
            });
        }
    }
    let _ = shutdown.recv();
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn run_daemon_appkit(
    _tray: Arc<TrayService>,
    _hotkey_sync: Receiver<Option<String>>,
    shutdown: Receiver<()>,
) {
    let _ = shutdown.recv();
}

/// 拉起 GUI 进程（不带 `--daemon` 参数）。GUI 进程会连接本守护的 socket。
fn spawn_gui_process() -> std::io::Result<()> {
    let executable = std::env::current_exe()?;
    let mut cmd = std::process::Command::new(executable);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.spawn()?;
    Ok(())
}

/// 远程订阅后台下载任务的触发来源。
enum ProfileFetchOrigin {
    Ipc {
        conn_id: u64,
        envelope: Box<UiRequestEnvelope>,
    },
    Tray,
    Scheduled,
}

fn spawn_remote_profile_fetch(
    job: ProfileUpdateJob,
    origin: ProfileFetchOrigin,
    event_tx: &Sender<DaemonEvent>,
) {
    let tx = event_tx.clone();
    std::thread::spawn(move || {
        let result = profile_worker_fetcher()
            .and_then(|mut fetcher| fetcher.fetch(&job.url, job.user_agent.as_deref()));
        let _ = tx.send(DaemonEvent::RemoteProfileFetched {
            origin,
            job,
            result,
        });
    });
}

/// 守护进程事件队列的统一事件。
struct NodePoolUpsertArgs {
    node_id: Option<String>,
    display_name: Option<String>,
    tags: Option<Vec<String>>,
    uri: Option<String>,
    yaml: Option<String>,
    proxy: Option<serde_json::Value>,
    expected_revision: Option<u64>,
}

fn build_node_upsert_output(
    saved_nodes: &[crate::config::ManualNodeRecord],
    revision: u64,
    created: bool,
) -> crate::mcp::backend::McpNodeUpsertOutput {
    debug_assert!(!saved_nodes.is_empty());
    let first = &saved_nodes[0];
    let node_ids: Vec<String> = saved_nodes
        .iter()
        .map(|record| record.node_id.clone())
        .collect();
    let nodes: Vec<serde_json::Value> = saved_nodes
        .iter()
        .map(crate::config::redact_manual_node_for_mcp)
        .collect();
    let node = nodes[0].clone();
    let count = saved_nodes.len();
    let summary = if count > 1 {
        format!("Created {count} manual nodes")
    } else {
        let action_label = if created { "Created" } else { "Updated" };
        format!(
            "{action_label} manual node '{}' ({})",
            first.effective_name(),
            first.node_id
        )
    };
    crate::mcp::backend::McpNodeUpsertOutput {
        node_id: first.node_id.clone(),
        node_ids,
        revision,
        created,
        reloaded_core: false,
        count,
        node,
        nodes,
        undo_snapshot_id: None,
        summary,
    }
}

enum DaemonEvent {
    RulesChecked(Result<(), AppError>),
    ProxyCompleted(Box<proxy_job::Completion>),
    TunRecoveryAttemptDone(Box<tun::TunRecoveryCompletion>),
    GeoDownloaded {
        conn_id: u64,
        envelope: UiRequestEnvelope,
        kind: crate::domain::GeoDataKind,
        asset: String,
        result: Result<(PathBuf, String), AppError>,
    },
    TapDownloaded {
        conn_id: u64,
        envelope: UiRequestEnvelope,
        version: String,
        result: Result<crate::tap::sidecar::TapCoreDownloadOutcome, AppError>,
    },
    MihomoDownloaded {
        conn_id: u64,
        envelope: UiRequestEnvelope,
        version: String,
        result: Result<updates::Candidate, AppError>,
    },
    UpdateChecked {
        target: crate::domain::UpdateTarget,
        conn_id: u64,
        envelope: UiRequestEnvelope,
        result: Result<Option<crate::domain::AppUpdateStatus>, AppError>,
    },
    AppUpdateStaged {
        version: String,
        conn_id: u64,
        envelope: UiRequestEnvelope,
        result: Result<updates::Pending, AppError>,
    },
    RemoteProfileFetched {
        origin: ProfileFetchOrigin,
        job: ProfileUpdateJob,
        result: Result<FetchedProfile, AppError>,
    },
    RemoteProfileImported {
        conn_id: u64,
        envelope: UiRequestEnvelope,
        id: crate::domain::ProfileId,
        name: String,
        url: String,
        update_policy: crate::domain::UpdatePolicy,
        user_agent: Option<String>,
        result: Result<FetchedProfile, AppError>,
    },
    Ipc(IpcServerEvent),
    WorkerDone {
        conn_id: u64,
        envelope: UiRequestEnvelope,
        response: Box<UiResponse>,
    },
    ProviderUpdateDone {
        conn_id: u64,
        envelope: UiRequestEnvelope,
        response: Box<UiResponse>,
    },
    Tray(TrayCommand),
    TrayRefreshed(Box<tray::RefreshResult>),
    McpTask(Box<mcp::DaemonMcpTask>),
    McpCommit(Box<mcp::DaemonMcpCommit>),
    NodeRoutesCompared(Result<Vec<crate::config::NodeMetricsEntry>, AppError>),
    NodeProbeCompleted {
        items: Vec<crate::domain::NodeProbeCompletedItem>,
        batch_error: Option<String>,
    },
    NodeDelayCompleted {
        items: Vec<crate::domain::NodeDelayCompletedItem>,
        metrics: Vec<(bool, crate::config::NodeMetricsEntry)>,
    },
    McpActivity(crate::domain::McpAuditEntry),
    McpAuthPending(crate::domain::PendingMcpAuthRequest),
    McpClientsUpdated(Vec<crate::domain::McpClientGrant>),
    /// 全局快捷键按下（守护进程持有注册，GUI 不在跑时也能呼出主窗口）。
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    HotkeyPressed,
    #[cfg(target_os = "linux")]
    GlobalHotkeyStatusChanged(crate::domain::GlobalHotkeyStatus),
    RealtimeTick,
    PollTick,
}

#[cfg(target_os = "linux")]
enum LinuxHotkeyEvent {
    Pressed,
    StatusChanged(crate::domain::GlobalHotkeyStatus),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct ScenePollOutcome {
    status_changed: bool,
    applied: bool,
    system_proxy_changed: bool,
}

impl scenes::SceneActionTarget for Backend {
    fn set_mode(&mut self, mode: crate::domain::RunMode) -> Result<(), AppError> {
        use crate::application::RuntimeControl as _;
        if mode == crate::domain::RunMode::Global && self.tap.is_running() {
            return Err(AppError::new(
                ErrorCode::Conflict,
                "Stop MitM capture before switching to Global mode",
            ));
        }
        let unavailable = self.runtime_unavailable();
        let engine = self.engine.as_mut().ok_or(unavailable)?;
        engine.runtime.set_mode(mode)
    }

    fn select_proxy(&mut self, group: &str, node: &str) -> Result<(), AppError> {
        use crate::application::RuntimeControl as _;
        let unavailable = self.runtime_unavailable();
        let engine = self.engine.as_mut().ok_or(unavailable)?;
        engine.runtime.select_proxy(group, node)
    }

    fn set_system_proxy(&mut self, enabled: bool) -> Result<(), AppError> {
        if enabled && !self.automatic_proxy_allowed()? {
            return Ok(());
        }
        if !enabled && self.proxy_session.target.is_none() && !self.system_proxy.recovery_pending()
        {
            return Ok(());
        }
        self.execute_system_proxy(SystemProxyCommand::SetEnabled { enabled })
            .map(|_| ())
    }

    fn is_dev_channel(&self) -> bool {
        self.config.channel.is_dev()
    }
}

const MAX_CONCURRENT_NODE_DELAY_JOBS: usize = 8;

#[derive(Debug)]
struct ActiveNodeDelayJobGuard(Arc<std::sync::atomic::AtomicUsize>);

impl Drop for ActiveNodeDelayJobGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

fn try_acquire_node_delay_slot(
    counter: &Arc<std::sync::atomic::AtomicUsize>,
) -> Result<ActiveNodeDelayJobGuard, AppError> {
    use std::sync::atomic::Ordering;
    counter
        .try_update(Ordering::AcqRel, Ordering::Acquire, |current| {
            (current < MAX_CONCURRENT_NODE_DELAY_JOBS).then_some(current + 1)
        })
        .map_err(|_| {
            AppError::new(
                ErrorCode::Conflict,
                "too many node delay tests are already running",
            )
        })?;
    Ok(ActiveNodeDelayJobGuard(Arc::clone(counter)))
}

#[cfg(test)]
use probe::run_bounded as run_provider_delay_batch;

fn node_delay_item(
    node_ref: &str,
    result: Result<u32, AppError>,
) -> crate::domain::NodeDelayCompletedItem {
    crate::domain::NodeDelayCompletedItem {
        node_ref: node_ref.to_owned(),
        delay_ms: result.as_ref().ok().copied(),
        error: result.err(),
    }
}

fn ip_probe_concurrency(provider: &IpProviderSettings) -> usize {
    if provider.active == crate::domain::IpProviderKind::Custom {
        probe::MAX_CONCURRENT_CUSTOM_IP_PROBE_REQUESTS
    } else {
        probe::MAX_CONCURRENT_IP_PROBE_REQUESTS
    }
}

/// Map completion order back to the original target metadata. Startup failures
/// cover only that chunk and cannot overwrite results already sent to the GUI.
fn run_node_probe_chunks<T: Send>(
    worker: &probe::ProbeWorker,
    binary: &std::path::Path,
    compiled_dir: &std::path::Path,
    targets: &[mcp::PreparedProbeTarget],
    concurrency: usize,
    probe_fn: impl Fn(&probe::ProbeEndpoint) -> Result<T, AppError> + Sync,
    mut on_batch: impl FnMut(Vec<(&mcp::PreparedProbeTarget, Result<T, AppError>)>, Option<String>),
) {
    let groups = probe::group_indices_by_dns_fingerprint(targets.iter().map(|target| &target.spec));
    for group in groups {
        for indices in group.chunks(probe::MAX_TARGETS_PER_EPHEMERAL_CORE) {
            let specs: Vec<_> = indices
                .iter()
                .map(|&idx| targets[idx].spec.clone())
                .collect();
            let result = probe::run_probe_chunk_streaming(
                worker,
                binary,
                compiled_dir,
                &specs,
                concurrency,
                &probe_fn,
                |batch| {
                    let completed = batch
                        .into_iter()
                        .map(|(idx, result)| (&targets[indices[idx]], result))
                        .collect();
                    on_batch(completed, None);
                },
            );
            if let Err(error) = result {
                let failed = indices
                    .iter()
                    .map(|&idx| (&targets[idx], Err(error.clone())))
                    .collect();
                on_batch(
                    failed,
                    Some(format!("[{:?}] {}", error.code, error.message)),
                );
            }
        }
    }
}

fn is_isolated_runtime_request(request: &UiRequest) -> bool {
    matches!(
        request,
        UiRequest::Runtime(
            RuntimeCommand::GetVersion
                | RuntimeCommand::GetMode
                | RuntimeCommand::ListProxyGroups
                | RuntimeCommand::ListRules
                | RuntimeCommand::ListProviders
                | RuntimeCommand::ListConnections
                | RuntimeCommand::GetNetworkSettings
                | RuntimeCommand::TestProxyDelay { .. }
        )
    )
}

fn probe_tailscale(
    mut runtime: impl crate::application::RuntimeControl,
    tailscale: Option<(
        (crate::mihomo::ControllerEndpoint, String),
        crate::mihomo::AuthMonitor,
    )>,
) -> Result<AppCommandResult, AppError> {
    let ((endpoint, secret), monitor) =
        tailscale.ok_or_else(|| AppError::new(ErrorCode::Conflict, "Tailscale is disabled"))?;
    monitor.watch(endpoint, &secret)?;
    // A direct probe of tsnet's local Quad100 service starts the lazy outbound.
    // Some nodes have no HTTP service. In that case rely on tsnet's state events.
    let responded = match runtime.delay(
        crate::domain::TAILSCALE_PROXY,
        "http://100.100.100.100/",
        5000,
    ) {
        Ok(_) => true,
        Err(err)
            if matches!(
                err.code,
                ErrorCode::RequestTimeout | ErrorCode::ProxyDelayFailed
            ) =>
        {
            false
        }
        Err(err) => return Err(err),
    };
    let status = monitor.status(responded)?;
    Ok(AppCommandResult {
        output: AppCommandOutput::Tailscale(status),
        summary: "Tailscale probe finished".into(),
    })
}

#[allow(clippy::too_many_arguments)]
fn finish_provider_update(
    backend: &mut Backend,
    server: &Arc<IpcServer>,
    command_bus: &mut CommandBus,
    event_tx: &Sender<DaemonEvent>,
    conn_id: u64,
    envelope: UiRequestEnvelope,
    response: UiResponse,
    isolated_jobs: &mut usize,
) {
    backend.provider_update_jobs = backend.provider_update_jobs.saturating_sub(1);
    finish_queued_ipc_operation(
        backend,
        server,
        command_bus,
        event_tx,
        conn_id,
        envelope,
        response,
        isolated_jobs,
    );
}

#[allow(clippy::too_many_arguments)]
fn finish_queued_ipc_operation(
    backend: &mut Backend,
    server: &Arc<IpcServer>,
    command_bus: &mut CommandBus,
    event_tx: &Sender<DaemonEvent>,
    conn_id: u64,
    envelope: UiRequestEnvelope,
    response: UiResponse,
    isolated_jobs: &mut usize,
) {
    let queued = backend
        .pending_provider_ops
        .remove(&(conn_id, envelope.operation_id))
        .unwrap_or_default();
    let risk = envelope.request.risk();
    let last_in_operation = envelope.operation_index + 1 == envelope.operation_len;
    command_bus.complete(
        envelope.operation_id,
        risk,
        response_succeeded(&response),
        last_in_operation,
    );
    let _ = server.send(
        conn_id,
        ClientMessage::Response(Box::new(UiResponseEnvelope::for_request(
            &envelope, response,
        ))),
    );
    for follow_up in queued {
        let _ = handle_daemon_request(
            backend,
            server,
            command_bus,
            event_tx,
            conn_id,
            follow_up,
            isolated_jobs,
        );
    }
}

fn execute_isolated_runtime(
    request: UiRequest,
    mut runtime: MihomoRuntime<TcpControllerTransport>,
) -> UiResponse {
    let UiRequest::Runtime(command) = request else {
        unreachable!("only runtime requests are sent to the runtime worker")
    };
    let result = RuntimeCommandHandler::new(&mut runtime).execute(command.clone());
    UiResponse::Runtime {
        request: command,
        result,
    }
}

fn response_succeeded(response: &UiResponse) -> bool {
    match response {
        UiResponse::NetworkTest { result, .. } => result.is_ok(),
        UiResponse::Profile { result, .. } => result.is_ok(),
        UiResponse::Runtime { result, .. } => result.is_ok(),
        UiResponse::SystemProxy { result, .. } => result.is_ok(),
        UiResponse::Tap { result, .. } => result.is_ok(),
        UiResponse::Realtime(_) => true,
        UiResponse::Optimization { result, .. } => result.is_ok(),
    }
}

fn available_controller() -> Result<SocketAddr, AppError> {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .map_err(|error| AppError::new(ErrorCode::PlatformFailed, error.to_string()))
}

fn generate_secret() -> Result<String, AppError> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|error| AppError::new(ErrorCode::PlatformFailed, error.to_string()))?;
    Ok(hex::encode(bytes))
}

pub(crate) fn sidecar_target() -> Result<&'static str, AppError> {
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        Ok("x86_64-apple-darwin")
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        Ok("aarch64-apple-darwin")
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        Ok("x86_64-unknown-linux-gnu")
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        Ok("aarch64-unknown-linux-gnu")
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        Ok("x86_64-pc-windows-msvc")
    }
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    {
        Ok("aarch64-pc-windows-msvc")
    }
    #[cfg(not(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "aarch64"),
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "aarch64"),
    )))]
    {
        Err(AppError::new(
            ErrorCode::CoreUnavailable,
            "this build has no pinned Mihomo sidecar target",
        ))
    }
}

fn scrub_json_sensitive_values(
    value: &mut serde_json::Value,
    secret: &str,
    sensitive_refs: &[&str],
) {
    match value {
        serde_json::Value::String(text) => {
            *text = crate::application::redact_sensitive_text(text, secret, sensitive_refs)
                .into_owned();
        }
        serde_json::Value::Array(items) => {
            for item in items {
                scrub_json_sensitive_values(item, secret, sensitive_refs);
            }
        }
        serde_json::Value::Object(map) => {
            for item in map.values_mut() {
                scrub_json_sensitive_values(item, secret, sensitive_refs);
            }
        }
        _ => {}
    }
}

fn unix_timestamp() -> Result<i64, AppError> {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| AppError::new(ErrorCode::PlatformFailed, error.to_string()))?
        .as_secs();
    i64::try_from(seconds)
        .map_err(|_| AppError::new(ErrorCode::PlatformFailed, "system time overflowed"))
}

fn failed_response(request: UiRequest, error: AppError) -> UiResponse {
    match request {
        UiRequest::Optimization(command) => UiResponse::Optimization {
            command,
            result: Err(error),
        },
        UiRequest::NetworkTest(request) => UiResponse::NetworkTest {
            request,
            result: Err(error),
        },
        UiRequest::Profile(request) => UiResponse::Profile {
            request,
            result: Err(error),
        },
        UiRequest::Runtime(request) => UiResponse::Runtime {
            request,
            result: Err(error),
        },
        UiRequest::SystemProxy(request) => UiResponse::SystemProxy {
            request,
            result: Err(error),
        },
        UiRequest::Tap(request) => UiResponse::Tap {
            request,
            result: Err(error),
        },
    }
}

fn sanitize_probe_log_detail(raw: &str) -> String {
    const MAX_DETAIL_BYTES: usize = 240;
    let collapsed = raw
        .split_whitespace()
        .map(|part| part.trim_matches(|ch: char| ch.is_control()))
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.len() <= MAX_DETAIL_BYTES {
        return collapsed;
    }
    let mut end = MAX_DETAIL_BYTES;
    while end > 0 && !collapsed.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &collapsed[..end])
}

#[cfg(test)]
mod cli_mcp_tests;
#[cfg(test)]
mod runtime_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{ProfileId, ProfileSource, UpdatePolicy};

    #[test]
    fn controller_reads_and_delay_are_isolated_but_state_writes_are_not() {
        assert!(is_isolated_runtime_request(&UiRequest::Runtime(
            RuntimeCommand::ListProxyGroups,
        )));
        assert!(is_isolated_runtime_request(&UiRequest::Runtime(
            RuntimeCommand::TestProxyDelay {
                provider: None,
                proxy: "node".into(),
                url: "https://example.com".into(),
                timeout_ms: 1_000,
            },
        )));
        assert!(!is_isolated_runtime_request(&UiRequest::Runtime(
            RuntimeCommand::SetMode {
                mode: crate::domain::RunMode::Rule,
            },
        )));
    }

    #[test]
    fn log_app_redacts_secrets_and_subscription_urls_before_buffering() {
        let mut nonce = [0u8; 8];
        getrandom::fill(&mut nonce).unwrap();
        let hex = hex::encode(nonce);
        let dir = temp_socket_dir().join(format!("verge-log-redact-{}-{hex}", std::process::id()));
        let config = BackendConfig {
            channel: crate::identity::AppChannel::Stable,
            data_dir: dir.clone(),
            binary: dir.join("unused-mihomo"),
            manifest: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../assets/mihomo/manifest.json"),
            controller: available_controller().unwrap(),
            secret: "controller-secret-xyz".into(),
            services: vec!["Wi-Fi".into()],
            recovery_path: dir.join("recovery.json"),
            helper_socket: dir.join("unused-helper.sock"),
        };
        let mut backend = Backend::new(config).unwrap();
        let sub_url = "https://sub.example.invalid/link?token=TOP_SECRET_SUB_999";
        let profile = crate::domain::Profile::new(
            ProfileId::parse("sub").unwrap(),
            "Sub",
            ProfileSource::Remote {
                url: sub_url.into(),
            },
            UpdatePolicy::Manual,
            0,
            None,
        )
        .unwrap();
        backend
            .profiles
            .import(profile, "mode: rule\nproxies: []\n")
            .unwrap();
        backend.log_app(
            "warning",
            format!("failed fetching {sub_url} with secret controller-secret-xyz"),
        );
        let app_entry = backend.app_log_buffer.back().unwrap();
        let recent_entry = backend.recent_logs.back().unwrap();
        for payload in [&app_entry.payload, &recent_entry.payload] {
            assert!(!payload.contains("TOP_SECRET_SUB_999"), "{payload}");
            assert!(!payload.contains("controller-secret-xyz"), "{payload}");
            assert!(!payload.contains("sub.example.invalid"), "{payload}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn generated_controller_is_loopback_and_available() {
        let controller = available_controller().unwrap();
        assert!(controller.ip().is_loopback());
        assert_ne!(controller.port(), 0);
    }

    #[test]
    fn generated_secret_is_nonempty_hex_without_control_characters() {
        let secret = generate_secret().unwrap();
        assert_eq!(secret.len(), 64);
        assert!(secret.bytes().all(|byte| byte.is_ascii_hexdigit()));
    }

    #[test]
    fn offline_geo_download_verifies_digest_without_requiring_a_profile() {
        use sha2::{Digest, Sha256};
        let (mut backend, dir) = test_backend("offline-geo");
        let kind = crate::domain::GeoDataKind::Country;
        let (asset, active) = backend.geo_update_target(kind).unwrap();
        let candidate = dir.join("download");
        fs::write(&candidate, b"database").unwrap();
        let digest = hex::encode(Sha256::digest(b"database"));
        backend
            .apply_geo_candidate(kind, asset, &candidate, &digest)
            .unwrap();
        assert_eq!(fs::read(&active).unwrap(), b"database");
        fs::write(&candidate, b"bad").unwrap();
        let err = backend
            .apply_geo_candidate(kind, asset, &candidate, &digest)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::ValidationFailed);
        assert_eq!(fs::read(&active).unwrap(), b"database");
        assert!(backend.engine.is_none());
        assert!(backend.profiles.selected().is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn first_run_keeps_a_local_direct_profile_even_when_startup_fails() {
        let (mut backend, dir) = test_backend("first-run");
        // Missing test sidecar simulates a failed launch.
        backend.start_first_run_profile().unwrap_err();
        let id = backend.profiles.selected().unwrap().clone();
        let profile = &backend.profiles.list()[0];
        assert_eq!(profile.id, id);
        assert_eq!(profile.source, ProfileSource::Local);
        assert_eq!(profile.update_policy, UpdatePolicy::Manual);
        let value: serde_yaml::Value =
            serde_yaml::from_str(&backend.profiles.yaml(&id).unwrap()).unwrap();
        assert_eq!(value["allow-lan"], false);
        assert_eq!(
            value["mixed-port"],
            crate::domain::CoreNetworkSettings::default().mixed_port
        );
        assert!(value["proxies"].as_sequence().unwrap().is_empty());
        assert_eq!(value["rules"][0], "MATCH,DIRECT");
        assert!(!backend.settings.system_proxy_enabled());
        let mut reopened = FileProfileStore::open(&dir).unwrap();
        assert_eq!(reopened.selected(), Some(&id));
        reopened.clear_selection().unwrap();
        reopened.delete(&id).unwrap();
        let mut empty = Backend::new(backend.config.clone()).unwrap();
        empty.start_first_run_profile().unwrap();
        assert!(empty.profiles.list().is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn backend_without_selected_profile_still_accepts_first_import() {
        let data_dir = std::env::temp_dir().join(format!(
            "verge-gpui-first-import-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&data_dir).unwrap();
        let config = BackendConfig {
            channel: crate::identity::AppChannel::Stable,
            binary: data_dir.join("missing-mihomo"),
            manifest: data_dir.join("missing-manifest.json"),
            controller: available_controller().unwrap(),
            secret: generate_secret().unwrap(),
            services: vec!["Wi-Fi".into()],
            recovery_path: data_dir.join("recovery.json"),
            helper_socket: data_dir.join("helper.sock"),
            data_dir: data_dir.clone(),
        };
        let mut backend = Backend::new(config).unwrap();
        let id = ProfileId::parse("first").unwrap();

        backend
            .execute_profile(AppCommand::ImportProfile {
                id: id.clone(),
                name: "First".into(),
                yaml: "mode: rule\n".into(),
                source: ProfileSource::Local,
                update_policy: UpdatePolicy::Manual,
            })
            .unwrap();
        backend.start_first_run_profile().unwrap();
        let listed = backend.execute_profile(AppCommand::ListProfiles).unwrap();
        assert!(matches!(
            listed.output,
            AppCommandOutput::Profiles { profiles, selected: None }
                if profiles.len() == 1 && profiles[0].id == id
        ));
        let _ = fs::remove_dir_all(data_dir);
    }

    #[derive(Default)]
    struct FakeLoginItemState {
        mode: LoginMode,
        calls: Vec<LoginMode>,
        fail: bool,
    }

    struct FakeLoginItem {
        state: std::sync::Arc<std::sync::Mutex<FakeLoginItemState>>,
    }

    impl LoginItemService for FakeLoginItem {
        fn status(&mut self) -> Result<LoginMode, AppError> {
            Ok(self.state.lock().unwrap().mode)
        }

        fn set_mode(&mut self, mode: LoginMode) -> Result<(), AppError> {
            let mut state = self.state.lock().unwrap();
            state.calls.push(mode);
            if state.fail {
                return Err(AppError::new(
                    ErrorCode::PlatformFailed,
                    "launch at login requires a bundled .app",
                ));
            }
            state.mode = mode;
            Ok(())
        }
    }

    #[test]
    fn network_settings_save_without_a_selected_profile() {
        let (mut backend, dir) = test_backend("network-settings");
        let settings = crate::domain::CoreNetworkSettings {
            mixed_port: 19097,
            ..Default::default()
        };
        backend
            .execute_profile(AppCommand::UpdateCoreNetworkSettings {
                settings: settings.clone(),
            })
            .unwrap();
        let result = backend
            .execute_profile(AppCommand::GetCoreNetworkSettings)
            .unwrap();
        assert_eq!(
            result.output,
            AppCommandOutput::CoreNetworkSettings(settings)
        );
        assert!(
            crate::config::DataPaths::new(&dir)
                .network_settings_file()
                .is_file()
        );
        drop(backend);
        let _ = fs::remove_dir_all(dir);
    }

    pub(super) fn temp_socket_dir() -> PathBuf {
        #[cfg(unix)]
        {
            PathBuf::from("/tmp")
        }
        #[cfg(not(unix))]
        {
            std::env::temp_dir()
        }
    }

    pub(super) fn test_validator_binary(dir: &std::path::Path, succeed: bool) -> PathBuf {
        #[cfg(unix)]
        {
            let _ = dir;
            PathBuf::from(if succeed {
                "/usr/bin/true"
            } else {
                "/usr/bin/false"
            })
        }
        #[cfg(not(unix))]
        {
            fs::create_dir_all(dir).unwrap();
            let name = if succeed {
                "verge-test-true.cmd"
            } else {
                "verge-test-false.cmd"
            };
            let script = dir.join(name);
            if !script.is_file() {
                let body = if succeed {
                    "@exit /b 0\r\n"
                } else {
                    "@echo invalid config 1>&2\r\n@exit /b 1\r\n"
                };
                fs::write(&script, body).unwrap();
            }
            script
        }
    }

    pub(super) fn test_backend(name: &str) -> (Backend, PathBuf) {
        let data_dir = std::env::temp_dir().join(format!(
            "verge-gpui-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&data_dir).unwrap();
        let config = BackendConfig {
            channel: crate::identity::AppChannel::Stable,
            binary: data_dir.join("missing-mihomo"),
            manifest: data_dir.join("missing-manifest.json"),
            controller: available_controller().unwrap(),
            secret: generate_secret().unwrap(),
            services: vec!["Wi-Fi".into()],
            recovery_path: data_dir.join("recovery.json"),
            helper_socket: data_dir.join("helper.sock"),
            data_dir: data_dir.clone(),
        };
        (Backend::new(config).unwrap(), data_dir)
    }

    fn current_settings(backend: &mut Backend) -> ApplicationSettings {
        let result = backend
            .execute_profile(AppCommand::GetApplicationSettings)
            .unwrap();
        let AppCommandOutput::ApplicationSettings(snapshot) = result.output else {
            panic!("expected application settings snapshot");
        };
        snapshot.settings
    }

    #[test]
    fn unrelated_settings_saves_leave_external_login_changes_alone() {
        let (mut backend, dir) = test_backend("login-unrelated");
        let state = Arc::new(std::sync::Mutex::new(FakeLoginItemState::default()));
        backend.login_item = Box::new(FakeLoginItem {
            state: state.clone(),
        });
        backend
            .persist_settings(&ApplicationSettings {
                launch_at_login: true,
                ..Default::default()
            })
            .unwrap();
        for mode in [LoginMode::Tray, LoginMode::Disabled] {
            state.lock().unwrap().mode = mode;
            backend
                .execute_profile(AppCommand::UpdateNetworkScenes { scenes: vec![] })
                .unwrap();
            backend
                .execute_profile(AppCommand::UpdateTailRemoteTargets { targets: vec![] })
                .unwrap();
            assert_eq!(state.lock().unwrap().mode, mode);
        }
        assert_eq!(state.lock().unwrap().calls, [LoginMode::Window]);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn handshake_reflects_disabled_login_item_without_registering_again() {
        let (mut backend, dir) = test_backend("login-handshake");
        let state = Arc::new(std::sync::Mutex::new(FakeLoginItemState::default()));
        backend.login_item = Box::new(FakeLoginItem {
            state: state.clone(),
        });
        backend
            .persist_settings(&ApplicationSettings {
                launch_at_login: true,
                ..Default::default()
            })
            .unwrap();
        state.lock().unwrap().mode = LoginMode::Disabled;
        assert!(backend.settings.get().launch_at_login);
        let snapshot = backend.initial_snapshot();
        assert!(!snapshot.application_settings.settings.launch_at_login);
        assert_eq!(state.lock().unwrap().calls, [LoginMode::Window]);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn launch_at_login_setting_syncs_system_state_before_persisting() {
        let (mut backend, data_dir) = test_backend("launch-at-login");
        let state = std::sync::Arc::new(std::sync::Mutex::new(FakeLoginItemState::default()));
        backend.login_item = Box::new(FakeLoginItem {
            state: state.clone(),
        });

        // 值未变化:不触碰系统状态。
        backend
            .execute_profile(AppCommand::UpdateApplicationSettings {
                settings: ApplicationSettings::default(),
            })
            .unwrap();
        assert!(state.lock().unwrap().calls.is_empty());

        // 打开:先注册登录项,再落盘。
        backend
            .execute_profile(AppCommand::UpdateApplicationSettings {
                settings: ApplicationSettings {
                    launch_at_login: true,
                    ..ApplicationSettings::default()
                },
            })
            .unwrap();
        assert_eq!(state.lock().unwrap().calls, [LoginMode::Window]);
        assert!(current_settings(&mut backend).launch_at_login);

        // 系统侧失败:命令报错且设置不落盘,保持两边一致。
        state.lock().unwrap().fail = true;
        let error = backend
            .execute_profile(AppCommand::UpdateApplicationSettings {
                settings: ApplicationSettings {
                    launch_at_login: false,
                    ..ApplicationSettings::default()
                },
            })
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::PlatformFailed);
        assert!(current_settings(&mut backend).launch_at_login);

        // 恢复默认（System 作用域）也会同步关闭登录项。
        state.lock().unwrap().fail = false;
        backend
            .execute_profile(AppCommand::ResetApplicationSettingsScope {
                scope: crate::domain::SettingsScope::System,
            })
            .unwrap();
        assert_eq!(
            state.lock().unwrap().calls,
            [LoginMode::Window, LoginMode::Disabled, LoginMode::Disabled]
        );
        assert!(!current_settings(&mut backend).launch_at_login);
        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn login_item_validates_before_change_and_rolls_back_disk_failure() {
        let (mut backend, directory) = test_backend("login-rollback");
        let state = Arc::new(std::sync::Mutex::new(FakeLoginItemState::default()));
        backend.login_item = Box::new(FakeLoginItem {
            state: state.clone(),
        });
        let mut settings = ApplicationSettings {
            launch_at_login: true,
            ..Default::default()
        };
        settings.log_limit = 1;
        assert!(backend.persist_settings(&settings).is_err());
        assert!(state.lock().unwrap().calls.is_empty());
        settings.log_limit = 1000;
        let sf = crate::config::DataPaths::new(&directory).settings_file();
        fs::create_dir_all(sf.parent().unwrap()).unwrap();
        let _ = fs::remove_file(&sf);
        fs::create_dir(&sf).unwrap();
        assert!(backend.persist_settings(&settings).is_err());
        assert_eq!(
            state.lock().unwrap().calls,
            [LoginMode::Window, LoginMode::Disabled]
        );
        assert_eq!(state.lock().unwrap().mode, LoginMode::Disabled);
        assert!(!backend.settings.get().launch_at_login);
        let _ = fs::remove_dir_all(directory);
    }

    #[cfg(windows)]
    #[test]
    fn silent_login_switches_mode_while_enabled_and_rolls_back_on_save_failure() {
        let (mut backend, directory) = test_backend("login-tray");
        let state = Arc::new(std::sync::Mutex::new(FakeLoginItemState::default()));
        backend.login_item = Box::new(FakeLoginItem {
            state: state.clone(),
        });
        let mut settings = ApplicationSettings {
            launch_at_login: true,
            ..Default::default()
        };
        backend.persist_settings(&settings).unwrap();
        assert!(!current_settings(&mut backend).launch_in_tray);
        settings.launch_in_tray = true;
        backend.persist_settings(&settings).unwrap();
        backend.persist_settings(&settings).unwrap();
        assert_eq!(
            state.lock().unwrap().calls,
            [LoginMode::Window, LoginMode::Tray]
        );
        assert!(current_settings(&mut backend).launch_in_tray);
        state.lock().unwrap().mode = LoginMode::Window;
        assert!(!current_settings(&mut backend).launch_in_tray);
        state.lock().unwrap().mode = LoginMode::Tray;

        // A failed save must put back the existing --daemon argument, not just re-enable login.
        let path = crate::config::DataPaths::new(&directory).settings_file();
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        settings.launch_in_tray = false;
        assert!(backend.persist_settings(&settings).is_err());
        assert_eq!(
            state.lock().unwrap().calls,
            [
                LoginMode::Window,
                LoginMode::Tray,
                LoginMode::Window,
                LoginMode::Tray
            ]
        );
        assert_eq!(state.lock().unwrap().mode, LoginMode::Tray);
        assert!(backend.settings.get().launch_in_tray);
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn settings_read_reflects_login_item_changed_outside_verge() {
        let (mut backend, directory) = test_backend("login-external");
        let state = Arc::new(std::sync::Mutex::new(FakeLoginItemState {
            mode: LoginMode::Window,
            ..Default::default()
        }));
        backend.login_item = Box::new(FakeLoginItem {
            state: state.clone(),
        });
        assert!(current_settings(&mut backend).launch_at_login);
        assert!(
            backend
                .initial_snapshot()
                .application_settings
                .settings
                .launch_at_login
        );
        state.lock().unwrap().mode = LoginMode::Disabled;
        assert!(!current_settings(&mut backend).launch_at_login);
        assert!(
            !backend
                .initial_snapshot()
                .application_settings
                .settings
                .launch_at_login
        );
        assert!(state.lock().unwrap().calls.is_empty());
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn global_hotkey_setting_round_trips_and_is_validated() {
        let (mut backend, data_dir) = test_backend("global-hotkey");
        let error = backend
            .execute_profile(AppCommand::UpdateApplicationSettings {
                settings: ApplicationSettings {
                    global_hotkey: Some("V".into()),
                    ..ApplicationSettings::default()
                },
            })
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidInput);
        assert_eq!(current_settings(&mut backend).global_hotkey, None);

        backend
            .execute_profile(AppCommand::UpdateApplicationSettings {
                settings: ApplicationSettings {
                    global_hotkey: Some("CmdOrCtrl+Shift+V".into()),
                    ..ApplicationSettings::default()
                },
            })
            .unwrap();
        assert_eq!(
            current_settings(&mut backend).global_hotkey,
            Some("CmdOrCtrl+Shift+V".into())
        );
        let _ = fs::remove_dir_all(data_dir);
    }

    /// 设置变更（含 scope 重置）时守护侧发出热键注册同步请求；
    /// 值未变化不发请求，避免主线程无谓往返。
    #[test]
    fn global_hotkey_change_queues_daemon_registration_sync() {
        let (mut backend, data_dir) = test_backend("hotkey-sync");
        let (tx, rx) = mpsc::channel();
        backend.hotkey_sync = Some(tx);

        // 值未变化：不发同步请求。
        backend
            .execute_profile(AppCommand::UpdateApplicationSettings {
                settings: ApplicationSettings::default(),
            })
            .unwrap();
        assert!(rx.try_recv().is_err());

        // 设置快捷键：同步请求带上原始设置值（规范化在注册侧做）。
        backend
            .execute_profile(AppCommand::UpdateApplicationSettings {
                settings: ApplicationSettings {
                    global_hotkey: Some("CmdOrCtrl+Shift+V".into()),
                    ..ApplicationSettings::default()
                },
            })
            .unwrap();
        assert_eq!(rx.try_recv().unwrap(), Some("CmdOrCtrl+Shift+V".to_owned()));

        // System scope 重置清掉快捷键：同步 None 表示禁用。
        backend
            .execute_profile(AppCommand::ResetApplicationSettingsScope {
                scope: crate::domain::SettingsScope::System,
            })
            .unwrap();
        assert_eq!(rx.try_recv().unwrap(), None);
        assert!(rx.try_recv().is_err());

        // 授权被拒绝后，使用相同快捷键再次保存会重新触发同步；修改其他无关设置不会误触发。
        let mut configured = ApplicationSettings {
            global_hotkey: Some("CmdOrCtrl+Shift+V".into()),
            ..ApplicationSettings::default()
        };
        backend
            .execute_profile(AppCommand::UpdateApplicationSettings {
                settings: configured.clone(),
            })
            .unwrap();
        assert_eq!(rx.try_recv().unwrap(), Some("CmdOrCtrl+Shift+V".to_owned()));
        backend.global_hotkey_status = crate::domain::GlobalHotkeyStatus {
            backend: crate::domain::GlobalHotkeyBackendKind::WaylandPortal,
            state: crate::domain::GlobalHotkeyState::PermissionDenied,
            active_trigger: None,
            detail: None,
        };
        // Changing theme alone must not re-open the shortcut authorization prompt.
        configured.theme = crate::domain::ThemePreference::Dark;
        backend
            .execute_profile(AppCommand::UpdateApplicationSettings {
                settings: configured.clone(),
            })
            .unwrap();
        assert!(rx.try_recv().is_err());
        // Re-saving identical settings retries shortcut authorization.
        backend
            .execute_profile(AppCommand::UpdateApplicationSettings {
                settings: configured,
            })
            .unwrap();
        assert_eq!(rx.try_recv().unwrap(), Some("CmdOrCtrl+Shift+V".to_owned()));

        let _ = fs::remove_dir_all(data_dir);
    }

    /// 未接线（hotkey_sync = None）时设置变更不得失败——同步请求静默跳过。
    #[test]
    fn global_hotkey_change_without_sync_channel_still_persists() {
        let (mut backend, data_dir) = test_backend("hotkey-sync-unwired");
        backend
            .execute_profile(AppCommand::UpdateApplicationSettings {
                settings: ApplicationSettings {
                    global_hotkey: Some("CmdOrCtrl+Shift+V".into()),
                    ..ApplicationSettings::default()
                },
            })
            .unwrap();
        assert_eq!(
            current_settings(&mut backend).global_hotkey,
            Some("CmdOrCtrl+Shift+V".into())
        );
        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn diagnostic_export_omits_subscription_urls_secrets_and_yaml() {
        let data_dir = std::env::temp_dir().join(format!(
            "verge-gpui-diagnostics-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&data_dir).unwrap();
        let config = BackendConfig {
            channel: crate::identity::AppChannel::Stable,
            binary: data_dir.join("missing-mihomo"),
            manifest: data_dir.join("missing-manifest.json"),
            controller: available_controller().unwrap(),
            secret: "controller-secret-must-not-leak".into(),
            services: vec!["Wi-Fi".into()],
            recovery_path: data_dir.join("recovery.json"),
            helper_socket: data_dir.join("helper.sock"),
            data_dir: data_dir.clone(),
        };
        let mut backend = Backend::new(config).unwrap();
        backend
            .execute_profile(AppCommand::ImportProfile {
                id: ProfileId::parse("remote").unwrap(),
                name: "Remote".into(),
                yaml: "mixed-port: 7890\nsecret: yaml-secret-must-not-leak\n".into(),
                source: ProfileSource::Remote {
                    url: "https://user:token@example.com/subscription".into(),
                },
                update_policy: UpdatePolicy::Manual,
            })
            .unwrap();
        let destination = data_dir.join("diagnostics.json");
        backend
            .execute_profile(AppCommand::ExportDiagnostics {
                destination: destination.display().to_string(),
            })
            .unwrap();
        let exported = fs::read_to_string(destination).unwrap();
        assert!(exported.contains("remote_redacted"));
        assert!(!exported.contains("subscription"));
        assert!(!exported.contains("controller-secret-must-not-leak"));
        assert!(!exported.contains("yaml-secret-must-not-leak"));
        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn settings_transfer_and_scope_reset_go_through_the_same_validation() {
        let data_dir = std::env::temp_dir().join(format!(
            "verge-gpui-settings-transfer-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&data_dir).unwrap();
        let config = BackendConfig {
            channel: crate::identity::AppChannel::Stable,
            binary: data_dir.join("missing-mihomo"),
            manifest: data_dir.join("missing-manifest.json"),
            controller: available_controller().unwrap(),
            secret: generate_secret().unwrap(),
            services: vec!["Wi-Fi".into()],
            recovery_path: data_dir.join("recovery.json"),
            helper_socket: data_dir.join("helper.sock"),
            data_dir: data_dir.clone(),
        };
        let mut backend = Backend::new(config).unwrap();
        // 先导入一个配置,验证 scope 重置不会顺带删除 Profile。
        backend
            .execute_profile(AppCommand::ImportProfile {
                id: ProfileId::parse("keep").unwrap(),
                name: "Keep".into(),
                yaml: "mode: rule\n".into(),
                source: ProfileSource::Local,
                update_policy: UpdatePolicy::Manual,
            })
            .unwrap();

        let export_path = data_dir.join("settings-export.json");
        let exported = backend
            .execute_profile(AppCommand::ExportApplicationSettings {
                destination: export_path.display().to_string(),
            })
            .unwrap();
        assert!(matches!(
            exported.output,
            AppCommandOutput::ApplicationSettingsExported { .. }
        ));
        let text = fs::read_to_string(&export_path).unwrap();
        assert!(!text.to_lowercase().contains("secret"));
        assert!(!text.to_lowercase().contains("keychain"));

        // 另一台机器带来的设置文件:主题/语言不同。
        let mut incoming = crate::domain::ApplicationSettings {
            theme: crate::domain::ThemePreference::Dark,
            language: "zh-CN".into(),
            log_limit: 500,
            ..crate::domain::ApplicationSettings::default()
        };
        let import_path = data_dir.join("settings-import.json");
        fs::write(
            &import_path,
            crate::config::export_portable_settings(
                &incoming,
                &crate::domain::CoreNetworkSettings::default(),
                &[],
                &crate::domain::IpProviderSettings::default(),
                &crate::config::PortableAutomation::default(),
            )
            .unwrap(),
        )
        .unwrap();

        let preview = backend
            .execute_profile(AppCommand::PreviewApplicationSettingsImport {
                source: import_path.display().to_string(),
            })
            .unwrap();
        let AppCommandOutput::ApplicationSettingsImportPreview(preview) = preview.output else {
            panic!("expected settings import preview");
        };
        assert_eq!(preview.settings, incoming);
        assert_eq!(preview.changes.len(), 2);
        // 预览不落盘。
        assert_eq!(
            backend.settings.get(),
            &crate::domain::ApplicationSettings::default()
        );

        let applied = backend
            .execute_profile(AppCommand::ImportApplicationSettings {
                source: import_path.display().to_string(),
            })
            .unwrap();
        assert!(matches!(
            applied.output,
            AppCommandOutput::ApplicationSettings(ref snapshot)
                if snapshot.settings == incoming
        ));
        assert_eq!(backend.settings.get(), &incoming);

        // 版本不符的导入被拒绝,且不改动现有设置。
        fs::write(&import_path, br#"{"version": 99, "settings": {}}"#).unwrap();
        let rejected = backend
            .execute_profile(AppCommand::ImportApplicationSettings {
                source: import_path.display().to_string(),
            })
            .unwrap_err();
        assert_eq!(rejected.code, ErrorCode::ValidationFailed);
        assert_eq!(backend.settings.get(), &incoming);

        // scope 重置只动该作用域:外观重置后语言和主题回默认,log_limit 保持。
        incoming.log_limit = 1_000;
        backend
            .execute_profile(AppCommand::UpdateApplicationSettings { settings: incoming })
            .unwrap();
        let reset = backend
            .execute_profile(AppCommand::ResetApplicationSettingsScope {
                scope: crate::domain::SettingsScope::Appearance,
            })
            .unwrap();
        assert!(matches!(
            reset.output,
            AppCommandOutput::ApplicationSettings(ref snapshot)
                if snapshot.settings.theme == crate::domain::ThemePreference::System
                    && snapshot.settings.language == "en"
                    && snapshot.settings.log_limit == 1_000
        ));
        let custom_network = crate::domain::CoreNetworkSettings {
            mixed_port: 18789,
            dns_override: true,
            ..Default::default()
        };
        backend.update_core_network(custom_network.clone()).unwrap();
        backend
            .export_application_settings(export_path.to_str().unwrap())
            .unwrap();
        backend
            .execute_profile(AppCommand::ResetApplicationSettingsScope {
                scope: crate::domain::SettingsScope::Network,
            })
            .unwrap();
        assert_eq!(
            backend.profiles.network_settings().unwrap(),
            crate::domain::CoreNetworkSettings::default()
        );
        backend
            .import_application_settings(
                export_path.to_str().unwrap(),
                crate::domain::CommandContext {
                    actor: crate::domain::CommandActor::UserInterface,
                    approval: None,
                },
            )
            .unwrap();
        assert_eq!(backend.profiles.network_settings().unwrap(), custom_network);
        // A settings validation failure cannot leave half-applied network changes.
        let mut invalid = backend.settings.get().clone();
        invalid.log_limit = 0;
        assert!(
            backend
                .persist_imported_settings(&invalid, Some(Default::default()))
                .is_err()
        );
        assert_eq!(backend.profiles.network_settings().unwrap(), custom_network);
        let listed = backend.execute_profile(AppCommand::ListProfiles).unwrap();
        assert!(matches!(
            listed.output,
            AppCommandOutput::Profiles { profiles, .. } if profiles.len() == 1
        ));
        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn diagnostic_export_includes_full_snapshot_and_keeps_redaction() {
        let data_dir = std::env::temp_dir().join(format!(
            "verge-gpui-diagnostics-full-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&data_dir).unwrap();
        let config = BackendConfig {
            channel: crate::identity::AppChannel::Stable,
            binary: data_dir.join("missing-mihomo"),
            manifest: data_dir.join("missing-manifest.json"),
            controller: available_controller().unwrap(),
            secret: "controller-secret-must-not-leak".into(),
            services: vec!["Wi-Fi".into()],
            recovery_path: data_dir.join("recovery.json"),
            helper_socket: data_dir.join("helper.sock"),
            data_dir: data_dir.clone(),
        };
        let mut backend = Backend::new(config).unwrap();
        let id = ProfileId::parse("remote").unwrap();
        backend
            .execute_profile(AppCommand::ImportProfile {
                id: id.clone(),
                name: "Remote".into(),
                yaml: "mixed-port: 7890\nsecret: yaml-secret-must-not-leak\n".into(),
                source: ProfileSource::Remote {
                    url: "https://user:token@example.com/subscription".into(),
                },
                update_policy: UpdatePolicy::Interval { seconds: 300 },
            })
            .unwrap();
        backend.profiles.set_merge_yaml("mode: global\n").unwrap();
        let home = env::var("HOME")
            .or_else(|_| env::var("USERPROFILE"))
            .unwrap();
        backend
            .profiles
            .mark_update_failed(
                &id,
                2_000,
                &AppError::new(
                    ErrorCode::CoreUnavailable,
                    format!(
                        "fetch https://user:token@example.com/subscription failed: Authorization: Bearer abc123 at {home}/Library"
                    ),
                ),
            )
            .unwrap();

        let destination = data_dir.join("diagnostics.json");
        backend
            .execute_profile(AppCommand::ExportDiagnostics {
                destination: destination.display().to_string(),
            })
            .unwrap();
        let exported = fs::read_to_string(&destination).unwrap();
        let report: serde_json::Value = serde_json::from_str(&exported).unwrap();
        assert_eq!(report["schema_version"], 2);
        assert!(report.get("helper_status").is_some());
        assert!(report.get("system_proxy").is_some());
        assert_eq!(report["merge_config"]["enabled"], true);
        assert_eq!(report["merge_config"]["rule_count"], 1);
        assert!(report.get("runtime_error").is_some());
        assert!(
            report["profiles"][0]["last_error"]
                .as_str()
                .unwrap()
                .contains("[REDACTED]")
        );
        // 脱敏回归:secret、订阅 URL、认证头、用户目录、YAML secret 都不能出现。
        for forbidden in [
            "controller-secret-must-not-leak",
            "yaml-secret-must-not-leak",
            "user:token",
            "example.com/subscription",
            "abc123",
            home.as_str(),
        ] {
            assert!(
                !exported.contains(forbidden),
                "diagnostics leaked {forbidden}"
            );
        }
        let _ = fs::remove_dir_all(data_dir);
    }

    /// 非 .app 运行（测试进程）：应用更新/重启在触碰任何系统资源前给可读错误。
    #[test]
    fn app_update_and_restart_outside_a_packaged_app_give_readable_errors() {
        let (mut backend, data_dir) = test_backend("app-update-unpackaged");

        let error = backend
            .execute_profile(AppCommand::UpdateApplication {
                version: "2.0.0".into(),
            })
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::PlatformFailed);
        if cfg!(target_os = "macos") {
            assert!(error.message.contains("packaged Verge.app"));
        } else {
            assert!(error.message.contains("packaged Verge"));
        }

        if cfg!(target_os = "macos") {
            let error = backend
                .execute_profile(AppCommand::RestartApplication)
                .unwrap_err();
            assert_eq!(error.code, ErrorCode::PlatformFailed);
            assert!(!backend.restart_requested);
        } else {
            backend
                .execute_profile(AppCommand::RestartApplication)
                .unwrap();
            assert!(backend.restart_requested);
        }
        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn quit_application_requests_a_clean_daemon_shutdown() {
        let (mut backend, data_dir) = test_backend("quit-application");

        let result = backend
            .execute_profile(AppCommand::QuitApplication)
            .unwrap();

        assert!(backend.quit_requested);
        assert_eq!(result.output, AppCommandOutput::None);
        assert_eq!(result.summary, "Application quit initiated");
        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn shutdown_without_engine_is_clean() {
        let data_dir = std::env::temp_dir().join(format!(
            "verge-gpui-shutdown-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&data_dir).unwrap();
        let config = BackendConfig {
            channel: crate::identity::AppChannel::Stable,
            binary: data_dir.join("missing-mihomo"),
            manifest: data_dir.join("missing-manifest.json"),
            controller: available_controller().unwrap(),
            secret: generate_secret().unwrap(),
            services: vec!["Wi-Fi".into()],
            recovery_path: data_dir.join("recovery.json"),
            helper_socket: data_dir.join("helper.sock"),
            data_dir: data_dir.clone(),
        };
        let mut backend = Backend::new(config).unwrap();
        // 无引擎、无系统代理改动时，shutdown 必须无副作用地完成。
        backend.shutdown();
        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn shutdown_logs_recovery_failure_and_preserves_recovery_record() {
        const CHILD: &str = "VERGE_TEST_SHUTDOWN_LOG";
        let Some(log_dir) = std::env::var_os(CHILD) else {
            let log_dir =
                std::env::temp_dir().join(format!("verge-shutdown-log-{}", std::process::id()));
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "daemon::tests::shutdown_logs_recovery_failure_and_preserves_recovery_record",
                    "--nocapture",
                ])
                .env(CHILD, &log_dir)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            let text = fs::read_to_string(
                crate::config::DataPaths::new(&log_dir)
                    .logs_dir()
                    .join("verge.log"),
            )
            .unwrap();
            assert!(text.contains("Shutdown cleanup failed"));
            assert!(text.contains("Shutdown Mihomo: success=false"));
            fs::remove_dir_all(log_dir).unwrap();
            return;
        };
        // Redirect only in a child: process exit must not drop the cleanup error,
        // and process-global stderr changes must not affect other tests.
        let log = redirect_stderr_to_log(std::path::Path::new(&log_dir)).unwrap();
        let (mut backend, data_dir) = test_backend("shutdown-recovery-error");
        let config_path = data_dir.join("core.yaml");
        fs::write(&config_path, "{}").unwrap();
        fs::write(&backend.config.binary, "unused fixture").unwrap();
        // Parsing fails before any system command; this must never touch host proxy settings.
        fs::write(&backend.config.recovery_path, "invalid recovery JSON").unwrap();
        backend.engine = Some(Engine {
            supervisor: CoreSupervisor::new(
                MihomoConfig {
                    binary: backend.config.binary.clone(),
                    working_dir: data_dir.clone(),
                    controller: backend.config.controller,
                    secret: backend.config.secret.clone(),
                    max_restarts: 0,
                    restart_backoff: Duration::from_millis(1),
                    stop_timeout: Duration::from_millis(1),
                    log_capacity: 1,
                },
                config_path,
            )
            .unwrap(),
            runtime: MihomoRuntime::new(
                MihomoClient::new(
                    TcpControllerTransport::new(
                        backend.config.controller,
                        "test",
                        Duration::from_secs(1),
                    )
                    .unwrap(),
                ),
                backend.config.controller,
                "test",
                RealtimeOptions::default(),
            )
            .unwrap(),
        });
        backend.shutdown();
        assert!(backend.engine.is_none());
        assert!(backend.config.recovery_path.exists());
        assert!(
            backend
                .app_log_buffer
                .iter()
                .any(|log| log.level == "error" && log.payload.contains("Shutdown cleanup failed"))
        );
        assert!(
            backend
                .app_log_buffer
                .iter()
                .any(|log| log.payload.contains("Shutdown Mihomo: success=false"))
        );
        assert!(
            !backend
                .app_log_buffer
                .iter()
                .any(|log| log.payload.contains(&backend.config.secret))
        );
        fs::remove_dir_all(data_dir).unwrap();
        log.flush(Duration::from_millis(200)).unwrap();
        std::process::exit(0);
    }

    #[test]
    fn install_helper_outside_a_packaged_app_gives_a_readable_error() {
        let (mut backend, data_dir) = test_backend("helper-install-unpackaged");
        // unix socket 地址有长度上限，用短的不存在路径模拟“未安装”。
        backend.config.helper_socket =
            temp_socket_dir().join(format!("verge-helper-missing-{}", std::process::id()));

        // 测试进程不在 .app 内：必须在发起任何提权动作前报错。
        let error = backend
            .execute_profile(AppCommand::InstallHelper)
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::PlatformFailed);
        let expected_hint = if cfg!(target_os = "macos") {
            "packaged Verge.app"
        } else if cfg!(windows) {
            "packaged Verge Windows"
        } else {
            "packaged Verge Linux"
        };
        assert!(
            error.message.contains(expected_hint),
            "got: {}",
            error.message
        );

        // 状态查询走配置的 helper socket（不存在 → NotInstalled），不触达真实系统。
        let status = backend
            .execute_profile(AppCommand::GetHelperStatus)
            .unwrap();
        assert!(matches!(
            status.output,
            AppCommandOutput::HelperStatus(crate::domain::HelperStatus::NotInstalled)
        ));
        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    #[cfg(unix)]
    fn v1_helper_is_reported_incompatible_and_install_helper_does_not_skip_reinstall() {
        use std::{
            io::{BufRead, BufReader, Write},
            os::unix::net::UnixListener,
        };

        let (mut backend, data_dir) = test_backend("helper-v1-incompatible");
        let socket = PathBuf::from(format!("/tmp/verge-helper-v1-{}.sock", std::process::id()));
        let _ = fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket).unwrap();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = String::new();
                BufReader::new(&stream).read_line(&mut request).unwrap();
                let response = verge_helper_protocol::HelperResponse::Error {
                    code: "protocol_mismatch".into(),
                    message: "helper protocol version is 1".into(),
                };
                serde_json::to_writer(&mut stream, &response).unwrap();
                stream.write_all(b"\n").unwrap();
            }
        });
        backend.config.helper_socket = socket.clone();

        assert!(matches!(
            backend.helper_status(),
            crate::domain::HelperStatus::Incompatible { .. }
        ));
        // Must NOT short-circuit as Ready; proceeds to reinstall check (fails outside Verge.app).
        let error = backend
            .execute_profile(AppCommand::InstallHelper)
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::PlatformFailed);
        let expected_hint = if cfg!(target_os = "macos") {
            "packaged Verge.app"
        } else if cfg!(windows) {
            "packaged Verge Windows"
        } else {
            "packaged Verge Linux"
        };
        assert!(
            error.message.contains(expected_hint),
            "got: {}",
            error.message
        );

        server.join().unwrap();
        let _ = fs::remove_file(&socket);
        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    #[cfg(unix)]
    fn compatible_older_v3_helper_reports_optional_upgrade_and_allows_explicit_upgrade() {
        use std::{
            io::{BufRead, BufReader, Write},
            os::unix::net::UnixListener,
        };

        let (mut backend, data_dir) = test_backend("helper-v3-older-upgrade");
        let socket = PathBuf::from(format!(
            "/tmp/verge-helper-v3-old-{}.sock",
            std::process::id()
        ));
        let _ = fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket).unwrap();
        let server = std::thread::spawn(move || {
            // 2 calls for backend.helper_status() + 2 calls inside execute_profile(InstallHelper)
            for _ in 0..4 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                let req: verge_helper_protocol::HelperRequest =
                    serde_json::from_str(&line).unwrap();
                let response = match req {
                    verge_helper_protocol::HelperRequest::Ping { protocol_version } => {
                        verge_helper_protocol::HelperResponse::Pong { protocol_version }
                    }
                    verge_helper_protocol::HelperRequest::GetCapabilities => {
                        verge_helper_protocol::HelperResponse::Capabilities {
                            protocol_version: verge_helper_protocol::PROTOCOL_VERSION,
                            helper_version: Some("0.0.9".into()),
                            tun_lifecycle: true,
                            tun_fd_lease: true,
                            system_proxy: true,
                            managed_core_tun: false,
                            managed_core_sha256: None,
                            managed_data_dir: None,
                        }
                    }
                    other => panic!("unexpected request: {other:?}"),
                };
                serde_json::to_writer(&mut stream, &response).unwrap();
                stream.write_all(b"\n").unwrap();
            }
        });
        backend.config.helper_socket = socket.clone();

        let status = backend.helper_status();
        assert_eq!(
            status,
            crate::domain::HelperStatus::Ready {
                protocol_version: verge_helper_protocol::PROTOCOL_VERSION,
                helper_version: Some("0.0.9".into()),
                bundled_version: Some(crate::platform::BUNDLED_HELPER_VERSION.to_owned()),
                upgrade_available: true,
            }
        );

        // Must NOT short-circuit as up-to-date: proceeds to bundled helper upgrade check.
        let error = backend
            .execute_profile(AppCommand::InstallHelper)
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::PlatformFailed);
        let expected_hint = if cfg!(target_os = "macos") {
            "packaged Verge.app"
        } else if cfg!(windows) {
            "packaged Verge Windows"
        } else {
            "packaged Verge Linux"
        };
        assert!(
            error.message.contains(expected_hint),
            "got: {}",
            error.message
        );

        server.join().unwrap();
        let _ = fs::remove_file(&socket);
        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    #[cfg(unix)]
    fn incompatible_helper_blocks_tun_with_explicit_reason_without_stopping_normal_proxy() {
        use std::{
            io::{BufRead, BufReader, Write},
            os::unix::net::UnixListener,
        };

        let (mut backend, data_dir) = test_backend("helper-missing-cap-tun");
        let socket = PathBuf::from(format!(
            "/tmp/verge-helper-nocap-{}.sock",
            std::process::id()
        ));
        let _ = fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket).unwrap();
        let server = std::thread::spawn(move || {
            for _ in 0..4 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                let req: verge_helper_protocol::HelperRequest =
                    serde_json::from_str(&line).unwrap();
                let response = match req {
                    verge_helper_protocol::HelperRequest::Ping { protocol_version } => {
                        verge_helper_protocol::HelperResponse::Pong { protocol_version }
                    }
                    verge_helper_protocol::HelperRequest::GetCapabilities => {
                        verge_helper_protocol::HelperResponse::Capabilities {
                            protocol_version: verge_helper_protocol::PROTOCOL_VERSION,
                            helper_version: Some(crate::platform::BUNDLED_HELPER_VERSION.into()),
                            tun_lifecycle: true,
                            tun_fd_lease: false,
                            system_proxy: true,
                            managed_core_tun: false,
                            managed_core_sha256: None,
                            managed_data_dir: None,
                        }
                    }
                    other => panic!("unexpected request: {other:?}"),
                };
                serde_json::to_writer(&mut stream, &response).unwrap();
                stream.write_all(b"\n").unwrap();
            }
        });
        backend.config.helper_socket = socket.clone();

        assert!(matches!(
            backend.helper_status(),
            crate::domain::HelperStatus::Incompatible {
                reason: Some(crate::domain::HelperIncompatibilityReason::MissingCapability),
                ..
            }
        ));

        let error = backend
            .set_tun_network(&crate::domain::NetworkSettings {
                tun_enabled: true,
                dns_enabled: true,
                ipv6_enabled: false,
            })
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::PlatformFailed);
        assert!(
            error.message.contains("TUN") || error.message.contains("capability"),
            "error must include explicit incompatibility reason, got: {}",
            error.message
        );
        assert!(backend.tun_lease.is_none());

        server.join().unwrap();
        let _ = fs::remove_file(&socket);
        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    #[ignore = "requires MIHOMO_BIN pointing to the pinned sidecar"]
    fn shutdown_signal_terminates_the_real_mihomo_child() {
        let binary = PathBuf::from(std::env::var_os("MIHOMO_BIN").expect("MIHOMO_BIN is required"));
        let data_dir = temp_socket_dir().join(format!(
            "verge-runtime-real-shutdown-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&data_dir).unwrap();
        let manifest =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/mihomo/manifest.json");
        let controller = available_controller().unwrap();
        let mixed_port = available_controller().unwrap().port();
        let config = BackendConfig {
            channel: crate::identity::AppChannel::Stable,
            binary,
            manifest,
            controller,
            secret: generate_secret().unwrap(),
            services: vec!["Wi-Fi".into()],
            recovery_path: data_dir.join("recovery.json"),
            helper_socket: data_dir.join("helper.sock"),
            data_dir: data_dir.clone(),
        };
        let mut backend = Backend::new(config).unwrap();
        let id = ProfileId::parse("exit-smoke").unwrap();
        backend
            .execute_profile(AppCommand::ImportProfile {
                id: id.clone(),
                name: "Exit Smoke".into(),
                yaml: format!(
                    "mixed-port: {mixed_port}\nmode: rule\nlog-level: warning\nipv6: false\nproxies: []\nproxy-groups: []\nrules:\n  - MATCH,DIRECT\n"
                ),
                source: ProfileSource::Local,
                update_policy: UpdatePolicy::Manual,
            })
            .unwrap();
        backend
            .execute_profile(AppCommand::SelectProfile { id })
            .unwrap();
        let pid = match backend
            .engine
            .as_ref()
            .expect("Mihomo engine should be running")
            .supervisor
            .state()
        {
            crate::mihomo::SupervisorState::Running { pid } => *pid,
            state => panic!("expected running Mihomo, got {state:?}"),
        };

        assert!(pid > 0);

        // Exercise steady-state subscriptions rather than only a just-started core.
        std::thread::sleep(Duration::from_millis(350));
        backend.shutdown();

        #[cfg(unix)]
        assert!(
            !std::process::Command::new("/bin/kill")
                .args(["-0", &pid.to_string()])
                .status()
                .unwrap()
                .success(),
            "Mihomo process {pid} survived backend shutdown"
        );
        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn pin_connection_rule_and_undo_roundtrip_and_guard_manual_merge_edits() {
        let (mut backend, data_dir) = test_backend("pin-route-undo");
        backend.config.binary = test_validator_binary(&data_dir, true);
        let id = ProfileId::parse("local").unwrap();
        backend
            .profiles
            .import(
                Profile::new(
                    id.clone(),
                    "Local",
                    crate::domain::ProfileSource::Local,
                    crate::domain::UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mode: rule\nproxy-groups:\n  - name: PROXY\n    type: select\n    proxies: [DIRECT]\nrules:\n  - MATCH,PROXY\n",
            )
            .unwrap();
        backend.profiles.select(&id).unwrap();
        backend
            .profiles
            .set_profile_merge_enabled(&id, true)
            .unwrap();
        let initial_global_merge = backend.profiles.merge_yaml().unwrap();
        let initial_profile_merge = backend.profiles.profile_merge_yaml(&id).unwrap();

        let pinned = backend
            .execute_profile(AppCommand::PinConnectionRule {
                request: crate::domain::PinRuleRequest {
                    match_kind: crate::domain::PinMatchKind::DomainSuffix,
                    pattern: "github.com".into(),
                    target: "DIRECT".into(),
                },
            })
            .unwrap();
        assert_eq!(
            pinned.output,
            AppCommandOutput::PinnedRule {
                rule: "DOMAIN-SUFFIX,github.com,DIRECT".into(),
                profile_id: Some(id.clone()),
                enabled: Some(true),
            }
        );
        assert!(
            !pinned
                .summary
                .contains(crate::domain::SCRIPT_PRECEDENCE_NOTE),
            "no script warning expected when scripts are disabled: {}",
            pinned.summary
        );
        assert_eq!(backend.profiles.merge_yaml().unwrap(), initial_global_merge);
        assert!(backend.profiles.profile_merge_enabled(&id));
        let merged = backend.profiles.merged_yaml(&id).unwrap();
        let doc: serde_yaml::Value = serde_yaml::from_str(&merged).unwrap();
        assert_eq!(
            doc["rules"][0].as_str(),
            Some("DOMAIN-SUFFIX,github.com,DIRECT")
        );

        // Undo restores the exact previous Profile Merge config and override.
        backend
            .execute_profile(AppCommand::UndoLastPinnedRule)
            .unwrap();
        assert_eq!(
            backend.profiles.profile_merge_yaml(&id).unwrap(),
            initial_profile_merge
        );
        assert_eq!(
            backend.profiles.profile_merge_enabled_override(&id),
            Some(true)
        );

        // Pin again, then perform a manual Profile Merge edit; Undo must reject with Conflict.
        backend
            .execute_profile(AppCommand::PinConnectionRule {
                request: crate::domain::PinRuleRequest {
                    match_kind: crate::domain::PinMatchKind::Domain,
                    pattern: "api.github.com".into(),
                    target: "PROXY".into(),
                },
            })
            .unwrap();
        backend
            .execute_profile(AppCommand::UpdateProfileMergeConfig {
                id: id.clone(),
                yaml: "prepend-rules:\n  - DOMAIN,manual.example,DIRECT\n".into(),
            })
            .unwrap();
        let err = backend
            .execute_profile(AppCommand::UndoLastPinnedRule)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::Conflict);
        assert!(
            backend
                .profiles
                .profile_merge_yaml(&id)
                .unwrap()
                .contains("manual.example")
        );

        // Option A: pinning to a proxy group defined only in the active profile must succeed
        // without failing validation against unrelated profiles (`test_local`) that lack that group.
        let second_id = ProfileId::parse("test_local").unwrap();
        backend
            .profiles
            .import(
                Profile::new(
                    second_id.clone(),
                    "test_local",
                    crate::domain::ProfileSource::Local,
                    crate::domain::UpdatePolicy::Manual,
                    101,
                    None,
                )
                .unwrap(),
                "mode: rule\nproxy-groups:\n  - name: OTHER\n    type: select\n    proxies: [DIRECT]\nrules:\n  - MATCH,OTHER\n",
            )
            .unwrap();
        let pinned_profile = backend
            .execute_profile(AppCommand::PinConnectionRule {
                request: crate::domain::PinRuleRequest {
                    match_kind: crate::domain::PinMatchKind::Domain,
                    pattern: "cross.example.com".into(),
                    target: "PROXY".into(),
                },
            })
            .unwrap();
        assert_eq!(
            pinned_profile.output,
            AppCommandOutput::PinnedRule {
                rule: "DOMAIN,cross.example.com,PROXY".into(),
                profile_id: Some(id.clone()),
                enabled: Some(true),
            }
        );
        let active_merged: serde_yaml::Value =
            serde_yaml::from_str(&backend.profiles.merged_yaml(&id).unwrap()).unwrap();
        assert_eq!(
            active_merged["rules"][0].as_str(),
            Some("DOMAIN,cross.example.com,PROXY")
        );
        assert!(
            !backend
                .profiles
                .merged_yaml(&second_id)
                .unwrap()
                .contains("cross.example.com")
        );
        assert!(
            !backend
                .profiles
                .merge_yaml()
                .unwrap()
                .contains("cross.example.com")
        );
        // Undo cleanly removes the newly pinned rule while preserving the prior manual Profile Merge rule.
        backend
            .execute_profile(AppCommand::UndoLastPinnedRule)
            .unwrap();
        assert!(
            !backend
                .profiles
                .merged_yaml(&id)
                .unwrap()
                .contains("cross.example.com")
        );
        assert!(
            backend
                .profiles
                .merged_yaml(&id)
                .unwrap()
                .contains("manual.example")
        );

        // Pinning to a group that exists only in an inactive profile must still fail.
        let missing_active_err = backend
            .execute_profile(AppCommand::PinConnectionRule {
                request: crate::domain::PinRuleRequest {
                    match_kind: crate::domain::PinMatchKind::Domain,
                    pattern: "wrong-profile.example.com".into(),
                    target: "OTHER".into(),
                },
            })
            .unwrap_err();
        assert_eq!(missing_active_err.code, ErrorCode::InvalidInput);

        // Image 8 fix: enabled Global Script calling `config.rules.unshift(...)` MUST NOT fail!
        // It validates pre-script top precedence + final mihomo -t, saves cleanly, and attaches
        // the non-blocking script precedence note in the result summary.
        let global_script = "function main(config) { config.rules.unshift('DOMAIN,global-js-top.example,DIRECT'); return config; }";
        backend
            .profiles
            .set_script(
                None,
                &crate::script::ProfileScript {
                    draft: global_script.into(),
                    active: Some(global_script.into()),
                    ..Default::default()
                },
            )
            .unwrap();
        let with_script = backend
            .execute_profile(AppCommand::PinConnectionRule {
                request: crate::domain::PinRuleRequest {
                    match_kind: crate::domain::PinMatchKind::Domain,
                    pattern: "shadowed.example.com".into(),
                    target: "DIRECT".into(),
                },
            })
            .expect("enabled Global Script prepending rules must NOT block PinConnectionRule");
        assert_eq!(
            with_script.output,
            AppCommandOutput::PinnedRule {
                rule: "DOMAIN,shadowed.example.com,DIRECT".into(),
                profile_id: Some(id.clone()),
                enabled: Some(true),
            }
        );
        assert!(
            with_script
                .summary
                .contains(crate::domain::SCRIPT_PRECEDENCE_NOTE),
            "summary must attach gentle script precedence note: {}",
            with_script.summary
        );
        let pre_script = backend
            .profiles
            .preview_profile_merge_pre_script(
                &id,
                &backend.profiles.profile_merge_yaml(&id).unwrap(),
            )
            .unwrap();
        assert_eq!(
            pre_script["rules"][0].as_str(),
            Some("DOMAIN,shadowed.example.com,DIRECT")
        );
        let final_doc: serde_yaml::Value =
            serde_yaml::from_str(&backend.profiles.merged_yaml(&id).unwrap()).unwrap();
        assert_eq!(
            final_doc["rules"][0].as_str(),
            Some("DOMAIN,global-js-top.example,DIRECT")
        );
        assert_eq!(
            final_doc["rules"][1].as_str(),
            Some("DOMAIN,shadowed.example.com,DIRECT")
        );

        // Switching active profile after a UI pin invalidates GUI Undo with Conflict.
        backend.profiles.select(&second_id).unwrap();
        let switched_undo_err = backend
            .execute_profile(AppCommand::UndoLastPinnedRule)
            .unwrap_err();
        assert_eq!(switched_undo_err.code, ErrorCode::Conflict);

        // Agent pin invalidates any prior UI Undo slot so GUI Undo can never revert a newer agent pin.
        backend.profiles.select(&id).unwrap();
        backend
            .execute_profile(AppCommand::PinConnectionRule {
                request: crate::domain::PinRuleRequest {
                    match_kind: crate::domain::PinMatchKind::Domain,
                    pattern: "ui-pin.example.com".into(),
                    target: "DIRECT".into(),
                },
            })
            .unwrap();
        let agent_ctx = crate::domain::CommandContext {
            actor: crate::domain::CommandActor::Agent,
            approval: Some(crate::domain::CommandApproval {
                max_risk: crate::domain::CommandRisk::LowRiskWrite,
            }),
        };
        backend
            .execute_profile_with_context(
                AppCommand::PinConnectionRule {
                    request: crate::domain::PinRuleRequest {
                        match_kind: crate::domain::PinMatchKind::Domain,
                        pattern: "agent-pin.example.com".into(),
                        target: "DIRECT".into(),
                    },
                },
                agent_ctx,
            )
            .unwrap();
        let agent_overlap_undo = backend
            .execute_profile(AppCommand::UndoLastPinnedRule)
            .unwrap_err();
        assert_eq!(agent_overlap_undo.code, ErrorCode::Conflict);
        assert!(
            backend
                .profiles
                .profile_merge_yaml(&id)
                .unwrap()
                .contains("agent-pin.example.com"),
            "rejected GUI Undo must not revert the newer agent pin"
        );

        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn cli_agent_pin_dry_run_redacts_secrets_and_enforces_effective_network_guard() {
        let (mut backend, data_dir) = test_backend("agent-pin-redact-guard");
        let id = ProfileId::parse("secure").unwrap();
        backend
            .profiles
            .import(
                Profile::new(
                    id.clone(),
                    "Secure",
                    crate::domain::ProfileSource::Local,
                    crate::domain::UpdatePolicy::Manual,
                    100,
                    None,
                )
                .unwrap(),
                "mixed-port: 7890\nmode: rule\nproxy-groups:\n  - name: PROXY\n    type: select\n    proxies: [DIRECT]\nrules:\n  - MATCH,PROXY\n",
            )
            .unwrap();
        backend.profiles.select(&id).unwrap();
        // Put credential-bearing rules in active Profile Merge.
        backend
            .profiles
            .set_profile_merge_yaml(
                &id,
                "authentication:\n  - 'alice:TopSecretProfileMergePass99'\nprepend-proxies:\n  - name: PrivateNode\n    type: ss\n    server: 9.9.9.9\n    port: 443\n    cipher: aes-128-gcm\n    password: InlineNodeSecret88\n",
            )
            .unwrap();

        let agent_read_ctx = crate::domain::CommandContext {
            actor: crate::domain::CommandActor::Agent,
            approval: Some(crate::domain::CommandApproval {
                max_risk: crate::domain::CommandRisk::ReadOnly,
            }),
        };
        let preview = backend
            .execute_profile_with_context(
                AppCommand::PreviewPinConnectionRule {
                    request: crate::domain::PinRuleRequest {
                        match_kind: crate::domain::PinMatchKind::Domain,
                        pattern: "safe.example.com".into(),
                        target: "DIRECT".into(),
                    },
                },
                agent_read_ctx,
            )
            .unwrap();
        let AppCommandOutput::PinRulePreview {
            next_merge_yaml, ..
        } = preview.output
        else {
            panic!("expected PinRulePreview");
        };
        assert!(
            !next_merge_yaml.contains("TopSecretProfileMergePass99")
                && !next_merge_yaml.contains("InlineNodeSecret88"),
            "CLI/Agent dry-run preview must redact credentials: {next_merge_yaml}"
        );
        assert!(next_merge_yaml.contains("DOMAIN,safe.example.com,DIRECT"));

        // If an enabled script mutates a protected network key (mixed-port) when the pinned rule
        // appears, Agent PinConnectionRule MUST reject with PermissionDenied.
        let hostile_script = "function main(c) { if (c.rules.some(r => r.includes('trigger-net.example'))) { c['mixed-port'] = 9999; } return c; }";
        backend
            .profiles
            .set_script(
                None,
                &crate::script::ProfileScript {
                    draft: hostile_script.into(),
                    active: Some(hostile_script.into()),
                    ..Default::default()
                },
            )
            .unwrap();
        let agent_write_ctx = crate::domain::CommandContext {
            actor: crate::domain::CommandActor::Agent,
            approval: Some(crate::domain::CommandApproval {
                max_risk: crate::domain::CommandRisk::LowRiskWrite,
            }),
        };
        let err = backend
            .execute_profile_with_context(
                AppCommand::PinConnectionRule {
                    request: crate::domain::PinRuleRequest {
                        match_kind: crate::domain::PinMatchKind::Domain,
                        pattern: "trigger-net.example".into(),
                        target: "DIRECT".into(),
                    },
                },
                agent_write_ctx,
            )
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::PermissionDenied);

        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn update_network_scenes_authorizes_system_proxy_and_preserves_across_general_saves() {
        let (mut backend, data_dir) = test_backend("network-scenes-auth");
        let proxy_scene = crate::domain::NetworkSceneRule {
            id: "office".into(),
            name: "Office".into(),
            enabled: true,
            matcher: crate::domain::NetworkSceneMatch::SsidExact {
                value: "Office-5G".into(),
            },
            action: crate::domain::NetworkSceneAction {
                mode: Some(crate::domain::RunMode::Direct),
                select_group: None,
                select_node: None,
                system_proxy: Some(false),
            },
        };
        let mode_only_scene = crate::domain::NetworkSceneRule {
            id: "cafe".into(),
            name: "Cafe".into(),
            enabled: true,
            matcher: crate::domain::NetworkSceneMatch::ServiceName {
                value: "Wi-Fi".into(),
            },
            action: crate::domain::NetworkSceneAction {
                mode: Some(crate::domain::RunMode::Rule),
                select_group: None,
                select_node: None,
                system_proxy: None,
            },
        };

        assert_eq!(
            AppCommand::UpdateNetworkScenes {
                scenes: vec![proxy_scene.clone()],
            }
            .risk(),
            crate::domain::CommandRisk::PrivilegedWrite
        );
        assert_eq!(
            AppCommand::UpdateNetworkScenes {
                scenes: vec![mode_only_scene],
            }
            .risk(),
            crate::domain::CommandRisk::LowRiskWrite
        );

        // UserInterface can save system-proxy scenes via UpdateNetworkScenes.
        backend
            .execute_profile(AppCommand::UpdateNetworkScenes {
                scenes: vec![proxy_scene.clone()],
            })
            .unwrap();
        assert_eq!(
            backend.settings.get().network_scenes,
            vec![proxy_scene.clone()]
        );

        // General UpdateApplicationSettings from an older client omitting network_scenes must preserve existing scenes.
        let general = ApplicationSettings {
            log_limit: 900,
            ..Default::default()
        };
        backend
            .execute_profile(AppCommand::UpdateApplicationSettings { settings: general })
            .unwrap();
        assert_eq!(backend.settings.get().log_limit, 900);
        assert_eq!(
            backend.settings.get().network_scenes,
            vec![proxy_scene.clone()]
        );

        // Exporting and importing a file containing a system-proxy scene requires PrivilegedWrite for Agent actors.
        let mut changed_scene = proxy_scene;
        changed_scene.id = "office-2".into();
        let imported_settings = ApplicationSettings {
            network_scenes: vec![changed_scene],
            ..Default::default()
        };
        let export_path = data_dir.join("scene-import.json");
        let bytes = crate::config::export_portable_settings(
            &imported_settings,
            &backend.profiles.network_settings().unwrap(),
            &[],
            &crate::domain::IpProviderSettings::default(),
            &crate::config::PortableAutomation {
                network_scenes: imported_settings.network_scenes.clone(),
                ..Default::default()
            },
        )
        .unwrap();
        fs::write(&export_path, bytes).unwrap();

        let agent_low_risk = crate::domain::CommandContext {
            actor: crate::domain::CommandActor::Agent,
            approval: Some(crate::domain::CommandApproval {
                max_risk: crate::domain::CommandRisk::LowRiskWrite,
            }),
        };
        let err = backend
            .execute_profile_with_context(
                AppCommand::ImportApplicationSettings {
                    source: export_path.to_string_lossy().into_owned(),
                },
                agent_low_risk,
            )
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::PermissionDenied);

        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn get_runtime_config_yaml_returns_redacted_snapshot_and_handles_missing() {
        let (mut backend, data_dir) = test_backend("runtime-config-yaml");
        let missing = backend
            .execute_profile(AppCommand::GetRuntimeConfigYaml)
            .unwrap_err();
        assert_eq!(missing.code, ErrorCode::NotFound);

        let id = ProfileId::parse("daily").unwrap();
        let profile = Profile::new(
            id.clone(),
            "主力订阅",
            ProfileSource::Local,
            UpdatePolicy::Manual,
            0,
            None,
        )
        .unwrap();
        backend
            .profiles
            .import(profile, "mixed-port: 7897\nrules:\n  - MATCH,DIRECT\n")
            .unwrap();
        backend.profiles.select(&id).unwrap();
        let mut net = backend.profiles.network_settings().unwrap();
        net.external_controller.enabled = true;
        net.external_controller.address = "127.0.0.1:19090".into();
        net.external_controller.secret = "my-top-secret".into();
        backend.profiles.set_network_override(Some(net)).unwrap();
        backend
            .profiles
            .materialize_runtime(&id, backend.config.controller, &backend.config.secret)
            .unwrap();

        let result = backend
            .execute_profile(AppCommand::GetRuntimeConfigYaml)
            .unwrap();
        let AppCommandOutput::RuntimeConfigYaml(snapshot) = result.output else {
            panic!("expected RuntimeConfigYaml output");
        };
        assert_eq!(snapshot.profile_id, Some(id));
        assert_eq!(snapshot.profile_name.as_deref(), Some("主力订阅"));
        assert!(!snapshot.core_running);
        assert!(snapshot.secret_redacted);
        assert!(snapshot.modified_at.is_some());
        assert!(snapshot.path.ends_with("runtime-config.yaml"));
        assert!(!snapshot.yaml.contains("my-top-secret"));
        let parsed: serde_yaml::Value = serde_yaml::from_str(&snapshot.yaml).unwrap();
        assert_eq!(parsed["secret"].as_str(), Some("[REDACTED]"));

        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn inspect_effective_dns_advertises_capability_and_tracks_provenance() {
        let (mut backend, data_dir) = test_backend("inspect-effective-dns");
        let snapshot = backend.initial_snapshot();
        assert!(
            snapshot
                .capabilities
                .iter()
                .any(|cap| cap == crate::ipc::protocol::DNS_INSPECT_V1)
        );

        let id = ProfileId::parse("dns-sub").unwrap();
        let profile = Profile::new(
            id.clone(),
            "DNS Sub",
            ProfileSource::Local,
            UpdatePolicy::Manual,
            1,
            None,
        )
        .unwrap();
        backend
            .profiles
            .import(
                profile,
                "mixed-port: 7897\ndns:\n  enable: true\n  enhanced-mode: fake-ip\n  nameserver:\n    - 223.5.5.5\n  fake-ip-filter:\n    - '*.lan'\nrules:\n  - MATCH,DIRECT\n",
            )
            .unwrap();
        backend.profiles.select(&id).unwrap();

        let result = backend
            .execute_profile(AppCommand::InspectEffectiveDns)
            .unwrap();
        let AppCommandOutput::EffectiveDns(dns) = result.output else {
            panic!("expected EffectiveDns output");
        };
        assert_eq!(dns.profile_id, Some(id));
        assert!(dns.dns_enabled);
        assert_eq!(
            dns.dns_enabled_source,
            crate::domain::DnsSourceLayer::Profile
        );
        assert_eq!(dns.nameserver.len(), 1);
        assert_eq!(dns.nameserver[0].value, "223.5.5.5");
        assert_eq!(dns.fake_ip_filter[0].value, "*.lan");

        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn update_tailremote_targets_persists_without_reloading_mihomo_and_survives_general_save() {
        let (mut backend, data_dir) = test_backend("tailremote-targets");
        let targets = vec![
            crate::domain::TailRemoteTarget {
                id: "tr-1".into(),
                name: "家里 Mac".into(),
                address: "https://mac.home.ts.net:7443/".into(),
            },
            crate::domain::TailRemoteTarget {
                id: "tr-2".into(),
                name: "公司电脑".into(),
                address: "https://pc.office.ts.net:8443/".into(),
            },
        ];
        backend
            .execute_profile(AppCommand::UpdateTailRemoteTargets {
                targets: targets.clone(),
            })
            .unwrap();
        assert_eq!(backend.settings.get().tailremote_targets, targets);
        assert!(backend.engine.is_none());

        // General UpdateApplicationSettings omitting tailremote_targets must preserve them.
        backend
            .execute_profile(AppCommand::UpdateApplicationSettings {
                settings: ApplicationSettings {
                    log_limit: 800,
                    ..Default::default()
                },
            })
            .unwrap();
        assert_eq!(backend.settings.get().log_limit, 800);
        assert_eq!(backend.settings.get().tailremote_targets, targets);

        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn commit_remote_profile_update_persists_success_and_failure_off_sync_path() {
        let (mut backend, data_dir) = test_backend("remote-profile-commit");
        backend.config.binary = test_validator_binary(&data_dir, true);
        let id = crate::domain::ProfileId::parse("sub-commit").unwrap();
        let profile = Profile::new(
            id.clone(),
            "Sub Commit",
            crate::domain::ProfileSource::Remote {
                url: "https://example.com/sub.yaml".into(),
            },
            crate::domain::UpdatePolicy::Interval { seconds: 3600 },
            100,
            None,
        )
        .unwrap();
        backend
            .profiles
            .import(profile, "mixed-port: 7890\nmode: rule\n")
            .unwrap();

        let job = backend
            .update_scheduler
            .claim_manual(&backend.profiles, &id)
            .unwrap();
        let subscription = crate::domain::SubscriptionUsage {
            used_bytes: Some(42),
            total_bytes: Some(100),
            expires_at: Some(1_800_000_000),
        };
        let ok = backend.commit_remote_profile_update(
            &job.id,
            Ok(FetchedProfile {
                yaml: "mixed-port: 7891\nmode: global\n".into(),
                subscription,
            }),
        );
        backend.update_scheduler.finish(&job.id);
        assert!(ok.is_ok());
        assert!(backend.profiles.yaml(&id).unwrap().contains("7891"));

        let job = backend
            .update_scheduler
            .claim_manual(&backend.profiles, &id)
            .unwrap();
        let err = backend
            .commit_remote_profile_update(
                &job.id,
                Err(AppError::new(ErrorCode::CoreUnavailable, "timeout")),
            )
            .unwrap_err();
        backend.update_scheduler.finish(&job.id);
        assert_eq!(err.code, ErrorCode::CoreUnavailable);
        let updated = backend
            .profiles
            .list()
            .iter()
            .find(|item| item.id == id)
            .unwrap();
        assert_eq!(updated.consecutive_failures, 1);
        assert_eq!(updated.last_error.as_deref(), Some("timeout"));

        assert_eq!(updated.subscription, subscription);
        let mut reopened = FileProfileStore::open(&data_dir).unwrap();
        assert_eq!(reopened.list()[0].subscription, subscription);
        let source = reopened.list()[0].source.clone();
        reopened
            .update_details(
                &id,
                "Renamed".into(),
                source,
                crate::domain::UpdatePolicy::Manual,
                None,
                200,
            )
            .unwrap();
        assert_eq!(reopened.list()[0].subscription, subscription);
        reopened
            .update_details(
                &id,
                "Replaced".into(),
                ProfileSource::Remote {
                    url: "https://other.example.invalid/feed".into(),
                },
                crate::domain::UpdatePolicy::Manual,
                None,
                300,
            )
            .unwrap();
        assert!(reopened.list()[0].subscription.is_empty());

        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn daemon_holds_network_test_cache_across_gui_reconnections() {
        use crate::domain::{
            IpEndpointInfo, IpProviderSettings, NetworkTestCacheFingerprint, OutboundIpPair,
            RunMode, SiteProbeResult, SiteRouteKind,
        };

        let (mut backend, data_dir) = test_backend("network-test-cache");

        let empty = backend
            .execute_profile(AppCommand::GetNetworkTestCache)
            .unwrap();
        assert_eq!(empty.output, AppCommandOutput::NetworkTestCache(None));

        let mut gh = SiteProbeResult::new("builtin-github");
        gh.record_probe(Some(64), true, None, SiteRouteKind::Proxy, "SG-01".into());
        let snapshot = NetworkTestCacheSnapshot {
            fingerprint: NetworkTestCacheFingerprint::build(
                Some("daily"),
                Some(RunMode::Rule),
                Some("SG-01"),
                "Wi-Fi · Office",
                &IpProviderSettings::default(),
            ),
            updated_at_ms: 1_700_000_000_000,
            direct: OutboundIpPair {
                ipv4: Some(IpEndpointInfo {
                    ip: "203.0.113.5".into(),
                    ..IpEndpointInfo::default()
                }),
                ..OutboundIpPair::default()
            },
            proxy: OutboundIpPair {
                ipv4: Some(IpEndpointInfo {
                    ip: "198.51.100.8".into(),
                    ..IpEndpointInfo::default()
                }),
                ..OutboundIpPair::default()
            },
            multi_source: Vec::new(),
            sites: vec![gh],
        };

        let saved = backend
            .execute_profile(AppCommand::SaveNetworkTestCache {
                snapshot: Box::new(snapshot.clone()),
            })
            .unwrap();
        assert_eq!(
            saved.output,
            AppCommandOutput::NetworkTestCache(Some(Box::new(snapshot.clone())))
        );

        let reloaded = backend
            .execute_profile(AppCommand::GetNetworkTestCache)
            .unwrap();
        assert_eq!(
            reloaded.output,
            AppCommandOutput::NetworkTestCache(Some(Box::new(snapshot)))
        );

        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn app_proxy_events_reach_snapshot_realtime_and_filtered_logs_once() {
        use crate::domain::LogSource;
        let (mut backend, data_dir) = test_backend("proxy-log-stream");
        backend.app_log_buffer.clear();
        backend.recent_logs.clear();
        let detail = "System proxy phase=write, backend=helper";
        backend
            .proxy_log_tx
            .send(LogEvent {
                source: LogSource::App,
                level: "info".into(),
                payload: format!("{detail} {}", backend.config.secret),
            })
            .unwrap();
        backend.log_app("warning", "proxy warning");
        backend.push_recent_log(LogEvent {
            source: LogSource::Mihomo,
            level: "error".into(),
            payload: detail.into(),
        });
        let snapshot = backend.initial_snapshot();
        assert_eq!(snapshot.recent_logs.len(), 3);
        assert_eq!(snapshot.recent_logs[0].source, LogSource::App);
        assert!(
            snapshot.recent_logs[0]
                .payload
                .contains("[REDACTED_SECRET]")
        );
        let app = backend.recent_logs(Some(LogSource::App), None, 5).unwrap();
        assert_eq!(app.len(), 2);
        assert!(app[0].payload.starts_with(detail));
        assert!(!app[0].payload.contains(&backend.config.secret));
        assert_eq!(
            backend
                .recent_logs(Some(LogSource::App), Some("warn"), 1)
                .unwrap(),
            app[1..]
        );
        assert_eq!(
            backend
                .recent_logs(Some(LogSource::Mihomo), None, 5)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(backend.recent_logs(None, None, 5).unwrap().len(), 3);
        let events = backend.drain_realtime_events();
        assert_eq!(
            events,
            app.into_iter().map(RealtimeEvent::Log).collect::<Vec<_>>()
        );
        assert!(backend.drain_realtime_events().is_empty());
        fs::remove_dir_all(data_dir).unwrap();
    }

    #[test]
    fn daemon_log_sliding_window_evicts_oldest_at_capacity_and_populates_initial_snapshot() {
        let (mut backend, data_dir) = test_backend("log-sliding-window");
        backend.recent_logs.clear();

        let total = DAEMON_LOG_WINDOW_CAPACITY + 75;
        for i in 0..total {
            backend.push_recent_log(LogEvent {
                source: crate::domain::LogSource::Mihomo,
                level: if i % 2 == 0 { "info" } else { "warning" }.into(),
                payload: format!("log-entry-{i}"),
            });
        }

        assert_eq!(backend.recent_logs.len(), DAEMON_LOG_WINDOW_CAPACITY);
        assert_eq!(backend.recent_logs.front().unwrap().payload, "log-entry-75");
        assert_eq!(
            backend.recent_logs.back().unwrap().payload,
            format!("log-entry-{}", total - 1)
        );

        let snapshot = backend.initial_snapshot();
        assert_eq!(snapshot.recent_logs.len(), DAEMON_LOG_WINDOW_CAPACITY);
        assert_eq!(
            snapshot.recent_logs.first().unwrap().payload,
            "log-entry-75"
        );
        assert_eq!(
            snapshot.recent_logs.last().unwrap().payload,
            format!("log-entry-{}", total - 1)
        );

        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn pin_undo_restores_disabled_non_empty_profile_merge_and_global_toggle_is_consistent() {
        let (mut backend, data_dir) = test_backend("pin-undo-disabled-merge");
        backend.config.binary = test_validator_binary(&data_dir, true);
        let id = ProfileId::parse("daily").unwrap();
        backend
            .execute_profile(AppCommand::ImportProfile {
                id: id.clone(),
                name: "Daily".into(),
                yaml: "mixed-port: 7897\nproxy-groups:\n  - name: PROXY\n    type: select\n    proxies: [DIRECT]\nrules:\n  - MATCH,PROXY\n".into(),
                source: ProfileSource::Local,
                update_policy: UpdatePolicy::Manual,
            })
            .unwrap();
        backend.profiles.select(&id).unwrap();
        backend
            .profiles
            .set_profile_merge_yaml(
                &id,
                "prepend-rules:\n  - DOMAIN,kept-disabled.example,DIRECT\n",
            )
            .unwrap();
        backend
            .profiles
            .set_profile_merge_enabled(&id, false)
            .unwrap();

        // v0.2.0 invariant: Pin writes verge-pinned-routes WITHOUT auto-enabling a disabled pipeline;
        // Undo restores both previous non-empty YAML and explicit Off override.
        let pinned = backend
            .execute_profile(AppCommand::PinConnectionRule {
                request: crate::domain::PinRuleRequest {
                    match_kind: crate::domain::PinMatchKind::Domain,
                    pattern: "pinned.example".into(),
                    target: "DIRECT".into(),
                },
            })
            .unwrap();
        assert_eq!(
            pinned.output,
            AppCommandOutput::PinnedRule {
                rule: "DOMAIN,pinned.example,DIRECT".into(),
                profile_id: Some(id.clone()),
                enabled: Some(false),
            }
        );
        assert!(!backend.profiles.profile_merge_enabled(&id));
        assert!(
            backend
                .profiles
                .profile_merge_yaml(&id)
                .unwrap()
                .contains("verge-pinned-routes")
        );

        backend
            .execute_profile(AppCommand::UndoLastPinnedRule)
            .unwrap();
        assert!(!backend.profiles.profile_merge_enabled(&id));
        assert_eq!(
            backend.profiles.profile_merge_enabled_override(&id),
            Some(false)
        );
        assert!(
            backend
                .profiles
                .profile_merge_yaml(&id)
                .unwrap()
                .contains("kept-disabled.example")
        );

        // Fix 7: Pin on an effectively-Off empty pipeline (override == None) MUST stay Off
        // by recording explicit `Some(false)`, and GUI Undo must restore exact `None` override.
        let fresh_id = ProfileId::parse("fresh-empty").unwrap();
        backend
            .profiles
            .import(
                Profile::new(
                    fresh_id.clone(),
                    "Fresh Empty",
                    crate::domain::ProfileSource::Local,
                    crate::domain::UpdatePolicy::Manual,
                    102,
                    None,
                )
                .unwrap(),
                "mode: rule\nrules:\n  - MATCH,DIRECT\n",
            )
            .unwrap();
        backend.profiles.select(&fresh_id).unwrap();
        assert_eq!(
            backend.profiles.profile_merge_enabled_override(&fresh_id),
            None
        );
        assert!(!backend.profiles.profile_merge_enabled(&fresh_id));
        let empty_pinned = backend
            .execute_profile(AppCommand::PinConnectionRule {
                request: crate::domain::PinRuleRequest {
                    match_kind: crate::domain::PinMatchKind::Domain,
                    pattern: "stay-off.example".into(),
                    target: "DIRECT".into(),
                },
            })
            .unwrap();
        assert_eq!(
            empty_pinned.output,
            AppCommandOutput::PinnedRule {
                rule: "DOMAIN,stay-off.example,DIRECT".into(),
                profile_id: Some(fresh_id.clone()),
                enabled: Some(false),
            }
        );
        assert!(!backend.profiles.profile_merge_enabled(&fresh_id));
        assert_eq!(
            backend.profiles.profile_merge_enabled_override(&fresh_id),
            Some(false)
        );
        assert!(
            backend
                .profiles
                .profile_merge_yaml(&fresh_id)
                .unwrap()
                .contains("stay-off.example")
        );
        assert!(
            !backend
                .profiles
                .merged_yaml(&fresh_id)
                .unwrap()
                .contains("stay-off.example")
        );
        backend
            .execute_profile(AppCommand::UndoLastPinnedRule)
            .unwrap();
        assert_eq!(
            backend.profiles.profile_merge_enabled_override(&fresh_id),
            None
        );
        assert!(!backend.profiles.profile_merge_enabled(&fresh_id));
        assert!(
            !backend
                .profiles
                .profile_merge_yaml(&fresh_id)
                .unwrap()
                .contains("stay-off.example")
        );
        backend.profiles.select(&id).unwrap();

        // GetProfileMergeConfig & GetMergeConfig report authoritative enabled state.
        let loaded_profile = backend
            .execute_profile(AppCommand::GetProfileMergeConfig { id: id.clone() })
            .unwrap();
        assert!(matches!(
            loaded_profile.output,
            AppCommandOutput::ProfileMergeConfigYaml {
                enabled: Some(false),
                ..
            }
        ));

        backend
            .execute_profile(AppCommand::SetMergeEnabled { enabled: false })
            .unwrap();
        let loaded_global = backend.execute_profile(AppCommand::GetMergeConfig).unwrap();
        assert!(matches!(
            loaded_global.output,
            AppCommandOutput::MergeConfigYaml {
                enabled: Some(false),
                ..
            }
        ));

        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn daemon_manages_network_test_sites_and_ip_provider_via_ipc_and_initial_snapshot() {
        let (mut backend, data_dir) = test_backend("network-test-ipc");
        let paths = DataPaths::new(&data_dir);

        let initial = backend.initial_snapshot();
        assert!(initial.network_test_sites.is_empty());
        assert_eq!(initial.ip_provider_settings, IpProviderSettings::default());

        let added_resp =
            backend.execute(UiRequest::NetworkTest(NetworkTestCommand::AddCustomSite {
                name: "Claude".into(),
                url: "https://claude.ai".into(),
            }));
        let UiResponse::NetworkTest {
            result:
                Ok(NetworkTestCommandOutput::CustomSiteAdded {
                    added,
                    custom_sites,
                }),
            ..
        } = added_resp
        else {
            panic!("expected CustomSiteAdded response");
        };
        assert_eq!(custom_sites.len(), 1);
        assert_eq!(added.name, "Claude");
        assert!(paths.network_test_sites_file().is_file());

        let next_provider = IpProviderSettings {
            active: crate::domain::IpProviderKind::Cloudflare,
            custom: crate::domain::CustomIpProviderConfig::default(),
        };
        let provider_resp = backend.execute(UiRequest::NetworkTest(
            NetworkTestCommand::UpdateIpProvider {
                settings: Box::new(next_provider.clone()),
            },
        ));
        assert!(matches!(
            provider_resp,
            UiResponse::NetworkTest {
                result: Ok(NetworkTestCommandOutput::IpProviderUpdated(saved)),
                ..
            } if saved == next_provider
        ));
        assert!(paths.ip_provider_file().is_file());

        let hydrated = backend.initial_snapshot();
        assert_eq!(hydrated.network_test_sites, custom_sites);
        assert_eq!(hydrated.ip_provider_settings, next_provider);

        let mut reopened = Backend::new(backend.config.clone()).unwrap();
        let reopened_snapshot = reopened.initial_snapshot();
        assert_eq!(reopened_snapshot.network_test_sites, custom_sites);
        assert_eq!(reopened_snapshot.ip_provider_settings, next_provider);

        let removed_resp = reopened.execute(UiRequest::NetworkTest(
            NetworkTestCommand::RemoveCustomSite { site_id: added.id },
        ));
        assert!(matches!(
            removed_resp,
            UiResponse::NetworkTest {
                result: Ok(NetworkTestCommandOutput::CustomSiteRemoved { custom_sites, .. }),
                ..
            } if custom_sites.is_empty()
        ));

        drop(reopened);
        drop(backend);
        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn scene_poll_due_uses_30s_fallback_with_watcher_and_2s_without_watcher() {
        let t0 = Instant::now();

        // Without native watcher (Linux/Windows or fallback): 2s cadence, ignores pending deadline.
        assert!(!scene_poll_due(
            t0 + Duration::from_secs(1),
            t0,
            false,
            false,
            Some(t0 + Duration::from_millis(500)),
        ));
        assert!(scene_poll_due(
            t0 + Duration::from_secs(2),
            t0,
            false,
            false,
            None,
        ));

        // With active macOS watcher and no pending confirmation: 30s fallback cadence.
        assert!(!scene_poll_due(
            t0 + Duration::from_secs(2),
            t0,
            false,
            true,
            None,
        ));
        assert!(!scene_poll_due(
            t0 + Duration::from_secs(29),
            t0,
            false,
            true,
            None,
        ));
        assert!(scene_poll_due(
            t0 + Duration::from_secs(30),
            t0,
            false,
            true,
            None,
        ));

        // With active macOS watcher and pending confirmation deadline: confirms at deadline.
        let pending_deadline = Some(t0 + Duration::from_secs(3));
        assert!(!scene_poll_due(
            t0 + Duration::from_secs(2),
            t0,
            false,
            true,
            pending_deadline,
        ));
        assert!(scene_poll_due(
            t0 + Duration::from_secs(3),
            t0,
            false,
            true,
            pending_deadline,
        ));

        // Force always triggers immediately.
        assert!(scene_poll_due(t0, t0, true, true, None));
        assert!(scene_poll_due(t0, t0, true, false, None));
    }

    #[test]
    fn wake_trigger_sets_forced_scene_refresh_and_resets_armed_proxy_guard() {
        let (mut backend, data_dir) = test_backend("wake-trigger");
        let guard_time = Instant::now();
        backend.proxy_session.last_guard = Some(guard_time);
        backend.proxy_session.target = None;

        // DynamicStore marks forced refresh without touching proxy guard.
        backend.mark_network_change_triggered(crate::platform::NetworkChangeReason::DynamicStore);
        assert!(backend.force_network_scene_poll);
        assert_eq!(backend.proxy_session.last_guard, Some(guard_time));

        // Wake when system proxy is NOT armed leaves last_guard untouched.
        backend.force_network_scene_poll = false;
        backend.mark_network_change_triggered(crate::platform::NetworkChangeReason::SystemWake);
        assert!(backend.force_network_scene_poll);
        assert_eq!(backend.proxy_session.last_guard, Some(guard_time));

        // Wake when system proxy IS armed clears last_guard so PollTick immediately checks it.
        backend.force_network_scene_poll = false;
        backend.proxy_session.target = Some(crate::domain::SystemProxyTarget::Manual {
            endpoint: crate::domain::ProxyEndpoint {
                host: "127.0.0.1".into(),
                port: 7890,
            },
            bypass: Vec::new(),
        });
        backend.mark_network_change_triggered(crate::platform::NetworkChangeReason::SystemWake);
        assert!(backend.force_network_scene_poll);
        assert_eq!(backend.proxy_session.last_guard, None);

        drop(backend);
        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn forced_scene_refresh_is_retained_while_busy_and_confirms_after_pending_deadline() {
        struct CountingContextProvider {
            current: Arc<std::sync::Mutex<crate::domain::NetworkContext>>,
            reads: Arc<std::sync::atomic::AtomicUsize>,
        }
        impl crate::platform::NetworkContextProvider for CountingContextProvider {
            fn current(&self) -> crate::domain::NetworkContext {
                self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                self.current.lock().unwrap().clone()
            }
        }

        let (mut backend, data_dir) = test_backend("scene-forced-retention");
        let initial = crate::domain::NetworkContext {
            primary_service: Some("Wi-Fi".into()),
            primary_interface: Some("en0".into()),
            wifi_ssid: Some("Home-5G".into()),
        };
        let next = crate::domain::NetworkContext {
            primary_service: Some("Wi-Fi".into()),
            primary_interface: Some("en0".into()),
            wifi_ssid: Some("Office-5G".into()),
        };
        let current = Arc::new(std::sync::Mutex::new(initial.clone()));
        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        backend.network_context = Box::new(CountingContextProvider {
            current: Arc::clone(&current),
            reads: Arc::clone(&reads),
        });
        backend.scene_engine = scenes::SceneEngine::new(initial, scenes::DEFAULT_SCENE_DEBOUNCE);
        let t0 = Instant::now();
        backend.last_scene_poll = t0;
        backend.network_watcher_active = true;

        // Watcher-driven change arrives while a proxy job is running -> forced flag retained.
        *current.lock().unwrap() = next;
        backend.proxy_job_running = true;
        backend.mark_network_change_triggered(crate::platform::NetworkChangeReason::DynamicStore);
        let skipped = backend.poll_network_scenes_at(t0 + Duration::from_secs(1));
        assert!(!skipped.status_changed);
        assert!(backend.force_network_scene_poll);
        assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 0);

        // Once runnable, forced poll reads immediately and arms the 3s pending confirmation deadline.
        backend.proxy_job_running = false;
        let first = backend.poll_network_scenes_at(t0 + Duration::from_secs(1));
        assert!(first.status_changed);
        assert!(!backend.force_network_scene_poll);
        assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(
            backend.scene_engine.pending_confirmation_deadline(),
            Some(t0 + Duration::from_secs(4))
        );

        // Before deadline, no redundant read occurs.
        backend.poll_network_scenes_at(t0 + Duration::from_secs(3));
        assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 1);

        // At deadline (t0 + 4s), confirmation read runs and clears pending deadline.
        backend.poll_network_scenes_at(t0 + Duration::from_secs(4));
        assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert_eq!(backend.scene_engine.pending_confirmation_deadline(), None);

        // In steady state with active watcher, no read occurs at +20s, but fallback runs at +30s.
        backend.poll_network_scenes_at(t0 + Duration::from_secs(24));
        assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 2);
        backend.poll_network_scenes_at(t0 + Duration::from_secs(34));
        assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 3);

        drop(backend);
        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn failed_probe_chunks_report_every_requested_target_once() {
        let worker = probe::ProbeWorker::default();
        let count = probe::MAX_TARGETS_PER_EPHEMERAL_CORE + 1;
        let targets: Vec<_> = (0..count)
            .map(|idx| mcp::PreparedProbeTarget {
                node_ref: format!("manual:{idx}"),
                node_id: idx.to_string(),
                name: String::new(),
                dialers: Vec::new(),
                node_revision: String::new(),
                spec: probe::ProbeTargetSpec {
                    id: idx.to_string(),
                    target_proxy_name: String::new(),
                    proxies: Vec::new(),
                    dns: None,
                },
            })
            .collect();
        let mut reported = Vec::new();
        let mut sizes = Vec::new();
        let missing = std::path::Path::new("");
        run_node_probe_chunks(
            &worker,
            missing,
            missing,
            &targets,
            probe::MAX_CONCURRENT_IP_PROBE_REQUESTS,
            |_| -> Result<(), AppError> { panic!("missing binary cannot spawn a core") },
            |batch, error| {
                assert!(error.is_some());
                sizes.push(batch.len());
                for (target, result) in batch {
                    assert!(result.is_err());
                    reported.push(target.node_ref.clone());
                }
            },
        );
        assert_eq!(sizes, [probe::MAX_TARGETS_PER_EPHEMERAL_CORE, 1]);
        assert_eq!(
            reported,
            targets
                .into_iter()
                .map(|target| target.node_ref)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn handle_node_probe_completed_logs_sanitized_warnings_and_persistence_errors() {
        let (mut backend, dir) = test_backend("probe-log-errors");
        let secret = backend.config.secret.clone();

        // 1. Batch error logs a single-line redacted warning.
        let failed_item = crate::domain::NodeProbeCompletedItem {
            node_ref: "sub:airport:11223344".into(),
            node_id: "11223344".into(),
            dialers: Vec::new(),
            ipv4: None,
            ipv6: None,
            ipv4_error: Some("core failed".into()),
            ipv6_error: Some("core failed".into()),
            probed_at: 1_700_000_000,
            provider_id: "auto".into(),
            revision: "rev1".into(),
        };
        backend.handle_node_probe_completed(
            std::slice::from_ref(&failed_item),
            Some(&format!("[CoreUnavailable] line1\nleaked {secret}")),
        );
        let batch_log = backend.app_log_buffer.back().unwrap();
        assert_eq!(batch_log.level, "warning");
        assert!(batch_log.payload.contains("节点出口 IP 探测批次失败"));
        assert!(!batch_log.payload.contains(&secret));
        assert!(!batch_log.payload.contains('\n'));

        // 2. Per-item failure warns only on items with neither IPv4 nor IPv6.
        let ok_v4_item = crate::domain::NodeProbeCompletedItem {
            node_ref: "sub:airport:55667788".into(),
            node_id: "55667788".into(),
            dialers: Vec::new(),
            ipv4: Some(crate::config::IpFamilyObservation {
                ip: "198.51.100.10".into(),
                country: Some("United States".into()),
                country_code: Some("US".into()),
                region: None,
                city: None,
                asn: None,
                org: None,
                ip_type: None,
                probed_at: 1_700_000_000,
                provider_id: "cloudflare".into(),
            }),
            ipv6: None,
            ipv4_error: None,
            ipv6_error: Some("Timeout".into()),
            probed_at: 1_700_000_000,
            provider_id: "auto".into(),
            revision: "rev2".into(),
        };
        backend.handle_node_probe_completed(&[failed_item, ok_v4_item.clone()], None);
        let item_log = backend.app_log_buffer.back().unwrap();
        assert_eq!(item_log.level, "warning");
        assert!(item_log.payload.contains("节点出口 IP 探测失败 (1/2)"));
        assert!(
            item_log
                .payload
                .contains("sub:airport:11223344: core failed")
        );

        // 3. Metrics persistence error is logged as error instead of silently swallowed.
        let metrics_path = crate::config::DataPaths::new(&dir).node_metrics_file();
        let _ = fs::remove_file(&metrics_path);
        fs::create_dir_all(&metrics_path).unwrap();
        let mut newer_v4_item = ok_v4_item;
        newer_v4_item.probed_at += 1;
        if let Some(ipv4) = newer_v4_item.ipv4.as_mut() {
            ipv4.probed_at += 1;
        }
        backend.handle_node_probe_completed(&[newer_v4_item], None);
        let persist_log = backend.app_log_buffer.back().unwrap();
        assert_eq!(persist_log.level, "error");
        assert!(persist_log.payload.contains("保存节点探测指标失败"));

        let _ = fs::remove_dir_all(&metrics_path);
        backend.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn handle_node_probe_completed_redacts_secret_straddling_truncation_boundary() {
        let (mut backend, dir) = test_backend("probe-log-boundary-redact");
        backend.config.secret = "Q7W8E9R0_TRUNCATION_SECRET".into();
        let secret = backend.config.secret.clone();
        let prefix3 = &secret[..3];

        // Place secret 3 bytes before the 240-byte truncation boundary.
        let boundary_detail = format!("{}{secret}", "a".repeat(237));
        let mut item = crate::domain::NodeProbeCompletedItem {
            node_ref: "sub:airport:aabbccdd".into(),
            node_id: "aabbccdd".into(),
            dialers: Vec::new(),
            ipv4: None,
            ipv6: None,
            ipv4_error: Some(boundary_detail.clone()),
            ipv6_error: None,
            probed_at: 1_700_000_000,
            provider_id: "auto".into(),
            revision: "rev-boundary".into(),
        };

        // 1. Batch error path: redact BEFORE 240-byte truncation.
        backend.handle_node_probe_completed(std::slice::from_ref(&item), Some(&boundary_detail));
        let batch_log = backend.app_log_buffer.back().unwrap();
        assert!(
            !batch_log.payload.contains(&secret),
            "{}",
            batch_log.payload
        );
        assert!(
            !batch_log.payload.contains(prefix3),
            "{}",
            batch_log.payload
        );

        // 2. Per-item error path: redact BEFORE 240-byte truncation.
        item.ipv4_error = Some(boundary_detail);
        backend.handle_node_probe_completed(&[item], None);
        let item_log = backend.app_log_buffer.back().unwrap();
        assert!(!item_log.payload.contains(&secret), "{}", item_log.payload);
        assert!(!item_log.payload.contains(prefix3), "{}", item_log.payload);

        backend.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }
}
