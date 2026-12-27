use super::{
    ControllerEndpoint,
    controller::{MihomoClient, TcpControllerTransport},
    endpoint::ControllerStream,
};
#[cfg(unix)]
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::{
    collections::VecDeque,
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::domain::{
    AppError, Connection, ConnectionSnapshot, ErrorCode, RealtimeEvent, RealtimeTopic,
};
use serde::Deserialize;
use tungstenite::{
    Error as WebSocketError, Message, client,
    client::IntoClientRequest,
    http::{HeaderValue, header::AUTHORIZATION},
};

fn topic_path(topic: RealtimeTopic, log_level: &str) -> &'static str {
    match topic {
        RealtimeTopic::Traffic => "/traffic",
        RealtimeTopic::Memory => "/memory",
        RealtimeTopic::Connections => "/connections?interval=1000",
        RealtimeTopic::Logs => match log_level {
            "debug" => "/logs?level=debug",
            "warning" => "/logs?level=warning",
            "error" => "/logs?level=error",
            "silent" => "/logs?level=silent",
            _ => "/logs?level=info",
        },
    }
}

#[derive(Clone, Debug)]
pub struct RealtimeOptions {
    pub connect_timeout: Duration,
    pub read_timeout: Duration,
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
    pub buffer_capacity: usize,
}

impl Default for RealtimeOptions {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(2),
            read_timeout: Duration::from_millis(200),
            initial_backoff: Duration::from_millis(100),
            max_backoff: Duration::from_secs(5),
            buffer_capacity: 128,
        }
    }
}

impl RealtimeOptions {
    fn validate(&self) -> Result<(), AppError> {
        if self.buffer_capacity == 0
            || self.initial_backoff.is_zero()
            || self.max_backoff < self.initial_backoff
            || self.read_timeout.is_zero()
        {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "invalid Mihomo realtime options",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
struct EventBuffer {
    capacity: usize,
    events: Arc<Mutex<VecDeque<RealtimeEvent>>>,
}

impl EventBuffer {
    fn new(capacity: usize) -> Self {
        Self {
            capacity,
            events: Arc::new(Mutex::new(VecDeque::with_capacity(capacity))),
        }
    }

    fn push(&self, event: RealtimeEvent) {
        let mut events = self.events.lock().expect("realtime event mutex poisoned");
        // A connection event replaces the whole table. Keep only its newest snapshot
        // while the daemon is busy with a command, instead of up to 128 tables.
        if matches!(event, RealtimeEvent::Connections(_)) {
            events.retain(|pending| !matches!(pending, RealtimeEvent::Connections(_)));
        }
        if events.len() == self.capacity {
            events.pop_front();
        }
        events.push_back(event);
    }

    fn drain(&self) -> Vec<RealtimeEvent> {
        self.events
            .lock()
            .expect("realtime event mutex poisoned")
            .drain(..)
            .collect()
    }
}

#[cfg(unix)]
struct WakePipe {
    read: OwnedFd,
    write: OwnedFd,
}

#[cfg(unix)]
impl WakePipe {
    fn new() -> io::Result<Self> {
        let mut fds = [0 as libc::c_int; 2];
        // SAFETY: fds points to a valid 2-int buffer; returned descriptors are owned uniquely.
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let read = unsafe { OwnedFd::from_raw_fd(fds[0]) };
        let write = unsafe { OwnedFd::from_raw_fd(fds[1]) };
        for fd in [read.as_raw_fd(), write.as_raw_fd()] {
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
            if flags >= 0 {
                unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) };
            }
            unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
        }
        Ok(Self { read, write })
    }

    fn wake(&self) {
        let byte = [1u8];
        // SAFETY: non-blocking 1-byte write to owned pipe fd; EAGAIN simply means already woken.
        let _ = unsafe { libc::write(self.write.as_raw_fd(), byte.as_ptr().cast(), 1) };
    }

    fn read_fd(&self) -> libc::c_int {
        self.read.as_raw_fd()
    }
}

pub struct RealtimeSubscription {
    cancel: Arc<AtomicBool>,
    #[cfg(unix)]
    wake: Option<Arc<WakePipe>>,
    events: EventBuffer,
    worker: Option<JoinHandle<()>>,
}

impl RealtimeSubscription {
    #[cfg(test)]
    pub(crate) fn for_shutdown_test(cancel: Arc<AtomicBool>, worker: JoinHandle<()>) -> Self {
        Self {
            cancel,
            #[cfg(unix)]
            wake: None,
            events: EventBuffer::new(1),
            worker: Some(worker),
        }
    }

    pub fn spawn(
        controller: impl Into<ControllerEndpoint>,
        secret: impl Into<String>,
        topic: RealtimeTopic,
        options: RealtimeOptions,
    ) -> Result<Self, AppError> {
        options.validate()?;
        let controller = controller.into();
        if !controller.is_local() {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Mihomo realtime controller must use a loopback address",
            ));
        }
        let secret = secret.into();
        if secret.chars().any(char::is_control) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "Mihomo controller secret contains control characters",
            ));
        }

        let cancel = Arc::new(AtomicBool::new(false));
        #[cfg(unix)]
        let wake = WakePipe::new().ok().map(Arc::new);
        let events = EventBuffer::new(options.buffer_capacity);
        let worker_cancel = Arc::clone(&cancel);
        #[cfg(unix)]
        let worker_wake = wake.clone();
        let worker_events = events.clone();
        let worker = thread::spawn(move || {
            run_subscription(
                &controller,
                &secret,
                topic,
                &options,
                &worker_cancel,
                #[cfg(unix)]
                worker_wake.as_deref(),
                &worker_events,
            );
        });
        Ok(Self {
            cancel,
            #[cfg(unix)]
            wake,
            events,
            worker: Some(worker),
        })
    }

    pub fn drain(&self) -> Vec<RealtimeEvent> {
        self.events.drain()
    }

    pub(crate) fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
        #[cfg(unix)]
        if let Some(wake) = &self.wake {
            wake.wake();
        }
    }

    pub fn stop(&mut self) {
        self.cancel();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for RealtimeSubscription {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run_subscription(
    controller: &ControllerEndpoint,
    secret: &str,
    topic: RealtimeTopic,
    options: &RealtimeOptions,
    cancel: &AtomicBool,
    #[cfg(unix)] wake: Option<&WakePipe>,
    events: &EventBuffer,
) {
    let mut attempt = 0_u32;
    while !cancel.load(Ordering::Acquire) {
        if let Ok(mut socket) = connect_stream(controller, secret, topic, options) {
            #[cfg(unix)]
            let nonblocking = wake.is_some() && socket.get_ref().set_nonblocking(true).is_ok();
            #[cfg(not(unix))]
            let _ = socket
                .get_ref()
                .set_read_timeout(options.read_timeout.min(Duration::from_millis(25)));
            let mut received_event = false;
            loop {
                if cancel.load(Ordering::Acquire) {
                    #[cfg(unix)]
                    if nonblocking {
                        let _ = socket.get_ref().set_nonblocking(false);
                    }
                    let _ = socket.close(None);
                    return;
                }
                match socket.read() {
                    Ok(Message::Text(text)) => {
                        if let Ok(event) = parse_event(topic, text.as_str()) {
                            events.push(event);
                            received_event = true;
                        }
                    }
                    Ok(Message::Binary(bytes)) => {
                        if let Ok(text) = std::str::from_utf8(&bytes)
                            && let Ok(event) = parse_event(topic, text)
                        {
                            events.push(event);
                            received_event = true;
                        }
                    }
                    Ok(Message::Close(_)) => break,
                    Ok(_) => {}
                    Err(WebSocketError::Io(error))
                        if matches!(
                            error.kind(),
                            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                        ) =>
                    {
                        #[cfg(unix)]
                        if nonblocking && let Some(wake) = wake {
                            let mut fds = [
                                libc::pollfd {
                                    fd: socket.get_ref().as_raw_fd(),
                                    events: libc::POLLIN,
                                    revents: 0,
                                },
                                libc::pollfd {
                                    fd: wake.read_fd(),
                                    events: libc::POLLIN,
                                    revents: 0,
                                },
                            ];
                            // SAFETY: fds points to 2 valid pollfd entries with open descriptors.
                            unsafe {
                                libc::poll(fds.as_mut_ptr(), 2, -1);
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
            if received_event {
                attempt = 0;
            }
        }
        if cancel.load(Ordering::Acquire) {
            break;
        }
        attempt = attempt.saturating_add(1);
        let multiplier = 1_u32 << attempt.saturating_sub(1).min(8);
        let delay = options
            .initial_backoff
            .saturating_mul(multiplier)
            .min(options.max_backoff);
        events.push(RealtimeEvent::Reconnecting { attempt, delay });
        #[cfg(unix)]
        cancellable_sleep(delay, cancel, wake);
        #[cfg(not(unix))]
        cancellable_sleep(delay, cancel);
    }
}

fn connect_stream(
    controller: &ControllerEndpoint,
    secret: &str,
    topic: RealtimeTopic,
    options: &RealtimeOptions,
) -> Result<tungstenite::WebSocket<ControllerStream>, AppError> {
    // Read the effective configuration on every connection, including after a
    // profile/settings reload. The logs endpoint has its own independent threshold.
    let log_level = if topic == RealtimeTopic::Logs {
        let transport = match controller {
            ControllerEndpoint::Tcp(address) => {
                TcpControllerTransport::new(*address, secret, options.connect_timeout)?
            }
            #[cfg(unix)]
            ControllerEndpoint::Unix(path) => {
                TcpControllerTransport::unix(path.clone(), options.connect_timeout)?
            }
        };
        MihomoClient::new(transport).log_level()?
    } else {
        String::new()
    };
    open_stream(controller, secret, topic_path(topic, &log_level), options)
}

pub(super) fn open_stream(
    controller: &ControllerEndpoint,
    secret: &str,
    path: &str,
    options: &RealtimeOptions,
) -> Result<tungstenite::WebSocket<ControllerStream>, AppError> {
    let stream = controller
        .connect(options.connect_timeout)
        .map_err(realtime_error)?;
    stream
        .set_timeout(options.read_timeout)
        .map_err(realtime_error)?;
    let mut request = format!("ws://{}{path}", controller.host())
        .into_client_request()
        .map_err(realtime_error)?;
    request.headers_mut().insert(
        AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {secret}")).map_err(realtime_error)?,
    );
    client(request, stream)
        .map(|(socket, _)| socket)
        .map_err(realtime_error)
}

fn parse_event(topic: RealtimeTopic, text: &str) -> Result<RealtimeEvent, AppError> {
    match topic {
        RealtimeTopic::Traffic => serde_json::from_str(text)
            .map(RealtimeEvent::Traffic)
            .map_err(realtime_error),
        RealtimeTopic::Memory => serde_json::from_str(text)
            .map(RealtimeEvent::Memory)
            .map_err(realtime_error),
        RealtimeTopic::Logs => {
            // Attribution belongs to the producer boundary, not to the message body.
            #[derive(serde::Deserialize)]
            struct CoreLog {
                #[serde(rename = "type")]
                level: String,
                payload: String,
            }
            let CoreLog { level, payload } = serde_json::from_str(text).map_err(realtime_error)?;
            Ok(RealtimeEvent::Log(crate::domain::LogEvent {
                source: crate::domain::LogSource::Mihomo,
                level,
                payload,
            }))
        }
        RealtimeTopic::Connections => parse_connections(text).map(RealtimeEvent::Connections),
    }
}

pub(super) fn parse_connections(text: &str) -> Result<ConnectionSnapshot, AppError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ConnectionsMessage {
        upload_total: u64,
        download_total: u64,
        connections: Option<Vec<RawConnection>>,
    }
    #[derive(Default, Deserialize)]
    #[serde(rename_all = "camelCase", default)]
    struct RawConnection {
        id: String,
        metadata: Metadata,
        upload: u64,
        download: u64,
        start: String,
        chains: Vec<String>,
        rule: String,
        rule_payload: String,
    }
    #[derive(Default, Deserialize)]
    #[serde(rename_all = "camelCase", default)]
    struct Metadata {
        network: String,
        #[serde(rename = "sourceIP")]
        source_ip: String,
        #[serde(deserialize_with = "deserialize_port")]
        source_port: u16,
        #[serde(rename = "destinationIP")]
        destination_ip: String,
        #[serde(deserialize_with = "deserialize_port")]
        destination_port: u16,
        host: String,
        process: String,
        process_path: String,
    }
    let message: ConnectionsMessage = serde_json::from_str(text).map_err(realtime_error)?;
    let connections = message
        .connections
        .unwrap_or_default()
        .into_iter()
        .map(|connection| Connection {
            id: connection.id,
            network: connection.metadata.network,
            source: format_endpoint(
                &connection.metadata.source_ip,
                connection.metadata.source_port,
            ),
            destination: format_endpoint(
                &connection.metadata.destination_ip,
                connection.metadata.destination_port,
            ),
            host: connection.metadata.host,
            process: if connection.metadata.process.is_empty() {
                connection.metadata.process_path
            } else {
                connection.metadata.process
            },
            upload: connection.upload,
            download: connection.download,
            start: connection.start,
            rule: connection.rule,
            rule_payload: connection.rule_payload,
            chains: connection.chains,
        })
        .collect::<Vec<_>>();
    Ok(ConnectionSnapshot {
        upload_total: message.upload_total,
        download_total: message.download_total,
        connection_count: connections.len(),
        connections,
    })
}

// Mihomo serializes metadata ports as decimal strings. Accept numeric ports
// too, while retaining u16 validation and the default for omitted fields.
fn deserialize_port<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<u16, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Port {
        Number(u16),
        Text(String),
    }
    match Port::deserialize(deserializer)? {
        Port::Number(port) => Ok(port),
        Port::Text(port) => port.parse().map_err(serde::de::Error::custom),
    }
}

fn format_endpoint(host: &str, port: u16) -> String {
    if host.is_empty() {
        String::new()
    } else if port == 0 {
        host.to_owned()
    } else if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

#[cfg(unix)]
fn cancellable_sleep(delay: Duration, cancel: &AtomicBool, wake: Option<&WakePipe>) {
    if let Some(wake) = wake {
        let deadline = Instant::now() + delay;
        while !cancel.load(Ordering::Acquire) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let timeout_ms = remaining.as_millis().min(i32::MAX as u128) as i32;
            let mut fds = [libc::pollfd {
                fd: wake.read_fd(),
                events: libc::POLLIN,
                revents: 0,
            }];
            // SAFETY: single valid pollfd pointing to owned wake pipe read end.
            unsafe {
                libc::poll(fds.as_mut_ptr(), 1, timeout_ms.max(1));
            }
        }
        return;
    }
    let deadline = Instant::now() + delay;
    while !cancel.load(Ordering::Acquire) && Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        thread::sleep(Duration::from_millis(10).min(remaining));
    }
}

#[cfg(not(unix))]
fn cancellable_sleep(delay: Duration, cancel: &AtomicBool) {
    let deadline = Instant::now() + delay;
    while !cancel.load(Ordering::Acquire) && Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        thread::sleep(Duration::from_millis(10).min(remaining));
    }
}

fn realtime_error(error: impl std::fmt::Display) -> AppError {
    AppError::new(ErrorCode::CoreUnavailable, error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{LogEvent, MemoryEvent, TrafficEvent};

    fn check_idle_shutdown(
        endpoint: ControllerEndpoint,
        accept: impl FnOnce() -> ControllerStream + Send + 'static,
    ) {
        let peer = thread::spawn(move || {
            let stream = accept();
            stream.set_timeout(Duration::from_secs(3)).unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            socket
                .send(Message::Text(r#"{"up":1,"down":2}"#.into()))
                .unwrap();
            assert!(matches!(socket.read().unwrap(), Message::Close(_)));
        });
        let mut subscription = RealtimeSubscription::spawn(
            endpoint,
            "test",
            RealtimeTopic::Traffic,
            RealtimeOptions {
                read_timeout: Duration::from_secs(5),
                ..RealtimeOptions::default()
            },
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if subscription
                .drain()
                .iter()
                .any(|event| matches!(event, RealtimeEvent::Traffic(_)))
            {
                break;
            }
            assert!(Instant::now() < deadline, "subscription did not establish");
            thread::sleep(Duration::from_millis(5));
        }
        let stop_started = Instant::now();
        subscription.cancel();
        subscription.stop();
        assert!(
            stop_started.elapsed() < Duration::from_millis(200),
            "idle realtime stop should wake immediately instead of waiting for read_timeout"
        );
        subscription.stop();
        assert!(subscription.worker.is_none());
        peer.join().unwrap();
    }

    #[test]
    fn shutdown_idle_tcp_subscription_closes_peer_and_joins_worker() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        check_idle_shutdown(listener.local_addr().unwrap().into(), move || {
            ControllerStream::Tcp(listener.accept().unwrap().0)
        });
    }

    #[test]
    #[cfg(unix)]
    fn shutdown_idle_unix_subscription_closes_peer_and_joins_worker() {
        let path =
            std::path::PathBuf::from(format!("/tmp/verge-ws-stop-{}.sock", std::process::id()));
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        check_idle_shutdown(ControllerEndpoint::Unix(path.clone()), move || {
            ControllerStream::Unix(listener.accept().unwrap().0)
        });
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn shutdown_interrupts_long_reconnect_backoff() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let mut subscription = RealtimeSubscription::spawn(
            address,
            "test",
            RealtimeTopic::Traffic,
            RealtimeOptions {
                initial_backoff: Duration::from_secs(5),
                max_backoff: Duration::from_secs(5),
                ..Default::default()
            },
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while !subscription
            .drain()
            .iter()
            .any(|event| matches!(event, RealtimeEvent::Reconnecting { .. }))
        {
            assert!(
                Instant::now() < deadline,
                "subscription did not enter backoff"
            );
            thread::sleep(Duration::from_millis(5));
        }
        let started = Instant::now();
        subscription.stop();
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "stop waited for reconnect backoff"
        );
        assert!(subscription.worker.is_none());
    }

    #[test]
    fn reconnect_reads_current_log_level_before_subscribing() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let worker = thread::spawn(move || {
            for level in ["debug", "info", "silent"] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    stream.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                }
                assert!(
                    String::from_utf8(request)
                        .unwrap()
                        .starts_with("GET /configs ")
                );
                let body = format!(r#"{{"log-level":"{level}"}}"#);
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                )
                .unwrap();
                drop(stream);
                let (stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                // The callback error type is defined by tungstenite.
                #[allow(clippy::result_large_err)]
                let _socket = tungstenite::accept_hdr(
                    stream,
                    |request: &tungstenite::handshake::server::Request, response| {
                        assert_eq!(request.uri().to_string(), format!("/logs?level={level}"));
                        Ok(response)
                    },
                )
                .unwrap();
            }
        });
        for _ in 0..3 {
            let socket = connect_stream(
                &address.into(),
                "",
                RealtimeTopic::Logs,
                &RealtimeOptions::default(),
            )
            .unwrap();
            drop(socket);
        }
        worker.join().unwrap();
    }

    #[test]
    fn parses_all_realtime_payloads() {
        assert_eq!(
            parse_event(RealtimeTopic::Traffic, r#"{"up":12,"down":34}"#).unwrap(),
            RealtimeEvent::Traffic(TrafficEvent { up: 12, down: 34 })
        );
        assert_eq!(
            parse_event(RealtimeTopic::Memory, r#"{"inuse":99,"oslimit":1000}"#).unwrap(),
            RealtimeEvent::Memory(MemoryEvent {
                inuse: 99,
                oslimit: 1000,
            })
        );
        assert_eq!(
            parse_event(
                RealtimeTopic::Connections,
                r#"{"uploadTotal":1,"downloadTotal":2,"connections":[{},{}]}"#,
            )
            .unwrap(),
            RealtimeEvent::Connections(ConnectionSnapshot {
                upload_total: 1,
                download_total: 2,
                connection_count: 2,
                connections: vec![Connection::default(), Connection::default()],
            })
        );
        assert_eq!(
            parse_event(
                RealtimeTopic::Logs,
                r#"{"type":"info","payload":"ready","source":"app"}"#
            )
            .unwrap(),
            RealtimeEvent::Log(LogEvent {
                source: crate::domain::LogSource::Mihomo,
                level: "info".into(),
                payload: "ready".into(),
            })
        );
    }

    #[test]
    fn parses_connection_details_for_ui_and_close_actions() {
        let event = parse_event(
            RealtimeTopic::Connections,
            r#"{"uploadTotal":11,"downloadTotal":22,"connections":[{"id":"abc","metadata":{"network":"tcp","sourceIP":"127.0.0.1","sourcePort":50123,"destinationIP":"1.1.1.1","destinationPort":443,"host":"example.com","process":"Browser"},"upload":3,"download":4,"start":"2026-08-29T12:00:00Z","chains":["Proxy","Node"],"rule":"DomainSuffix","rulePayload":"example.com"}]}"#,
        )
        .unwrap();
        let RealtimeEvent::Connections(snapshot) = event else {
            panic!("expected connections event");
        };
        assert_eq!(snapshot.connection_count, 1);
        assert_eq!(snapshot.connections[0].id, "abc");
        assert_eq!(snapshot.connections[0].source, "127.0.0.1:50123");
        assert_eq!(snapshot.connections[0].destination, "1.1.1.1:443");
        assert_eq!(snapshot.connections[0].host, "example.com");
        assert_eq!(snapshot.connections[0].chains, ["Proxy", "Node"]);
    }

    #[test]
    fn parses_mihomo_string_ports_in_active_connections() {
        let event = parse_event(
            RealtimeTopic::Connections,
            r#"{"uploadTotal":11,"downloadTotal":22,"connections":[{"id":"active","metadata":{"network":"tcp","sourceIP":"127.0.0.1","sourcePort":"50123","destinationIP":"::1","destinationPort":"443","host":"example.com","processPath":"/Applications/Browser"},"upload":3,"download":4,"chains":["DIRECT"],"rule":"Match"}]}"#,
        )
        .unwrap();
        let RealtimeEvent::Connections(snapshot) = event else {
            panic!("expected connections event");
        };
        assert_eq!(snapshot.connection_count, 1);
        assert_eq!(snapshot.upload_total, 11);
        assert_eq!(snapshot.download_total, 22);
        let connection = &snapshot.connections[0];
        assert_eq!(connection.id, "active");
        assert_eq!(connection.source, "127.0.0.1:50123");
        assert_eq!(connection.destination, "[::1]:443");
        assert_eq!(connection.process, "/Applications/Browser");
        assert_eq!((connection.upload, connection.download), (3, 4));
        assert_eq!(connection.chains, ["DIRECT"]);
    }

    #[test]
    fn invalid_connection_ports_remain_errors() {
        for field in ["sourcePort", "destinationPort"] {
            for port in [
                serde_json::json!(-1),
                serde_json::json!(65536),
                serde_json::json!("-1"),
                serde_json::json!("65536"),
                serde_json::json!("https"),
            ] {
                let payload = serde_json::json!({
                    "uploadTotal": 0,
                    "downloadTotal": 0,
                    "connections": [{"metadata": {field: port}}],
                });
                assert!(parse_event(RealtimeTopic::Connections, &payload.to_string()).is_err());
            }
        }
    }

    #[test]
    fn bounded_buffer_drops_oldest_event() {
        let buffer = EventBuffer::new(2);
        for up in 1..=3 {
            buffer.push(RealtimeEvent::Traffic(TrafficEvent { up, down: 0 }));
        }
        assert_eq!(
            buffer.drain(),
            [
                RealtimeEvent::Traffic(TrafficEvent { up: 2, down: 0 }),
                RealtimeEvent::Traffic(TrafficEvent { up: 3, down: 0 }),
            ]
        );
    }

    #[test]
    fn connection_snapshots_replace_pending_tables() {
        let buffer = EventBuffer::new(128);
        for count in 0..500 {
            buffer.push(RealtimeEvent::Connections(ConnectionSnapshot {
                connection_count: count,
                upload_total: 0,
                download_total: 0,
                connections: Vec::new(),
            }));
        }
        let events = buffer.drain();
        assert_eq!(events.len(), 1);
        assert!(matches!(&events[0], RealtimeEvent::Connections(s) if s.connection_count == 499));
    }

    #[test]
    fn unavailable_controller_retries_and_can_be_cancelled() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let mut subscription = RealtimeSubscription::spawn(
            address,
            "secret",
            RealtimeTopic::Traffic,
            RealtimeOptions {
                connect_timeout: Duration::from_millis(20),
                read_timeout: Duration::from_millis(20),
                initial_backoff: Duration::from_millis(10),
                max_backoff: Duration::from_millis(20),
                buffer_capacity: 4,
            },
        )
        .unwrap();
        thread::sleep(Duration::from_millis(35));
        subscription.stop();
        assert!(
            subscription
                .drain()
                .iter()
                .any(|event| matches!(event, RealtimeEvent::Reconnecting { .. }))
        );
    }
}
