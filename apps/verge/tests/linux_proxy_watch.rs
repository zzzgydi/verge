//! Exercises the real `verge-gpui --proxy-watch` binary lifecycle on Linux
//! without modifying the host desktop's real proxy settings.
#![cfg(target_os = "linux")]

use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "verge-linux-proxy-watch-{label}-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn wait_exit(child: &mut Child, timeout: Duration) -> std::process::ExitStatus {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("--proxy-watch process did not exit within {timeout:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn proxy_watch_exits_cleanly_on_disarm_eof_sigterm_and_invalid_args() {
    let dir = TempDir::new("lifecycle");
    let runtime = dir.0.join("runtime");
    fs::create_dir_all(&runtime).unwrap();
    let missing_recovery = runtime.join("system-proxy-recovery.json");

    // 1. Disarm causes immediate clean exit with zero residue.
    let mut child = Command::new(env!("CARGO_BIN_EXE_verge-gpui"))
        .arg("--proxy-watch")
        .arg(&missing_recovery)
        .arg("owner-1")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        stdin
            .write_all(
                br#"{"kind":"arm","target":{"Manual":{"endpoint":{"host":"127.0.0.1","port":7897},"bypass":["localhost"]}}}"#,
            )
            .unwrap();
        stdin.write_all(b"\n{\"kind\":\"disarm\"}\n").unwrap();
        stdin.flush().unwrap();
    }
    let status = wait_exit(&mut child, Duration::from_secs(5));
    assert!(status.success(), "expected clean disarm exit, got {status}");

    // 2. Abnormal stdin EOF wakes the watcher, respects another instance's owner_id
    // without touching host proxy or the foreign recovery file, and exits cleanly.
    let foreign_recovery = runtime.join("foreign-recovery.json");
    let foreign_json = r#"{
  "services": [],
  "recovery_pending": true,
  "owner_id": "newer-daemon-2"
}"#;
    fs::write(&foreign_recovery, foreign_json).unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_verge-gpui"))
        .arg("--proxy-watch")
        .arg(&foreign_recovery)
        .arg("stale-daemon-1")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        stdin
            .write_all(
                br#"{"kind":"arm","target":{"Manual":{"endpoint":{"host":"127.0.0.1","port":7897},"bypass":["localhost"]}}}"#,
            )
            .unwrap();
        stdin.write_all(b"\n").unwrap();
        stdin.flush().unwrap();
        // Drop stdin without disarm to simulate abnormal daemon termination.
    }
    let status = wait_exit(&mut child, Duration::from_secs(5));
    assert!(status.success(), "expected clean EOF exit, got {status}");
    assert!(
        foreign_recovery.is_file(),
        "stale watcher must never remove a newer daemon instance's recovery record"
    );

    // 3. SIGTERM (logout/session-end simulation) wakes the watcher cleanly while stdin
    // is still open, respects foreign owner_id, and exits with status 0.
    let mut child = Command::new(env!("CARGO_BIN_EXE_verge-gpui"))
        .arg("--proxy-watch")
        .arg(&foreign_recovery)
        .arg("stale-daemon-1")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin
        .write_all(
            br#"{"kind":"arm","target":{"Manual":{"endpoint":{"host":"127.0.0.1","port":7897},"bypass":["localhost"]}}}"#,
        )
        .unwrap();
    stdin.write_all(b"\n").unwrap();
    stdin.flush().unwrap();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(
        unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) },
        0
    );
    let status = wait_exit(&mut child, Duration::from_secs(5));
    drop(stdin);
    assert!(
        status.success(),
        "expected clean SIGTERM exit, got {status}"
    );
    assert!(foreign_recovery.is_file());

    // 4. Missing required arguments fail fast without hanging.
    let status = Command::new(env!("CARGO_BIN_EXE_verge-gpui"))
        .arg("--proxy-watch")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(!status.success());
}
