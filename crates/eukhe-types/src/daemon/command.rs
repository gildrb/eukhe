//! Client commands: envelope, frame types, and the full `DaemonCommand` union.
//! Wire shapes match the TS daemon protocol exactly.

#[cfg(test)]
use super::rt;
use super::{
    AgentMessage, DaemonClientCapability, DaemonClientId, DaemonCommandId, DaemonProtocolInfo,
    DaemonResumeCursor, Deserialize, JsonMap, Serialize, Value,
};
use crate::acceptance::CheckSpec;

// ---------------------------------------------------------------------------
// Commands (client/worker -> supervisor/worker)
// ---------------------------------------------------------------------------

/// `type: "command"` envelope wrapping a [`DaemonCommand`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaemonCommandEnvelope {
    /// Fixed `"command"` frame tag.
    #[serde(rename = "type")]
    pub frame_type: DaemonCommandFrameType,
    pub id: DaemonCommandId,
    pub protocol: DaemonProtocolInfo,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<DaemonClientId>,
    pub command: DaemonCommand,
}

/// Frame tag of [`DaemonCommandEnvelope`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DaemonCommandFrameType {
    #[serde(rename = "command")]
    Command,
}

/// A bare command or a command envelope, both accepted on one socket line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DaemonCommandWire {
    Command(DaemonCommand),
    Envelope(DaemonCommandEnvelope),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StreamingBehavior {
    Steer,
    FollowUp,
}

/// The rows a `list_agent_peers` answers with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AgentPeerScope {
    /// Every other live connected worker's root row (the TS peer roster).
    Live,
    /// Every supervisor roster row — live, seeded passivated children,
    /// and the requester's own row — the source of the family mesh.
    Roster,
}

/// The class of a model request asking for provider admission
/// ([`DaemonCommand::ProviderAdmissionAcquire`]). Interactive requests are
/// served in arrival order; a background request is admitted only while
/// no interactive request of its provider holds or waits for a slot, and
/// on a provider with an in-flight limit the next interactive request
/// that comes preempts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AdmissionPriority {
    /// A session's model request (root turns and subagents alike).
    #[default]
    Interactive,
    /// The chat-memory compactor's.
    Background,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DaemonSessionLifecycle {
    Resident,
    ClientOwned,
}

/// Who an attached client is ([`DaemonCommand::Attach`] `clientKind`). An
/// attach without the field is interactive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DaemonClientKind {
    /// A person at a screen (the TUI, the dashboard, an editor).
    #[default]
    Interactive,
    /// The Signal gateway (`eukhe gateway`).
    Gateway,
    /// A display-only view of a session another client owns (the TUI's
    /// worker pane): it receives the session's snapshot and events and
    /// does not keep the session's kernel resident.
    Watch,
}

/// Why a client detaches from a session (`detach`'s `reason`); a detach
/// without one only stops the client's view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetachReason {
    /// The client left the session for another one (`/new`, `/resume`).
    /// Once no client is attached and the session has no work, its worker
    /// is released after a short grace (a left session is not kept
    /// running); the session stays saved, and the next open or prompt
    /// starts a worker over it again.
    Switch,
}

/// `prompt`/`steer`/`follow_up`-family input payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streaming_behavior: Option<StreamingBehavior>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_if_busy: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expand_prompt_templates: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_message: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix_messages: Option<Value>,
    /// Unique only when the caller needs cancellable pre-ownership admission.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admission_id: Option<String>,
    /// One-shot capability ONLY the daemon's own RLM children delivery
    /// mints (`child_status_notices`, same worker process as the queue
    /// admission): the parent worker accepts a reserved child-status
    /// custom row exclusively with a live mint. Never a client field —
    /// a caller-supplied value can never name a live mint, so the
    /// reserved-kind intake rejects it all the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rlm_notice_nonce: Option<String>,
    /// The live session whose user sent this prompt as an `@name` message
    /// (Rust-native): the run's final answer returns there as a durable
    /// `agent_reply` row (shown to the user, logged to chat memory, never
    /// a turn of its own).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
}

/// Client commands, tagged by `type`. Every variant also carries `id` (when
/// sent as a bare command) and a catch-all for unknown fields, so wire
/// round-trips are lossless across schema revisions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum DaemonCommand {
    List {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        all: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_dir: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_client_owned: Option<bool>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// `list_saved_sessions` (session-addressed or cwd-addressed forms share
    /// this shape; unaddressed fields stay absent).
    ListSavedSessions {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_session_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_dir: Option<String>,
        #[serde(default)]
        scope: Value,
        #[serde(flatten)]
        rest: JsonMap,
    },
    ListAgentPeers {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// The requester's worker token; optional on the wire (the TS
        /// supervisor arm reads an absent token as an authentication
        /// failure, not a parse one).
        #[serde(default)]
        worker_token: String,
        /// Which rows answer; absent is [`AgentPeerScope::Live`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<AgentPeerScope>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    GetDirectWorkerTransport {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// The supervisor's process-level liveness verdict on the worker that
    /// hosts one session ([`super::WorkerLiveness`]), answered by the
    /// supervisor from the worker's pid without routing to the worker: a
    /// parent whose requests to a child fail asks this before it treats
    /// the child as gone.
    GetWorkerLiveness {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Worker-to-worker peer ticket (thin-supervisor stage 3): a worker
    /// acting for its session asks the supervisor to mint a single-use
    /// `worker`-purpose grant for a target worker's direct socket so the
    /// delivery bypasses the supervisor's route plane. Authenticated by
    /// the requester's worker token, like `list_agent_peers`.
    GetWorkerPeerTransport {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        worker_token: String,
        target_active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    RosterSubscribe {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Worker -> supervisor idle-passivation request (TS's whole-worker
    /// idle eviction, worker-driven): a parent-owned child worker whose
    /// park arm proved the idle state and whose idle clock crossed the
    /// `idleEvictionMinutes` threshold asks the supervisor to run the
    /// graceful stop (`stop_worker`: tombstone, routed shutdown, registry
    /// retirement, roster passivation). The supervisor verifies the worker
    /// token and the parent-owned descriptor before stopping. Clients
    /// never send this command; it rides the worker's supervisor link.
    WorkerIdlePassivation {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        worker_token: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        idle_minutes: Option<u64>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Worker -> supervisor roster delta (the Rust-native form of the TS
    /// `roster_delta` worker frame): the worker pushes its slim session
    /// summary so the supervisor's roster tracks live status without
    /// polling. Authenticated by the worker token, like `worker_register`.
    WorkerRosterDelta {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        worker_token: String,
        summary: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        removed: Option<Vec<String>>,
        /// The worker's monotonic roster-delta sequence: the per-request
        /// supervisor links deliver deltas unordered, so the supervisor
        /// drops a stale delta (a newer one already applied) instead of
        /// letting a delayed older snapshot overwrite it. The sequence is
        /// stamped under the worker's push-order lock together with the
        /// snapshot it describes, so sequence order is snapshot order.
        /// Absent means unsequenced (always applied).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sequence: Option<u64>,
        /// The sending worker process instance: a replacement process
        /// reuses the resident worker id but restarts its sequence, so the
        /// supervisor's stale-delta gate names the current generation in
        /// one bounded slot per worker (flipped at the replacement's
        /// registration) — a predecessor's in-flight deltas drop on the
        /// generation mismatch.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worker_instance_id: Option<String>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Worker -> supervisor provider admission (Rust-native): one model
    /// request of the worker's session (or of the chat-memory compactor the
    /// worker runs) asks for a slot of `provider_id` (`providerMaxInFlight`)
    /// in its `priority` class. The supervisor answers once the slot is
    /// taken (a `provider_admission_queued` frame first when it has to
    /// wait) or the queue is full, and holds the slot until this
    /// connection closes. A background slot an interactive request takes
    /// back gets a `provider_admission_preempted` frame. Authenticated by
    /// the worker token.
    ProviderAdmissionAcquire {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        worker_token: String,
        provider_id: String,
        /// Absent: interactive.
        #[serde(default)]
        priority: AdmissionPriority,
        #[serde(flatten)]
        rest: JsonMap,
    },
    RosterUnsubscribe {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    Create {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        continue_recent: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        no_session: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        config: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        runtime_metadata: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lifecycle: Option<DaemonSessionLifecycle>,
        /// Allowlisted client env vars (`env`), carried on create only.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        env: Option<std::collections::BTreeMap<String, String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        launch_env: Option<std::collections::BTreeMap<String, String>>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    Attach {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_id: Option<DaemonClientId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_kind: Option<DaemonClientKind>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        capabilities: Option<Vec<DaemonClientCapability>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resume_cursor: Option<DaemonResumeCursor>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recovery_config: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        env: Option<std::collections::BTreeMap<String, String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        launch_env: Option<std::collections::BTreeMap<String, String>>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    Reattach {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        target_active_session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_id: Option<DaemonClientId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        capabilities: Option<Vec<DaemonClientCapability>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resume_cursor: Option<DaemonResumeCursor>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recovery_config: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        env: Option<std::collections::BTreeMap<String, String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        launch_env: Option<std::collections::BTreeMap<String, String>>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    Detach {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_session_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<DetachReason>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    CompleteOwnedSession {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    PromoteOwnedSession {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    Kill {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    Rename {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        name: String,
        /// Who directed the rename (`renamedBy` on the wire, TS
        /// `AgentFamilyRelationship` — only `"parent"` is sent): set when a
        /// parent session renames one of its direct children, so the
        /// renamed session's transcript notice can name it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        renamed_by: Option<String>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    Prompt {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        message: String,
        #[serde(flatten)]
        input: PromptInput,
        #[serde(flatten)]
        rest: JsonMap,
    },
    CancelPromptAdmission {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        admission_id: String,
        /// Cancel session-owned work too when it has not started delivery.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cancel_owned: Option<bool>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    PromptAndWait {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        message: String,
        #[serde(flatten)]
        input: PromptInput,
        #[serde(flatten)]
        rest: JsonMap,
    },
    Steer {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        message: String,
        #[serde(flatten)]
        input: PromptInput,
        #[serde(flatten)]
        rest: JsonMap,
    },
    FollowUp {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        message: String,
        #[serde(flatten)]
        input: PromptInput,
        #[serde(flatten)]
        rest: JsonMap,
    },
    RestoreNextTurn {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        messages: Vec<AgentMessage>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    RestoreActions {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        snapshot: Value,
        #[serde(flatten)]
        rest: JsonMap,
    },
    AppendCustomMessage {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        message: Value,
        #[serde(flatten)]
        rest: JsonMap,
    },
    ResumeQueue {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    SendMessage {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        target_active_session_id: String,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_active_session_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent_origin: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delivery_mode: Option<Value>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    AgentMessagesStatus {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_session_id: Option<String>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    AgentMessagesPause {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_session_id: Option<String>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    AgentMessagesResume {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_session_id: Option<String>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    AgentMessagesClear {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    Abort {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// `pause_workers`: pause the worker tree of a session: every RLM child
    /// of it, recursively. Running model requests and tool calls finish; no
    /// new model request, tool call or spawn starts; each paused run parks
    /// at its next boundary. Nothing is cancelled. Reply: `{workers}`
    /// ([`super::SessionWorker`] rows).
    PauseWorkers {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        /// `true`: pause this session's own run too (a parent pausing its
        /// child's tree sets it; a client pausing a main session's workers
        /// leaves it absent, so main keeps talking).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        own_run: Option<bool>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// `resume_workers`: wake the paused worker tree of a session; each
    /// parked run continues where it parked, and the messages kept while it
    /// was paused are placed in order. Reply: `{workers}`.
    ResumeWorkers {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        /// `true`: resume this session's own run too.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        own_run: Option<bool>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// `abort_and_send_queued` (schema 29, capability-gated in TS): abort
    /// the active run and deliver the visible queued steering batch at the
    /// turn boundary; a plain abort when no steering is queued (TS
    /// `AgentSession.abortAndSendQueued`).
    AbortAndSendQueued {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    StartSideQuestion {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        // Optional on the wire (the TS runtime validates nothing at
        // parse; a routing miss answers before the payload is read).
        #[serde(default)]
        side_question_id: String,
        #[serde(default)]
        question: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        previous_turns: Option<Value>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    AbortSideQuestion {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        // Optional on the wire, like `start_side_question`'s payload.
        #[serde(default)]
        side_question_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    ExecuteBash {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        command: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exclude_from_context: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transient: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        run_id: Option<String>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    AbortBash {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native extension, advertised by the `kernel_bash_activity` capability.
    ListKernelBash {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    TailKernelBash {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        activity_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<u32>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    KillKernelBash {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        activity_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// The `/factory` view's bridge lane over the session kernel's factory
    /// executor (`graph`/`status`/`watch`/`run`/`stop`/`resume`).
    /// Rust-native extension, advertised by the `factory_activity` capability.
    FactoryActivity {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        run_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        spec_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u64>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// The `/workflows` view's lane: the session's dynamic workflow runs
    /// (`Vec<WorkflowRunSnapshot>`), newest first. Advertised by the
    /// `workflow_activity` capability.
    WorkflowActivity {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Cancel one dynamic workflow run: its live agents stop and the run
    /// ends cancelled.
    WorkflowCancel {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        run_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    CancelRlmChild {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        child_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    DeleteRlmSubagent {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        child_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    WaitForIdle {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        /// Also hold until every RLM child run of the session settled
        /// (the `wait_for_headless_completion` barrier of the same name).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wait_for_rlm_quiescence: Option<bool>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    WaitForHeadlessCompletion {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wait_for_rlm_quiescence: Option<bool>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    GetSessionHeader {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    GetState {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    GetConnectionState {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    GetMessages {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    GetRlmChildren {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    GetSessionStats {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native: the session's budget (reply: [`super::BudgetReply`],
    /// `budget` null for a session without one).
    GetBudget {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native: set the limits of the session's running run, or,
    /// while it runs nothing, of its next run (reply:
    /// [`super::BudgetReply`]): a number or `unlimited` per dimension.
    SetBudget {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        limits: crate::budget::RunLimits,
        /// The session's standing limits instead (a create's `budget` on
        /// a live session it reuses, as a fresh create sets them): every
        /// run's from now on, the current run's included.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        standing: bool,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native: turn the principal's limits (`budget.limits`) on or
    /// off (reply: [`super::BudgetLimitsReply`]).
    SetBudgetLimits {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        on: bool,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native: add `amounts` to the session's budget, so an exhausted
    /// session works again; a session without a budget gets `amounts` as
    /// its budget (reply: [`super::BudgetReply`]).
    AddBudget {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        amounts: crate::budget::BudgetAmounts,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native: replay the session's budget ledger and compare its
    /// settled spends with the reported total (reply:
    /// [`super::BudgetAuditReply`]).
    AuditBudget {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native: restore the workspace to its snapshot at the start of
    /// the newest turn not undone (reply: [`crate::undo::UndoReply`]).
    /// Refused while a run is going (`run_in_progress`) and when no
    /// snapshot is left (`nothing_to_undo`).
    UndoTurn {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native: the workspace's changes since the start of the newest
    /// turn not undone, or of the session's first turn (reply:
    /// [`crate::undo::TurnDiffReply`]; `nothing_to_diff` before the first
    /// turn).
    GetTurnDiff {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(default)]
        scope: crate::undo::DiffScope,
        #[serde(flatten)]
        rest: JsonMap,
    },
    GetContextTree {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    GetCommands {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    GetResourceSnapshot {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    GetMcpConnections {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// The inline paste flow: install a pasted static token for one
    /// pasteable catalog service (`server`), binding it to the service
    /// endpoint and verifying with a real MCP handshake.
    SetMcpStaticToken {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        server: String,
        token: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Remove one MCP connection: its credential and its connection record
    /// (the durable endpoint pin), in one step.
    RemoveMcpConnection {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        server: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    ReplaceAcpMcpServers {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        owner_id: String,
        servers: Value,
        #[serde(flatten)]
        rest: JsonMap,
    },
    GetModelCatalog {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    GetAvailableModels {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Refresh the model lists of the signed-in providers (or the named
    /// `providers`) into the local overlay; the answer carries the report
    /// (`models_refresh::ModelsRefreshReport`), its text lines, and the
    /// catalog after it (the `get_model_catalog` payload).
    RefreshModels {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        providers: Vec<String>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    GetQueue {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    MutateQueuedMessage {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        lane: Value,
        index: u64,
        expected_text: String,
        mutation: Value,
        #[serde(flatten)]
        rest: JsonMap,
    },
    ClearQueue {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    AbortAndClearQueue {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    AcquireSessionInputPause {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        lease_key: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    ReleaseSessionInputPause {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        pause_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    CronList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_session_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_inactive: Option<bool>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    HeartbeatsList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_session_id: Option<String>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    HeartbeatManage {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        job_id: String,
        action: Value,
        #[serde(flatten)]
        rest: JsonMap,
    },
    CronAdd {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        schedule: String,
        prompt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        promote_owned_session: Option<bool>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    CronCancel {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_session_id: Option<String>,
        job_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    HeartbeatGet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    HeartbeatSet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        schedule: String,
        prompt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delivery_mode: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        promote_owned_session: Option<bool>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    HeartbeatUpdate {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        action: Value,
        #[serde(flatten)]
        rest: JsonMap,
    },
    SetModel {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        provider: String,
        model_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    CycleModel {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        direction: Option<CycleDirection>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    SetScopedModels {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        scoped_models: Value,
        #[serde(flatten)]
        rest: JsonMap,
    },
    SetThinkingLevel {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        // Optional on the wire (the TS runtime reads it after routing).
        #[serde(default)]
        level: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    SetServiceTier {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        service_tier: Option<crate::ai::ServiceTier>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    CycleThinkingLevel {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        /// Absent: forward (the TS default).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        direction: Option<CycleDirection>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    SetTransport {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        transport: crate::ai::Transport,
        #[serde(flatten)]
        rest: JsonMap,
    },
    SetSteeringMode {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        mode: Value,
        #[serde(flatten)]
        rest: JsonMap,
    },
    SetFollowUpMode {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        mode: Value,
        #[serde(flatten)]
        rest: JsonMap,
    },
    SetAutoCompaction {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        enabled: bool,
        #[serde(flatten)]
        rest: JsonMap,
    },
    SetAutoRetry {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        enabled: bool,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Run a cvar command list (`eukhe_types::cvar`) for the session:
    /// its own sets and aliases, or with `global` the global config.cfg
    /// (`set` / `toggle` only). Answers `{ values, errors }`; a rejected
    /// command fails with `data: { kind, id?, message }` (`CvarFailureData`).
    Cvar {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        line: String,
        #[serde(default)]
        global: bool,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Write the session's own sets of persisting cvars to its
    /// `agents/<agent>.cfg`.
    CvarSave {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    Compact {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        custom_instructions: Option<String>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    Refine {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        instructions: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rollback_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        global: Option<bool>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    AbortCompaction {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    AbortBranchSummary {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    AbortRetry {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    ExecuteBashAndWait {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        command: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    Reload {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    NewSession {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_session: Option<String>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    SwitchSession {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        session_path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd_override: Option<String>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    Fork {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        entry_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        position: Option<ForkPosition>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    NavigateTree {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        target_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summarize: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        custom_instructions: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        replace_instructions: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    ImportJsonl {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        input_path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd_override: Option<String>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    ExportHtml {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_path: Option<String>,
        /// The client's registered theme files (the resource system's
        /// themes, then `--theme` paths): the export resolves the theme
        /// name against them as the client's terminal UI does. Absent:
        /// the daemon resolves the session's resource themes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        theme_paths: Option<Vec<String>>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    ExportJsonl {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_path: Option<String>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    SetSessionName {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worker_token: Option<String>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    GetRlmMaxDepthStatus {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    SetRlmMaxDepth {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        max_depth: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        global: Option<bool>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    RenameSavedSession {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_session_id: Option<String>,
        session_path: String,
        name: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    DeleteSavedSession {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_session_id: Option<String>,
        session_path: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    GetSessionContext {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    GetSessionTree {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    GetUserMessagesForForking {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    GetLastAssistantText {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native: the session's run outcome, read from its durable
    /// state (its run in flight, its last run's terminal, its pending
    /// background jobs); the parent's child-settle watch reads it.
    GetRunOutcome {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native: the session's ledger of steps a restart could not tell
    /// the outcome of and treated as not run, corrected or not (reply:
    /// [`crate::effects::UnknownEffectsReply`]).
    GetUnknownEffects {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native: the root session's ledger of irreversible effects that
    /// ran, by id (reply: [`crate::effects::RanEffectsReply`]).
    GetRanEffects {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native, worker to worker over the supervisor: a subagent
    /// session hands one irreversible effect that ran to its parent, which
    /// records it in its ledger when it is the root, else hands it on. The
    /// response data is the [`crate::effects::RanEffect`] as recorded.
    RelayRanEffect {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// The parent session (its persisted id, else its live id).
        active_session_id: String,
        effect: crate::effects::RanEffectDraft,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native, advertised by the `editor_permission` capability: an
    /// editor's answer to one `editor_permission` frame.
    AnswerEditorPermission {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        request_id: String,
        verdict: crate::effects::EditorVerdict,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native, worker to worker over the supervisor: a subagent
    /// session hands one editor permission question to its parent, which
    /// asks its attached editor when it is the root, else hands it on.
    /// The response data is `{"verdict": "allow" | "reject" |
    /// "unsupported"}` ([`crate::effects::EditorVerdict`]); with no editor
    /// attached it is `allow`.
    RelayEditorPermission {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// The parent session (its persisted id, else its live id).
        active_session_id: String,
        request: crate::effects::EditorPermissionRequest,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native: an optional correction of the uncorrected entry
    /// `effect_id` after looking at the world; nothing waits for one
    /// (reply: [`crate::effects::ResolvedEffectReply`]).
    ResolveUnknownEffect {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        effect_id: String,
        resolution: crate::effects::EffectResolution,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native: set the acceptance checks of the session's task as
    /// its owner (an SDK client). The checks replace the current ones
    /// (none clears them) and every verdict starts over; the intent check
    /// joins them unless `intent` is false. Answers the new
    /// `AcceptanceState`.
    SetAcceptance {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        /// The explicit checks.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        checks: Vec<CheckSpec>,
        /// The most returns in a row; the current cap when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_returns: Option<u64>,
        /// Whether the intent check joins the explicit ones; absent is
        /// true.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        intent: Option<bool>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native: the acceptance of the session's task (its
    /// `AcceptanceState`).
    GetAcceptance {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    GetSystemPrompt {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native extension, advertised by the `chat_view` capability:
    /// the view the session's next turn starts from (its pinned call),
    /// for the interactive client's startup block (reply:
    /// [`super::ChatViewReply`]).
    GetChatView {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native extension, advertised by the `memory` capability: the
    /// chat memory's status and view, or one zoom into it, for `/memory`
    /// and the status gauge (reply: [`super::MemoryReply`]).
    GetMemory {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        zoom: Option<super::MemoryZoom>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native extension, advertised by the `memory_tree` capability:
    /// one level of the chat memory's tree -- the view's lines, or what the
    /// line `node` opens into -- each line dated and with its message kinds,
    /// for the `/memory` tree and the dashboard (reply:
    /// [`super::MemoryTreeReply`]).
    GetMemoryTree {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<super::MemoryZoom>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native extension, advertised by the `state_tree` capability:
    /// the session state tree, whole, or the records after the client
    /// cursor `since` (reply: [`super::StateTreeReply`]).
    GetStateTree {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<u64>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native extension, advertised by the `state_tree` capability:
    /// subscribe this connection to the session state tree. The reply is
    /// the `get_state_tree` reply (the snapshot, or the records after
    /// `since`); from then on the connection gets each new record batch as
    /// a `state_tree_update` frame (reply: [`super::StateTreeReply`]).
    SubscribeStateTree {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<u64>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native extension, advertised by the `state_tree` capability:
    /// end this connection's state tree subscription for the session. A
    /// closed connection ends its subscriptions too.
    UnsubscribeStateTree {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native extension, advertised by the `state_tree` capability:
    /// what a rewind of the state tree to `cursor` does (reply:
    /// [`super::StateRewindPlanReply`]).
    GetStateRewindPlan {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        cursor: u64,
        #[serde(flatten)]
        rest: JsonMap,
    },
    GetToolDefinition {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        name: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    SetSessionEntryLabel {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        entry_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native client command (operator directive 2026-09-29): the
    /// interactive client's report that it just drew the Anthropic
    /// subscription ban-risk warning — the worker persists the session's
    /// once-per-lifecycle marker row so a reattach, a resume, or a worker
    /// replacement of the same session skips the warning (the TS gate is
    /// per interactive-mode instance, so the TS protocol has no
    /// counterpart; an older daemon rejects the frame and the client
    /// degrades to its per-instance gate).
    MarkAnthropicWarningShown {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native worker command: an agent's final answer to a user's
    /// `@name` message, delivered to the session the user sent it from.
    /// The session commits it as an `agent_reply` row once per `reply_id`
    /// (a redelivery is a no-op); it never starts a turn.
    AgentReply {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// The session the user's message came from.
        active_session_id: String,
        /// The answering agent's display name.
        from: String,
        text: String,
        /// The owed reply's durable id (the row's dedupe key).
        reply_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    AckResult {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        command_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    RetryWorker {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    Restart {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    Shutdown {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        force: Option<bool>,
        /// `true`: stop only when no session holds work. The supervisor
        /// asks every worker to quiesce and stops only when all of them
        /// are idle; else it refuses with
        /// [`super::DaemonErrorInfo::DaemonBusy`] and nothing stops.
        /// Daemons that advertise [`super::IDLE_SHUTDOWN_CAPABILITY`]
        /// know this field.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        if_idle: Option<bool>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Session-worker self-registration (worker -> supervisor). A booting
    /// worker presents its supervisor-issued identity so the supervisor can
    /// rebuild its roster; the same command re-registers the worker after a
    /// supervisor restart (the token was issued when the supervisor spawned
    /// or adopted the worker, so only the real worker can present it).
    WorkerRegister {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        active_session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
        socket_path: String,
        worker_instance_id: String,
        token: String,
        pid: u64,
        /// The worker's build (`eukhe-build-info::DAEMON_BUILD_ID`). A
        /// supervisor adopts only a worker of its own build.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        build_id: Option<String>,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native client command: a headless (print/json/RPC) session
    /// that hosts subagents on this supervisor joins the roster as their
    /// parent, for the life of the connection that sent it. The session
    /// runs in the client process, so its live session id is its
    /// `session_id`. The supervisor routes every message to it over that
    /// connection (`headless_parent_delivery` frames, answered with
    /// [`DaemonCommand::HeadlessParentReceipt`]); the connection's close
    /// unregisters it and stops its resident children.
    RegisterHeadlessParent {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_name: Option<String>,
        /// The session's storage; absent for a memory session.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_file: Option<String>,
        cwd: String,
        #[serde(flatten)]
        rest: JsonMap,
    },
    /// Rust-native client command: a registered headless parent's answer
    /// to the `headless_parent_delivery` frame `delivery_id`: the
    /// delivery receipt (the shape `worker_deliver_message` answers), or
    /// the error that refused the message.
    HeadlessParentReceipt {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        delivery_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        receipt: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
        #[serde(flatten)]
        rest: JsonMap,
    },
}

impl DaemonCommand {
    /// The command's wire tag (`type`), without serializing the command.
    // One arm per command: the 152 wire tags cannot split without losing
    // the single list.
    #[allow(clippy::too_many_lines)]
    #[must_use]
    pub fn wire_name(&self) -> &'static str {
        match self {
            Self::List { .. } => "list",
            Self::ListSavedSessions { .. } => "list_saved_sessions",
            Self::ListAgentPeers { .. } => "list_agent_peers",
            Self::GetDirectWorkerTransport { .. } => "get_direct_worker_transport",
            Self::GetWorkerLiveness { .. } => "get_worker_liveness",
            Self::GetWorkerPeerTransport { .. } => "get_worker_peer_transport",
            Self::RosterSubscribe { .. } => "roster_subscribe",
            Self::WorkerIdlePassivation { .. } => "worker_idle_passivation",
            Self::WorkerRosterDelta { .. } => "worker_roster_delta",
            Self::ProviderAdmissionAcquire { .. } => "provider_admission_acquire",
            Self::RosterUnsubscribe { .. } => "roster_unsubscribe",
            Self::Create { .. } => "create",
            Self::Attach { .. } => "attach",
            Self::Reattach { .. } => "reattach",
            Self::Detach { .. } => "detach",
            Self::CompleteOwnedSession { .. } => "complete_owned_session",
            Self::PromoteOwnedSession { .. } => "promote_owned_session",
            Self::Kill { .. } => "kill",
            Self::Rename { .. } => "rename",
            Self::Prompt { .. } => "prompt",
            Self::CancelPromptAdmission { .. } => "cancel_prompt_admission",
            Self::PromptAndWait { .. } => "prompt_and_wait",
            Self::Steer { .. } => "steer",
            Self::FollowUp { .. } => "follow_up",
            Self::RestoreNextTurn { .. } => "restore_next_turn",
            Self::RestoreActions { .. } => "restore_actions",
            Self::AppendCustomMessage { .. } => "append_custom_message",
            Self::ResumeQueue { .. } => "resume_queue",
            Self::SendMessage { .. } => "send_message",
            Self::AgentMessagesStatus { .. } => "agent_messages_status",
            Self::AgentMessagesPause { .. } => "agent_messages_pause",
            Self::AgentMessagesResume { .. } => "agent_messages_resume",
            Self::AgentMessagesClear { .. } => "agent_messages_clear",
            Self::Abort { .. } => "abort",
            Self::PauseWorkers { .. } => "pause_workers",
            Self::ResumeWorkers { .. } => "resume_workers",
            Self::AbortAndSendQueued { .. } => "abort_and_send_queued",
            Self::StartSideQuestion { .. } => "start_side_question",
            Self::AbortSideQuestion { .. } => "abort_side_question",
            Self::ExecuteBash { .. } => "execute_bash",
            Self::AbortBash { .. } => "abort_bash",
            Self::ListKernelBash { .. } => "list_kernel_bash",
            Self::TailKernelBash { .. } => "tail_kernel_bash",
            Self::KillKernelBash { .. } => "kill_kernel_bash",
            Self::FactoryActivity { .. } => "factory_activity",
            Self::WorkflowActivity { .. } => "workflow_activity",
            Self::WorkflowCancel { .. } => "workflow_cancel",
            Self::CancelRlmChild { .. } => "cancel_rlm_child",
            Self::DeleteRlmSubagent { .. } => "delete_rlm_subagent",
            Self::WaitForIdle { .. } => "wait_for_idle",
            Self::WaitForHeadlessCompletion { .. } => "wait_for_headless_completion",
            Self::GetSessionHeader { .. } => "get_session_header",
            Self::GetState { .. } => "get_state",
            Self::GetConnectionState { .. } => "get_connection_state",
            Self::GetMessages { .. } => "get_messages",
            Self::GetRlmChildren { .. } => "get_rlm_children",
            Self::GetSessionStats { .. } => "get_session_stats",
            Self::GetBudget { .. } => "get_budget",
            Self::SetBudget { .. } => "set_budget",
            Self::SetBudgetLimits { .. } => "set_budget_limits",
            Self::AddBudget { .. } => "add_budget",
            Self::AuditBudget { .. } => "audit_budget",
            Self::UndoTurn { .. } => "undo_turn",
            Self::GetTurnDiff { .. } => "get_turn_diff",
            Self::GetContextTree { .. } => "get_context_tree",
            Self::GetCommands { .. } => "get_commands",
            Self::GetResourceSnapshot { .. } => "get_resource_snapshot",
            Self::GetMcpConnections { .. } => "get_mcp_connections",
            Self::SetMcpStaticToken { .. } => "set_mcp_static_token",
            Self::RemoveMcpConnection { .. } => "remove_mcp_connection",
            Self::ReplaceAcpMcpServers { .. } => "replace_acp_mcp_servers",
            Self::GetModelCatalog { .. } => "get_model_catalog",
            Self::GetAvailableModels { .. } => "get_available_models",
            Self::RefreshModels { .. } => "refresh_models",
            Self::GetQueue { .. } => "get_queue",
            Self::MutateQueuedMessage { .. } => "mutate_queued_message",
            Self::ClearQueue { .. } => "clear_queue",
            Self::AbortAndClearQueue { .. } => "abort_and_clear_queue",
            Self::AcquireSessionInputPause { .. } => "acquire_session_input_pause",
            Self::ReleaseSessionInputPause { .. } => "release_session_input_pause",
            Self::CronList { .. } => "cron_list",
            Self::HeartbeatsList { .. } => "heartbeats_list",
            Self::HeartbeatManage { .. } => "heartbeat_manage",
            Self::CronAdd { .. } => "cron_add",
            Self::CronCancel { .. } => "cron_cancel",
            Self::HeartbeatGet { .. } => "heartbeat_get",
            Self::HeartbeatSet { .. } => "heartbeat_set",
            Self::HeartbeatUpdate { .. } => "heartbeat_update",
            Self::SetModel { .. } => "set_model",
            Self::CycleModel { .. } => "cycle_model",
            Self::SetScopedModels { .. } => "set_scoped_models",
            Self::SetThinkingLevel { .. } => "set_thinking_level",
            Self::SetServiceTier { .. } => "set_service_tier",
            Self::CycleThinkingLevel { .. } => "cycle_thinking_level",
            Self::SetTransport { .. } => "set_transport",
            Self::SetSteeringMode { .. } => "set_steering_mode",
            Self::SetFollowUpMode { .. } => "set_follow_up_mode",
            Self::SetAutoCompaction { .. } => "set_auto_compaction",
            Self::SetAutoRetry { .. } => "set_auto_retry",
            Self::Cvar { .. } => "cvar",
            Self::CvarSave { .. } => "cvar_save",
            Self::Compact { .. } => "compact",
            Self::Refine { .. } => "refine",
            Self::AbortCompaction { .. } => "abort_compaction",
            Self::AbortBranchSummary { .. } => "abort_branch_summary",
            Self::AbortRetry { .. } => "abort_retry",
            Self::ExecuteBashAndWait { .. } => "execute_bash_and_wait",
            Self::Reload { .. } => "reload",
            Self::NewSession { .. } => "new_session",
            Self::SwitchSession { .. } => "switch_session",
            Self::Fork { .. } => "fork",
            Self::NavigateTree { .. } => "navigate_tree",
            Self::ImportJsonl { .. } => "import_jsonl",
            Self::ExportHtml { .. } => "export_html",
            Self::ExportJsonl { .. } => "export_jsonl",
            Self::SetSessionName { .. } => "set_session_name",
            Self::GetRlmMaxDepthStatus { .. } => "get_rlm_max_depth_status",
            Self::SetRlmMaxDepth { .. } => "set_rlm_max_depth",
            Self::RenameSavedSession { .. } => "rename_saved_session",
            Self::DeleteSavedSession { .. } => "delete_saved_session",
            Self::GetSessionContext { .. } => "get_session_context",
            Self::GetSessionTree { .. } => "get_session_tree",
            Self::GetUserMessagesForForking { .. } => "get_user_messages_for_forking",
            Self::GetLastAssistantText { .. } => "get_last_assistant_text",
            Self::GetRunOutcome { .. } => "get_run_outcome",
            Self::GetUnknownEffects { .. } => "get_unknown_effects",
            Self::GetRanEffects { .. } => "get_ran_effects",
            Self::RelayRanEffect { .. } => "relay_ran_effect",
            Self::AnswerEditorPermission { .. } => "answer_editor_permission",
            Self::RelayEditorPermission { .. } => "relay_editor_permission",
            Self::ResolveUnknownEffect { .. } => "resolve_unknown_effect",
            Self::SetAcceptance { .. } => "set_acceptance",
            Self::GetAcceptance { .. } => "get_acceptance",
            Self::GetSystemPrompt { .. } => "get_system_prompt",
            Self::GetChatView { .. } => "get_chat_view",
            Self::GetMemory { .. } => "get_memory",
            Self::GetMemoryTree { .. } => "get_memory_tree",
            Self::GetStateTree { .. } => "get_state_tree",
            Self::SubscribeStateTree { .. } => "subscribe_state_tree",
            Self::UnsubscribeStateTree { .. } => "unsubscribe_state_tree",
            Self::GetStateRewindPlan { .. } => "get_state_rewind_plan",
            Self::GetToolDefinition { .. } => "get_tool_definition",
            Self::SetSessionEntryLabel { .. } => "set_session_entry_label",
            Self::MarkAnthropicWarningShown { .. } => "mark_anthropic_warning_shown",
            Self::AgentReply { .. } => "agent_reply",
            Self::AckResult { .. } => "ack_result",
            Self::RetryWorker { .. } => "retry_worker",
            Self::Restart { .. } => "restart",
            Self::Shutdown { .. } => "shutdown",
            Self::WorkerRegister { .. } => "worker_register",
            Self::RegisterHeadlessParent { .. } => "register_headless_parent",
            Self::HeadlessParentReceipt { .. } => "headless_parent_receipt",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CycleDirection {
    Forward,
    Backward,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ForkPosition {
    Before,
    At,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_family_roundtrip() {
        rt::<DaemonCommand>(
            r#"{"type":"steer","activeSessionId":"s1","message":"m","content":[{"type":"text","text":"x"}],"streamingBehavior":"steer","queueKey":"q","admissionId":"a1"}"#,
        );
        rt::<DaemonCommand>(
            r#"{"type":"cancel_prompt_admission","activeSessionId":"s1","admissionId":"a1","cancelOwned":true}"#,
        );
    }

    #[test]
    fn worker_register_roundtrip() {
        rt::<DaemonCommand>(
            r#"{"type":"worker_register","activeSessionId":"abc123def456","sessionId":"s-uuid","socketPath":"/tmp/w.sock","workerInstanceId":"inst-1","token":"tok","pid":4242}"#,
        );
    }

    #[test]
    fn mark_anthropic_warning_shown_roundtrip() {
        rt::<DaemonCommand>(r#"{"type":"mark_anthropic_warning_shown","activeSessionId":"s1"}"#);
    }

    #[test]
    fn roster_scope_roundtrip() {
        rt::<DaemonCommand>(r#"{"type":"list_agent_peers","workerToken":"t","scope":"roster"}"#);
    }

    #[test]
    fn agent_reply_and_prompt_reply_to_roundtrip() {
        rt::<DaemonCommand>(
            r#"{"type":"agent_reply","activeSessionId":"root","from":"alpha","text":"42","replyId":"r1"}"#,
        );
        rt::<DaemonCommand>(
            r#"{"type":"prompt","activeSessionId":"alpha","message":"what number?","replyTo":"root"}"#,
        );
    }

    #[test]
    fn get_chat_view_roundtrip() {
        rt::<DaemonCommand>(r#"{"type":"get_chat_view","activeSessionId":"s1"}"#);
    }

    #[test]
    fn get_memory_roundtrip() {
        rt::<DaemonCommand>(r#"{"type":"get_memory","activeSessionId":"s1"}"#);
        rt::<DaemonCommand>(
            r#"{"type":"get_memory","activeSessionId":"s1","zoom":{"id":40,"count":8}}"#,
        );
    }

    #[test]
    fn get_memory_tree_roundtrip() {
        rt::<DaemonCommand>(r#"{"type":"get_memory_tree","activeSessionId":"s1"}"#);
        rt::<DaemonCommand>(
            r#"{"type":"get_memory_tree","activeSessionId":"s1","node":{"id":40,"count":8}}"#,
        );
    }

    #[test]
    fn get_state_tree_and_rewind_plan_roundtrip() {
        rt::<DaemonCommand>(r#"{"type":"get_state_tree","activeSessionId":"s1"}"#);
        rt::<DaemonCommand>(r#"{"type":"get_state_tree","activeSessionId":"s1","since":12}"#);
        rt::<DaemonCommand>(
            r#"{"type":"get_state_rewind_plan","activeSessionId":"s1","cursor":0}"#,
        );
        rt::<DaemonCommand>(r#"{"type":"subscribe_state_tree","activeSessionId":"s1","since":3}"#);
        rt::<DaemonCommand>(r#"{"type":"unsubscribe_state_tree","activeSessionId":"s1"}"#);
    }

    #[test]
    fn unknown_effect_commands_roundtrip() {
        rt::<DaemonCommand>(r#"{"type":"get_unknown_effects","activeSessionId":"s1"}"#);
        rt::<DaemonCommand>(
            r#"{"type":"resolve_unknown_effect","activeSessionId":"s1","effectId":"tool:c1","resolution":"notRun"}"#,
        );
    }

    #[test]
    fn ran_effect_and_editor_permission_commands_roundtrip() {
        rt::<DaemonCommand>(r#"{"type":"get_ran_effects","activeSessionId":"s1"}"#);
        rt::<DaemonCommand>(
            r#"{"type":"relay_ran_effect","activeSessionId":"s1","effect":{"key":"s2:c1:0","kind":"shellStep","command":"git push","classes":["exec","net"],"agent":"fix-tests","sessionId":"s2","atMs":5}}"#,
        );
        rt::<DaemonCommand>(
            r#"{"type":"answer_editor_permission","activeSessionId":"s1","requestId":"c1:0","verdict":"unsupported"}"#,
        );
        rt::<DaemonCommand>(
            r#"{"type":"relay_editor_permission","activeSessionId":"s1","request":{"requestId":"c1:0","toolCallId":"c1","command":"git push","classes":["net"],"agent":"fix-tests"}}"#,
        );
    }

    #[test]
    fn set_and_get_acceptance_roundtrip() {
        rt::<DaemonCommand>(
            r#"{"type":"set_acceptance","activeSessionId":"s1","checks":[{"kind":"command","command":"cargo test","expect":0,"timeoutMs":60000,"protect":["tests/a.rs"]},{"kind":"judge","condition":"the README says how","evidence":["cat README.md"]}],"maxReturns":2,"intent":false}"#,
        );
        rt::<DaemonCommand>(r#"{"type":"set_acceptance","activeSessionId":"s1"}"#);
        rt::<DaemonCommand>(r#"{"type":"get_acceptance","activeSessionId":"s1"}"#);
        let command: DaemonCommand = serde_json::from_str(
            r#"{"type":"set_acceptance","activeSessionId":"s1","checks":[{"kind":"command","command":"true"}]}"#,
        )
        .expect("a set_acceptance command");
        let DaemonCommand::SetAcceptance {
            checks,
            max_returns,
            intent,
            ..
        } = command
        else {
            panic!("expected a set_acceptance command");
        };
        assert_eq!(
            checks,
            vec![CheckSpec::Command {
                command: "true".to_owned(),
                expect: 0,
                timeout_ms: None,
                protect: Vec::new(),
                strength: None,
            }]
        );
        assert_eq!((max_returns, intent), (None, None));
    }
    #[test]
    fn wire_name_matches_the_serialized_type_tag() {
        let commands = [
            DaemonCommand::Restart {
                id: None,
                rest: JsonMap::new(),
            },
            DaemonCommand::Shutdown {
                id: None,
                force: None,
                if_idle: None,
                rest: JsonMap::new(),
            },
            DaemonCommand::CvarSave {
                id: None,
                active_session_id: "s1".to_owned(),
                rest: JsonMap::new(),
            },
            DaemonCommand::ReplaceAcpMcpServers {
                id: None,
                active_session_id: "s1".to_owned(),
                owner_id: "o1".to_owned(),
                servers: serde_json::Value::Array(Vec::new()),
                rest: JsonMap::new(),
            },
            DaemonCommand::SetRlmMaxDepth {
                id: None,
                active_session_id: "s1".to_owned(),
                max_depth: 4,
                global: None,
                rest: JsonMap::new(),
            },
        ];
        for command in commands {
            let wire = serde_json::to_value(&command).expect("serializable command");
            assert_eq!(
                wire.get("type").and_then(serde_json::Value::as_str),
                Some(command.wire_name()),
                "{}",
                command.wire_name()
            );
        }
    }
}
