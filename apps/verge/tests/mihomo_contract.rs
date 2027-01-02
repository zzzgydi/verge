use std::{
    env, fs,
    io::Write,
    net::{SocketAddr, TcpListener},
    path::{Path, PathBuf},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use verge::domain::ErrorCode;
use verge::mihomo::{
    CoreSupervisor, MihomoClient, MihomoConfig, RealtimeEvent, RealtimeOptions,
    RealtimeSubscription, RealtimeTopic, RunMode, SidecarManifest, TcpControllerTransport,
};

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = env::temp_dir().join(format!(
            "verge-mihomo-contract-{}-{nonce}",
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

fn available_controller() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap()
}

fn write_config(path: &Path, controller: SocketAddr, mixed_port: u16, secret: &str) {
    fs::write(
        path,
        format!(
            "mixed-port: {mixed_port}\nexternal-controller: {controller}\nsecret: {secret}\nmode: rule\nlog-level: debug\nipv6: false\nproxies:\n  - name: dead-local\n    type: http\n    server: 127.0.0.1\n    port: 9\nproxy-groups:\n  - name: contract\n    type: select\n    proxies: [dead-local, DIRECT]\nrules:\n  - MATCH,contract\n"
        ),
    )
    .unwrap();
}

fn wait_for_event(
    name: &str,
    subscription: &RealtimeSubscription,
    matches: impl Fn(&RealtimeEvent) -> bool,
) -> RealtimeEvent {
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    let mut observed = Vec::new();
    while std::time::Instant::now() < deadline {
        for event in subscription.drain() {
            if matches(&event) {
                return event;
            }
            observed.push(event);
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("Mihomo {name} event did not arrive; observed: {observed:?}");
}

#[test]
#[ignore = "requires MIHOMO_BIN pointing to the pinned sidecar"]
fn pinned_mihomo_process_and_rest_contract() {
    let binary = PathBuf::from(env::var_os("MIHOMO_BIN").expect("MIHOMO_BIN is required"));
    let manifest = SidecarManifest::load(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/mihomo/manifest.json"),
    )
    .unwrap();
    manifest
        .target("aarch64-apple-darwin")
        .unwrap()
        .verify_executable(&binary)
        .unwrap();
    let directory = TestDir::new();
    let controller = available_controller();
    let mixed_port = available_controller().port();
    let secret = "verge-contract-secret";
    let config_path = directory.0.join("config.yaml");
    write_config(&config_path, controller, mixed_port, secret);

    let settings = MihomoConfig {
        binary,
        working_dir: directory.0.clone(),
        controller,
        secret: secret.into(),
        max_restarts: 1,
        restart_backoff: Duration::from_millis(10),
        stop_timeout: Duration::from_secs(2),
        log_capacity: 100,
    };
    let mut supervisor = CoreSupervisor::new(settings, config_path.clone()).unwrap();
    let invalid = directory.0.join("invalid.yaml");
    fs::write(&invalid, "- invalid-root\n").unwrap();
    assert_eq!(
        supervisor.validate_candidate(&invalid).unwrap_err().code,
        ErrorCode::CoreRejectedConfig
    );
    supervisor.start().unwrap();

    let transport =
        TcpControllerTransport::new(controller, secret, Duration::from_secs(1)).unwrap();
    let mut client = MihomoClient::new(transport);
    let version = (0..50)
        .find_map(|_| match client.version() {
            Ok(version) => Some(version),
            Err(_) => {
                thread::sleep(Duration::from_millis(20));
                None
            }
        })
        .expect("Mihomo controller did not become ready");
    assert_eq!(version, format!("v{}", manifest.version));

    let realtime_options = RealtimeOptions {
        connect_timeout: Duration::from_secs(1),
        read_timeout: Duration::from_millis(50),
        initial_backoff: Duration::from_millis(20),
        max_backoff: Duration::from_millis(100),
        buffer_capacity: 32,
    };
    let mut traffic = RealtimeSubscription::spawn(
        controller,
        secret,
        RealtimeTopic::Traffic,
        realtime_options.clone(),
    )
    .unwrap();
    let mut memory = RealtimeSubscription::spawn(
        controller,
        secret,
        RealtimeTopic::Memory,
        realtime_options.clone(),
    )
    .unwrap();
    let mut connections = RealtimeSubscription::spawn(
        controller,
        secret,
        RealtimeTopic::Connections,
        realtime_options.clone(),
    )
    .unwrap();
    let mut logs =
        RealtimeSubscription::spawn(controller, secret, RealtimeTopic::Logs, realtime_options)
            .unwrap();

    assert_eq!(client.mode().unwrap(), RunMode::Rule);
    client.set_mode(RunMode::Global).unwrap();
    assert_eq!(client.mode().unwrap(), RunMode::Global);
    client.set_mode(RunMode::Rule).unwrap();
    thread::sleep(Duration::from_millis(100));
    let mut proxy = std::net::TcpStream::connect(("127.0.0.1", mixed_port)).unwrap();
    proxy
        .write_all(b"GET http://example.invalid/ HTTP/1.1\r\nHost: example.invalid\r\n\r\n")
        .unwrap();

    wait_for_event("traffic", &traffic, |event| {
        matches!(event, RealtimeEvent::Traffic(_))
    });
    wait_for_event("memory", &memory, |event| {
        matches!(event, RealtimeEvent::Memory(_))
    });
    wait_for_event("connections", &connections, |event| {
        matches!(event, RealtimeEvent::Connections(_))
    });
    wait_for_event("logs", &logs, |event| {
        matches!(event, RealtimeEvent::Log(_))
    });

    traffic.stop();
    memory.stop();
    connections.stop();
    logs.drain();
    let yaml = fs::read_to_string(&config_path)
        .unwrap()
        .replace("log-level: debug", "log-level: info");
    fs::write(&config_path, yaml).unwrap();
    supervisor.apply_config(&config_path).unwrap();
    for _ in 0..50 {
        if client.log_level().ok().as_deref() == Some("info") {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(client.log_level().unwrap(), "info");
    thread::sleep(Duration::from_millis(250));
    logs.drain();
    let mut proxy = std::net::TcpStream::connect(("127.0.0.1", mixed_port)).unwrap();
    proxy
        .write_all(b"GET http://example.invalid/ HTTP/1.1\r\nHost: example.invalid\r\n\r\n")
        .unwrap();
    let event = wait_for_event("info-level logs after restart", &logs, |event| {
        matches!(event, RealtimeEvent::Log(_))
    });
    assert!(matches!(event, RealtimeEvent::Log(log) if log.level != "debug"));
    thread::sleep(Duration::from_millis(100));
    assert!(
        logs.drain()
            .iter()
            .all(|event| !matches!(event, RealtimeEvent::Log(log) if log.level == "debug"))
    );
    logs.stop();

    supervisor.stop().unwrap();
}

#[test]
#[ignore = "requires MIHOMO_BIN pointing to the pinned sidecar"]
fn pinned_mihomo_validates_phase2_proxy_node_and_chain_provider_contract() {
    let binary = PathBuf::from(env::var_os("MIHOMO_BIN").expect("MIHOMO_BIN is required"));
    let directory = TestDir::new();
    let controller = available_controller();
    let secret = "verge-p2-contract";

    // Create a local file provider referenced by `proxy-providers.hk-provider`.
    let mihomo_work_dir = directory.0.join("runtime/mihomo");
    fs::create_dir_all(&mihomo_work_dir).unwrap();
    fs::write(
        mihomo_work_dir.join("hk-provider.yaml"),
        "proxies:\n  - name: HK-IEPL-01\n    type: socks5\n    server: 127.0.0.1\n    port: 1089\n",
    )
    .unwrap();

    let mut store = verge::config::FileProfileStore::open(&directory.0).unwrap();
    let profile_id = verge::domain::ProfileId::parse("p2_contract").unwrap();
    let source_yaml = r#"mixed-port: 7897
mode: rule
log-level: info
ipv6: false
proxies:
  - name: Entry-JP
    type: ss
    server: 198.51.100.1
    port: 8388
    cipher: aes-128-gcm
    password: entry-password
  - name: Static-Landing
    type: socks5
    server: 198.51.100.2
    port: 1080
proxy-providers:
  hk-provider:
    type: file
    path: ./hk-provider.yaml
proxy-groups:
  - name: Proxy
    type: select
    proxies:
      - Entry-JP
      - Static-Landing
      - DIRECT
    use:
      - hk-provider
rules:
  - MATCH,Proxy
"#;
    store
        .import(
            verge::domain::Profile {
                id: profile_id.clone(),
                name: "P2 Contract".into(),
                source: verge::domain::ProfileSource::Local,
                update_policy: verge::domain::UpdatePolicy::Manual,
                updated_at: 100,
                next_update_at: None,
                consecutive_failures: 0,
                subscription: Default::default(),
                last_error: None,
                user_agent: None,
            },
            source_yaml,
        )
        .unwrap();
    store.select(&profile_id).unwrap();

    let imported = verge::config::parse_proxy_uri(
        "socks5://home_u:home-pass-v1@104.28.41.91:1080?udp=true#US%20Home",
    )
    .unwrap();
    let manual = store
        .upsert_manual_node(imported.into(), None, 100)
        .unwrap();

    let pipeline_yaml = format!(
        r#"version: 1
steps:
  - id: stp-pool
    name: Manual Pool Exit
    enabled: true
    op: proxy-node
    with:
      target:
        node-id: '{node_id}'
      dialer: Entry-JP
      groups:
        - Proxy
  - id: stp-static
    name: Chain Static Exit
    enabled: true
    op: proxy-node
    with:
      target:
        proxy: Static-Landing
      dialer: Entry-JP
  - id: stp-inline
    name: Inline Exit
    enabled: true
    op: proxy-node
    with:
      target:
        inline:
          type: socks5
          server: 203.0.113.20
          port: 1080
          udp: true
      alias: Inline-Exit
      dialer: Entry-JP
      groups:
        - Proxy
  - id: stp-uri
    name: URI Exit
    enabled: true
    op: proxy-node
    with:
      target:
        uri: "ss://YWVzLTEyOC1nY206dXJpLXBhc3M@203.0.113.21:8388#URI-SS-Exit"
      dialer: Entry-JP
      groups:
        - Proxy
  - id: stp-chain-provider
    name: Conditional Provider Chain
    enabled: true
    op: chain-provider
    with:
      provider: hk-provider
      dialer: Entry-JP
      override-expr: 'select(.name | contains("IEPL")) | .["dialer-proxy"] = "Entry-JP"'
"#,
        node_id = manual.node_id
    );
    store
        .set_profile_merge_yaml(&profile_id, &pipeline_yaml)
        .unwrap();

    let runtime_path = store
        .materialize_runtime(&profile_id, controller, secret)
        .unwrap();

    let settings = MihomoConfig {
        binary,
        working_dir: mihomo_work_dir,
        controller,
        secret: secret.into(),
        max_restarts: 1,
        restart_backoff: Duration::from_millis(10),
        stop_timeout: Duration::from_secs(2),
        log_capacity: 64,
    };
    let supervisor = CoreSupervisor::new(settings, runtime_path.clone()).unwrap();
    supervisor
        .validate_candidate(&runtime_path)
        .expect("Mihomo -t must accept compiled dialer-proxy and provider override-expr");

    // Rotate manual node password preserving node_id, re-materialize, and re-validate with Mihomo -t.
    let rotated_import =
        verge::config::parse_proxy_uri("socks5://home_u:home-pass-v2@104.28.41.91:1080?udp=true")
            .unwrap();
    store
        .upsert_manual_node(
            verge::config::UpsertManualNodeInput {
                node_id: Some(manual.node_id.clone()),
                display_name: Some("US Home".into()),
                hidden: None,
                tags: None,
                proxy: serde_yaml::Value::Mapping(rotated_import.proxy),
            },
            Some(manual.updated_at as u64 - 99),
            200,
        )
        .unwrap();
    let runtime_v2 = store
        .materialize_runtime(&profile_id, controller, secret)
        .unwrap();
    let rendered_v2 = fs::read_to_string(&runtime_v2).unwrap();
    assert!(rendered_v2.contains("home-pass-v2"));
    assert!(rendered_v2.contains("override-expr:"));
    assert!(rendered_v2.contains("contains(\"IEPL\")"));
    supervisor
        .validate_candidate(&runtime_v2)
        .expect("Mihomo -t must accept rotated manual node config");
}

fn resolve_contract_mihomo_binary() -> Option<PathBuf> {
    if let Some(explicit) = env::var_os("MIHOMO_BIN") {
        let path = PathBuf::from(explicit);
        assert!(
            path.is_file(),
            "MIHOMO_BIN was set to non-existent binary: {}",
            path.display()
        );
        return Some(path);
    }
    let target = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "aarch64-apple-darwin"
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        "x86_64-apple-darwin"
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        "x86_64-pc-windows-msvc"
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "x86_64-unknown-linux-gnu"
    } else {
        return None;
    };
    let bin_name = if cfg!(windows) {
        "verge-mihomo.exe"
    } else {
        "verge-mihomo"
    };
    let cached = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.cache/mihomo")
        .join(target)
        .join(bin_name);
    cached.is_file().then_some(cached)
}

#[test]
fn real_mihomo_rejection_includes_the_cause_without_echoing_the_rule() {
    let Some(binary) = resolve_contract_mihomo_binary() else {
        return;
    };
    let dir = TestDir::new();
    let candidate = dir.0.join("candidate.yaml");
    fs::write(
        &candidate,
        "rules: ['INVALID-RULE,private.invalid,DIRECT']\n",
    )
    .unwrap();
    let error = verge::mihomo::validate_config_file(&binary, &dir.0, &candidate).unwrap_err();
    assert_eq!(error.code, ErrorCode::CoreRejectedConfig);
    assert!(error.message.contains("rules[0]"));
    assert!(error.message.contains("unsupported rule type"));
    assert!(!error.message.contains("private.invalid"));
    assert!(!error.message.contains("candidate.yaml"));
}

#[test]
fn real_mihomo_validates_ephemeral_probe_yaml_contract() {
    let Some(binary) = resolve_contract_mihomo_binary() else {
        eprintln!(
            "skipping real_mihomo_validates_ephemeral_probe_yaml_contract: no MIHOMO_BIN or .cache/mihomo binary found"
        );
        return;
    };

    let socks5 = |name: &str, server: &str, port: u16, password: &str, dialer: Option<&str>| {
        let mut map = serde_yaml::Mapping::new();
        map.insert("name".into(), name.into());
        map.insert("type".into(), "socks5".into());
        map.insert("server".into(), server.into());
        map.insert("port".into(), serde_yaml::Value::Number(port.into()));
        map.insert("username".into(), "probe_user".into());
        map.insert("password".into(), password.into());
        map.insert("udp".into(), serde_yaml::Value::Bool(true));
        if let Some(dialer_name) = dialer {
            map.insert("dialer-proxy".into(), dialer_name.into());
        }
        map
    };

    // Target 1: direct standalone manual SOCKS5 node.
    let direct_target = verge::mihomo::probe::ProbeTargetSpec {
        id: "manual:nd_direct".into(),
        target_proxy_name: "Direct-US".into(),
        proxies: vec![socks5(
            "Direct-US",
            "198.51.100.10",
            1080,
            "pass-direct",
            None,
        )],
        dns: None,
    };

    // Target 2: 2-hop chained node (Landing -> Relay-JP).
    let relay_jp = socks5("Relay-JP", "198.51.100.20", 1080, "pass-relay", None);
    let chained_target = verge::mihomo::probe::ProbeTargetSpec {
        id: "manual:nd_chained".into(),
        target_proxy_name: "US-Home".into(),
        proxies: vec![
            socks5(
                "US-Home",
                "203.0.113.40",
                1081,
                "pass-home",
                Some("Relay-JP"),
            ),
            relay_jp,
        ],
        dns: None,
    };

    // Target 3: colliding proxy name with distinct server & SS protocol, proving
    // disambiguated listener->proxy bindings pass real `verge-mihomo -t`.
    let mut ss_proxy = serde_yaml::Mapping::new();
    ss_proxy.insert("name".into(), "US-Home".into());
    ss_proxy.insert("type".into(), "ss".into());
    ss_proxy.insert("server".into(), "203.0.113.99".into());
    ss_proxy.insert("port".into(), serde_yaml::Value::Number(8388u16.into()));
    ss_proxy.insert("cipher".into(), "aes-128-gcm".into());
    ss_proxy.insert("password".into(), "pass-ss-collision".into());
    let sub_target = verge::mihomo::probe::ProbeTargetSpec {
        id: "sub:airport:fp_collision".into(),
        target_proxy_name: "US-Home".into(),
        proxies: vec![ss_proxy],
        dns: None,
    };

    let plan = verge::mihomo::probe::build_ephemeral_probe_yaml(&[
        direct_target,
        chained_target,
        sub_target,
    ])
    .expect("build_ephemeral_probe_yaml must succeed for multi-target chained batch");
    assert_eq!(plan.endpoints.len(), 3);
    assert!(plan.yaml.contains("MATCH,REJECT"));
    assert!(plan.yaml.contains("dialer-proxy: Relay-JP"));
    assert!(plan.yaml.contains("listen: 127.0.0.1"));
    assert!(plan.yaml.contains("users:"));
    let parsed_probe: serde_yaml::Value =
        serde_yaml::from_str(&plan.yaml).expect("probe YAML must parse");
    assert_eq!(parsed_probe["log-level"].as_str(), Some("warning"));
    assert_eq!(parsed_probe["ipv6"].as_bool(), Some(true));
    assert_eq!(parsed_probe["dns"]["enable"].as_bool(), Some(true));
    assert_eq!(
        parsed_probe["dns"]["enhanced-mode"].as_str(),
        Some("redir-host")
    );
    assert_eq!(parsed_probe["dns"]["ipv6"].as_bool(), Some(false));
    assert!(parsed_probe["dns"].get("listen").is_none());
    assert_eq!(
        parsed_probe["dns"]["default-nameserver"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect::<Vec<_>>(),
        vec!["system", "223.5.5.5", "119.29.29.29"]
    );
    assert_eq!(
        parsed_probe["dns"]["proxy-server-nameserver"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect::<Vec<_>>(),
        vec![
            "system",
            "https://223.5.5.5/dns-query",
            "https://doh.pub/dns-query",
        ]
    );
    assert_eq!(
        parsed_probe["dns"]["nameserver"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect::<Vec<_>>(),
        vec!["system"]
    );

    let dir = TestDir::new();
    let probe_yaml_path = dir.0.join("probe.yaml");
    fs::write(&probe_yaml_path, &plan.yaml).unwrap();

    // Run real `verge-mihomo -t -d <dir> -f <probe.yaml>` directly!
    let output = std::process::Command::new(&binary)
        .arg("-t")
        .arg("-d")
        .arg(&dir.0)
        .arg("-f")
        .arg(&probe_yaml_path)
        .output()
        .expect("failed to execute real verge-mihomo -t");
    assert!(
        output.status.success(),
        "real verge-mihomo -t rejected ephemeral probe YAML:\nstdout: {}\nstderr: {}\nyaml:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
        plan.yaml
    );

    // Also verify real `EphemeralProbeCore::spawn` brings up all 3 authenticated
    // loopback listeners cleanly and RAII Drop kills the child + removes the probe-* dir.
    let compiled_dir = dir.0.join("compiled");
    let core = verge::mihomo::probe::EphemeralProbeCore::spawn(
        &binary,
        &compiled_dir,
        &[
            verge::mihomo::probe::ProbeTargetSpec {
                id: "manual:nd_live_1".into(),
                target_proxy_name: "Direct-US".into(),
                proxies: vec![socks5(
                    "Direct-US",
                    "198.51.100.10",
                    1080,
                    "pass-direct",
                    None,
                )],
                dns: None,
            },
            verge::mihomo::probe::ProbeTargetSpec {
                id: "manual:nd_live_2".into(),
                target_proxy_name: "US-Home".into(),
                proxies: vec![
                    socks5(
                        "US-Home",
                        "203.0.113.40",
                        1081,
                        "pass-home",
                        Some("Relay-JP"),
                    ),
                    socks5("Relay-JP", "198.51.100.20", 1080, "pass-relay", None),
                ],
                dns: None,
            },
        ],
    )
    .expect("real EphemeralProbeCore::spawn must start cleanly against pinned verge-mihomo");
    assert_eq!(core.endpoints().len(), 2);
    let probe_work_dir = core.working_dir().to_path_buf();
    assert!(probe_work_dir.is_dir());
    assert!(probe_work_dir.join("probe.yaml").is_file());
    drop(core);
    assert!(
        !probe_work_dir.exists(),
        "EphemeralProbeCore Drop must delete temporary probe-* directory"
    );
}

#[test]
fn real_mihomo_validates_ephemeral_probe_yaml_with_inherited_dns_policy_and_hosts() {
    let Some(binary) = resolve_contract_mihomo_binary() else {
        eprintln!(
            "skipping real_mihomo_validates_ephemeral_probe_yaml_with_inherited_dns_policy_and_hosts: no MIHOMO_BIN or .cache/mihomo binary found"
        );
        return;
    };

    let sub_yaml = r#"
mode: rule
hosts:
  "edge.probe-contract.example": 198.51.100.10
  "cluster.probe-contract.example":
    - 198.51.100.11
    - 198.51.100.12
  "geosite:cn": 198.51.100.99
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
    - tls://192.0.2.53:853
    - quic://192.0.2.53:853
    - https://doh.pub/dns-query
    - h3://192.0.2.53/dns-query
    - dhcp://eth999
  nameserver:
    - https://dns.probe-contract.example/dns-query#skip-cert-verify=true&h3=true
    - https://proxied.probe-contract.example/dns-query#PROXY
    - https://encoded-rules.probe-contract.example/dns-query#skip-cert-verify=true%26RULES
    - h3://192.0.2.53/dns-query
  nameserver-policy:
    "+.nodes.probe-contract.example":
      - https://doh1.probe-contract.example:2096/dns-query/00000000-1111-2222-3333-444444444444#skip-cert-verify=true
      - https://doh2.probe-contract.example:2096/dns-query/00000000-1111-2222-3333-444444444444#skip-cert-verify=true
    ".nodes.probe-contract.example":
      - 192.0.2.54
    "geosite:cn,private":
      - 223.5.5.5
    "rule-set:direct,extra":
      - 223.5.5.5
    "node.+.probe-contract.example":
      - 192.0.2.53
  fallback-filter:
    geoip: true
proxies:
  - name: Sub-Node-1
    type: socks5
    server: s1.nodes.probe-contract.example
    port: 1080
    password: dummy-probe-password
"#;

    let dns = verge::mihomo::probe::extract_probe_dns_config(sub_yaml);
    let policy_keys: Vec<&str> = dns
        .proxy_server_nameserver_policy
        .iter()
        .map(|(k, _)| k.as_str())
        .collect();
    assert_eq!(
        policy_keys,
        vec![
            "+.nodes.probe-contract.example",
            ".nodes.probe-contract.example",
        ]
    );
    assert!(
        dns.default_nameserver
            .iter()
            .any(|s| s == "udp://192.0.2.53")
    );
    assert!(
        dns.default_nameserver
            .iter()
            .any(|s| s == "tls://192.0.2.53:853")
    );
    assert!(
        dns.default_nameserver
            .iter()
            .any(|s| s == "quic://192.0.2.53:853")
    );
    assert!(
        !dns.proxy_server_nameserver
            .iter()
            .any(|s| s.starts_with("h3://") || s.contains("%26RULES"))
    );
    assert!(dns.hosts.contains_key("edge.probe-contract.example"));

    let mut proxy = serde_yaml::Mapping::new();
    proxy.insert("name".into(), "Sub-Node-1".into());
    proxy.insert("type".into(), "socks5".into());
    proxy.insert("server".into(), "s1.nodes.probe-contract.example".into());
    proxy.insert("port".into(), serde_yaml::Value::Number(1080u16.into()));
    proxy.insert("password".into(), "dummy-probe-password".into());

    let target = verge::mihomo::probe::ProbeTargetSpec {
        id: "sub:contract:nd_1".into(),
        target_proxy_name: "Sub-Node-1".into(),
        proxies: vec![proxy],
        dns: Some(dns),
    };

    let plan = verge::mihomo::probe::build_ephemeral_probe_yaml(std::slice::from_ref(&target))
        .expect("build_ephemeral_probe_yaml with inherited DNS must succeed");
    let parsed: serde_yaml::Value =
        serde_yaml::from_str(&plan.yaml).expect("probe YAML must parse");
    assert_eq!(parsed["geodata-mode"].as_bool(), Some(false));
    assert_eq!(parsed["dns"]["enhanced-mode"].as_str(), Some("redir-host"));
    assert_eq!(parsed["dns"]["ipv6"].as_bool(), Some(false));
    assert_eq!(parsed["dns"]["use-hosts"].as_bool(), Some(true));
    assert_eq!(parsed["dns"]["prefer-h3"].as_bool(), Some(true));
    assert!(parsed["dns"].get("listen").is_none());
    assert!(parsed["dns"].get("respect-rules").is_none());
    assert!(parsed["dns"].get("fallback-filter").is_none());
    assert!(
        parsed["dns"]["proxy-server-nameserver-policy"]
            .get("+.nodes.probe-contract.example")
            .is_some()
    );
    assert_eq!(
        parsed["hosts"]["edge.probe-contract.example"].as_str(),
        Some("198.51.100.10")
    );

    let dir = TestDir::new();
    let probe_yaml_path = dir.0.join("probe-sub-dns.yaml");
    fs::write(&probe_yaml_path, &plan.yaml).unwrap();

    let output = std::process::Command::new(&binary)
        .arg("-t")
        .arg("-d")
        .arg(&dir.0)
        .arg("-f")
        .arg(&probe_yaml_path)
        .output()
        .expect("failed to execute real verge-mihomo -t");
    assert!(
        output.status.success(),
        "real verge-mihomo -t rejected inherited-DNS probe YAML:\nstdout: {}\nstderr: {}\nyaml:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
        plan.yaml
    );

    let compiled_dir = dir.0.join("compiled");
    let core = verge::mihomo::probe::EphemeralProbeCore::spawn(&binary, &compiled_dir, &[target])
        .expect("real EphemeralProbeCore::spawn with inherited DNS policy & hosts must start");
    assert_eq!(core.endpoints().len(), 1);
    let probe_work_dir = core.working_dir().to_path_buf();
    drop(core);
    assert!(!probe_work_dir.exists());
}

#[test]
fn real_mihomo_validates_generated_composed_profile_yaml() {
    let Some(binary) = resolve_contract_mihomo_binary() else {
        eprintln!(
            "skipping real_mihomo_validates_generated_composed_profile_yaml: no MIHOMO_BIN or .cache/mihomo binary found"
        );
        return;
    };

    let dir = TestDir::new();
    let data_dir = dir.0.join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let mut store = verge::config::FileProfileStore::open(&data_dir).unwrap();

    let imported = verge::config::parse_proxy_uri(
        "socks5://home_u:home-pass@104.28.41.91:1080?udp=true#US%20Home",
    )
    .unwrap();
    store
        .upsert_manual_node(imported.into(), None, 100)
        .unwrap();

    let source_id = verge::domain::ProfileId::parse("airport").unwrap();
    store
        .import(
            verge::domain::Profile {
                id: source_id,
                name: "Airport".into(),
                source: verge::domain::ProfileSource::Local,
                update_policy: verge::domain::UpdatePolicy::Manual,
                updated_at: 100,
                next_update_at: None,
                consecutive_failures: 0,
                subscription: Default::default(),
                last_error: None,
                user_agent: None,
            },
            r#"mode: rule
proxies:
  - name: Japan-SS
    type: ss
    server: 198.51.100.10
    port: 8388
    cipher: aes-128-gcm
    password: composed-test-secret
  - name: Skip-HTTP
    type: http
    server: 198.51.100.11
    port: 8080
proxy-groups:
  - name: Proxy
    type: select
    proxies: [Japan-SS, DIRECT]
rules:
  - MATCH,Proxy
"#,
        )
        .unwrap();

    let pool = store.pool_proxies().unwrap();
    let pool_id = |name: &str| -> String {
        pool.iter()
            .find_map(|(id, map)| {
                (map.get(serde_yaml::Value::String("name".into()))
                    .and_then(serde_yaml::Value::as_str)
                    == Some(name))
                .then(|| id.clone())
            })
            .unwrap_or_else(|| panic!("pool proxy '{name}' not found"))
    };
    let home_id = pool_id("US Home");
    let japan_id = pool_id("Japan-SS");

    let cases = [
        (
            "default-proxy-and-chain",
            verge::domain::ComposedRecipe {
                version: 1,
                nodes: vec![
                    verge::domain::ComposedNode {
                        node_id: japan_id.clone(),
                        alias: Some("Relay-JP".into()),
                        dialer: None,
                    },
                    verge::domain::ComposedNode {
                        node_id: home_id.clone(),
                        alias: Some("Home-Direct".into()),
                        dialer: None,
                    },
                    verge::domain::ComposedNode {
                        node_id: home_id.clone(),
                        alias: Some("Home-Chained".into()),
                        dialer: Some("Relay-JP".into()),
                    },
                ],
                groups: Vec::new(),
                routing: verge::domain::ComposedRouting {
                    download_proxy: None,
                    rules: Vec::new(),
                    fallback: "Proxy".into(),
                },
                verge_merge: None,
            },
            3usize,
        ),
        (
            "multi-group-dag",
            verge::domain::ComposedRecipe {
                version: 1,
                nodes: vec![
                    verge::domain::ComposedNode {
                        node_id: japan_id,
                        alias: Some("Relay-JP".into()),
                        dialer: None,
                    },
                    verge::domain::ComposedNode {
                        node_id: home_id,
                        alias: Some("Home-Chained".into()),
                        dialer: Some("Relay-JP".into()),
                    },
                ],
                groups: vec![
                    verge::domain::ComposedGroupSpec {
                        name: "Auto".into(),
                        group_type: "url-test".into(),
                        proxies: vec!["Relay-JP".into(), "Home-Chained".into()],
                        url: None,
                        interval: None,
                    },
                    verge::domain::ComposedGroupSpec {
                        name: "Failover".into(),
                        group_type: "fallback".into(),
                        proxies: vec!["Home-Chained".into(), "Relay-JP".into()],
                        url: None,
                        interval: Some(120),
                    },
                    verge::domain::ComposedGroupSpec {
                        name: "Balanced".into(),
                        group_type: "load-balance".into(),
                        proxies: vec!["Relay-JP".into(), "Home-Chained".into()],
                        url: None,
                        interval: None,
                    },
                    verge::domain::ComposedGroupSpec {
                        name: "Main".into(),
                        group_type: "select".into(),
                        proxies: vec![
                            "Auto".into(),
                            "Failover".into(),
                            "Balanced".into(),
                            "DIRECT".into(),
                        ],
                        url: None,
                        interval: None,
                    },
                ],
                routing: verge::domain::ComposedRouting {
                    download_proxy: None,
                    rules: Vec::new(),
                    fallback: "Main".into(),
                },
                verge_merge: None,
            },
            2usize,
        ),
    ];

    for (label, recipe, expected_nodes) in cases {
        let output = verge::config::compose_profile_yaml(&recipe, store.nodes(), &store).unwrap();
        assert_eq!(output.node_count, expected_nodes, "case={label}");
        assert!(output.missing_node_ids.is_empty(), "case={label}");
        assert!(output.warnings.is_empty(), "case={label}");
        assert!(!output.yaml.contains("\ndns:"), "case={label}");
        assert!(output.yaml.contains("Relay-JP"), "case={label}");
        assert!(output.yaml.contains("Home-Chained"), "case={label}");
        assert!(
            output.yaml.contains("dialer-proxy: Relay-JP"),
            "case={label}"
        );
        assert!(!output.yaml.contains("Skip-HTTP"), "case={label}");

        let core_dir = dir.0.join(format!("core-{label}"));
        fs::create_dir_all(&core_dir).unwrap();
        let config_path = core_dir.join("composed.yaml");
        fs::write(&config_path, &output.yaml).unwrap();
        let result = std::process::Command::new(&binary)
            .arg("-t")
            .arg("-d")
            .arg(&core_dir)
            .arg("-f")
            .arg(&config_path)
            .output()
            .expect("failed to execute real verge-mihomo -t");
        assert!(
            result.status.success(),
            "real verge-mihomo -t rejected generated composed YAML for case '{label}':\nstdout: {}\nstderr: {}\nyaml:\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr),
            output.yaml
        );
    }
}
