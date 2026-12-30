//! 守护进程侧的 Unix socket IPC 服务端。
//!
//! 线程模型：一个 accept 线程接受连接；每条连接一个读线程（帧解码 → 事件队列）
//! 和一个写线程（消费发送队列 → 写 socket）。backend 事件循环只通过
//! [`IpcServerEvent`] 与 [`IpcServer`] 交互，不在 socket 上阻塞。

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{BufReader, BufWriter, ErrorKind},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender, SyncSender, TrySendError},
    },
};

use crate::domain::{RealtimeEvent, RealtimeTopic};
use crate::ui::UiRequestEnvelope;

#[cfg(unix)]
use super::peer::peer_uid;
use super::{
    frame,
    protocol::{ClientMessage, DaemonMessage},
    transport::{
        IpcListener, IpcStream, PendingIpcStream, accept_pending, bind_listener, connect_stream,
    },
};

/// backend 事件循环消费的服务器事件。
#[derive(Debug)]
pub enum IpcServerEvent {
    /// 新连接完成 Hello 握手。backend 据此发 Welcome 或 Duplicate。
    Connected {
        conn_id: u64,
        protocol_version: u32,
        app_version: String,
        maintenance: bool,
        channel: String,
        agent: bool,
    },
    Request {
        conn_id: u64,
        envelope: Box<UiRequestEnvelope>,
    },
    Disconnected {
        conn_id: u64,
    },
}

/// 绑定失败的原因。
#[derive(Debug)]
pub enum ServerError {
    /// socket 上已有活守护进程。
    AlreadyRunning,
    Io(std::io::Error),
}

/// 向单条连接发送失败的分类。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SendError {
    /// 连接已断开。
    Disconnected,
    /// 发送队列满（客户端消费过慢），连接将被关闭。
    Full,
}

struct ConnectionHandle {
    writer_tx: SyncSender<ClientMessage>,
    socket: IpcStream,
    writer_done: Receiver<()>,
    graceful: Arc<AtomicBool>,
    hotkey_events: Arc<AtomicBool>,
    network_events: Arc<AtomicBool>,
}

impl ConnectionHandle {
    fn accepts(&self, event: &RealtimeEvent) -> bool {
        match event {
            RealtimeEvent::GlobalHotkeyStatus(_) => self.hotkey_events.load(Ordering::Relaxed),
            RealtimeEvent::NetworkChanged => self.network_events.load(Ordering::Relaxed),
            _ => true,
        }
    }
}

/// Keep slow GUI clients from retaining hundreds of full connection snapshots.
const WRITER_QUEUE_CAPACITY: usize = 32;

pub struct IpcServer {
    events_tx: Sender<IpcServerEvent>,
    connections: Mutex<HashMap<u64, ConnectionHandle>>,
    subscriptions: Mutex<HashMap<u64, HashSet<RealtimeTopic>>>,
    primary: Mutex<Option<u64>>,
    next_conn_id: AtomicU64,
    shutdown: Arc<AtomicBool>,
    listener: Mutex<Option<IpcListener>>,
    socket_path: std::path::PathBuf,
}

impl IpcServer {
    /// 绑定 socket。若路径上已有可连接的守护，返回 [`ServerError::AlreadyRunning`]；
    /// 残留的 stale socket 会被清理后重新绑定。
    /// 返回服务器句柄与 backend 事件循环消费的事件接收端。
    pub fn bind(socket_path: &Path) -> Result<(Arc<Self>, Receiver<IpcServerEvent>), ServerError> {
        if socket_path.exists() {
            match connect_stream(socket_path) {
                Ok(_) => return Err(ServerError::AlreadyRunning),
                Err(_) => {
                    let _ = fs::remove_file(socket_path);
                }
            }
        }
        if let Some(parent) = socket_path.parent() {
            fs::create_dir_all(parent).map_err(ServerError::Io)?;
        }
        let listener = bind_listener(socket_path).map_err(ServerError::Io)?;
        let (events_tx, events_rx) = mpsc::channel();
        let server = Arc::new(Self {
            events_tx,
            connections: Mutex::new(HashMap::new()),
            subscriptions: Mutex::new(HashMap::new()),
            primary: Mutex::new(None),
            next_conn_id: AtomicU64::new(1),
            shutdown: Arc::new(AtomicBool::new(false)),
            listener: Mutex::new(Some(listener)),
            socket_path: socket_path.to_path_buf(),
        });
        Ok((server, events_rx))
    }

    /// 启动 accept 线程。只调用一次。
    pub fn spawn_accept(self: &Arc<Self>) {
        let listener = self
            .listener
            .lock()
            .unwrap()
            .take()
            .expect("spawn_accept must only be called once");
        let shutdown = self.shutdown.clone();
        let this = self.clone();
        std::thread::spawn(move || {
            loop {
                if shutdown.load(Ordering::Acquire) {
                    break;
                }
                match accept_pending(&listener) {
                    Ok(pending) => {
                        if shutdown.load(Ordering::Acquire) {
                            break;
                        }
                        this.spawn_pending_connection(pending);
                    }
                    Err(_) if shutdown.load(Ordering::Acquire) => break,
                    Err(_) => {}
                }
            }
        });
    }

    fn spawn_pending_connection(self: &Arc<Self>, pending: PendingIpcStream) {
        #[cfg(unix)]
        {
            if let Ok(stream) = pending.authenticate() {
                self.spawn_connection(stream);
            }
        }
        #[cfg(not(unix))]
        {
            let this = self.clone();
            let shutdown = self.shutdown.clone();
            std::thread::spawn(move || {
                if shutdown.load(Ordering::Acquire) {
                    return;
                }
                if let Ok(stream) = pending.authenticate()
                    && !shutdown.load(Ordering::Acquire)
                {
                    this.spawn_connection(stream);
                }
            });
        }
    }

    fn spawn_connection(self: &Arc<Self>, stream: IpcStream) {
        #[cfg(unix)]
        {
            // 只接受同一用户的连接。
            match peer_uid(&stream) {
                Ok(uid) if uid == unsafe { libc::geteuid() } => {}
                _ => return,
            }
        }
        let conn_id = self.next_conn_id.fetch_add(1, Ordering::Relaxed);
        let Ok(reader_stream) = stream.try_clone() else {
            return;
        };
        let Ok(writer_stream) = stream.try_clone() else {
            return;
        };
        let (writer_tx, writer_rx) = mpsc::sync_channel::<ClientMessage>(WRITER_QUEUE_CAPACITY);
        let (done_tx, writer_done) = mpsc::channel();
        let graceful = Arc::new(AtomicBool::new(false));
        let writer_graceful = graceful.clone();
        let hotkey_events = Arc::new(AtomicBool::new(false));
        let network_events = Arc::new(AtomicBool::new(false));
        if stream
            .set_write_timeout(Some(std::time::Duration::from_secs(2)))
            .is_err()
        {
            return;
        }
        self.connections.lock().unwrap().insert(
            conn_id,
            ConnectionHandle {
                writer_tx,
                socket: stream,
                writer_done,
                graceful,
                hotkey_events: hotkey_events.clone(),
                network_events: network_events.clone(),
            },
        );
        std::thread::spawn(move || {
            let mut writer = BufWriter::new(writer_stream);
            while let Ok(message) = writer_rx.recv() {
                let closed = matches!(message, ClientMessage::Closed { .. });
                if frame::write_message(&mut writer, &message).is_err() || closed {
                    break;
                }
            }
            if writer_graceful.load(Ordering::Acquire) {
                let _ = frame::write_message(
                    &mut writer,
                    &ClientMessage::Closed {
                        reason: "daemon_shutdown".into(),
                    },
                );
            }
            let _ = writer.get_ref().shutdown(std::net::Shutdown::Both);
            let _ = done_tx.send(());
        });
        let events_tx = self.events_tx.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(reader_stream);
            // 第一帧必须是 Hello。
            let (protocol_version, app_version, maintenance, channel, agent) =
                match frame::read_message::<DaemonMessage>(&mut reader) {
                    Ok(DaemonMessage::Hello {
                        protocol_version,
                        app_version,
                        maintenance,
                        channel,
                        agent,
                        hotkey_events: requested,
                        network_events: requested_network_events,
                    }) => {
                        hotkey_events.store(requested, Ordering::Relaxed);
                        network_events.store(requested_network_events, Ordering::Relaxed);
                        (protocol_version, app_version, maintenance, channel, agent)
                    }
                    _ => {
                        let _ = events_tx.send(IpcServerEvent::Disconnected { conn_id });
                        return;
                    }
                };
            if events_tx
                .send(IpcServerEvent::Connected {
                    conn_id,
                    protocol_version,
                    app_version,
                    maintenance,
                    channel,
                    agent,
                })
                .is_err()
            {
                return;
            }
            while let Ok(DaemonMessage::Request(envelope)) =
                frame::read_message::<DaemonMessage>(&mut reader)
            {
                if maintenance
                    && !matches!(
                        envelope.request,
                        crate::ui::UiRequest::Profile(crate::domain::AppCommand::QuitApplication)
                    )
                {
                    break;
                }
                if events_tx
                    .send(IpcServerEvent::Request { conn_id, envelope })
                    .is_err()
                {
                    break;
                }
            }
            let _ = events_tx.send(IpcServerEvent::Disconnected { conn_id });
        });
    }

    /// 向单条连接发送消息。连接不存在或队列满时返回错误。
    pub fn send(&self, conn_id: u64, message: ClientMessage) -> Result<(), SendError> {
        let connections = self.connections.lock().unwrap();
        let Some(handle) = connections.get(&conn_id) else {
            return Err(SendError::Disconnected);
        };
        match handle.writer_tx.try_send(message) {
            Ok(()) => Ok(()),
            Err(error) => {
                // Callers may ignore SendError. Close the socket so a reliable
                // command response cannot disappear and leave the UI pending forever.
                let _ = handle.socket.shutdown(std::net::Shutdown::Both);
                Err(match error {
                    TrySendError::Full(_) => SendError::Full,
                    TrySendError::Disconnected(_) => SendError::Disconnected,
                })
            }
        }
    }

    /// 把实时事件批量按订阅表分发。无订阅的连接不发送；
    /// `Reconnecting` 视为全局事件，发给任意有订阅的连接。
    pub fn broadcast_realtime(&self, events: &[RealtimeEvent]) {
        if events.is_empty() {
            return;
        }
        let connections = self.connections.lock().unwrap();
        if connections.is_empty() {
            return;
        }
        let subscriptions = self.subscriptions.lock().unwrap();
        if subscriptions.is_empty() {
            return;
        }
        for (conn_id, handle) in connections.iter() {
            let Some(topics) = subscriptions.get(conn_id) else {
                continue;
            };
            let batch: Vec<RealtimeEvent> = events
                .iter()
                .filter(|event| handle.accepts(event))
                .filter(|event| match event_topic(event) {
                    Some(topic) => topics.contains(&topic),
                    None => true,
                })
                .cloned()
                .collect();
            if !batch.is_empty() {
                let _ = handle
                    .writer_tx
                    .try_send(ClientMessage::RealtimeBatch(batch));
            }
        }
    }

    /// 广播面向 GUI 的全局事件（例如 MCP 写操作提醒），即使主 GUI 尚未订阅
    /// Traffic/Logs 主题也能收到。
    pub fn broadcast_gui_realtime(&self, event: RealtimeEvent) {
        let connections = self.connections.lock().unwrap();
        if connections.is_empty() {
            return;
        }
        let primary = *self.primary.lock().unwrap();
        let subscriptions = self.subscriptions.lock().unwrap();
        let mut delivered = HashSet::new();
        if let Some(primary_id) = primary
            && let Some(handle) = connections.get(&primary_id)
            && handle.accepts(&event)
        {
            let _ = handle
                .writer_tx
                .try_send(ClientMessage::RealtimeBatch(vec![event.clone()]));
            delivered.insert(primary_id);
        }
        for (&conn_id, handle) in connections.iter() {
            if !handle.accepts(&event)
                || delivered.contains(&conn_id)
                || !subscriptions.contains_key(&conn_id)
            {
                continue;
            }
            let _ = handle
                .writer_tx
                .try_send(ClientMessage::RealtimeBatch(vec![event.clone()]));
        }
    }
    /// 记录某连接的实时订阅。backend 在处理 `StartRealtime` 时调用。
    pub fn set_subscriptions(&self, conn_id: u64, topics: Vec<RealtimeTopic>) {
        self.subscriptions
            .lock()
            .unwrap()
            .insert(conn_id, topics.into_iter().collect());
    }

    /// 清空某连接的订阅。backend 在处理 `StopRealtime` 或连接断开时调用。
    pub fn clear_subscriptions(&self, conn_id: u64) {
        self.subscriptions.lock().unwrap().remove(&conn_id);
    }

    /// 尝试把某连接设为主 GUI 实例。第一个成功的连接成为主实例；
    /// 已存在主实例时返回 false（新连接是重复实例）。
    pub fn try_claim_primary(&self, conn_id: u64) -> bool {
        let mut primary = self.primary.lock().unwrap();
        if primary.is_none() {
            *primary = Some(conn_id);
        }
        *primary == Some(conn_id)
    }

    /// 当前主 GUI 实例连接。
    pub fn primary(&self) -> Option<u64> {
        *self.primary.lock().unwrap()
    }

    /// 释放主实例（主实例断开或退出时调用）。
    pub fn release_primary(&self, conn_id: u64) {
        let mut primary = self.primary.lock().unwrap();
        if *primary == Some(conn_id) {
            *primary = None;
        }
    }

    /// Whether this connection survived handshake validation and has not closed.
    pub fn is_connected(&self, conn_id: u64) -> bool {
        self.connections.lock().unwrap().contains_key(&conn_id)
    }

    /// 主动关闭一条连接（如重复实例）：写队列关闭、订阅与主实例清理。
    /// 对端 socket 由 GUI 进程退出时关闭，读线程随后退出。
    pub fn close(&self, conn_id: u64) {
        self.connections.lock().unwrap().remove(&conn_id);
        self.release_primary(conn_id);
        self.clear_subscriptions(conn_id);
    }

    /// 关闭全部连接并停止 accept。进程退出时兜底。
    pub fn disconnect_clients(&self) {
        // Drain a final Closed frame before closing sockets. A stalled peer is bounded
        // by the common deadline and socket write timeout, never by queue capacity.
        let handles: Vec<_> = self
            .connections
            .lock()
            .unwrap()
            .drain()
            .map(|(_, h)| h)
            .collect();
        for handle in &handles {
            handle.graceful.store(true, Ordering::Release);
        }
        let finishing: Vec<_> = handles
            .into_iter()
            .map(|handle| {
                drop(handle.writer_tx);
                (handle.socket, handle.writer_done)
            })
            .collect();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        for (socket, done) in finishing {
            let _ =
                done.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()));
            let _ = socket.shutdown(std::net::Shutdown::Both);
        }
        *self.primary.lock().unwrap() = None;
        self.subscriptions.lock().unwrap().clear();
    }

    /// 关闭全部连接并停止 accept。进程退出时兜底。
    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::Release);
        self.disconnect_clients();
        let _ = fs::remove_file(&self.socket_path);
    }
}

fn event_topic(event: &RealtimeEvent) -> Option<RealtimeTopic> {
    Some(match event {
        RealtimeEvent::Traffic(_) => RealtimeTopic::Traffic,
        RealtimeEvent::Memory(_) => RealtimeTopic::Memory,
        RealtimeEvent::Connections(_) => RealtimeTopic::Connections,
        RealtimeEvent::Log(_) => RealtimeTopic::Logs,
        RealtimeEvent::Reconnecting { .. }
        | RealtimeEvent::McpActivity(_)
        | RealtimeEvent::McpAuthPending(_)
        | RealtimeEvent::McpClientsUpdated(_)
        | RealtimeEvent::TunFailureAlert(_)
        | RealtimeEvent::GlobalHotkeyStatus(_)
        | RealtimeEvent::NodeRoutesCompared(_)
        | RealtimeEvent::NodeProbeCompleted { .. }
        | RealtimeEvent::NodeDelayCompleted { .. }
        | RealtimeEvent::NetworkChanged => return None,
    })
}

impl From<std::io::Error> for ServerError {
    fn from(error: std::io::Error) -> Self {
        if error.kind() == ErrorKind::AddrInUse {
            ServerError::AlreadyRunning
        } else {
            ServerError::Io(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::protocol::PROTOCOL_VERSION;
    use super::super::transport::stream_pair;
    use super::*;
    use crate::domain::{ConnectionSnapshot, TrafficEvent};
    use crate::ui::{UiResponse, UiResponseEnvelope};

    fn temp_socket(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("verge-ipc-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("daemon.sock")
    }

    #[test]
    fn shutdown_delivers_closed_before_eof_and_releases_connections() {
        let socket = temp_socket("graceful");
        let (server, incoming) = IpcServer::bind(&socket).unwrap();
        server.spawn_accept();
        let mut stream = connect_stream(&socket).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(3)))
            .unwrap();
        frame::write_message(
            &mut stream,
            &DaemonMessage::Hello {
                protocol_version: PROTOCOL_VERSION,
                app_version: "test".into(),
                maintenance: false,
                channel: "stable".into(),
                agent: false,
                hotkey_events: false,
                network_events: false,
            },
        )
        .unwrap();
        let IpcServerEvent::Connected { conn_id, .. } = incoming
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap()
        else {
            panic!("connected expected")
        };
        server.try_claim_primary(conn_id);
        // The client opted out, so it must see Closed next without an unknown wire variant.
        server.broadcast_gui_realtime(RealtimeEvent::GlobalHotkeyStatus(Default::default()));
        server.broadcast_gui_realtime(RealtimeEvent::NetworkChanged);
        server.shutdown();
        assert!(
            matches!(frame::read_message::<ClientMessage>(&mut stream).unwrap(), ClientMessage::Closed { reason } if reason == "daemon_shutdown")
        );
        assert!(frame::read_message::<ClientMessage>(&mut stream).is_err());
        assert!(server.connections.lock().unwrap().is_empty());
        assert!(server.primary().is_none());
    }

    #[test]
    fn bind_rejects_when_already_running() {
        let socket = temp_socket("already-running");
        let (server, _events) = IpcServer::bind(&socket).unwrap();
        server.spawn_accept();
        // 先等 accept 线程就绪。
        std::thread::sleep(std::time::Duration::from_millis(50));
        let second = IpcServer::bind(&socket);
        assert!(matches!(second, Err(ServerError::AlreadyRunning)));
        server.shutdown();
        let _ = std::fs::remove_file(&socket);
    }

    #[test]
    fn stale_socket_is_replaced() {
        let socket = temp_socket("stale");
        std::fs::write(&socket, b"stale").unwrap();
        let (server, _events) = IpcServer::bind(&socket).unwrap();
        assert!(socket.exists());
        server.shutdown();
        let _ = std::fs::remove_file(&socket);
    }

    #[test]
    fn event_topic_maps_every_event_variant() {
        assert_eq!(
            event_topic(&RealtimeEvent::Traffic(TrafficEvent { up: 0, down: 0 })),
            Some(RealtimeTopic::Traffic)
        );
        assert_eq!(
            event_topic(&RealtimeEvent::Connections(ConnectionSnapshot {
                upload_total: 0,
                download_total: 0,
                connection_count: 0,
                connections: vec![],
            })),
            Some(RealtimeTopic::Connections)
        );
        assert_eq!(
            event_topic(&RealtimeEvent::Reconnecting {
                attempt: 1,
                delay: std::time::Duration::from_secs(1),
            }),
            None
        );
        assert_eq!(event_topic(&RealtimeEvent::NetworkChanged), None);
    }

    #[test]
    fn realtime_broadcast_filters_by_subscription() {
        let socket = temp_socket("broadcast");
        let (server, events) = IpcServer::bind(&socket).unwrap();
        std::thread::spawn(move || {
            // 消费事件，避免 channel 阻塞 accept 线程。
            while events.recv().is_ok() {}
        });

        // 模拟一条已连接连接的写端（直接持有 writer 队列的简化验证：
        // 通过真实连接不可行，这里只验证订阅表与事件分类的组合逻辑）。
        let traffic = RealtimeEvent::Traffic(TrafficEvent { up: 1, down: 2 });
        let logs = RealtimeEvent::Log(crate::domain::LogEvent {
            source: crate::domain::LogSource::Mihomo,
            level: "info".into(),
            payload: "x".into(),
        });
        server
            .subscriptions
            .lock()
            .unwrap()
            .insert(7, [RealtimeTopic::Traffic].into_iter().collect());
        let batch = broadcast_batch_for(&server, &[traffic.clone(), logs.clone()], 7);
        assert_eq!(batch, vec![traffic]);
        server.shutdown();
        let _ = std::fs::remove_file(&socket);
    }

    /// 测试辅助：复刻 broadcast_realtime 的过滤逻辑，独立于真实写线程。
    fn broadcast_batch_for(
        server: &IpcServer,
        events: &[RealtimeEvent],
        conn_id: u64,
    ) -> Vec<RealtimeEvent> {
        let subscriptions = server.subscriptions.lock().unwrap();
        let Some(topics) = subscriptions.get(&conn_id) else {
            return vec![];
        };
        events
            .iter()
            .filter(|event| match event_topic(event) {
                Some(topic) => topics.contains(&topic),
                None => true,
            })
            .cloned()
            .collect()
    }

    #[test]
    fn full_reliable_queue_disconnects_instead_of_losing_response() {
        use std::io::Read as _;
        let socket = temp_socket("full-queue");
        let (server, _) = IpcServer::bind(&socket).unwrap();
        let (local, mut peer) = stream_pair().unwrap();
        let (tx, _rx) = mpsc::sync_channel(1);
        server.connections.lock().unwrap().insert(
            99,
            ConnectionHandle {
                writer_tx: tx,
                socket: local,
                writer_done: mpsc::channel().1,
                graceful: Arc::new(AtomicBool::new(false)),
                hotkey_events: Arc::new(AtomicBool::new(false)),
                network_events: Arc::new(AtomicBool::new(false)),
            },
        );
        server.send(99, ClientMessage::ActivateWindow).unwrap();
        assert_eq!(
            server.send(99, ClientMessage::HideWindow),
            Err(SendError::Full)
        );
        peer.set_read_timeout(Some(std::time::Duration::from_secs(1)))
            .unwrap();
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
        server.shutdown();
    }

    #[test]
    fn protocol_messages_roundtrip_through_frames() {
        let envelope = UiResponseEnvelope::realtime(UiResponse::Realtime(RealtimeEvent::Traffic(
            TrafficEvent { up: 0, down: 0 },
        )));
        let message = ClientMessage::Response(Box::new(envelope.clone()));
        let mut buffer = Vec::new();
        frame::write_message(&mut buffer, &message).unwrap();
        let decoded: ClientMessage =
            frame::read_message(&mut std::io::Cursor::new(buffer)).unwrap();
        assert!(matches!(decoded, ClientMessage::Response(_)));
        drop((PROTOCOL_VERSION, envelope));
    }

    #[test]
    fn primary_claim_is_first_wins() {
        let socket = temp_socket("primary");
        let (server, _events) = IpcServer::bind(&socket).unwrap();
        assert!(server.try_claim_primary(1));
        assert!(!server.try_claim_primary(2));
        assert_eq!(server.primary(), Some(1));
        server.release_primary(1);
        assert!(server.try_claim_primary(2));
        server.shutdown();
        let _ = std::fs::remove_file(&socket);
    }

    #[test]
    fn disconnect_clients_delivers_daemon_shutdown_while_keeping_socket_bound() {
        let socket = temp_socket("disconnect-clients");
        let (server, _events) = IpcServer::bind(&socket).unwrap();
        server.spawn_accept();
        let mut stream = connect_stream(&socket).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(2)))
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while server.connections.lock().unwrap().is_empty() && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        server.disconnect_clients();
        assert!(
            socket.exists(),
            "socket file stays bound until server.shutdown() completes cleanup"
        );
        assert!(matches!(
            frame::read_message::<ClientMessage>(&mut stream).unwrap(),
            ClientMessage::Closed { reason } if reason == "daemon_shutdown"
        ));
        server.shutdown();
    }

    #[test]
    fn network_events_gating_respects_hello_opt_in_across_gui_subscribers_and_cli() {
        let socket = temp_socket("network-events-gating");
        let (server, incoming) = IpcServer::bind(&socket).unwrap();
        server.spawn_accept();

        let connect_client = |agent: bool, hotkey_events: bool, network_events: bool| {
            let mut stream = connect_stream(&socket).unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(3)))
                .unwrap();
            frame::write_message(
                &mut stream,
                &DaemonMessage::Hello {
                    protocol_version: PROTOCOL_VERSION,
                    app_version: "test".into(),
                    maintenance: false,
                    channel: "stable".into(),
                    agent,
                    hotkey_events,
                    network_events,
                },
            )
            .unwrap();
            let IpcServerEvent::Connected { conn_id, .. } = incoming
                .recv_timeout(std::time::Duration::from_secs(2))
                .unwrap()
            else {
                panic!("connected expected")
            };
            (stream, conn_id)
        };

        // 1. Primary GUI with network_events=true and NO topic subscriptions.
        let (mut primary_gui, primary_id) = connect_client(false, true, true);
        assert!(server.try_claim_primary(primary_id));
        // 2. Network-only subscribed GUI client (hotkey_events=false, network_events=true).
        let (mut network_only_sub, network_only_id) = connect_client(false, false, true);
        server.set_subscriptions(network_only_id, vec![RealtimeTopic::Traffic]);
        // 3. Hotkey-only subscribed legacy v13 client (hotkey_events=true, network_events=false).
        let (mut hotkey_only_sub, hotkey_only_id) = connect_client(false, true, false);
        server.set_subscriptions(hotkey_only_id, vec![RealtimeTopic::Traffic]);
        // 4. CLI/agent client (network_events=false, hotkey_events=false).
        let (mut cli_client, _cli_id) = connect_client(true, false, false);

        // GUI broadcast delivers NetworkChanged to primary (unsubscribed) and network-only subscriber,
        // while excluding hotkey-only and CLI clients.
        server.broadcast_gui_realtime(RealtimeEvent::NetworkChanged);

        // Mixed realtime batch verifies per-capability gating on broadcast_realtime.
        let traffic = RealtimeEvent::Traffic(TrafficEvent { up: 7, down: 9 });
        let hotkey = RealtimeEvent::GlobalHotkeyStatus(Default::default());
        server.broadcast_realtime(&[
            traffic.clone(),
            hotkey.clone(),
            RealtimeEvent::NetworkChanged,
        ]);
        server.shutdown();

        // Primary GUI (no topic subscription): gets NetworkChanged from broadcast_gui_realtime, then Closed.
        assert!(matches!(
            frame::read_message::<ClientMessage>(&mut primary_gui).unwrap(),
            ClientMessage::RealtimeBatch(batch) if batch == vec![RealtimeEvent::NetworkChanged]
        ));
        assert!(matches!(
            frame::read_message::<ClientMessage>(&mut primary_gui).unwrap(),
            ClientMessage::Closed { reason } if reason == "daemon_shutdown"
        ));

        // Network-only subscriber: gets NetworkChanged from broadcast_gui_realtime,
        // then [Traffic, NetworkChanged] (NO GlobalHotkeyStatus!) from mixed batch, then Closed.
        assert!(matches!(
            frame::read_message::<ClientMessage>(&mut network_only_sub).unwrap(),
            ClientMessage::RealtimeBatch(batch) if batch == vec![RealtimeEvent::NetworkChanged]
        ));
        assert!(matches!(
            frame::read_message::<ClientMessage>(&mut network_only_sub).unwrap(),
            ClientMessage::RealtimeBatch(batch)
                if batch == vec![traffic.clone(), RealtimeEvent::NetworkChanged]
        ));
        assert!(matches!(
            frame::read_message::<ClientMessage>(&mut network_only_sub).unwrap(),
            ClientMessage::Closed { reason } if reason == "daemon_shutdown"
        ));

        // Hotkey-only subscriber: skips NetworkChanged from broadcast_gui_realtime,
        // gets ONLY [Traffic, GlobalHotkeyStatus] from mixed batch, then Closed.
        assert!(matches!(
            frame::read_message::<ClientMessage>(&mut hotkey_only_sub).unwrap(),
            ClientMessage::RealtimeBatch(batch) if batch == vec![traffic, hotkey]
        ));
        assert!(matches!(
            frame::read_message::<ClientMessage>(&mut hotkey_only_sub).unwrap(),
            ClientMessage::Closed { reason } if reason == "daemon_shutdown"
        ));

        // CLI client: gets neither event, sees Closed directly.
        assert!(matches!(
            frame::read_message::<ClientMessage>(&mut cli_client).unwrap(),
            ClientMessage::Closed { reason } if reason == "daemon_shutdown"
        ));
    }
}
