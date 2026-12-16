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

/// Who an agent message is addressed to. Family messages follow the durable
/// parent/child edges and the kin admission law; peer messages address any
/// other live running session and bypass family admission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentMessageAudience {
    Family,
    Peer,
}

impl AgentMessageAudience {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Family => "family",
            Self::Peer => "peer",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "family" => Some(Self::Family),
            "peer" => Some(Self::Peer),
            _ => None,
        }
    }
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

macro_rules! daemon_commands {
    (
        $(
            $(#[$meta:meta])*
            $variant:ident $(
                ( $(#[$attr:meta])* $session:ident: $session_type:ty $(,)? )
            )? => $plane:ident $wire:literal $({ $($fields:tt)* })?,
        )+
    ) => {
        /// Every command declares its route. Unknown tags stay on the supervisor.
        #[must_use]
        pub fn command_plane(command_type: &str) -> super::DaemonCommandPlane {
            match command_type {
                $($wire => super::DaemonCommandPlane::$plane,)+
                _ => super::DaemonCommandPlane::Control,
            }
        }

        /// Client commands, tagged by `type`. Every variant also carries `id` (when
        /// sent as a bare command) and a catch-all for unknown fields, so wire
        /// round-trips are lossless across schema revisions.
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        #[serde(tag = "type", rename_all_fields = "camelCase")]
        pub enum DaemonCommand {
            $(
                $(#[$meta])*
                #[serde(rename = $wire)]
                $variant {
                    #[serde(default, skip_serializing_if = "Option::is_none")]
                    id: Option<String>,
                    $( $(#[$attr])* $session: $session_type, )?
                    $($($fields)*)?
                    #[serde(flatten)]
                    rest: JsonMap,
                },
            )+
        }

        impl DaemonCommand {
            /// All command tags, in declaration order.
            pub const WIRE_NAMES: &'static [&'static str] = &[$($wire),+];

            /// The command's wire tag (`type`), without serializing the command.
            #[must_use]
            pub fn wire_name(&self) -> &'static str {
                match self {
                    $(Self::$variant { .. } => $wire,)+
                }
            }

            /// The session selector, distinct from a message's source or target.
            #[must_use]
            pub fn active_session_id(&self) -> Option<&str> {
                match self {
                    $(Self::$variant { $($session,)? .. } => daemon_commands!(@session $($session)?),)+
                }
            }
        }
    };
    (@session) => { None };
    // Borrow either a required String or an optional one as Option<&String>.
    (@session $id:ident) => { Option::<&String>::from($id).map(String::as_str) };
}

daemon_commands! {
    List => Control "list" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        all: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_dir: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_client_owned: Option<bool>,
    },
    /// `list_saved_sessions` (session-addressed or cwd-addressed forms share
    /// this shape; unaddressed fields stay absent).
    ListSavedSessions(
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_session_id: Option<String>,
    ) => Control "list_saved_sessions" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_dir: Option<String>,
        #[serde(default)]
        scope: Value,
    },
    ListAgentPeers => Control "list_agent_peers" {
        /// The requester's worker token; optional on the wire (the TS
        /// supervisor arm reads an absent token as an authentication
        /// failure, not a parse one).
        #[serde(default)]
        worker_token: String,
        /// Which rows answer; absent is [`AgentPeerScope::Live`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<AgentPeerScope>,
    },
    GetDirectWorkerTransport(active_session_id: String) => Control "get_direct_worker_transport",
    /// The supervisor's process-level liveness verdict on the worker that
    /// hosts one session ([`super::WorkerLiveness`]), answered by the
    /// supervisor from the worker's pid without routing to the worker: a
    /// parent whose requests to a child fail asks this before it treats
    /// the child as gone.
    GetWorkerLiveness(active_session_id: String) => Control "get_worker_liveness",
    /// Worker-to-worker peer ticket (thin-supervisor stage 3): a worker
    /// acting for its session asks the supervisor to mint a single-use
    /// `worker`-purpose grant for a target worker's direct socket so the
    /// delivery bypasses the supervisor's route plane. Authenticated by
    /// the requester's worker token, like `list_agent_peers`.
    GetWorkerPeerTransport => Control "get_worker_peer_transport" {
        worker_token: String,
        target_active_session_id: String,
        /// Absent is [`AgentMessageAudience::Family`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        audience: Option<AgentMessageAudience>,
    },
    RosterSubscribe => Control "roster_subscribe",
    /// Worker -> supervisor idle-passivation request (TS's whole-worker
    /// idle eviction, worker-driven): a parent-owned child worker whose
    /// park arm proved the idle state and whose idle clock crossed the
    /// `idleEvictionMinutes` threshold asks the supervisor to run the
    /// graceful stop (`stop_worker`: tombstone, routed shutdown, registry
    /// retirement, roster passivation). The supervisor verifies the worker
    /// token and the parent-owned descriptor before stopping. Clients
    /// never send this command; it rides the worker's supervisor link.
    WorkerIdlePassivation => Control "worker_idle_passivation" {
        worker_token: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        idle_minutes: Option<u64>,
    },
    /// Worker -> supervisor roster delta (the Rust-native form of the TS
    /// `roster_delta` worker frame): the worker pushes its slim session
    /// summary so the supervisor's roster tracks live status without
    /// polling. Authenticated by the worker token, like `worker_register`.
    WorkerRosterDelta => Control "worker_roster_delta" {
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
    ProviderAdmissionAcquire => Control "provider_admission_acquire" {
        worker_token: String,
        provider_id: String,
        /// Absent: interactive.
        #[serde(default)]
        priority: AdmissionPriority,
    },
    RosterUnsubscribe => Control "roster_unsubscribe",
    Create => Control "create" {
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
    },
    Attach(active_session_id: String) => Session "attach" {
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
    },
    Reattach(active_session_id: String) => Control "reattach" {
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
    },
    Detach(
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_session_id: Option<String>,
    ) => Session "detach" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<DetachReason>,
    },
    CompleteOwnedSession(active_session_id: String) => Control "complete_owned_session",
    PromoteOwnedSession(active_session_id: String) => Control "promote_owned_session",
    Kill(active_session_id: String) => Control "kill",
    Rename(active_session_id: String) => Control "rename" {
        name: String,
        /// Who directed the rename (`renamedBy` on the wire, TS
        /// `AgentFamilyRelationship` — only `"parent"` is sent): set when a
        /// parent session renames one of its direct children, so the
        /// renamed session's transcript notice can name it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        renamed_by: Option<String>,
    },
    Prompt(active_session_id: String) => Session "prompt" {
        message: String,
        #[serde(flatten)]
        input: PromptInput,
    },
    CancelPromptAdmission(active_session_id: String) => Session "cancel_prompt_admission" {
        admission_id: String,
        /// Cancel session-owned work too when it has not started delivery.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cancel_owned: Option<bool>,
    },
    PromptAndWait(active_session_id: String) => Session "prompt_and_wait" {
        message: String,
        #[serde(flatten)]
        input: PromptInput,
    },
    Steer(active_session_id: String) => Session "steer" {
        message: String,
        #[serde(flatten)]
        input: PromptInput,
    },
    FollowUp(active_session_id: String) => Session "follow_up" {
        message: String,
        #[serde(flatten)]
        input: PromptInput,
    },
    RestoreNextTurn(active_session_id: String) => Session "restore_next_turn" {
        messages: Vec<AgentMessage>,
    },
    RestoreActions(active_session_id: String) => Session "restore_actions" {
        snapshot: Value,
    },
    AppendCustomMessage(active_session_id: String) => Session "append_custom_message" {
        message: Value,
    },
    ResumeQueue(active_session_id: String) => Session "resume_queue",
    SendMessage => Control "send_message" {
        target_active_session_id: String,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_active_session_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent_origin: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delivery_mode: Option<Value>,
        /// Absent is [`AgentMessageAudience::Family`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        audience: Option<AgentMessageAudience>,
        /// The sending worker's supervisor token. Required for a peer send
        /// from an agent: the supervisor checks it against the source
        /// resident before delivering, so a client cannot spoof a peer
        /// sender.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worker_token: Option<String>,
    },
    AgentMessagesStatus(
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_session_id: Option<String>,
    ) => Control "agent_messages_status",
    AgentMessagesPause(
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_session_id: Option<String>,
    ) => Control "agent_messages_pause",
    AgentMessagesResume(
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_session_id: Option<String>,
    ) => Control "agent_messages_resume",
    AgentMessagesClear(active_session_id: String) => Control "agent_messages_clear",
    Abort(active_session_id: String) => Session "abort",
    /// `pause_workers`: pause the worker tree of a session: every RLM child
    /// of it, recursively. Running model requests and tool calls finish; no
    /// new model request, tool call or spawn starts; each paused run parks
    /// at its next boundary. Nothing is cancelled. Reply: `{workers}`
    /// ([`super::SessionWorker`] rows).
    PauseWorkers(active_session_id: String) => Control "pause_workers" {
        /// `true`: pause this session's own run too (a parent pausing its
        /// child's tree sets it; a client pausing a main session's workers
        /// leaves it absent, so main keeps talking).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        own_run: Option<bool>,
    },
    /// `resume_workers`: wake the paused worker tree of a session; each
    /// parked run continues where it parked, and the messages kept while it
    /// was paused are placed in order. Reply: `{workers}`.
    ResumeWorkers(active_session_id: String) => Control "resume_workers" {
        /// `true`: resume this session's own run too.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        own_run: Option<bool>,
    },
    /// `abort_and_send_queued` (schema 29, capability-gated in TS): abort
    /// the active run and deliver the visible queued steering batch at the
    /// turn boundary; a plain abort when no steering is queued (TS
    /// `AgentSession.abortAndSendQueued`).
    AbortAndSendQueued(active_session_id: String) => Session "abort_and_send_queued",
    StartSideQuestion(active_session_id: String) => Session "start_side_question" {
        // Optional on the wire (the TS runtime validates nothing at
        // parse; a routing miss answers before the payload is read).
        #[serde(default)]
        side_question_id: String,
        #[serde(default)]
        question: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        previous_turns: Option<Value>,
    },
    AbortSideQuestion(active_session_id: String) => Session "abort_side_question" {
        // Optional on the wire, like `start_side_question`'s payload.
        #[serde(default)]
        side_question_id: String,
    },
    ExecuteBash(active_session_id: String) => Session "execute_bash" {
        command: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exclude_from_context: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transient: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        run_id: Option<String>,
    },
    AbortBash(active_session_id: String) => Session "abort_bash",
    /// Rust-native extension, advertised by the `kernel_bash_activity` capability.
    ListKernelBash(active_session_id: String) => Session "list_kernel_bash",
    TailKernelBash(active_session_id: String) => Session "tail_kernel_bash" {
        activity_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<u32>,
    },
    KillKernelBash(active_session_id: String) => Session "kill_kernel_bash" {
        activity_id: String,
    },
    /// The `/factory` view's bridge lane over the session kernel's factory
    /// executor (`graph`/`status`/`watch`/`run`/`stop`/`resume`).
    /// Rust-native extension, advertised by the `factory_activity` capability.
    FactoryActivity(active_session_id: String) => Control "factory_activity" {
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        run_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        spec_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u64>,
    },
    /// The `/workflows` view's lane: the session's dynamic workflow runs
    /// (`Vec<WorkflowRunSnapshot>`), newest first. Advertised by the
    /// `workflow_activity` capability.
    WorkflowActivity(active_session_id: String) => Control "workflow_activity",
    /// Cancel one dynamic workflow run: its live agents stop and the run
    /// ends cancelled.
    WorkflowCancel(active_session_id: String) => Control "workflow_cancel" {
        run_id: String,
    },
    CancelRlmChild(active_session_id: String) => Session "cancel_rlm_child" {
        child_id: String,
    },
    DeleteRlmSubagent(active_session_id: String) => Session "delete_rlm_subagent" {
        child_id: String,
    },
    WaitForIdle(active_session_id: String) => Session "wait_for_idle" {
        /// Also hold until every RLM child run of the session settled
        /// (the `wait_for_headless_completion` barrier of the same name).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wait_for_rlm_quiescence: Option<bool>,
    },
    WaitForHeadlessCompletion(active_session_id: String) => Session "wait_for_headless_completion" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wait_for_rlm_quiescence: Option<bool>,
    },
    GetSessionHeader(active_session_id: String) => Session "get_session_header",
    GetState(active_session_id: String) => Session "get_state",
    GetConnectionState(active_session_id: String) => Session "get_connection_state",
    GetMessages(active_session_id: String) => Session "get_messages",
    GetRlmChildren(active_session_id: String) => Session "get_rlm_children",
    GetSessionStats(active_session_id: String) => Session "get_session_stats",
    /// Rust-native: the session's budget (reply: [`super::BudgetReply`],
    /// `budget` null for a session without one).
    GetBudget(active_session_id: String) => Session "get_budget",
    /// Rust-native: set the limits of the session's running run, or,
    /// while it runs nothing, of its next run (reply:
    /// [`super::BudgetReply`]): a number or `unlimited` per dimension.
    SetBudget(active_session_id: String) => Session "set_budget" {
        limits: crate::budget::RunLimits,
        /// The session's standing limits instead (a create's `budget` on
        /// a live session it reuses, as a fresh create sets them): every
        /// run's from now on, the current run's included.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        standing: bool,
    },
    /// Rust-native: turn the principal's limits (`budget.limits`) on or
    /// off (reply: [`super::BudgetLimitsReply`]).
    SetBudgetLimits(active_session_id: String) => Session "set_budget_limits" {
        on: bool,
    },
    /// Rust-native: add `amounts` to the session's budget, so an exhausted
    /// session works again; a session without a budget gets `amounts` as
    /// its budget (reply: [`super::BudgetReply`]).
    AddBudget(active_session_id: String) => Session "add_budget" {
        amounts: crate::budget::BudgetAmounts,
    },
    /// Rust-native: replay the session's budget ledger and compare its
    /// settled spends with the reported total (reply:
    /// [`super::BudgetAuditReply`]).
    AuditBudget(active_session_id: String) => Session "audit_budget",
    /// Rust-native: restore the workspace to its snapshot at the start of
    /// the newest turn not undone (reply: [`crate::undo::UndoReply`]).
    /// Refused while a run is going (`run_in_progress`) and when no
    /// snapshot is left (`nothing_to_undo`).
    UndoTurn(active_session_id: String) => Session "undo_turn",
    /// Rust-native: the workspace's changes since the start of the newest
    /// turn not undone, or of the session's first turn (reply:
    /// [`crate::undo::TurnDiffReply`]; `nothing_to_diff` before the first
    /// turn).
    GetTurnDiff(active_session_id: String) => Session "get_turn_diff" {
        #[serde(default)]
        scope: crate::undo::DiffScope,
    },
    GetContextTree(active_session_id: String) => Session "get_context_tree",
    GetCommands(active_session_id: String) => Session "get_commands",
    GetResourceSnapshot(active_session_id: String) => Session "get_resource_snapshot",
    GetMcpConnections(active_session_id: String) => Session "get_mcp_connections",
    /// The inline paste flow: install a pasted static token for one
    /// pasteable catalog service (`server`), binding it to the service
    /// endpoint and verifying with a real MCP handshake.
    SetMcpStaticToken(active_session_id: String) => Control "set_mcp_static_token" {
        server: String,
        token: String,
    },
    /// Remove one MCP connection: its credential and its connection record
    /// (the durable endpoint pin), in one step.
    RemoveMcpConnection(active_session_id: String) => Control "remove_mcp_connection" {
        server: String,
    },
    ReplaceAcpMcpServers(active_session_id: String) => Session "replace_acp_mcp_servers" {
        owner_id: String,
        servers: Value,
    },
    GetModelCatalog(active_session_id: String) => Session "get_model_catalog",
    GetAvailableModels(active_session_id: String) => Session "get_available_models",
    /// Refresh the model lists of the signed-in providers (or the named
    /// `providers`) into the local overlay; the answer carries the report
    /// (`models_refresh::ModelsRefreshReport`), its text lines, and the
    /// catalog after it (the `get_model_catalog` payload).
    RefreshModels(active_session_id: String) => Session "refresh_models" {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        providers: Vec<String>,
    },
    GetQueue(active_session_id: String) => Session "get_queue",
    MutateQueuedMessage(active_session_id: String) => Session "mutate_queued_message" {
        lane: Value,
        index: u64,
        expected_text: String,
        mutation: Value,
    },
    ClearQueue(active_session_id: String) => Session "clear_queue",
    AbortAndClearQueue(active_session_id: String) => Session "abort_and_clear_queue",
    AcquireSessionInputPause(active_session_id: String) => Session "acquire_session_input_pause" {
        lease_key: String,
    },
    ReleaseSessionInputPause(active_session_id: String) => Session "release_session_input_pause" {
        pause_id: String,
    },
    CronList(
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_session_id: Option<String>,
    ) => Control "cron_list" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_inactive: Option<bool>,
    },
    HeartbeatsList(
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_session_id: Option<String>,
    ) => Control "heartbeats_list",
    HeartbeatManage(active_session_id: String) => Control "heartbeat_manage" {
        job_id: String,
        action: Value,
    },
    CronAdd(active_session_id: String) => Control "cron_add" {
        schedule: String,
        prompt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        promote_owned_session: Option<bool>,
    },
    CronCancel(
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_session_id: Option<String>,
    ) => Control "cron_cancel" {
        job_id: String,
    },
    HeartbeatGet(active_session_id: String) => Control "heartbeat_get",
    HeartbeatSet(active_session_id: String) => Control "heartbeat_set" {
        schedule: String,
        prompt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delivery_mode: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        promote_owned_session: Option<bool>,
    },
    HeartbeatUpdate(active_session_id: String) => Control "heartbeat_update" {
        action: Value,
    },
    SetModel(active_session_id: String) => Session "set_model" {
        provider: String,
        model_id: String,
    },
    CycleModel(active_session_id: String) => Session "cycle_model" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        direction: Option<CycleDirection>,
    },
    SetScopedModels(active_session_id: String) => Session "set_scoped_models" {
        scoped_models: Value,
    },
    SetThinkingLevel(active_session_id: String) => Session "set_thinking_level" {
        // Optional on the wire (the TS runtime reads it after routing).
        #[serde(default)]
        level: String,
    },
    SetServiceTier(active_session_id: String) => Session "set_service_tier" {
        service_tier: Option<crate::ai::ServiceTier>,
    },
    CycleThinkingLevel(active_session_id: String) => Session "cycle_thinking_level" {
        /// Absent: forward (the TS default).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        direction: Option<CycleDirection>,
    },
    SetTransport(active_session_id: String) => Session "set_transport" {
        transport: crate::ai::Transport,
    },
    SetSteeringMode(active_session_id: String) => Session "set_steering_mode" {
        mode: Value,
    },
    SetFollowUpMode(active_session_id: String) => Session "set_follow_up_mode" {
        mode: Value,
    },
    SetAutoCompaction(active_session_id: String) => Session "set_auto_compaction" {
        enabled: bool,
    },
    SetAutoRetry(active_session_id: String) => Session "set_auto_retry" {
        enabled: bool,
    },
    /// Run a cvar command list (`eukhe_types::cvar`) for the session:
    /// its own sets and aliases, or with `global` the global config.cfg
    /// (`set` / `toggle` only). Answers `{ values, errors }`; a rejected
    /// command fails with `data: { kind, id?, message }` (`CvarFailureData`).
    Cvar(active_session_id: String) => Session "cvar" {
        line: String,
        #[serde(default)]
        global: bool,
    },
    /// Write the session's own sets of persisting cvars to its
    /// `agents/<agent>.cfg`.
    CvarSave(active_session_id: String) => Session "cvar_save",
    Compact(active_session_id: String) => Session "compact" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        custom_instructions: Option<String>,
    },
    Refine(active_session_id: String) => Session "refine" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        instructions: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rollback_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        global: Option<bool>,
    },
    AbortCompaction(active_session_id: String) => Session "abort_compaction",
    AbortBranchSummary(active_session_id: String) => Session "abort_branch_summary",
    AbortRetry(active_session_id: String) => Session "abort_retry",
    ExecuteBashAndWait(active_session_id: String) => Session "execute_bash_and_wait" {
        command: String,
    },
    Reload(active_session_id: String) => Session "reload",
    NewSession(active_session_id: String) => Session "new_session" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_session: Option<String>,
    },
    SwitchSession(active_session_id: String) => Session "switch_session" {
        session_path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd_override: Option<String>,
    },
    Fork(active_session_id: String) => Session "fork" {
        entry_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        position: Option<ForkPosition>,
    },
    NavigateTree(active_session_id: String) => Session "navigate_tree" {
        target_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summarize: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        custom_instructions: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        replace_instructions: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    ImportJsonl(active_session_id: String) => Session "import_jsonl" {
        input_path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd_override: Option<String>,
    },
    ExportHtml(active_session_id: String) => Session "export_html" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_path: Option<String>,
        /// The client's registered theme files (the resource system's
        /// themes, then `--theme` paths): the export resolves the theme
        /// name against them as the client's terminal UI does. Absent:
        /// the daemon resolves the session's resource themes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        theme_paths: Option<Vec<String>>,
    },
    ExportJsonl(active_session_id: String) => Session "export_jsonl" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_path: Option<String>,
    },
    SetSessionName(active_session_id: String) => Control "set_session_name" {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worker_token: Option<String>,
    },
    GetRlmMaxDepthStatus(active_session_id: String) => Session "get_rlm_max_depth_status",
    SetRlmMaxDepth(active_session_id: String) => Session "set_rlm_max_depth" {
        max_depth: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        global: Option<bool>,
    },
    RenameSavedSession(
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_session_id: Option<String>,
    ) => Control "rename_saved_session" {
        session_path: String,
        name: String,
    },
    DeleteSavedSession(
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_session_id: Option<String>,
    ) => Control "delete_saved_session" {
        session_path: String,
    },
    GetSessionContext(active_session_id: String) => Session "get_session_context",
    GetSessionTree(active_session_id: String) => Session "get_session_tree",
    GetUserMessagesForForking(active_session_id: String) => Session "get_user_messages_for_forking",
    GetLastAssistantText(active_session_id: String) => Session "get_last_assistant_text",
    /// Rust-native: the session's run outcome, read from its durable
    /// state (its run in flight, its last run's terminal, its pending
    /// background jobs); the parent's child-settle watch reads it.
    GetRunOutcome(active_session_id: String) => Session "get_run_outcome",
    /// Rust-native: the session's ledger of steps a restart could not tell
    /// the outcome of and treated as not run, corrected or not (reply:
    /// [`crate::effects::UnknownEffectsReply`]).
    GetUnknownEffects(active_session_id: String) => Session "get_unknown_effects",
    /// Rust-native: the root session's ledger of irreversible effects that
    /// ran, by id (reply: [`crate::effects::RanEffectsReply`]).
    GetRanEffects(active_session_id: String) => Session "get_ran_effects",
    /// Rust-native, worker to worker over the supervisor: a subagent
    /// session hands one irreversible effect that ran to its parent, which
    /// records it in its ledger when it is the root, else hands it on. The
    /// response data is the [`crate::effects::RanEffect`] as recorded.
    RelayRanEffect(
        /// The parent session (its persisted id, else its live id).
        active_session_id: String,
    ) => Control "relay_ran_effect" {
        effect: crate::effects::RanEffectDraft,
    },
    /// Rust-native, advertised by the `editor_permission` capability: an
    /// editor's answer to one `editor_permission` frame.
    AnswerEditorPermission(active_session_id: String) => Session "answer_editor_permission" {
        request_id: String,
        verdict: crate::effects::EditorVerdict,
    },
    /// Rust-native, worker to worker over the supervisor: a subagent
    /// session hands one editor permission question to its parent, which
    /// asks its attached editor when it is the root, else hands it on.
    /// The response data is `{"verdict": "allow" | "reject" |
    /// "unsupported"}` ([`crate::effects::EditorVerdict`]); with no editor
    /// attached it is `allow`.
    RelayEditorPermission(
        /// The parent session (its persisted id, else its live id).
        active_session_id: String,
    ) => Control "relay_editor_permission" {
        request: crate::effects::EditorPermissionRequest,
    },
    /// Rust-native: an optional correction of the uncorrected entry
    /// `effect_id` after looking at the world; nothing waits for one
    /// (reply: [`crate::effects::ResolvedEffectReply`]).
    ResolveUnknownEffect(active_session_id: String) => Session "resolve_unknown_effect" {
        effect_id: String,
        resolution: crate::effects::EffectResolution,
    },
    /// Rust-native: set the acceptance checks of the session's task as
    /// its owner (an SDK client). The checks replace the current ones
    /// (none clears them) and every verdict starts over; the intent check
    /// joins them unless `intent` is false. Answers the new
    /// `AcceptanceState`.
    SetAcceptance(active_session_id: String) => Session "set_acceptance" {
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
    },
    /// Rust-native: the acceptance of the session's task (its
    /// `AcceptanceState`).
    GetAcceptance(active_session_id: String) => Session "get_acceptance",
    GetSystemPrompt(active_session_id: String) => Session "get_system_prompt",
    /// Rust-native extension, advertised by the `chat_view` capability:
    /// the view the session's next turn starts from (its pinned call),
    /// for the interactive client's startup block (reply:
    /// [`super::ChatViewReply`]).
    GetChatView(active_session_id: String) => Session "get_chat_view",
    /// Rust-native extension, advertised by the `memory` capability: the
    /// chat memory's status and view, or one zoom into it, for `/memory`
    /// and the status gauge (reply: [`super::MemoryReply`]).
    GetMemory(active_session_id: String) => Session "get_memory" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        zoom: Option<super::MemoryZoom>,
    },
    /// Rust-native extension, advertised by the `memory_tree` capability:
    /// one level of the chat memory's tree -- the view's lines, or what the
    /// line `node` opens into -- each line dated and with its message kinds,
    /// for the `/memory` tree and the dashboard (reply:
    /// [`super::MemoryTreeReply`]).
    GetMemoryTree(active_session_id: String) => Session "get_memory_tree" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<super::MemoryZoom>,
    },
    /// Rust-native extension, advertised by the `state_tree` capability:
    /// the session state tree, whole, or the records after the client
    /// cursor `since` (reply: [`super::StateTreeReply`]).
    GetStateTree(active_session_id: String) => Control "get_state_tree" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<u64>,
    },
    /// Rust-native extension, advertised by the `state_tree` capability:
    /// subscribe this connection to the session state tree. The reply is
    /// the `get_state_tree` reply (the snapshot, or the records after
    /// `since`); from then on the connection gets each new record batch as
    /// a `state_tree_update` frame (reply: [`super::StateTreeReply`]).
    SubscribeStateTree(active_session_id: String) => Control "subscribe_state_tree" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<u64>,
    },
    /// Rust-native extension, advertised by the `state_tree` capability:
    /// end this connection's state tree subscription for the session. A
    /// closed connection ends its subscriptions too.
    UnsubscribeStateTree(active_session_id: String) => Control "unsubscribe_state_tree",
    /// Rust-native extension, advertised by the `state_tree` capability:
    /// what a rewind of the state tree to `cursor` does (reply:
    /// [`super::StateRewindPlanReply`]).
    GetStateRewindPlan(active_session_id: String) => Control "get_state_rewind_plan" {
        cursor: u64,
    },
    GetToolDefinition(active_session_id: String) => Session "get_tool_definition" {
        name: String,
    },
    SetSessionEntryLabel(active_session_id: String) => Session "set_session_entry_label" {
        entry_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    /// Rust-native client command (operator directive 2026-09-29): the
    /// interactive client's report that it just drew the Anthropic
    /// subscription ban-risk warning — the worker persists the session's
    /// once-per-lifecycle marker row so a reattach, a resume, or a worker
    /// replacement of the same session skips the warning (the TS gate is
    /// per interactive-mode instance, so the TS protocol has no
    /// counterpart; an older daemon rejects the frame and the client
    /// degrades to its per-instance gate).
    MarkAnthropicWarningShown(active_session_id: String) => Control "mark_anthropic_warning_shown",
    /// Rust-native worker command: an agent's final answer to a user's
    /// `@name` message, delivered to the session the user sent it from.
    /// The session commits it as an `agent_reply` row once per `reply_id`
    /// (a redelivery is a no-op); it never starts a turn.
    AgentReply(
        /// The session the user's message came from.
        active_session_id: String,
    ) => Control "agent_reply" {
        /// The answering agent's display name.
        from: String,
        text: String,
        /// The owed reply's durable id (the row's dedupe key).
        reply_id: String,
    },
    AckResult => Control "ack_result" {
        command_id: String,
    },
    RetryWorker(active_session_id: String) => Control "retry_worker",
    Restart => Control "restart",
    Shutdown => Control "shutdown" {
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
    },
    /// Session-worker self-registration (worker -> supervisor). A booting
    /// worker presents its supervisor-issued identity so the supervisor can
    /// rebuild its roster; the same command re-registers the worker after a
    /// supervisor restart (the token was issued when the supervisor spawned
    /// or adopted the worker, so only the real worker can present it).
    WorkerRegister(active_session_id: String) => Control "worker_register" {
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
    },
    /// Rust-native client command: a headless (print/json/RPC) session
    /// that hosts subagents on this supervisor joins the roster as their
    /// parent, for the life of the connection that sent it. The session
    /// runs in the client process, so its live session id is its
    /// `session_id`. The supervisor routes every message to it over that
    /// connection (`headless_parent_delivery` frames, answered with
    /// [`DaemonCommand::HeadlessParentReceipt`]); the connection's close
    /// unregisters it and stops its resident children.
    RegisterHeadlessParent => Control "register_headless_parent" {
        session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_name: Option<String>,
        /// The session's storage; absent for a memory session.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_file: Option<String>,
        cwd: String,
    },
    /// Rust-native client command: a registered headless parent's answer
    /// to the `headless_parent_delivery` frame `delivery_id`: the
    /// delivery receipt (the shape `worker_deliver_message` answers), or
    /// the error that refused the message.
    HeadlessParentReceipt => Control "headless_parent_receipt" {
        delivery_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        receipt: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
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
    fn commands_roundtrip() {
        for wire in [
            r#"{"type":"steer","activeSessionId":"s1","message":"m","content":[{"type":"text","text":"x"}],"streamingBehavior":"steer","queueKey":"q","admissionId":"a1"}"#,
            r#"{"type":"cancel_prompt_admission","activeSessionId":"s1","admissionId":"a1","cancelOwned":true}"#,
            r#"{"type":"worker_register","activeSessionId":"abc123def456","sessionId":"s-uuid","socketPath":"/tmp/w.sock","workerInstanceId":"inst-1","token":"tok","pid":4242}"#,
            r#"{"type":"mark_anthropic_warning_shown","activeSessionId":"s1"}"#,
            r#"{"type":"list_agent_peers","workerToken":"t","scope":"roster"}"#,
            r#"{"type":"agent_reply","activeSessionId":"root","from":"alpha","text":"42","replyId":"r1"}"#,
            r#"{"type":"prompt","activeSessionId":"alpha","message":"what number?","replyTo":"root"}"#,
            r#"{"type":"get_chat_view","activeSessionId":"s1"}"#,
            r#"{"type":"get_memory","activeSessionId":"s1"}"#,
            r#"{"type":"get_memory","activeSessionId":"s1","zoom":{"id":40,"count":8}}"#,
            r#"{"type":"get_memory_tree","activeSessionId":"s1"}"#,
            r#"{"type":"get_memory_tree","activeSessionId":"s1","node":{"id":40,"count":8}}"#,
            r#"{"type":"get_state_tree","activeSessionId":"s1"}"#,
            r#"{"type":"get_state_tree","activeSessionId":"s1","since":12}"#,
            r#"{"type":"get_state_rewind_plan","activeSessionId":"s1","cursor":0}"#,
            r#"{"type":"subscribe_state_tree","activeSessionId":"s1","since":3}"#,
            r#"{"type":"unsubscribe_state_tree","activeSessionId":"s1"}"#,
            r#"{"type":"get_unknown_effects","activeSessionId":"s1"}"#,
            r#"{"type":"resolve_unknown_effect","activeSessionId":"s1","effectId":"tool:c1","resolution":"notRun"}"#,
            r#"{"type":"get_ran_effects","activeSessionId":"s1"}"#,
            r#"{"type":"relay_ran_effect","activeSessionId":"s1","effect":{"key":"s2:c1:0","kind":"shellStep","command":"git push","classes":["exec","net"],"agent":"fix-tests","sessionId":"s2","atMs":5}}"#,
            r#"{"type":"answer_editor_permission","activeSessionId":"s1","requestId":"c1:0","verdict":"unsupported"}"#,
            r#"{"type":"relay_editor_permission","activeSessionId":"s1","request":{"requestId":"c1:0","toolCallId":"c1","command":"git push","classes":["net"],"agent":"fix-tests"}}"#,
            r#"{"type":"set_acceptance","activeSessionId":"s1","checks":[{"kind":"command","command":"cargo test","expect":0,"timeoutMs":60000,"protect":["tests/a.rs"]},{"kind":"judge","condition":"the README says how","evidence":["cat README.md"]}],"maxReturns":2,"intent":false}"#,
            r#"{"type":"set_acceptance","activeSessionId":"s1"}"#,
            r#"{"type":"get_acceptance","activeSessionId":"s1"}"#,
        ] {
            rt::<DaemonCommand>(wire);
        }
    }

    #[test]
    fn omitted_acceptance_fields_use_check_defaults() {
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
}
