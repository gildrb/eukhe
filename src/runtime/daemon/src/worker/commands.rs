use crate::session_stats::totals;
use anyhow::Context;
use std::sync::Arc;
use std::time::Duration;

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::execution::rlm::BashActivityAction;
use eukhe_core::orchestration::agent_messaging::AgentFamilyRelationship;
use eukhe_core::orchestration::children::PauseAction;
use eukhe_core::resources::settings::cvar::table;
use eukhe_core::session::context::messages::SESSION_RENAMED_CUSTOM_TYPE;
use eukhe_core::session::submission::withdrawn::{AbortQueue, InputGate, InputStore, InputTurn};
use eukhe_core::session::submission::PromptTicket;
use eukhe_durable::entries::ASSISTANT_ENTRY;
use eukhe_durable::harness::types::{ConversationAbortOptions, WhenBusy};
use eukhe_durable::harness::{Conversation, Harness};
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::{EntryId, SubmissionId};
use eukhe_types::daemon::SessionEvent;
use eukhe_types::pi_ai::{AssistantContentBlock, AssistantMessage, Message};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::durable_host::bridge::{content_preview, QueuedInput, QueuedMode};
use super::durable_host::meta;
use super::durable_host::suspended::{write_suspended, SuspendedState, WithdrawnInput};
use super::durable_host::wire_messages::{entry_model_message, entry_wire_message};
use super::durable_host::ConversationMirror;
use super::input::PromptError;
use super::{
  lock_core, response_failure, response_success, CommandResult, HostedSession, RunAdmission, Worker,
};
use crate::commands::setting_switches::{cvar_failure, enabled, queue_mode, transport, CvarReply};
use crate::protocol::{
  result_response, CommandFailure, DaemonErrorInfo, DaemonResponse, DaemonSessionClosedReason,
};
use crate::rlm_children::ChildCloseReason;
use crate::side_question::SideQuestionManager;

const KILL_NOTICE_BUDGET: Duration = Duration::from_secs(1);

const INITIALIZING: &str = "Session is still initializing";

fn provider_content(message: &AssistantMessage) -> bool {
  message.content.iter().any(|block| match block {
    AssistantContentBlock::Text(text) => !text.text.trim().is_empty(),
    AssistantContentBlock::Thinking(thinking) => !thinking.thinking.trim().is_empty(),
    AssistantContentBlock::ToolCall(call) => {
      !call.name.trim().is_empty() || !call.arguments.is_empty()
    }
  })
}

fn responded(mirror: &ConversationMirror, submission: SubmissionId, input: EntryId) -> bool {
  mirror
    .run
    .as_ref()
    .is_some_and(|run| run.contains(&submission))
    && (mirror.partial.as_ref().is_some_and(provider_content)
      || mirror
        .entries
        .iter()
        .rev()
        .take_while(|entry| entry.id > input)
        .any(|entry| {
          entry.kind == ASSISTANT_ENTRY.kind()
            && entry_model_message(entry)
              .and_then(Message::as_assistant)
              .is_some_and(provider_content)
        }))
}

#[derive(serde::Serialize, serde::Deserialize)]
struct FirstPrompt {
  session: String,
  generation: String,
  submission: SubmissionId,
  admission: [u8; 32],
}

impl FirstPrompt {
  fn current(&self, core: &super::SessionCore) -> bool {
    core.session_id == self.session
      && core.generation == self.generation
      && core.run_gate.child_submission() == Some(self.submission)
  }
}

impl Worker {
  pub(crate) const FIRST_PROMPT: &str = "rlmFirstPrompt";

  pub(crate) async fn dispatch(&self, command_type: &str, payload: &Value) -> DaemonResponse {
    let reply = |result: CommandResult| result_response(None, command_type, result);
    let data =
      |result: Result<Value, CommandFailure>| result_response(None, command_type, result.map(Some));
    let detailed = |result: CommandResult| {
      result_response(
        None,
        command_type,
        result.map_err(|error| CommandFailure::plain(format!("{error:#}"))),
      )
    };
    let cvar = |result: CvarReply| {
      (result).map_or_else(
        |error| cvar_failure(command_type, error),
        |data| response_success(None, command_type, data),
      )
    };
    let side_question = |handle: fn(&SideQuestionManager, &Value) -> DaemonResponse| {
      handle(&self.side_questions, payload)
    };
    match command_type {
      "create" => data(self.handle_create(payload).await),
      "attach" => self.handle_attach(payload).await,
      "detach" => self.handle_detach(payload).await,
      "prompt" | "prompt_and_wait" => match self.handle_prompt(command_type, payload).await {
        Ok(None) if command_type == "prompt" && payload.get(Self::FIRST_PROMPT).is_some() => {
          response_success(None, command_type, self.first_prompt(payload))
        }
        Ok(data) => response_success(None, command_type, data),
        Err(PromptError::Empty) => response_failure(None, "prompt", "Prompt cannot be empty", None),
        Err(PromptError::Message(message)) => response_failure(None, command_type, &message, None),
        Err(PromptError::PrefixRefused(message)) => response_failure(
          None,
          command_type,
          &message,
          Some(DaemonErrorInfo::PrefixRefused),
        ),
        Err(PromptError::Limits(error)) => cvar_failure(command_type, error),
      },
      "steer" => reply(self.handle_queue(payload, WhenBusy::Steer).await),
      "follow_up" => reply(self.handle_queue(payload, WhenBusy::FollowUp).await),
      "abort" => {
        let response = reply(self.handle_abort(AbortQueue::Suspend).await);
        if payload.get(crate::rlm_children::RLM_CANCEL) == Some(&Value::Bool(true)) {
          if let Some(hosted) = self.session.get() {
            for job in hosted.deps().jobs.jobs() {
              job.kill();
            }
          }
        }
        response
      }
      "abort_and_send_queued" => reply(self.handle_abort(AbortQueue::Send).await),
      "abort_and_clear_queue" => reply(self.handle_abort(AbortQueue::Clear).await),
      "pause_workers" => detailed(self.handle_pause_workers(payload, PauseAction::Pause).await),
      "resume_workers" => detailed(
        self
          .handle_pause_workers(payload, PauseAction::Resume)
          .await,
      ),
      "start_side_question" => side_question(SideQuestionManager::start),
      "abort_side_question" => side_question(SideQuestionManager::abort),
      "answer_editor_permission" => self.editor_permissions.answer(payload),
      "relay_editor_permission" => self.editor_permissions.relay(payload).await,
      "compact" => reply(self.handle_compaction(payload).await),
      "abort_compaction" => reply(self.compaction.abort().await),
      "set_auto_compaction" => cvar(
        self
          .handle_switch(
            command_type,
            &table::COMPACTION_ENABLED,
            Ok(enabled(payload).unwrap_or("false")),
          )
          .await,
      ),
      "wait_for_idle" => reply(self.handle_wait_for_idle(payload).await),
      "wait_for_headless_completion" => {
        reply(self.handle_wait_for_headless_completion(payload).await)
      }
      "get_state" if payload.get(Self::FIRST_PROMPT).is_some() => {
        reply(self.first_prompt_state(&payload[Self::FIRST_PROMPT]).await)
      }
      "get_state" => reply(self.handle_get_state().await),
      "get_messages" => reply(self.handle_get_messages()),
      "get_session_header" => reply(self.handle_get_session_header()),
      "get_session_stats" => reply(self.handle_get_session_stats()),
      "get_budget" => reply(self.handle_get_budget().await),
      "set_budget" => reply(self.handle_set_budget(payload).await),
      "set_budget_limits" => cvar(self.handle_set_budget_limits(payload).await),
      "add_budget" => reply(self.handle_add_budget(payload).await),
      "audit_budget" => reply(self.handle_audit_budget().await),
      "undo_turn" => data(self.handle_undo_turn().await),
      "get_turn_diff" => data(self.handle_get_turn_diff(payload).await),
      "get_model_catalog" => reply(self.handle_get_model_catalog()),
      "refresh_models" => detailed(self.handle_refresh_models(payload).await),
      "get_queue" => reply(self.handle_get_queue()),
      "clear_queue" => reply(self.handle_clear_queue().await),
      "get_last_assistant_text" => reply(self.handle_get_last_assistant_text()),
      "get_run_outcome" => reply(self.handle_get_run_outcome(payload).await),
      "get_unknown_effects" => reply(self.handle_get_unknown_effects().await),
      "get_ran_effects" => reply(self.handle_get_ran_effects().await),
      "relay_ran_effect" => reply(self.handle_relay_ran_effect(payload).await),
      "resolve_unknown_effect" => reply(self.handle_resolve_unknown_effect(payload).await),
      "set_acceptance" => detailed(self.handle_set_acceptance(payload).await),
      "get_acceptance" => detailed(self.handle_get_acceptance().await),
      "get_connection_state" => reply(self.handle_get_connection_state()),
      "get_mcp_connections" => reply(self.handle_get_mcp_connections().await),
      "set_mcp_static_token" => reply(self.handle_set_mcp_static_token(payload).await),
      "remove_mcp_connection" => reply(self.handle_remove_mcp_connection(payload).await),
      "get_rlm_children" => detailed(self.handle_get_rlm_children().await),
      "get_context_tree" => reply(self.handle_get_context_tree().await),
      "get_commands" => reply(self.handle_get_commands()),
      "get_resource_snapshot" => reply(self.handle_get_resource_snapshot()),
      "get_session_context" => reply(self.handle_get_session_context().await),
      "get_system_prompt" => reply(self.handle_get_system_prompt().await),
      "get_chat_view" => reply(self.handle_get_chat_view().await),
      "get_memory" => detailed(self.handle_get_memory(payload).await),
      "get_memory_tree" => detailed(self.handle_get_memory_tree(payload).await),
      "get_state_tree" | "subscribe_state_tree" => reply(self.handle_get_state_tree(payload).await),
      "get_state_rewind_plan" => reply(self.handle_get_state_rewind_plan(payload).await),
      "get_tool_definition" => reply(self.handle_get_tool_definition(payload).await),
      "get_rlm_max_depth_status" => reply(self.handle_get_rlm_max_depth_status().await),
      "get_available_models" => reply(self.handle_get_available_models().await),
      "worker_deliver_message" => reply(self.handle_worker_deliver_message(payload).await),
      "kill" => reply(self.handle_kill(payload).await),
      "shutdown" => detailed(self.handle_shutdown().await),
      "worker_quiesce" => self.handle_quiesce().await,
      "worker_release" => self.handle_release(),
      "worker_handover" => detailed(self.handle_handover().await),
      "rename" | "set_session_name" => reply(self.handle_rename(payload).await),
      "mark_anthropic_warning_shown" => reply(self.handle_mark_anthropic_warning_shown().await),
      "agent_reply" => detailed(self.handle_agent_reply(payload).await),
      "rename_saved_session" => reply(self.handle_rename_saved_session(payload).await),
      "delete_saved_session" => reply(self.handle_delete_saved_session(payload).await),
      "replace_acp_mcp_servers" => reply(self.handle_replace_acp_mcp_servers(payload)),
      "set_model" => data(self.handle_set_model(payload).await),
      "set_thinking_level" => reply(self.handle_set_thinking_level(payload).await),
      "cycle_model" => reply(self.handle_cycle_model(payload).await),
      "set_scoped_models" => reply(self.handle_set_scoped_models(payload)),
      "cycle_thinking_level" => self.handle_cycle_thinking_level(payload).await,
      "set_service_tier" => reply(self.handle_set_service_tier(payload).await),
      "set_transport" => cvar(
        self
          .handle_switch(command_type, &table::TRANSPORT, transport(payload))
          .await,
      ),
      "set_steering_mode" => cvar(
        self
          .handle_switch(command_type, &table::STEERING_MODE, queue_mode(payload))
          .await,
      ),
      "set_follow_up_mode" => cvar(
        self
          .handle_switch(command_type, &table::FOLLOW_UP_MODE, queue_mode(payload))
          .await,
      ),
      "set_auto_retry" => cvar(
        self
          .handle_switch(
            command_type,
            &table::RETRY_ENABLED,
            enabled(payload).ok_or("enabled"),
          )
          .await,
      ),
      "cvar" => cvar(self.handle_cvar(payload).await),
      "cvar_save" => cvar(self.handle_cvar_save().await),
      "abort_retry" => reply(self.handle_abort_retry().await),
      "get_session_tree" => reply(self.tree_navigation.get_session_tree().await),
      "get_user_messages_for_forking" => {
        reply(self.tree_navigation.get_user_messages_for_forking().await)
      }
      "set_session_entry_label" => {
        reply(self.tree_navigation.set_session_entry_label(payload).await)
      }
      "navigate_tree" => reply(self.handle_navigate_tree(payload).await),
      "fork" => data(self.handle_fork(payload).await),
      "abort_branch_summary" => {
        self.tree_navigation.abort();
        reply(Ok(None))
      }
      "export_html" => self.exports.export_html(payload).await,
      "export_jsonl" => self.exports.export_jsonl(payload).await,
      "mutate_queued_message" => reply(self.handle_mutate_queued_message(payload).await),
      "resume_queue" => reply(self.handle_resume_queue().await),
      "factory_activity" => reply(self.handle_factory_activity(payload).await),
      "workflow_activity" => reply(self.handle_workflow_activity().await),
      "workflow_cancel" => reply(self.handle_workflow_cancel(payload).await),
      "execute_bash" => reply(self.handle_execute_bash(payload).await),
      "execute_bash_and_wait" => reply(self.handle_execute_bash_and_wait(payload).await),
      "abort_bash" => reply(self.handle_abort_bash()),
      "list_kernel_bash" => reply(
        self
          .handle_kernel_bash_activity(BashActivityAction::List, payload)
          .await,
      ),
      "tail_kernel_bash" => reply(
        self
          .handle_kernel_bash_activity(BashActivityAction::Tail, payload)
          .await,
      ),
      "kill_kernel_bash" => reply(
        self
          .handle_kernel_bash_activity(BashActivityAction::Kill, payload)
          .await,
      ),
      "append_custom_message" => detailed(self.handle_append_custom_message(payload).await),
      "restore_next_turn" => detailed(self.handle_restore_next_turn(payload).await),
      "restore_actions" => reply(self.handle_restore_actions(payload).await),
      "refine" => detailed(self.handle_refine(payload).await),
      "reload" => reply(self.ready().map(|()| None)),
      "cancel_rlm_child" => detailed(self.handle_cancel_rlm_child(payload).await),
      "delete_rlm_subagent" => detailed(self.handle_delete_rlm_subagent(payload).await),
      "set_rlm_max_depth" => reply(self.handle_set_rlm_max_depth(payload).await),
      "acquire_session_input_pause" => {
        reply(self.handle_acquire_session_input_pause(payload).await)
      }
      "release_session_input_pause" => {
        reply(self.handle_release_session_input_pause(payload).await)
      }
      "cancel_prompt_admission" => reply(self.handle_cancel_prompt_admission(payload).await),
      "new_session" => data(self.handle_new_session().await),
      "switch_session" => data(self.handle_switch_session(payload).await),
      "import_jsonl" => data(self.handle_import_jsonl(payload).await),
      "agent_messages_status" => reply(self.handle_agent_messages_status()),
      "agent_messages_pause" => detailed(self.handle_agent_messages_pause().await),
      "agent_messages_resume" => reply(self.handle_agent_messages_resume()),
      "agent_messages_clear" => detailed(self.handle_agent_messages_clear().await),
      "cron_list" => reply(self.handle_cron_list(payload)),
      "heartbeats_list" => reply(self.handle_heartbeats_list()),
      "heartbeat_manage" => reply(self.handle_heartbeat_manage(payload).await),
      "cron_add" => reply(self.handle_cron_add(payload).await),
      "cron_cancel" => reply(self.handle_cron_cancel(payload).await),
      "heartbeat_get" => reply(self.handle_heartbeat_get(payload)),
      "heartbeat_set" => reply(self.handle_heartbeat_set(payload).await),
      "heartbeat_update" => reply(self.handle_heartbeat_update(payload).await),
      other => response_failure(
        None,
        command_type,
        &format!("Unknown worker command: {other}"),
        None,
      ),
    }
  }

  pub(crate) fn ready_session(&self) -> anyhow::Result<Arc<HostedSession>> {
    self.ready()?;
    self
      .session
      .get()
      .ok_or_else(|| anyhow::Error::msg(INITIALIZING))
  }

  pub(crate) fn ready(&self) -> anyhow::Result<()> {
    let core = lock_core(&self.core);
    if !core.created {
      anyhow::bail!(INITIALIZING);
    }
    if core.shutdown_requested {
      anyhow::bail!("Session is shutting down");
    }
    Ok(())
  }

  fn handle_replace_acp_mcp_servers(&self, payload: &Value) -> CommandResult {
    let owner_id = payload
      .get("ownerId")
      .and_then(Value::as_str)
      .unwrap_or_default();
    if owner_id.is_empty() {
      return Err(anyhow::Error::msg("ACP MCP owner id is required"));
    }
    let servers: Vec<eukhe_core::providers::mcp::AcpMcpServerConfig> = payload
      .get("servers")
      .cloned()
      .map_or_default(|servers| serde_json::from_value(servers).unwrap_or_default());
    let busy = lock_core(&self.core).is_busy();
    if !servers.is_empty() && busy {
      return Err(anyhow::Error::msg(
        "Cannot replace ACP MCP servers while the agent is running",
      ));
    }
    let manager = self.session.get().map_or_else(
      || Arc::clone(&self.acp_mcp),
      |hosted| Arc::clone(&hosted.deps().mcp),
    );
    let manager = manager
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Err(error) = manager.replace_acp_servers(&servers, owner_id) {
      if manager.can_release_acp_servers(owner_id) {
        let _ = manager.replace_acp_servers(&[], owner_id);
      }
      return Err(anyhow::Error::msg(error.to_string()));
    }
    Ok(None)
  }

  async fn handle_abort(&self, queue: AbortQueue) -> CommandResult {
    let hosted = self.ready_session()?;
    let admission = if queue == AbortQueue::Send {
      Some(RunAdmission::enter(&self.core).await)
    } else {
      None
    };
    let inputs = WorkerInputs::new(&hosted, &self.core, &self.events)?;
    let main = inputs.main();
    eukhe_core::orchestration::loop_mode::interrupt_loop(
      hosted.harness(),
      main,
      &BACKGROUND_CONTEXT,
    )
    .await?;
    let turn = InputTurn::enter(&inputs).await;
    let withdrawn = inputs.inbox().await?;
    let cleared = turn.abort(queue, withdrawn).await?;
    drop(admission);
    let data = cleared.map(|inputs| {
      lane_texts(
        inputs
          .into_iter()
          .map(|input| (input.mode, content_preview(&input.content))),
      )
    });
    hosted.events_delivered().await;
    Ok(data)
  }

  fn first_prompt(&self, payload: &Value) -> Option<Value> {
    let session = payload.get(Self::FIRST_PROMPT)?.as_str()?;
    let admission = payload.get("admissionId")?.as_str()?;
    let core = lock_core(&self.core);
    if core.session_id != session {
      return None;
    }
    let prompt = FirstPrompt {
      session: session.to_owned(),
      generation: core.generation.clone(),
      submission: core.run_gate.child_submission()?,
      admission: Sha256::digest(admission).into(),
    };
    Some(json!({ (Self::FIRST_PROMPT): prompt }))
  }

  async fn first_prompt_state(&self, value: &Value) -> CommandResult {
    let prompt: FirstPrompt = serde::Deserialize::deserialize(value)?;
    let hosted = self.ready_session()?;
    let busy =
      |core: &super::SessionCore| core.is_busy() || super::summary::queued_inputs(core) > 0;
    let active = busy(&lock_core(&self.core));
    let waiting = if active {
      None
    } else {
      Some(super::summary::read_waiting_on(&hosted).await)
    };
    let mut input = None;
    if prompt.current(&lock_core(&self.core)) {
      let cx = &BACKGROUND_CONTEXT;
      if let Some(handle) = hosted.harness().submission(prompt.submission, cx).await? {
        let record = handle.status(cx).await?;
        if record
          .request_id
          .as_deref()
          .is_some_and(|id| Sha256::digest(id)[..] == prompt.admission)
        {
          input = record.state.entry();
        }
      }
    }
    let mut core = lock_core(&self.core);
    if hosted.binding.current().is_none() {
      anyhow::bail!("The session was replaced while reading its state");
    }
    if let Some(waiting) = waiting {
      core.note_waiting_on(waiting);
    }
    let landed = prompt.current(&core)
      && input
        .zip(core.view.as_ref())
        .is_some_and(|(entry, view)| responded(view.translator.mirror(), prompt.submission, entry));
    let running = busy(&core)
      || core
        .waiting_on
        .as_ref()
        .is_some_and(|work| work.subagents > 0);
    Ok(Some(
      json!({ (Self::FIRST_PROMPT): landed, "busy": running }),
    ))
  }

  async fn handle_get_state(&self) -> CommandResult {
    let hosted = self.ready_session()?;
    let waiting_on = super::summary::read_waiting_on(&hosted).await;
    let left = super::summary::read_left(&hosted).await;
    let snapshot = {
      let mut core = lock_core(&self.core);
      if hosted.binding.current().is_none() {
        anyhow::bail!("The session was replaced while reading its state");
      }
      core.note_waiting_on(waiting_on);
      self.summary_snapshot_locked(&core)
    };
    let mut summary = snapshot.finish();
    match left {
      Ok(items) => summary.left = items,
      Err(error) => {
        tracing::warn!(%error, "the run's left work read failed");
        summary.left_error = Some(error.to_string());
      }
    }
    Ok(Some(serde_json::to_value(summary)?))
  }

  fn handle_get_session_header(&self) -> CommandResult {
    self.ready()?;
    let core = lock_core(&self.core);
    let header = json!({
        "type": "session",
        "version": eukhe_core::storage::history::CURRENT_SESSION_VERSION,
        "id": core.session_id,
        "timestamp": core.created_at,
        "cwd": core.cwd,
        "rlmDepth": core.rlm_depth,
    });
    Ok(Some(json!({ "header": header })))
  }

  fn handle_get_session_stats(&self) -> CommandResult {
    self.ready()?;
    let (history, usage, catalog, path, session_id) = {
      let core = lock_core(&self.core);
      let Some(view) = core.view.as_ref() else {
        return Err(::core::convert::Into::into(anyhow::Error::msg(
          INITIALIZING,
        )));
      };
      (
        view.translator.summary_history(),
        view.translator.mirror().usage.clone(),
        super::shown_model(&core, &self.session),
        core.session_dir.clone(),
        core.session_id.clone(),
      )
    };
    let mut counts = history.message_counts();
    for usage in usage.models.values().chain(usage.tools.values()) {
      counts.input = counts.input.saturating_add(usage.input);
      counts.output = counts.output.saturating_add(usage.output);
      counts.cache_read = counts.cache_read.saturating_add(usage.cache_read);
      counts.cache_write = counts.cache_write.saturating_add(usage.cache_write);
      counts.cost += usage.cost.total;
    }
    let mut stats = totals(path.as_deref(), &session_id, &counts);
    if let Some(meter) = catalog
      .as_ref()
      .and_then(crate::commands::state_getters::ContextMeter::of_model)
    {
      stats["contextUsage"] = history.context_usage(&meter);
    }
    Ok(Some(stats))
  }

  fn handle_get_messages(&self) -> CommandResult {
    self.ready()?;
    let core = lock_core(&self.core);
    let messages: Vec<Value> = core.view.as_ref().map_or_default(|view| {
      crate::commands::state_getters::mirror_context_rows(&view.translator.mirror().entries)
        .collect()
    });
    Ok(Some(json!({ "messages": messages })))
  }

  fn handle_get_queue(&self) -> CommandResult {
    self.ready()?;
    let core = lock_core(&self.core);
    let texts = lane_texts(core.queued().map(|input| (input.mode, input.text.clone())));
    Ok(Some(texts))
  }

  async fn handle_clear_queue(&self) -> CommandResult {
    let hosted = self.ready_session()?;
    let inputs = WorkerInputs::new(&hosted, &self.core, &self.events)?;
    let turn = InputTurn::enter(&inputs).await;
    let cleared = turn.clear(inputs.inbox().await?, |_| true).await?;
    drop(turn);
    Ok(Some(lane_texts(
      cleared
        .into_iter()
        .map(|input| (input.mode, content_preview(&input.content))),
    )))
  }

  fn handle_get_last_assistant_text(&self) -> CommandResult {
    self.ready()?;
    let core = lock_core(&self.core);
    let text = core.view.as_ref().and_then(|view| {
      view
        .translator
        .mirror()
        .entries
        .iter()
        .rev()
        .filter(|entry| entry.kind == ASSISTANT_ENTRY.kind())
        .map(Arc::as_ref)
        .find_map(entry_wire_message)
        .map(|message| crate::types::message_text(&message))
    });
    Ok(Some(json!({ "text": text })))
  }

  async fn handle_kill(&self, payload: &Value) -> CommandResult {
    let reason = ChildCloseReason::from_payload(payload);
    self
      .side_questions
      .abort_all_and_settle(super::SIDE_QUESTION_SETTLE_TIMEOUT)
      .await;
    let closed = match reason {
      ChildCloseReason::Killed => {
        self.cancel_session_scheduled_jobs().await?;
        DaemonSessionClosedReason::Killed
      }
      ChildCloseReason::Replaced => {
        self.cancel_session_rlm_heartbeats().await?;
        DaemonSessionClosedReason::Replaced
      }
      ChildCloseReason::Shutdown => DaemonSessionClosedReason::Shutdown,
    };
    let hosted = self.session.get();
    let _watches = if let Some(hosted) = &hosted {
      let watches = hosted
        .close_rlm_children(reason)
        .await
        .context("close RLM children at kill")?;
      if reason != ChildCloseReason::Shutdown {
        meta::mark_archived(hosted.harness(), &BACKGROUND_CONTEXT).await?;
      }
      watches
    } else {
      None
    };
    self
      .record_recovery(false, reason.wire_marker().unwrap_or("killed"))
      .context("record kill recovery")?;
    lock_core(&self.core).created = false;
    self.user_bash.abort();
    self.close_hosted_session().await;
    let active_session_id = lock_core(&self.core).active_session_id.clone();
    let _ = self.emit_session_closed(active_session_id, closed);
    let gate = self.events.current_seq();
    if tokio::time::timeout(KILL_NOTICE_BUDGET, self.events.delivered(gate))
      .await
      .is_err()
    {
      eprintln!(
                "eukhe-daemon worker: a client did not take the session_closed notice within {}ms; the kill proceeds",
                KILL_NOTICE_BUDGET.as_millis()
            );
    }
    let reporter = std::mem::take(
      &mut *self
        .herdr
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    reporter.release().await;
    Ok(None)
  }

  pub(crate) async fn close_hosted_session(&self) {
    let _side_questions = self.suspend_side_questions();
    let Some(hosted) = self.session.take() else {
      return;
    };
    self.stop_memory_updates().await;
    self.follow_state_tree(None).await;
    self.follow_budget(None).await;
    hosted.deps().begin_close().await;
    if let Ok(main) = hosted.main() {
      if let Err(error) = main
        .abort(ConversationAbortOptions::default(), &BACKGROUND_CONTEXT)
        .await
      {
        eprintln!("eukhe-daemon worker: aborting the run at close failed: {error}");
      }
    }
    hosted.events_delivered().await;
    if let Err(error) = hosted.close(&BACKGROUND_CONTEXT).await {
      eprintln!("eukhe-daemon worker: closing the session failed: {error}");
    }
  }

  async fn handle_mark_anthropic_warning_shown(&self) -> CommandResult {
    let hosted = self.ready_session()?;
    if !lock_core(&self.core).anthropic_warning_shown {
      meta::mark_anthropic_warning_shown(hosted.harness(), &BACKGROUND_CONTEXT).await?;
      lock_core(&self.core).anthropic_warning_shown = true;
    }
    Ok(None)
  }

  async fn handle_rename(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let name = payload.get("name").and_then(Value::as_str).unwrap_or("");
    if name.trim().is_empty() {
      return Err(anyhow::Error::msg("Session name cannot be empty"));
    }
    let suffix = if payload.get("renamedBy").and_then(Value::as_str)
      == Some(AgentFamilyRelationship::Parent.as_str())
    {
      " by parent"
    } else {
      ""
    };
    let summary = self.rename_session(&hosted, name, suffix).await?;
    Ok(Some(serde_json::to_value(&summary).unwrap_or(Value::Null)))
  }

  pub(crate) async fn rename_session(
    &self,
    hosted: &HostedSession,
    name: &str,
    suffix: &str,
  ) -> SessionResult<eukhe_types::daemon::SessionSummary> {
    let _rename = self.rename_gate.lock().await;
    let previous = lock_core(&self.core).session_name.clone();
    let summary = self.commit_session_name(hosted, name).await?;
    if let Some(previous) = previous.filter(|previous| previous != name) {
      let content = Value::String(format!("Session renamed `{previous}` -> `{name}`{suffix}"));
      let row = crate::workspace::session_custom::CustomRow {
        custom_type: SESSION_RENAMED_CUSTOM_TYPE,
        content: &content,
        display: true,
        details: None,
        timestamp: crate::util::now_ms(),
      };
      let written = async {
        let main = hosted.main()?;
        crate::workspace::session_custom::write_custom_row(&main, row).await
      }
      .await;
      if let Err(error) = written {
        eprintln!("eukhe-daemon worker: the session_renamed notice failed: {error:#}");
      }
    }
    Ok(summary)
  }

  /// # Errors
  pub(crate) async fn commit_session_name(
    &self,
    hosted: &HostedSession,
    name: &str,
  ) -> SessionResult<eukhe_types::daemon::SessionSummary> {
    meta::set_session_name(
      hosted.harness(),
      Some(name.to_string()),
      &BACKGROUND_CONTEXT,
    )
    .await?;
    let summary = {
      let mut core = lock_core(&self.core);
      core.session_name = Some(name.to_string());
      self
        .roster_delta_sequence
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
      self.summary_snapshot_locked(&core)
    }
    .finish();
    hosted.publish_own_summary(&summary);
    self.emit_worker_event(SessionEvent::SessionInfoChanged {
      name: Some(name.to_string()),
    });
    self.push_roster_delta();
    Ok(summary)
  }
}

#[derive(Clone)]
pub(crate) struct WorkerInputs {
  main: Conversation,
  harness: Harness,
  core: Arc<std::sync::Mutex<super::SessionCore>>,
  events: Arc<super::EventPump>,
  gate: Arc<InputGate>,
}

impl WorkerInputs {
  pub(crate) fn new(
    hosted: &HostedSession,
    core: &Arc<std::sync::Mutex<super::SessionCore>>,
    events: &Arc<super::EventPump>,
  ) -> SessionResult<Self> {
    Ok(Self {
      main: hosted.main()?,
      harness: hosted.harness().clone(),
      core: Arc::clone(core),
      events: Arc::clone(events),
      gate: Arc::clone(&lock_core(core).withdrawn_gate),
    })
  }

  pub(crate) async fn inbox(&self) -> SessionResult<Vec<WithdrawnInput>> {
    let inbox = super::durable_host::bridge::inbox_previews(
      &self.harness,
      self.main.id(),
      &BACKGROUND_CONTEXT,
    )
    .await?;
    Ok(inbox.into_iter().map(WithdrawnInput::from).collect())
  }

  pub(crate) async fn restore_queue(
    hosted: &HostedSession,
    core: &Arc<std::sync::Mutex<super::SessionCore>>,
    events: &Arc<super::EventPump>,
    queued: Vec<QueuedInput>,
  ) -> SessionResult<()> {
    if queued.is_empty() {
      return Ok(());
    }
    let inputs = Self::new(hosted, core, events)?;
    let turn = InputTurn::enter(&inputs).await;
    turn
      .restore(
        inputs.read(),
        queued.into_iter().map(WithdrawnInput::from).collect(),
      )
      .await
  }
}

fn lane_texts(inputs: impl Iterator<Item = (QueuedMode, String)>) -> Value {
  let (steering, follow_up) =
    QueuedMode::split(inputs.map(|(mode, text)| (mode, Value::String(text))));
  Value::Object(serde_json::Map::from_iter([
    ("steering".to_owned(), Value::Array(steering)),
    ("followUp".to_owned(), Value::Array(follow_up)),
  ]))
}

impl InputStore for WorkerInputs {
  type Input = WithdrawnInput;
  type Guard = crate::prompt_admission::PendingAdmission;

  fn gate(&self) -> &InputGate {
    &self.gate
  }

  fn paused(&self) -> bool {
    lock_core(&self.core).input_pauses.paused()
  }

  fn has_held(&self) -> bool {
    !lock_core(&self.core).held.is_empty()
  }

  fn main(&self) -> &Conversation {
    &self.main
  }

  fn harness(&self) -> &Harness {
    &self.harness
  }

  fn read(&self) -> SuspendedState {
    let core = lock_core(&self.core);
    SuspendedState {
      suspended: core.suspended.iter().map(WithdrawnInput::from).collect(),
      held: core.held.iter().map(WithdrawnInput::from).collect(),
    }
  }

  async fn save(&self, state: &SuspendedState) -> SessionResult<()> {
    write_suspended(&self.harness, self.main.id(), state, &BACKGROUND_CONTEXT).await?;
    let mut core = lock_core(&self.core);
    core.suspended = state.suspended.iter().map(WithdrawnInput::queued).collect();
    core.held = state.held.iter().map(WithdrawnInput::queued).collect();
    super::emit_action_update_locked(&mut core, &self.events);
    Ok(())
  }

  fn parked(&self, submission: eukhe_durable::types::SubmissionId, request: &str) {
    lock_core(&self.core)
      .prompt_admissions
      .parked(submission, request);
  }

  fn replayed(&self, request: &str, ticket: PromptTicket) -> Option<Self::Guard> {
    lock_core(&self.core)
      .prompt_admissions
      .replayed(request, ticket)
  }
}

#[cfg(test)]
mod first_prompt_tests {
  use super::*;
  use crate::durable_test_support::{created_worker_with, wait_busy};
  use eukhe_durable::harness::{AgentEvent, MessageChange};
  use eukhe_types::pi_ai::{TextContent, Usage};

  #[tokio::test]
  async fn only_the_leader_input_can_land_before_completion() -> anyhow::Result<()> {
    let (_dir, worker) = created_worker_with(
      "leader",
      json!(["prior answer", { "text": "later", "delayMs": 60000 }]),
      json!({ "rlmDepth": 1, "runtimeMetadata": {
        "kind": "subagent", "rlmChildId": "sub-0000c0de", "parentActiveSessionId": "main-live"
      }}),
    )
    .await;
    let old = worker
      .dispatch("prompt_and_wait", &json!({"message":"prior"}))
      .await;
    assert!(old.success, "{old:?}");
    let session = lock_core(&worker.core).session_id.clone();
    let prompt = worker
      .dispatch(
        "prompt",
        &json!({
          "message": "next", "admissionId": "supervisor-admission:leader",
          "customMessage": {"role":"custom", "customType":"task", "content":"next"},
          (Worker::FIRST_PROMPT): session
        }),
      )
      .await;
    assert!(prompt.success, "{prompt:?}");
    let probe = prompt.data.context("first-prompt probe")?;
    wait_busy(&worker, true).await;
    worker.ready_session()?.events_delivered().await;
    let apply = |event: AgentEvent| -> anyhow::Result<()> {
      let mut core = lock_core(&worker.core);
      let view = core.view.as_mut().context("live view")?;
      view.translator.translate(&event);
      Ok(())
    };
    let message: Message = serde_json::from_value(json!({
      "role":"assistant", "api":"faux", "provider":"faux", "model":"m",
      "usage": Usage::default(), "stopReason":"stop", "timestamp":5, "content":[]
    }))?;
    apply(AgentEvent::MessageStart { message })?;
    apply(AgentEvent::MessageUpdate {
      usage: Usage::default(),
      changes: vec![MessageChange::TextStart {
        content_index: 0,
        block: AssistantContentBlock::Text(TextContent::new("")),
      }],
    })?;
    let pending = Some(json!({ (Worker::FIRST_PROMPT):false, "busy":true }));
    assert_eq!(worker.dispatch("get_state", &probe).await.data, pending);
    apply(AgentEvent::MessageUpdate {
      usage: Usage::default(),
      changes: vec![MessageChange::TextDelta {
        content_index: 0,
        delta: "a".to_owned(),
      }],
    })?;
    let mut stale = probe.clone();
    stale[Worker::FIRST_PROMPT]["admission"] = Value::from(vec![0_u8; 32]);
    assert_eq!(worker.dispatch("get_state", &stale).await.data, pending);
    let landed = Some(json!({ (Worker::FIRST_PROMPT):true, "busy":true }));
    assert_eq!(worker.dispatch("get_state", &probe).await.data, landed);
    let entry = serde_json::from_value(json!({
      "kind": ASSISTANT_ENTRY.kind(), "id": 100, "conversationId": 1,
      "model": [{
        "role":"assistant", "api":"faux", "provider":"faux", "model":"m",
        "usage": Usage::default(), "stopReason":"stop", "timestamp":5,
        "content":[{"type":"text", "text":"a"}]
      }]
    }))?;
    apply(AgentEvent::MessageEnd {
      entry: Arc::new(entry),
    })?;
    assert_eq!(worker.dispatch("get_state", &probe).await.data, landed);
    apply(AgentEvent::RunStart {
      inputs: vec![SubmissionId::from_number(100)],
    })?;
    assert_eq!(worker.dispatch("get_state", &probe).await.data, pending);
    let submission: SubmissionId =
      serde::Deserialize::deserialize(&probe[Worker::FIRST_PROMPT]["submission"])?;
    apply(AgentEvent::RunStart {
      inputs: vec![submission],
    })?;
    lock_core(&worker.core).run_gate.clear_child_submission();
    assert_eq!(worker.dispatch("get_state", &probe).await.data, pending);
    let abort = worker.dispatch("abort", &json!({})).await;
    assert!(abort.success, "{abort:?}");
    Ok(())
  }
}
