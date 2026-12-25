use std::sync::Arc;

use eukhe_chord::context::Context;
use eukhe_core::durable::acceptance::acceptance_state;
use eukhe_core::durable::cvar_agent::{set_cvar, CvarLineScope};
use eukhe_core::durable::loop_mode::{
  hold_loop_for_compaction, loop_status, resume_loop_after_compaction,
};
use eukhe_core::durable::rlm::{refine_now, RefineRequest};
use eukhe_core::durable::EukheSession;
use eukhe_core::settings::cvar::{table, Decl};
use eukhe_core::settings::SettingsManager;
use eukhe_durable::harness::{Conversation, InboxItem, INBOX_DOC, LIVE_DOC};
use eukhe_types::daemon::{CompactionReason, SessionEvent};
use serde_json::{json, Value};

use super::budget_commands;
use super::error::RpcCommandError;
use super::model_commands;
use super::prompt_commands;
use super::protocol::{self, ResponseData};
use super::reads::{
  agent_model, content_preview, context_messages, conversation_state, is_busy, main_agent,
  rpc_context,
};
use super::session::{RpcEngineRequest, RpcSession};
use super::session_commands;
use super::undo_commands;
use super::LineWriter;
use crate::compaction::durable::{
  interrupt_turn, resumes_interrupted_turn, run_manual_compaction, submit_auto_continue,
  ManualCompactionError,
};
use crate::worker::durable_host::bridge::resubmit_queued;
use crate::worker::durable_host::meta::read_session_meta;

/// The shared handler state: the live session plus the command lanes.
pub struct RpcState {
  pub session: Arc<RpcSession>,
  pub writer: LineWriter,
  /// The model-selection commands' serialization lane (TS runs every
  /// command on one loop: `set_model`/`cycle_model` and the thinking
  /// switches serialize read-then-apply instead of racing).
  pub model_ops: tokio::sync::Mutex<()>,
  /// The context-rebuilding commands' serialization lane (`compact`,
  /// `refine`, and the prompt-admitted session commands).
  pub session_ops: tokio::sync::Mutex<()>,
}

/// A settings manager over the live session's project (TS builds every
/// session's `SettingsManager` over the session's own cwd): the settings
/// writes follow it, so after a `switch_session`/`fork` adopts another
/// project the persisted defaults land there, not under the CLI startup
/// directory. The session's settings source re-reads the files when they
/// change, so a write here is the live change too.
pub(crate) fn settings_for(session: &EukheSession) -> SettingsManager {
  let deps = session.deps();
  SettingsManager::create(&deps.cwd, &deps.agent_dir)
}

/// Dispatch one command to its handler and echo its id on either outcome.
pub async fn handle_command(state: &Arc<RpcState>, command: protocol::RpcCommand) -> Value {
  let protocol::RpcCommand {
    id,
    command: name,
    payload,
  } = command;
  let name = name.as_str();
  let outcome: Result<ResponseData, RpcCommandError> = match name {
    "prompt" => prompt_commands::prompt(state, &payload).await,
    "steer" | "follow_up" => prompt_commands::steer_or_follow_up(state, &payload, name).await,
    "abort" => state
      .session
      .abort()
      .await
      .map(|()| ResponseData::Absent)
      .map_err(RpcCommandError::from),
    "new_session" => new_session(state).await,
    "get_state" => get_state(state).await,
    "set_model" => model_commands::set_model(state, &payload).await,
    "cycle_model" => model_commands::cycle_model(state).await,
    "get_available_models" => model_commands::get_available_models(state).await,
    "set_thinking_level" => model_commands::set_thinking_level(state, &payload).await,
    "cycle_thinking_level" => model_commands::cycle_thinking_level(state).await,
    "set_steering_mode" | "set_follow_up_mode" => {
      model_commands::set_queue_mode(state, &payload, name).await
    }
    "compact" => compact(state, &payload).await,
    "refine" => refine(state, &payload).await,
    "set_auto_compaction" => set_enabled(state, &payload, name, &table::COMPACTION_ENABLED).await,
    "set_auto_retry" => set_enabled(state, &payload, name, &table::RETRY_ENABLED).await,
    "get_budget" => budget_commands::get_budget(state).await,
    "set_budget" => budget_commands::set_budget(state, &payload).await,
    "add_budget" => budget_commands::add_budget(state, &payload).await,
    "audit_budget" => budget_commands::audit_budget(state).await,
    "undo_turn" => undo_commands::undo_turn(state).await,
    "get_turn_diff" => undo_commands::get_turn_diff(state, &payload).await,
    "abort_retry" => Ok(ResponseData::Absent),
    other => session_commands::handle(state, other, &payload).await,
  };
  (outcome).map_or_else(
    |error| protocol::error(id.as_ref(), name, &error.to_string()),
    |data| protocol::success(id.as_ref(), name, data),
  )
}

/// `new_session` (TS `runtimeHost.newSession`): a fresh session over the
/// ACTIVE session's project. A `parentSession` is accepted for protocol
/// compatibility but has no durable record to land in (durable storage
/// carries no session header with a parent link).
async fn new_session(state: &Arc<RpcState>) -> Result<ResponseData, RpcCommandError> {
  let lease = state.session.replacement_lease().await;
  let cwd = state.session.session().await.deps().cwd.clone();
  let outcome = state
    .session
    .replace_locked(RpcEngineRequest::New { cwd: Some(cwd) })
    .await;
  drop(lease);
  outcome?;
  Ok(ResponseData::session_changed())
}

/// `get_state` (TS `RpcSessionState`) over the main conversation.
async fn get_state(state: &Arc<RpcState>) -> Result<ResponseData, RpcCommandError> {
  let handle = state.session.handle().await;
  let session = &handle.session;
  let harness = session.harness();
  let deps = session.deps();
  let cx = rpc_context();
  let main = session.main();
  let agent = main_agent(session, &cx).await?;
  let live = conversation_state(harness, &LIVE_DOC, main.id(), &cx).await?;
  let inbox = conversation_state(harness, &INBOX_DOC, main.id(), &cx).await?;
  let messages = context_messages(&main, &cx).await?;
  let meta = read_session_meta(harness, &cx).await?;
  let loop_mode = loop_status(harness, main.id(), &cx).await?;
  let acceptance = acceptance_state(harness, main.id(), &cx).await?;
  let settings = deps.settings.manager();

  let mut object = serde_json::Map::new();
  if let Some(model) = agent_model(session, &agent) {
    object.insert("model".to_string(), serde_json::to_value(model)?);
  }
  object.insert(
    "thinkingLevel".to_string(),
    json!(agent.thinking_level.as_str()),
  );
  let streaming = live.run.is_some();
  object.insert("isStreaming".to_string(), json!(streaming));
  object.insert(
    "isCompacting".to_string(),
    json!(live
      .compactions
      .as_ref()
      .is_some_and(|compactions| !compactions.is_empty())),
  );
  object.insert(
    "steeringMode".to_string(),
    json!(settings.get_steering_mode()),
  );
  object.insert(
    "followUpMode".to_string(),
    json!(settings.get_follow_up_mode()),
  );
  if let Some(dir) = &deps.storage_dir {
    object.insert("sessionFile".to_string(), json!(dir.display().to_string()));
  }
  object.insert("sessionId".to_string(), json!(deps.session_id));
  if let Some(name) = meta.name {
    object.insert("sessionName".to_string(), json!(name));
  }
  object.insert(
    "autoCompactionEnabled".to_string(),
    json!(settings.get_compaction_enabled()),
  );
  object.insert("messageCount".to_string(), json!(messages.len()));
  object.insert(
    "sessionActions".to_string(),
    session_actions_snapshot(&inbox.items, streaming),
  );
  object.insert("loop".to_string(), serde_json::to_value(loop_mode)?);
  object.insert("acceptance".to_string(), serde_json::to_value(acceptance)?);
  Ok(ResponseData::Present(Value::Object(object)))
}

/// The TS `SessionActionSnapshot` over the conversation's inbox: one
/// preview per queued input, the total, and the running turn as the
/// active action. Queued passive writes are not session actions.
fn session_actions_snapshot(items: &[InboxItem], streaming: bool) -> Value {
  let mut steering = Vec::new();
  let mut follow_ups = Vec::new();
  for item in items {
    match item {
      InboxItem::Steer { content, .. } => steering.push(content_preview(content)),
      InboxItem::FollowUp { content, .. } => follow_ups.push(content_preview(content)),
      InboxItem::Write { .. } => {}
    }
  }
  let mut snapshot = json!({
      "queuedCount": steering.len() + follow_ups.len(),
      "steering": steering,
      "followUps": follow_ups,
  });
  if streaming {
    snapshot["active"] = json!({ "kind": "turn", "phase": "running" });
  }
  snapshot
}

/// `compact`: interrupt the running turn, run a manual durable compaction
/// and answer with the TS `CompactionResult`; a skip answers the TS
/// `CompactionSkippedError` message with the compaction frames around it
/// (a compaction that ran publishes its own frames through the event
/// pump). The interrupted turn gets its queued inputs back and resumes
/// when the compaction compacted or was a no-op. A loop whose turn the
/// interrupt cuts is held across the compaction and takes its work up
/// again whatever the compaction did (the worker's `compact` alike).
async fn compact(state: &Arc<RpcState>, payload: &Value) -> Result<ResponseData, RpcCommandError> {
  let instructions = payload
    .get("customInstructions")
    .and_then(Value::as_str)
    .map(str::to_string);
  // The handle guard stays held through the compaction: a concurrent
  // whole-session replacement cannot close the session mid-compaction.
  let handle = state.session.handle().await;
  let session = &handle.session;
  let main = session.main();
  let cx = rpc_context();
  let _ops = state.session_ops.lock().await;
  // TS `session.compact` aborts the running turn before the snapshot:
  // the compaction summarizes a settled transcript.
  let (interrupted, held) = if matches!(is_busy(session.harness(), main.id(), &cx).await, Ok(false))
  {
    (None, false)
  } else {
    // The interrupt is the compaction's, not the user's: a loop
    // with a turn in flight is held, not paused.
    let held = hold_loop_for_compaction(session.harness(), &main, &cx).await?;
    match interrupt_turn(session.harness(), &main, &cx).await {
      Ok(queued) => (Some(queued), held),
      Err(error) => {
        // No compaction follows: the held loop is released here.
        resume_loop(session, &main, &cx).await;
        return Err(error.into());
      }
    }
  };
  let outcome = run_manual_compaction(
    session.harness(),
    session.deps(),
    &main,
    instructions.clone(),
    &cx,
  )
  .await;
  resume_loop(session, &main, &cx).await;
  // The queued inputs drive the resume; without them the auto-continue
  // prompt does, unless the held loop's turn resumes it.
  let resume = interrupted.is_some() && resumes_interrupted_turn(&outcome);
  let mut queued = interrupted.unwrap_or_default();
  if held {
    queued.retain(|input| {
      !matches!(
        input.origin,
        eukhe_types::input_origin::InputOrigin::Loop { .. }
      )
    });
  }
  let restored = !queued.is_empty();
  resubmit_queued(&main, queued, &cx).await?;
  if resume && !restored && !held {
    submit_auto_continue(&main, &cx).await?;
  }
  match outcome {
    Ok(result) => ResponseData::serialized(result),
    Err(skipped @ ManualCompactionError::Skipped(_)) => {
      state.session.outputs().write_events([
        SessionEvent::CompactionStart {
          reason: CompactionReason::Manual,
          custom_instructions: instructions.clone(),
        },
        SessionEvent::CompactionEnd {
          reason: CompactionReason::Manual,
          result: None,
          aborted: false,
          will_retry: false,
          error_message: None,
          error_severity: None,
          custom_instructions: instructions,
        },
      ]);
      Err(skipped.into())
    }
    Err(error) => Err(error.into()),
  }
}

/// After a manual compaction settled (or could not start): a loop held
/// for it takes its work up again. A failure is reported, not the
/// command's: the compaction's answer stands.
async fn resume_loop(session: &EukheSession, main: &Conversation, cx: &Context) {
  if let Err(error) = resume_loop_after_compaction(session.deps(), main, cx).await {
    eprintln!("eukhe-daemon: resuming the loop after the compaction failed: {error}");
  }
}

/// `refine` (TS `session.refine`): run the refinement on the main
/// conversation and answer with the `RefinementResult`.
async fn refine(state: &Arc<RpcState>, payload: &Value) -> Result<ResponseData, RpcCommandError> {
  let request = RefineRequest {
    global: payload
      .get("global")
      .and_then(Value::as_bool)
      .unwrap_or(false),
    instructions: payload
      .get("instructions")
      .and_then(Value::as_str)
      .map(str::to_string),
    rollback_id: payload
      .get("rollbackId")
      .and_then(Value::as_str)
      .map(str::to_string),
  };
  let handle = state.session.handle().await;
  let session = &handle.session;
  let _ops = state.session_ops.lock().await;
  let result = refine_now(session.deps(), &session.main(), request, &rpc_context())
    .await
    .map_err(|source| RpcCommandError::Refine { source })?;
  ResponseData::serialized(result)
}

/// `set_auto_compaction` and `set_auto_retry` toggle the session's own
/// `compaction.enabled` and `retry.enabled`, which their policies read.
async fn set_enabled(
  state: &Arc<RpcState>,
  payload: &Value,
  name: &str,
  decl: &Decl,
) -> Result<ResponseData, RpcCommandError> {
  let Some(enabled) = payload.get("enabled").and_then(Value::as_bool) else {
    return Err(::core::convert::Into::into(RpcCommandError::missing(
      name, "enabled",
    )));
  };
  set_session_cvar(state, decl, if enabled { "true" } else { "false" }).await
}

/// Set `decl` to `value` in the session's own cvar layer (committed with
/// its main conversation; never a settings.json write).
#[tracing::instrument(skip(state))]
pub(crate) async fn set_session_cvar(
  state: &Arc<RpcState>,
  decl: &Decl,
  value: &str,
) -> Result<ResponseData, RpcCommandError> {
  let session = state.session.session().await;
  set_cvar(
    &session,
    decl,
    value,
    CvarLineScope::Session,
    &rpc_context(),
  )
  .await?;
  Ok(ResponseData::Absent)
}

#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;
