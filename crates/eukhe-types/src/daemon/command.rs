#[cfg(test)]
use super::rt;
use super::{
  AgentMessage, DaemonClientCapability, DaemonClientId, DaemonCommandId, DaemonProtocolInfo,
  DaemonResumeCursor, Deserialize, JsonMap, Serialize, Value,
};
use crate::acceptance::CheckSpec;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DaemonCommandEnvelope {
  #[serde(rename = "type")]
  pub frame_type: DaemonCommandFrameType,
  pub id: DaemonCommandId,
  pub protocol: DaemonProtocolInfo,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub client_id: Option<DaemonClientId>,
  pub command: DaemonCommand,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DaemonCommandFrameType {
  #[serde(rename = "command")]
  Command,
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AgentPeerScope {
  Live,
  Roster,
}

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
    [Self::Family, Self::Peer]
      .into_iter()
      .find(|&audience| audience.as_str() == value)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AdmissionPriority {
  #[default]
  Interactive,
  Background,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DaemonSessionLifecycle {
  Resident,
  ClientOwned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DaemonClientKind {
  #[default]
  Interactive,
  Gateway,
  Watch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetachReason {
  Switch,
}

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
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub admission_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub rlm_notice_nonce: Option<String>,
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
        #[must_use]
        pub fn command_plane(command_type: &str) -> super::DaemonCommandPlane {
            match command_type {
                $($wire => super::DaemonCommandPlane::$plane,)+
                _ => super::DaemonCommandPlane::Control,
            }
        }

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
            pub const WIRE_NAMES: &'static [&'static str] = &[$($wire),+];

            #[must_use]
            pub fn wire_name(&self) -> &'static str {
                match self {
                    $(Self::$variant { .. } => $wire,)+
                }
            }

            #[must_use]
            pub fn active_session_id(&self) -> Option<&str> {
                match self {
                    $(Self::$variant { $($session,)? .. } => daemon_commands!(@session $($session)?),)+
                }
            }
        }
    };
    (@session) => { None };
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
        #[serde(default)]
        worker_token: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<AgentPeerScope>,
    },
    GetDirectWorkerTransport(active_session_id: String) => Control "get_direct_worker_transport",
    GetWorkerLiveness(active_session_id: String) => Control "get_worker_liveness",
    GetWorkerPeerTransport => Control "get_worker_peer_transport" {
        worker_token: String,
        target_active_session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        audience: Option<AgentMessageAudience>,
    },
    RosterSubscribe => Control "roster_subscribe",
    WorkerIdlePassivation => Control "worker_idle_passivation" {
        worker_token: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        idle_minutes: Option<u64>,
    },
    WorkerRosterDelta => Control "worker_roster_delta" {
        worker_token: String,
        summary: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        removed: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sequence: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worker_instance_id: Option<String>,
    },
    ProviderAdmissionAcquire => Control "provider_admission_acquire" {
        worker_token: String,
        provider_id: String,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        audience: Option<AgentMessageAudience>,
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
    PauseWorkers(active_session_id: String) => Control "pause_workers" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        own_run: Option<bool>,
    },
    ResumeWorkers(active_session_id: String) => Control "resume_workers" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        own_run: Option<bool>,
    },
    AbortAndSendQueued(active_session_id: String) => Session "abort_and_send_queued",
    StartSideQuestion(active_session_id: String) => Session "start_side_question" {
        #[serde(default)]
        side_question_id: String,
        #[serde(default)]
        question: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        previous_turns: Option<Value>,
    },
    AbortSideQuestion(active_session_id: String) => Session "abort_side_question" {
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
    ListKernelBash(active_session_id: String) => Session "list_kernel_bash",
    TailKernelBash(active_session_id: String) => Session "tail_kernel_bash" {
        activity_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<u32>,
    },
    KillKernelBash(active_session_id: String) => Session "kill_kernel_bash" {
        activity_id: String,
    },
    FactoryActivity(active_session_id: String) => Control "factory_activity" {
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        run_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        spec_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u64>,
    },
    WorkflowActivity(active_session_id: String) => Control "workflow_activity",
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
    GetBudget(active_session_id: String) => Session "get_budget",
    SetBudget(active_session_id: String) => Session "set_budget" {
        limits: crate::budget::RunLimits,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        standing: bool,
    },
    SetBudgetLimits(active_session_id: String) => Session "set_budget_limits" {
        on: bool,
    },
    AddBudget(active_session_id: String) => Session "add_budget" {
        amounts: crate::budget::BudgetAmounts,
    },
    AuditBudget(active_session_id: String) => Session "audit_budget",
    UndoTurn(active_session_id: String) => Session "undo_turn",
    GetTurnDiff(active_session_id: String) => Session "get_turn_diff" {
        #[serde(default)]
        scope: crate::undo::DiffScope,
    },
    GetContextTree(active_session_id: String) => Session "get_context_tree",
    GetCommands(active_session_id: String) => Session "get_commands",
    GetResourceSnapshot(active_session_id: String) => Session "get_resource_snapshot",
    GetMcpConnections(active_session_id: String) => Session "get_mcp_connections",
    SetMcpStaticToken(active_session_id: String) => Control "set_mcp_static_token" {
        server: String,
        token: String,
    },
    RemoveMcpConnection(active_session_id: String) => Control "remove_mcp_connection" {
        server: String,
    },
    ReplaceAcpMcpServers(active_session_id: String) => Session "replace_acp_mcp_servers" {
        owner_id: String,
        servers: Value,
    },
    GetModelCatalog(active_session_id: String) => Session "get_model_catalog",
    GetAvailableModels(active_session_id: String) => Session "get_available_models",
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
        #[serde(default)]
        level: String,
    },
    SetServiceTier(active_session_id: String) => Session "set_service_tier" {
        service_tier: Option<crate::ai::ServiceTier>,
    },
    CycleThinkingLevel(active_session_id: String) => Session "cycle_thinking_level" {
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
    Cvar(active_session_id: String) => Session "cvar" {
        line: String,
        #[serde(default)]
        global: bool,
    },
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
    GetRunOutcome(active_session_id: String) => Session "get_run_outcome",
    GetUnknownEffects(active_session_id: String) => Session "get_unknown_effects",
    GetRanEffects(active_session_id: String) => Session "get_ran_effects",
    RelayRanEffect(
        active_session_id: String,
    ) => Control "relay_ran_effect" {
        effect: crate::effects::RanEffectDraft,
    },
    AnswerEditorPermission(active_session_id: String) => Session "answer_editor_permission" {
        request_id: String,
        verdict: crate::effects::EditorVerdict,
    },
    RelayEditorPermission(
        active_session_id: String,
    ) => Control "relay_editor_permission" {
        request: crate::effects::EditorPermissionRequest,
    },
    ResolveUnknownEffect(active_session_id: String) => Session "resolve_unknown_effect" {
        effect_id: String,
        resolution: crate::effects::EffectResolution,
    },
    SetAcceptance(active_session_id: String) => Session "set_acceptance" {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        checks: Vec<CheckSpec>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_returns: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        intent: Option<bool>,
    },
    GetAcceptance(active_session_id: String) => Session "get_acceptance",
    GetSystemPrompt(active_session_id: String) => Session "get_system_prompt",
    GetChatView(active_session_id: String) => Session "get_chat_view",
    GetMemory(active_session_id: String) => Session "get_memory" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        zoom: Option<super::MemoryZoom>,
    },
    GetMemoryTree(active_session_id: String) => Session "get_memory_tree" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<super::MemoryZoom>,
    },
    GetStateTree(active_session_id: String) => Control "get_state_tree" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<u64>,
    },
    SubscribeStateTree(active_session_id: String) => Control "subscribe_state_tree" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<u64>,
    },
    UnsubscribeStateTree(active_session_id: String) => Control "unsubscribe_state_tree",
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
    MarkAnthropicWarningShown(active_session_id: String) => Control "mark_anthropic_warning_shown",
    AgentReply(
        active_session_id: String,
    ) => Control "agent_reply" {
        from: String,
        text: String,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        if_idle: Option<bool>,
    },
    WorkerRegister(active_session_id: String) => Control "worker_register" {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
        socket_path: String,
        worker_instance_id: String,
        token: String,
        pid: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        build_id: Option<String>,
    },
    RegisterHeadlessParent => Control "register_headless_parent" {
        session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_file: Option<String>,
        cwd: String,
    },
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
