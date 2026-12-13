//! JSONL daemon client for Eukhe frontends.
//!
//! Connects to the supervisor's client socket, performs the `daemon_hello`
//! handshake, sends `type: "command"` envelopes, and matches responses by
//! envelope id. Frames that are not responses (session events, list progress,
//! closing notices) are forwarded to the caller through an event channel, so
//! the UI loop can render live session state while requests are in flight.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use eukhe_types::daemon::{
    is_session_plane_daemon_command, DaemonCommand, DaemonCommandEnvelope, DaemonCommandFrameType,
    DaemonProtocolInfo, DaemonResponse, SessionEvent, DAEMON_PROTOCOL_NAME,
    DAEMON_PROTOCOL_VERSION,
};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Map, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};

use crate::direct_transport::{
    connect_direct, read_session_transport_ticket, DirectLink, DIRECT_PEER_TRANSPORT_CAPABILITY,
    TICKET_TIMEOUT_MS,
};

mod budget;
mod errors;
#[cfg(test)]
mod tests;
mod undo;

pub use errors::{
    is_connect_failure, is_daemon_rejection, is_daemon_timeout, is_daemon_unreachable,
    is_foreign_daemon, is_kernel_not_running, rejected_provider_unauthenticated, CommandFailed,
    ForeignDaemon, ForeignGreeting, RequestRejected,
};
use errors::{response_data_or_error, DaemonConnectFailed};

/// Default response timeout (TS `DEFAULT_DAEMON_REQUEST_TIMEOUT_MS`).
pub const DEFAULT_REQUEST_TIMEOUT_MS: u64 = 30_000;
/// Requests whose completion is bounded by the turn itself
/// (`prompt_and_wait`, `wait_for_idle`) use the supervisor's long route
/// timeout so a long turn cannot expire the request.
pub const LONG_RUNNING_REQUEST_TIMEOUT_MS: u64 = 600_000;
/// The socket connect budget of one [`DaemonClient::connect`].
pub const CONNECT_TIMEOUT_MS: u64 = 3_000;
/// Hello handshake budget. A daemon loading a very large session can take
/// well over the 3s TS default to greet.
pub const HELLO_TIMEOUT_MS: u64 = 15_000;
/// Connect attempts before a connect/handshake failure surfaces (the
/// fatal error paths the operator hit: "Timed out after 15000ms waiting
/// for the Eukhe daemon handshake" exited their TUI on the FIRST
/// miss at box load). A loaded or restarting daemon usually greets within
/// the retry window; the caller's error path only runs after the last
/// attempt.
pub(crate) const CONNECT_ATTEMPTS: u32 = 3;
/// The first retry's backoff; each further attempt doubles it.
const CONNECT_RETRY_BACKOFF_MS: u64 = 1_000;

/// The reader keeps its line buffer between lines up to this capacity; a
/// larger one (an attach transcript) is released after its dispatch.
const KEPT_LINE_BYTES: usize = 64 * 1024;

/// The envelope-id prefix of every supervisor-routed request: the id a
/// request is minted under and the filter of the supervisor reader's
/// socket-close failure pass, so a dead supervisor fails exactly the
/// requests it carried.
const SUPERVISOR_REQUEST_PREFIX: &str = "daemon_";

/// The stem of a direct link's envelope-id prefix (`direct_<n>_`): each
/// link mints its ids under it and its reader's EOF sweep fails exactly
/// those, so a replaced link's late close cannot fail a live link's
/// requests.
pub(crate) const DIRECT_REQUEST_PREFIX: &str = "direct_";

/// A non-response frame forwarded to the UI event loop.
#[derive(Debug, Clone)]
pub enum DaemonClientEvent {
    /// `session_event`: one streamed agent/turn event for an attached
    /// session. The frame's `meta.sequence` (the worker's monotonic
    /// event counter -- the same counter the attach cursor rides) rides
    /// along: the cross-view layout handoff's stash keys the LATEST
    /// sequence the run has seen (`view::handoff`), so a turn during
    /// the run advances the stash's key to the value the next attach
    /// reports instead of the run's own stale attach sequence.
    SessionEvent {
        active_session_id: String,
        event: Box<SessionEvent>,
        meta_sequence: u64,
    },
    /// A `session_event` frame whose event this build cannot decode (a
    /// daemon of another build). The client reports it; the event is lost.
    UndecodableSessionEvent {
        active_session_id: String,
        error: String,
    },
    /// `session_closed`: the attached session stopped existing.
    SessionClosed {
        active_session_id: String,
        reason: String,
    },
    /// The direct worker link for `active_session_id` died (the worker
    /// process exited). TS `handleTransportClose` with a direct-transport
    /// loss: "a direct-transport loss is never itself a session loss" --
    /// the UI re-attaches through the supervisor, which respawns the
    /// worker and hands out a fresh peer ticket.
    DirectLinkLost { active_session_id: String },
    /// `session_list_item` progress frame of `list_saved_sessions`: one
    /// saved row as the scan streams it (newest first), tagged with the
    /// request id it belongs to (TS's connection routes the stream to
    /// the originating `listDaemonSavedSessions` callbacks; the agents
    /// view applies only the frames of its own in-flight fetch).
    SessionListItem { session: Value, request_id: String },
    /// `session_list_progress` progress frame of `list_saved_sessions`.
    SessionListProgress { loaded: u64, total: u64 },
    /// `daemon_closing`: the supervisor is going down; `reason` names
    /// the closing (`shutdown` arms the bounded shutdown recovery).
    DaemonClosing { reason: String },
    /// `side_question_event`: one streamed side-question run (the `/btw`
    /// pane tracks the run by its id).
    SideQuestionEvent {
        active_session_id: String,
        event: Value,
    },
    /// `roster_update`: live roster deltas for subscribers (the agents
    /// view): changed entries upsert by agent id, `removed` deletes, and
    /// `resync` replaces the whole roster.
    RosterUpdate {
        changed: Vec<Value>,
        removed: Vec<String>,
        resync: bool,
    },
    /// `heartbeats_changed`: the daemon-global broadcast every client sees
    /// when the heartbeat catalog changes (TS `broadcastGlobal`). The
    /// session view refreshes its open `/heartbeats` picker on it.
    HeartbeatsChanged,
    /// `session_binding`: the supervisor rebound a session to a new active
    /// id (a worker replacement) and the id this client holds is
    /// superseded. The session view re-attaches to the current id so its
    /// event routing follows the session.
    SessionBinding {
        previous_active_session_id: String,
        active_session_id: String,
    },
    /// `state_tree_update`: new records of a session's state tree. Only a
    /// connection that sent `subscribe_state_tree` gets it (`eukhe state
    /// --follow`); the interactive views never subscribe.
    StateTreeUpdate {
        active_session_id: String,
        update: eukhe_types::daemon::StateTreeRecords,
    },
}

/// Every field a non-response frame may carry, borrowed raw off the wire
/// bytes in one scan; only the fields the frame's type needs are decoded,
/// each straight into its typed shape.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InboundFrame<'a> {
    #[serde(rename = "type", default)]
    kind: Option<FrameKind>,
    #[serde(borrow, default)]
    active_session_id: Option<&'a RawValue>,
    #[serde(borrow, default)]
    previous_active_session_id: Option<&'a RawValue>,
    #[serde(borrow, default)]
    event: Option<&'a RawValue>,
    #[serde(borrow, default)]
    meta: Option<&'a RawValue>,
    #[serde(borrow, default)]
    reason: Option<&'a RawValue>,
    #[serde(borrow, default)]
    session: Option<&'a RawValue>,
    #[serde(borrow, default)]
    id: Option<&'a RawValue>,
    #[serde(borrow, default)]
    loaded: Option<&'a RawValue>,
    #[serde(borrow, default)]
    total: Option<&'a RawValue>,
    #[serde(borrow, default)]
    changed: Option<&'a RawValue>,
    #[serde(borrow, default)]
    removed: Option<&'a RawValue>,
    #[serde(borrow, default)]
    resync: Option<&'a RawValue>,
    #[serde(borrow, default)]
    update: Option<&'a RawValue>,
}

/// A frame's `type`; a type this build does not know is `Other`.
#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum FrameKind {
    DaemonHello,
    Response,
    SessionEvent,
    SessionClosed,
    SideQuestionEvent,
    SessionListItem,
    SessionListProgress,
    DaemonClosing,
    RosterUpdate,
    HeartbeatsChanged,
    StateTreeUpdate,
    SessionBinding,
    #[serde(other)]
    Other,
}

/// The `meta` fields a session event's sequence rides on.
#[derive(Deserialize)]
struct FrameMeta {
    #[serde(default)]
    sequence: Option<u64>,
    #[serde(default)]
    cursor: Option<FrameCursor>,
}

#[derive(Deserialize)]
struct FrameCursor {
    #[serde(default)]
    sequence: Option<u64>,
}

/// A raw field decoded as `T`; absent or another shape is `None` (a
/// field of the wrong type reads as missing, like the frame's other
/// optional fields).
fn decode<'a, T: Deserialize<'a>>(raw: Option<&'a RawValue>) -> Option<T> {
    serde_json::from_str(raw?.get()).ok()
}

fn field<'a, T: Deserialize<'a> + Default>(raw: Option<&'a RawValue>) -> T {
    decode(raw).unwrap_or_default()
}

/// One non-response frame, parsed from a supervisor JSONL line or a direct
/// worker frame payload (both carry the same `DaemonOutbound` shapes).
pub(crate) fn client_event_from_json(json: &[u8]) -> Option<DaemonClientEvent> {
    client_event_from_frame(&serde_json::from_slice(json).ok()?)
}

fn client_event_from_frame(frame: &InboundFrame<'_>) -> Option<DaemonClientEvent> {
    match frame.kind? {
        FrameKind::SessionEvent => {
            let active_session_id = field(frame.active_session_id);
            let event = frame
                .event
                .ok_or_else(|| "the frame carries no event".to_string())
                .and_then(|event| {
                    serde_json::from_str(event.get()).map_err(|error| error.to_string())
                });
            Some(match event {
                Ok(event) => DaemonClientEvent::SessionEvent {
                    active_session_id,
                    event: Box::new(event),
                    meta_sequence: decode::<FrameMeta>(frame.meta)
                        .and_then(|meta| {
                            meta.sequence
                                .or_else(|| meta.cursor.and_then(|cursor| cursor.sequence))
                        })
                        .unwrap_or_default(),
                },
                Err(error) => DaemonClientEvent::UndecodableSessionEvent {
                    active_session_id,
                    error,
                },
            })
        }
        FrameKind::SessionClosed => Some(DaemonClientEvent::SessionClosed {
            active_session_id: field(frame.active_session_id),
            reason: field(frame.reason),
        }),
        FrameKind::SideQuestionEvent => Some(DaemonClientEvent::SideQuestionEvent {
            active_session_id: field(frame.active_session_id),
            event: field(frame.event),
        }),
        FrameKind::SessionListItem => Some(DaemonClientEvent::SessionListItem {
            session: field(frame.session),
            request_id: field(frame.id),
        }),
        FrameKind::SessionListProgress => Some(DaemonClientEvent::SessionListProgress {
            loaded: field(frame.loaded),
            total: field(frame.total),
        }),
        FrameKind::DaemonClosing => Some(DaemonClientEvent::DaemonClosing {
            reason: field(frame.reason),
        }),
        FrameKind::RosterUpdate => Some(DaemonClientEvent::RosterUpdate {
            changed: field(frame.changed),
            removed: field::<Vec<Value>>(frame.removed)
                .into_iter()
                .filter_map(|id| id.as_str().map(str::to_string))
                .collect(),
            resync: field(frame.resync),
        }),
        FrameKind::HeartbeatsChanged => Some(DaemonClientEvent::HeartbeatsChanged),
        // A frame whose records do not decode is dropped: the next frame
        // starts after a cursor the follower lacks, and it re-subscribes.
        FrameKind::StateTreeUpdate => {
            decode(frame.update).map(|update| DaemonClientEvent::StateTreeUpdate {
                active_session_id: field(frame.active_session_id),
                update,
            })
        }
        FrameKind::SessionBinding => Some(DaemonClientEvent::SessionBinding {
            previous_active_session_id: field(frame.previous_active_session_id),
            active_session_id: field(frame.active_session_id),
        }),
        FrameKind::DaemonHello | FrameKind::Response | FrameKind::Other => None,
    }
}

type Reply = oneshot::Receiver<Result<DaemonResponse>>;

/// Connection state shared between the request side and the reader task.
#[derive(Default)]
pub(crate) struct Shared {
    /// Pending requests keyed by envelope id. `Ok` is a daemon answer
    /// (including a `success: false` refusal); `Err` is a transport
    /// failure -- the two must stay distinguishable, because a refusal is
    /// recoverable UI data while a dead connection is fatal.
    pending: Mutex<HashMap<String, oneshot::Sender<Result<DaemonResponse, anyhow::Error>>>>,
    /// Direct links connected so far: link `n` owns the request-id
    /// namespace `direct_<n>_` in `pending`.
    pub(crate) next_direct_link: AtomicU64,
}

impl Shared {
    fn register(&self, id: String) -> Reply {
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        rx
    }

    pub(crate) fn resolve(&self, id: &str, payload: &[u8]) {
        if let Ok(response) = serde_json::from_slice(payload) {
            if let Some(tx) = self.pending.lock().unwrap().remove(id) {
                let _ = tx.send(Ok(response));
            }
        }
    }

    /// Once queued, a request can only finish here. A timeout is not
    /// proof of non-delivery, so neither connection retries it.
    async fn wait(
        &self,
        id: &str,
        reply: Reply,
        timeout_ms: u64,
        socket: impl std::fmt::Display,
        peer: &str,
        closed: &str,
    ) -> Result<DaemonResponse> {
        match tokio::time::timeout(Duration::from_millis(timeout_ms), reply).await {
            // Both a daemon answer (including refusal) and the close
            // sweep's transport error reach us on this channel.
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(anyhow!("{closed}. Socket: {socket}.")),
            Err(_) => {
                self.pending.lock().unwrap().remove(id);
                Err(anyhow!(
                    "Timed out after {timeout_ms}ms waiting for the {peer} response. Socket: {socket}."
                ))
            }
        }
    }

    /// Fail every pending request whose id starts with `prefix` with a
    /// transport error: the connection that carried them died.
    ///
    /// This is what keeps a dead supervisor or worker from leaving the UI
    /// waiting out the full request timeout -- the exit-hang class of bugs:
    /// the abort was accepted, but the client then hung on a request whose
    /// socket peer was already gone. The reader task of each connection
    /// calls this when its socket closes (supervisor reader fails the
    /// `daemon_`-routed requests, a direct worker pump only its own link's
    /// `direct_<n>_` ones, so a live link keeps serving its own in-flight
    /// requests even when a link it replaced reaches EOF late). The
    /// failure resolves on the `Err` half of the channel -- never as a
    /// synthetic response -- so a dead connection can never be mistaken
    /// for a daemon refusal.
    pub(crate) fn fail_pending(&self, prefix: &str, error: &str) {
        let mut pending = self.pending.lock().unwrap();
        for (_, tx) in pending.extract_if(|id, _| id.starts_with(prefix)) {
            let _ = tx.send(Err(anyhow!(error.to_string())));
        }
    }
}

/// A live connection to the daemon supervisor socket, optionally upgraded
/// with a direct worker link (session-plane commands and events go straight
/// to the session process; the supervisor stays the control plane).
///
/// Cheap to clone: clones share the same socket, pending-request table, and
/// direct link, so a background request (the Ctrl+C abort) races a live
/// client exactly.
#[derive(Clone)]
pub struct DaemonClient {
    socket_path: PathBuf,
    client_id: String,
    protocol: DaemonProtocolInfo,
    /// Full `daemon_hello` frame (schema id, app version, capabilities).
    hello: Value,
    next_request_id: Arc<AtomicU64>,
    shared: Arc<Shared>,
    writer: mpsc::UnboundedSender<String>,
    /// Direct-transport state (retained event sender + live worker link),
    /// one pointer so this struct stays small.
    direct: std::sync::Arc<crate::direct_transport::DirectState>,
    /// The supervisor reader's death watch (see `reader_dead`).
    reader_dead_rx: tokio::sync::watch::Receiver<bool>,
}

/// The client name of [`DaemonClient::connect`]: the terminal UI's.
const TUI_CLIENT_NAME: &str = "daemon-tui";

fn request_timeout(command: &DaemonCommand) -> u64 {
    match command {
        DaemonCommand::PromptAndWait { .. } | DaemonCommand::WaitForIdle { .. } => {
            LONG_RUNNING_REQUEST_TIMEOUT_MS
        }
        _ => DEFAULT_REQUEST_TIMEOUT_MS,
    }
}

/// The hello handshake of one supervisor connection (TS `waitForHello`):
/// the daemon's greeting and the protocol its envelopes carry. A greeting
/// this build cannot read, or one naming another protocol unless
/// `keep_foreign` keeps it (a discovery probe), is a [`ForeignDaemon`].
async fn greet(
    hello_rx: oneshot::Receiver<std::result::Result<Value, ForeignGreeting>>,
    hello_timeout_ms: u64,
    socket_path: &Path,
    keep_foreign: bool,
) -> Result<(Value, DaemonProtocolInfo)> {
    let greeting = tokio::time::timeout(Duration::from_millis(hello_timeout_ms), hello_rx)
        .await
        .map_err(|_| {
            anyhow!(
                "Timed out after {hello_timeout_ms}ms waiting for the Eukhe daemon handshake. Socket: {}.",
                socket_path.display()
            )
        })?
        .map_err(|_| anyhow!("the daemon connection closed before the handshake"))?
        .map_err(|greeting| {
            anyhow::Error::new(ForeignDaemon {
                socket_path: socket_path.to_path_buf(),
                greeting,
            })
        })?;
    let mut protocol = greeting
        .get("protocol")
        .and_then(|protocol| DaemonProtocolInfo::deserialize(protocol).ok())
        .unwrap_or_else(|| DaemonProtocolInfo {
            name: DAEMON_PROTOCOL_NAME.to_string(),
            version: DAEMON_PROTOCOL_VERSION,
        });
    if protocol.name == DAEMON_PROTOCOL_NAME {
        // Envelope protocol version: the shared minimum (TS `request`).
        protocol.version = protocol.version.min(DAEMON_PROTOCOL_VERSION);
    } else if !keep_foreign {
        return Err(anyhow::Error::new(ForeignDaemon {
            socket_path: socket_path.to_path_buf(),
            greeting: ForeignGreeting::Protocol(protocol.name),
        }));
    }
    Ok((greeting, protocol))
}

impl DaemonClient {
    /// Connect to `socket_path` as the terminal UI, complete the hello
    /// handshake, and return the client plus the event receiver. The event
    /// receiver must be polled or the reader task stalls once the channel's
    /// buffer fills.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the transport connect times out or fails, the
    /// hello handshake times out or the connection closes first, or the
    /// daemon speaks an unknown protocol.
    pub async fn connect(
        socket_path: &Path,
    ) -> Result<(Self, mpsc::UnboundedReceiver<DaemonClientEvent>)> {
        Self::connect_named(socket_path, TUI_CLIENT_NAME).await
    }

    /// [`Self::connect`] as the client `client_name`: the daemon sees this
    /// connection as `<client_name>:<pid>` (the client id of every request,
    /// the owner of the client-owned sessions it creates). A host names
    /// itself here, as the terminal UI is `daemon-tui`.
    ///
    /// # Errors
    ///
    /// As [`Self::connect`].
    pub async fn connect_named(
        socket_path: &Path,
        client_name: &str,
    ) -> Result<(Self, mpsc::UnboundedReceiver<DaemonClientEvent>)> {
        Self::open(socket_path, client_name, HELLO_TIMEOUT_MS, false).await
    }

    /// [`Self::connect`] for discovery probes (TS `probeDaemon`): the
    /// handshake waits `hello_timeout_ms`, and a hello naming another
    /// protocol is kept (envelopes echo the daemon's own protocol name
    /// and version) instead of failing with [`ForeignDaemon`]. An
    /// unparseable first line still fails with [`ForeignDaemon`].
    ///
    /// # Errors
    ///
    /// As [`Self::connect`], minus the foreign-protocol refusal.
    pub async fn connect_probe(
        socket_path: &Path,
        hello_timeout_ms: u64,
    ) -> Result<(Self, mpsc::UnboundedReceiver<DaemonClientEvent>)> {
        Self::open(socket_path, TUI_CLIENT_NAME, hello_timeout_ms, true).await
    }

    // One connection's setup in order (connect, hello, reader and writer
    // pumps); splitting it would scatter the handshake's single flow.
    #[allow(clippy::too_many_lines)]
    async fn open(
        socket_path: &Path,
        client_name: &str,
        hello_timeout_ms: u64,
        keep_foreign: bool,
    ) -> Result<(Self, mpsc::UnboundedReceiver<DaemonClientEvent>)> {
        let connect = tokio::time::timeout(
            Duration::from_millis(CONNECT_TIMEOUT_MS),
            eukhe_types::platform::transport::connect_transport(
                socket_path,
                eukhe_bend::rules::server_peer::PEER_RULES,
            ),
        )
        .await
        .map_err(|_| {
            anyhow::Error::new(DaemonConnectFailed::TimedOut {
                timeout_ms: CONNECT_TIMEOUT_MS,
                socket_path: socket_path.to_path_buf(),
            })
        })?
        .with_context(|| DaemonConnectFailed::Refused {
            socket_path: socket_path.to_path_buf(),
        })?;

        let (reader_half, writer_half) = connect.split();
        let (line_tx, mut line_rx) = mpsc::unbounded_channel::<String>();
        let (event_tx, event_rx) = mpsc::unbounded_channel::<DaemonClientEvent>();
        let retained_event_tx = event_tx.clone();
        // The supervisor reader's death signal: the retained event sender
        // keeps the event channel open after the reader exits (direct
        // reader pumps may still feed it), so a channel close can never
        // observe a supervisor socket loss -- the watch is the observable
        // signal the UI loop arms its reconnect driver on.
        let (reader_dead_tx, reader_dead_rx) = tokio::sync::watch::channel(false);
        let (hello_tx, hello_rx) =
            oneshot::channel::<std::result::Result<Value, ForeignGreeting>>();
        let shared = Arc::new(Shared::default());
        let reader_shared = Arc::clone(&shared);

        // Writer task: serializes one line per write.
        tokio::spawn(async move {
            let mut writer = writer_half;
            while let Some(line) = line_rx.recv().await {
                let mut payload = line.into_bytes();
                payload.push(b'\n');
                if writer.write_all(&payload).await.is_err() {
                    break;
                }
            }
            let _ = writer.shutdown().await;
        });

        // Reader task: dispatch every inbound line. The handle is kept so
        // the handshake-failure paths can abort it: a daemon that accepts
        // the socket but never greets must not leave a blocked reader task
        // (and its socket halves) behind per retry attempt.
        let reader_task = tokio::spawn(async move {
            let mut reader = BufReader::new(reader_half);
            let mut line = String::new();
            let mut hello_tx = Some(hello_tx);
            loop {
                // A large line (an attach transcript) leaves no resident
                // copy of itself in the buffer once dispatched.
                if line.capacity() > KEPT_LINE_BYTES {
                    line = String::new();
                } else {
                    line.clear();
                }
                let Ok(1..) = reader.read_line(&mut line).await else {
                    break;
                };
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let unparseable =
                    || ForeignGreeting::Unparseable(trimmed.chars().take(120).collect());
                let Ok(frame) = serde_json::from_str::<InboundFrame>(trimmed) else {
                    // A first line that is not a JSON frame is no hello at
                    // all: a foreign server holds the socket.
                    if let Some(tx) = hello_tx.take() {
                        let _ = tx.send(Err(unparseable()));
                    }
                    continue;
                };
                if let Some(FrameKind::DaemonHello) = frame.kind {
                    if let Some(tx) = hello_tx.take() {
                        let _ = tx.send(serde_json::from_str(trimmed).map_err(|_| unparseable()));
                    }
                } else if let Some(FrameKind::Response) = frame.kind {
                    let id: std::borrow::Cow<'_, str> = field(frame.id);
                    reader_shared.resolve(&id, trimmed.as_bytes());
                } else if let Some(event) = client_event_from_frame(&frame) {
                    let _ = event_tx.send(event);
                }
            }
            // The supervisor socket closed: every supervisor-routed request
            // in flight fails now instead of riding out its timeout, and
            // the death watch wakes the UI loop's reconnect driver.
            let _ = reader_dead_tx.send(true);
            reader_shared.fail_pending(SUPERVISOR_REQUEST_PREFIX, "the daemon connection closed");
        });

        // Hello handshake: the supervisor sends daemon_hello immediately on
        // connect (TS `waitForHello`). Every failure path aborts the
        // blocked reader task so a failed attempt leaks no socket halves.
        let (hello, protocol) =
            match greet(hello_rx, hello_timeout_ms, socket_path, keep_foreign).await {
                Ok(greeting) => greeting,
                Err(error) => {
                    reader_task.abort();
                    return Err(error);
                }
            };

        Ok((
            DaemonClient {
                socket_path: socket_path.to_path_buf(),
                client_id: format!("{client_name}:{}", std::process::id()),
                protocol,
                hello,
                next_request_id: Arc::new(AtomicU64::new(0)),
                shared,
                writer: line_tx,
                direct: std::sync::Arc::new(crate::direct_transport::DirectState::new(
                    retained_event_tx,
                )),
                reader_dead_rx,
            },
            event_rx,
        ))
    }

    /// A fresh receiver for the supervisor reader's death watch: fires
    /// (`true`) when the supervisor socket's reader task ends -- a daemon
    /// hiccup the UI loop's reconnect driver observes (the event channel
    /// itself stays open: the retained sender keeps it alive for direct
    /// reader pumps). Poll it with `watch::Receiver::changed`.
    #[must_use]
    pub fn reader_dead(&self) -> tokio::sync::watch::Receiver<bool> {
        self.reader_dead_rx.clone()
    }

    #[must_use]
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// [`Self::connect`] with bounded retries and doubling backoff: a
    /// missed hello (a loaded daemon mid-fanout, a supervisor coming up
    /// after a restart) is a hiccup, not a fatal condition -- the one-shot
    /// connect cost the operator their TUI twice on 2026-09-24 ("Timed
    /// out after 15000ms waiting for the Eukhe daemon handshake").
    /// The caller's error path (fatal exit or view fallback) only runs
    /// after the last attempt.
    ///
    /// # Errors
    ///
    /// Returns the last attempt's [`Self::connect`] error once the
    /// bounded retries are exhausted.
    pub async fn connect_with_retry(
        socket_path: &Path,
    ) -> Result<(Self, mpsc::UnboundedReceiver<DaemonClientEvent>)> {
        let mut delay = CONNECT_RETRY_BACKOFF_MS;
        for _ in 1..CONNECT_ATTEMPTS {
            if let Ok(pair) = Self::connect(socket_path).await {
                return Ok(pair);
            }
            tokio::time::sleep(Duration::from_millis(delay)).await;
            delay = delay.saturating_mul(2);
        }
        Self::connect(socket_path).await
    }

    /// Protocol identity negotiated in the hello handshake.
    #[must_use]
    pub fn protocol(&self) -> &DaemonProtocolInfo {
        &self.protocol
    }

    /// The full `daemon_hello` frame the supervisor sent on connect.
    /// Whether the daemon's `daemon_hello` advertised `capability` (TS
    /// `supportsServerCapability`): capability-gated commands fall back to
    /// their older shape without it.
    pub fn supports_server_capability(&self, capability: &str) -> bool {
        self.hello
            .get("serverCapabilities")
            .and_then(Value::as_array)
            .is_some_and(|capabilities| {
                capabilities
                    .iter()
                    .any(|entry| entry.as_str() == Some(capability))
            })
    }

    #[must_use]
    pub fn hello(&self) -> &Value {
        &self.hello
    }

    /// The daemon's build: its hello `appVersion` and `runtime.buildId`
    /// (empty when the hello does not report them). A hello without a
    /// `runtime.buildId` whose `appVersion` is absent or this build's
    /// version has nothing to compare: it reads as this build.
    #[must_use]
    pub fn daemon_build(&self) -> crate::daemon_build::Build<'_> {
        let this = crate::daemon_build::Build::THIS;
        let version = self.hello.get("appVersion").and_then(Value::as_str);
        let id = self
            .hello
            .get("runtime")
            .and_then(|runtime| runtime.get("buildId"))
            .and_then(Value::as_str);
        if id.is_none() && version.is_none_or(|version| version == this.version) {
            return this;
        }
        crate::daemon_build::Build {
            version: version.unwrap_or_default(),
            id: id.unwrap_or_default(),
        }
    }

    /// Send one command envelope and wait for the matching response, using
    /// the TS default timeout for the command class.
    ///
    /// # Errors
    ///
    /// Returns `Err` like [`Self::request_with_timeout`]: the frame
    /// cannot be sent, the connection dies before the response, or the
    /// command-class timeout elapses.
    pub async fn request(&self, command: DaemonCommand) -> Result<DaemonResponse> {
        let timeout_ms = request_timeout(&command);
        self.request_with_timeout(command, timeout_ms).await
    }

    /// Send one command envelope and wait up to `timeout_ms` for the response.
    ///
    /// Session-plane commands for the direct link's session go straight to
    /// the session worker socket; everything else goes to the supervisor.
    /// A direct link that died before the request was written falls back to
    /// the supervisor (the request never reached the worker); a request that
    /// was sent and timed out surfaces the error instead of retrying, so a
    /// prompt can never execute twice.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the frame cannot be written (the connection is
    /// closed), the reader dies before resolving, or the timeout elapses;
    /// a direct frame that never reached the worker falls back to the
    /// supervisor instead of failing.
    pub async fn request_with_timeout(
        &self,
        command: DaemonCommand,
        timeout_ms: u64,
    ) -> Result<DaemonResponse> {
        if let Some((link, payload, kind)) = self.direct_route(&command) {
            let id = self.request_id(&link.request_prefix);
            if let Some(reply) = self.queue_direct(&link, &id, kind, &payload) {
                return self
                    .shared
                    .wait(
                        &id,
                        reply,
                        timeout_ms,
                        &link.socket_path,
                        "session",
                        "the direct session connection closed",
                    )
                    .await;
            }
            // The frame was never queued; only then is fallback safe.
            self.drop_direct();
        }
        self.request_supervisor(command, timeout_ms).await
    }

    /// Send one command envelope to the supervisor, bypassing any direct
    /// worker link, and require `success: true`. The supervisor-owned arms
    /// (`abort_compaction`) must reach the supervisor even when a direct
    /// link serves the session: the direct link IS the wedged worker in
    /// the case the supervisor arm exists for.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the supervisor request fails or times out, or
    /// the response carries `success: false` (the daemon error string
    /// surfaces).
    pub async fn request_ok_via_supervisor(&self, command: DaemonCommand) -> Result<Value> {
        let name = command.wire_name();
        let response = self
            .request_supervisor(command, DEFAULT_REQUEST_TIMEOUT_MS)
            .await?;
        response_data_or_error(name, response)
    }

    fn request_id(&self, prefix: &str) -> String {
        let sequence = self.next_request_id.fetch_add(1, Ordering::SeqCst) + 1;
        format!("{prefix}{sequence}")
    }

    /// The supervisor leg of [`Self::request_with_timeout`]: one JSONL
    /// envelope on the supervisor connection.
    async fn request_supervisor(
        &self,
        command: DaemonCommand,
        timeout_ms: u64,
    ) -> Result<DaemonResponse> {
        let id = self.request_id(SUPERVISOR_REQUEST_PREFIX);
        self.request_supervisor_with_id(command, &id, timeout_ms)
            .await
    }

    /// The refusal for a supervisor reader that already ended: its
    /// close-time failure pass has run (or is imminent), so nothing can
    /// ever answer a request registered now -- TS `requestWire` refuses
    /// a destroyed socket the same way.
    fn dead_reader_error(&self) -> anyhow::Error {
        anyhow!(
            "the daemon connection is closed. Socket: {}.",
            self.socket_path.display()
        )
    }

    /// One JSONL envelope on the supervisor connection, under the caller's
    /// own envelope id: the streamed `session_list_item` frames of
    /// `list_saved_sessions` carry it, so the caller can attribute the
    /// catalog stream to its own fetch (TS's connection routes the
    /// stream to the originating `listDaemonSavedSessions` callbacks).
    /// The id must start with [`SUPERVISOR_REQUEST_PREFIX`] - the supervisor
    /// reader's socket-close failure pass filters by that prefix.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the envelope cannot be serialized, the writer
    /// send fails (the connection is already closed), the supervisor
    /// reader has already died (nothing can ever resolve the request),
    /// the reader task dies before resolving, or the timeout elapses.
    ///
    /// # Panics
    ///
    /// Panics when the shared pending-request mutex is poisoned (a
    /// thread panicked while holding it).
    pub async fn request_supervisor_with_id(
        &self,
        command: DaemonCommand,
        id: &str,
        timeout_ms: u64,
    ) -> Result<DaemonResponse> {
        if *self.reader_dead_rx.borrow() {
            return Err(self.dead_reader_error());
        }
        let envelope = DaemonCommandEnvelope {
            frame_type: DaemonCommandFrameType::Command,
            id: id.to_owned(),
            protocol: self.protocol.clone(),
            client_id: Some(self.client_id.clone()),
            command,
        };
        let line = serde_json::to_string(&envelope)?;
        let reply = self.shared.register(envelope.id);
        // The reader runs on another worker: it can die (and run its
        // failure sweep) between the entry check and this registration,
        // and the writer channel outlives the reader's EOF -- an entry
        // the sweep missed would ride the caller's whole timeout.
        // Re-check after inserting: a death the sweep already served
        // resolves the oneshot on the Err half, a death it missed is
        // caught here.
        if *self.reader_dead_rx.borrow() {
            self.shared.pending.lock().unwrap().remove(id);
            return Err(self.dead_reader_error());
        }
        self.writer
            .send(line)
            .map_err(|_| anyhow!("the daemon connection is closed"))?;
        self.shared
            .wait(
                id,
                reply,
                timeout_ms,
                self.socket_path.display(),
                "Eukhe daemon",
                "Connection to the Eukhe daemon closed",
            )
            .await
    }

    /// Send a command and require `success: true`, surfacing the daemon error
    /// string otherwise.
    ///
    /// # Errors
    ///
    /// Returns `Err` when [`Self::request`] fails or the response
    /// carries `success: false` (the daemon error string surfaces).
    pub async fn request_ok(&self, command: DaemonCommand) -> Result<Value> {
        let timeout_ms = request_timeout(&command);
        self.request_ok_with_timeout(command, timeout_ms).await
    }

    /// [`Self::request_ok`] with the caller's response budget instead of
    /// the command-class default: for a request whose answer settles with
    /// work the caller knows to be long (a `prompt` carrying a session
    /// command answers once the command ran).
    ///
    /// # Errors
    ///
    /// Returns `Err` when [`Self::request_with_timeout`] fails or the
    /// response carries `success: false` (the daemon error string surfaces).
    pub async fn request_ok_with_timeout(
        &self,
        command: DaemonCommand,
        timeout_ms: u64,
    ) -> Result<Value> {
        let name = command.wire_name();
        let response = self.request_with_timeout(command, timeout_ms).await?;
        response_data_or_error(name, response)
    }

    /// A typed success payload. Refusals and transport errors must
    /// surface before the decode context is applied.
    async fn request_typed<T: serde::de::DeserializeOwned>(
        &self,
        command: DaemonCommand,
    ) -> Result<T> {
        let name = command.wire_name();
        let data = response_data_or_error(name, self.request(command).await?)?;
        serde_json::from_value(data).with_context(|| format!("read the {name} answer"))
    }

    /// TS `servesDirect`: check the session on the same payload the
    /// worker receives, before stamping the routed attach fields.
    fn direct_route(
        &self,
        command: &DaemonCommand,
    ) -> Option<(Arc<DirectLink>, Value, &'static str)> {
        let link = self.direct.live_link()?;
        let kind = command.wire_name();
        if !is_session_plane_daemon_command(kind) {
            return None;
        }
        let mut payload = serde_json::to_value(command).ok()?;
        let object = payload.as_object_mut()?;
        if object.get("activeSessionId").and_then(Value::as_str) != Some(&link.active_session_id) {
            return None;
        }
        object.insert(
            "clientId".to_string(),
            Value::String(self.client_id.clone()),
        );
        if matches!(command, DaemonCommand::Attach { .. }) {
            object.insert(
                "capabilities".to_string(),
                serde_json::json!(crate::saved_sessions::ATTACH_CAPABILITIES),
            );
        }
        Some((link, payload, kind))
    }

    /// `None` means the frame never reached the worker.
    fn queue_direct(
        &self,
        link: &DirectLink,
        id: &str,
        kind: &str,
        payload: &Value,
    ) -> Option<Reply> {
        let frame = crate::direct_transport::command_frame(
            id,
            kind,
            &serde_json::to_vec(payload).unwrap_or_default(),
        )
        .ok()?;
        let reply = self.shared.register(id.to_owned());
        if !link.send(frame) {
            self.shared.pending.lock().unwrap().remove(id);
            return None;
        }
        Some(reply)
    }

    /// The active direct link's session, when this client upgraded.
    #[must_use]
    pub fn direct_session_id(&self) -> Option<String> {
        self.direct
            .live_link()
            .map(|link| link.active_session_id.clone())
    }

    /// Drop the direct link and keep plain supervisor routing (TS
    /// `fallbackToSupervisor`).
    pub fn drop_direct(&self) {
        self.direct.set_link(/*link*/ None);
    }

    /// Upgrade this connection with a direct worker link for
    /// `active_session_id` (TS `createDaemonSessionTransport`): request a
    /// ticket from the supervisor, validate it, connect to the worker
    /// socket, and authenticate with the single-use grant. Every failure
    /// returns `Ok(false)` and leaves the plain supervisor connection in
    /// place.
    ///
    /// # Errors
    ///
    /// Never returns `Err`: every failure path (an unsupported
    /// supervisor, a failed or refused ticket request, an invalid
    /// ticket, or a failed worker connect) returns `Ok(false)` and keeps
    /// the plain supervisor connection.
    pub async fn upgrade_direct(&self, active_session_id: &str) -> Result<bool> {
        if !self.supports_server_capability(DIRECT_PEER_TRANSPORT_CAPABILITY) {
            return Ok(false);
        }
        if self
            .direct
            .live_link()
            .is_some_and(|link| link.active_session_id == active_session_id)
        {
            return Ok(true);
        }
        self.drop_direct();
        let Ok(data) = self
            .request_ok_with_timeout(
                DaemonCommand::GetDirectWorkerTransport {
                    id: None,
                    active_session_id: active_session_id.to_string(),
                    rest: Map::default(),
                },
                TICKET_TIMEOUT_MS,
            )
            .await
        else {
            return Ok(false);
        };
        let Ok(ticket) = read_session_transport_ticket(&data, active_session_id) else {
            return Ok(false);
        };
        let Some(event_tx) = self.direct.event_sender() else {
            return Ok(false);
        };
        let Ok(link) = connect_direct(ticket, Arc::clone(&self.shared), event_tx).await else {
            return Ok(false);
        };
        self.direct.set_link(Some(link));
        Ok(true)
    }

    /// Close the connection; pending requests fail with the closed error.
    pub fn close(&self) {
        self.direct.take_event_sender();
        self.drop_direct();
        let _ = self.writer.send(String::new());
    }

    /// Dispose the connection outright: like [`Self::close`], but the
    /// writer sender is DROPPED too (a replacement dummy takes its
    /// place), so the writer task finishes its queue, shuts the socket's
    /// write half down, and the reader EOFs -- a half-attached client is
    /// never left running through the reconnect window. The failure
    /// paths that replace an installed client use this (the plain
    /// `close` keeps the writer alive for teardown-order cases).
    pub fn hard_close(&mut self) {
        self.close();
        (self.writer, _) = mpsc::unbounded_channel();
    }
}
