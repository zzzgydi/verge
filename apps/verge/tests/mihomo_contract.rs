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
        node-id: {node_id}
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
