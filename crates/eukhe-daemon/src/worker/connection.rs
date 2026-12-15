//! Client connections: accept, authenticate, and the frame/event plumbing
//! between the worker and its supervisor.
use super::{
    active_session_id_of, anyhow, broadcast, create_daemon_replay_info, current_protocol_info,
    default_client_capabilities, json, normalize_client_capabilities, peer_command_allowed,
    response_failure, response_success, worker_peer_command_allowed, worker_server_capabilities,
    write_frame, write_frame_segments, Arc, AtomicU64, ConnectionRole, Context, DaemonOutbound,
    DaemonResponse, DaemonResumeCursor, Map, Ordering, Result, TransportStream, Value, Worker,
    WorkerRecoveryJournal, DAEMON_APP_VERSION, DAEMON_SCHEMA_ID, DAEMON_SCHEMA_REVISION,
    DEFAULT_PRIVATE_FRAME_LIMITS, PEER_COMMAND_NOT_ALLOWED,
};
use std::collections::HashMap;

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_durable::types::{InputSubmission, ScanOrder, SubmissionQuery, SubmissionState};
use eukhe_types::daemon::{DaemonClientKind, DaemonWorkerCommand, DetachReason};
use serde::Deserialize as _;

/// Result of one connection's authentication command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AuthOutcome {
    Authenticated,
    Failed,
}

/// The commands the connection loop answers or gates itself, parsed once
/// from the frame's `commandType`; every other name reaches `dispatch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoopCommand {
    WorkerAuth,
    PeerAuth,
    RegisterPeerTransport,
    Ping,
    Shutdown,
    Handover,
    CancelRequest,
    /// A wait the supervisor parks (`cancel_request` aborts it).
    Watch,
    Attach,
    Detach,
    Dispatched,
}

impl LoopCommand {
    fn parse(command_type: &str) -> Self {
        match command_type {
            "worker_auth" => Self::WorkerAuth,
            "peer_auth" => Self::PeerAuth,
            "worker_register_peer_transport" => Self::RegisterPeerTransport,
            "worker_ping" => Self::Ping,
            "shutdown" => Self::Shutdown,
            "worker_handover" => Self::Handover,
            "cancel_request" => Self::CancelRequest,
            "wait_for_idle" | "wait_for_headless_completion" => Self::Watch,
            "attach" => Self::Attach,
            "detach" => Self::Detach,
            _ => Self::Dispatched,
        }
    }
}

/// A command's answer as the worker writes it to its connection.
pub(crate) enum WorkerAnswer {
    /// A response serialized at the write.
    Typed(DaemonResponse),
    /// A successful attach, serialized while its transcript was read (no
    /// tree of the whole transcript is built): the response line's bytes
    /// and the active session the frame header names.
    Attached {
        active_session_id: String,
        line: Vec<u8>,
    },
}

impl WorkerAnswer {
    fn success(&self) -> bool {
        match self {
            WorkerAnswer::Typed(response) => response.success,
            WorkerAnswer::Attached { .. } => true,
        }
    }
}

impl From<DaemonResponse> for WorkerAnswer {
    fn from(response: DaemonResponse) -> Self {
        WorkerAnswer::Typed(response)
    }
}

/// Whether the attach transcript keeps its image payloads.
#[derive(Debug, Clone, Copy)]
enum ImagePayloads {
    Kept,
    /// The client asked for `elide_snapshot_images`.
    Elided,
}

impl ImagePayloads {
    fn applied(self, mut row: Value) -> Value {
        match self {
            ImagePayloads::Kept => row,
            ImagePayloads::Elided => {
                crate::snapshot_stream::elide_snapshot_image_payloads(std::slice::from_mut(
                    &mut row,
                ));
                row
            }
        }
    }
}

/// The attach transcript (`messages`), serialized one row at a time: the
/// active context off the mirror, then the streaming partial. It holds the
/// mirror's shared records, so it serializes after the core lock is gone.
struct AttachTranscript {
    entries: Vec<Arc<eukhe_durable::types::EntryRecord>>,
    partial: Option<eukhe_types::pi_ai::AssistantMessage>,
    images: ImagePayloads,
}

impl serde::Serialize for AttachTranscript {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        let partial = self
            .partial
            .as_ref()
            .and_then(super::durable_host::wire_messages::assistant_wire_message)
            .and_then(|partial| serde_json::to_value(partial).ok());
        serializer.collect_seq(
            crate::state_getters::mirror_context_rows(&self.entries)
                .chain(partial)
                .map(|row| self.images.applied(row)),
        )
    }
}

/// The attach result in TS `createAttachResult` key order (the wire byte
/// order): protocol, activeSessionId, state? and messages? (non-slim),
/// snapshot, replay, lastEventSequence, lastEventCursor, client.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AttachResult<'a> {
    protocol: Value,
    active_session_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    state: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    messages: Option<&'a AttachTranscript>,
    snapshot: AttachSnapshot<'a>,
    replay: Value,
    last_event_sequence: u64,
    last_event_cursor: &'a Value,
    client: Value,
}

/// The attach `snapshot`.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AttachSnapshot<'a> {
    active_session_id: &'a str,
    summary: &'a Value,
    state: &'a Value,
    messages: &'a AttachTranscript,
    last_event_sequence: u64,
    last_event_cursor: &'a Value,
    /// RLM child roster; empty for top-level daemon sessions.
    children: &'a [Value],
}

/// One outbound frame: the serialized JSON payload plus its private-frame
/// `outboundType` (`session_event`, `side_question_event`, ...), mirroring the
/// TS worker frame header. The supervisor fans frames out per its own
/// routing (clients attached to the session).
pub(crate) struct OutboundFrame {
    pub(crate) payload: Vec<u8>,
    pub(crate) outbound_type: OutboundType,
    /// The pump-assigned broadcast sequence. Connection sinks use it as a
    /// flush position so response frames cannot overtake event frames.
    pub(crate) seq: u64,
}

impl OutboundFrame {
    pub(crate) fn session_event(payload: Vec<u8>) -> Self {
        OutboundFrame {
            payload,
            outbound_type: OutboundType::SessionEvent,
            seq: 0,
        }
    }

    pub(crate) fn side_question_event(payload: Vec<u8>) -> Self {
        OutboundFrame {
            payload,
            outbound_type: OutboundType::SideQuestionEvent,
            seq: 0,
        }
    }

    /// `editor_permission`: one question to the session's editors, for
    /// the supervisor to route to the client connections that attached
    /// with the `editor_permission` capability.
    pub(crate) fn editor_permission(payload: Vec<u8>) -> Self {
        OutboundFrame {
            payload,
            outbound_type: OutboundType::EditorPermission,
            seq: 0,
        }
    }

    /// `state_tree_update`: new state tree records, for the supervisor to
    /// route to the subscribed client connections.
    pub(crate) fn state_tree_update(payload: Vec<u8>) -> Self {
        OutboundFrame {
            payload,
            outbound_type: OutboundType::StateTreeUpdate,
            seq: 0,
        }
    }

    /// `heartbeats_changed` (TS daemon-mode `broadcastGlobal`): the store's
    /// heartbeat-catalog-change notification, re-broadcast daemon-wide by
    /// the supervisor.
    pub(crate) fn heartbeats_changed() -> Self {
        OutboundFrame {
            payload: br#"{"type":"heartbeats_changed"}"#.to_vec(),
            outbound_type: OutboundType::HeartbeatsChanged,
            seq: 0,
        }
    }

    /// `cron_changed`: the worker's job catalog changed (any job or claim
    /// record written), so the supervisor's cached `cron_list` slice of
    /// this worker is stale. Supervisor-only; never re-broadcast.
    pub(crate) fn cron_changed() -> Self {
        OutboundFrame {
            payload: br#"{"type":"cron_changed"}"#.to_vec(),
            outbound_type: OutboundType::CronChanged,
            seq: 0,
        }
    }
}

/// A private frame's `outboundType` header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutboundType {
    Response,
    SessionEvent,
    SideQuestionEvent,
    EditorPermission,
    StateTreeUpdate,
    HeartbeatsChanged,
    CronChanged,
}

impl OutboundType {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Response => "response",
            Self::SessionEvent => "session_event",
            Self::SideQuestionEvent => "side_question_event",
            Self::EditorPermission => "editor_permission",
            Self::StateTreeUpdate => "state_tree_update",
            Self::HeartbeatsChanged => "heartbeats_changed",
            Self::CronChanged => "cron_changed",
        }
    }

    /// The type a header names; `None` for any other name.
    pub(crate) fn parse(outbound_type: &str) -> Option<Self> {
        Some(match outbound_type {
            "response" => Self::Response,
            "session_event" => Self::SessionEvent,
            "side_question_event" => Self::SideQuestionEvent,
            "editor_permission" => Self::EditorPermission,
            "state_tree_update" => Self::StateTreeUpdate,
            "heartbeats_changed" => Self::HeartbeatsChanged,
            "cron_changed" => Self::CronChanged,
            _ => return None,
        })
    }
}

/// The worker's outbound event pump: one sequence-stamped broadcast stream
/// shared by every frame-emitting path (turns, compaction, side questions,
/// status lines). Sequences are assigned under a send guard so channel
/// delivery order matches sequence order, which keeps per-connection flush
/// positions monotonic.
pub(crate) struct EventPump {
    events: broadcast::Sender<Arc<OutboundFrame>>,
    next_seq: AtomicU64,
    send_guard: std::sync::Mutex<()>,
    /// Every connection's outbound sink, for [`EventPump::delivered`]; an
    /// ended connection's entry is dropped at the next registration.
    sinks: std::sync::Mutex<Vec<std::sync::Weak<ConnectionSink>>>,
}

impl EventPump {
    pub(crate) fn new() -> Self {
        let (events, _) = broadcast::channel(4096);
        EventPump {
            events,
            next_seq: AtomicU64::new(0),
            send_guard: std::sync::Mutex::new(()),
            sinks: std::sync::Mutex::new(Vec::new()),
        }
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<Arc<OutboundFrame>> {
        self.events.subscribe()
    }

    /// Count `sink` in [`EventPump::delivered`] for as long as its
    /// connection lives.
    pub(crate) fn register(&self, sink: &Arc<ConnectionSink>) {
        let mut sinks = self
            .sinks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        sinks.retain(|registered| registered.strong_count() > 0);
        sinks.push(Arc::downgrade(sink));
    }

    /// Resolves once every live connection's fan-out flushed the frames up
    /// to `gate` (or ended): a frame broadcast before the call is on every
    /// connection's socket, not only on the one a response goes out on
    /// ([`ConnectionSink`]'s ordering covers that one alone).
    pub(crate) async fn delivered(&self, gate: u64) {
        let sinks: Vec<Arc<ConnectionSink>> = self
            .sinks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter_map(std::sync::Weak::upgrade)
            .collect();
        for sink in sinks {
            sink.wait_flushed(gate).await;
        }
    }

    /// Stamp the frame with the next sequence and broadcast it.
    pub(crate) fn send(&self, mut frame: OutboundFrame) {
        let _guard = self.send_guard.lock().unwrap();
        frame.seq = self.next_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.events.send(Arc::new(frame));
    }

    /// The current broadcast sequence: a response written now must wait for
    /// every frame with a sequence up to this value to be flushed.
    pub(crate) fn current_seq(&self) -> u64 {
        self.next_seq.load(Ordering::SeqCst)
    }
}

/// One connection's outbound state: the framed writer plus the fan-out's
/// flush position. The TS worker writes session events synchronously while
/// a command runs, so its command response always follows them; the Rust
/// fan-out is a separate task, so response writes wait for the fan-out to
/// catch up to the sequence they observed (`wait_flushed`), restoring the
/// same ordering contract: events emitted during a command are written
/// before the command's response, never after it.
pub(crate) struct ConnectionSink {
    pub(crate) writer:
        Arc<tokio::sync::Mutex<Box<dyn eukhe_types::platform::transport::AsyncWriteHalf>>>,
    /// The fan-out's flush position; `FLUSH_CLOSED` once the fan-out ended.
    /// Watch semantics: a send with zero live receivers is dropped, so
    /// the sink keeps a permanent receiver and every position update is
    /// stored even while no response is waiting.
    flushed: tokio::sync::watch::Sender<u64>,
    _flushed_anchor: tokio::sync::watch::Receiver<u64>,
    /// The first broadcast sequence this connection's fan-out can receive:
    /// frames older than this were broadcast before the connection
    /// subscribed and are never delivered to it, so a gate below `entry_seq`
    /// is already satisfied.
    entry_seq: u64,
}

/// The fan-out either wrote every frame or the connection ended; a waiting
/// response proceeds on both paths.
const FLUSH_CLOSED: u64 = u64::MAX;

impl ConnectionSink {
    pub(crate) fn new(
        writer: Arc<tokio::sync::Mutex<Box<dyn eukhe_types::platform::transport::AsyncWriteHalf>>>,
        entry_seq: u64,
    ) -> Self {
        let (flushed, flushed_anchor) = tokio::sync::watch::channel(0);
        ConnectionSink {
            writer,
            flushed,
            _flushed_anchor: flushed_anchor,
            entry_seq,
        }
    }

    /// Record the fan-out's position after one processed frame (written or
    /// skipped for role reasons: a skipped frame cannot arrive later).
    pub(crate) fn mark_flushed(&self, seq: u64) {
        let _ = self.flushed.send(seq);
    }

    /// The fan-out ended (write failure or closed stream); waiting
    /// responses stop waiting.
    pub(crate) fn mark_closed(&self) {
        let _ = self.flushed.send(FLUSH_CLOSED);
    }

    /// Block until the fan-out flushed `gate` (or ended).
    pub(crate) async fn wait_flushed(&self, gate: u64) {
        // Frames older than `entry_seq` are never delivered to this
        // connection, so a gate below them needs no wait.
        if gate < self.entry_seq {
            return;
        }
        let mut rx = self.flushed.subscribe();
        loop {
            if *rx.borrow_and_update() >= gate {
                return;
            }
            if rx.changed().await.is_err() {
                return;
            }
        }
    }
}

/// Releases a connection's supervisor claim when the connection ends:
/// the supervisor-role connection on the worker's socket is the supervisor's
/// presence proof for the orphan-exit monitor, so its end must decrement
/// the claim count on every return path. Inspects the role at drop time —
/// only a connection that authenticated as the supervisor ever claimed.
struct SupervisorClaimRelease {
    role: Arc<std::sync::Mutex<crate::peer::ConnectionRole>>,
    claims: Arc<std::sync::atomic::AtomicUsize>,
}

/// The connection-scoped session-attach guard: its Drop releases the
/// connection's registry entry (every retained id, the anonymous
/// fallback included) and wakes the runner — on EVERY return path of
/// `handle_connection` (the clean EOF arm, the read errors, the
/// malformed/oversized frames, the failed auth), closing the fresh
/// bots' release gaps. A shared client id stays held while any other
/// live connection retains it (the reconnect shape).
struct SessionAttachGuard {
    worker: Arc<Worker>,
    token: String,
}

impl Drop for SessionAttachGuard {
    fn drop(&mut self) {
        self.worker.release_session_attachments(&self.token, true);
    }
}

impl Drop for SupervisorClaimRelease {
    fn drop(&mut self) {
        let supervisor = matches!(
            *self.role.lock().unwrap(),
            crate::peer::ConnectionRole::Supervisor { .. }
        );
        if supervisor {
            self.claims
                .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        }
    }
}

impl Worker {
    /// Serve worker connections until the process is asked to shut down.
    ///
    /// # Errors
    ///
    /// Returns an error when the recovery journal cannot be opened, the
    /// socket path cannot be prepared, the worker socket cannot be
    /// bound, or an accept fails.
    ///
    /// # Panics
    ///
    /// Panics when the recovery mutex is poisoned (a holder panicked
    /// while holding it).
    pub async fn serve(self: Arc<Self>) -> Result<()> {
        *self.recovery.lock().unwrap() = Some(WorkerRecoveryJournal::open(
            &self.config.recovery_journal_path,
        )?);
        super::start_busy_refresh(&self);
        // A worker spawned under a supervisor arms the orphan-exit monitor
        // (TS `startSupervisorMonitor`): nobody else reaps it if the
        // supervisor dies without a graceful stop.
        if !self.config.supervisor_socket_path.as_os_str().is_empty() {
            crate::supervisor_lost::start(self.clone());
        }
        if let Err(error) = crate::socket::prepare_socket_path(&self.config.socket_path).await {
            // The no-listener confirmation of the close handshake: an
            // exit path already parked on the confirmation proceeds (its
            // `None` identity makes the cleanup a no-op) instead of
            // waiting on a listener that will never exist.
            self.listener_closed.notify_one();
            return Err(error);
        }
        // A path too long to name an endpoint binds at a short one it
        // links to; the socket file (macOS) is private from the bind on.
        let listener =
            match eukhe_core::platform::endpoint::bind_endpoint(&self.config.socket_path).await {
                Ok(listener) => listener,
                Err(error) => {
                    let error = error.context(format!(
                        "bind worker socket {}",
                        self.config.socket_path.display()
                    ));
                    self.listener_closed.notify_one();
                    return Err(error);
                }
            };
        // From the bind on, the close handshake is fully asynchronous:
        // an exit path firing anywhere in the setup below (a
        // registration refusal parked in the capture gap, the orphan
        // monitor, a routed shutdown) parks on the confirmation, which
        // only this task emits - after the accept loop has consumed the
        // stored close request and dropped the listener. The close
        // request's permit stays stored while the loop has not armed
        // yet, so the loop consumes it as its first event, and the
        // confirmation always orders an exit path's identity read
        // behind the capture below: a bound listener's own cleanup
        // never reads the gap's `None` identity.
        crate::socket::bind_capture_gap().await;
        // Capture the bound file's identity before anything can replace
        // it (TS daemon-mode.ts:718, the listen callback): the exit
        // cleanups compare against THIS value, never a fresh read, so a
        // successor's file at the same path survives this worker's exit.
        *self.bound_socket_identity.lock().unwrap() =
            crate::socket::socket_identity(&self.config.socket_path);
        // This loop owns the bound listener and hands its close to the
        // exit paths (TS daemon-mode.ts:8011-8018 awaits `server.close()`
        // FIRST and cleans the socket path after): an exiting path
        // requests the close, the loop drops the listener - releasing
        // the bind while every already-accepted connection keeps its own
        // socket - confirms, and parks; the exiting path owns the
        // process from its confirmation on. The arm order is safe
        // against wake loss: a close request that fires while an accept
        // is being handed off leaves its permit stored, and the next
        // loop iteration consumes it.
        let accept_error = loop {
            let stream = tokio::select! {
                accepted = listener.accept() => match accepted {
                    Ok(accepted) => {
                        if std::env::var("EUKHE_DAEMON_DEBUG").is_ok() {
                            eprintln!("[worker {}] accepted connection", std::process::id());
                        }
                        accepted
                    }
                    Err(error) => break Some(anyhow!("worker accept: {error}")),
                },
                () = self.listener_close_requested.notified() => break None,
            };
            let worker = Arc::clone(&self);
            tokio::spawn(async move {
                if let Err(error) = worker.handle_connection(stream).await {
                    eprintln!("eukhe-daemon worker connection error: {error:#}");
                }
            });
        };
        // The graceful close: drop the bound listener so the bind
        // releases, confirm to the exiting path, and park forever (the
        // parked task keeps the runtime - and so the in-flight
        // connections - alive until the exiting path's `process::exit`
        // ends them all).
        drop(listener);
        self.listener_closed.notify_one();
        if let Some(error) = accept_error {
            return Err(error);
        }
        std::future::pending::<Result<()>>().await
    }

    async fn handle_connection(self: Arc<Self>, stream: Box<dyn TransportStream>) -> Result<()> {
        let (reader, writer) = stream.split();
        let writer = Arc::new(tokio::sync::Mutex::new(writer));
        // The connection's event subscription and its entry sequence are
        // captured together (before any awaited write): every frame the
        // receiver can see has a sequence at or above `entry_seq`, which is
        // what the sink's flush barrier gates on.
        let subscription = self.events.subscribe();
        let entry_seq = self.events.current_seq() + 1;
        // The connection's outbound sink: the framed writer plus the
        // fan-out flush position (response writes wait on it; see
        // `ConnectionSink`), registered for the pump's cross-connection
        // delivery barrier.
        let sink = Arc::new(ConnectionSink::new(Arc::clone(&writer), entry_seq));
        self.events.register(&sink);
        // daemon_hello goes out immediately on every connection. The
        // factory lane's advertisement gate reads the settings file
        // (metadata plus a locked read on a cache miss) — off the
        // executor thread, the same spawn_blocking posture as the
        // daemon's other settings reads, and the same fresh-per-connection
        // read the supervisor's hello does.
        let agent_dir = self.config.agent_dir.clone();
        let factory_capabilities =
            tokio::task::spawn_blocking(move || worker_server_capabilities(&agent_dir))
                .await
                .map_err(|error| anyhow::anyhow!("the factory settings read failed: {error:#}"))?;
        let hello = DaemonOutbound::DaemonHello {
            socket_path: self.config.socket_path.to_string_lossy().to_string(),
            protocol: current_protocol_info(),
            schema_id: Some(DAEMON_SCHEMA_ID.to_string()),
            schema_revision: Some(DAEMON_SCHEMA_REVISION),
            app_version: Some(DAEMON_APP_VERSION.to_string()),
            runtime: None,
            supervisor_generation: None,
            supervisor_pid: Some(u64::from(std::process::id())),
            supervisor_owner_token: None,
            supervisor_process_start_id: None,
            supervisor_socket_path: None,
            client_id: crate::util::new_display_id(),
            server_capabilities: factory_capabilities,
            rest: Map::default(),
        };
        let hello_bytes = serde_json::to_vec(&hello)?;
        // A supervisor liveness probe may connect and drop immediately; that
        // is not an error worth reporting (the peer simply went away first).
        if let Err(error) = self
            .write_frame(
                &writer,
                &json!({ "kind": "outbound", "outboundType": "daemon_hello" }),
                &hello_bytes,
            )
            .await
        {
            if std::env::var("EUKHE_DAEMON_DEBUG").is_ok() {
                eprintln!(
                    "[worker {}] hello write failed: {error:#}",
                    std::process::id()
                );
            }
            return Ok(());
        }

        // The connection's authenticated role, shared with the event
        // fan-out task (streaming is gated on it).
        let role = Arc::new(std::sync::Mutex::new(ConnectionRole::Unauthenticated));

        // Releases the supervisor claim this connection may take (see
        // `SupervisorClaimRelease`): the claim's lifetime is the
        // connection's, so every return path (EOF, auth failure, frame
        // error) goes through the same decrement.
        let _claim_release = SupervisorClaimRelease {
            role: Arc::clone(&role),
            claims: Arc::clone(&self.supervisor_claims),
        };

        // Connection-closed signal: the read loop fires it when the peer is
        // gone (EOF, auth failure) or drops it on return. The fan-out task
        // must not outlive the connection - the shared-socket write half it
        // holds keeps the socket fd open, and a per-connection fd leak here
        // (probes, direct clients, peer deliveries) ends in EMFILE for a
        // long-lived worker.
        let (closed_tx, closed_rx) = tokio::sync::watch::channel(false);

        // Event fan-out: this connection's subscription to the shared pump.
        // Only authenticated roles stream: the supervisor always, a session
        // client only while it holds an attach on the session.
        {
            let worker = Arc::clone(&self);
            let sink = Arc::clone(&sink);
            let role = Arc::clone(&role);
            let mut closed = closed_rx;
            tokio::spawn(async move {
                let mut events = subscription;
                loop {
                    tokio::select! {
                        // The read loop ended (or dropped its sender):
                        // release the subscription and the write half so
                        // the socket fd closes.
                        changed = closed.changed() => {
                            let _ = changed;
                            sink.mark_closed();
                            break;
                        }
                        received = events.recv() => {
                            match received {
                                Ok(frame) => {
                                    // A frame this role does not stream still
                                    // advances the flush position: it cannot be
                                    // delivered later, so a gated response must not
                                    // wait for it.
                                    if role.lock().unwrap().streams(frame.outbound_type) {
                                        let active_session_id = active_session_id_of(&frame.payload);
                                        let header = json!({
                                            "kind": "outbound",
                                            "outboundType": frame.outbound_type.as_str(),
                                            "activeSessionId": active_session_id,
                                        });
                                        if worker
                                            .write_frame(&sink.writer, &header, &frame.payload)
                                            .await
                                            .is_err()
                                        {
                                            sink.mark_closed();
                                            break;
                                        }
                                    }
                                    sink.mark_flushed(frame.seq);
                                }
                                Err(broadcast::error::RecvError::Lagged(_)) => {}
                                Err(broadcast::error::RecvError::Closed) => {
                                    sink.mark_closed();
                                    break;
                                }
                            }
                        }
                    }
                }
            });
        }

        // The connection's attach-release guard (the fresh bots'
        // findings: the release must run on EVERY return path - the
        // clean EOF, the read errors, the malformed frames, the auth
        // failures - and it is connection-scoped, so a shared client id
        // survives a reconnect's first close). The guard's Drop releases
        // the token's registry entry + wakes the runner.
        let connection_token = crate::util::new_display_id();
        let _attach_release = SessionAttachGuard {
            worker: Arc::clone(&self),
            token: connection_token.clone(),
        };
        let mut reader =
            crate::framing::PrivateFrameReader::new(reader, DEFAULT_PRIVATE_FRAME_LIMITS);
        // The supervisor's parked watches on this connection, by frame
        // request id: a `cancel_request` (the watch's requester went
        // away) aborts the wait instead of leaving it parked until the
        // session next goes idle.
        let parked_watches: Arc<std::sync::Mutex<HashMap<String, tokio::task::AbortHandle>>> =
            Arc::default();
        loop {
            let frame: Option<crate::framing::PrivateFrame> = reader.read_frame().await?;
            let Some(frame) = frame else {
                // Peer closed: wake the fan-out so it drops the write half.
                let _ = closed_tx.send(true);
                // The connection's session attaches release via the
                // guard's Drop (every return path - this EOF arm, the
                // read errors, the malformed frames, the auth failures:
                // the `?` exits drop the guard too).
                break;
            };
            let command_type = frame
                .header
                .get("commandType")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let request_id = frame
                .header
                .get("requestId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let command = LoopCommand::parse(&command_type);
            let mut payload: Value = serde_json::from_slice(&frame.payload)
                .with_context(|| format!("invalid worker command JSON for {command_type}"))?;
            if std::env::var("EUKHE_DAEMON_DEBUG").is_ok() {
                eprintln!("[worker {}] got command {command_type}", std::process::id());
            }

            let current_role = role.lock().unwrap().clone();
            match current_role {
                ConnectionRole::Unauthenticated => {
                    // The first command authenticates the connection; a
                    // failed authentication ends it (TS worker branch).
                    let outcome = self
                        .authenticate_connection(command, &payload, &request_id, &role, &sink)
                        .await;
                    if outcome == AuthOutcome::Failed {
                        // Failed auth ends the connection: wake the fan-out
                        // so it releases the write half (and the fd).
                        let _ = closed_tx.send(true);
                        break;
                    }
                }
                ConnectionRole::Supervisor { ref generation } => {
                    if command == LoopCommand::RegisterPeerTransport {
                        let response =
                            self.handle_worker_register_peer_transport(&payload, generation);
                        self.write_response_frame(&sink, &request_id, response)
                            .await;
                        continue;
                    }
                    // The supervisor's responsiveness probe answers here,
                    // on the connection loop itself: a worker that still
                    // reads its socket is running, however long its
                    // commands take.
                    if command == LoopCommand::Ping {
                        let response = response_success(None, "worker_ping", None);
                        self.write_response_frame(&sink, &request_id, response)
                            .await;
                        continue;
                    }
                    // Shutdown stays sequential: the reply must precede the
                    // exit. Every other command runs concurrently, like the
                    // TS daemon's async handlers: a long-running command (a
                    // turn, a compaction) must not block aborts or state
                    // reads from other clients.
                    if command == LoopCommand::Shutdown {
                        let response = self.dispatch(&command_type, &payload).await;
                        // The reply must precede the exit (the response is
                        // consumed by the write), so capture the outcome
                        // before handing the response over. The durable
                        // close tail lands BEFORE the reply: the supervisor
                        // escalates against a still-running worker as soon
                        // as the reply arrives, and a tail after the reply
                        // would race that signal (the leaked socket file).
                        let response = if response.success {
                            match self.finish_close().await {
                                Ok(()) => response,
                                Err(error) => response_failure(
                                    None,
                                    "shutdown",
                                    &format!("durable close failed: {error:#}"),
                                    None,
                                ),
                            }
                        } else {
                            response
                        };
                        let success = response.success;
                        self.write_response_frame(&sink, &request_id, response)
                            .await;
                        if success {
                            std::process::exit(0);
                        }
                        continue;
                    }
                    // The handover stays sequential too: its reply precedes
                    // the exit. It has no close tail (the session is not
                    // closed; the next worker resumes it from storage).
                    if command == LoopCommand::Handover {
                        let response = self.dispatch(&command_type, &payload).await;
                        let success = response.success;
                        self.write_response_frame(&sink, &request_id, response)
                            .await;
                        if success {
                            std::process::exit(0);
                        }
                        continue;
                    }
                    if command == LoopCommand::CancelRequest {
                        let watch = match serde_json::from_value(payload) {
                            Ok(DaemonWorkerCommand::CancelRequest { request_id, .. }) => {
                                parked_watches
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .remove(&request_id)
                            }
                            Ok(_) | Err(_) => None,
                        };
                        if let Some(watch) = watch {
                            watch.abort();
                        }
                        continue;
                    }
                    let watch = command == LoopCommand::Watch;
                    let worker = Arc::clone(&self);
                    let sink = Arc::clone(&sink);
                    let parked = Arc::clone(&parked_watches);
                    // The registration happens under the lock the task's
                    // own removal takes, so a fast task cannot finish
                    // before its entry exists.
                    let mut registry = parked_watches
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let task_request_id = request_id.clone();
                    let task = tokio::spawn(async move {
                        let response = worker.answer(&command_type, &payload).await;
                        worker
                            .write_response_frame(&sink, &task_request_id, response)
                            .await;
                        if watch {
                            parked
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .remove(&task_request_id);
                        }
                    });
                    if watch {
                        registry.insert(request_id, task.abort_handle());
                    }
                }
                ConnectionRole::SessionClient { ref session } => {
                    // The connection token rides the attach/detach payloads
                    // (the registry keys this connection's retained ids
                    // by it; a failed attach's release is the idempotent
                    // no-op).
                    if matches!(command, LoopCommand::Attach | LoopCommand::Detach) {
                        if let Some(object) = payload.as_object_mut() {
                            object.insert("connectionToken".to_string(), json!(connection_token));
                        }
                    }
                    // A direct peer may only run session-plane commands for
                    // the grant's session (TS `peerClaims` gate).
                    if !peer_command_allowed(&command_type, &payload, &session.grant) {
                        let failure = response_failure(
                            Some(&request_id),
                            &command_type,
                            PEER_COMMAND_NOT_ALLOWED,
                            None,
                        );
                        self.write_response_frame(&sink, &request_id, failure).await;
                        continue;
                    }
                    // Session-plane commands run concurrently for the same
                    // reason as the supervisor arm above.
                    let worker = Arc::clone(&self);
                    let sink = Arc::clone(&sink);
                    let session = Arc::clone(session);
                    tokio::spawn(async move {
                        let response = worker.answer(&command_type, &payload).await;
                        // The attach/detach bookkeeping reads the outcome
                        // before the write consumes the response.
                        let success = response.success();
                        if success {
                            match command {
                                LoopCommand::Attach => session.mark_attached(),
                                LoopCommand::Detach => session.mark_detached(),
                                LoopCommand::WorkerAuth
                                | LoopCommand::PeerAuth
                                | LoopCommand::RegisterPeerTransport
                                | LoopCommand::Ping
                                | LoopCommand::Shutdown
                                | LoopCommand::Handover
                                | LoopCommand::CancelRequest
                                | LoopCommand::Watch
                                | LoopCommand::Dispatched => {}
                            }
                        }
                        worker
                            .write_response_frame(&sink, &request_id, response)
                            .await;
                    });
                }
                ConnectionRole::PeerWorker { ref session } => {
                    // A peer worker delivers agent messages only, for the
                    // grant's session; everything else bounces with the TS
                    // gate string.
                    if !worker_peer_command_allowed(&command_type, &payload, &session.grant) {
                        let failure = response_failure(
                            Some(&request_id),
                            &command_type,
                            PEER_COMMAND_NOT_ALLOWED,
                            None,
                        );
                        self.write_response_frame(&sink, &request_id, failure).await;
                        continue;
                    }
                    // Delivery runs concurrently, like the other planes.
                    let worker = Arc::clone(&self);
                    let sink = Arc::clone(&sink);
                    tokio::spawn(async move {
                        let response = worker.dispatch(&command_type, &payload).await;
                        worker
                            .write_response_frame(&sink, &request_id, response)
                            .await;
                    });
                }
            }
        }
        Ok(())
    }

    /// Authenticate one connection's first command: `worker_auth` promotes
    /// the connection to the supervisor role, `peer_auth` to a session
    /// client role holding a burned single-use grant. Writes the response.
    async fn authenticate_connection(
        self: &Arc<Self>,
        command: LoopCommand,
        payload: &Value,
        request_id: &str,
        role: &Arc<std::sync::Mutex<ConnectionRole>>,
        sink: &ConnectionSink,
    ) -> AuthOutcome {
        if command == LoopCommand::PeerAuth {
            return self.handle_peer_auth(payload, request_id, role, sink).await;
        }
        if command != LoopCommand::WorkerAuth {
            let failure = response_failure(
                Some(request_id),
                "worker_auth",
                "Worker authentication failed",
                None,
            );
            self.write_response_frame(sink, request_id, failure).await;
            return AuthOutcome::Failed;
        }
        match self.authenticate(payload) {
            Ok(()) => {
                if std::env::var("EUKHE_DAEMON_DEBUG").is_ok() {
                    eprintln!("[worker {}] auth ok", std::process::id());
                }
                let generation = payload
                    .get("supervisorGeneration")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                // The roster capability is always granted; the peer
                // transport capability rides on the worker instance
                // id, like the TS worker.
                let mut capabilities = vec!["agent_roster".to_string()];
                if !self.config.worker_instance_id.is_empty() {
                    capabilities.push("direct_peer_transport".to_string());
                }
                let success = response_success(
                    Some(request_id),
                    "worker_auth",
                    Some(json!({ "capabilities": capabilities })),
                );
                *role.lock().unwrap() = ConnectionRole::Supervisor { generation };
                self.supervisor_claims
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                self.write_response_frame(sink, request_id, success).await;
                AuthOutcome::Authenticated
            }
            Err(error) => {
                let failure =
                    response_failure(Some(request_id), "worker_auth", &error.to_string(), None);
                self.write_response_frame(sink, request_id, failure).await;
                AuthOutcome::Failed
            }
        }
    }

    fn authenticate(&self, payload: &Value) -> Result<()> {
        let token = payload
            .get("token")
            .and_then(Value::as_str)
            .unwrap_or_default();
        // TS `worker_auth` validation: token, generation, pid, socket path are
        // mandatory; instance and process-start ids only checked when present.
        if token.is_empty() || token != self.config.token {
            return Err(anyhow!("Worker authentication failed"));
        }
        if payload
            .get("supervisorGeneration")
            .and_then(Value::as_str)
            .is_none()
        {
            return Err(anyhow!("Worker authentication failed"));
        }
        let pid = payload
            .get("supervisorPid")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if pid == 0 {
            return Err(anyhow!("Worker authentication failed"));
        }
        if payload
            .get("supervisorSocketPath")
            .and_then(Value::as_str)
            .is_none()
        {
            return Err(anyhow!("Worker authentication failed"));
        }
        if let Some(instance) = payload.get("workerInstanceId") {
            if !instance.is_null()
                && instance.as_str() != Some("")
                && instance.as_str().map(str::to_string)
                    != Some(self.config.worker_instance_id.clone())
            {
                return Err(anyhow!("Worker authentication failed"));
            }
        }
        Ok(())
    }

    pub(crate) async fn write_frame(
        &self,
        writer: &Arc<tokio::sync::Mutex<Box<dyn eukhe_types::platform::transport::AsyncWriteHalf>>>,
        header: &Value,
        payload: &[u8],
    ) -> Result<()> {
        let mut guard = writer.lock().await;
        write_frame(&mut *guard, header, payload, DEFAULT_PRIVATE_FRAME_LIMITS)
            .await
            .context("write private frame")
    }

    /// Write a frame whose payload skips the whole-frame re-buffer (see
    /// `write_frame_segments`); the response path serializes its payload
    /// once and hands it straight to the socket.
    pub(crate) async fn write_frame_segments(
        &self,
        writer: &Arc<tokio::sync::Mutex<Box<dyn eukhe_types::platform::transport::AsyncWriteHalf>>>,
        header: &Value,
        payload: &[u8],
    ) -> Result<()> {
        let mut guard = writer.lock().await;
        write_frame_segments(&mut *guard, header, payload, DEFAULT_PRIVATE_FRAME_LIMITS)
            .await
            .context("write private frame")
    }

    /// Write one command response. The response is CONSUMED: its trees and
    /// the serialized payload drop before the trim, so every transient the
    /// response path allocated returns to the OS in the phase that peaked
    /// (before, the response outlived the trim and its freed heap stayed
    /// in the arenas until the next large phase).
    pub(crate) async fn write_response_frame(
        &self,
        sink: &ConnectionSink,
        request_id: &str,
        response: impl Into<WorkerAnswer>,
    ) {
        // Flush barrier: every event frame broadcast before this response
        // reaches the connection's writer first, so a command response
        // never overtakes the events its command emitted (the TS worker
        // gets this ordering for free from synchronous writes).
        sink.wait_flushed(self.events.current_seq()).await;
        let mut header = json!({
            "kind": "outbound",
            "requestId": request_id,
            "outboundType": OutboundType::Response.as_str(),
        });
        // The attach family's response header carries the scalars the
        // supervisor's routed bookkeeping reads (success, the attach's
        // active session), so the response PAYLOAD can relay to the client
        // by bytes. The header is the worker socket's own routing frame;
        // direct-attach clients read it as a JSON object and ignore fields
        // they do not know.
        let payload = match response.into() {
            WorkerAnswer::Typed(response) => {
                if matches!(response.command.as_str(), "attach" | "reattach") {
                    header["ok"] = json!(response.success);
                    if let Some(active_session_id) = response
                        .data
                        .as_ref()
                        .and_then(|data| data.get("activeSessionId"))
                        .and_then(Value::as_str)
                    {
                        header["activeSessionId"] = json!(active_session_id);
                    }
                }
                // Serialize the line from the borrowed trees (no
                // per-response payload clone); the wire bytes are identical
                // to the tree-built line.
                crate::protocol::response_line_bytes(&response)
            }
            WorkerAnswer::Attached {
                active_session_id,
                line,
            } => {
                header["ok"] = json!(true);
                header["activeSessionId"] = json!(active_session_id);
                line
            }
        };
        // Write the frame without re-buffering the payload.
        if let Err(error) = self
            .write_frame_segments(&sink.writer, &header, &payload)
            .await
        {
            eprintln!("eukhe-daemon worker response write failed: {error:#}");
        }
    }
}

impl Worker {
    /// The failure text of the tool round cap the main conversation's last
    /// run stopped at (its newest placed input settled `run_limit`): no
    /// transcript message carries it, so the attach snapshot does.
    pub(crate) async fn run_limit_error(&self) -> Option<String> {
        let hosted = self.hosted("attach").ok()?;
        let main = hosted.main().ok()?.id();
        let storage = Arc::clone(hosted.harness().storage());
        let detail = hosted
            .harness()
            .read_on_line(async move {
                let query = SubmissionQuery {
                    conversation_id: Some(main),
                    status: None,
                    order: Some(ScanOrder::Descending),
                };
                let mut cursor = None;
                loop {
                    let page = storage
                        .scan_submissions(&query, 8, cursor.as_ref(), &BACKGROUND_CONTEXT)
                        .await?;
                    let newest = page
                        .items
                        .into_iter()
                        .find_map(|record| match record.state {
                            SubmissionState::Input(InputSubmission::Unanswered {
                                entry: Some(_),
                                reason,
                                detail,
                            }) => Some(detail.filter(|_| reason == "run_limit")),
                            SubmissionState::Input(
                                InputSubmission::Placed { .. } | InputSubmission::Done { .. },
                            ) => Some(None),
                            SubmissionState::Input(
                                InputSubmission::Queued
                                | InputSubmission::Unanswered { entry: None, .. },
                            )
                            | SubmissionState::Write(_) => None,
                        });
                    match (newest, page.next) {
                        (Some(detail), _) => return Ok(detail),
                        (None, Some(next)) => cursor = Some(next),
                        (None, None) => return Ok(None),
                    }
                }
            })
            .await
            .ok()??;
        detail.as_str().map(str::to_owned)
    }

    /// One command's answer: an attach serialized while its transcript is
    /// read, every other command typed.
    pub(crate) async fn answer(&self, command_type: &str, payload: &Value) -> WorkerAnswer {
        match command_type {
            "attach" => self.attach_answer(payload, self.run_limit_error().await),
            _ => WorkerAnswer::Typed(self.dispatch(command_type, payload).await),
        }
    }

    /// The attach as a typed response (the in-process `dispatch` form): the
    /// line [`Self::attach_answer`] writes, read back.
    pub(crate) fn handle_attach(
        &self,
        payload: &Value,
        run_limit_error: Option<String>,
    ) -> DaemonResponse {
        match self.attach_answer(payload, run_limit_error) {
            WorkerAnswer::Typed(response) => response,
            WorkerAnswer::Attached { line, .. } => serde_json::from_slice(&line)
                .unwrap_or_else(|error| response_failure(None, "attach", &error.to_string(), None)),
        }
    }

    fn attach_answer(&self, payload: &Value, run_limit_error: Option<String>) -> WorkerAnswer {
        if let Err(response) = self.hosted("attach") {
            return WorkerAnswer::Typed(response);
        }
        // Warm the context-tree cache at every (re)attach (the operators'
        // Esc agents-view round trip re-attaches): the background walk
        // fills the cache while the client rebuilds its view, so the
        // next `/context` finds it ready instead of walking the artifact
        // tree inline.
        self.poke_context_tree_refresh();
        let client_id = payload
            .get("clientId")
            .and_then(Value::as_str)
            .unwrap_or("anonymous")
            .to_string();
        // An attach without a kind (older clients) is interactive.
        let client_kind = payload
            .get("clientKind")
            .and_then(|kind| DaemonClientKind::deserialize(kind).ok())
            .unwrap_or_default();
        let capabilities = payload
            .get("capabilities")
            .and_then(Value::as_array)
            .map_or_else(default_client_capabilities, |array| {
                normalize_client_capabilities(
                    &array
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect::<Vec<_>>(),
                )
            });
        // The supervisor's routed attach carries the CLIENT's own normalized
        // capability set here (the supervisor forces slim for the
        // worker-facing behavior but the client result echoes the client's
        // set); a direct-attach client sends none and keeps the normalized
        // request set, exactly as before.
        let echoed_client_capabilities = payload
            .get("clientCapabilities")
            .and_then(Value::as_array)
            .map(|array| {
                array
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<String>>()
            });
        let resume_cursor = payload
            .get("resumeCursor")
            .cloned()
            .filter(|value| !value.is_null())
            .and_then(|value| serde_json::from_value::<DaemonResumeCursor>(value).ok());

        let mut core = self.core.lock().unwrap();
        // The connection-scoped registry (the fresh bots' release
        // findings): the attach's retention is keyed by the connection
        // token so the release on ANY return path (the guard's Drop)
        // removes exactly what this connection retained — a missing
        // clientId's `anonymous` fallback included. The core lock stays
        // held (the registry's lock nests inside it — the same order
        // the release path uses).
        //
        // The core retain rides the registration's verdict: a token the
        // guard already released (the close beat the detached handler)
        // must not recreate an unowned hold - the registry entry stays
        // empty, so nothing would ever release it and the idle
        // passivation's unattached gate closes forever. A routed attach
        // without a connection token (the supervisor's shape) owns its
        // lifecycle on the routed detach path, so its retain stands.
        let retained = match payload.get("connectionToken").and_then(Value::as_str) {
            Some(token) => self.register_session_attach(token, &client_id),
            None => true,
        };
        if retained {
            // A client is back: the session is no longer left.
            core.left_at_ms = None;
            // An editor (an ACP attach) is asked about each irreversible
            // effect of the session.
            let editor = client_kind != DaemonClientKind::Watch
                && echoed_client_capabilities
                    .as_ref()
                    .unwrap_or(&capabilities)
                    .iter()
                    .any(|cap| cap == crate::editor_permission::EDITOR_PERMISSION_CAPABILITY);
            core.editor_client_ids.retain(|id| id != &client_id);
            if editor {
                core.editor_client_ids.push(client_id.clone());
            }
            match client_kind {
                // A watch shows the session only: it is not an attached
                // client for the kernel release.
                DaemonClientKind::Watch => core.attached_client_ids.retain(|id| id != &client_id),
                DaemonClientKind::Gateway | DaemonClientKind::Interactive => {
                    if !core.attached_client_ids.iter().any(|id| id == &client_id) {
                        core.attached_client_ids.push(client_id.clone());
                    }
                }
            }
        }
        let summary = self.summary_locked(&core);
        // The image-payload elision (the image-heavy session-open fix): a
        // client that advertised `elide_snapshot_images` reads the
        // transcript without the base64 payloads (their fallback-only
        // metadata rows travel in the marker); the client's own set is
        // the worker-facing `capabilities` here unless the supervisor's
        // routed attach carried the client's set in `clientCapabilities`.
        let client_capabilities = echoed_client_capabilities
            .clone()
            .unwrap_or_else(|| capabilities.clone());
        let images = if crate::snapshot_stream::wants_image_elision(&client_capabilities) {
            ImagePayloads::Elided
        } else {
            ImagePayloads::Kept
        };
        let mut state = self.connection_state_locked(&core);
        state.run_limit_error = run_limit_error;
        let last_event_sequence = core.last_event_sequence;
        let generation = core.generation.clone();
        let active_session_id = core.active_session_id.clone();
        let replay =
            create_daemon_replay_info(resume_cursor.as_ref(), last_event_sequence, &generation);
        let cursor = json!({ "generation": generation, "sequence": last_event_sequence });
        let summary_value = serde_json::to_value(&summary).unwrap_or(Value::Null);
        let state_value = serde_json::to_value(&state).unwrap_or(Value::Null);
        // The shown conversation's active context (TS `session.state.messages`:
        // the compaction summary first, then the kept entries), from the same
        // mirror the event sequence advances with: its shared records are
        // taken under the lock and serialized after it. A streaming assistant
        // message is part of the attach state: the client shows the in-flight
        // partial, later `message_update`s continue it.
        let mirror = core.view.as_ref().map(|view| view.translator.mirror());
        let transcript = AttachTranscript {
            entries: mirror.map_or_default(|mirror| mirror.entries.clone()),
            partial: mirror.and_then(|mirror| mirror.partial.clone()),
            images,
        };
        drop(core);
        // Slim clients read summary/messages from the snapshot; duplicating
        // them at the top level would serialize the history twice per attach
        // (port of `createAttachResult`).
        let slim = capabilities.iter().any(|cap| cap == "slim_attach");
        let line = crate::protocol::success_line_bytes(
            "attach",
            &AttachResult {
                protocol: json!({ "name": "eukhe.daemon", "version": 7 }),
                active_session_id: &active_session_id,
                state: (!slim).then_some(&summary_value),
                messages: (!slim).then_some(&transcript),
                snapshot: AttachSnapshot {
                    active_session_id: &active_session_id,
                    summary: &summary_value,
                    state: &state_value,
                    messages: &transcript,
                    last_event_sequence,
                    last_event_cursor: &cursor,
                    children: &[],
                },
                replay: json!(replay),
                last_event_sequence,
                last_event_cursor: &cursor,
                client: json!({
                    "id": client_id,
                    "capabilities": echoed_client_capabilities.unwrap_or(capabilities),
                }),
            },
        );
        // Client-env adoption (TS `adoptClientEnv`): a pane opening an
        // env-less session (e.g. cron-created) hands its Herdr identity
        // to the reporter — adopt-if-absent, never overwrite: a session
        // that already reports for its creating pane keeps it, so
        // watchers must not send env at all (the client contract) and a
        // second pane cannot steal the identity mid-session.
        {
            let client_env: std::collections::BTreeMap<String, String> = payload
                .get("env")
                .cloned()
                .and_then(|env| serde_json::from_value(env).ok())
                .map_or_default(|env| crate::herdr::filter_client_env(&env));
            if let Some(config) = crate::herdr::HerdrConfig::from_env(&client_env) {
                let (active, session_ref, rlm_depth) = {
                    let core = self.core.lock().unwrap();
                    (
                        core.is_busy(),
                        Worker::herdr_session_ref(&core),
                        core.rlm_depth,
                    )
                };
                if rlm_depth == 0 {
                    // The adopt is check-and-install under ONE lock
                    // hold (no await inside): two concurrent attaches
                    // cannot both observe the slot disabled and each
                    // install a reporter — the loser would flip the
                    // pane with a stray report. The first attach wins,
                    // the second's is a no-op, and a watcher that sends
                    // no env never reaches here at all.
                    let mut slot = self.herdr.lock().unwrap();
                    if !slot.enabled() {
                        let generation = self
                            .herdr_generation
                            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                            + 1;
                        let reporter = crate::herdr::HerdrReporter::start(
                            config,
                            session_ref.clone(),
                            generation,
                            std::sync::Arc::clone(&self.herdr_generation),
                        );
                        reporter.session_started(active, session_ref);
                        *slot = reporter;
                    }
                }
            }
        }

        match line {
            Ok(line) => WorkerAnswer::Attached {
                active_session_id,
                line,
            },
            Err(error) => WorkerAnswer::Typed(response_failure(
                None,
                "attach",
                &format!("Session attach result could not be serialized: {error}"),
                None,
            )),
        }
    }

    /// Register one connection's retained attach (the per-connection
    /// registry's insert arm; the connection token keys it - a shared
    /// client id across two connections is held by BOTH entries and the
    /// core keeps it until the last one releases). A token the guard
    /// already released is REJECTED (the round-8 bots' finding: the
    /// attach dispatch is detached, so the connection's close can beat
    /// the handler's registration - a late registration would recreate
    /// an unowned attachment that leaks the hold forever). The verdict
    /// rides back to the caller: the attach's CORE retain is taken only
    /// on an accepted registration (the interleave harness's residual
    /// finding - the round-8 belt closed the registry entry, but the
    /// ungated core push still leaked the id in `attached_client_ids`
    /// with no registry entry left to release it).
    pub(crate) fn register_session_attach(&self, token: &str, client_id: &str) -> bool {
        let mut attachments = self.session_attachments.lock().unwrap();
        if self.released_attach_tokens.lock().unwrap().contains(token) {
            return false;
        }
        let ids = attachments.entry(token.to_string()).or_default();
        if !ids.iter().any(|id| id == client_id) {
            ids.push(client_id.to_string());
        }
        true
    }

    /// Release one connection's retained attaches (the registry's
    /// release arm, run from the connection guard's Drop on every return
    /// path AND the explicit detach command): a shared id leaves the
    /// core only when no other live connection holds it.
    pub(crate) fn release_session_attachments(&self, token: &str, final_release: bool) {
        // `final_release` (the guard's Drop) marks the token dead - the
        // connection is gone, so a late registration from its detached
        // attach handler is rejected (the round-8 race belt, now
        // bounded: only FINAL releases enter the set, and the set caps
        // at 8192 - the round-9 bots' unbounded-growth finding). The
        // explicit DETACH is NOT final (the round-9 bots' finding: the
        // connection lives on - a later re-attach on the same
        // connection must re-register or the close would find no entry
        // and leak the hold).
        if final_release {
            let mut released = self.released_attach_tokens.lock().unwrap();
            // Clear before the insert: the token released right now is
            // the one most likely to race a late registration, so the
            // overflow must never forget it.
            if released.len() >= 8192 {
                released.clear();
            }
            released.insert(token.to_string());
        }
        let mut core = self.core.lock().unwrap();
        let ids = {
            // The attachments' lock nests INSIDE the core lock (the
            // same order the attach path uses).
            let mut attachments = self.session_attachments.lock().unwrap();
            attachments.remove(token).unwrap_or_default()
        };
        if ids.is_empty() {
            return;
        }
        for id in &ids {
            let held_elsewhere = self
                .session_attachments
                .lock()
                .unwrap()
                .values()
                .any(|other| other.iter().any(|entry| entry == id));
            if !held_elsewhere {
                core.attached_client_ids.retain(|entry| entry != id);
                core.editor_client_ids.retain(|entry| entry != id);
            }
        }
        self.editor_permissions.detached(&core);
    }

    pub(crate) fn handle_detach(&self, payload: &Value) -> DaemonResponse {
        let client_id = payload
            .get("clientId")
            .and_then(Value::as_str)
            .unwrap_or("anonymous")
            .to_string();
        self.side_questions.abort_for_client(&client_id);
        // The detaching client's input-pause leases go with the detach
        // (TS worker `detach` arm releases the client's pauses).
        self.release_input_pauses_for_detach(&client_id);
        // The connection-scoped release first (the token's entry drops
        // the id — the shared-id reconnect keeps its own hold); the
        // direct core retain below stays as the detach's own belt (the
        // explicit detach command is the connection's own intent).
        if let Some(token) = payload.get("connectionToken").and_then(Value::as_str) {
            self.release_session_attachments(token, false);
        }
        let mut core = self.core.lock().unwrap();
        // The belt is scoped (the fresh bots' sibling-hold finding): the
        // explicit detach removes the id only when no other live
        // connection still retains it (a reconnect sharing the client
        // id keeps its own hold - the same set-membership rule the
        // registry's release applies).
        let held_elsewhere = self
            .session_attachments
            .lock()
            .unwrap()
            .values()
            .any(|other| other.iter().any(|entry| entry == &client_id));
        if !held_elsewhere {
            core.attached_client_ids.retain(|id| id != &client_id);
            core.editor_client_ids.retain(|id| id != &client_id);
        }
        self.editor_permissions.detached(&core);
        // The last client left the session for another one: the idle
        // window shrinks to the left grace (the park re-arms it now).
        let left = core.attached_client_ids.is_empty()
            && payload
                .get("reason")
                .and_then(|reason| DetachReason::deserialize(reason).ok())
                == Some(DetachReason::Switch);
        if left {
            core.left_at_ms = Some(crate::util::now_ms());
        }
        drop(core);
        if left {
            self.park_notify.notify_one();
        }
        response_success(None, "detach", None)
    }
}
