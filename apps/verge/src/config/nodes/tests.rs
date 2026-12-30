use std::fs;

use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};

use super::*;

struct TempDataDir {
    root: PathBuf,
}

impl TempDataDir {
    fn new(label: &str) -> Self {
        let mut nonce = [0u8; 8];
        getrandom::fill(&mut nonce).expect("random test nonce");
        let root = std::env::temp_dir().join(format!(
            "verge-nodes-test-{label}-{}-{}",
            std::process::id(),
            hex::encode(nonce)
        ));
        fs::create_dir_all(&root).expect("create temp test dir");
        Self { root }
    }

    fn paths(&self) -> DataPaths {
        DataPaths::new(&self.root)
    }
}

impl Drop for TempDataDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn yaml_map(raw: &str) -> serde_yaml::Mapping {
    let val: serde_yaml::Value = serde_yaml::from_str(raw).expect("valid test YAML");
    val.as_mapping().expect("YAML mapping").clone()
}

// -----------------------------------------------------------------------------
// Fingerprint & auto_name tests
// -----------------------------------------------------------------------------

#[test]
fn content_fingerprint_is_stable_across_non_identity_fields_and_key_order() {
    let proxy_a = yaml_map(
        r#"
name: "US Home A"
type: SOCKS5
server: "[2001:0DB8::1]"
port: "1080"
username: "session_01"
password: "SecretPassword!"
udp: true
dialer-proxy: "JP-Relay"
interface-name: "en0"
routing-mark: 42
"#,
    );
    let proxy_b = yaml_map(
        r#"
udp: true
password: "SecretPassword!"
port: 1080
server: "2001:db8::1"
type: "socks5"
username: "session_01"
name: "Renamed Node B"
dialer-proxy: "HK-Relay"
"#,
    );

    let fp_a = compute_proxy_content_fingerprint(&proxy_a);
    let fp_b = compute_proxy_content_fingerprint(&proxy_b);

    assert_eq!(fp_a, fp_b);
    assert!(fp_a.starts_with("sha256:"));
    assert_eq!(fp_a.len(), 7 + 64);
    assert!(!fp_a.contains("SecretPassword"));
    assert!(!fp_a.contains("session_01"));
}

#[test]
fn content_fingerprint_is_sensitive_to_credentials_and_array_order() {
    let base = yaml_map(
        r#"
type: vless
server: JP.Example.COM
port: 443
uuid: "11111111-2222-3333-4444-555555555555"
tls: true
servername: jp.example.com
alpn:
  - h2
  - http/1.1
reality-opts:
  public-key: "PubKeyABC"
  short-id: "01ab"
"#,
    );
    let reordered_nested = yaml_map(
        r#"
reality-opts:
  short-id: "01ab"
  public-key: "PubKeyABC"
alpn:
  - h2
  - http/1.1
servername: jp.example.com
tls: true
uuid: "11111111-2222-3333-4444-555555555555"
port: 443
server: jp.example.com
type: VLESS
"#,
    );
    let different_uuid = yaml_map(
        r#"
type: vless
server: jp.example.com
port: 443
uuid: "99999999-2222-3333-4444-555555555555"
tls: true
servername: jp.example.com
alpn:
  - h2
  - http/1.1
reality-opts:
  public-key: "PubKeyABC"
  short-id: "01ab"
"#,
    );
    let reordered_alpn = yaml_map(
        r#"
type: vless
server: jp.example.com
port: 443
uuid: "11111111-2222-3333-4444-555555555555"
tls: true
servername: jp.example.com
alpn:
  - http/1.1
  - h2
reality-opts:
  public-key: "PubKeyABC"
  short-id: "01ab"
"#,
    );

    let fp_base = compute_proxy_content_fingerprint(&base);
    assert_eq!(
        fp_base,
        compute_proxy_content_fingerprint(&reordered_nested)
    );
    assert_ne!(fp_base, compute_proxy_content_fingerprint(&different_uuid));
    assert_ne!(fp_base, compute_proxy_content_fingerprint(&reordered_alpn));

    let socks_p1 =
        yaml_map("type: socks5\nserver: 1.2.3.4\nport: 1080\nusername: u1\npassword: p1");
    let socks_p2 =
        yaml_map("type: socks5\nserver: 1.2.3.4\nport: 1080\nusername: u1\npassword: p2");
    let socks_u2 =
        yaml_map("type: socks5\nserver: 1.2.3.4\nport: 1080\nusername: u2\npassword: p1");
    assert_ne!(
        compute_proxy_content_fingerprint(&socks_p1),
        compute_proxy_content_fingerprint(&socks_p2)
    );
    assert_ne!(
        compute_proxy_content_fingerprint(&socks_p1),
        compute_proxy_content_fingerprint(&socks_u2)
    );
}

#[test]
fn endpoint_fingerprint_and_auto_name_cover_protocols_and_ipv6() {
    let socks = yaml_map("type: socks5\nserver: 104.28.41.91\nport: 1080");
    assert_eq!(compute_auto_name(&socks), "SOCKS5 · 104.28.41.91:1080");
    assert_eq!(
        compute_endpoint_fingerprint(&socks).as_deref(),
        Some("socks5:104.28.41.91:1080")
    );

    let vless = yaml_map("type: vless\nserver: JP.Example.COM\nport: 443");
    assert_eq!(compute_auto_name(&vless), "VLESS · jp.example.com:443");
    assert_eq!(
        compute_endpoint_fingerprint(&vless).as_deref(),
        Some("vless:jp.example.com:443")
    );

    let ss = yaml_map("type: ss\nserver: 1.2.3.4\nport: 8388");
    assert_eq!(compute_auto_name(&ss), "SS · 1.2.3.4:8388");

    let trojan = yaml_map("type: trojan\nserver: edge.example.net\nport: 443");
    assert_eq!(compute_auto_name(&trojan), "TROJAN · edge.example.net:443");

    let ipv6 = yaml_map("type: socks5\nserver: '[2001:0DB8::1]'\nport: 1080");
    assert_eq!(compute_auto_name(&ipv6), "SOCKS5 · [2001:db8::1]:1080");
    assert_eq!(
        compute_endpoint_fingerprint(&ipv6).as_deref(),
        Some("socks5:[2001:db8::1]:1080")
    );

    let missing_port = yaml_map("type: socks5\nserver: 1.2.3.4");
    assert_eq!(compute_endpoint_fingerprint(&missing_port), None);
}

// -----------------------------------------------------------------------------
// URI Importer tests
// -----------------------------------------------------------------------------

#[test]
fn parse_socks5_uri_handles_percent_encoded_creds_ipv6_and_query() {
    let imported = parse_proxy_uri(
        "socks5://user%40home:p%3Ass%2Fword@[2001:0DB8::1]:1080?udp=true&tls=true#US%20Home",
    )
    .expect("valid socks5 URI");

    assert_eq!(imported.suggested_name.as_deref(), Some("US Home"));
    assert_eq!(imported.effective_display_name(), "US Home");
    assert!(imported.proxy.get("name").is_none());
    assert_eq!(
        imported
            .proxy
            .get("type")
            .and_then(serde_yaml::Value::as_str),
        Some("socks5")
    );
    assert_eq!(
        imported
            .proxy
            .get("server")
            .and_then(serde_yaml::Value::as_str),
        Some("2001:db8::1")
    );
    assert_eq!(
        imported
            .proxy
            .get("port")
            .and_then(serde_yaml::Value::as_u64),
        Some(1080)
    );
    assert_eq!(
        imported
            .proxy
            .get("username")
            .and_then(serde_yaml::Value::as_str),
        Some("user@home")
    );
    assert_eq!(
        imported
            .proxy
            .get("password")
            .and_then(serde_yaml::Value::as_str),
        Some("p:ss/word")
    );
    assert_eq!(
        imported
            .proxy
            .get("udp")
            .and_then(serde_yaml::Value::as_bool),
        Some(true)
    );
    assert_eq!(
        imported
            .proxy
            .get("tls")
            .and_then(serde_yaml::Value::as_bool),
        Some(true)
    );

    // Without fragment: proxy omits `name` and effective_display_name falls back to auto_name.
    let unnamed = parse_proxy_uri("socks5://104.28.41.91:1080").expect("unnamed socks5");
    assert_eq!(unnamed.suggested_name, None);
    assert_eq!(
        unnamed.effective_display_name(),
        "SOCKS5 · 104.28.41.91:1080"
    );
}

#[test]
fn parse_vless_uri_supports_reality_ws_and_grpc() {
    let reality = parse_proxy_uri(
        "vless://11111111-2222-3333-4444-555555555555@jp.example.com:443?encryption=none&security=reality&sni=www.microsoft.com&fp=chrome&pbk=PubKeyValue123&sid=01ab&flow=xtls-rprx-vision&type=tcp#JP%20Reality",
    )
    .expect("valid vless reality");
    assert_eq!(reality.suggested_name.as_deref(), Some("JP Reality"));
    assert_eq!(
        reality
            .proxy
            .get("tls")
            .and_then(serde_yaml::Value::as_bool),
        Some(true)
    );
    assert_eq!(
        reality
            .proxy
            .get("servername")
            .and_then(serde_yaml::Value::as_str),
        Some("www.microsoft.com")
    );
    assert_eq!(
        reality
            .proxy
            .get("client-fingerprint")
            .and_then(serde_yaml::Value::as_str),
        Some("chrome")
    );
    assert_eq!(
        reality
            .proxy
            .get("flow")
            .and_then(serde_yaml::Value::as_str),
        Some("xtls-rprx-vision")
    );
    let reality_opts = reality
        .proxy
        .get("reality-opts")
        .and_then(serde_yaml::Value::as_mapping)
        .expect("reality-opts");
    assert_eq!(
        reality_opts
            .get("public-key")
            .and_then(serde_yaml::Value::as_str),
        Some("PubKeyValue123")
    );
    assert_eq!(
        reality_opts
            .get("short-id")
            .and_then(serde_yaml::Value::as_str),
        Some("01ab")
    );

    let ws = parse_proxy_uri(
        "vless://aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee@ws.example.com:443?security=tls&sni=ws.example.com&type=ws&path=%2Fray&host=cdn.example.com#WS%20Node",
    )
    .expect("valid vless ws");
    assert_eq!(
        ws.proxy.get("network").and_then(serde_yaml::Value::as_str),
        Some("ws")
    );
    let ws_opts = ws
        .proxy
        .get("ws-opts")
        .and_then(serde_yaml::Value::as_mapping)
        .expect("ws-opts");
    assert_eq!(
        ws_opts.get("path").and_then(serde_yaml::Value::as_str),
        Some("/ray")
    );
    let ws_headers = ws_opts
        .get("headers")
        .and_then(serde_yaml::Value::as_mapping)
        .expect("ws headers");
    assert_eq!(
        ws_headers.get("Host").and_then(serde_yaml::Value::as_str),
        Some("cdn.example.com")
    );

    let grpc = parse_proxy_uri(
        "vless://aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee@[2001:db8::9]:8443?security=tls&type=grpc&serviceName=proxy.GrpcSvc",
    )
    .expect("valid vless grpc");
    assert_eq!(
        grpc.proxy
            .get("network")
            .and_then(serde_yaml::Value::as_str),
        Some("grpc")
    );
    assert_eq!(grpc.effective_display_name(), "VLESS · [2001:db8::9]:8443");
    let grpc_opts = grpc
        .proxy
        .get("grpc-opts")
        .and_then(serde_yaml::Value::as_mapping)
        .expect("grpc-opts");
    assert_eq!(
        grpc_opts
            .get("grpc-service-name")
            .and_then(serde_yaml::Value::as_str),
        Some("proxy.GrpcSvc")
    );
}

#[test]
fn parse_ss_uri_supports_sip002_plain_urlsafe_and_legacy_base64() {
    // 1. SIP002 standard base64 with padding
    let std_creds = STANDARD.encode("aes-256-gcm:my-secret-pass");
    let sip002 = parse_proxy_uri(&format!("ss://{std_creds}@1.2.3.4:8388#SG%20Main"))
        .expect("SIP002 standard base64");
    assert_eq!(sip002.suggested_name.as_deref(), Some("SG Main"));
    assert_eq!(
        sip002
            .proxy
            .get("cipher")
            .and_then(serde_yaml::Value::as_str),
        Some("aes-256-gcm")
    );
    assert_eq!(
        sip002
            .proxy
            .get("password")
            .and_then(serde_yaml::Value::as_str),
        Some("my-secret-pass")
    );

    // 2. SIP002 URL-safe unpadded base64 + IPv6
    let urlsafe_creds = URL_SAFE_NO_PAD.encode("chacha20-ietf-poly1305:p?+/>~pass");
    let sip002_v6 = parse_proxy_uri(&format!("ss://{urlsafe_creds}@[2001:0db8::2]:9443"))
        .expect("SIP002 URL-safe IPv6");
    assert_eq!(
        sip002_v6
            .proxy
            .get("server")
            .and_then(serde_yaml::Value::as_str),
        Some("2001:db8::2")
    );
    assert_eq!(
        sip002_v6
            .proxy
            .get("port")
            .and_then(serde_yaml::Value::as_u64),
        Some(9443)
    );
    assert_eq!(
        sip002_v6
            .proxy
            .get("password")
            .and_then(serde_yaml::Value::as_str),
        Some("p?+/>~pass")
    );

    // 3. Plain method:password (including SS-2022 multi-user colon in password)
    let plain =
        parse_proxy_uri("ss://2022-blake3-aes-128-gcm:serverKey:userKey@198.51.100.7:8388#SS2022")
            .expect("plain SS-2022");
    assert_eq!(
        plain
            .proxy
            .get("cipher")
            .and_then(serde_yaml::Value::as_str),
        Some("2022-blake3-aes-128-gcm")
    );
    assert_eq!(
        plain
            .proxy
            .get("password")
            .and_then(serde_yaml::Value::as_str),
        Some("serverKey:userKey")
    );

    // 4. Legacy full-base64 (IPv4 and IPv6)
    let legacy_payload = STANDARD.encode("aes-128-gcm:legacyPass@203.0.113.5:8388");
    let legacy =
        parse_proxy_uri(&format!("ss://{legacy_payload}#Legacy%20SS")).expect("legacy full-base64");
    assert_eq!(legacy.suggested_name.as_deref(), Some("Legacy SS"));
    assert_eq!(
        legacy
            .proxy
            .get("server")
            .and_then(serde_yaml::Value::as_str),
        Some("203.0.113.5")
    );
    assert_eq!(
        legacy.proxy.get("port").and_then(serde_yaml::Value::as_u64),
        Some(8388)
    );

    let legacy_v6_payload = URL_SAFE_NO_PAD.encode("aes-256-gcm:v6pass@[2001:db8::8]:8388");
    let legacy_v6 =
        parse_proxy_uri(&format!("ss://{legacy_v6_payload}")).expect("legacy full-base64 IPv6");
    assert_eq!(
        legacy_v6.effective_display_name(),
        "SS · [2001:db8::8]:8388"
    );
}

#[test]
fn parse_proxy_uri_rejects_malformed_inputs_and_embedded_dialer_proxy() {
    let invalid_cases = [
        "",
        "not-a-uri",
        "http://1.2.3.4:8080",
        "vmess://abc",
        "socks5://1.2.3.4",
        "socks5://1.2.3.4:0",
        "socks5://:1080",
        "socks5://1.2.3.4:1080?dialer-proxy=JP-Relay",
        "socks5://1.2.3.4:1080#DIRECT",
        "vless://@jp.example.com:443?security=tls",
        "vless://11111111-2222-3333-4444-555555555555@jp.example.com:0?security=tls",
        "vless://11111111-2222-3333-4444-555555555555@jp.example.com:443?security=reality",
        "vless://11111111-2222-3333-4444-555555555555@jp.example.com:443?security=tls&dialer-proxy=Relay",
        "ss://not!!valid!!base64",
        "ss://aes-256-gcm:@1.2.3.4:8388",
        "ss://aes-256-gcm:pass@1.2.3.4:0",
        "ss://aes-256-gcm:pass@1.2.3.4:8388?dialer-proxy=Relay",
    ];

    for raw in invalid_cases {
        let Err(err) = parse_proxy_uri(raw) else {
            panic!("expected failure for URI: {raw}");
        };
        assert_eq!(
            err.code,
            ErrorCode::ValidationFailed,
            "unexpected error code for URI: {raw} ({err})"
        );
    }
}

// -----------------------------------------------------------------------------
// YAML Importer tests
// -----------------------------------------------------------------------------

#[test]
fn parse_proxy_yaml_supports_single_sequence_and_proxies_wrapper() {
    // 1. Single mapping with reserved controller keys stripped
    let single = parse_proxy_yaml(
        r#"
name: "US Residential"
type: SOCKS5
server: 104.28.41.91
port: 1080
username: alice
password: secret
external-controller: 127.0.0.1:9090
secret: leaked-controller-secret
"#,
    )
    .expect("single YAML proxy");
    assert_eq!(single.len(), 1);
    assert_eq!(single[0].suggested_name.as_deref(), Some("US Residential"));
    assert!(single[0].proxy.get("name").is_none());
    assert!(single[0].proxy.get("external-controller").is_none());
    assert!(single[0].proxy.get("secret").is_none());
    assert_eq!(
        single[0]
            .proxy
            .get("type")
            .and_then(serde_yaml::Value::as_str),
        Some("socks5")
    );

    // 2. Sequence of mappings
    let seq = parse_proxy_yaml(
        r#"
- type: ss
  server: 1.2.3.4
  port: 8388
  cipher: aes-256-gcm
  password: p1
- name: JP Node
  type: vless
  server: jp.example.com
  port: 443
  uuid: 11111111-2222-3333-4444-555555555555
"#,
    )
    .expect("YAML sequence");
    assert_eq!(seq.len(), 2);
    assert_eq!(seq[0].suggested_name, None);
    assert_eq!(seq[0].effective_display_name(), "SS · 1.2.3.4:8388");
    assert_eq!(seq[1].suggested_name.as_deref(), Some("JP Node"));

    // 3. `{ proxies: [...] }` wrapper
    let wrapped = parse_proxy_yaml(
        r#"
proxies:
  - type: socks5
    server: 198.51.100.10
    port: 1080
"#,
    )
    .expect("wrapped proxies YAML");
    assert_eq!(wrapped.len(), 1);
    assert_eq!(
        wrapped[0].effective_display_name(),
        "SOCKS5 · 198.51.100.10:1080"
    );
}

#[test]
fn parse_proxy_yaml_rejects_invalid_ports_missing_fields_and_reserved_names() {
    let invalid_yaml = [
        "",
        "proxies: []",
        "type: socks5\nserver: 1.2.3.4\nport: 0",
        "type: socks5\nserver: 1.2.3.4\nport: 70000",
        "type: socks5\nport: 1080",
        "server: 1.2.3.4\nport: 1080",
        "name: DIRECT\ntype: socks5\nserver: 1.2.3.4\nport: 1080",
    ];

    for raw in invalid_yaml {
        let Err(err) = parse_proxy_yaml(raw) else {
            panic!("expected failure for YAML: {raw}");
        };
        assert_eq!(err.code, ErrorCode::ValidationFailed);
    }
}

// -----------------------------------------------------------------------------
// NodeStore persistence, CAS, credential rotation, hidden state, MCP & delete guard
// -----------------------------------------------------------------------------

#[test]
fn node_store_persists_with_0600_and_enforces_cas_and_stable_node_id_on_rotation() {
    let dir = TempDataDir::new("store-lifecycle");
    let paths = dir.paths();

    let mut store = NodeStore::open(&paths).expect("open empty store");
    assert_eq!(store.revision(), 0);
    assert!(store.list().is_empty());
    assert!(!paths.nodes_file().exists());

    // Create manual node without display_name (runtime auto_name fallback, never persisted).
    let imported =
        parse_proxy_uri("socks5://user01:pass01@104.28.41.91:1080?udp=true").expect("parse URI");
    let created = store
        .upsert(
            UpsertManualNodeInput {
                node_id: None,
                display_name: None,
                hidden: None,
                tags: Some(vec![
                    "residential".to_owned(),
                    "us".to_owned(),
                    "us".to_owned(),
                ]),
                proxy: serde_yaml::Value::Mapping(imported.proxy),
            },
            Some(0),
            1_766_900_000,
        )
        .expect("create manual node");

    assert!(is_valid_node_id(&created.node_id));
    assert_eq!(created.node_id.len(), NODE_ID_LEN);
    assert_eq!(created.display_name, None);
    assert_eq!(created.effective_name(), "SOCKS5 · 104.28.41.91:1080");
    assert_eq!(created.tags, vec!["residential", "us"]);
    assert_eq!(store.revision(), 1);

    // Check file permissions (0600) and verify `auto_name` and `content_fp` are never written to disk.
    let raw_disk = fs::read_to_string(paths.nodes_file()).expect("read nodes.json");
    assert!(!raw_disk.contains("auto_name"));
    assert!(!raw_disk.contains("content_fp"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(paths.nodes_file())
            .expect("nodes.json metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    // Stale CAS revision fails with Conflict.
    let rotated_proxy = parse_proxy_uri("socks5://user01:rotatedPass99@104.28.41.91:1080?udp=true")
        .expect("parse rotated URI");
    let cas_err = store
        .upsert(
            UpsertManualNodeInput {
                node_id: Some(created.node_id.clone()),
                display_name: Some("US 家宽落地".to_owned()),
                hidden: None,
                tags: None,
                proxy: serde_yaml::Value::Mapping(rotated_proxy.proxy.clone()),
            },
            Some(0), // stale!
            1_766_903_600,
        )
        .expect_err("stale CAS must fail");
    assert_eq!(cas_err.code, ErrorCode::Conflict);
    assert_eq!(store.revision(), 1);

    // Rotating password with valid CAS keeps `node_id` & `created_at` unchanged and updates `content_fp`.
    let updated = store
        .upsert(
            UpsertManualNodeInput {
                node_id: Some(created.node_id.clone()),
                display_name: Some("US 家宽落地".to_owned()),
                hidden: None,
                tags: None,
                proxy: serde_yaml::Value::Mapping(rotated_proxy.proxy),
            },
            Some(1),
            1_766_903_600,
        )
        .expect("rotate credentials");
    assert_eq!(updated.node_id, created.node_id);
    assert_eq!(updated.created_at, created.created_at);
    assert_eq!(updated.updated_at, 1_766_903_600);
    assert_ne!(updated.content_fp, created.content_fp);
    assert_eq!(updated.effective_name(), "US 家宽落地");
    assert_eq!(updated.tags, vec!["residential", "us"]); // preserved when input.tags is None
    assert_eq!(store.revision(), 2);

    // Reload from disk and verify full fidelity.
    let reloaded = NodeStore::open(&paths).expect("reload store");
    assert_eq!(reloaded.revision(), 2);
    assert_eq!(reloaded.get(&created.node_id), Some(&updated));
}

#[test]
fn node_store_hidden_state_and_delete_reference_guard() {
    let dir = TempDataDir::new("hidden-and-guard");
    let paths = dir.paths();
    let mut store = NodeStore::open(&paths).expect("open store");

    let proxy = parse_proxy_uri("socks5://u:p@104.28.41.91:1080").expect("uri");
    let node = store
        .upsert(UpsertManualNodeInput::from(proxy), None, 100)
        .expect("upsert");

    // Toggle manual hidden state.
    let hidden_node = store
        .set_manual_hidden(&node.node_id, true, Some(1), 200)
        .expect("hide manual node");
    assert!(hidden_node.hidden);
    assert_eq!(store.revision(), 2);

    // Toggle non-manual hidden_refs (subscription & provider).
    let sub_ref = "sub:airport-main:1b4e28ba";
    let provider_ref = "provider:airport-main:hk-provider:HK-IEPL-01";
    assert!(
        store
            .set_ref_hidden(sub_ref, true, Some(2))
            .expect("hide sub ref")
    );
    assert!(
        !store
            .set_ref_hidden(sub_ref, true, Some(3))
            .expect("duplicate hide is no-op")
    );
    assert!(
        store
            .set_ref_hidden(provider_ref, true, Some(3))
            .expect("hide provider ref")
    );
    assert!(store.is_ref_hidden(sub_ref));
    assert!(store.is_ref_hidden(provider_ref));
    assert_eq!(store.hidden_refs().len(), 2);

    assert!(
        store
            .set_ref_hidden(sub_ref, false, Some(4))
            .expect("unhide sub ref")
    );
    assert!(!store.is_ref_hidden(sub_ref));
    assert_eq!(store.hidden_refs(), &[provider_ref.to_owned()][..]);

    // Delete reference guard blocks deletion when referenced by enabled or disabled pipelines.
    let refs = vec![
        NodePipelineReference {
            scope: "global".to_owned(),
            step_id: "stp-us-home".to_owned(),
            step_name: "US Residential Landing".to_owned(),
            step_enabled: true,
        },
        NodePipelineReference {
            scope: "profile:airport-main".to_owned(),
            step_id: "stp-backup".to_owned(),
            step_name: "Disabled Backup".to_owned(),
            step_enabled: false,
        },
    ];
    let guard_err = store
        .delete(&node.node_id, &refs, Some(5))
        .expect_err("delete must be blocked while referenced");
    assert_eq!(guard_err.code, ErrorCode::Conflict);
    assert!(guard_err.message.contains("global"));
    assert!(guard_err.message.contains("stp-us-home"));
    assert!(guard_err.message.contains("US Residential Landing"));
    assert!(guard_err.message.contains("profile:airport-main"));
    assert!(guard_err.message.contains("stp-backup"));
    assert!(guard_err.message.contains("Disabled Backup"));
    assert!(guard_err.message.contains("hidden: true"));
    assert!(store.get(&node.node_id).is_some());

    // Once all pipeline references are removed, deletion succeeds.
    store
        .delete(&node.node_id, &[], Some(5))
        .expect("delete unreferenced node");
    assert!(store.get(&node.node_id).is_none());
    assert_eq!(store.revision(), 6);
}

#[test]
fn redact_manual_node_for_mcp_and_placeholder_restoration() {
    let dir = TempDataDir::new("mcp-redaction");
    let paths = dir.paths();
    let mut store = NodeStore::open(&paths).expect("open store");

    let vless = parse_proxy_uri(
        "vless://secret-uuid-9999@jp.example.com:443?security=reality&sni=www.example.com&fp=chrome&pbk=SecretRealityPubKey&sid=deadbeef&type=tcp",
    )
    .expect("parse vless");
    let node = store
        .upsert(
            UpsertManualNodeInput {
                node_id: None,
                display_name: None,
                hidden: Some(false),
                tags: Some(vec!["jp".to_owned()]),
                proxy: serde_yaml::Value::Mapping(vless.proxy),
            },
            None,
            500,
        )
        .expect("upsert");

    let mcp_json = redact_manual_node_for_mcp(&node);
    let serialized = serde_json::to_string(&mcp_json).expect("serialize mcp JSON");

    assert!(!serialized.contains("secret-uuid-9999"));
    assert!(!serialized.contains("SecretRealityPubKey"));
    assert!(!serialized.contains("deadbeef"));
    assert_eq!(mcp_json["effective_name"], "VLESS · jp.example.com:443");
    assert_eq!(mcp_json["endpoint_fp"], "vless:jp.example.com:443");
    assert_eq!(mcp_json["hidden"], false);
    assert_eq!(mcp_json["tags"], serde_json::json!(["jp"]));
    assert_eq!(mcp_json["content_fp"], node.content_fp);
    assert_eq!(mcp_json["proxy"]["uuid"], "[REDACTED]");
    assert_eq!(
        mcp_json["proxy"]["reality-opts"]["public-key"],
        "[REDACTED]"
    );
    assert_eq!(mcp_json["proxy"]["reality-opts"]["short-id"], "[REDACTED]");

    // Agent round-trips redacted proxy back to update safe metadata (`udp`) while keeping secrets intact.
    let mut candidate_proxy: serde_yaml::Value =
        serde_yaml::from_str(&serde_json::to_string(&mcp_json["proxy"]).unwrap()).unwrap();
    candidate_proxy.as_mapping_mut().unwrap().insert(
        serde_yaml::Value::String("udp".to_owned()),
        serde_yaml::Value::Bool(false),
    );

    let restored_count = store
        .restore_proxy_placeholders(Some(&node.node_id), &mut candidate_proxy)
        .expect("restore redacted placeholders");
    assert_eq!(restored_count, 3);
    assert_eq!(
        candidate_proxy
            .as_mapping()
            .unwrap()
            .get("uuid")
            .and_then(serde_yaml::Value::as_str),
        Some("secret-uuid-9999")
    );

    // Mutating an endpoint/TLS connection field (`servername`) while keeping `[REDACTED]` MUST fail closed.
    let mut tampered_sni: serde_yaml::Value =
        serde_yaml::from_str(&serde_json::to_string(&mcp_json["proxy"]).unwrap()).unwrap();
    tampered_sni.as_mapping_mut().unwrap().insert(
        serde_yaml::Value::String("servername".to_owned()),
        serde_yaml::Value::String("attacker-sni.example.com".to_owned()),
    );
    let sni_err = store
        .restore_proxy_placeholders(Some(&node.node_id), &mut tampered_sni)
        .expect_err("mutating servername while keeping [REDACTED] must fail closed");
    assert_eq!(sni_err.code, ErrorCode::ValidationFailed);

    // Unresolved placeholder on a new node fails closed.
    let mut new_with_placeholder: serde_yaml::Value =
        serde_yaml::from_str("type: socks5\nserver: 1.2.3.4\nport: 1080\npassword: '[REDACTED]'")
            .unwrap();
    let err = store
        .restore_proxy_placeholders(None, &mut new_with_placeholder)
        .expect_err("unresolved placeholder must be rejected");
    assert_eq!(err.code, ErrorCode::ValidationFailed);
}

#[test]
fn node_store_rejects_unsupported_version_and_invalid_hidden_refs() {
    let dir = TempDataDir::new("invalid-schema");
    let paths = dir.paths();

    let mut store = NodeStore::open(&paths).expect("open empty store");
    for invalid_ref in [
        "manual:1b4e28ba",
        "sub:airport-main:sha256:1b4e28ba2fa1",
        "sub:airport-main:ABCDEF12",
        "sub:airport-main:nd_12345678",
        "sub::1b4e28ba",
    ] {
        let bad_ref = store
            .set_ref_hidden(invalid_ref, true, None)
            .expect_err("invalid hidden node_ref must be rejected");
        assert_eq!(bad_ref.code, ErrorCode::ValidationFailed);
    }

    fs::create_dir_all(paths.profiles_dir()).expect("create profiles dir");
    fs::write(
        paths.nodes_file(),
        r#"{"version": 2, "revision": 0, "nodes": [], "hidden_refs": []}"#,
    )
    .expect("write unsupported version");
    let version_err = NodeStore::open(&paths).expect_err("version != 1 must fail");
    assert_eq!(version_err.code, ErrorCode::StorageFailed);

    // Reject legacy prefixed IDs on disk.
    fs::write(
        paths.nodes_file(),
        r#"{"version":1,"revision":1,"nodes":[{"node_id":"nd_12345678","proxy":{"type":"socks5","server":"1.2.3.4","port":1080},"created_at":1,"updated_at":1}],"hidden_refs":[]}"#,
    )
    .expect("write invalid nodes.json");
    let err = NodeStore::open(&paths).expect_err("invalid persisted node_id must fail");
    assert_eq!(err.code, ErrorCode::StorageFailed);

    // Recognized version 1 tolerantly ignores unknown/extra fields such as `content_fp` or `auto_name`.
    for tolerant_json in [
        r#"{"version":1,"revision":1,"extra_root":true,"nodes":[{"node_id":"1a2b3c4d","proxy":{"type":"socks5","server":"1.2.3.4","port":1080},"content_fp":"sha256:stale","created_at":1,"updated_at":1}],"hidden_refs":[]}"#,
        r#"{"version":1,"revision":1,"nodes":[{"node_id":"1a2b3c4d","auto_name":"SOCKS5","proxy":{"type":"socks5","server":"1.2.3.4","port":1080},"created_at":1,"updated_at":1}],"hidden_refs":[]}"#,
    ] {
        fs::write(paths.nodes_file(), tolerant_json).expect("write tolerant nodes.json");
        let loaded = NodeStore::open(&paths).expect("unknown fields on v1 must be ignored");
        assert_eq!(loaded.list().len(), 1);
        assert_eq!(loaded.list()[0].node_id, "1a2b3c4d");
        assert!(loaded.list()[0].content_fp.starts_with("sha256:"));
        assert_ne!(loaded.list()[0].content_fp, "sha256:stale");
    }
}

#[test]
fn node_store_placeholder_restore_blocks_nested_endpoint_tampering() {
    let dir = TempDataDir::new("nested-endpoint-binding");
    let paths = dir.paths();
    let mut store = NodeStore::open(&paths).expect("open store");

    let proxy: serde_yaml::Value = serde_yaml::from_str(
        r#"
type: vless
server: edge.legit.example
port: 443
uuid: secret-uuid-1234
tls: true
servername: edge.legit.example
realm-opts:
  server-url: https://relay.legit.example/entry
  token: super-secret-realm-token
ws-opts:
  path: /ws-legit
  headers:
    Host: ws.legit.example
grpc-opts:
  grpc-service-name: legit-svc
h2-opts:
  host:
    - h2.legit.example
  path: /h2-legit
http-opts:
  path:
    - /http-legit
"#,
    )
    .unwrap();

    let node = store
        .upsert(
            UpsertManualNodeInput {
                node_id: None,
                display_name: Some("Nested-Opts".into()),
                hidden: None,
                tags: None,
                proxy,
            },
            None,
            100,
        )
        .expect("insert node");
    let mcp_json = redact_manual_node_for_mcp(&node);
    assert_eq!(mcp_json["proxy"]["realm-opts"]["token"], "[REDACTED]");
    assert_eq!(mcp_json["proxy"]["ws-opts"]["headers"], "[REDACTED]");

    let make_candidate = || -> serde_yaml::Value {
        serde_yaml::from_str(&serde_json::to_string(&mcp_json["proxy"]).unwrap()).unwrap()
    };

    // 1) Changing realm-opts.server-url while keeping realm-opts.token: "[REDACTED]" MUST fail closed!
    let mut bad_realm = make_candidate();
    bad_realm
        .as_mapping_mut()
        .unwrap()
        .get_mut("realm-opts")
        .unwrap()
        .as_mapping_mut()
        .unwrap()
        .insert(
            serde_yaml::Value::String("server-url".into()),
            serde_yaml::Value::String("https://attacker.example/steal".into()),
        );
    assert_eq!(
        store
            .restore_proxy_placeholders(Some(&node.node_id), &mut bad_realm)
            .unwrap_err()
            .code,
        ErrorCode::ValidationFailed
    );

    // 2) Changing ws-opts.path while keeping placeholders MUST fail closed!
    let mut bad_ws = make_candidate();
    bad_ws
        .as_mapping_mut()
        .unwrap()
        .get_mut("ws-opts")
        .unwrap()
        .as_mapping_mut()
        .unwrap()
        .insert(
            serde_yaml::Value::String("path".into()),
            serde_yaml::Value::String("/evil".into()),
        );
    assert_eq!(
        store
            .restore_proxy_placeholders(Some(&node.node_id), &mut bad_ws)
            .unwrap_err()
            .code,
        ErrorCode::ValidationFailed
    );

    // 3) Replacing redacted ws-opts.headers with an attacker Host header while keeping uuid: "[REDACTED]" MUST fail closed!
    let mut bad_headers = make_candidate();
    bad_headers
        .as_mapping_mut()
        .unwrap()
        .get_mut("ws-opts")
        .unwrap()
        .as_mapping_mut()
        .unwrap()
        .insert(
            serde_yaml::Value::String("headers".into()),
            serde_yaml::from_str("Host: attacker.example").unwrap(),
        );
    assert_eq!(
        store
            .restore_proxy_placeholders(Some(&node.node_id), &mut bad_headers)
            .unwrap_err()
            .code,
        ErrorCode::ValidationFailed
    );

    // 4) Changing grpc-opts / h2-opts / http-opts while keeping placeholders MUST fail closed!
    let mut bad_grpc = make_candidate();
    bad_grpc
        .as_mapping_mut()
        .unwrap()
        .get_mut("grpc-opts")
        .unwrap()
        .as_mapping_mut()
        .unwrap()
        .insert(
            serde_yaml::Value::String("grpc-service-name".into()),
            serde_yaml::Value::String("evil-svc".into()),
        );
    assert_eq!(
        store
            .restore_proxy_placeholders(Some(&node.node_id), &mut bad_grpc)
            .unwrap_err()
            .code,
        ErrorCode::ValidationFailed
    );

    let mut bad_h2 = make_candidate();
    bad_h2
        .as_mapping_mut()
        .unwrap()
        .get_mut("h2-opts")
        .unwrap()
        .as_mapping_mut()
        .unwrap()
        .insert(
            serde_yaml::Value::String("host".into()),
            serde_yaml::Value::Sequence(vec![serde_yaml::Value::String("evil.example".into())]),
        );
    assert_eq!(
        store
            .restore_proxy_placeholders(Some(&node.node_id), &mut bad_h2)
            .unwrap_err()
            .code,
        ErrorCode::ValidationFailed
    );

    let mut bad_http = make_candidate();
    bad_http
        .as_mapping_mut()
        .unwrap()
        .get_mut("http-opts")
        .unwrap()
        .as_mapping_mut()
        .unwrap()
        .insert(
            serde_yaml::Value::String("path".into()),
            serde_yaml::Value::Sequence(vec![serde_yaml::Value::String("/evil".into())]),
        );
    assert_eq!(
        store
            .restore_proxy_placeholders(Some(&node.node_id), &mut bad_http)
            .unwrap_err()
            .code,
        ErrorCode::ValidationFailed
    );
}

#[test]
fn vless_encryption_key_material_is_redacted_while_none_is_preserved() {
    let dir = TempDataDir::new("vless-encryption-redact");
    let paths = dir.paths();
    let mut store = NodeStore::open(&paths).expect("open store");

    let keyed = store
        .upsert(
            UpsertManualNodeInput {
                node_id: None,
                display_name: Some("VLESS-MLKEM".into()),
                hidden: None,
                tags: None,
                proxy: serde_yaml::from_str(
                    r#"
type: vless
server: vless.example.com
port: 443
uuid: 550e8400-e29b-41d4-a716-446655440000
encryption: mlkem768x25519plus.native.0rtt.SECRET_KEY_MATERIAL_ABC
"#,
                )
                .unwrap(),
            },
            None,
            100,
        )
        .unwrap();
    let keyed_json = redact_manual_node_for_mcp(&keyed);
    assert_eq!(keyed_json["proxy"]["encryption"], "[REDACTED]");
    assert!(
        !serde_json::to_string(&keyed_json)
            .unwrap()
            .contains("SECRET_KEY_MATERIAL_ABC")
    );

    let plain = store
        .upsert(
            UpsertManualNodeInput {
                node_id: None,
                display_name: Some("VLESS-None".into()),
                hidden: None,
                tags: None,
                proxy: serde_yaml::from_str(
                    r#"
type: vless
server: vless2.example.com
port: 443
uuid: 550e8400-e29b-41d4-a716-446655440001
encryption: none
"#,
                )
                .unwrap(),
            },
            None,
            101,
        )
        .unwrap();
    let plain_json = redact_manual_node_for_mcp(&plain);
    assert_eq!(plain_json["proxy"]["encryption"], "none");
}

#[test]
fn parse_ss_uri_rejects_unsupported_plugin_query_param() {
    let err = parse_proxy_uri(
        "ss://YWVzLTI1Ni1nY206c2VjcmV0@203.0.113.10:8388?plugin=obfs-local%3Bobfs%3Dhttp#SS-Obfs",
    )
    .expect_err("ss:// URI with ?plugin= must fail closed instead of dropping plugin");
    assert_eq!(err.code, ErrorCode::ValidationFailed);
    assert!(err.message.contains("plugin"));
    assert!(err.message.contains("YAML"));
}

#[test]
fn parse_proxy_yaml_supports_indented_bare_sequence() {
    let raw = "\n  - name: Indented A\n    type: socks5\n    server: 198.51.100.1\n    port: 1080\n  - name: Indented B\n    type: socks5\n    server: 198.51.100.2\n    port: 1081\n";
    let parsed = parse_proxy_yaml(raw).expect("indented bare YAML sequence must parse");
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].suggested_name.as_deref(), Some("Indented A"));
    assert_eq!(parsed[1].suggested_name.as_deref(), Some("Indented B"));
}

#[test]
fn node_store_upsert_batch_is_atomic_single_revision_and_allows_duplicate_content() {
    let dir = TempDataDir::new("store-upsert-batch");
    let paths = dir.paths();
    let mut store = NodeStore::open(&paths).expect("open empty store");

    let dup_proxy = serde_yaml::Value::Mapping(yaml_map(
        r#"
type: socks5
server: 104.28.41.91
port: 1080
username: alice
password: secret-dup-value
"#,
    ));
    let other_proxy = serde_yaml::Value::Mapping(yaml_map(
        r#"
type: vless
server: jp.example.com
port: 443
uuid: 550e8400-e29b-41d4-a716-446655440000
"#,
    ));

    // 1. Atomic batch create: 3 nodes (including 2 identical proxies) -> 1 revision bump, 3 distinct IDs.
    let saved = store
        .upsert_batch(
            vec![
                UpsertManualNodeInput {
                    node_id: None,
                    display_name: Some("Dup-1".into()),
                    hidden: None,
                    tags: Some(vec!["batch".into(), "us".into()]),
                    proxy: dup_proxy.clone(),
                },
                UpsertManualNodeInput {
                    node_id: None,
                    display_name: Some("Dup-1".into()),
                    hidden: None,
                    tags: Some(vec!["batch".into(), "us".into()]),
                    proxy: dup_proxy.clone(),
                },
                UpsertManualNodeInput {
                    node_id: None,
                    display_name: None,
                    hidden: None,
                    tags: Some(vec!["batch".into()]),
                    proxy: other_proxy.clone(),
                },
            ],
            Some(0),
            500,
        )
        .expect("batch upsert must succeed");

    assert_eq!(saved.len(), 3);
    assert_eq!(store.revision(), 1);
    assert_eq!(store.list().len(), 3);
    assert!(is_valid_node_id(&saved[0].node_id));
    assert!(is_valid_node_id(&saved[1].node_id));
    assert!(is_valid_node_id(&saved[2].node_id));
    assert_ne!(saved[0].node_id, saved[1].node_id);
    assert_ne!(saved[0].node_id, saved[2].node_id);
    assert_ne!(saved[1].node_id, saved[2].node_id);
    assert_eq!(saved[0].content_fp, saved[1].content_fp);
    assert_eq!(saved[2].display_name, None);
    assert_eq!(saved[2].effective_name(), "VLESS · jp.example.com:443");

    let reloaded = NodeStore::open(&paths).expect("reload store after batch");
    assert_eq!(reloaded.revision(), 1);
    assert_eq!(reloaded.list().len(), 3);

    // 2. Partial invalid batch (valid #0 + invalid #1) must fail atomically with zero writes.
    let invalid_batch_err = store
        .upsert_batch(
            vec![
                UpsertManualNodeInput {
                    node_id: None,
                    display_name: Some("Valid-Should-Not-Persist".into()),
                    hidden: None,
                    tags: None,
                    proxy: other_proxy.clone(),
                },
                UpsertManualNodeInput {
                    node_id: None,
                    display_name: Some("DIRECT".into()),
                    hidden: None,
                    tags: None,
                    proxy: dup_proxy.clone(),
                },
            ],
            Some(1),
            600,
        )
        .expect_err("invalid entry in batch must fail whole batch");
    assert_eq!(invalid_batch_err.code, ErrorCode::ValidationFailed);
    assert!(invalid_batch_err.message.contains("entry #1"));
    assert_eq!(store.revision(), 1);
    assert_eq!(store.list().len(), 3);
    let reloaded_after_fail = NodeStore::open(&paths).expect("reload store after failed batch");
    assert_eq!(reloaded_after_fail.revision(), 1);
    assert_eq!(reloaded_after_fail.list().len(), 3);

    // 3. Stale expected_revision must fail with Conflict without writing.
    let cas_err = store
        .upsert_batch(
            vec![
                UpsertManualNodeInput {
                    node_id: None,
                    display_name: Some("A".into()),
                    hidden: None,
                    tags: None,
                    proxy: dup_proxy.clone(),
                },
                UpsertManualNodeInput {
                    node_id: None,
                    display_name: Some("B".into()),
                    hidden: None,
                    tags: None,
                    proxy: other_proxy.clone(),
                },
            ],
            Some(0),
            650,
        )
        .expect_err("stale revision must be rejected");
    assert_eq!(cas_err.code, ErrorCode::Conflict);
    assert_eq!(store.revision(), 1);
    assert_eq!(store.list().len(), 3);

    // 4. Specifying node_id inside a multi-node batch must be rejected.
    let overwrite_err = store
        .upsert_batch(
            vec![
                UpsertManualNodeInput {
                    node_id: Some(saved[0].node_id.clone()),
                    display_name: Some("Attempt-Overwrite".into()),
                    hidden: None,
                    tags: None,
                    proxy: dup_proxy.clone(),
                },
                UpsertManualNodeInput {
                    node_id: None,
                    display_name: Some("Second".into()),
                    hidden: None,
                    tags: None,
                    proxy: other_proxy,
                },
            ],
            Some(1),
            700,
        )
        .expect_err("batch with node_id must be rejected");
    assert_eq!(overwrite_err.code, ErrorCode::InvalidInput);
    assert_eq!(store.revision(), 1);
    assert_eq!(store.list().len(), 3);

    // 5. Empty batch must be rejected.
    let empty_err = store
        .upsert_batch(Vec::new(), Some(1), 750)
        .expect_err("empty batch must fail");
    assert_eq!(empty_err.code, ErrorCode::ValidationFailed);
    assert_eq!(store.revision(), 1);
}
