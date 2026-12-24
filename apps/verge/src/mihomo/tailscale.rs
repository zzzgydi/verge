//! Mihomo has no structured tsnet auth endpoint. Keep the one-time URL separate
//! from the log ring and only surface it to an explicit GUI connection request.
use super::{ControllerEndpoint, RealtimeOptions, endpoint::ControllerStream};
use crate::domain::{AppError, ErrorCode, LogEvent, LoginUrl, TailscaleStatus};
use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tungstenite::{Message, WebSocket};

#[derive(Debug, Default)]
pub(super) struct AuthState {
    pending: Option<(LoginUrl, Instant)>,
    authorized: bool,
    awaiting_approval: bool,
    ipv4: Option<Ipv4Addr>,
}

impl AuthState {
    pub(super) fn observe(&mut self, line: &str) {
        let Some(message) = line
            .strip_prefix("time=")
            .and_then(|s| {
                s.split_once(" level=info msg=\"")
                    .or_else(|| s.split_once(" level=debug msg=\""))
            })
            .map(|(_, msg)| msg.trim_end_matches('"'))
        else {
            return;
        };
        self.observe_payload(message);
    }

    fn observe_payload(&mut self, payload: &str) {
        let Some(message) = payload.strip_prefix("[Tailscale](Verge-Tailscale) ") else {
            return;
        };
        if let Some(url) = message
            .strip_prefix("To start this tsnet server, restart with TS_AUTHKEY set, or go to: ")
        {
            self.pending = LoginUrl::parse(url).map(|url| (url, Instant::now()));
            self.authorized = false;
            self.awaiting_approval = false;
            self.ipv4 = None;
        } else if let Some(address) = message.strip_prefix("peerapi: serving on http://")
            && let Ok(SocketAddr::V4(address)) = address.parse()
            && crate::domain::is_tailnet_ip(*address.ip())
        {
            self.ipv4 = Some(*address.ip());
        } else if let Some(state) = message
            .strip_prefix("Switching ipn state ")
            .and_then(|s| s.split_once(" -> "))
            .and_then(|(_, s)| s.split_whitespace().next())
            .or_else(|| {
                message
                    .strip_prefix("AuthLoop: state is ")
                    .and_then(|s| s.split_once(';'))
                    .map(|(s, _)| s)
            })
        {
            self.authorized = state == "Running";
            self.awaiting_approval = state == "NeedsMachineAuth";
            if state != "NeedsLogin" {
                self.pending = None;
            }
            if matches!(state, "Stopped" | "NeedsLogin" | "NoState") {
                self.ipv4 = None;
            }
        } else if message.starts_with("tsnet starting with hostname")
            || message.starts_with("LocalBackend state is NeedsLogin")
        {
            *self = Self::default();
        }
    }

    pub(super) fn status(&self) -> TailscaleStatus {
        if let Some((url, since)) = &self.pending
            && since.elapsed() < Duration::from_secs(300)
        {
            return TailscaleStatus::SignIn(url.clone());
        }
        if self.authorized {
            TailscaleStatus::Authorized { ipv4: self.ipv4 }
        } else if self.awaiting_approval {
            TailscaleStatus::AwaitingApproval
        } else {
            TailscaleStatus::Unconfirmed
        }
    }
}

/// One private subscription per core while a login is in progress. Keep reading
/// across the browser round trip even when the user's stdout log level is silent.
#[derive(Clone, Debug, Default)]
pub(crate) struct AuthMonitor(Arc<Mutex<Observation>>);

#[derive(Debug, Default)]
struct Observation {
    auth: AuthState,
    watching: bool,
    failed: bool,
}

impl AuthMonitor {
    pub(super) fn observe(&self, line: &str) {
        let mut state = self.0.lock().expect("auth monitor poisoned");
        if !state.watching {
            state.auth.observe(line);
        }
    }

    pub(crate) fn watch(&self, endpoint: ControllerEndpoint, secret: &str) -> Result<(), AppError> {
        if self.0.lock().expect("auth monitor poisoned").watching {
            return Ok(());
        }
        let stream = super::realtime::open_stream(
            &endpoint,
            secret,
            "/logs?level=debug",
            &RealtimeOptions::default(),
        )?;
        self.start(stream);
        Ok(())
    }

    fn start(&self, stream: WebSocket<ControllerStream>) {
        let mut state = self.0.lock().expect("auth monitor poisoned");
        if state.watching {
            return;
        }
        state.watching = true;
        state.failed = false;
        let monitor = self.clone();
        std::thread::spawn(move || {
            let result = monitor.read_events(stream);
            let mut state = monitor.0.lock().expect("auth monitor poisoned");
            state.watching = false;
            state.failed = result.is_err();
        });
    }

    fn read_events(&self, mut stream: WebSocket<ControllerStream>) -> Result<(), ()> {
        let deadline = Instant::now() + Duration::from_secs(300);
        while Instant::now() < deadline && Arc::strong_count(&self.0) > 1 {
            let message = match stream.read() {
                Ok(frame @ (Message::Text(_) | Message::Binary(_))) => frame.into_data(),
                Ok(Message::Close(_)) => break,
                Ok(_) => continue,
                Err(tungstenite::Error::Io(e))
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                    ) =>
                {
                    continue;
                }
                Err(_) => return Err(()),
            };
            let event: LogEvent = serde_json::from_slice(&message).map_err(|_| ())?;
            if !event.payload.starts_with("[Tailscale](Verge-Tailscale) ") {
                continue;
            }
            let mut state = self.0.lock().expect("auth monitor poisoned");
            state.auth.observe_payload(&event.payload);
            if state.auth.authorized && state.auth.ipv4.is_some() {
                break;
            }
        }
        Ok(())
    }

    pub(crate) fn status(&self, responded: bool) -> Result<TailscaleStatus, AppError> {
        let state = self.0.lock().expect("auth monitor poisoned");
        if responded {
            return Ok(TailscaleStatus::Authorized {
                ipv4: state.auth.ipv4,
            });
        }
        let status = state.auth.status();
        if state.failed && status == TailscaleStatus::Unconfirmed {
            return Err(AppError::new(
                ErrorCode::CoreUnavailable,
                "Tailscale login stream closed",
            ));
        }
        Ok(status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quiet_core_follows_login_through_approval_and_ip_assignment() {
        use std::net::{Ipv4Addr, TcpListener, TcpStream};
        use tungstenite::protocol::Role;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let reader = TcpStream::connect(address).unwrap();
        let (writer, _) = listener.accept().unwrap();
        let monitor = AuthMonitor::default();
        monitor.start(WebSocket::from_raw_socket(
            ControllerStream::Tcp(reader),
            Role::Client,
            None,
        ));
        let mut server = WebSocket::from_raw_socket(writer, Role::Server, None);
        for (payload, expected) in [
            (
                "To start this tsnet server, restart with TS_AUTHKEY set, or go to: https://login.tailscale.com/a/test",
                TailscaleStatus::SignIn(
                    LoginUrl::parse("https://login.tailscale.com/a/test").unwrap(),
                ),
            ),
            (
                "Switching ipn state NeedsLogin -> NeedsMachineAuth (WantRunning=true, nm=true)",
                TailscaleStatus::AwaitingApproval,
            ),
            (
                "Switching ipn state Starting -> Running (WantRunning=true, nm=true)",
                TailscaleStatus::Authorized { ipv4: None },
            ),
            (
                "peerapi: serving on http://100.70.1.2:40000",
                TailscaleStatus::Authorized {
                    ipv4: Some("100.70.1.2".parse().unwrap()),
                },
            ),
        ] {
            let event = serde_json::json!({"type":"info", "payload":format!("[Tailscale](Verge-Tailscale) {payload}")});
            server
                .send(Message::Text(event.to_string().into()))
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(2);
            while monitor.status(false).unwrap() != expected {
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    #[test]
    fn captures_only_our_login_and_clears_it_when_running() {
        let mut state = AuthState::default();
        let line = r#"time="2026" level=info msg="[Tailscale](Verge-Tailscale) To start this tsnet server, restart with TS_AUTHKEY set, or go to: https://login.tailscale.com/a/example_123""#;
        for bad in [
            line.replace("Verge-Tailscale", "other"),
            line.replace("com/a/", "com.invalid/a/"),
            line.replace("https:", "http:"),
        ] {
            state.observe(&bad);
            assert_eq!(state.status(), TailscaleStatus::Unconfirmed);
        }
        state.observe(line);
        assert!(matches!(state.status(), TailscaleStatus::SignIn(_)));
        assert!(!format!("{state:?}").contains("example_123"));
        assert!(!crate::application::redact_sensitive_text(line, "", &[]).contains("example_123"));
        state.observe(r#"time="2026" level=info msg="[Tailscale](Verge-Tailscale) AuthLoop: state is Running; done""#);
        assert_eq!(state.status(), TailscaleStatus::Authorized { ipv4: None });
    }
}
