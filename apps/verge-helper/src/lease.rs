use super::*;
use std::{os::fd::AsFd, sync::atomic::AtomicU64};

static NEXT_LEASE_ID: AtomicU64 = AtomicU64::new(1);

fn next_lease_id() -> u64 {
    NEXT_LEASE_ID.fetch_add(1, Ordering::Relaxed)
}

#[cfg(test)]
pub(super) fn serve(stream: UnixStream, tun: &SharedTunBackend, ipv6: bool) -> std::io::Result<()> {
    serve_with_timeout(stream, tun, ipv6, OPERATION_DEADLINE)
}

pub(super) fn serve_with_timeout(
    mut stream: UnixStream,
    tun: &SharedTunBackend,
    ipv6: bool,
    lock_timeout: Duration,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(60)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    let lease_id = next_lease_id();
    let prepared = (|| {
        let mut backend = try_lock_tun_until(tun, Instant::now() + lock_timeout)?;
        if !backend.tun_fd_lease_supported() {
            return Err(HelperFailure::new(
                "tun_unsupported",
                "Descriptor leases unavailable",
            ));
        }
        let mut config = TunConfig::verge_default();
        config.routes.clear();
        // Mihomo derives its TUN address from fake-ip-range with a /30 prefix.
        config.netmask = "255.255.255.252".into();
        let validated = validate_tun_config(&config).map_err(validated_failure)?;
        let device = backend.create_lease(lease_id, &validated)?;
        match backend.lease_descriptor(lease_id, &device) {
            Ok(fd) => Ok((device, fd)),
            Err(error) => {
                let _ = backend.release_lease(lease_id, &device);
                Err(error)
            }
        }
    })();
    let (device, fd) = match prepared {
        Ok(ready) => ready,
        Err(error) => {
            verge_helper_protocol::descriptor::send(&stream, None)?;
            return write_response(&mut stream, &failure_response(error));
        }
    };
    let mut dns = None;
    let result = (|| {
        verge_helper_protocol::descriptor::send(&stream, Some(fd.as_fd()))?;
        drop(fd);
        write_response(
            &mut stream,
            &HelperResponse::TunEnabled {
                device: device.clone(),
            },
        )?;
        let mut signal = [0];
        stream.read_exact(&mut signal)?;
        if signal == *b"Q" {
            return Ok(());
        }
        if signal != *b"R" {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Invalid readiness signal",
            ));
        }
        let result = (|| {
            let mut backend = try_lock_tun_until(tun, Instant::now() + lock_timeout)?;
            backend.activate_lease(lease_id, &device, ipv6)?;
            dns = Some(backend.lease_dns_session(lease_id, &device)?);
            Ok::<_, HelperFailure>(())
        })();
        match result {
            Ok(()) => write_response(
                &mut stream,
                &HelperResponse::TunEnabled {
                    device: device.clone(),
                },
            )?,
            Err(error) => {
                write_response(&mut stream, &failure_response(error))?;
                return Ok(());
            }
        }
        stream.set_read_timeout(None)?;
        // EOF or any subsequent byte releases this lease. No detached device survives a client.
        let _ = stream.read(&mut signal);
        Ok(())
    })();
    drop(dns);
    let cleanup = try_lock_tun_until(tun, Instant::now() + lock_timeout)
        .and_then(|mut backend| backend.release_lease(lease_id, &device));
    match cleanup {
        Ok(()) => {
            let _ = write_response(&mut stream, &HelperResponse::TunDisabled);
        }
        Err(error) => {
            let _ = write_response(&mut stream, &failure_response(error));
        }
    }
    result
}

#[cfg(target_os = "macos")]
pub(super) fn activate(
    device: &str,
    ipv6: bool,
    owned: &mut Vec<(String, bool)>,
) -> Result<(), HelperFailure> {
    let batch_deadline = Instant::now() + OPERATION_DEADLINE;
    if ipv6 {
        run_fixed_until(
            "/sbin/ifconfig",
            &[
                device.into(),
                "inet6".into(),
                "fdfe:dcba:9876::1/126".into(),
                "alias".into(),
            ],
            batch_deadline,
        )?;
    }
    for (route, v6) in [
        ("0.0.0.0/1", false),
        ("128.0.0.0/1", false),
        ("::/1", true),
        ("8000::/1", true),
    ] {
        if v6 && !ipv6 {
            continue;
        }
        run_fixed_until(
            "/sbin/route",
            &[
                "-n".into(),
                "add".into(),
                if v6 { "-inet6" } else { "-inet" }.into(),
                route.into(),
                "-interface".into(),
                device.into(),
            ],
            batch_deadline,
        )?;
        owned.push((route.into(), v6));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn deactivate(device: &str) -> Result<(), HelperFailure> {
    // Stop capture even when a client still has a descriptor. Device teardown
    // removes interface-owned routes after the daemon/core close their copies.
    run_fixed("/sbin/ifconfig", &[device.into(), "down".into()])
}
#[cfg(target_os = "linux")]
pub(super) fn activate(
    device: &str,
    ipv6: bool,
    owned: &mut Vec<(String, bool)>,
) -> Result<(), HelperFailure> {
    let batch_deadline = Instant::now() + OPERATION_DEADLINE;
    if ipv6 {
        run_fixed_until(
            "ip",
            &[
                "-6".into(),
                "addr".into(),
                "replace".into(),
                "fdfe:dcba:9876::1/126".into(),
                "dev".into(),
                device.into(),
            ],
            batch_deadline,
        )?;
    }
    for (route, v6) in [
        ("0.0.0.0/1", false),
        ("128.0.0.0/1", false),
        ("::/1", true),
        ("8000::/1", true),
    ] {
        if v6 && !ipv6 {
            continue;
        }
        let mut args = Vec::with_capacity(6);
        if v6 {
            args.push("-6".into());
        }
        args.extend([
            "route".into(),
            "add".into(),
            route.into(),
            "dev".into(),
            device.into(),
        ]);
        if let Err(error) = run_fixed_until("ip", &args, batch_deadline) {
            for (prev_route, prev_v6) in owned.drain(..) {
                let mut del_args = Vec::with_capacity(6);
                if prev_v6 {
                    del_args.push("-6".into());
                }
                del_args.extend([
                    "route".into(),
                    "del".into(),
                    prev_route,
                    "dev".into(),
                    device.into(),
                ]);
                let _ = run_fixed("ip", &del_args);
            }
            return Err(error);
        }
        owned.push((route.into(), v6));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn deactivate(device: &str) -> Result<(), HelperFailure> {
    run_fixed("ip", &["link".into(), "set".into(), "dev".into(), device.into(), "down".into()])
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(super) fn activate(_: &str, _: bool, _: &mut Vec<(String, bool)>) -> Result<(), HelperFailure> {
    Err(HelperFailure::new("tun_unsupported", "unsupported platform"))
}
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(super) fn deactivate(_: &str) -> Result<(), HelperFailure> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        os::fd::{AsFd, OwnedFd},
    };
    struct Fake {
        calls: Arc<Mutex<Vec<&'static str>>>,
        fd: Option<OwnedFd>,
        peer: UnixStream,
        fail: bool,
    }
    impl TunBackend for Fake {
        fn tun_lifecycle_supported(&self) -> bool {
            true
        }
        fn tun_fd_lease_supported(&self) -> bool {
            true
        }
        fn enable_tun(&mut self, config: &ValidatedTun) -> Result<String, HelperFailure> {
            assert!(config.routes.is_empty());
            assert_eq!(config.netmask.to_string(), "255.255.255.252");
            self.calls.lock().unwrap().push("prepare");
            Ok("utun7".into())
        }
        fn descriptor(&self, _: &str) -> Result<OwnedFd, HelperFailure> {
            Ok(self
                .fd
                .as_ref()
                .unwrap()
                .as_fd()
                .try_clone_to_owned()
                .unwrap())
        }
        fn activate(&mut self, _: &str, ipv6: bool) -> Result<(), HelperFailure> {
            assert!(ipv6);
            self.calls.lock().unwrap().push("activate");
            if self.fail {
                Err(HelperFailure::new("injected", "route failure"))
            } else {
                Ok(())
            }
        }
        fn disable_tun(&mut self, _: Option<&str>) -> Result<(), HelperFailure> {
            self.fd.take();
            // The client must close its descriptor before requesting explicit cleanup.
            let mut byte = [0];
            assert_eq!(self.peer.read(&mut byte).unwrap(), 0);
            self.calls.lock().unwrap().push("release");
            Ok(())
        }
    }
    fn response(stream: &mut UnixStream) -> HelperResponse {
        let mut line = String::new();
        BufReader::with_capacity(1, stream)
            .read_line(&mut line)
            .unwrap();
        serde_json::from_str(&line).unwrap()
    }
    #[test]
    fn lease_waits_for_readiness_and_cleans_on_release_eof_and_activation_failure() {
        for scenario in ["release", "eof", "abort", "failure"] {
            let calls = Arc::new(Mutex::new(vec![]));
            let (source, peer) = UnixStream::pair().unwrap();
            peer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
            let tun = shared_tun_backend(Fake {
                calls: calls.clone(),
                fd: Some(source.into()),
                peer,
                fail: scenario == "failure",
            });
            let (mut client, server) = UnixStream::pair().unwrap();
            let worker = std::thread::spawn(move || serve(server, &tun, true));
            let fd = verge_helper_protocol::descriptor::receive(&client)
                .unwrap()
                .unwrap();
            assert!(matches!(
                response(&mut client),
                HelperResponse::TunEnabled { .. }
            ));
            assert_eq!(*calls.lock().unwrap(), ["prepare"]);
            if scenario == "abort" {
                drop(fd);
                client.write_all(b"Q").unwrap();
            } else {
                // Drop before a failure response allows helper cleanup to prove ownership.
                drop(fd);
                client.write_all(b"R").unwrap();
                let ack = response(&mut client);
                assert_eq!(
                    matches!(ack, HelperResponse::Error { .. }),
                    scenario == "failure"
                );
                if scenario == "release" {
                    client.write_all(b"Q").unwrap();
                }
            }
            if scenario == "eof" {
                drop(client);
            } else {
                assert_eq!(response(&mut client), HelperResponse::TunDisabled);
            }
            worker.join().unwrap().unwrap();
            let expected = if scenario == "abort" {
                vec!["prepare", "release"]
            } else {
                vec!["prepare", "activate", "release"]
            };
            assert_eq!(*calls.lock().unwrap(), expected);
        }
    }

    struct LeaseScopedFake {
        active: Option<(u64, String, OwnedFd)>,
        events: Arc<Mutex<Vec<String>>>,
    }

    impl TunBackend for LeaseScopedFake {
        fn tun_lifecycle_supported(&self) -> bool {
            true
        }
        fn tun_fd_lease_supported(&self) -> bool {
            true
        }
        fn enable_tun(&mut self, _: &ValidatedTun) -> Result<String, HelperFailure> {
            unreachable!("lease path must call create_lease")
        }
        fn create_lease(
            &mut self,
            lease_id: u64,
            _: &ValidatedTun,
        ) -> Result<String, HelperFailure> {
            if self.active.is_some() {
                return Err(HelperFailure::new("tun_conflict", "already active"));
            }
            let (source, _peer) = UnixStream::pair().unwrap();
            self.active = Some((lease_id, "utun7".into(), source.into()));
            self.events
                .lock()
                .unwrap()
                .push(format!("create:{lease_id}"));
            Ok("utun7".into())
        }
        fn lease_descriptor(&self, lease_id: u64, device: &str) -> Result<OwnedFd, HelperFailure> {
            match &self.active {
                Some((owner, name, fd)) if *owner == lease_id && name == device => {
                    Ok(fd.as_fd().try_clone_to_owned().unwrap())
                }
                _ => Err(HelperFailure::new("tun_not_managed", "lease mismatch")),
            }
        }
        fn activate_lease(
            &mut self,
            lease_id: u64,
            device: &str,
            _: bool,
        ) -> Result<(), HelperFailure> {
            match &self.active {
                Some((owner, name, _)) if *owner == lease_id && name == device => {
                    self.events
                        .lock()
                        .unwrap()
                        .push(format!("activate:{lease_id}"));
                    Ok(())
                }
                _ => Err(HelperFailure::new("tun_not_managed", "lease mismatch")),
            }
        }
        fn lease_dns_session(
            &self,
            lease_id: u64,
            device: &str,
        ) -> Result<Box<dyn std::any::Any>, HelperFailure> {
            match &self.active {
                Some((owner, name, _)) if *owner == lease_id && name == device => {
                    self.events.lock().unwrap().push(format!("dns:{lease_id}"));
                    Ok(Box::new(()))
                }
                _ => Err(HelperFailure::new("tun_not_managed", "lease mismatch")),
            }
        }
        fn release_lease(&mut self, lease_id: u64, device: &str) -> Result<(), HelperFailure> {
            match &self.active {
                Some((owner, name, _)) if *owner == lease_id && name == device => {
                    self.active = None;
                    self.events
                        .lock()
                        .unwrap()
                        .push(format!("release:{lease_id}"));
                    Ok(())
                }
                _ => Err(HelperFailure::new("tun_not_managed", "lease mismatch")),
            }
        }
        fn disable_tun(&mut self, _: Option<&str>) -> Result<(), HelperFailure> {
            self.active = None;
            self.events.lock().unwrap().push("disable_all".into());
            Ok(())
        }
    }

    #[test]
    fn stale_lease_cannot_activate_or_release_reused_utun_device() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let tun = shared_tun_backend(LeaseScopedFake {
            active: None,
            events: events.clone(),
        });

        let (mut client1, server1) = UnixStream::pair().unwrap();
        let tun1 = tun.clone();
        let worker1 = std::thread::spawn(move || serve(server1, &tun1, false));
        let fd1 = verge_helper_protocol::descriptor::receive(&client1)
            .unwrap()
            .unwrap();
        assert_eq!(
            response(&mut client1),
            HelperResponse::TunEnabled {
                device: "utun7".into()
            }
        );

        // Simulate external teardown and a new lease acquiring the same utun7 name.
        lock_tun(&tun).disable_tun(None).unwrap();

        let (mut client2, server2) = UnixStream::pair().unwrap();
        let tun2 = tun.clone();
        let worker2 = std::thread::spawn(move || serve(server2, &tun2, false));
        let fd2 = verge_helper_protocol::descriptor::receive(&client2)
            .unwrap()
            .unwrap();
        assert_eq!(
            response(&mut client2),
            HelperResponse::TunEnabled {
                device: "utun7".into()
            }
        );

        // Stale lease 1 tries to activate and then exits: must fail and must NOT touch lease 2.
        drop(fd1);
        client1.write_all(b"R").unwrap();
        assert!(matches!(
            response(&mut client1),
            HelperResponse::Error { code, .. } if code == "tun_not_managed"
        ));
        assert!(matches!(
            response(&mut client1),
            HelperResponse::Error { code, .. } if code == "tun_not_managed"
        ));
        worker1.join().unwrap().unwrap();

        // Lease 2 is still intact and can activate and release cleanly.
        client2.write_all(b"R").unwrap();
        assert_eq!(
            response(&mut client2),
            HelperResponse::TunEnabled {
                device: "utun7".into()
            }
        );
        drop(fd2);
        client2.write_all(b"Q").unwrap();
        assert_eq!(response(&mut client2), HelperResponse::TunDisabled);
        worker2.join().unwrap().unwrap();

        let recorded = events.lock().unwrap().clone();
        assert_eq!(recorded.len(), 6);
        assert!(recorded[0].starts_with("create:"));
        assert_eq!(recorded[1], "disable_all");
        assert!(recorded[2].starts_with("create:"));
        assert_ne!(recorded[0], recorded[2]);
        let second_id = recorded[2].strip_prefix("create:").unwrap();
        assert_eq!(recorded[3], format!("activate:{second_id}"));
        assert_eq!(recorded[4], format!("dns:{second_id}"));
        assert_eq!(recorded[5], format!("release:{second_id}"));
    }

    #[test]
    fn lease_activation_hits_bounded_lock_timeout_when_backend_lock_is_contended() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let tun = shared_tun_backend(LeaseScopedFake {
            active: None,
            events: events.clone(),
        });
        let (mut client, server) = UnixStream::pair().unwrap();
        let tun_worker = tun.clone();
        let worker = std::thread::spawn(move || {
            serve_with_timeout(server, &tun_worker, false, Duration::from_millis(120))
        });
        let fd = verge_helper_protocol::descriptor::receive(&client)
            .unwrap()
            .unwrap();
        assert_eq!(
            response(&mut client),
            HelperResponse::TunEnabled {
                device: "utun7".into()
            }
        );
        let held_guard = tun.lock().unwrap();
        drop(fd);
        client.write_all(b"R").unwrap();
        assert!(matches!(
            response(&mut client),
            HelperResponse::Error { code, .. } if code == "request_timeout"
        ));
        drop(held_guard);
        assert_eq!(response(&mut client), HelperResponse::TunDisabled);
        worker.join().unwrap().unwrap();
    }
}
