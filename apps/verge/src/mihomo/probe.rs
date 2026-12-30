//! Isolated, batch-shared ephemeral `verge-mihomo` probe engine.
//!
//! Permanent v0.2.0 architecture decision: all static (`Subscription`) and
//! `Manual` node IP/ASN probes run inside short-lived, strictly isolated
//! `verge-mihomo` processes rather than injecting `VERGE-PROBE` selectors into
//! the production core.
//!
//! Key invariants:
//! - Up to [`MAX_TARGETS_PER_EPHEMERAL_CORE`] (8) targets share one ephemeral
//!   `verge-mihomo` process, amortizing Go runtime RAM and startup latency.
//! - Each target receives its own authenticated `127.0.0.1` `mixed` listener
//!   bound directly to `proxy: <target>` (`SpecialProxy`), independent of the
//!   production core's `Rule` / `Global` / `Direct` mode.
//! - `rules: ["MATCH,REJECT"]` enforces fail-closed behavior with zero DIRECT
//!   leakage.
//! - No TUN, no `external-controller`, no `secret`, no GeoIP/GeoSite loading,
//!   and no access to production `runtime/mihomo/cache.db`.
//! - All `CLASH_*` and shell proxy environment variables are stripped
//!   before spawning.
//! - RAII [`Drop`] guarantees process termination, reaping, and deletion of the
//!   `0700` temporary working directory and `0600` `probe.yaml` on normal exit,
//!   error, timeout, or panic.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ffi::{OsStr, OsString},
    fs,
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crate::domain::{AppError, ErrorCode};

/// Maximum number of probe targets multiplexed onto a single ephemeral
/// `verge-mihomo` process (1x Go runtime memory & startup cost per chunk).
pub const MAX_TARGETS_PER_EPHEMERAL_CORE: usize = 8;

/// Maximum number of concurrent HTTP probe workers executing against an
/// ephemeral core chunk at any instant.
pub const MAX_CONCURRENT_PROBE_REQUESTS: usize = 3;

/// Default end-to-end probe request timeout for callers driving endpoints.
pub const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_secs(15);

/// Maximum time to wait for an ephemeral `verge-mihomo` process to open all
/// allocated loopback listeners.
pub const CORE_STARTUP_TIMEOUT: Duration = Duration::from_secs(5);

const PROBE_DIR_PREFIX: &str = "probe-";
const MAX_STDERR_BYTES: usize = 16 * 1024;
const OUTPUT_COLLECT_TIMEOUT: Duration = Duration::from_millis(200);
const MAX_CHAIN_DEPTH: usize = 64;
const READINESS_POLL_INTERVAL: Duration = Duration::from_millis(25);
const READINESS_CONNECT_TIMEOUT: Duration = Duration::from_millis(150);

const RESERVED_BUILTIN_NAMES: [&str; 6] = [
    "DIRECT",
    "REJECT",
    "REJECT-DROP",
    "PASS",
    "COMPATIBLE",
    "GLOBAL",
];

/// Input description for a single node to probe inside an [`EphemeralProbeCore`].
#[derive(Clone, Debug)]
pub struct ProbeTargetSpec {
    /// Caller-defined identifier (for example `node_ref`).
    pub id: String,
    /// Proxy name inside `proxies` that the target's dedicated listener binds to.
    pub target_proxy_name: String,
    /// Target proxy plus its transitive `dialer-proxy` ancestor closure ONLY.
    pub proxies: Vec<serde_yaml::Mapping>,
}

/// Live authenticated loopback proxy endpoint for one [`ProbeTargetSpec`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProbeEndpoint {
    /// Matching [`ProbeTargetSpec::id`].
    pub target_id: String,
    /// Authenticated HTTP proxy URL (`http://<user>:<pass>@127.0.0.1:<port>`).
    pub proxy_url: String,
    /// Allocated loopback TCP port.
    pub listen_port: u16,
}

/// Rendered minimal isolated YAML and matching endpoint metadata for a probe batch.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EphemeralProbePlan {
    pub yaml: String,
    pub endpoints: Vec<ProbeEndpoint>,
    pub session_user: String,
    pub session_pass: String,
}

/// Indexes a slice of Mihomo proxy mappings by their validated `name` field.
pub fn index_proxies_by_name(
    proxies: &[serde_yaml::Mapping],
) -> Result<BTreeMap<String, serde_yaml::Mapping>, AppError> {
    let mut indexed = BTreeMap::new();
    for proxy in proxies {
        let name = proxy_name(proxy)?;
        let mut normalized = proxy.clone();
        crate::config::nodes::normalize_dialer_key(&mut normalized)?;
        if indexed.insert(name.to_owned(), normalized).is_some() {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("duplicate proxy name '{name}' in probe proxy set"),
            ));
        }
    }
    Ok(indexed)
}

/// Extracts ONLY `target_proxy` and its transitive `dialer-proxy` ancestor
/// chain from `source_proxies`.
///
/// Returned mappings are ordered from target to root ancestor
/// (`[target, parent, grandparent, ...]`). Rejects `dialer-proxy` cycles and
/// missing ancestors with [`ErrorCode::ValidationFailed`].
pub fn extract_proxy_chain_closure(
    target_proxy: &serde_yaml::Mapping,
    source_proxies: &BTreeMap<String, serde_yaml::Mapping>,
) -> Result<Vec<serde_yaml::Mapping>, AppError> {
    let target_name = proxy_name(target_proxy)?;
    let mut visited = HashSet::new();
    visited.insert(target_name.to_owned());

    let mut chain = vec![target_proxy.clone()];
    let mut next_dialer = proxy_dialer_name(target_proxy)?.map(str::to_owned);

    while let Some(dialer_name) = next_dialer {
        if chain.len() >= MAX_CHAIN_DEPTH {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("dialer-proxy chain exceeds maximum depth of {MAX_CHAIN_DEPTH}"),
            ));
        }
        if is_reserved_builtin_name(&dialer_name) {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("dialer-proxy '{dialer_name}' cannot reference a reserved Mihomo builtin"),
            ));
        }
        if !visited.insert(dialer_name.clone()) {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!("dialer-proxy cycle detected involving '{dialer_name}'"),
            ));
        }
        let ancestor = source_proxies.get(&dialer_name).ok_or_else(|| {
            AppError::new(
                ErrorCode::ValidationFailed,
                format!("missing dialer-proxy ancestor '{dialer_name}'"),
            )
        })?;

        let mut ancestor_map = ancestor.clone();
        match ancestor_map.get(yaml_key("name")) {
            Some(serde_yaml::Value::String(existing_name)) if existing_name == &dialer_name => {}
            Some(serde_yaml::Value::String(existing_name)) => {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "source proxy map key '{dialer_name}' does not match proxy name '{existing_name}'"
                    ),
                ));
            }
            None | Some(serde_yaml::Value::Null) => {
                ancestor_map.insert(
                    yaml_key("name"),
                    serde_yaml::Value::String(dialer_name.clone()),
                );
            }
            Some(_) => {
                return Err(AppError::new(
                    ErrorCode::ValidationFailed,
                    format!("proxy '{dialer_name}' has non-string 'name' field"),
                ));
            }
        }

        next_dialer = proxy_dialer_name(&ancestor_map)?.map(str::to_owned);
        chain.push(ancestor_map);
    }

    for proxy_map in &chain {
        if let Some(kind) = proxy_map.get("type").and_then(serde_yaml::Value::as_str)
            && matches!(
                kind.trim().to_ascii_lowercase().as_str(),
                "direct" | "reject" | "reject-drop"
            )
        {
            return Err(AppError::new(
                ErrorCode::ValidationFailed,
                format!(
                    "cannot probe non-proxy adapter '{}' of type '{kind}'",
                    proxy_name(proxy_map)?
                ),
            ));
        }
    }
    Ok(chain)
}

/// Convenience wrapper around [`extract_proxy_chain_closure`] that looks up
/// `target_proxy_name` in `source_proxies`.
pub fn extract_proxy_chain_closure_by_name(
    target_proxy_name: &str,
    source_proxies: &BTreeMap<String, serde_yaml::Mapping>,
) -> Result<Vec<serde_yaml::Mapping>, AppError> {
    let target = source_proxies.get(target_proxy_name).ok_or_else(|| {
        AppError::new(
            ErrorCode::NotFound,
            format!("probe target proxy '{target_proxy_name}' not found in proxy set"),
        )
    })?;
    let mut target_map = target.clone();
    if matches!(
        target_map.get(yaml_key("name")),
        None | Some(serde_yaml::Value::Null)
    ) {
        target_map.insert(
            yaml_key("name"),
            serde_yaml::Value::String(target_proxy_name.to_owned()),
        );
    }
    extract_proxy_chain_closure(&target_map, source_proxies)
}

/// Collects every environment variable key from `vars` that must be removed
/// before spawning an ephemeral `verge-mihomo` probe process.
///
/// Strips:
/// - All `CLASH_*` keys (case-insensitive ASCII prefix).
/// - Standard shell proxy variables (`HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY`,
///   and their lowercase/mixed-case variants).
pub fn scrubbed_probe_env_keys<I, K, V>(vars: I) -> Vec<OsString>
where
    I: IntoIterator<Item = (K, V)>,
    K: Into<OsString>,
{
    vars.into_iter()
        .filter_map(|(key, _)| {
            let key: OsString = key.into();
            should_scrub_probe_env_key(&key).then_some(key)
        })
        .collect()
}

fn should_scrub_probe_env_key(key: &OsStr) -> bool {
    let upper = key.to_string_lossy().to_ascii_uppercase();
    upper.starts_with("CLASH_")
        || matches!(upper.as_str(), "HTTP_PROXY" | "HTTPS_PROXY" | "ALL_PROXY")
}

/// Allocates one unique free loopback TCP port per target (up to
/// [`MAX_TARGETS_PER_EPHEMERAL_CORE`]), generates cryptographically random
/// per-session listener credentials, and builds a minimal isolated Mihomo YAML
/// configuration.
pub fn build_ephemeral_probe_yaml(
    targets: &[ProbeTargetSpec],
) -> Result<EphemeralProbePlan, AppError> {
    validate_target_batch_size(targets)?;
    let (listeners, ports) = reserve_ephemeral_ports(targets.len())?;
    drop(listeners);
    let (session_user, session_pass) = generate_session_credentials()?;
    build_ephemeral_probe_yaml_with(targets, &ports, session_user, session_pass)
}

fn build_ephemeral_probe_yaml_with(
    targets: &[ProbeTargetSpec],
    ports: &[u16],
    session_user: String,
    session_pass: String,
) -> Result<EphemeralProbePlan, AppError> {
    validate_target_batch_size(targets)?;
    if ports.len() != targets.len() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!(
                "expected {} loopback ports for probe batch, got {}",
                targets.len(),
                ports.len()
            ),
        ));
    }
    let mut seen_ports = HashSet::with_capacity(ports.len());
    for &port in ports {
        if port == 0 || !seen_ports.insert(port) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("probe batch requires unique non-zero loopback ports (got {port})"),
            ));
        }
    }
    if session_user.is_empty()
        || session_pass.is_empty()
        || session_user.chars().any(char::is_control)
        || session_pass.chars().any(char::is_control)
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "probe session credentials must be non-empty and free of control characters",
        ));
    }

    let mut merged_proxies: Vec<serde_yaml::Value> = Vec::new();
    let mut merged_by_name: BTreeMap<String, serde_yaml::Mapping> = BTreeMap::new();
    let mut listeners: Vec<serde_yaml::Value> = Vec::with_capacity(targets.len());
    let mut endpoints: Vec<ProbeEndpoint> = Vec::with_capacity(targets.len());

    for (target_idx, (target, &port)) in targets.iter().zip(ports.iter()).enumerate() {
        if target.id.trim().is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("probe target at index {target_idx} has an empty id"),
            ));
        }
        if target.target_proxy_name.trim().is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "probe target '{}' has an empty target_proxy_name",
                    target.id
                ),
            ));
        }
        if target.proxies.is_empty() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!("probe target '{}' has no proxy definitions", target.id),
            ));
        }

        let local_map = index_proxies_by_name(&target.proxies)?;
        let chain = extract_proxy_chain_closure_by_name(&target.target_proxy_name, &local_map)?;

        // Resolve ancestors before dependents so remapped `dialer-proxy` names
        // are already finalized when deduplicating or disambiguating each hop.
        let mut local_rename: HashMap<String, String> = HashMap::with_capacity(chain.len());
        for mut proxy_map in chain.into_iter().rev() {
            let orig_name = proxy_name(&proxy_map)?.to_owned();
            if let Some(orig_dialer) = proxy_dialer_name(&proxy_map)?.map(str::to_owned) {
                let resolved_dialer = local_rename.get(&orig_dialer).cloned().ok_or_else(|| {
                    AppError::new(
                        ErrorCode::ValidationFailed,
                        format!("unresolved dialer-proxy ancestor '{orig_dialer}'"),
                    )
                })?;
                proxy_map.insert(
                    yaml_key("dialer-proxy"),
                    serde_yaml::Value::String(resolved_dialer),
                );
            } else {
                proxy_map.remove(yaml_key("dialer-proxy"));
            }

            let candidate_body = proxy_body_without_name(&proxy_map);
            let final_name = match merged_by_name.get(&orig_name) {
                None => {
                    merged_by_name.insert(orig_name.clone(), candidate_body);
                    merged_proxies.push(serde_yaml::Value::Mapping(proxy_map));
                    orig_name.clone()
                }
                Some(existing_body) if existing_body == &candidate_body => orig_name.clone(),
                Some(_) => {
                    let disambiguated =
                        allocate_unique_proxy_name(&merged_by_name, target_idx, &orig_name);
                    proxy_map.insert(
                        yaml_key("name"),
                        serde_yaml::Value::String(disambiguated.clone()),
                    );
                    merged_by_name.insert(disambiguated.clone(), candidate_body);
                    merged_proxies.push(serde_yaml::Value::Mapping(proxy_map));
                    disambiguated
                }
            };

            local_rename.insert(orig_name, final_name);
        }

        let resolved_target_name = local_rename
            .get(&target.target_proxy_name)
            .cloned()
            .ok_or_else(|| {
                AppError::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "failed to resolve probe target proxy '{}'",
                        target.target_proxy_name
                    ),
                )
            })?;

        let mut user_map = serde_yaml::Mapping::new();
        user_map.insert(
            yaml_key("username"),
            serde_yaml::Value::String(session_user.clone()),
        );
        user_map.insert(
            yaml_key("password"),
            serde_yaml::Value::String(session_pass.clone()),
        );

        let mut listener = serde_yaml::Mapping::new();
        listener.insert(
            yaml_key("name"),
            serde_yaml::Value::String(format!("probe-{target_idx}")),
        );
        listener.insert(
            yaml_key("type"),
            serde_yaml::Value::String("mixed".to_owned()),
        );
        listener.insert(
            yaml_key("port"),
            serde_yaml::Value::Number(serde_yaml::Number::from(port)),
        );
        listener.insert(
            yaml_key("listen"),
            serde_yaml::Value::String("127.0.0.1".to_owned()),
        );
        listener.insert(
            yaml_key("proxy"),
            serde_yaml::Value::String(resolved_target_name),
        );
        listener.insert(
            yaml_key("users"),
            serde_yaml::Value::Sequence(vec![serde_yaml::Value::Mapping(user_map)]),
        );
        listeners.push(serde_yaml::Value::Mapping(listener));

        endpoints.push(ProbeEndpoint {
            target_id: target.id.clone(),
            proxy_url: format!("http://{session_user}:{session_pass}@127.0.0.1:{port}"),
            listen_port: port,
        });
    }

    let yaml_strings = |items: &[&str]| {
        serde_yaml::Value::Sequence(
            items
                .iter()
                .map(|item| serde_yaml::Value::String((*item).to_owned()))
                .collect(),
        )
    };
    let mut dns = serde_yaml::Mapping::new();
    dns.insert(yaml_key("enable"), serde_yaml::Value::Bool(true));
    dns.insert(
        yaml_key("enhanced-mode"),
        serde_yaml::Value::String("redir-host".to_owned()),
    );
    dns.insert(yaml_key("ipv6"), serde_yaml::Value::Bool(false));
    dns.insert(
        yaml_key("default-nameserver"),
        yaml_strings(&["system", "223.5.5.5", "119.29.29.29"]),
    );
    dns.insert(
        yaml_key("proxy-server-nameserver"),
        yaml_strings(&[
            "system",
            "https://223.5.5.5/dns-query",
            "https://doh.pub/dns-query",
        ]),
    );
    dns.insert(yaml_key("nameserver"), yaml_strings(&["system"]));

    let mut root = serde_yaml::Mapping::new();
    root.insert(
        yaml_key("mode"),
        serde_yaml::Value::String("rule".to_owned()),
    );
    root.insert(yaml_key("allow-lan"), serde_yaml::Value::Bool(false));
    root.insert(
        yaml_key("log-level"),
        serde_yaml::Value::String("warning".to_owned()),
    );
    root.insert(yaml_key("ipv6"), serde_yaml::Value::Bool(true));
    root.insert(yaml_key("geodata-mode"), serde_yaml::Value::Bool(false));
    root.insert(yaml_key("dns"), serde_yaml::Value::Mapping(dns));
    root.insert(
        yaml_key("listeners"),
        serde_yaml::Value::Sequence(listeners),
    );
    root.insert(
        yaml_key("proxies"),
        serde_yaml::Value::Sequence(merged_proxies),
    );
    root.insert(
        yaml_key("rules"),
        serde_yaml::Value::Sequence(vec![serde_yaml::Value::String("MATCH,REJECT".to_owned())]),
    );

    let yaml = serde_yaml::to_string(&serde_yaml::Value::Mapping(root)).map_err(|error| {
        AppError::new(
            ErrorCode::StorageFailed,
            format!("failed to serialize ephemeral probe YAML: {error}"),
        )
    })?;

    Ok(EphemeralProbePlan {
        yaml,
        endpoints,
        session_user,
        session_pass,
    })
}

/// Live isolated `verge-mihomo` process serving up to
/// [`MAX_TARGETS_PER_EPHEMERAL_CORE`] authenticated loopback probe endpoints.
///
/// Dropping this handle guarantees the process (and any descendants) is killed
/// and reaped, and the private temporary working directory is deleted.
pub struct EphemeralProbeCore {
    child: Option<Child>,
    #[cfg(windows)]
    child_job: Option<super::WindowsProcessJob>,
    stdout_reader: Option<OutputPipeReader>,
    stderr_reader: Option<OutputPipeReader>,
    tmp_dir: PathBuf,
    endpoints: Vec<ProbeEndpoint>,
}

impl EphemeralProbeCore {
    /// Spawns an isolated ephemeral `verge-mihomo` process for `targets` and
    /// waits up to [`CORE_STARTUP_TIMEOUT`] for every allocated loopback port
    /// to authenticate the random session credentials over SOCKS5.
    pub fn spawn(
        binary: &Path,
        compiled_dir: &Path,
        targets: &[ProbeTargetSpec],
    ) -> Result<Self, AppError> {
        Self::spawn_with_timeout(binary, compiled_dir, targets, CORE_STARTUP_TIMEOUT)
    }

    /// Spawns an isolated ephemeral `verge-mihomo` process with a caller-specified
    /// readiness timeout.
    pub fn spawn_with_timeout(
        binary: &Path,
        compiled_dir: &Path,
        targets: &[ProbeTargetSpec],
        startup_timeout: Duration,
    ) -> Result<Self, AppError> {
        validate_target_batch_size(targets)?;
        if !binary.is_file() {
            return Err(core_error(format!(
                "Mihomo binary does not exist: {}",
                binary.display()
            )));
        }

        // Reserve every loopback port up front so ports within the batch are
        // strictly unique, and release them immediately before spawning.
        let (reserved_listeners, ports) = reserve_ephemeral_ports(targets.len())?;
        let (session_user, session_pass) = generate_session_credentials()?;
        let plan = build_ephemeral_probe_yaml_with(targets, &ports, session_user, session_pass)?;
        let proxy_secrets = collect_proxy_secrets(targets);

        let tmp_dir = create_private_probe_dir(compiled_dir).map_err(storage_io_error)?;

        // Establish the RAII guard before writing credentials or spawning so
        // every error path automatically deletes `tmp_dir` and reaps any child.
        let mut core = Self {
            child: None,
            #[cfg(windows)]
            child_job: None,
            stdout_reader: None,
            stderr_reader: None,
            tmp_dir,
            endpoints: plan.endpoints,
        };

        let config_path = core.tmp_dir.join("probe.yaml");
        atomic_write_private(&config_path, plan.yaml.as_bytes()).map_err(storage_io_error)?;

        let mut command = Command::new(binary);
        super::add_mihomo_paths(&mut command, &core.tmp_dir, &config_path);
        for key in scrubbed_probe_env_keys(std::env::vars_os()) {
            command.env_remove(&key);
        }
        for key in [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
        ] {
            command.env_remove(key);
        }
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }

        #[cfg(windows)]
        let job = super::WindowsProcessJob::create().map_err(core_io_error)?;

        drop(reserved_listeners);

        let mut child = command.spawn().map_err(core_io_error)?;
        #[cfg(windows)]
        {
            if let Err(error) = job.assign(&mut child) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(core_io_error(error));
            }
            core.child_job = Some(job);
        }

        let stdout = child.stdout.take().expect("piped ephemeral probe stdout");
        let stderr = child.stderr.take().expect("piped ephemeral probe stderr");
        core.stdout_reader = Some(OutputPipeReader::spawn(stdout));
        core.stderr_reader = Some(OutputPipeReader::spawn(stderr));
        core.child = Some(child);

        core.wait_for_ports_ready(
            startup_timeout,
            &plan.session_user,
            &plan.session_pass,
            &proxy_secrets,
        )?;

        Ok(core)
    }

    /// Returns the live authenticated loopback endpoints in target input order.
    pub fn endpoints(&self) -> &[ProbeEndpoint] {
        &self.endpoints
    }

    /// Returns the private temporary working directory owned by this core.
    pub fn working_dir(&self) -> &Path {
        &self.tmp_dir
    }

    /// Returns the child process ID if still active.
    pub fn pid(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    fn kill_and_reap_child(&mut self) {
        if let Some(mut child) = self.child.take() {
            #[cfg(unix)]
            {
                let _ = kill_process_group_pid(child.id());
            }
            let _ = child.kill();
            #[cfg(windows)]
            {
                self.child_job = None;
            }
            let _ = child.wait();
        }
        #[cfg(windows)]
        {
            self.child_job = None;
        }
    }

    fn collect_redacted_output(
        &mut self,
        max_wait: Duration,
        session_user: &str,
        session_pass: &str,
        proxy_secrets: &[String],
    ) -> String {
        let collect_deadline = Instant::now() + max_wait.min(OUTPUT_COLLECT_TIMEOUT);
        let stdout_output = self
            .stdout_reader
            .take()
            .map(|reader| {
                reader.collect_bounded(collect_deadline.saturating_duration_since(Instant::now()))
            })
            .unwrap_or_default();
        let stderr_output = self
            .stderr_reader
            .take()
            .map(|reader| {
                reader.collect_bounded(collect_deadline.saturating_duration_since(Instant::now()))
            })
            .unwrap_or_default();
        redact_probe_output(
            &stdout_output,
            &stderr_output,
            session_user,
            session_pass,
            proxy_secrets,
        )
    }

    /// Kills and reaps the ephemeral `verge-mihomo` child, drains the stdout/stderr
    /// reader threads within a bounded window, and deletes the temporary working directory.
    ///
    /// Idempotent and invoked automatically by [`Drop`].
    pub fn shutdown(&mut self) {
        self.kill_and_reap_child();
        let collect_deadline = Instant::now() + OUTPUT_COLLECT_TIMEOUT;
        if let Some(reader) = self.stdout_reader.take() {
            let _ =
                reader.collect_bounded(collect_deadline.saturating_duration_since(Instant::now()));
        }
        if let Some(reader) = self.stderr_reader.take() {
            let _ =
                reader.collect_bounded(collect_deadline.saturating_duration_since(Instant::now()));
        }
        let _ = fs::remove_dir_all(&self.tmp_dir);
    }

    fn wait_for_ports_ready(
        &mut self,
        timeout: Duration,
        session_user: &str,
        session_pass: &str,
        proxy_secrets: &[String],
    ) -> Result<(), AppError> {
        let ports: Vec<u16> = self.endpoints.iter().map(|ep| ep.listen_port).collect();
        let mut ready = vec![false; ports.len()];
        let deadline = Instant::now() + timeout;

        loop {
            let exited_status = {
                let child = self.child.as_mut().expect("ephemeral probe child spawned");
                let pid = child.id();
                child.try_wait().map_err(core_io_error)?.map(|s| (pid, s))
            };
            if let Some((exited_pid, status)) = exited_status {
                // `try_wait` already reaped the main child; clear handle so `Drop`
                // never signals a potentially recycled PID, and immediately terminate
                // any remaining descendants in the process group / Windows job so
                // inherited stdout/stderr fds cannot hang output collection.
                self.child = None;
                #[cfg(unix)]
                {
                    let _ = kill_process_group_pid(exited_pid);
                }
                #[cfg(not(unix))]
                let _ = exited_pid;
                #[cfg(windows)]
                {
                    self.child_job = None;
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                let detail = self.collect_redacted_output(
                    remaining,
                    session_user,
                    session_pass,
                    proxy_secrets,
                );
                let message = if detail.is_empty() {
                    format!("ephemeral probe core exited prematurely ({status})")
                } else {
                    format!("ephemeral probe core exited prematurely ({status}): {detail}")
                };
                return Err(core_error(message));
            }

            if ready.iter().all(|&is_ready| is_ready) {
                return Ok(());
            }

            if Instant::now() >= deadline {
                self.kill_and_reap_child();
                let detail = self.collect_redacted_output(
                    OUTPUT_COLLECT_TIMEOUT,
                    session_user,
                    session_pass,
                    proxy_secrets,
                );
                let message = if detail.is_empty() {
                    format!(
                        "ephemeral probe core timed out waiting for {} loopback listener(s) after {}ms",
                        ports.len(),
                        timeout.as_millis()
                    )
                } else {
                    format!(
                        "ephemeral probe core timed out waiting for {} loopback listener(s) after {}ms: {detail}",
                        ports.len(),
                        timeout.as_millis()
                    )
                };
                return Err(core_error(message));
            }

            for (idx, &port) in ports.iter().enumerate() {
                if ready[idx] {
                    continue;
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                let connect_timeout = remaining.min(READINESS_CONNECT_TIMEOUT);
                let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
                if authenticate_listener(addr, connect_timeout, session_user, session_pass).is_ok()
                {
                    ready[idx] = true;
                }
            }

            if ready.iter().all(|&is_ready| is_ready) {
                // Re-check `try_wait` once more on the next iteration to ensure
                // the child stayed alive after accepting connections.
                continue;
            }

            let remaining = deadline.saturating_duration_since(Instant::now());
            if !remaining.is_zero() {
                thread::sleep(remaining.min(READINESS_POLL_INTERVAL));
            }
        }
    }
}

fn authenticate_listener(
    addr: SocketAddr,
    timeout: Duration,
    user: &str,
    pass: &str,
) -> io::Result<()> {
    if socks_auth(addr, timeout, user, "invalid")? || !socks_auth(addr, timeout, user, pass)? {
        return Err(io::Error::other("SOCKS5 probe authentication failed"));
    }
    Ok(())
}

fn socks_auth(addr: SocketAddr, timeout: Duration, user: &str, pass: &str) -> io::Result<bool> {
    let mut stream = TcpStream::connect_timeout(&addr, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    stream.write_all(&[5, 1, 2])?;
    let mut response = [0; 2];
    stream.read_exact(&mut response)?;
    if response != [5, 2] {
        return Err(io::Error::other("expected SOCKS5 password authentication"));
    }
    let mut credentials = vec![1, user.len() as u8];
    credentials.extend_from_slice(user.as_bytes());
    credentials.push(pass.len() as u8);
    credentials.extend_from_slice(pass.as_bytes());
    stream.write_all(&credentials)?;
    stream.read_exact(&mut response)?;
    match response {
        [1, status] => Ok(status == 0),
        _ => Err(io::Error::other("invalid SOCKS5 authentication response")),
    }
}

impl std::fmt::Debug for EphemeralProbeCore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EphemeralProbeCore")
            .field("pid", &self.pid())
            .field("tmp_dir", &self.tmp_dir)
            .field("endpoint_count", &self.endpoints.len())
            .finish()
    }
}

impl Drop for EphemeralProbeCore {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[derive(Default)]
struct ActiveProbes {
    closed: bool,
    cores: HashMap<u32, EphemeralProbeCore>,
}

#[derive(Clone, Default)]
pub(crate) struct ProbeWorker(Arc<Mutex<ActiveProbes>>);

#[derive(Default)]
pub(crate) struct ProbeSupervisor {
    pub(crate) worker: ProbeWorker,
}

impl Drop for ProbeSupervisor {
    fn drop(&mut self) {
        let mut active = self.worker.active();
        active.closed = true;
        active.cores.clear();
    }
}

impl ProbeWorker {
    fn active(&self) -> std::sync::MutexGuard<'_, ActiveProbes> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn start(
        &self,
        spawn: impl FnOnce() -> Result<EphemeralProbeCore, AppError>,
    ) -> Result<(ProbeLease<'_>, Vec<ProbeEndpoint>), AppError> {
        let mut active = self.active();
        if active.closed {
            return Err(core_error("probe cancelled during daemon shutdown"));
        }
        let core = spawn()?;
        let pid = core.pid().expect("ready probe child");
        let endpoints = core.endpoints().to_vec();
        active.cores.insert(pid, core);
        Ok((ProbeLease { worker: self, pid }, endpoints))
    }
}

struct ProbeLease<'a> {
    worker: &'a ProbeWorker,
    pid: u32,
}

impl Drop for ProbeLease<'_> {
    fn drop(&mut self) {
        let mut active = self.worker.active();
        active.cores.remove(&self.pid);
    }
}

/// Runs `probe_fn` across `targets` in chunks of at most
/// [`MAX_TARGETS_PER_EPHEMERAL_CORE`] targets per ephemeral `verge-mihomo`
/// process and at most [`MAX_CONCURRENT_PROBE_REQUESTS`] concurrent worker
/// threads per chunk.
///
/// Results are returned in exact `targets` order. Each chunk's
/// [`EphemeralProbeCore`] is dropped immediately after its chunk completes so
/// RAM and temporary credential files are reclaimed before the next chunk
/// starts.
pub(crate) fn run_probe_batch<T, F>(
    worker: &ProbeWorker,
    binary: &Path,
    compiled_dir: &Path,
    targets: &[ProbeTargetSpec],
    probe_fn: F,
) -> Result<Vec<T>, AppError>
where
    T: Send,
    F: Fn(&ProbeEndpoint) -> T + Sync,
{
    run_probe_batch_with_spawner(
        targets,
        MAX_TARGETS_PER_EPHEMERAL_CORE,
        MAX_CONCURRENT_PROBE_REQUESTS,
        |chunk| worker.start(|| EphemeralProbeCore::spawn(binary, compiled_dir, chunk)),
        probe_fn,
    )
}

/// Executes `probe_fn` over `endpoints` using at most `max_concurrency` scoped
/// worker threads and returns results in exact input order.
pub fn run_endpoints_bounded<T, F>(
    endpoints: &[ProbeEndpoint],
    max_concurrency: usize,
    probe_fn: &F,
) -> Vec<T>
where
    T: Send,
    F: Fn(&ProbeEndpoint) -> T + Sync,
{
    if endpoints.is_empty() {
        return Vec::new();
    }
    let worker_count = max_concurrency.clamp(1, endpoints.len());
    if worker_count == 1 {
        return endpoints.iter().map(probe_fn).collect();
    }

    let next_index = AtomicUsize::new(0);
    let slots: Mutex<Vec<Option<T>>> = Mutex::new((0..endpoints.len()).map(|_| None).collect());

    thread::scope(|scope| {
        for _ in 0..worker_count {
            scope.spawn(|| {
                loop {
                    let idx = next_index.fetch_add(1, Ordering::Relaxed);
                    if idx >= endpoints.len() {
                        break;
                    }
                    let output = probe_fn(&endpoints[idx]);
                    slots.lock().expect("probe result slot mutex poisoned")[idx] = Some(output);
                }
            });
        }
    });

    slots
        .into_inner()
        .expect("probe result slot mutex poisoned")
        .into_iter()
        .map(|slot| slot.expect("every probe endpoint produced a result"))
        .collect()
}

fn run_probe_batch_with_spawner<C, S, T, F>(
    targets: &[ProbeTargetSpec],
    max_targets_per_core: usize,
    max_concurrency: usize,
    mut spawn_chunk: S,
    probe_fn: F,
) -> Result<Vec<T>, AppError>
where
    S: FnMut(&[ProbeTargetSpec]) -> Result<(C, Vec<ProbeEndpoint>), AppError>,
    T: Send,
    F: Fn(&ProbeEndpoint) -> T + Sync,
{
    if targets.is_empty() {
        return Ok(Vec::new());
    }
    let chunk_size = max_targets_per_core.clamp(1, MAX_TARGETS_PER_EPHEMERAL_CORE);
    let concurrency = max_concurrency.clamp(1, MAX_CONCURRENT_PROBE_REQUESTS);

    let mut results = Vec::with_capacity(targets.len());
    for chunk in targets.chunks(chunk_size) {
        let (core_guard, endpoints) = spawn_chunk(chunk)?;
        let chunk_results = run_endpoints_bounded(&endpoints, concurrency, &probe_fn);
        drop(core_guard);
        results.extend(chunk_results);
    }
    Ok(results)
}

/// Removes leftover `probe-*` subdirectories inside `compiled_dir` from a prior
/// hard crash while preserving non-probe directories (such as `<profile_id>/`)
/// and refusing to follow or remove symlinks.
///
/// Returns the number of stale probe directories removed.
pub fn cleanup_stale_probe_dirs(compiled_dir: &Path) -> Result<usize, AppError> {
    let dir_meta = match fs::symlink_metadata(compiled_dir) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(storage_io_error(error)),
    };
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        return Ok(0);
    }

    let mut removed = 0usize;
    let entries = fs::read_dir(compiled_dir).map_err(storage_io_error)?;
    for entry in entries {
        let entry = entry.map_err(storage_io_error)?;
        let file_name = entry.file_name();
        if !file_name
            .to_str()
            .is_some_and(|name| name.starts_with(PROBE_DIR_PREFIX))
        {
            continue;
        }
        let path = entry.path();
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(storage_io_error(error)),
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        match fs::remove_dir_all(&path) {
            Ok(()) => removed += 1,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(storage_io_error(error)),
        }
    }
    Ok(removed)
}

// -----------------------------------------------------------------------------
// Internal helpers
// -----------------------------------------------------------------------------

fn yaml_key(key: &str) -> serde_yaml::Value {
    serde_yaml::Value::String(key.to_owned())
}

fn is_reserved_builtin_name(name: &str) -> bool {
    RESERVED_BUILTIN_NAMES
        .iter()
        .any(|reserved| reserved.eq_ignore_ascii_case(name))
}

fn validate_target_batch_size(targets: &[ProbeTargetSpec]) -> Result<(), AppError> {
    if targets.is_empty() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "at least one probe target is required",
        ));
    }
    if targets.len() > MAX_TARGETS_PER_EPHEMERAL_CORE {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!(
                "ephemeral probe core supports at most {MAX_TARGETS_PER_EPHEMERAL_CORE} targets per batch, got {}",
                targets.len()
            ),
        ));
    }
    Ok(())
}

fn proxy_name(proxy: &serde_yaml::Mapping) -> Result<&str, AppError> {
    let name = proxy
        .get(yaml_key("name"))
        .and_then(serde_yaml::Value::as_str)
        .ok_or_else(|| {
            AppError::new(
                ErrorCode::ValidationFailed,
                "probe proxy mapping is missing a string 'name' field",
            )
        })?;
    if name.trim().is_empty() || name.chars().any(char::is_control) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "probe proxy name is empty or contains control characters",
        ));
    }
    if is_reserved_builtin_name(name) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            format!("probe proxy name '{name}' cannot be a reserved Mihomo builtin"),
        ));
    }
    Ok(name)
}

fn proxy_dialer_name(proxy: &serde_yaml::Mapping) -> Result<Option<&str>, AppError> {
    match proxy.get(yaml_key("dialer-proxy")) {
        None | Some(serde_yaml::Value::Null) => Ok(None),
        Some(serde_yaml::Value::String(value)) => {
            if value.trim().is_empty() {
                return Ok(None);
            }
            if value.chars().any(char::is_control) {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "proxy 'dialer-proxy' contains control characters",
                ));
            }
            Ok(Some(value.as_str()))
        }
        Some(_) => Err(AppError::new(
            ErrorCode::ValidationFailed,
            "proxy 'dialer-proxy' must be a string",
        )),
    }
}

fn proxy_body_without_name(proxy: &serde_yaml::Mapping) -> serde_yaml::Mapping {
    let mut body = serde_yaml::Mapping::with_capacity(proxy.len());
    for (key, value) in proxy {
        if key.as_str() == Some("name") {
            continue;
        }
        if key.as_str() == Some("dialer-proxy")
            && (value.is_null() || value.as_str().is_some_and(|s| s.trim().is_empty()))
        {
            continue;
        }
        body.insert(key.clone(), value.clone());
    }
    body
}

fn allocate_unique_proxy_name(
    existing: &BTreeMap<String, serde_yaml::Mapping>,
    target_idx: usize,
    orig_name: &str,
) -> String {
    let base = format!("t{target_idx}-{orig_name}");
    if !existing.contains_key(&base) && !is_reserved_builtin_name(&base) {
        return base;
    }
    let mut suffix = 2usize;
    loop {
        let candidate = format!("{base}-{suffix}");
        if !existing.contains_key(&candidate) && !is_reserved_builtin_name(&candidate) {
            return candidate;
        }
        suffix += 1;
    }
}

fn reserve_ephemeral_ports(count: usize) -> Result<(Vec<TcpListener>, Vec<u16>), AppError> {
    let mut listeners = Vec::with_capacity(count);
    let mut ports = Vec::with_capacity(count);
    for _ in 0..count {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(core_io_error)?;
        let port = listener.local_addr().map_err(core_io_error)?.port();
        listeners.push(listener);
        ports.push(port);
    }
    Ok((listeners, ports))
}

fn generate_session_credentials() -> Result<(String, String), AppError> {
    let mut user_bytes = [0u8; 8];
    let mut pass_bytes = [0u8; 24];
    getrandom::fill(&mut user_bytes).map_err(|error| {
        AppError::new(
            ErrorCode::PlatformFailed,
            format!("failed to generate probe username entropy: {error}"),
        )
    })?;
    getrandom::fill(&mut pass_bytes).map_err(|error| {
        AppError::new(
            ErrorCode::PlatformFailed,
            format!("failed to generate probe password entropy: {error}"),
        )
    })?;
    Ok((
        format!("vp-{}", hex::encode(user_bytes)),
        hex::encode(pass_bytes),
    ))
}

fn create_private_probe_dir(compiled_dir: &Path) -> io::Result<PathBuf> {
    fs::create_dir_all(compiled_dir)?;
    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let mut nonce = [0u8; 8];
    getrandom::fill(&mut nonce).map_err(io::Error::other)?;
    let path = compiled_dir.join(format!(
        "{PROBE_DIR_PREFIX}{timestamp_ms}-{}",
        hex::encode(nonce)
    ));

    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(&path)?;
    }
    #[cfg(not(unix))]
    fs::create_dir(&path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(path)
}

fn atomic_write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(io::Error::other)?;
    let mut temp_name = path.as_os_str().to_os_string();
    temp_name.push(format!(".{}.tmp", hex::encode(nonce)));
    let temporary = PathBuf::from(temp_name);

    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    let result = (|| {
        let mut file = options.open(&temporary)?;
        file.write_all(bytes)?;
        file.flush()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[derive(Default)]
struct CapturedPipeOutput {
    bytes: Vec<u8>,
    truncated: bool,
}

struct OutputPipeReader {
    shared: Arc<Mutex<CapturedPipeOutput>>,
    done_rx: mpsc::Receiver<()>,
    handle: Option<thread::JoinHandle<()>>,
}

impl OutputPipeReader {
    fn spawn<R>(mut stream: R) -> Self
    where
        R: Read + Send + 'static,
    {
        let shared = Arc::new(Mutex::new(CapturedPipeOutput::default()));
        let shared_clone = Arc::clone(&shared);
        let (done_tx, done_rx) = mpsc::channel();
        let handle = thread::spawn(move || {
            let mut buf = [0u8; 4096];
            let mut captured_len = 0usize;
            let mut truncated = false;
            loop {
                match stream.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if !truncated {
                            let remaining = MAX_STDERR_BYTES.saturating_sub(captured_len);
                            let take = n.min(remaining);
                            if take > 0 || n > remaining {
                                let mut guard = shared_clone
                                    .lock()
                                    .unwrap_or_else(|poison| poison.into_inner());
                                if take > 0 {
                                    guard.bytes.extend_from_slice(&buf[..take]);
                                    captured_len += take;
                                }
                                if n > remaining {
                                    guard.truncated = true;
                                    truncated = true;
                                }
                            }
                        }
                    }
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            let _ = done_tx.send(());
        });
        Self {
            shared,
            done_rx,
            handle: Some(handle),
        }
    }

    fn collect_bounded(mut self, timeout: Duration) -> CapturedPipeOutput {
        let finished = if timeout.is_zero() {
            self.done_rx.try_recv().is_ok()
        } else {
            self.done_rx.recv_timeout(timeout).is_ok()
        };
        if finished && let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        let mut out = {
            let guard = self
                .shared
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            CapturedPipeOutput {
                bytes: guard.bytes.clone(),
                truncated: guard.truncated,
            }
        };
        if !finished && !out.bytes.ends_with(b"\n") {
            out.truncated = true;
        }
        out
    }
}

fn complete_pipe_bytes(output: &CapturedPipeOutput) -> &[u8] {
    if !output.truncated {
        return &output.bytes;
    }
    match output.bytes.iter().rposition(|&b| b == b'\n') {
        Some(last_nl) => &output.bytes[..last_nl],
        None => &[],
    }
}

fn collect_proxy_secrets(targets: &[ProbeTargetSpec]) -> Vec<String> {
    const SECRET_KEYS: [&str; 7] = [
        "password",
        "uuid",
        "private-key",
        "obfs-password",
        "token",
        "auth",
        "secret",
    ];
    let mut secrets = Vec::new();
    for target in targets {
        for proxy in &target.proxies {
            for key in SECRET_KEYS {
                if let Some(value) = proxy.get(yaml_key(key)).and_then(serde_yaml::Value::as_str)
                    && !value.is_empty()
                {
                    secrets.push(value.to_owned());
                }
            }
        }
    }
    secrets
}

fn redact_probe_output(
    stdout_output: &CapturedPipeOutput,
    stderr_output: &CapturedPipeOutput,
    session_user: &str,
    session_pass: &str,
    proxy_secrets: &[String],
) -> String {
    let stdout_raw = String::from_utf8_lossy(complete_pipe_bytes(stdout_output));
    let stderr_raw = String::from_utf8_lossy(complete_pipe_bytes(stderr_output));
    let stdout_trimmed = stdout_raw.trim();
    let stderr_trimmed = stderr_raw.trim();
    let combined = match (stdout_trimmed.is_empty(), stderr_trimmed.is_empty()) {
        (true, true) => return String::new(),
        (false, true) => stdout_trimmed.to_owned(),
        (true, false) => stderr_trimmed.to_owned(),
        (false, false) => format!("{stdout_trimmed}\n{stderr_trimmed}"),
    };
    let mut sensitive: Vec<&str> = Vec::with_capacity(proxy_secrets.len() + 1);
    sensitive.push(session_user);
    for secret in proxy_secrets {
        sensitive.push(secret.as_str());
    }
    // Redact the full available text BEFORE enforcing the final diagnostic length cap
    // so a secret straddling the truncation boundary can never leak a plaintext prefix.
    let redacted =
        crate::application::redact_sensitive_text(&combined, session_pass, &sensitive).into_owned();
    if redacted.len() <= MAX_STDERR_BYTES {
        return redacted;
    }
    let mut end = MAX_STDERR_BYTES;
    while end > 0 && !redacted.is_char_boundary(end) {
        end -= 1;
    }
    redacted[..end].to_owned()
}

#[cfg(unix)]
fn kill_process_group_pid(raw_pid: u32) -> io::Result<()> {
    if raw_pid == 0 {
        return Ok(());
    }
    let pgid = -(raw_pid as libc::pid_t);
    // SAFETY: `child` was spawned with `.process_group(0)`, so its PID is the
    // process group ID for the ephemeral core and any descendants it spawned.
    if unsafe { libc::kill(pgid, libc::SIGKILL) } == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if matches!(error.raw_os_error(), Some(libc::ESRCH | libc::EPERM)) {
        Ok(())
    } else {
        Err(error)
    }
}

fn core_io_error(error: io::Error) -> AppError {
    core_error(error.to_string())
}

fn core_error(message: impl Into<String>) -> AppError {
    AppError::new(ErrorCode::CoreUnavailable, message)
}

fn storage_io_error(error: io::Error) -> AppError {
    AppError::new(ErrorCode::StorageFailed, error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(label: &str) -> Self {
            let mut nonce = [0u8; 8];
            getrandom::fill(&mut nonce).unwrap();
            let path = std::env::temp_dir().join(format!(
                "verge-probe-{label}-{}-{}",
                std::process::id(),
                hex::encode(nonce)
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

    fn socks5_proxy(
        name: &str,
        server: &str,
        port: u16,
        password: &str,
        dialer: Option<&str>,
    ) -> serde_yaml::Mapping {
        let mut map = serde_yaml::Mapping::new();
        map.insert(yaml_key("name"), serde_yaml::Value::String(name.to_owned()));
        map.insert(
            yaml_key("type"),
            serde_yaml::Value::String("socks5".to_owned()),
        );
        map.insert(
            yaml_key("server"),
            serde_yaml::Value::String(server.to_owned()),
        );
        map.insert(
            yaml_key("port"),
            serde_yaml::Value::Number(serde_yaml::Number::from(port)),
        );
        map.insert(
            yaml_key("password"),
            serde_yaml::Value::String(password.to_owned()),
        );
        if let Some(dialer_name) = dialer {
            map.insert(
                yaml_key("dialer-proxy"),
                serde_yaml::Value::String(dialer_name.to_owned()),
            );
        }
        map
    }

    #[test]
    fn build_ephemeral_probe_yaml_enforces_isolation_and_disambiguates_collisions() {
        let shared_relay = socks5_proxy("Shared-Relay", "198.51.100.1", 1080, "r-pass", None);
        let target_a = ProbeTargetSpec {
            id: "manual:nd_a".to_owned(),
            target_proxy_name: "Landing".to_owned(),
            proxies: vec![
                socks5_proxy(
                    "Landing",
                    "203.0.113.10",
                    1080,
                    "a-pass",
                    Some("Shared-Relay"),
                ),
                shared_relay.clone(),
            ],
        };
        // Same proxy name "Landing" with a DIFFERENT server, plus a colliding
        // "Relay" name inside target B's own chain and sharing "Shared-Relay".
        let target_b = ProbeTargetSpec {
            id: "manual:nd_b".to_owned(),
            target_proxy_name: "Landing".to_owned(),
            proxies: vec![
                socks5_proxy(
                    "Landing",
                    "203.0.113.20",
                    1081,
                    "b-pass",
                    Some("Shared-Relay"),
                ),
                shared_relay,
            ],
        };
        // Third target whose ancestor collides with "Shared-Relay" using a different server.
        let target_c = ProbeTargetSpec {
            id: "sub:airport:fp_c".to_owned(),
            target_proxy_name: "Leaf-C".to_owned(),
            proxies: vec![
                socks5_proxy(
                    "Leaf-C",
                    "203.0.113.30",
                    1082,
                    "c-pass",
                    Some("Shared-Relay"),
                ),
                socks5_proxy("Shared-Relay", "198.51.100.99", 2080, "other-r", None),
            ],
        };

        let plan = build_ephemeral_probe_yaml(&[target_a, target_b, target_c]).unwrap();
        assert_eq!(plan.endpoints.len(), 3);
        assert_ne!(plan.endpoints[0].listen_port, plan.endpoints[1].listen_port);
        assert_ne!(plan.endpoints[1].listen_port, plan.endpoints[2].listen_port);
        assert_ne!(plan.endpoints[0].listen_port, plan.endpoints[2].listen_port);
        assert!(plan.session_user.starts_with("vp-"));
        assert_eq!(plan.session_pass.len(), 48);

        for ep in &plan.endpoints {
            assert_eq!(
                ep.proxy_url,
                format!(
                    "http://{}:{}@127.0.0.1:{}",
                    plan.session_user, plan.session_pass, ep.listen_port
                )
            );
        }

        let doc: serde_yaml::Value = serde_yaml::from_str(&plan.yaml).unwrap();
        assert_eq!(doc["mode"].as_str(), Some("rule"));
        assert_eq!(doc["allow-lan"].as_bool(), Some(false));
        assert_eq!(doc["log-level"].as_str(), Some("warning"));
        assert_eq!(doc["ipv6"].as_bool(), Some(true));
        assert_eq!(doc["geodata-mode"].as_bool(), Some(false));
        assert_eq!(doc["dns"]["enable"].as_bool(), Some(true));
        assert_eq!(doc["dns"]["enhanced-mode"].as_str(), Some("redir-host"));
        assert_eq!(doc["dns"]["ipv6"].as_bool(), Some(false));
        assert!(doc["dns"].get("listen").is_none());
        let default_ns: Vec<&str> = doc["dns"]["default-nameserver"]
            .as_sequence()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(default_ns, vec!["system", "223.5.5.5", "119.29.29.29"]);
        let proxy_ns: Vec<&str> = doc["dns"]["proxy-server-nameserver"]
            .as_sequence()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(
            proxy_ns,
            vec![
                "system",
                "https://223.5.5.5/dns-query",
                "https://doh.pub/dns-query",
            ]
        );
        let ns: Vec<&str> = doc["dns"]["nameserver"]
            .as_sequence()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(ns, vec!["system"]);

        // Forbidden keys MUST NOT be present.
        assert!(doc.get("tun").is_none());
        assert!(doc.get("external-controller").is_none());
        assert!(doc.get("external-controller-unix").is_none());
        assert!(doc.get("secret").is_none());
        assert!(doc.get("mixed-port").is_none());
        assert!(doc.get("proxy-groups").is_none());
        assert!(doc.get("proxy-providers").is_none());

        // Fail-closed catch-all rule.
        let rules = doc["rules"].as_sequence().unwrap();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].as_str(), Some("MATCH,REJECT"));

        // Listeners bind 127.0.0.1, authenticate with session user/pass, and
        // point to disambiguated proxy names.
        let listeners = doc["listeners"].as_sequence().unwrap();
        assert_eq!(listeners.len(), 3);
        assert_eq!(listeners[0]["name"].as_str(), Some("probe-0"));
        assert_eq!(listeners[0]["type"].as_str(), Some("mixed"));
        assert_eq!(listeners[0]["listen"].as_str(), Some("127.0.0.1"));
        assert_eq!(listeners[0]["proxy"].as_str(), Some("Landing"));
        assert_eq!(
            listeners[0]["users"][0]["username"].as_str(),
            Some(plan.session_user.as_str())
        );
        assert_eq!(
            listeners[0]["users"][0]["password"].as_str(),
            Some(plan.session_pass.as_str())
        );

        assert_eq!(listeners[1]["name"].as_str(), Some("probe-1"));
        assert_eq!(listeners[1]["proxy"].as_str(), Some("t1-Landing"));

        assert_eq!(listeners[2]["name"].as_str(), Some("probe-2"));
        assert_eq!(listeners[2]["proxy"].as_str(), Some("Leaf-C"));

        // Merged proxies: Shared-Relay (deduped for A & B), Landing (A),
        // t1-Landing (B), t2-Shared-Relay (C's colliding ancestor), Leaf-C (C).
        let proxies = doc["proxies"].as_sequence().unwrap();
        assert_eq!(proxies.len(), 5);
        let by_name: BTreeMap<&str, &serde_yaml::Mapping> = proxies
            .iter()
            .map(|item| {
                let map = item.as_mapping().unwrap();
                (map["name"].as_str().unwrap(), map)
            })
            .collect();
        assert_eq!(
            by_name["Landing"]["dialer-proxy"].as_str(),
            Some("Shared-Relay")
        );
        assert_eq!(
            by_name["t1-Landing"]["dialer-proxy"].as_str(),
            Some("Shared-Relay")
        );
        assert_eq!(
            by_name["t1-Landing"]["server"].as_str(),
            Some("203.0.113.20")
        );
        // Leaf-C's dialer-proxy was consistently rewritten to t2-Shared-Relay!
        assert_eq!(
            by_name["Leaf-C"]["dialer-proxy"].as_str(),
            Some("t2-Shared-Relay")
        );
        assert_eq!(
            by_name["t2-Shared-Relay"]["server"].as_str(),
            Some("198.51.100.99")
        );
    }

    #[test]
    fn rejects_renamed_non_proxy_adapters_before_disambiguation() {
        for kind in ["direct", "REJECT", "reject-drop"] {
            let mut target = ProbeTargetSpec {
                id: "manual:one".into(),
                target_proxy_name: "Shared".into(),
                proxies: vec![socks5_proxy("Shared", "203.0.113.1", 1080, "pw", None)],
            };
            let first = target.clone();
            target.id = "manual:two".into();
            target.proxies[0].insert("type".into(), kind.into());
            let error = build_ephemeral_probe_yaml(&[first, target]).unwrap_err();
            assert_eq!(error.code, ErrorCode::ValidationFailed);
        }
    }

    #[test]
    fn unrelated_tcp_listener_cannot_satisfy_readiness() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.write_all(&[5, 0]).unwrap();
        });
        assert!(authenticate_listener(addr, Duration::from_secs(1), "user", "pass").is_err());
        server.join().unwrap();
    }

    #[test]
    fn build_ephemeral_probe_yaml_rejects_empty_and_oversized_batches() {
        let empty_err = build_ephemeral_probe_yaml(&[]).unwrap_err();
        assert_eq!(empty_err.code, ErrorCode::InvalidInput);

        let too_many: Vec<ProbeTargetSpec> = (0..=MAX_TARGETS_PER_EPHEMERAL_CORE)
            .map(|idx| {
                let name = format!("Node-{idx}");
                ProbeTargetSpec {
                    id: format!("manual:nd_{idx}"),
                    target_proxy_name: name.clone(),
                    proxies: vec![socks5_proxy(&name, "203.0.113.1", 1080, "pw", None)],
                }
            })
            .collect();
        let oversized_err = build_ephemeral_probe_yaml(&too_many).unwrap_err();
        assert_eq!(oversized_err.code, ErrorCode::InvalidInput);
    }

    #[test]
    fn scrubbed_probe_env_keys_strips_clash_overrides_and_proxy_vars_only() {
        let env = [
            ("PATH", "/usr/bin"),
            ("HOME", "/Users/tester"),
            ("CLASH_OVERRIDE_MIXED_PORT", "7890"),
            ("clash_override_external_controller", "127.0.0.1:9090"),
            ("Clash_Override_Mode", "direct"),
            ("CLASH_CONFIG_STRING", "override"),
            ("CLASH_POST_UP", "command"),
            ("Clash_Future_Option", "override"),
            ("HTTP_PROXY", "http://127.0.0.1:7890"),
            ("HTTPS_PROXY", "http://127.0.0.1:7890"),
            ("ALL_PROXY", "socks5://127.0.0.1:7890"),
            ("http_proxy", "http://127.0.0.1:7890"),
            ("https_proxy", "http://127.0.0.1:7890"),
            ("all_proxy", "socks5://127.0.0.1:7890"),
            ("NO_PROXY", "localhost"),
            ("HTTP_PROXY_CUSTOM", "keep-me"),
        ];

        let stripped: Vec<String> = scrubbed_probe_env_keys(env)
            .into_iter()
            .map(|key| key.to_string_lossy().into_owned())
            .collect();

        assert_eq!(
            stripped,
            vec![
                "CLASH_OVERRIDE_MIXED_PORT",
                "clash_override_external_controller",
                "Clash_Override_Mode",
                "CLASH_CONFIG_STRING",
                "CLASH_POST_UP",
                "Clash_Future_Option",
                "HTTP_PROXY",
                "HTTPS_PROXY",
                "ALL_PROXY",
                "http_proxy",
                "https_proxy",
                "all_proxy",
            ]
        );
    }

    #[test]
    fn extract_proxy_chain_closure_handles_1_2_3_hops_cycles_and_missing_ancestors() {
        let hop1 = socks5_proxy("Hop-1", "198.51.100.1", 1080, "p1", None);
        let hop2 = socks5_proxy("Hop-2", "198.51.100.2", 1080, "p2", Some("Hop-1"));
        let hop3 = socks5_proxy("Hop-3", "198.51.100.3", 1080, "p3", Some("Hop-2"));
        let unrelated = socks5_proxy("Unrelated", "198.51.100.9", 1080, "p9", None);
        let source =
            index_proxies_by_name(&[hop1.clone(), hop2.clone(), hop3.clone(), unrelated]).unwrap();

        // 1-hop bare proxy.
        let c1 = extract_proxy_chain_closure(&hop1, &source).unwrap();
        assert_eq!(c1.len(), 1);
        assert_eq!(c1[0]["name"].as_str(), Some("Hop-1"));

        // 2-hop chained proxy.
        let c2 = extract_proxy_chain_closure(&hop2, &source).unwrap();
        let c2_names: Vec<&str> = c2.iter().map(|m| m["name"].as_str().unwrap()).collect();
        assert_eq!(c2_names, vec!["Hop-2", "Hop-1"]);

        // 3-hop chain (excludes "Unrelated").
        let c3 = extract_proxy_chain_closure(&hop3, &source).unwrap();
        let c3_names: Vec<&str> = c3.iter().map(|m| m["name"].as_str().unwrap()).collect();
        assert_eq!(c3_names, vec!["Hop-3", "Hop-2", "Hop-1"]);

        // Missing ancestor error.
        let broken = socks5_proxy("Broken", "203.0.113.5", 1080, "pb", Some("Ghost-Relay"));
        let missing_err = extract_proxy_chain_closure(&broken, &source).unwrap_err();
        assert_eq!(missing_err.code, ErrorCode::ValidationFailed);
        assert!(missing_err.message.contains("Ghost-Relay"));

        // Direct self-cycle error.
        let self_loop = socks5_proxy("Self", "203.0.113.6", 1080, "ps", Some("Self"));
        let self_err = extract_proxy_chain_closure(&self_loop, &source).unwrap_err();
        assert_eq!(self_err.code, ErrorCode::ValidationFailed);
        assert!(self_err.message.contains("cycle"));

        // 2-node cycle error.
        let cyc_a = socks5_proxy("Cyc-A", "203.0.113.7", 1080, "pa", Some("Cyc-B"));
        let cyc_b = socks5_proxy("Cyc-B", "203.0.113.8", 1080, "pb", Some("Cyc-A"));
        let cyclic_source = index_proxies_by_name(&[cyc_a.clone(), cyc_b]).unwrap();
        let cyc_err = extract_proxy_chain_closure(&cyc_a, &cyclic_source).unwrap_err();
        assert_eq!(cyc_err.code, ErrorCode::ValidationFailed);
        assert!(cyc_err.message.contains("cycle"));
    }

    #[test]
    fn cleanup_stale_probe_dirs_removes_probe_dirs_preserves_others_and_ignores_symlinks() {
        let root = TestDir::new("stale-sweep");
        let compiled = root.0.join("compiled");
        let outside = root.0.join("outside");
        fs::create_dir_all(compiled.join("probe-1700000000000-aaaa")).unwrap();
        fs::write(
            compiled.join("probe-1700000000000-aaaa/probe.yaml"),
            "mode: rule\n",
        )
        .unwrap();
        fs::create_dir_all(compiled.join("probe-1700000000001-bbbb")).unwrap();
        fs::create_dir_all(compiled.join("profile-daily")).unwrap();
        fs::write(
            compiled.join("profile-daily/candidate.yaml"),
            "mode: rule\n",
        )
        .unwrap();
        fs::write(compiled.join("probe-regular-file.txt"), "keep").unwrap();

        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("important.txt"), "do-not-delete").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, compiled.join("probe-symlink-trap")).unwrap();
        }

        let removed = cleanup_stale_probe_dirs(&compiled).unwrap();
        assert_eq!(removed, 2);
        assert!(!compiled.join("probe-1700000000000-aaaa").exists());
        assert!(!compiled.join("probe-1700000000001-bbbb").exists());
        assert!(compiled.join("profile-daily/candidate.yaml").is_file());
        assert!(compiled.join("probe-regular-file.txt").is_file());
        assert!(outside.join("important.txt").is_file());
        #[cfg(unix)]
        {
            assert!(
                fs::symlink_metadata(compiled.join("probe-symlink-trap"))
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
        }

        // Missing compiled_dir is a clean no-op.
        assert_eq!(
            cleanup_stale_probe_dirs(&root.0.join("does-not-exist")).unwrap(),
            0
        );
    }

    #[test]
    fn ephemeral_probe_core_drop_removes_temp_dir_and_reaps_child() {
        let root = TestDir::new("drop-guard");
        let tmp_dir = create_private_probe_dir(&root.0).unwrap();
        let probe_yaml = tmp_dir.join("probe.yaml");
        atomic_write_private(&probe_yaml, b"mode: rule\n").unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir_mode = fs::metadata(&tmp_dir).unwrap().permissions().mode() & 0o777;
            let file_mode = fs::metadata(&probe_yaml).unwrap().permissions().mode() & 0o777;
            assert_eq!(dir_mode, 0o700);
            assert_eq!(file_mode, 0o600);
        }

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            let child = Command::new("/bin/sh")
                .args(["-c", "/bin/sleep 60"])
                .process_group(0)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let pid = child.id() as libc::pid_t;
            let core = EphemeralProbeCore {
                child: Some(child),
                stdout_reader: None,
                stderr_reader: None,
                tmp_dir: tmp_dir.clone(),
                endpoints: Vec::new(),
            };
            assert_eq!(core.pid(), Some(pid as u32));
            assert!(core.working_dir().is_dir());
            assert!(probe_yaml.is_file());

            let supervisor = ProbeSupervisor::default();
            let worker = supervisor.worker.clone();
            let (_lease, _) = worker.start(|| Ok(core)).unwrap();
            drop(supervisor);
            assert!(!tmp_dir.exists());
            assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
            assert!(worker.start(|| panic!("spawn after shutdown")).is_err());
        }
        #[cfg(not(unix))]
        {
            let core = EphemeralProbeCore {
                child: None,
                #[cfg(windows)]
                child_job: None,
                stdout_reader: None,
                stderr_reader: None,
                tmp_dir: tmp_dir.clone(),
                endpoints: Vec::new(),
            };
            assert!(core.working_dir().is_dir());
            assert!(probe_yaml.is_file());

            drop(core);

            assert!(!tmp_dir.exists());
        }
    }

    #[test]
    #[cfg(unix)]
    fn spawn_timeout_kills_process_group_and_removes_temp_dir() {
        use std::os::unix::fs::PermissionsExt;

        let root = TestDir::new("startup-timeout");
        let compiled = root.0.join("compiled");
        let pid_file = root.0.join("child.pid");
        let script = root.0.join("slow-mihomo.sh");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\nprintf '%s\\n' $$ > '{}'\n/bin/sleep 60 &\nwait\n",
                pid_file.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

        let target = ProbeTargetSpec {
            id: "manual:nd_timeout".to_owned(),
            target_proxy_name: "Node-Timeout".to_owned(),
            proxies: vec![socks5_proxy(
                "Node-Timeout",
                "203.0.113.1",
                1080,
                "pw",
                None,
            )],
        };

        let start = Instant::now();
        let err = EphemeralProbeCore::spawn_with_timeout(
            &script,
            &compiled,
            &[target],
            Duration::from_millis(250),
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::CoreUnavailable);
        assert!(err.message.contains("timed out"));
        assert!(start.elapsed() < Duration::from_secs(3));

        // Zero lingering probe-* directories after timeout.
        let leftover: Vec<_> = fs::read_dir(&compiled)
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert!(leftover.is_empty());

        if let Ok(pid_text) = fs::read_to_string(&pid_file)
            && let Ok(pid) = pid_text.trim().parse::<libc::pid_t>()
        {
            assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
        }
    }

    #[test]
    #[cfg(unix)]
    fn spawn_cleans_up_temp_dir_and_redacts_secrets_on_premature_exit() {
        use std::os::unix::fs::PermissionsExt;

        let root = TestDir::new("premature-exit");
        let compiled = root.0.join("compiled");
        let script = root.0.join("fake-mihomo.sh");
        fs::write(
            &script,
            "#!/bin/sh\nprintf 'fatal: bad password super-secret-node-pw\\n' >&2\nexit 2\n",
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

        let target = ProbeTargetSpec {
            id: "manual:nd_1".to_owned(),
            target_proxy_name: "Node-1".to_owned(),
            proxies: vec![socks5_proxy(
                "Node-1",
                "203.0.113.1",
                1080,
                "super-secret-node-pw",
                None,
            )],
        };

        let err = EphemeralProbeCore::spawn_with_timeout(
            &script,
            &compiled,
            &[target],
            Duration::from_secs(2),
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::CoreUnavailable);
        assert!(err.message.contains("exited prematurely"));
        assert!(!err.message.contains("super-secret-node-pw"));
        assert!(err.message.contains("[REDACTED]"));

        // Zero lingering probe-* directories after failed spawn.
        let leftover: Vec<_> = fs::read_dir(&compiled)
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert!(leftover.is_empty());
    }

    #[test]
    #[cfg(unix)]
    fn spawn_captures_and_redacts_stdout_logs_on_premature_exit() {
        use std::os::unix::fs::PermissionsExt;

        let root = TestDir::new("premature-exit-stdout");
        let compiled = root.0.join("compiled");
        let script = root.0.join("fake-mihomo-stdout.sh");
        // Mihomo Meta v1.19+ writes structured logs to stdout with empty stderr.
        fs::write(
            &script,
            "#!/bin/sh\nprintf 'level=fatal msg=\"parse config failed: super-secret-stdout-pw\"\\n'\nexit 1\n",
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

        let target = ProbeTargetSpec {
            id: "manual:nd_stdout".to_owned(),
            target_proxy_name: "Node-Stdout".to_owned(),
            proxies: vec![socks5_proxy(
                "Node-Stdout",
                "203.0.113.1",
                1080,
                "super-secret-stdout-pw",
                None,
            )],
        };

        let err = EphemeralProbeCore::spawn_with_timeout(
            &script,
            &compiled,
            &[target],
            Duration::from_secs(2),
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::CoreUnavailable);
        assert!(err.message.contains("exited prematurely"));
        assert!(err.message.contains("parse config failed"));
        assert!(!err.message.contains("super-secret-stdout-pw"));
        assert!(err.message.contains("[REDACTED]"));
    }

    #[test]
    fn redact_probe_output_redacts_before_truncation_and_drops_cut_pipe_tail() {
        let secret = "Z9X8Y7W6_BOUNDARY_SECRET";

        // 1. Pipe hit 16 KiB cap with a partial secret prefix on the final cut line:
        //    the incomplete final line must be dropped before redaction.
        let mut cut_bytes = b"level=warning msg=keep-complete-line\n".to_vec();
        let pad_len = MAX_STDERR_BYTES - cut_bytes.len() - 4;
        cut_bytes.extend(std::iter::repeat_n(b'a', pad_len));
        cut_bytes.extend_from_slice(b"Z9X8");
        assert_eq!(cut_bytes.len(), MAX_STDERR_BYTES);
        let cut_out = CapturedPipeOutput {
            bytes: cut_bytes,
            truncated: true,
        };
        let redacted_cut = redact_probe_output(
            &cut_out,
            &CapturedPipeOutput::default(),
            "vp-user",
            "vp-pass",
            &[secret.to_owned()],
        );
        assert!(redacted_cut.contains("keep-complete-line"));
        assert!(!redacted_cut.contains("Z9X8"));

        // 2. Combined stdout + stderr exceeds 16 KiB with a secret straddling the
        //    combined boundary: full redaction must run BEFORE final truncation.
        let stdout_full = CapturedPipeOutput {
            bytes: vec![b'x'; MAX_STDERR_BYTES - 3],
            truncated: false,
        };
        let stderr_full = CapturedPipeOutput {
            bytes: format!("pw={secret}").into_bytes(),
            truncated: false,
        };
        let redacted_combined = redact_probe_output(
            &stdout_full,
            &stderr_full,
            "vp-user",
            "vp-pass",
            &[secret.to_owned()],
        );
        assert!(!redacted_combined.contains("Z9"));
        assert!(!redacted_combined.contains(secret));
        assert!(redacted_combined.len() <= MAX_STDERR_BYTES);
    }

    #[test]
    #[cfg(unix)]
    fn spawn_early_exit_with_inherited_stdout_descendant_does_not_hang() {
        use std::os::unix::fs::PermissionsExt;

        let root = TestDir::new("early-exit-inherited-stdout");
        let compiled = root.0.join("compiled");
        let pid_file = root.0.join("descendant.pid");
        let script = root.0.join("leaky-stdout-mihomo.sh");
        // Spawn a background child inheriting stdout (with stderr closed) and exit immediately.
        fs::write(
            &script,
            format!(
                "#!/bin/sh\nprintf 'level=fatal msg=early-failure\n'\n/bin/sleep 60 2>/dev/null &\nprintf '%s\n' $! > '{}'\nexit 2\n",
                pid_file.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

        let target = ProbeTargetSpec {
            id: "manual:nd_inherit".to_owned(),
            target_proxy_name: "Node-Inherit".to_owned(),
            proxies: vec![socks5_proxy(
                "Node-Inherit",
                "203.0.113.1",
                1080,
                "pw-inherit",
                None,
            )],
        };

        let started = Instant::now();
        let err = EphemeralProbeCore::spawn_with_timeout(
            &script,
            &compiled,
            &[target],
            Duration::from_secs(3),
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::CoreUnavailable);
        assert!(err.message.contains("exited prematurely"));
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "early exit with inherited stdout descendant hung for {:?}",
            started.elapsed()
        );

        if let Ok(pid_text) = fs::read_to_string(&pid_file)
            && let Ok(pid) = pid_text.trim().parse::<libc::pid_t>()
        {
            assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
        }
    }

    #[test]
    fn bounded_concurrency_batch_runner_chunks_respects_limit_and_preserves_order() {
        // 19 targets -> 3 chunks of sizes [8, 8, 3], each chunk's core dropped
        // before the next chunk is spawned, and concurrency strictly <= 3.
        let targets: Vec<ProbeTargetSpec> = (0..19)
            .map(|idx| {
                let name = format!("Node-{idx}");
                ProbeTargetSpec {
                    id: format!("manual:nd_{idx:02}"),
                    target_proxy_name: name.clone(),
                    proxies: vec![socks5_proxy(&name, "203.0.113.1", 1080, "pw", None)],
                }
            })
            .collect();

        let active_cores = AtomicUsize::new(0);
        let max_active_cores = AtomicUsize::new(0);
        let mut chunk_sizes = Vec::new();

        struct CoreGuard<'a>(&'a AtomicUsize);
        impl Drop for CoreGuard<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::SeqCst);
            }
        }

        let active_probes = AtomicUsize::new(0);
        let peak_probes = AtomicUsize::new(0);

        let results = run_probe_batch_with_spawner(
            &targets,
            MAX_TARGETS_PER_EPHEMERAL_CORE,
            MAX_CONCURRENT_PROBE_REQUESTS,
            |chunk| {
                let now_cores = active_cores.fetch_add(1, Ordering::SeqCst) + 1;
                max_active_cores.fetch_max(now_cores, Ordering::SeqCst);
                chunk_sizes.push(chunk.len());
                let endpoints: Vec<ProbeEndpoint> = chunk
                    .iter()
                    .enumerate()
                    .map(|(i, spec)| ProbeEndpoint {
                        target_id: spec.id.clone(),
                        proxy_url: format!("http://u:p@127.0.0.1:{}", 30000 + i),
                        listen_port: 30000 + i as u16,
                    })
                    .collect();
                Ok((CoreGuard(&active_cores), endpoints))
            },
            |endpoint| {
                let concurrent = active_probes.fetch_add(1, Ordering::SeqCst) + 1;
                peak_probes.fetch_max(concurrent, Ordering::SeqCst);
                thread::sleep(Duration::from_millis(12));
                active_probes.fetch_sub(1, Ordering::SeqCst);
                endpoint.target_id.clone()
            },
        )
        .unwrap();

        assert_eq!(chunk_sizes, vec![8, 8, 3]);
        assert_eq!(active_cores.load(Ordering::SeqCst), 0);
        assert_eq!(max_active_cores.load(Ordering::SeqCst), 1);
        assert!(peak_probes.load(Ordering::SeqCst) <= MAX_CONCURRENT_PROBE_REQUESTS);
        assert!(peak_probes.load(Ordering::SeqCst) >= 2);

        let expected: Vec<String> = (0..19).map(|idx| format!("manual:nd_{idx:02}")).collect();
        assert_eq!(results, expected);
    }
}
