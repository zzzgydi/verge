//! Isolated HTTPS client -> Mihomo -> tapd -> Mihomo return listener -> HTTP fixture.
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::PathBuf,
    process::{Child, Command},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crate::tap::{
    TapCaptureConfig, TapRuleGroup, TapRuleset, TapRuntimeInjection, client::TapClient,
    sidecar::TapdProcess,
};

struct Fixture {
    dir: PathBuf,
    mihomo: Option<Child>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(child) = self.mihomo.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
#[ignore = "requires VERGE_TAPD_PATH, VERGE_TEST_MIHOMO_PATH and curl"]
fn live_tap_route_respects_domain_and_bypass() {
    exercise_route(false);
}

#[test]
#[ignore = "also requires Mihomo to resolve the client process on loopback"]
fn live_mihomo_process_scope() {
    exercise_route(true);
}

fn exercise_route(require_process: bool) {
    let tapd = PathBuf::from(std::env::var_os("VERGE_TAPD_PATH").unwrap());
    let mihomo = std::env::var_os("VERGE_TEST_MIHOMO_PATH").unwrap();
    let dir = std::env::temp_dir().join(format!(
        "verge-route-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    let mut fixture = Fixture { dir, mihomo: None };
    let bind = || TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = bind();
    let ingress = bind();
    let returning = bind();
    let address = ingress.local_addr().unwrap();
    let return_port = returning.local_addr().unwrap().port();
    let mut config = TapCaptureConfig {
        domains: vec!["*.scope.test".into()],
        bypass_hosts: vec!["private.scope.test".into()],
        ..Default::default()
    };
    if require_process {
        let process = if cfg!(windows) { "curl.exe" } else { "curl" };
        config.processes.push(process.into());
    }
    let mut tap =
        TapdProcess::spawn_with_mode(&tapd, &fixture.dir.join("tap"), return_port, &config, true)
            .unwrap();
    let ready = tap.ready();
    let client = TapClient::new(&ready.api_addr, &ready.ui_token).unwrap();
    assert!(client.status().unwrap().temporary_capture);
    client
        .put_rules(&TapRuleset {
            groups: vec![TapRuleGroup {
                id: "local".into(),
                name: "local".into(),
                enabled: true,
                source: format!("/probe http://{}", origin.local_addr().unwrap()),
            }],
            ..Default::default()
        })
        .unwrap();
    // Reject all unrelated traffic. Only tapd's return hop may reach the fixture.
    let mut root: serde_yaml::Mapping = serde_yaml::from_str(&format!(
        r#"
mode: rule
find-process-mode: strict
listeners:
  - {{name: test-client, type: http, listen: 127.0.0.1, port: {}}}
rules:
  - AND,((IN-NAME,verge-tap-return),(IP-CIDR,127.0.0.1/32,no-resolve)),DIRECT
  - MATCH,REJECT
"#,
        address.port()
    ))
    .unwrap();
    super::inject(
        &mut root,
        &TapRuntimeInjection {
            diagnostic_intersection: true,
            tap_proxy_port: tap.proxy_port(),
            return_port,
            config,
        },
    )
    .unwrap();
    let yaml = fixture.dir.join("config.yaml");
    fs::write(&yaml, serde_yaml::to_string(&root).unwrap()).unwrap();
    drop((ingress, returning));
    fixture.mihomo = Some(
        Command::new(mihomo)
            .arg("-d")
            .arg(&fixture.dir)
            .arg("-f")
            .arg(yaml)
            .spawn()
            .unwrap(),
    );
    // Mihomo binds its listeners before switching the tunnel to Running. Probe a
    // real return hop without credentials before asserting any routing decisions.
    let probe = reqwest::blocking::Client::builder()
        .proxy(reqwest::Proxy::http(format!("http://127.0.0.1:{return_port}")).unwrap())
        .timeout(Duration::from_secs(1))
        .build()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = fixture.mihomo.as_mut().unwrap().try_wait().unwrap() {
            panic!("Mihomo exited during startup: {status}");
        }
        let result = probe
            .get(format!("http://{}/api/status", ready.api_addr))
            .send()
            .map(|response| response.status());
        if matches!(result, Ok(reqwest::StatusCode::UNAUTHORIZED)) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Mihomo return probe failed: {result:?}"
        );
        thread::sleep(Duration::from_millis(25));
    }
    let proxy = format!("http://{address}");
    // The fixture CA has no CRL or OCSP endpoint. Allow unknown revocation
    // status only for this local Schannel probe, retaining --cacert and host checks.
    let schannel = cfg!(windows) && {
        let version = Command::new("curl")
            .args(["--disable", "--version"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&version.stdout)
            .lines()
            .next()
            .is_some_and(|line| line.split_whitespace().any(|word| word == "Schannel"))
    };
    let curl = |host: &str| {
        let mut command = Command::new("curl");
        command.arg("--disable");
        if schannel {
            command.arg("--ssl-revoke-best-effort");
        }
        command
            .args([
                "--silent",
                "--show-error",
                "--fail",
                "--max-time",
                "8",
                "--proxy",
                &proxy,
                "--noproxy",
                "",
                "--cacert",
                &ready.ca_cert_path,
            ])
            .arg(format!("https://{host}/probe"))
            .output()
            .unwrap()
    };
    if require_process {
        // Same target, different process. This must be rejected even if the domain matches.
        let other = reqwest::blocking::Client::builder()
            .proxy(reqwest::Proxy::https(&proxy).unwrap())
            .tls_certs_only([reqwest::Certificate::from_pem(
                &fs::read(&ready.ca_cert_path).unwrap(),
            )
            .unwrap()])
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        assert!(other.get("https://api.scope.test/probe").send().is_err());
    }
    for excluded in ["other.test", "private.scope.test"] {
        assert!(!curl(excluded).status.success());
    }
    assert_eq!(client.status().unwrap().capture_count, 0);

    origin.set_nonblocking(true).unwrap();
    let server = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut conn = loop {
            match origin.accept() {
                Ok((conn, _)) => break conn,
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(10))
                }
                Err(e) => panic!("fixture accept failed: {e}"),
            }
        };
        conn.set_nonblocking(false).unwrap();
        conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut reader = BufReader::new(&conn);
        loop {
            let mut line = String::new();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
        }
        conn.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nrouted")
            .unwrap();
    });
    let result = curl("api.scope.test");
    assert!(result.status.success(), "{result:?}");
    assert_eq!(result.stdout, b"routed");
    server.join().unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    let page = loop {
        let page = client.list_flows(&Default::default()).unwrap();
        if !page.flows.is_empty() {
            break page;
        }
        assert!(Instant::now() < deadline, "missing captured flow");
        thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(page.flows.len(), 1);
    let flow = &page.flows[0];
    assert_eq!(flow.scheme, "https");
    assert!(matches!(
        flow.host.as_str(),
        "api.scope.test" | "api.scope.test:443"
    ));
    assert_eq!(flow.status, 200);
    assert_eq!(
        flow.diagnostics
            .timing
            .as_ref()
            .unwrap()
            .transport_mode
            .as_deref(),
        Some("upstream_proxy")
    );
    tap.stop();
}
