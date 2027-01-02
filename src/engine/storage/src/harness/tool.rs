mod arguments;
mod invocation;
mod nested;
mod result;
#[cfg(test)]
pub(crate) mod tests;

use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use eukhe_ai::utils::validation::{validate_tool_arguments, ValidationError};
use eukhe_bend::rules::once::{Mode, Seen, Verdict};
use eukhe_bend::rules::owner::{self, Kind};
use eukhe_bend::rules::tool_call::{
  self as effect, AbortCause, Attempt, Begin, CallJournal, Enter, Intent, Recover, Replay, Stop,
};
use eukhe_chord::context::Context;
use eukhe_chord::delta::Draft;
use eukhe_chord::json::{from_json, to_json, JsonValue};
use eukhe_platform::kill_point::kill_point;
use eukhe_types::pi_ai::{
  AssistantContentBlock, JsonObject as PiJsonObject, JsonValue as PiJsonValue, Message,
  TextContent, ToolCall, UserContentBlock,
};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

pub use self::arguments::{
  repair_arguments, ArgAlias, ArgDialect, ArgumentError, RefusedArg, Repair, Repaired,
  ARGUMENT_REPAIRED,
};
use self::invocation::run;
pub(crate) use self::nested::nested_call_task;
use self::nested::{json_equal, nested_result, summary_of, NestedCalls, NESTED_CALLS_DOC};
pub use self::nested::{NestedResultState, NESTED_RESULT_DOC};
pub(crate) use self::result::tool_unavailable_message;
pub use self::result::{append_tool_result, harness_error, ToolResultMeta};
use self::result::{from_slot, ToolEnding};
use super::effects::{note_unknown, EffectKind, UnknownCause, UnknownEffect};
use super::live::{
  clear_progress, finish_slot, remove_nested_slots, tool_slot, SlotProgress, LIVE_DOC,
};
use super::types::{
  OutputRetain, ToolCallParent, ToolControl, ToolExecutionResult, ToolHookCall, ToolHooks,
  ToolProbe, ToolRegistration, ToolReplay,
};
use super::usage::{record_usage, UsageBucket};
use crate::entries::ASSISTANT_ENTRY;
use crate::session::{SessionError, SessionResult};
use crate::tasks::{
  define_task, Migrated, NextTaskState, RunningTask, Task, TaskDefinition, TaskRuntime,
};
use crate::types::{
  DocumentReaderExt, EntryId, TaskAbortReason, TaskId, TaskOutcome, TaskOutcomeError,
};

const INTERRUPTED_NEXT_STEP: &str =
  "Check the state it changes (files, processes, jobs) before you run it again.";

const NOTED_ARGUMENT_CHARS: usize = 120;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
  tag = "kind",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum ToolTaskInput {
  Model {
    assistant: EntryId,
    call_id: String,
  },
  Nested {
    parent: TaskId,
    parent_call_id: String,
    key: String,
    call: ToolCall,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    progress: Option<bool>,
  },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "camelCase")]
pub enum ToolTaskCheckpoint {
  Call,
  Execute {
    arguments: PiJsonObject,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    repairs: Vec<Repair>,
    replay: ToolReplay,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    probe: Option<JsonValue>,
  },
}

/// Result of a tool task. A model-issued call's result is its transcript
/// entry; a nested call's result is in its caller's [`NESTED_RESULT_DOC`],
/// so the receipt stays small and the result retires with the caller. A
/// version 1 task that was already holding its outcome as `completing` when
/// the Harness upgraded finishes with a version 1 result, `{ entryId,
/// control? }` without `kind`, which reads as a model-issued call's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
  tag = "kind",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum ToolTaskResult {
  Model {
    entry_id: EntryId,
    #[serde(skip_serializing_if = "Option::is_none")]
    control: Option<ToolControl>,
  },
  Nested,
}

/// The wire shape of every [`ToolTaskResult`] version.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ToolTaskResultWire {
  #[serde(default)]
  kind: Option<String>,
  #[serde(default)]
  entry_id: Option<EntryId>,
  #[serde(default)]
  control: Option<ToolControl>,
}

impl<'de> Deserialize<'de> for ToolTaskResult {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    let wire = ToolTaskResultWire::deserialize(deserializer)?;
    let kind = wire.kind.as_deref();
    if kind == Some("nested") {
      return Ok(Self::Nested);
    }
    if let Some(other) = kind.filter(|kind| *kind != "model") {
      return Err(D::Error::unknown_variant(other, &["model", "nested"]));
    }
    // Version 1 results have no kind; they are model-issued calls'.
    Ok(Self::Model {
      entry_id: wire
        .entry_id
        .ok_or_else(|| D::Error::missing_field("entryId"))?,
      control: wire.control,
    })
  }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ToolTaskInputV1 {
  assistant: EntryId,
  call_id: String,
}

pub type ToolTask = Task<ToolTaskInput, ToolTaskCheckpoint, ToolTaskResult, ToolHooks>;

type Runtime = TaskRuntime<ToolTaskInput, ToolTaskCheckpoint, ToolTaskResult, ToolHooks>;
type Running = RunningTask<ToolTaskInput, ToolTaskCheckpoint, ToolTaskResult>;

pub static TOOL_TASK: LazyLock<ToolTask> = LazyLock::new(|| {
  define_task(
    TaskDefinition::new(
      "pi.tool",
      2,
      |_input: &ToolTaskInput| Ok(ToolTaskCheckpoint::Call),
      abort,
    )
    .migrate(|input, checkpoint, _version| {
      let ToolTaskInputV1 { assistant, call_id } = from_json(input)?;
      Ok(Migrated {
        input: ToolTaskInput::Model { assistant, call_id },
        checkpoint: from_json(checkpoint)?,
      })
    })
    .phase("call", call)
    .phase("execute", execute),
  )
});

async fn call(task: Running, runtime: Runtime, cx: Context) -> SessionResult<()> {
  let input = task.input;
  let (call, tool) = resolve_call(&runtime, &input, &cx).await?;
  let (mut call, tool) = match effect::enter(call, offered(tool)) {
    Enter::Run { call, tool } => (call, tool),
    Enter::Unavailable(call) => {
      let agent = runtime.agent(&cx).await?;
      let offered = agent.tools_for(&input);
      let error = harness_error(
        "tool_unavailable",
        &tool_unavailable_message(&call.name, offered.iter().map(|tool| tool.name.as_str())),
      );
      return complete(&runtime, &input, &call, error, &cx).await;
    }
    Enter::Missing => return Err(missing(&input)),
  };
  let checked = repair_arguments(
    &call.name,
    &tool.parameters,
    &tool.dialect,
    call.arguments.clone(),
  )
  .map_err(|source| ToolArgumentError::Repair { source })
  .and_then(|repaired| {
    let args = prepare(&tool, repaired.arguments)?;
    Ok((validate(&tool, &mut call.call, args)?, repaired.repairs))
  });
  let (args, repairs) = match checked {
    Ok(checked) => checked,
    Err(error) => return complete(&runtime, &input, &call, invalid(&error), &cx).await,
  };
  let (args, block) = before_tool(&runtime, &mut call, args, &cx).await?;
  if let Some(block) = block {
    let blocked = harness_error("blocked", &format!("Tool call blocked: {block}"));
    return complete(&runtime, &input, &call, blocked, &cx).await;
  }
  let args = match validate(&tool, &mut call.call, args) {
    Ok(args) => args,
    Err(error) => return complete(&runtime, &input, &call, invalid(&error), &cx).await,
  };
  let intent = ToolTaskCheckpoint::Execute {
    arguments: args.clone(),
    repairs: repairs.clone(),
    replay: tool.replay_of(),
    probe: None,
  };
  let changed = if let ToolTaskInput::Nested { call, .. } = &input {
    (!json_equal(
      &PiJsonValue::Object(call.arguments.clone()),
      &PiJsonValue::Object(args.clone()),
    ))
    .then(|| to_json(&args))
    .transpose()?
  } else {
    None
  };
  let journal = begin_call(&runtime, Attempt::First, changed, |_| Some(intent), &cx).await?;
  kill_point(effect_of(&tool).name(), "intended");
  run(&runtime, &input, &call, &tool, args, repairs, journal, &cx).await
}

async fn begin_call(
  runtime: &Runtime,
  attempt: Attempt,
  changed: Option<JsonValue>,
  checkpoint: impl FnOnce(ToolTaskCheckpoint) -> Option<ToolTaskCheckpoint> + Send + 'static,
  cx: &Context,
) -> SessionResult<CallJournal> {
  let conversation_id = runtime.conversation_id();
  let task_id = runtime.task_id().erase();
  let (journal, begin) = CallJournal::open(attempt);
  runtime
    .commit(
      move |tx, current| async move {
        let live = tx.doc(&LIVE_DOC, conversation_id).await?;
        if let Some(slot) = tool_slot(&live, task_id)? {
          if let Begin::Start = begin {
            slot.set("status", "running")?;
            if let Some(arguments) = changed {
              slot.set("arguments", arguments)?;
            }
          } else {
            clear_progress(&slot)?;
          }
        }
        Ok(checkpoint(current.checkpoint).map(|checkpoint| NextTaskState::Running { checkpoint }))
      },
      cx,
    )
    .await?;
  Ok(journal)
}

async fn execute(task: Running, runtime: Runtime, cx: Context) -> SessionResult<()> {
  let ToolTaskCheckpoint::Execute {
    arguments,
    repairs,
    replay,
    probe: record,
  } = task.checkpoint
  else {
    return Err(SessionError::error(
      "Tool task execute phase without intent",
    ));
  };
  let input = task.input;
  let (call, tool) = resolve_call(&runtime, &input, &cx).await?;
  let tool = offered(tool);
  let probe = tool
    .as_ref()
    .and_then(|(tool, _)| tool.probe.clone())
    .or_else(|| {
      call
        .as_ref()
        .and_then(|call| installed_probe(&runtime, &call.call.name))
    });
  let stored = policy(replay);
  let recovery = match (call, tool, probe) {
    (Some(call), offered, Some(probe)) => {
      let current = offered.as_ref().map(|(_, now)| *now);
      let verdict = probed(
        &probe,
        record,
        Mode::Resume,
        stored == Replay::Safe,
        current == Some(Replay::Safe),
        probe_kind(&call.call.name),
      )
      .await;
      if verdict == Verdict::Launch {
        match offered {
          Some((tool, _)) => Recover::Rerun { call, tool },
          None => Recover::Interrupted { call, tool: None },
        }
      } else if verdict == Verdict::Adopt {
        return adopted(&runtime, &input, &call, &cx).await;
      } else if verdict == Verdict::Interrupt {
        Recover::Interrupted {
          call,
          tool: offered.map(|(tool, _)| tool),
        }
      } else {
        return Err(inconsistent_verdict());
      }
    }
    (call, offered, _unprobed) => effect::recover(call, stored, offered),
  };
  let (call, tool) = match recovery {
    Recover::Rerun { call, tool } => (call, tool),
    Recover::Interrupted { call, tool } => {
      return interrupt(&runtime, &input, &call, tool.as_deref(), &cx).await
    }
    Recover::Missing => return Err(missing(&input)),
  };
  let journal = begin_call(&runtime, Attempt::Rerun, /*changed*/ None, Some, &cx).await?;
  run(
    &runtime, &input, &call, &tool, arguments, repairs, journal, &cx,
  )
  .await
}

async fn abort(task: Running, runtime: Runtime, cx: Context) -> SessionResult<()> {
  let (call, tool) = resolve_call(&runtime, &task.input, &cx).await?;
  let retain = retain_of(tool.as_deref());
  // Abandoned after a restart (`TaskOptions.abandon_on_restart`): say whether the call may have run.
  let cause = if let Some(TaskAbortReason::Restart) = task.abort_reason {
    AbortCause::Restart
  } else {
    AbortCause::Requested
  };
  let (intent, record) = match task.checkpoint {
    ToolTaskCheckpoint::Call => (Intent::Unrecorded, None),
    ToolTaskCheckpoint::Execute { probe, .. } => (Intent::Recorded, probe),
  };
  let (call, code, message, noted) = match effect::stop(call, cause, intent) {
    Stop::Aborted(call) => {
      let message = format!("Tool {} was aborted", call.name);
      (call, "aborted", message, None)
    }
    Stop::Interrupted(call) => {
      // A stopped run launches nothing, whatever the policy.
      let probe = tool
        .as_ref()
        .and_then(|tool| tool.probe.clone())
        .or_else(|| installed_probe(&runtime, &call.call.name));
      let verdict = if let Some(probe) = probe.as_ref() {
        probed(
          probe,
          record,
          Mode::Stop,
          false,
          false,
          probe_kind(&call.call.name),
        )
        .await
      } else {
        Verdict::Interrupt
      };
      if verdict == Verdict::Adopt {
        return adopted(&runtime, &task.input, &call, &cx).await;
      } else if verdict == Verdict::Abandon {
        let message = format!(
          "Tool {} did not run: a restart ended its caller before its change landed",
          call.name
        );
        (call, "abandoned", message, None)
      } else if verdict == Verdict::Interrupt {
        let message = format!(
          "Tool {} was interrupted by a restart and may have partially run. {INTERRUPTED_NEXT_STEP}",
          call.name
        );
        let noted = unknown(&runtime, &call, tool.as_deref(), UnknownCause::RunStopped)?;
        (call, "interrupted", message, Some(noted))
      } else {
        return Err(inconsistent_verdict());
      }
    }
    Stop::Abandoned(call) => {
      let message = format!(
        "Tool {} was not started: its caller ended with a restart",
        call.name
      );
      (call, "abandoned", message, None)
    }
    Stop::Missing => return Err(missing(&task.input)),
  };
  settle(
    &runtime,
    &task.input,
    &call,
    ToolEnding::Aborted,
    move |slot| from_slot(slot, retain, code, &message),
    noted,
    &cx,
    None,
  )
  .await
}

async fn probed(
  probe: &ToolProbe,
  record: Option<JsonValue>,
  mode: Mode,
  stored_safe: bool,
  current_safe: bool,
  kind: Kind,
) -> Verdict {
  let seen = if let Some(record) = record {
    (probe.look)(record).await
  } else {
    Seen::Dark
  };
  owner::restart(
    kind,
    mode,
    owner::RestartFacts {
      stored_safe: owner::Flag::of(stored_safe),
      current_safe: owner::Flag::of(current_safe),
      seen,
    },
  )
  .unwrap_or(Verdict::Interrupt)
}

fn probe_kind(name: &str) -> Kind {
  match name {
    "edit" => Kind::Edit,
    "bash" => Kind::Git,
    _ => Kind::Write,
  }
}

fn inconsistent_verdict() -> SessionError {
  SessionError::error(
    "A started tool call is adopted, run again, interrupted or not started at a restart",
  )
}

fn landed(call: &ToolCall) -> ToolExecutionResult {
  let text = format!(
    "Tool {} was cut by a restart after its change landed: what it changes shows the \
         change made. Its own result was lost; read what it changed for the details.",
    call.name
  );
  ToolExecutionResult {
    output: Some(vec![UserContentBlock::Text(TextContent::new(text))]),
    ..ToolExecutionResult::default()
  }
}

async fn adopted(
  runtime: &Runtime,
  input: &ToolTaskInput,
  call: &ToolHookCall,
  cx: &Context,
) -> SessionResult<()> {
  complete(runtime, input, call, landed(call), cx).await
}

async fn interrupt(
  runtime: &Runtime,
  input: &ToolTaskInput,
  call: &ToolHookCall,
  tool: Option<&ToolRegistration>,
  cx: &Context,
) -> SessionResult<()> {
  let retain = retain_of(tool);
  let message = format!(
    "Tool {} was interrupted and may have partially run. {INTERRUPTED_NEXT_STEP}",
    call.name
  );
  let ending = ToolEnding::Failed {
    message: message.clone(),
  };
  let cause = tool.map_or(UnknownCause::ToolGone, |_| UnknownCause::NotRepeatSafe);
  let noted = unknown(runtime, call, tool, cause)?;
  settle(
    runtime,
    input,
    call,
    ending,
    move |slot| from_slot(slot, retain, "interrupted", &message),
    Some(noted),
    cx,
    None,
  )
  .await
}

fn unknown(
  runtime: &Runtime,
  call: &ToolHookCall,
  tool: Option<&ToolRegistration>,
  cause: UnknownCause,
) -> SessionResult<UnknownEffect> {
  let kind = tool.map_or(EffectKind::Tool, effect_of);
  let mut values = call.arguments.values();
  let shown = if let (Some(PiJsonValue::String(text)), None) = (values.next(), values.next()) {
    text.clone()
  } else {
    PiJsonValue::Object(call.arguments.clone()).to_string()
  };
  let what = shown.char_indices().nth(NOTED_ARGUMENT_CHARS).map_or_else(
    || format!("{}: {shown}", call.name),
    |(cut, _)| format!("{}: {}…", call.name, &shown[..cut]),
  );
  Ok(UnknownEffect {
    id: format!("{}:{}", kind.name(), call.id),
    kind,
    what,
    at: runtime.now()?,
    cause: Some(cause),
    settled_run: None,
    resolution: None,
  })
}

fn effect_of(tool: &ToolRegistration) -> EffectKind {
  tool
    .probe
    .as_ref()
    .map_or(EffectKind::Tool, |probe| probe.effect)
}

fn policy(replay: ToolReplay) -> Replay {
  if replay == ToolReplay::Safe {
    Replay::Safe
  } else {
    Replay::Unsafe
  }
}

fn offered(tool: Option<Arc<ToolRegistration>>) -> Option<(Arc<ToolRegistration>, Replay)> {
  tool.map(|tool| {
    let replay = policy(tool.replay_of());
    (tool, replay)
  })
}

fn installed_probe(runtime: &Runtime, name: &str) -> Option<ToolProbe> {
  runtime
    .registry()
    .tools()
    .into_iter()
    .find(|installed| installed.tool.name == name)
    .and_then(|installed| installed.tool.probe.clone())
}

fn missing(input: &ToolTaskInput) -> SessionError {
  match input {
    ToolTaskInput::Model { assistant, call_id } => {
      SessionError::error(format!("Entry {assistant} has no tool call {call_id}"))
    }
    ToolTaskInput::Nested {
      parent_call_id,
      key,
      ..
    } => SessionError::error(format!(
      "Nested call {key} of tool call {parent_call_id} has no call"
    )),
  }
}

fn retain_of(tool: Option<&ToolRegistration>) -> OutputRetain {
  tool
    .and_then(|tool| tool.truncation.limits())
    .map_or(OutputRetain::Head, |limits| limits.retain)
}

async fn resolve_call(
  runtime: &Runtime,
  input: &ToolTaskInput,
  cx: &Context,
) -> SessionResult<(Option<ToolHookCall>, Option<Arc<ToolRegistration>>)> {
  let call = match input {
    ToolTaskInput::Nested {
      parent,
      parent_call_id,
      call,
      ..
    } => Some(ToolHookCall {
      call: call.clone(),
      parent: Some(ToolCallParent {
        task_id: *parent,
        call_id: parent_call_id.clone(),
      }),
    }),
    ToolTaskInput::Model { assistant, call_id } => {
      let entry = runtime
        .typed_entry(&ASSISTANT_ENTRY, *assistant, cx)
        .await?;
      entry.and_then(|entry| {
        let Message::Assistant(message) = entry.into_entry().model?.into_iter().next()? else {
          return None;
        };
        message.content.into_iter().find_map(|content| {
          let AssistantContentBlock::ToolCall(call) = content else {
            return None;
          };
          (call.id == *call_id).then_some(ToolHookCall { call, parent: None })
        })
      })
    }
  };
  let Some(call) = call else {
    return Ok((None, None));
  };
  let agent = runtime.agent(cx).await?;
  let tool = agent
    .tools_for(input)
    .iter()
    .find(|tool| tool.name == call.name)
    .cloned();
  Ok((Some(call), tool))
}

#[derive(Debug, thiserror::Error)]
enum ToolArgumentError {
  #[error("{source}")]
  Repair {
    #[source]
    source: ArgumentError,
  },
  #[error("{source}")]
  Prepare {
    #[source]
    source: SessionError,
  },
  #[error("{source}")]
  Validation {
    #[source]
    source: ValidationError,
  },
  #[error("Tool arguments must be an object, got {value}")]
  NotAnObject { value: PiJsonValue },
}

fn into_arguments(value: PiJsonValue) -> Result<PiJsonObject, ToolArgumentError> {
  match value {
    PiJsonValue::Object(args) => Ok(args),
    value => Err(ToolArgumentError::NotAnObject { value }),
  }
}

fn prepare(tool: &ToolRegistration, args: PiJsonObject) -> Result<PiJsonObject, ToolArgumentError> {
  let Some(prepare_arguments) = &tool.prepare_arguments else {
    return Ok(args);
  };
  let value = prepare_arguments(PiJsonValue::Object(args))
    .map_err(|source| ToolArgumentError::Prepare { source })?;
  into_arguments(value)
}

fn validate(
  tool: &ToolRegistration,
  call: &mut ToolCall,
  args: PiJsonObject,
) -> Result<PiJsonObject, ToolArgumentError> {
  let original = std::mem::replace(&mut call.arguments, args);
  let validated = validate_tool_arguments(&tool.tool(), call);
  call.arguments = original;
  into_arguments(validated.map_err(|source| ToolArgumentError::Validation { source })?)
}

fn invalid(error: &ToolArgumentError) -> ToolExecutionResult {
  harness_error("invalid_arguments", &error.to_string())
}

async fn complete(
  runtime: &Runtime,
  input: &ToolTaskInput,
  call: &ToolHookCall,
  result: ToolExecutionResult,
  cx: &Context,
) -> SessionResult<()> {
  settle(
    runtime,
    input,
    call,
    ToolEnding::Completed,
    |_| result,
    None,
    cx,
    None,
  )
  .await
}

async fn before_tool(
  runtime: &Runtime,
  call: &mut ToolHookCall,
  args: PiJsonObject,
  cx: &Context,
) -> SessionResult<(PiJsonObject, Option<String>)> {
  let original = std::mem::replace(&mut call.call.arguments, args);
  let state = Mutex::new((call, None::<String>));
  let hook_api = runtime.hook_api();
  let signal = runtime.signal();
  let dispatched = runtime
    .hooks()
    .each(
      |hooks: &ToolHooks| hooks.before_tool.clone(),
      |hook| {
        let state = &state;
        let hook_api = &hook_api;
        let signal = &signal;
        async move {
          let pending = {
            let current = state.lock().unwrap_or_else(PoisonError::into_inner);
            if current.1.is_some() {
              return Ok(());
            }
            hook(current.0, hook_api, cx)
          };
          let decision = pending.await;
          let mut current = state.lock().unwrap_or_else(PoisonError::into_inner);
          match decision {
            Ok(Some(decision)) => {
              if let Some(block) = decision.block {
                current.1 = Some(block);
              } else if let Some(arguments) = decision.arguments {
                current.0.call.arguments = arguments;
              }
            }
            Ok(None) => {}
            Err(error) if signal.aborted() => return Err(error),
            Err(error) => current.1 = Some(error.to_string()),
          }
          Ok(())
        }
      },
    )
    .await;
  let (call, block) = state.into_inner().unwrap_or_else(PoisonError::into_inner);
  let args = std::mem::replace(&mut call.call.arguments, original);
  dispatched?;
  Ok((args, block))
}

fn finish_call_slot(
  slot: Option<&Draft>,
  field: &str,
  value: impl FnOnce() -> SessionResult<JsonValue>,
) -> SessionResult<()> {
  let Some(slot) = slot else {
    return Ok(());
  };
  finish_slot(slot)?;
  slot.set(field, value()?)?;
  Ok(())
}

#[expect(
  clippy::too_many_arguments,
  reason = "the call, how it ended, its result, its ledger note, and its timing"
)]
async fn settle<B>(
  runtime: &Runtime,
  input: &ToolTaskInput,
  call: &ToolHookCall,
  ending: ToolEnding,
  build: B,
  noted: Option<UnknownEffect>,
  cx: &Context,
  duration_ms: Option<u64>,
) -> SessionResult<()>
where
  B: FnOnce(Option<&SlotProgress>) -> ToolExecutionResult + Send + 'static,
{
  let conversation_id = runtime.conversation_id();
  let task_id = runtime.task_id().erase();
  // Abort every nested call this call owns, lowest id first.
  // A crash in between leaves the call in `execute`: a safe rerun reattaches to the calls, an interruption ends here.
  let index = if let Some(index) = runtime.snapshot(&NESTED_CALLS_DOC, task_id, cx).await? {
    from_json::<NestedCalls>(&JsonValue::Object(index))?
  } else {
    NestedCalls::default()
  };
  let mut nested_ids: Vec<TaskId> = index.calls.into_values().collect();
  nested_ids.sort_unstable();
  futures::future::try_join_all(nested_ids.iter().map(|id| runtime.abort_owned(*id, cx))).await?;
  let input = input.clone();
  let call = call.clone();
  let clock = runtime.clone();
  let board = runtime.backend().live_progress().clone();
  let published = board.read(task_id);
  runtime
    .commit(
      move |tx, _current| async move {
        let live = tx.doc(&LIVE_DOC, conversation_id).await?;
        let slot = tool_slot(&live, task_id)?;
        let progress = if let Some(published) = published {
          Some(published)
        } else {
          slot
            .as_ref()
            .map(|slot| -> SessionResult<SlotProgress> {
              Ok(from_json::<SlotProgress>(&slot.value()?)?)
            })
            .transpose()?
        };
        let result = build(progress.as_ref());
        if let Some(effect) = &noted {
          note_unknown(&tx, conversation_id, effect).await?;
        }
        let settled = match &input {
          ToolTaskInput::Nested { parent, key, .. } => {
            let nested = nested_result(task_id, &result, duration_ms);
            if let Some(usage) = &nested.usage {
              record_usage(&tx, conversation_id, UsageBucket::Tools, &call.name, usage).await?;
            }
            let index = tx.doc(&NESTED_CALLS_DOC, *parent).await?;
            let listed = from_json::<NestedCalls>(&index.value()?)?
              .calls
              .get(key)
              .copied();
            if listed != Some(task_id) {
              return Err(SessionError::error(format!(
                "Nested call {} is not in its caller's index",
                call.id
              )));
            }
            let stored = NestedResultState { result: nested };
            tx.doc_member(&NESTED_RESULT_DOC, (*parent, &task_id.to_string()), &stored)
              .await?;
            finish_call_slot(slot.as_ref(), "summary", || {
              let output = result.output.as_deref().unwrap_or_default();
              Ok(to_json(&summary_of(&stored.result, output))?)
            })?;
            ToolTaskResult::Nested
          }
          ToolTaskInput::Model { .. } => {
            let meta = ToolResultMeta {
              timestamp: clock.now()?,
              duration_ms,
            };
            let entry = append_tool_result(&tx, conversation_id, &call, &result, meta).await?;
            finish_call_slot(slot.as_ref(), "entry", || Ok(to_json(&entry.id)?))?;
            let control = match ending {
              ToolEnding::Completed => result.control,
              ToolEnding::Aborted | ToolEnding::Failed { .. } => None,
            };
            ToolTaskResult::Model {
              entry_id: entry.id,
              control,
            }
          }
        };
        if !nested_ids.is_empty() {
          remove_nested_slots(&live, task_id)?;
        }
        Ok(Some(NextTaskState::Terminal {
          outcome: outcome_of(ending, settled),
        }))
      },
      cx,
    )
    .await
    .inspect(|()| board.remove(task_id))
}

fn outcome_of(ending: ToolEnding, settled: ToolTaskResult) -> TaskOutcome<ToolTaskResult> {
  match ending {
    ToolEnding::Aborted => TaskOutcome::Aborted {
      reason: None,
      result: Some(settled),
    },
    ToolEnding::Failed { message } => TaskOutcome::Failed {
      error: TaskOutcomeError {
        message,
        detail: None,
      },
      result: Some(settled),
    },
    ToolEnding::Completed => TaskOutcome::Completed { result: settled },
  }
}
