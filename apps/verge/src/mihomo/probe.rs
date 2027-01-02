//! Isolated, batch-shared ephemeral `verge-mihomo` probe engine.
//!
//! Permanent v0.2.0 architecture decision: all static (`Subscription`) and
//! `Manual` node IP/ASN probes run inside short-lived, strictly isolated
//! `verge-mihomo` processes rather than injecting `VERGE-PROBE` selectors into
//! the production core.
//!
//! Key invariants:
//! - Up to [`MAX_TARGETS_PER_EPHEMERAL_CORE`] targets share one ephemeral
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
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use sha2::{Digest, Sha256};

use crate::domain::{AppError, ErrorCode};

/// Maximum number of probe targets multiplexed onto a single ephemeral
/// `verge-mihomo` process (1x Go runtime memory & startup cost per chunk).
pub const MAX_TARGETS_PER_EPHEMERAL_CORE: usize = 32;
pub const MAX_CONCURRENT_EPHEMERAL_CORES: usize = 4;
pub const MAX_CONCURRENT_DELAY_REQUESTS: usize = 16;
pub const MAX_CONCURRENT_IP_PROBE_REQUESTS: usize = 6;
pub const MAX_CONCURRENT_CUSTOM_IP_PROBE_REQUESTS: usize = 4;

/// Conservative default for callers that do not specify the provider.
pub const MAX_CONCURRENT_PROBE_REQUESTS: usize = 3;
const MAX_CONCURRENT_READINESS_CHECKS: usize = 8;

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

const BASELINE_DEFAULT_NAMESERVERS: [&str; 3] = ["system", "223.5.5.5", "119.29.29.29"];
const PROBE_DOH: &str = "https://223.5.5.5/dns-query";
const BASELINE_PROXY_SERVER_NAMESERVERS: [&str; 3] =
    ["system", PROBE_DOH, "https://doh.pub/dns-query"];

/// Minimal sanitized proxy-server-bootstrap DNS and static `hosts` subset
/// inherited from a profile (or global DNS override) for resolving proxy server
/// domains inside an isolated [`EphemeralProbeCore`].
///
/// Rendering always enforces hard isolation invariants (`enhanced-mode: redir-host`,
/// `dns.ipv6: false`, no `dns.listen`, no
/// `respect-rules`, no `fallback-filter`, `geodata-mode: false`, and
/// `rules: ["MATCH,REJECT"]`).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProbeDnsConfig {
    /// Additional bootstrap nameservers (`system` or IP-based) merged with
    /// [`BASELINE_DEFAULT_NAMESERVERS`].
    pub default_nameserver: Vec<String>,
    /// Additional direct-capable nameservers (from `dns.proxy-server-nameserver`
    /// and direct entries in `dns.nameserver`) merged with
    /// [`BASELINE_PROXY_SERVER_NAMESERVERS`].
    pub proxy_server_nameserver: Vec<String>,
    /// Ordered domain-pattern policies emitted under `dns.proxy-server-nameserver-policy`
    /// in YAML insertion order (with `geosite:*`, `rule-set:*`, and proxy-group-routed
    /// upstreams stripped). Preserving insertion order is required because Mihomo's
    /// domain trie uses last-writer-wins on overlapping wildcards (e.g. `+.edge.example`
    /// vs `.edge.example`).
    pub proxy_server_nameserver_policy: Vec<(String, Vec<String>)>,
    /// Safe static `hosts:` entries emitted at top-level `hosts:` with
    /// `dns.use-hosts: true`.
    pub hosts: BTreeMap<String, Vec<String>>,
    /// Optional `dns.prefer-h3` boolean passthrough.
    pub prefer_h3: Option<bool>,
}

impl ProbeDnsConfig {
    /// Returns `true` when no profile/override DNS or static `hosts` overrides
    /// are present (meaning pure baseline DNS will be emitted).
    pub fn is_empty(&self) -> bool {
        self.default_nameserver.is_empty()
            && self.proxy_server_nameserver.is_empty()
            && self.proxy_server_nameserver_policy.is_empty()
            && self.hosts.is_empty()
            && self.prefer_h3.is_none()
    }

    /// Overlays a global `settings_network.dns_yaml` override onto `self`,
    /// matching main-core `dns_override == true` semantics: replaces DNS fields
    /// from `dns_yaml` while preserving top-level static `hosts`.
    ///
    /// If `dns_yaml` is not a valid YAML mapping, `self` is returned unchanged.
    pub fn with_dns_override(&self, dns_yaml: &str) -> Self {
        let cleaned = dns_yaml.strip_prefix('\u{FEFF}').unwrap_or(dns_yaml);
        let Ok(serde_yaml::Value::Mapping(map)) =
            serde_yaml::from_str::<serde_yaml::Value>(cleaned)
        else {
            return self.clone();
        };
        let mut overlaid = extract_probe_dns_from_dns_mapping(&map);
        overlaid.hosts = self.hosts.clone();
        overlaid
    }

    /// Merges `other` into `self` with `self` taking precedence on conflicting
    /// policy keys (and overlapping wildcards under Mihomo's last-writer-wins trie),
    /// `hosts` keys, and `prefer_h3`.
    pub fn merge_with(&self, other: &Self) -> Self {
        let mut merged = self.clone();
        for item in &other.default_nameserver {
            push_unique_dns_entry(&mut merged.default_nameserver, item.clone());
        }
        for item in &other.proxy_server_nameserver {
            push_unique_dns_entry(&mut merged.proxy_server_nameserver, item.clone());
        }
        // Place `other`'s non-colliding policy entries before `self`'s entries so
        // `self` always wins in Mihomo's last-writer-wins domain trie (including
        // overlapping wildcards like `+.edge.example` vs `.edge.example`).
        if !other.proxy_server_nameserver_policy.is_empty() {
            let mut combined_policy: Vec<(String, Vec<String>)> = Vec::with_capacity(
                other.proxy_server_nameserver_policy.len()
                    + self.proxy_server_nameserver_policy.len(),
            );
            for (domain, servers) in &other.proxy_server_nameserver_policy {
                if !self
                    .proxy_server_nameserver_policy
                    .iter()
                    .any(|(existing, _)| existing == domain)
                {
                    upsert_policy_entry(&mut combined_policy, domain.clone(), servers.clone());
                }
            }
            for (domain, servers) in &self.proxy_server_nameserver_policy {
                upsert_policy_entry(&mut combined_policy, domain.clone(), servers.clone());
            }
            merged.proxy_server_nameserver_policy = combined_policy;
        }
        for (host, values) in &other.hosts {
            merged
                .hosts
                .entry(host.clone())
                .or_insert_with(|| values.clone());
        }
        if merged.prefer_h3.is_none() {
            merged.prefer_h3 = other.prefer_h3;
        }
        merged
    }

    /// Returns a deterministic SHA-256 fingerprint over the effective rendered
    /// DNS + `hosts` configuration for safe multi-profile batch grouping.
    pub fn fingerprint(&self) -> String {
        dns_config_fingerprint(Some(self))
    }
}

/// Extracts the minimal sanitized proxy-server-bootstrap DNS and static `hosts`
/// subset from a full Mihomo profile YAML document.
pub fn extract_probe_dns_config(yaml: &str) -> ProbeDnsConfig {
    let cleaned = yaml.strip_prefix('\u{FEFF}').unwrap_or(yaml);
    let Ok(serde_yaml::Value::Mapping(root)) = serde_yaml::from_str::<serde_yaml::Value>(cleaned)
    else {
        return ProbeDnsConfig::default();
    };
    let mut config = root
        .get(yaml_key("dns"))
        .and_then(serde_yaml::Value::as_mapping)
        .map(extract_probe_dns_from_dns_mapping)
        .unwrap_or_default();
    if let Some(hosts_value) = root.get(yaml_key("hosts")) {
        config.hosts = sanitize_hosts_mapping(hosts_value);
    }
    config
}

/// Extracts a sanitized [`ProbeDnsConfig`] directly from a standalone
/// `settings_network.dns_yaml` mapping document (no top-level `dns:` wrapper).
pub fn extract_probe_dns_override(dns_yaml: &str) -> ProbeDnsConfig {
    let cleaned = dns_yaml.strip_prefix('\u{FEFF}').unwrap_or(dns_yaml);
    let Ok(serde_yaml::Value::Mapping(map)) = serde_yaml::from_str::<serde_yaml::Value>(cleaned)
    else {
        return ProbeDnsConfig::default();
    };
    extract_probe_dns_from_dns_mapping(&map)
}

/// Computes a deterministic SHA-256 fingerprint over the effective rendered
/// probe DNS + `hosts` configuration so targets with identical effective DNS
/// share one ephemeral core while conflicting profiles are isolated.
pub fn dns_config_fingerprint(dns: Option<&ProbeDnsConfig>) -> String {
    let effective = effective_probe_dns(dns);
    let mut hasher = Sha256::new();
    let hash_str = |h: &mut Sha256, value: &str| {
        h.update((value.len() as u64).to_be_bytes());
        h.update(value.as_bytes());
    };
    hasher.update(b"verge-probe-dns-v1");
    hasher.update((effective.default_nameserver.len() as u64).to_be_bytes());
    for entry in &effective.default_nameserver {
        hash_str(&mut hasher, entry);
    }
    hasher.update((effective.proxy_server_nameserver.len() as u64).to_be_bytes());
    for entry in &effective.proxy_server_nameserver {
        hash_str(&mut hasher, entry);
    }
    hasher.update((effective.proxy_server_nameserver_policy.len() as u64).to_be_bytes());
    for (domain, servers) in &effective.proxy_server_nameserver_policy {
        hash_str(&mut hasher, domain);
        hasher.update((servers.len() as u64).to_be_bytes());
        for server in servers {
            hash_str(&mut hasher, server);
        }
    }
    hasher.update((effective.hosts.len() as u64).to_be_bytes());
    for (host, values) in &effective.hosts {
        hash_str(&mut hasher, host);
        hasher.update((values.len() as u64).to_be_bytes());
        for val in values {
            hash_str(&mut hasher, val);
        }
    }
    let prefer_h3_tag = match effective.prefer_h3 {
        None => 0u8,
        Some(false) => 1u8,
        Some(true) => 2u8,
    };
    hasher.update([prefer_h3_tag]);
    hex::encode(hasher.finalize())
}

/// Input description for a single node to probe inside an [`EphemeralProbeCore`].
#[derive(Clone, Debug)]
pub struct ProbeTargetSpec {
    /// Caller-defined identifier (for example `node_ref`).
    pub id: String,
    /// Proxy name inside `proxies` that the target's dedicated listener binds to.
    pub target_proxy_name: String,
    /// Target proxy plus its transitive `dialer-proxy` ancestor closure ONLY.
    pub proxies: Vec<serde_yaml::Mapping>,
    /// Optional sanitized DNS / static `hosts` configuration inherited from the
    /// target's source profile or global DNS override.
    pub dns: Option<ProbeDnsConfig>,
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

impl ProbeEndpoint {
    /// HTTPS already tunnels through CONNECT. With plain HTTP the mixed
    /// listener can dial upstream again for every request. Use its authenticated
    /// SOCKS endpoint so both HEADs share a tunnel and DNS stays on the proxy.
    pub(crate) fn delay_proxy_url(
        &self,
        test_url: &str,
        unified_delay: bool,
    ) -> std::borrow::Cow<'_, str> {
        if unified_delay && test_url.trim_start().starts_with("http://") {
            self.proxy_url.replacen("http://", "socks5h://", 1).into()
        } else {
            self.proxy_url.as_str().into()
        }
    }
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
    build_ephemeral_probe_yaml_with(targets, &ports, session_user, session_pass, |_| None)
}

fn build_ephemeral_probe_yaml_with(
    targets: &[ProbeTargetSpec],
    ports: &[u16],
    session_user: String,
    session_pass: String,
    interface_for: impl Fn(&str) -> Option<String>,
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

    let mut bound_hostname = false;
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
                // Only this hop dials the network directly. A global binding
                // would also redirect other nodes and the probe core's DNS.
                if proxy_map
                    .get(yaml_key("interface-name"))
                    .is_none_or(|v| v.is_null() || v.as_str().is_some_and(|s| s.trim().is_empty()))
                    && !proxy_map.contains_key(yaml_key("peers"))
                    && let Some(server) = proxy_map
                        .get(yaml_key("server"))
                        .and_then(serde_yaml::Value::as_str)
                    && let Some(name) = interface_for(server)
                {
                    bound_hostname |= server
                        .trim()
                        .trim_matches(['[', ']'])
                        .parse::<IpAddr>()
                        .is_err();
                    proxy_map.insert(yaml_key("interface-name"), serde_yaml::Value::String(name));
                }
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

    let batch_dns = merge_batch_dns_config(targets);
    let mut effective_dns = effective_probe_dns(batch_dns.as_ref());
    // A Windows TUN can intercept port 53 and answer with fake IPs that
    // cannot be dialed on the physical adapter. Use IP-based DoH to bootstrap
    // bound hostnames while retaining custom resolvers, policies and hosts.
    let nameserver = if bound_hostname {
        effective_dns
            .default_nameserver
            .retain(|s| !BASELINE_DEFAULT_NAMESERVERS.contains(&s.as_str()));
        push_unique_dns_entry(&mut effective_dns.default_nameserver, PROBE_DOH.to_owned());
        effective_dns
            .proxy_server_nameserver
            .retain(|s| !BASELINE_DEFAULT_NAMESERVERS.contains(&s.as_str()));
        PROBE_DOH
    } else {
        "system"
    };
    let yaml_owned_strings = |items: &[String]| {
        serde_yaml::Value::Sequence(
            items
                .iter()
                .map(|item| serde_yaml::Value::String(item.clone()))
                .collect(),
        )
    };
    let yaml_scalar_or_seq = |items: &[String]| {
        if items.len() == 1 {
            serde_yaml::Value::String(items[0].clone())
        } else {
            yaml_owned_strings(items)
        }
    };

    let mut dns = serde_yaml::Mapping::new();
    dns.insert(yaml_key("enable"), serde_yaml::Value::Bool(true));
    dns.insert(
        yaml_key("enhanced-mode"),
        serde_yaml::Value::String("redir-host".to_owned()),
    );
    dns.insert(yaml_key("ipv6"), serde_yaml::Value::Bool(false));
    if !effective_dns.hosts.is_empty() {
        dns.insert(yaml_key("use-hosts"), serde_yaml::Value::Bool(true));
    }
    if let Some(prefer_h3) = effective_dns.prefer_h3 {
        dns.insert(yaml_key("prefer-h3"), serde_yaml::Value::Bool(prefer_h3));
    }
    dns.insert(
        yaml_key("default-nameserver"),
        yaml_owned_strings(&effective_dns.default_nameserver),
    );
    dns.insert(
        yaml_key("proxy-server-nameserver"),
        yaml_owned_strings(&effective_dns.proxy_server_nameserver),
    );
    if !effective_dns.proxy_server_nameserver_policy.is_empty() {
        let mut policy_map = serde_yaml::Mapping::new();
        for (domain, servers) in &effective_dns.proxy_server_nameserver_policy {
            policy_map.insert(yaml_key(domain), yaml_scalar_or_seq(servers));
        }
        dns.insert(
            yaml_key("proxy-server-nameserver-policy"),
            serde_yaml::Value::Mapping(policy_map),
        );
    }
    dns.insert(
        yaml_key("nameserver"),
        serde_yaml::Value::Sequence(vec![serde_yaml::Value::String(nameserver.to_owned())]),
    );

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
    if !effective_dns.hosts.is_empty() {
        let mut hosts_map = serde_yaml::Mapping::new();
        for (host, values) in &effective_dns.hosts {
            hosts_map.insert(yaml_key(host), yaml_scalar_or_seq(values));
        }
        root.insert(yaml_key("hosts"), serde_yaml::Value::Mapping(hosts_map));
    }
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
        Self::spawn_with_routes(binary, compiled_dir, targets, startup_timeout, |_| None)
    }

    fn spawn_with_routes(
        binary: &Path,
        compiled_dir: &Path,
        targets: &[ProbeTargetSpec],
        startup_timeout: Duration,
        interface_for: impl Fn(&str) -> Option<String>,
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
        let plan = build_ephemeral_probe_yaml_with(
            targets,
            &ports,
            session_user,
            session_pass,
            interface_for,
        )?;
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

            let pending: Vec<_> = ports
                .iter()
                .enumerate()
                .filter_map(|(idx, &port)| (!ready[idx]).then_some((idx, port)))
                .collect();
            let checks = run_bounded(&pending, MAX_CONCURRENT_READINESS_CHECKS, |&(idx, port)| {
                let remaining = deadline.saturating_duration_since(Instant::now());
                let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
                let authenticated = !remaining.is_zero()
                    && authenticate_listener(
                        addr,
                        remaining.min(READINESS_CONNECT_TIMEOUT),
                        session_user,
                        session_pass,
                    )
                    .is_ok();
                (idx, authenticated)
            });
            for (idx, authenticated) in checks {
                ready[idx] = authenticated;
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
    // Includes reservations during startup and cores still being reaped.
    active_slots: usize,
    cores: HashMap<u32, EphemeralProbeCore>,
}

#[derive(Default)]
struct ProbePool {
    active: Mutex<ActiveProbes>,
    available: Condvar,
}

#[derive(Clone, Default)]
pub(crate) struct ProbeWorker {
    pool: Arc<ProbePool>,
    #[cfg(windows)]
    tun_device: Option<String>,
}

#[derive(Default)]
pub(crate) struct ProbeSupervisor {
    pub(crate) worker: ProbeWorker,
}

impl Drop for ProbeSupervisor {
    fn drop(&mut self) {
        let mut active = self.worker.active();
        active.closed = true;
        let cores = std::mem::take(&mut active.cores);
        drop(active);
        self.worker.pool.available.notify_all();
        drop(cores);
    }
}

impl ProbeWorker {
    #[cfg(windows)]
    pub(crate) fn with_tun_device(&self, device: &str) -> Self {
        Self {
            pool: self.pool.clone(),
            tun_device: Some(device.to_owned()),
        }
    }

    fn start_chunk(
        &self,
        binary: &Path,
        compiled_dir: &Path,
        chunk: &[ProbeTargetSpec],
    ) -> Result<(ProbeLease<'_>, Vec<ProbeEndpoint>), AppError> {
        self.start(|| {
            // A separate Mihomo process has no TUN listener to discover the
            // uplink. Resolve it after waiting for a slot, off the daemon thread.
            #[cfg(windows)]
            if let Some(device) = &self.tun_device
                && let Some(routes) = crate::platform::probe_routes(device)
            {
                return EphemeralProbeCore::spawn_with_routes(
                    binary,
                    compiled_dir,
                    chunk,
                    CORE_STARTUP_TIMEOUT,
                    |server| routes.interface_for(server),
                );
            }
            EphemeralProbeCore::spawn(binary, compiled_dir, chunk)
        })
    }

    fn active(&self) -> std::sync::MutexGuard<'_, ActiveProbes> {
        self.pool
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn reserve(&self) -> Result<ProbeLease<'_>, AppError> {
        let mut active = self
            .pool
            .available
            .wait_while(self.active(), |active| {
                !active.closed && active.active_slots >= MAX_CONCURRENT_EPHEMERAL_CORES
            })
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if active.closed {
            return Err(core_error("probe cancelled during daemon shutdown"));
        }
        active.active_slots += 1;
        Ok(ProbeLease {
            worker: self,
            pid: None,
        })
    }

    fn start(
        &self,
        spawn: impl FnOnce() -> Result<EphemeralProbeCore, AppError>,
    ) -> Result<(ProbeLease<'_>, Vec<ProbeEndpoint>), AppError> {
        // The lease owns the slot even if startup fails or unwinds. Never hold
        // the pool lock during startup, listener authentication or shutdown.
        let mut lease = self.reserve()?;
        let core = spawn()?;
        let pid = core.pid().expect("ready probe child");
        let endpoints = core.endpoints().to_vec();
        let mut active = self.active();
        if active.closed {
            return Err(core_error("probe cancelled during daemon shutdown"));
        }
        active.cores.insert(pid, core);
        lease.pid = Some(pid);
        Ok((lease, endpoints))
    }
}

struct ProbeLease<'a> {
    worker: &'a ProbeWorker,
    pid: Option<u32>,
}

impl Drop for ProbeLease<'_> {
    fn drop(&mut self) {
        if let Some(pid) = self.pid {
            let core = self.worker.active().cores.remove(&pid);
            drop(core);
        }
        let mut active = self.worker.active();
        active.active_slots -= 1;
        if active.closed {
            self.worker.pool.available.notify_all();
        } else {
            self.worker.pool.available.notify_one();
        }
    }
}

/// Runs `probe_fn` across `targets` in chunks of at most
/// [`MAX_TARGETS_PER_EPHEMERAL_CORE`] targets per ephemeral `verge-mihomo`
/// process and at most `max_concurrency` concurrent worker threads per chunk.
///
/// Results are returned in exact `targets` order. Each chunk's
/// [`EphemeralProbeCore`] is dropped immediately after its chunk completes so
/// RAM and temporary credential files are reclaimed before the next chunk
/// starts.
pub(crate) fn run_probe_batch_with_concurrency<T, F>(
    worker: &ProbeWorker,
    binary: &Path,
    compiled_dir: &Path,
    targets: &[ProbeTargetSpec],
    max_concurrency: usize,
    probe_fn: F,
) -> Result<Vec<T>, AppError>
where
    T: Send,
    F: Fn(&ProbeEndpoint) -> T + Sync,
{
    run_probe_batch_with_spawner(
        targets,
        MAX_TARGETS_PER_EPHEMERAL_CORE,
        max_concurrency,
        |chunk| worker.start_chunk(binary, compiled_dir, chunk),
        probe_fn,
    )
}

/// Run one already DNS-grouped chunk. Report completed endpoints in small
/// batches without waiting for the slowest endpoint or restarting the core.
pub(crate) fn run_probe_chunk_streaming<T: Send>(
    worker: &ProbeWorker,
    binary: &Path,
    compiled_dir: &Path,
    chunk: &[ProbeTargetSpec],
    max_concurrency: usize,
    probe_fn: impl Fn(&ProbeEndpoint) -> T + Sync,
    on_batch: impl FnMut(Vec<(usize, T)>),
) -> Result<(), AppError> {
    let (_lease, endpoints) = worker.start_chunk(binary, compiled_dir, chunk)?;
    run_endpoints_streaming(&endpoints, max_concurrency, probe_fn, on_batch);
    Ok(())
}

fn run_endpoints_streaming<T: Send>(
    endpoints: &[ProbeEndpoint],
    max_concurrency: usize,
    probe_fn: impl Fn(&ProbeEndpoint) -> T + Sync,
    mut on_batch: impl FnMut(Vec<(usize, T)>),
) {
    let concurrency = max_concurrency.clamp(1, MAX_CONCURRENT_DELAY_REQUESTS);
    let mut batch = Vec::with_capacity(concurrency);
    for_each_bounded(
        endpoints,
        concurrency,
        || (),
        |_, ep| probe_fn(ep),
        |index, result| {
            batch.push((index, result));
            if batch.len() == concurrency {
                on_batch(std::mem::take(&mut batch));
            }
        },
    );
    if !batch.is_empty() {
        on_batch(batch);
    }
}

/// Each worker owns its mutable state. Deliver results to the calling thread
/// in completion order, with their original indices for ordered consumers.
fn for_each_bounded<I: Sync, S, T: Send>(
    inputs: &[I],
    max_concurrency: usize,
    init: impl Fn() -> S + Sync,
    probe: impl Fn(&mut S, &I) -> T + Sync,
    mut on_result: impl FnMut(usize, T),
) {
    let workers = max_concurrency.max(1).min(inputs.len());
    if workers == 0 {
        return;
    }
    if workers == 1 {
        let mut state = init();
        for (idx, item) in inputs.iter().enumerate() {
            on_result(idx, probe(&mut state, item));
        }
        return;
    }
    let next_index = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel();
    thread::scope(|scope| {
        for _ in 0..workers {
            let (tx, next_index, init, probe) = (tx.clone(), &next_index, &init, &probe);
            scope.spawn(move || {
                let mut state = init();
                loop {
                    let idx = next_index.fetch_add(1, Ordering::Relaxed);
                    let Some(input) = inputs.get(idx) else { break };
                    if tx.send((idx, probe(&mut state, input))).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        for (index, value) in rx {
            on_result(index, value);
        }
    });
}

pub(crate) fn run_bounded_with_state<I: Sync, S, T: Send>(
    inputs: &[I],
    max_concurrency: usize,
    init: impl Fn() -> S + Sync,
    probe: impl Fn(&mut S, &I) -> T + Sync,
) -> Vec<T> {
    let mut results: Vec<_> = (0..inputs.len()).map(|_| None).collect();
    for_each_bounded(inputs, max_concurrency, init, probe, |idx, value| {
        results[idx] = Some(value)
    });
    results
        .into_iter()
        .map(|slot| slot.expect("every probe produced a result"))
        .collect()
}

pub(crate) fn run_bounded<I: Sync, T: Send>(
    inputs: &[I],
    max_concurrency: usize,
    probe: impl Fn(&I) -> T + Sync,
) -> Vec<T> {
    run_bounded_with_state(inputs, max_concurrency, || (), |_, input| probe(input))
}

/// Executes probes with bounded concurrency, preserving exact input order.
pub fn run_endpoints_bounded<T, F>(
    endpoints: &[ProbeEndpoint],
    max_concurrency: usize,
    probe_fn: &F,
) -> Vec<T>
where
    T: Send,
    F: Fn(&ProbeEndpoint) -> T + Sync,
{
    run_bounded(endpoints, max_concurrency, probe_fn)
}

/// Group before chunking to preserve conflicting DNS policies and first-seen order.
pub(crate) fn group_indices_by_dns_fingerprint<'a>(
    targets: impl IntoIterator<Item = &'a ProbeTargetSpec>,
) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut by_fingerprint = HashMap::new();
    for (idx, target) in targets.into_iter().enumerate() {
        let fp = dns_config_fingerprint(target.dns.as_ref());
        let group = by_fingerprint.entry(fp).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[*group].push(idx);
    }
    groups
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
    let concurrency = max_concurrency.clamp(1, MAX_CONCURRENT_DELAY_REQUESTS);
    let grouped_indices = group_indices_by_dns_fingerprint(targets);
    let mut ordered_results: Vec<Option<T>> = (0..targets.len()).map(|_| None).collect();
    for group in grouped_indices {
        for index_chunk in group.chunks(chunk_size) {
            let chunk: Vec<ProbeTargetSpec> = index_chunk
                .iter()
                .map(|&idx| targets[idx].clone())
                .collect();
            let (core_guard, endpoints) = spawn_chunk(&chunk)?;
            let chunk_results = run_endpoints_bounded(&endpoints, concurrency, &probe_fn);
            drop(core_guard);
            for (&orig_idx, result) in index_chunk.iter().zip(chunk_results) {
                ordered_results[orig_idx] = Some(result);
            }
        }
    }

    Ok(ordered_results
        .into_iter()
        .map(|slot| slot.expect("every probe target produced a result"))
        .collect())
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
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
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

fn yaml_string_list(value: &serde_yaml::Value) -> Vec<&str> {
    match value {
        serde_yaml::Value::String(text) => vec![text.as_str()],
        serde_yaml::Value::Sequence(items) => {
            items.iter().filter_map(serde_yaml::Value::as_str).collect()
        }
        _ => Vec::new(),
    }
}

fn push_unique_dns_entry(list: &mut Vec<String>, candidate: String) {
    let already_present = if candidate.eq_ignore_ascii_case("system") {
        list.iter()
            .any(|existing| existing.eq_ignore_ascii_case("system"))
    } else {
        list.iter().any(|existing| existing == &candidate)
    };
    if !already_present {
        list.push(candidate);
    }
}

fn has_valid_percent_escapes(input: &str) -> bool {
    let bytes = input.as_bytes();
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'%' {
            if idx + 2 >= bytes.len()
                || !bytes[idx + 1].is_ascii_hexdigit()
                || !bytes[idx + 2].is_ascii_hexdigit()
            {
                return false;
            }
            idx += 3;
        } else {
            idx += 1;
        }
    }
    true
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Strictly percent-decodes `input` matching Go's `net/url.Parse` fragment
/// unescaping semantics: rejects malformed `%` escapes, invalid UTF-8, and
/// control characters.
fn percent_decode_strict(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'%' {
            if idx + 2 >= bytes.len() {
                return None;
            }
            let hi = hex_nibble(bytes[idx + 1])?;
            let lo = hex_nibble(bytes[idx + 2])?;
            out.push((hi << 4) | lo);
            idx += 3;
        } else {
            out.push(bytes[idx]);
            idx += 1;
        }
    }
    let decoded = String::from_utf8(out).ok()?;
    if decoded.chars().any(char::is_control) {
        return None;
    }
    Some(decoded)
}

fn url_host_is_ip(host: url::Host<&str>) -> bool {
    match host {
        url::Host::Ipv4(_) | url::Host::Ipv6(_) => true,
        // WHATWG `url::Url` parses IPv4 literals under non-special schemes
        // (`udp://`, `tcp://`, `tls://`, `quic://`) as `Host::Domain`.
        url::Host::Domain(domain) => domain.parse::<IpAddr>().is_ok(),
    }
}

fn sanitize_dns_upstream(raw: &str, require_ip_or_system: bool) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().any(char::is_control)
        || trimmed.chars().any(char::is_whitespace)
    {
        return None;
    }
    if trimmed.eq_ignore_ascii_case("system") {
        return Some("system".to_owned());
    }

    let (base, fragment) = match trimmed.split_once('#') {
        Some((base, frag)) => (base, Some(frag)),
        None => (trimmed, None),
    };
    if base.is_empty() {
        return None;
    }
    if let Some(frag) = fragment {
        if frag.is_empty() {
            return None;
        }
        // Match Go `url.Parse`: percent-decode `u.Fragment` strictly BEFORE
        // splitting on `&` so encoded separators like `%26RULES` or `%26PROXY`
        // cannot bypass direct-only fragment filtering, and invalid `%` escapes
        // are rejected before reaching Mihomo.
        let decoded_frag = percent_decode_strict(frag)?;
        if decoded_frag.is_empty()
            || decoded_frag.contains(';')
            || decoded_frag.chars().any(char::is_whitespace)
        {
            return None;
        }
        for segment in decoded_frag.split('&') {
            let seg = segment.trim();
            if seg.is_empty() {
                return None;
            }
            if let Some((key, val)) = seg.split_once('=') {
                let key = key.trim();
                let val = val.trim();
                if key.is_empty() || val.is_empty() {
                    return None;
                }
                if key.eq_ignore_ascii_case("proxy") && !val.eq_ignore_ascii_case("DIRECT") {
                    return None;
                }
            } else if !seg.eq_ignore_ascii_case("DIRECT") {
                // Non-DIRECT bare fragment names a proxy/group or `RULES`, which
                // cannot resolve in the isolated probe core.
                return None;
            }
        }
    }

    if base.eq_ignore_ascii_case("system") {
        return Some("system".to_owned());
    }

    if let Some((scheme, _)) = base.split_once("://") {
        let lower_scheme = scheme.to_ascii_lowercase();
        // Match Mihomo v1.19.36 `config/config.go` supported DNS schemes.
        // (`h3://` is unsupported — HTTP/3 DoH uses `https://...#h3=true`.)
        if !matches!(
            lower_scheme.as_str(),
            "udp" | "tcp" | "tls" | "https" | "quic"
        ) {
            return None;
        }
        // Go `url.Parse` rejects malformed `%` escapes anywhere in the URL.
        if !has_valid_percent_escapes(base) {
            return None;
        }
        let parsed = url::Url::parse(base).ok()?;
        let host = parsed.host()?;
        if require_ip_or_system && !url_host_is_ip(host) {
            return None;
        }
        return Some(trimmed.to_owned());
    }

    if base.parse::<IpAddr>().is_ok() || base.parse::<SocketAddr>().is_ok() {
        return Some(trimmed.to_owned());
    }
    if require_ip_or_system {
        return None;
    }

    if !has_valid_percent_escapes(base) {
        return None;
    }
    let parsed = url::Url::parse(&format!("udp://{base}")).ok()?;
    parsed.host()?;
    Some(trimmed.to_owned())
}

fn is_valid_mihomo_domain_pattern(pattern: &str) -> bool {
    let (is_prefixed, body) = if let Some((prefix, rest)) = pattern.split_once(':') {
        if !(prefix.eq_ignore_ascii_case("domain") || prefix.eq_ignore_ascii_case("full")) {
            return false;
        }
        if rest.is_empty() || rest.contains(':') {
            return false;
        }
        (true, rest)
    } else {
        (false, pattern)
    };

    let (has_leading_dot, body) = match body.strip_prefix('.') {
        Some(rest) => (true, rest),
        None => (false, body),
    };
    if body.is_empty() {
        return false;
    }
    let labels: Vec<&str> = body.split('.').collect();
    for (idx, &label) in labels.iter().enumerate() {
        if label.is_empty() {
            return false;
        }
        if label == "+" {
            // Mihomo `component/trie/domain.go` only allows `+` as the first
            // label (never after a leading `.`) and requires at least one
            // following label (e.g. `+.example.com`).
            if is_prefixed || has_leading_dot || idx != 0 || labels.len() < 2 {
                return false;
            }
            continue;
        }
        if label == "*" {
            if is_prefixed {
                return false;
            }
            continue;
        }
        if label.contains('*') || label.contains('+') {
            return false;
        }
    }
    true
}

fn sanitize_policy_domain_keys(raw_key: &str) -> Vec<String> {
    let trimmed = raw_key.trim();
    if trimmed.is_empty()
        || trimmed.chars().any(char::is_control)
        || trimmed.chars().any(char::is_whitespace)
    {
        return Vec::new();
    }
    // Mihomo classifies `geosite:` / `rule-set:` (and other non-domain group
    // prefixes) on the WHOLE key BEFORE splitting commas (`geosite:cn,private`
    // names two GeoSites, NOT a bare `private` domain).
    let first_segment = trimmed.split(',').next().unwrap_or(trimmed).trim();
    if let Some((prefix, _)) = first_segment.split_once(':')
        && !(prefix.eq_ignore_ascii_case("domain") || prefix.eq_ignore_ascii_case("full"))
    {
        return Vec::new();
    }

    let mut keys = Vec::new();
    for part in trimmed.split(',') {
        let candidate = part.trim();
        if candidate.is_empty() {
            continue;
        }
        if !is_valid_mihomo_domain_pattern(candidate) {
            continue;
        }
        keys.push(candidate.to_owned());
    }
    keys
}

/// Inserts `(domain, servers)` at the end of `target`, moving any existing
/// identical `domain` key to the end to preserve Mihomo's last-writer-wins
/// insertion order.
fn upsert_policy_entry(
    target: &mut Vec<(String, Vec<String>)>,
    domain: String,
    servers: Vec<String>,
) {
    if let Some(pos) = target.iter().position(|(existing, _)| existing == &domain) {
        target.remove(pos);
    }
    target.push((domain, servers));
}

fn collect_policy_entries(raw_policy: &serde_yaml::Value, target: &mut Vec<(String, Vec<String>)>) {
    let Some(map) = raw_policy.as_mapping() else {
        return;
    };
    for (key, value) in map {
        let Some(raw_key) = key.as_str() else {
            continue;
        };
        let domain_keys = sanitize_policy_domain_keys(raw_key);
        if domain_keys.is_empty() {
            continue;
        }
        let mut servers = Vec::new();
        for item in yaml_string_list(value) {
            if let Some(sanitized) = sanitize_dns_upstream(item, false) {
                push_unique_dns_entry(&mut servers, sanitized);
            }
        }
        if servers.is_empty() {
            continue;
        }
        for domain in domain_keys {
            upsert_policy_entry(target, domain, servers.clone());
        }
    }
}

fn is_plain_hostname(val: &str) -> bool {
    if val.is_empty()
        || val.len() > 253
        || val.starts_with('.')
        || val.ends_with('.')
        || val.contains(':')
        || val.contains('/')
        || val.contains('?')
        || val.contains('#')
    {
        return false;
    }
    val.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    })
}

fn sanitize_host_target_value(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().any(char::is_control)
        || trimmed.chars().any(char::is_whitespace)
    {
        return None;
    }
    (trimmed.parse::<IpAddr>().is_ok() || is_plain_hostname(trimmed)).then(|| trimmed.to_owned())
}

fn sanitize_hosts_mapping(hosts_value: &serde_yaml::Value) -> BTreeMap<String, Vec<String>> {
    let mut result = BTreeMap::new();
    let Some(map) = hosts_value.as_mapping() else {
        return result;
    };
    for (key, value) in map {
        let Some(raw_key) = key.as_str() else {
            continue;
        };
        let host_key = raw_key.trim();
        if host_key.is_empty()
            || host_key.chars().any(char::is_control)
            || host_key.chars().any(char::is_whitespace)
            || host_key.contains(':')
            || !is_valid_mihomo_domain_pattern(host_key)
        {
            continue;
        }
        let mut values = Vec::new();
        for item in yaml_string_list(value) {
            if let Some(sanitized) = sanitize_host_target_value(item)
                && !values.contains(&sanitized)
            {
                values.push(sanitized);
            }
        }
        if !values.is_empty() {
            result.insert(host_key.to_owned(), values);
        }
    }
    result
}

fn extract_probe_dns_from_dns_mapping(dns_map: &serde_yaml::Mapping) -> ProbeDnsConfig {
    if dns_map
        .get(yaml_key("enable"))
        .and_then(serde_yaml::Value::as_bool)
        == Some(false)
    {
        return ProbeDnsConfig::default();
    }

    let mut config = ProbeDnsConfig::default();

    if let Some(raw_default) = dns_map.get(yaml_key("default-nameserver")) {
        for item in yaml_string_list(raw_default) {
            if let Some(sanitized) = sanitize_dns_upstream(item, true) {
                push_unique_dns_entry(&mut config.default_nameserver, sanitized);
            }
        }
    }

    // Prefer explicit `proxy-server-nameserver`, then append direct-capable
    // entries from `nameserver` (stripping `#PROXY` / group-routed upstreams).
    for key in ["proxy-server-nameserver", "nameserver"] {
        if let Some(raw_servers) = dns_map.get(yaml_key(key)) {
            for item in yaml_string_list(raw_servers) {
                if let Some(sanitized) = sanitize_dns_upstream(item, false) {
                    push_unique_dns_entry(&mut config.proxy_server_nameserver, sanitized);
                }
            }
        }
    }

    // Fold `nameserver-policy` first and `proxy-server-nameserver-policy` second
    // so that exact YAML insertion order is preserved within each section AND
    // `proxy-server-nameserver-policy` always takes precedence under Mihomo's
    // last-writer-wins domain trie.
    if let Some(raw_policy) = dns_map.get(yaml_key("nameserver-policy")) {
        collect_policy_entries(raw_policy, &mut config.proxy_server_nameserver_policy);
    }
    if let Some(raw_policy) = dns_map.get(yaml_key("proxy-server-nameserver-policy")) {
        collect_policy_entries(raw_policy, &mut config.proxy_server_nameserver_policy);
    }

    if let Some(prefer_h3) = dns_map
        .get(yaml_key("prefer-h3"))
        .and_then(serde_yaml::Value::as_bool)
    {
        config.prefer_h3 = Some(prefer_h3);
    }

    config
}

fn merge_batch_dns_config(targets: &[ProbeTargetSpec]) -> Option<ProbeDnsConfig> {
    let mut merged: Option<ProbeDnsConfig> = None;
    for target in targets {
        if let Some(dns) = &target.dns {
            merged = Some(match merged {
                None => dns.clone(),
                Some(existing) => existing.merge_with(dns),
            });
        }
    }
    merged
}

fn effective_probe_dns(dns: Option<&ProbeDnsConfig>) -> ProbeDnsConfig {
    let mut effective = ProbeDnsConfig::default();

    if let Some(cfg) = dns {
        for item in &cfg.default_nameserver {
            if let Some(sanitized) = sanitize_dns_upstream(item, true) {
                push_unique_dns_entry(&mut effective.default_nameserver, sanitized);
            }
        }
        for item in &cfg.proxy_server_nameserver {
            if let Some(sanitized) = sanitize_dns_upstream(item, false) {
                push_unique_dns_entry(&mut effective.proxy_server_nameserver, sanitized);
            }
        }
        for (raw_domain, raw_servers) in &cfg.proxy_server_nameserver_policy {
            let domain_keys = sanitize_policy_domain_keys(raw_domain);
            if domain_keys.is_empty() {
                continue;
            }
            let mut servers = Vec::new();
            for item in raw_servers {
                if let Some(sanitized) = sanitize_dns_upstream(item, false) {
                    push_unique_dns_entry(&mut servers, sanitized);
                }
            }
            if servers.is_empty() {
                continue;
            }
            for domain in domain_keys {
                upsert_policy_entry(
                    &mut effective.proxy_server_nameserver_policy,
                    domain,
                    servers.clone(),
                );
            }
        }
        for (raw_host, raw_values) in &cfg.hosts {
            let host_key = raw_host.trim();
            if host_key.is_empty()
                || host_key.chars().any(char::is_control)
                || host_key.chars().any(char::is_whitespace)
                || host_key.contains(':')
                || !is_valid_mihomo_domain_pattern(host_key)
            {
                continue;
            }
            let mut values = Vec::new();
            for item in raw_values {
                if let Some(sanitized) = sanitize_host_target_value(item)
                    && !values.contains(&sanitized)
                {
                    values.push(sanitized);
                }
            }
            if !values.is_empty() {
                effective.hosts.insert(host_key.to_owned(), values);
            }
        }
        effective.prefer_h3 = cfg.prefer_h3;
    }

    for baseline in BASELINE_DEFAULT_NAMESERVERS {
        push_unique_dns_entry(&mut effective.default_nameserver, baseline.to_owned());
    }
    for baseline in BASELINE_PROXY_SERVER_NAMESERVERS {
        push_unique_dns_entry(&mut effective.proxy_server_nameserver, baseline.to_owned());
    }

    effective
}

fn is_dns_secret_scheme(scheme: &str) -> bool {
    matches!(
        scheme.to_ascii_lowercase().as_str(),
        "https" | "http" | "tls" | "h3" | "quic" | "doh" | "dot" | "doq" | "udp" | "tcp"
    )
}

fn is_sensitive_dns_fragment_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    lower.contains("token")
        || lower.contains("secret")
        || lower.contains("key")
        || lower.contains("pass")
        || lower.contains("auth")
}

fn collect_path_token_secrets(path: &str, secrets: &mut Vec<String>) {
    if matches!(path, "" | "/" | "/dns-query" | "/dns-query/") {
        return;
    }
    secrets.push(path.to_owned());
    for segment in path.split('/') {
        let seg = segment.trim();
        if seg.len() < 4 || seg == "." || seg == ".." {
            continue;
        }
        if matches!(
            seg.to_ascii_lowercase().as_str(),
            "dns-query" | "dns" | "query" | "resolve" | "doh"
        ) {
            continue;
        }
        secrets.push(seg.to_owned());
        if let Some(decoded) = percent_decode_strict(seg)
            && decoded != seg
            && decoded.len() >= 4
        {
            secrets.push(decoded);
        }
    }
}

fn collect_fragment_token_secrets(fragment: &str, secrets: &mut Vec<String>) {
    for part in fragment.split('&') {
        if let Some((key, val)) = part.split_once('=')
            && is_sensitive_dns_fragment_key(key)
            && !val.is_empty()
        {
            secrets.push(part.to_owned());
            secrets.push(val.to_owned());
        }
    }
}

/// Collects secrets from BOTH the raw DoH/DNS URL string (before WHATWG URL
/// normalization can collapse `/<UUID>/../` segments or fail on invalid `%`
/// escapes) and the parsed `url::Url` representation.
fn collect_dns_url_secrets(raw: &str, secrets: &mut Vec<String>) {
    let trimmed = raw.trim();
    let Some((scheme, after_scheme)) = trimmed.split_once("://") else {
        return;
    };
    if !is_dns_secret_scheme(scheme) {
        return;
    }

    // 1. Raw URL extraction (handles `/<UUID>/../dns-query`, IPv6 `[::1]`,
    //    and URLs with malformed `%` escapes that Mihomo may echo verbatim).
    let (before_frag, raw_frag) = match after_scheme.split_once('#') {
        Some((before, frag)) => (before, Some(frag)),
        None => (after_scheme, None),
    };
    let (before_query, raw_query) = match before_frag.split_once('?') {
        Some((before, query)) => (before, Some(query)),
        None => (before_frag, None),
    };
    let (raw_authority, raw_path) = match before_query.find('/') {
        Some(slash_idx) => (&before_query[..slash_idx], &before_query[slash_idx..]),
        None => (before_query, ""),
    };
    if let Some((userinfo, _)) = raw_authority.rsplit_once('@')
        && !userinfo.is_empty()
    {
        secrets.push(userinfo.to_owned());
        if let Some((user, pass)) = userinfo.split_once(':') {
            if !user.is_empty() {
                secrets.push(user.to_owned());
            }
            if !pass.is_empty() {
                secrets.push(pass.to_owned());
            }
        }
    }
    if let Some(query) = raw_query
        && !query.is_empty()
    {
        secrets.push(query.to_owned());
        for part in query.split('&') {
            if let Some((_, val)) = part.split_once('=')
                && val.len() >= 4
            {
                secrets.push(val.to_owned());
                if let Some(decoded) = percent_decode_strict(val)
                    && decoded != val
                    && decoded.len() >= 4
                {
                    secrets.push(decoded);
                }
            }
        }
    }
    collect_path_token_secrets(raw_path, secrets);
    if let Some(frag) = raw_frag {
        collect_fragment_token_secrets(frag, secrets);
        if let Some(decoded) = percent_decode_strict(frag)
            && decoded != frag
        {
            collect_fragment_token_secrets(&decoded, secrets);
        }
    }

    // 2. Normalized `url::Url` extraction as defense in depth.
    if let Ok(parsed) = url::Url::parse(trimmed) {
        if !parsed.username().is_empty() {
            secrets.push(parsed.username().to_owned());
        }
        if let Some(password) = parsed.password()
            && !password.is_empty()
        {
            secrets.push(password.to_owned());
        }
        if let Some(query) = parsed.query()
            && !query.is_empty()
        {
            secrets.push(query.to_owned());
            for (_, val) in parsed.query_pairs() {
                if val.len() >= 4 {
                    secrets.push(val.into_owned());
                }
            }
        }
        collect_path_token_secrets(parsed.path(), secrets);
        if let Some(fragment) = parsed.fragment() {
            collect_fragment_token_secrets(fragment, secrets);
        }
    }
}

fn redact_single_probe_dns_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let (scheme, after_scheme) = trimmed.split_once("://")?;
    if !is_dns_secret_scheme(scheme) {
        return None;
    }
    let (before_frag, raw_frag) = match after_scheme.split_once('#') {
        Some((before, frag)) => (before, Some(frag)),
        None => (after_scheme, None),
    };
    let (before_query, raw_query) = match before_frag.split_once('?') {
        Some((before, query)) => (before, Some(query)),
        None => (before_frag, None),
    };
    let (raw_authority, raw_path) = match before_query.find('/') {
        Some(slash_idx) => (&before_query[..slash_idx], &before_query[slash_idx..]),
        None => (before_query, ""),
    };
    let has_userinfo = raw_authority.contains('@');
    let host_port = raw_authority
        .rsplit_once('@')
        .map_or(raw_authority, |(_, hp)| hp);
    if host_port.is_empty() {
        return Some("[REDACTED_URL]".to_owned());
    }
    let has_query = raw_query.is_some();
    // Check raw path BEFORE normalization so `/dns-query/<UUID>/../dns-query`
    // is treated as non-standard and scrubbed completely.
    let standard_path = matches!(raw_path, "" | "/" | "/dns-query" | "/dns-query/");
    let bad_escape = !has_valid_percent_escapes(trimmed);
    let sensitive_fragment = raw_frag.is_some_and(|frag| {
        if !has_valid_percent_escapes(frag) {
            return true;
        }
        let check = |text: &str| {
            let lower = text.to_ascii_lowercase();
            lower.contains("token")
                || lower.contains("secret")
                || lower.contains("key")
                || lower.contains("pass")
                || lower.contains("auth")
        };
        check(frag) || percent_decode_strict(frag).is_some_and(|decoded| check(&decoded))
    });

    if !has_userinfo && !has_query && standard_path && !sensitive_fragment && !bad_escape {
        return Some(trimmed.to_owned());
    }

    let mut out = format!("{scheme}://{host_port}");
    if !standard_path {
        out.push_str("/[REDACTED]");
    } else if raw_path == "/dns-query" || raw_path == "/dns-query/" {
        out.push_str("/dns-query");
    } else if raw_path == "/" {
        out.push('/');
    }
    if has_query || (has_userinfo && standard_path) {
        out.push_str("?[REDACTED]");
    }
    if let Some(frag) = raw_frag
        && !frag.is_empty()
        && !sensitive_fragment
        && !bad_escape
    {
        out.push('#');
        out.push_str(frag);
    }
    Some(out)
}

/// Redacts DNS/DoH URLs inside arbitrary probe stdout/stderr text while
/// preserving IPv6 bracketed authorities (`https://[::1]:2096/...`) intact and
/// scrubbing raw non-standard paths (including `/../` segments) and invalid `%`
/// escapes.
fn redact_probe_dns_urls_in_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut cursor = 0;
    while cursor < raw.len() {
        let rest = &raw[cursor..];
        let Some(rel_sep) = rest.find("://") else {
            out.push_str(rest);
            break;
        };
        let sep_idx = cursor + rel_sep;
        // Walk backwards over valid URI scheme characters.
        let mut scheme_start = sep_idx;
        while scheme_start > cursor {
            let prev_byte = raw.as_bytes()[scheme_start - 1];
            if prev_byte.is_ascii_alphanumeric() || matches!(prev_byte, b'+' | b'-' | b'.') {
                scheme_start -= 1;
            } else {
                break;
            }
        }
        let scheme = &raw[scheme_start..sep_idx];
        let after_sep = sep_idx + 3;
        if scheme.is_empty() || !is_dns_secret_scheme(scheme) {
            out.push_str(&raw[cursor..after_sep]);
            cursor = after_sep;
            continue;
        }

        // Scan forward through the full URL token, keeping IPv6 `[...]` in the
        // authority intact while stopping at outer delimiters (including outer `]`).
        let mut end = after_sep;
        let mut in_authority = true;
        let mut in_ipv6_brackets = false;
        for (offset, ch) in raw[after_sep..].char_indices() {
            if ch.is_whitespace()
                || matches!(
                    ch,
                    '"' | '\'' | ',' | '{' | '}' | '(' | ')' | '<' | '>' | '\\'
                )
            {
                break;
            }
            if in_authority {
                if ch == '[' && !in_ipv6_brackets {
                    in_ipv6_brackets = true;
                } else if ch == ']' && in_ipv6_brackets {
                    in_ipv6_brackets = false;
                } else if ch == ']' && !in_ipv6_brackets {
                    break;
                } else if !in_ipv6_brackets && matches!(ch, '/' | '?' | '#') {
                    in_authority = false;
                }
            } else if ch == ']' || ch == '[' {
                break;
            }
            end = after_sep + offset + ch.len_utf8();
        }

        out.push_str(&raw[cursor..scheme_start]);
        let token = &raw[scheme_start..end];
        if let Some(redacted) = redact_single_probe_dns_url(token) {
            out.push_str(&redacted);
        } else {
            out.push_str(token);
        }
        cursor = end;
    }
    out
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
        if let Some(dns) = &target.dns {
            for server in &dns.default_nameserver {
                collect_dns_url_secrets(server, &mut secrets);
            }
            for server in &dns.proxy_server_nameserver {
                collect_dns_url_secrets(server, &mut secrets);
            }
            for (_, servers) in &dns.proxy_server_nameserver_policy {
                for server in servers {
                    collect_dns_url_secrets(server, &mut secrets);
                }
            }
        }
    }
    secrets.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    secrets.dedup();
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
    // Redact tokenized DNS URLs (including IPv6 `[...]` hosts and unnormalized
    // `/../` paths) and all proxy/DoH secrets across the full available text
    // BEFORE enforcing the final diagnostic length cap so a secret straddling
    // the truncation boundary can never leak a plaintext prefix.
    let dns_redacted = redact_probe_dns_urls_in_text(&combined);
    let redacted =
        crate::application::redact_sensitive_text(&dns_redacted, session_pass, &sensitive)
            .into_owned();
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

    #[test]
    fn only_unified_plain_http_needs_a_socks_tunnel() {
        let endpoint = ProbeEndpoint {
            target_id: "test".into(),
            proxy_url: "http://user:pw@127.0.0.1:12345".into(),
            listen_port: 12345,
        };
        assert_eq!(
            endpoint.delay_proxy_url("http://example.org", true),
            "socks5h://user:pw@127.0.0.1:12345"
        );
        assert_eq!(
            endpoint.delay_proxy_url("https://example.org", true),
            endpoint.proxy_url
        );
        assert_eq!(
            endpoint.delay_proxy_url("http://example.org", false),
            endpoint.proxy_url
        );
    }

    #[test]
    fn bound_hostname_avoids_tun_intercepted_dns_without_replacing_profile_policy() {
        let mut proxy = socks5_proxy("entry", "node.example", 1080, "pw", None);
        proxy.insert(yaml_key("interface-name"), yaml_key(""));
        let target = ProbeTargetSpec {
            id: "entry".into(),
            target_proxy_name: "entry".into(),
            proxies: vec![proxy],
            dns: Some(ProbeDnsConfig {
                proxy_server_nameserver_policy: vec![(
                    "+.private.example".into(),
                    vec!["tls://192.0.2.1".into()],
                )],
                ..Default::default()
            }),
        };
        let plan = build_ephemeral_probe_yaml_with(
            &[target],
            &[12345],
            "user".into(),
            "pass".into(),
            |_| Some("Wi-Fi".into()),
        )
        .unwrap();
        let doc: serde_yaml::Value = serde_yaml::from_str(&plan.yaml).unwrap();
        assert_eq!(doc["proxies"][0]["interface-name"], "Wi-Fi");
        for key in [
            "default-nameserver",
            "nameserver",
            "proxy-server-nameserver",
        ] {
            let servers = doc["dns"][key].as_sequence().unwrap();
            assert!(servers.iter().any(|v| v == PROBE_DOH));
            assert!(
                servers
                    .iter()
                    .all(|v| v.as_str().unwrap().starts_with("https://"))
            );
        }
        assert_eq!(
            doc["dns"]["proxy-server-nameserver-policy"]["+.private.example"],
            "tls://192.0.2.1"
        );
    }

    #[test]
    fn binds_only_the_direct_first_hop_and_preserves_other_routes_in_the_batch() {
        let mut explicit = socks5_proxy("explicit", "203.0.113.9", 1080, "pw", None);
        explicit.insert(yaml_key("interface-name"), yaml_key("custom"));
        let target = |name: &str, proxies| ProbeTargetSpec {
            id: name.to_owned(),
            target_proxy_name: name.to_owned(),
            proxies,
            dns: None,
        };
        let targets = [
            target(
                "vpn",
                vec![socks5_proxy("vpn", "10.1.2.3", 1080, "pw", None)],
            ),
            target("explicit", vec![explicit]),
            target(
                "leaf",
                vec![
                    socks5_proxy("first", "203.0.113.1", 1080, "pw", None),
                    socks5_proxy("leaf", "203.0.113.2", 1080, "pw", Some("first")),
                ],
            ),
        ];
        let plan = build_ephemeral_probe_yaml_with(
            &targets,
            &[12345, 12346, 12347],
            "user".into(),
            "pass".into(),
            |server| match server {
                "10.1.2.3" => None,
                "203.0.113.1" => Some("Wi-Fi".into()),
                _ => panic!("unexpected route lookup for {server}"),
            },
        )
        .unwrap();
        let doc: serde_yaml::Value = serde_yaml::from_str(&plan.yaml).unwrap();
        assert!(doc.get("interface-name").is_none());
        let proxies = doc["proxies"].as_sequence().unwrap();
        assert!(proxies[0].get("interface-name").is_none());
        assert_eq!(proxies[1]["interface-name"], "custom");
        assert_eq!(proxies[2]["interface-name"], "Wi-Fi");
        assert!(proxies[3].get("interface-name").is_none());
        assert_eq!(proxies[3]["dialer-proxy"], "first");
        assert_eq!(doc["listeners"][0]["listen"], "127.0.0.1");
        assert_eq!(doc["rules"][0], "MATCH,REJECT");
    }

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
            dns: None,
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
            dns: None,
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
            dns: None,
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
                dns: None,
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
                    dns: None,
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
            dns: None,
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
            dns: None,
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
            dns: None,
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
            dns: None,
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

        let pid = fs::read_to_string(pid_file)
            .expect("the script must record its background child")
            .trim()
            .parse::<libc::pid_t>()
            .unwrap();
        assert!(pid > 0);

        // The shell exited first, so the test cannot reap its orphaned child.
        // Linux can still report a PID after exit until the new parent reaps it.
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            if unsafe { libc::kill(pid, 0) } == -1 {
                assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::ESRCH));
                break;
            }
            #[cfg(target_os = "linux")]
            if let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat"))
                && let Some((_, fields)) = stat.rsplit_once(") ")
                && fields.starts_with("Z ")
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "probe descendant {pid} still running"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn reservation_releases_on_failure_and_does_not_lock_during_spawn() {
        let worker = ProbeWorker::default();
        let result = worker.start(|| {
            assert_eq!(worker.pool.active.try_lock().unwrap().active_slots, 1);
            Err(core_error("startup failed"))
        });
        assert!(result.is_err());
        assert_eq!(worker.active().active_slots, 0);
    }

    #[test]
    fn shutdown_cancels_waiters_even_if_all_slots_are_reserved() {
        let supervisor = ProbeSupervisor::default();
        let worker = supervisor.worker.clone();
        let leases: Vec<_> = (0..MAX_CONCURRENT_EPHEMERAL_CORES)
            .map(|_| worker.reserve().unwrap())
            .collect();
        let (tx, rx) = mpsc::channel();
        thread::scope(|scope| {
            scope.spawn(|| {
                tx.send(worker.reserve().is_err()).unwrap();
            });
            assert!(rx.recv_timeout(Duration::from_millis(30)).is_err());
            drop(supervisor);
            let cancelled = rx.recv_timeout(Duration::from_secs(2));
            drop(leases);
            assert!(cancelled.unwrap());
        });
        assert_eq!(worker.active().active_slots, 0);
    }

    #[test]
    fn streaming_batches_cover_each_endpoint_once_including_the_tail() {
        let count = 2 * MAX_CONCURRENT_IP_PROBE_REQUESTS + 1;
        let endpoints: Vec<_> = (0..count)
            .map(|idx| ProbeEndpoint {
                target_id: idx.to_string(),
                proxy_url: String::new(),
                listen_port: 30000 + idx as u16,
            })
            .collect();
        let mut sizes = Vec::new();
        let mut completed = Vec::new();
        run_endpoints_streaming(
            &endpoints,
            MAX_CONCURRENT_IP_PROBE_REQUESTS,
            |ep| ep.target_id.clone(),
            |batch| {
                sizes.push(batch.len());
                for (idx, id) in batch {
                    assert_eq!(id, endpoints[idx].target_id);
                    completed.push(idx);
                }
            },
        );
        assert_eq!(
            sizes,
            [
                MAX_CONCURRENT_IP_PROBE_REQUESTS,
                MAX_CONCURRENT_IP_PROBE_REQUESTS,
                1
            ]
        );
        completed.sort_unstable();
        assert_eq!(completed, (0..count).collect::<Vec<_>>());
    }

    #[test]
    fn bounded_concurrency_batch_runner_chunks_respects_limit_and_preserves_order() {
        let cap = MAX_TARGETS_PER_EPHEMERAL_CORE;
        let count = 2 * cap + 3;
        let targets: Vec<ProbeTargetSpec> = (0..count)
            .map(|idx| {
                let name = format!("Node-{idx}");
                ProbeTargetSpec {
                    id: format!("manual:nd_{idx:02}"),
                    target_proxy_name: name.clone(),
                    proxies: vec![socks5_proxy(&name, "203.0.113.1", 1080, "pw", None)],
                    dns: None,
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

        assert_eq!(chunk_sizes, vec![cap, cap, 3]);
        assert_eq!(active_cores.load(Ordering::SeqCst), 0);
        assert_eq!(max_active_cores.load(Ordering::SeqCst), 1);
        assert!(peak_probes.load(Ordering::SeqCst) <= MAX_CONCURRENT_PROBE_REQUESTS);
        assert!(peak_probes.load(Ordering::SeqCst) >= 2);

        let expected: Vec<String> = (0..count)
            .map(|idx| format!("manual:nd_{idx:02}"))
            .collect();
        assert_eq!(results, expected);
    }

    fn find_policy<'a>(policy: &'a [(String, Vec<String>)], domain: &str) -> Option<&'a [String]> {
        policy
            .iter()
            .find(|(key, _)| key == domain)
            .map(|(_, servers)| servers.as_slice())
    }

    #[test]
    fn extract_probe_dns_config_inherits_policy_hosts_and_strips_unsafe_fields() {
        let profile_yaml = r#"
mode: rule
hosts:
  "edge.example.com": 198.51.100.10
  "cluster.example.com":
    - 198.51.100.11
    - 198.51.100.12
  "geosite:cn": 198.51.100.99
  "rule-set:direct": 198.51.100.98
  "node.+.example": 198.51.100.97
dns:
  enable: true
  listen: 127.0.0.1:5335
  enhanced-mode: fake-ip
  fake-ip-range: 198.18.0.1/16
  ipv6: true
  respect-rules: true
  prefer-h3: true
  default-nameserver:
    - system
    - 180.76.76.76
    - "2400:3200::1"
    - udp://192.0.2.53
    - tcp://192.0.2.53:53
    - tls://192.0.2.53:853
    - quic://192.0.2.53:853
    - https://doh.pub/dns-query
    - h3://192.0.2.53/dns-query
    - dhcp://eth99
    - 8.8.8.8#PROXY
  proxy-server-nameserver:
    - https://bootstrap.example.net/dns-query#DIRECT&h3=true
    - https://blocked.example.net/dns-query#PROXY
    - https://bypass.example.net/dns-query#skip-cert-verify=true%26RULES
    - https://bad-escape.example.net/dns-query#skip-cert-verify=true%zz
    - h3://192.0.2.53/dns-query
  nameserver:
    - https://direct.example.net/dns-query#skip-cert-verify=true&h3=true
    - https://proxied.example.net/dns-query#PROXY
    - https://via-rules.example.net/dns-query#RULES
    - rcode://refused
  proxy-server-nameserver-policy:
    "+.override.example.com":
      - https://doh-primary.example.net:2096/dns-query/11111111-2222-3333-4444-555555555555#skip-cert-verify=true
  nameserver-policy:
    "+.override.example.com":
      - https://doh-lower-priority.example.net/dns-query
    "+.sub.example.com":
      - https://doh1.example.net:2096/dns-query/aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee#skip-cert-verify=true
      - https://doh-proxy-only.example.net/dns-query#PROXY
    "+.multi-a.example.com,+.multi-b.example.com":
      - https://doh-multi.example.net/dns-query#DIRECT
    "geosite:cn,private":
      - 223.5.5.5
    "rule-set:direct,extra":
      - 223.5.5.5
    "node.+.example":
      - 192.0.2.53
    "+":
      - 192.0.2.53
    ".+.example":
      - 192.0.2.53
    "+.only-proxy.example.com":
      - https://8.8.8.8/dns-query#PROXY
    "+.encoded-rules.example.com":
      - https://192.0.2.53/dns-query#skip-cert-verify=true%26RULES
  fallback:
    - https://1.1.1.1/dns-query
  fallback-filter:
    geoip: true
    geoip-code: CN
proxies:
  - name: Node-Sub
    type: socks5
    server: node1.sub.example.com
    port: 1080
"#;

        let extracted = extract_probe_dns_config(profile_yaml);
        assert_eq!(
            extracted.default_nameserver,
            vec![
                "system",
                "180.76.76.76",
                "2400:3200::1",
                "udp://192.0.2.53",
                "tcp://192.0.2.53:53",
                "tls://192.0.2.53:853",
                "quic://192.0.2.53:853",
            ]
        );
        assert_eq!(
            extracted.proxy_server_nameserver,
            vec![
                "https://bootstrap.example.net/dns-query#DIRECT&h3=true",
                "https://direct.example.net/dns-query#skip-cert-verify=true&h3=true",
            ]
        );
        assert_eq!(extracted.prefer_h3, Some(true));
        assert_eq!(
            find_policy(
                &extracted.proxy_server_nameserver_policy,
                "+.override.example.com"
            ),
            Some(
                &[
                    "https://doh-primary.example.net:2096/dns-query/11111111-2222-3333-4444-555555555555#skip-cert-verify=true"
                        .to_owned()
                ][..]
            )
        );
        assert_eq!(
            find_policy(
                &extracted.proxy_server_nameserver_policy,
                "+.sub.example.com"
            ),
            Some(
                &[
                    "https://doh1.example.net:2096/dns-query/aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee#skip-cert-verify=true"
                        .to_owned()
                ][..]
            )
        );
        assert_eq!(
            find_policy(
                &extracted.proxy_server_nameserver_policy,
                "+.multi-a.example.com"
            ),
            Some(&["https://doh-multi.example.net/dns-query#DIRECT".to_owned()][..])
        );
        assert_eq!(
            find_policy(
                &extracted.proxy_server_nameserver_policy,
                "+.multi-b.example.com"
            ),
            Some(&["https://doh-multi.example.net/dns-query#DIRECT".to_owned()][..])
        );
        // Whole-key `geosite:cn,private` and `rule-set:direct,extra` MUST be
        // dropped completely (never turning `private` or `extra` into bare domains).
        for forbidden in [
            "geosite:cn",
            "private",
            "rule-set:direct",
            "extra",
            "node.+.example",
            "+",
            ".+.example",
            "+.only-proxy.example.com",
            "+.encoded-rules.example.com",
        ] {
            assert!(
                find_policy(&extracted.proxy_server_nameserver_policy, forbidden).is_none(),
                "forbidden policy key '{forbidden}' should have been stripped"
            );
        }
        assert_eq!(
            extracted.hosts.get("edge.example.com"),
            Some(&vec!["198.51.100.10".to_owned()])
        );
        assert_eq!(
            extracted.hosts.get("cluster.example.com"),
            Some(&vec![
                "198.51.100.11".to_owned(),
                "198.51.100.12".to_owned(),
            ])
        );
        assert!(!extracted.hosts.contains_key("geosite:cn"));
        assert!(!extracted.hosts.contains_key("rule-set:direct"));
        assert!(!extracted.hosts.contains_key("node.+.example"));

        let target = ProbeTargetSpec {
            id: "sub:airport:nd_1".to_owned(),
            target_proxy_name: "Node-Sub".to_owned(),
            proxies: vec![socks5_proxy(
                "Node-Sub",
                "node1.sub.example.com",
                1080,
                "pw",
                None,
            )],
            dns: Some(extracted),
        };
        let plan = build_ephemeral_probe_yaml(&[target]).unwrap();
        let doc: serde_yaml::Value = serde_yaml::from_str(&plan.yaml).unwrap();

        // Hard isolation invariants MUST hold regardless of profile DNS fields.
        assert_eq!(doc["geodata-mode"].as_bool(), Some(false));
        assert_eq!(doc["dns"]["enable"].as_bool(), Some(true));
        assert_eq!(doc["dns"]["enhanced-mode"].as_str(), Some("redir-host"));
        assert_eq!(doc["dns"]["ipv6"].as_bool(), Some(false));
        assert_eq!(doc["dns"]["use-hosts"].as_bool(), Some(true));
        assert_eq!(doc["dns"]["prefer-h3"].as_bool(), Some(true));
        assert!(doc["dns"].get("listen").is_none());
        assert!(doc["dns"].get("respect-rules").is_none());
        assert!(doc["dns"].get("fallback").is_none());
        assert!(doc["dns"].get("fallback-filter").is_none());
        assert!(doc["dns"].get("fake-ip-range").is_none());
        assert_eq!(
            doc["dns"]["nameserver"]
                .as_sequence()
                .unwrap()
                .iter()
                .filter_map(serde_yaml::Value::as_str)
                .collect::<Vec<_>>(),
            vec!["system"]
        );

        let default_ns: Vec<&str> = doc["dns"]["default-nameserver"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        assert_eq!(
            default_ns,
            vec![
                "system",
                "180.76.76.76",
                "2400:3200::1",
                "udp://192.0.2.53",
                "tcp://192.0.2.53:53",
                "tls://192.0.2.53:853",
                "quic://192.0.2.53:853",
                "223.5.5.5",
                "119.29.29.29",
            ]
        );

        let proxy_ns: Vec<&str> = doc["dns"]["proxy-server-nameserver"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        assert_eq!(
            proxy_ns,
            vec![
                "https://bootstrap.example.net/dns-query#DIRECT&h3=true",
                "https://direct.example.net/dns-query#skip-cert-verify=true&h3=true",
                "system",
                "https://223.5.5.5/dns-query",
                "https://doh.pub/dns-query",
            ]
        );

        let policy = doc["dns"]["proxy-server-nameserver-policy"]
            .as_mapping()
            .unwrap();
        assert_eq!(
            policy
                .get(yaml_key("+.sub.example.com"))
                .and_then(serde_yaml::Value::as_str),
            Some(
                "https://doh1.example.net:2096/dns-query/aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee#skip-cert-verify=true"
            )
        );
        // `proxy-server-nameserver-policy` entry comes AFTER `nameserver-policy`
        // entries so it wins in Mihomo's last-writer-wins domain trie.
        let policy_keys: Vec<&str> = policy
            .keys()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        assert_eq!(
            policy_keys,
            vec![
                "+.sub.example.com",
                "+.multi-a.example.com",
                "+.multi-b.example.com",
                "+.override.example.com",
            ]
        );
        assert_eq!(
            doc["hosts"]["edge.example.com"].as_str(),
            Some("198.51.100.10")
        );
        assert_eq!(
            doc["hosts"]["cluster.example.com"]
                .as_sequence()
                .unwrap()
                .iter()
                .filter_map(serde_yaml::Value::as_str)
                .collect::<Vec<_>>(),
            vec!["198.51.100.11", "198.51.100.12"]
        );
    }

    #[test]
    fn probe_dns_override_replaces_dns_fields_while_preserving_profile_hosts() {
        let profile_yaml = r#"
hosts:
  "static.example.com": 198.51.100.55
dns:
  enable: true
  nameserver-policy:
    "+.old.example.com": https://old-doh.example.net/dns-query
"#;
        let base = extract_probe_dns_config(profile_yaml);
        let override_dns_yaml = r#"
enable: true
listen: 127.0.0.1:5335
enhanced-mode: fake-ip
respect-rules: true
nameserver:
  - https://custom-override.example.net/dns-query#DIRECT
nameserver-policy:
  "+.new.example.com": https://override-doh.example.net:2096/dns-query/deadbeef-1111-2222-3333-444455556666#skip-cert-verify=true
"#;
        let overlaid = base.with_dns_override(override_dns_yaml);
        assert!(
            find_policy(
                &overlaid.proxy_server_nameserver_policy,
                "+.old.example.com"
            )
            .is_none()
        );
        assert!(
            find_policy(
                &overlaid.proxy_server_nameserver_policy,
                "+.new.example.com"
            )
            .is_some()
        );
        assert_eq!(
            overlaid.proxy_server_nameserver,
            vec!["https://custom-override.example.net/dns-query#DIRECT"]
        );
        // Profile top-level hosts are preserved across DNS override.
        assert_eq!(
            overlaid.hosts.get("static.example.com"),
            Some(&vec!["198.51.100.55".to_owned()])
        );

        let standalone = extract_probe_dns_override(override_dns_yaml);
        assert!(
            find_policy(
                &standalone.proxy_server_nameserver_policy,
                "+.new.example.com"
            )
            .is_some()
        );
        assert!(standalone.hosts.is_empty());

        let disabled = extract_probe_dns_override("enable: false\nnameserver:\n  - 1.1.1.1\n");
        assert!(disabled.is_empty());
    }

    #[test]
    fn doh_url_path_uuid_and_query_tokens_are_redacted_before_truncation() {
        let private_uuid = "9f8e7d6c-5b4a-3210-fedc-ba9876543210";
        let private_doh = format!(
            "https://doh.example.net:2096/dns-query/{private_uuid}?token=topsecret99#skip-cert-verify=true"
        );
        let dns = extract_probe_dns_config(&format!(
            "dns:\n  enable: true\n  nameserver-policy:\n    '+.sub.example.com': '{private_doh}'\n"
        ));
        let target = ProbeTargetSpec {
            id: "sub:airport:nd_secret".to_owned(),
            target_proxy_name: "Node-Secret".to_owned(),
            proxies: vec![socks5_proxy(
                "Node-Secret",
                "203.0.113.1",
                1080,
                "pw1",
                None,
            )],
            dns: Some(dns),
        };

        let secrets = collect_proxy_secrets(&[target]);
        assert!(secrets.iter().any(|s| s == private_uuid));
        assert!(secrets.iter().any(|s| s == "topsecret99"));

        // Verify both full URL form and bare UUID token form are scrubbed before truncation.
        let stdout = CapturedPipeOutput {
            bytes: format!(
                "level=error msg=\"failed to dial {private_doh}\"\nlevel=error msg=\"bad token {private_uuid} topsecret99\"\n"
            )
            .into_bytes(),
            truncated: false,
        };
        let redacted = redact_probe_output(
            &stdout,
            &CapturedPipeOutput::default(),
            "vp-user",
            "vp-pass",
            &secrets,
        );
        assert!(!redacted.contains(private_uuid));
        assert!(!redacted.contains("topsecret99"));
        assert!(redacted.contains("https://doh.example.net:2096/[REDACTED]"));
        assert!(redacted.contains("[REDACTED]"));

        // Verify boundary straddling truncation never leaks a partial UUID prefix.
        let mut pad = vec![b'x'; MAX_STDERR_BYTES - 12];
        pad.extend_from_slice(format!("id={private_uuid}").as_bytes());
        let boundary_out = CapturedPipeOutput {
            bytes: pad,
            truncated: false,
        };
        let redacted_boundary = redact_probe_output(
            &boundary_out,
            &CapturedPipeOutput::default(),
            "vp-user",
            "vp-pass",
            &secrets,
        );
        assert!(!redacted_boundary.contains("9f8e7d6c"));
        assert!(!redacted_boundary.contains(private_uuid));
        assert!(redacted_boundary.len() <= MAX_STDERR_BYTES);
    }

    #[test]
    fn ipv6_doh_url_with_dotdot_and_bad_escape_is_fully_redacted_in_startup_errors() {
        let ipv6_uuid = "12345678-9abc-def0-1234-56789abcdef0";
        let tricky_ipv6_url = format!(
            "https://[::1]:2096/dns-query/{ipv6_uuid}/../dns-query#skip-cert-verify=true%zz"
        );
        let clean_ipv6_url =
            format!("https://[2001:db8::1]:2096/dns-query/{ipv6_uuid}#skip-cert-verify=true");
        // Even if a caller supplies an un-sanitized raw IPv6 DoH URL directly in
        // `ProbeDnsConfig`, secret collection MUST capture the raw path UUID
        // before WHATWG normalization collapses `/<UUID>/../`.
        let raw_dns = ProbeDnsConfig {
            proxy_server_nameserver_policy: vec![
                (
                    "+.ipv6-tricky.example".to_owned(),
                    vec![tricky_ipv6_url.clone()],
                ),
                (
                    "+.ipv6-clean.example".to_owned(),
                    vec![clean_ipv6_url.clone()],
                ),
            ],
            ..ProbeDnsConfig::default()
        };
        let target = ProbeTargetSpec {
            id: "sub:ipv6:nd_1".to_owned(),
            target_proxy_name: "Node-IPv6".to_owned(),
            proxies: vec![socks5_proxy("Node-IPv6", "203.0.113.1", 1080, "pw", None)],
            dns: Some(raw_dns),
        };
        let secrets = collect_proxy_secrets(std::slice::from_ref(&target));
        assert!(secrets.iter().any(|s| s == ipv6_uuid));

        let mihomo_error = format!(
            "time=\"2026-12-30T20:00:00+08:00\" level=fatal msg=\"parse \\\"{tricky_ipv6_url}\\\": invalid URL escape \\\"%zz\\\"\"\n[{clean_ipv6_url}] bare={ipv6_uuid}\n"
        );
        let redacted = redact_probe_output(
            &CapturedPipeOutput {
                bytes: mihomo_error.into_bytes(),
                truncated: false,
            },
            &CapturedPipeOutput::default(),
            "vp-user",
            "vp-pass",
            &secrets,
        );
        assert!(
            !redacted.contains(ipv6_uuid),
            "IPv6 DoH UUID leaked in redacted output: {redacted}"
        );
        assert!(redacted.contains("https://[::1]:2096/[REDACTED]"));
        assert!(redacted.contains("[https://[2001:db8::1]:2096/[REDACTED]#skip-cert-verify=true]"));

        // Also verify premature-exit spawn path with a real fake binary echoing the IPv6 URL.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let root = TestDir::new("ipv6-doh-startup-error");
            let compiled = root.0.join("compiled");
            let script = root.0.join("fake-mihomo-ipv6.sh");
            fs::write(
                &script,
                format!(
                    "#!/bin/sh\nprintf 'level=fatal msg=\"parse \\\"%s\\\": failed %s\"\\n' '{}' '{}'\nexit 1\n",
                    clean_ipv6_url, ipv6_uuid
                ),
            )
            .unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

            let err = EphemeralProbeCore::spawn_with_timeout(
                &script,
                &compiled,
                &[target],
                Duration::from_secs(2),
            )
            .unwrap_err();
            assert_eq!(err.code, ErrorCode::CoreUnavailable);
            assert!(
                !err.message.contains(ipv6_uuid),
                "IPv6 DoH UUID leaked in spawn error: {}",
                err.message
            );
            assert!(
                err.message
                    .contains("https://[2001:db8::1]:2096/[REDACTED]")
            );
        }
    }

    #[test]
    fn policy_insertion_order_is_preserved_in_yaml_and_fingerprint() {
        // In Mihomo's domain trie, `+.edge.example` writes both `edge.example`
        // and `.edge.example` with last-writer-wins semantics, so swapping the
        // two entries changes which resolver serves `node.edge.example`.
        let yaml_order_a = r#"
dns:
  enable: true
  nameserver-policy:
    "+.edge.example": 192.0.2.53
    ".edge.example": 192.0.2.54
"#;
        let yaml_order_b = r#"
dns:
  enable: true
  nameserver-policy:
    ".edge.example": 192.0.2.54
    "+.edge.example": 192.0.2.53
"#;
        let dns_a = extract_probe_dns_config(yaml_order_a);
        let dns_b = extract_probe_dns_config(yaml_order_b);

        assert_ne!(
            dns_a.fingerprint(),
            dns_b.fingerprint(),
            "swapping overlapping wildcard policies MUST yield distinct DNS fingerprints"
        );

        let make_target = |id: &str, dns: ProbeDnsConfig| ProbeTargetSpec {
            id: id.to_owned(),
            target_proxy_name: id.to_owned(),
            proxies: vec![socks5_proxy(id, "203.0.113.1", 1080, "pw", None)],
            dns: Some(dns),
        };
        let target_a = make_target("OrderA", dns_a);
        let target_b = make_target("OrderB", dns_b);

        let plan_a = build_ephemeral_probe_yaml(std::slice::from_ref(&target_a)).unwrap();
        let plan_b = build_ephemeral_probe_yaml(std::slice::from_ref(&target_b)).unwrap();
        let doc_a: serde_yaml::Value = serde_yaml::from_str(&plan_a.yaml).unwrap();
        let doc_b: serde_yaml::Value = serde_yaml::from_str(&plan_b.yaml).unwrap();

        let keys_a: Vec<&str> = doc_a["dns"]["proxy-server-nameserver-policy"]
            .as_mapping()
            .unwrap()
            .keys()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        let keys_b: Vec<&str> = doc_b["dns"]["proxy-server-nameserver-policy"]
            .as_mapping()
            .unwrap()
            .keys()
            .filter_map(serde_yaml::Value::as_str)
            .collect();
        assert_eq!(keys_a, vec!["+.edge.example", ".edge.example"]);
        assert_eq!(keys_b, vec![".edge.example", "+.edge.example"]);

        // Batch runner MUST isolate the two orders into separate ephemeral cores.
        let mut spawned: Vec<Vec<String>> = Vec::new();
        let results = run_probe_batch_with_spawner(
            &[target_a, target_b],
            MAX_TARGETS_PER_EPHEMERAL_CORE,
            MAX_CONCURRENT_PROBE_REQUESTS,
            |chunk| {
                spawned.push(chunk.iter().map(|s| s.id.clone()).collect());
                let endpoints = chunk
                    .iter()
                    .enumerate()
                    .map(|(i, s)| ProbeEndpoint {
                        target_id: s.id.clone(),
                        proxy_url: format!("http://u:p@127.0.0.1:{}", 32000 + i),
                        listen_port: 32000 + i as u16,
                    })
                    .collect();
                Ok(((), endpoints))
            },
            |ep| ep.target_id.clone(),
        )
        .unwrap();
        assert_eq!(
            spawned,
            vec![vec!["OrderA".to_owned()], vec!["OrderB".to_owned()]]
        );
        assert_eq!(results, vec!["OrderA", "OrderB"]);
    }

    #[test]
    fn batch_runner_groups_by_dns_fingerprint_and_preserves_input_order() {
        let dns_a = extract_probe_dns_config(
            "dns:\n  enable: true\n  nameserver-policy:\n    '+.shared.example.com': https://doh-a.example.net/dns-query\n",
        );
        let dns_b = extract_probe_dns_config(
            "dns:\n  enable: true\n  nameserver-policy:\n    '+.shared.example.com': https://doh-b.example.net/dns-query\n",
        );
        assert_ne!(dns_a.fingerprint(), dns_b.fingerprint());
        assert_eq!(
            dns_config_fingerprint(None),
            dns_config_fingerprint(Some(&ProbeDnsConfig::default()))
        );

        let make_target = |id: &str, dns: Option<ProbeDnsConfig>| ProbeTargetSpec {
            id: id.to_owned(),
            target_proxy_name: id.to_owned(),
            proxies: vec![socks5_proxy(id, "203.0.113.1", 1080, "pw", None)],
            dns,
        };

        // Interleaved: [A0, B0, Base0, A1, B1, A2, Base1]
        let targets = vec![
            make_target("A0", Some(dns_a.clone())),
            make_target("B0", Some(dns_b.clone())),
            make_target("Base0", None),
            make_target("A1", Some(dns_a.clone())),
            make_target("B1", Some(dns_b)),
            make_target("A2", Some(dns_a)),
            make_target("Base1", Some(ProbeDnsConfig::default())),
        ];

        let mut spawned_groups: Vec<Vec<String>> = Vec::new();
        let results = run_probe_batch_with_spawner(
            &targets,
            MAX_TARGETS_PER_EPHEMERAL_CORE,
            MAX_CONCURRENT_PROBE_REQUESTS,
            |chunk| {
                // Every target within a spawned chunk MUST share the same DNS fingerprint.
                let first_fp = dns_config_fingerprint(chunk[0].dns.as_ref());
                assert!(
                    chunk
                        .iter()
                        .all(|spec| dns_config_fingerprint(spec.dns.as_ref()) == first_fp)
                );
                spawned_groups.push(chunk.iter().map(|spec| spec.id.clone()).collect());
                let endpoints: Vec<ProbeEndpoint> = chunk
                    .iter()
                    .enumerate()
                    .map(|(i, spec)| ProbeEndpoint {
                        target_id: spec.id.clone(),
                        proxy_url: format!("http://u:p@127.0.0.1:{}", 31000 + i),
                        listen_port: 31000 + i as u16,
                    })
                    .collect();
                Ok(((), endpoints))
            },
            |endpoint| format!("ok:{}", endpoint.target_id),
        )
        .unwrap();

        // Grouped into 3 cores (A, B, Baseline) in deterministic first-seen order.
        assert_eq!(
            spawned_groups,
            vec![
                vec!["A0".to_owned(), "A1".to_owned(), "A2".to_owned()],
                vec!["B0".to_owned(), "B1".to_owned()],
                vec!["Base0".to_owned(), "Base1".to_owned()],
            ]
        );
        // Output strictly preserves original input order.
        assert_eq!(
            results,
            vec![
                "ok:A0", "ok:B0", "ok:Base0", "ok:A1", "ok:B1", "ok:A2", "ok:Base1",
            ]
        );
    }
}
