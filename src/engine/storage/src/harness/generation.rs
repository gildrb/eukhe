mod classify;
mod decide;
mod deferred;
mod entry;
mod force;
mod leak;
mod note;
mod repeat;
mod resend;
mod round;
mod stop;
mod stream;
#[cfg(test)]
mod tests;
mod visibility;

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use eukhe_ai::api::simple_options::build_base_options;
use eukhe_ai::capabilities::CapabilityOptions;
use eukhe_ai::models::ModelsCapabilityOptions;
use eukhe_ai::types::{
  DeferredCancelOptions, DeferredFetchOptions, DeferredRequest, DeferredWindow,
  ProviderRequestOptions, SimpleStreamOptions,
};
use eukhe_ai::utils::context_tokens::{message_tokens, model_tokenizer};
use eukhe_ai::utils::transcript::get_current_tools;
use eukhe_bend::rules::infer_force::{self, Offer};
use eukhe_bend::rules::infer_threshold::Over;
use eukhe_bend::rules::overflow;
use eukhe_bend::rules::request_owner::{Action, Mode};
use eukhe_chord::context::{create_context_key, Context, ContextKey};
use eukhe_chord::delta::Draft;
use eukhe_chord::json::{to_json, JsonValue};
use eukhe_platform::kill_point::kill_point;
use eukhe_types::pi_ai::{
  DeferredHandle, KnownApi, Message, Model, ModelThinkingLevel, ProviderHeaders, StopReason,
  ToolChoice, TranscriptContext, UserContent, UserMessage,
};
use serde::{Deserialize, Serialize};
use tokio::sync::OnceCell;

use self::classify::classify;
use self::decide::{
  after_compaction, before_request, Compacted, Compaction, Counts, Limits, Prepared, Rounds,
  MAX_NOTES,
};
use self::deferred::idle_after_stall;
use self::force::{soft_prompt, Forcing};
use self::note::{NoteCause, RetryNote};
use self::round::{
  finish_tool_round, queue_modes, read_calls, retry_with_feedback, start_next_call,
};
use self::stream::{request_context, stream_response, Monitors};
use crate::entries::SYSTEM_ENTRY;
use crate::harness::compaction::{last_turn_tokens, measured_context, plan, select_cut};
use crate::harness::effects::note_unknown;
use crate::harness::inbox::{
  apply_boundary, has_queued_reset, has_queued_summary, prepare_boundary, Boundary, BoundaryAt,
  INBOX_DOC,
};
use crate::harness::live::run::{convert_partial, create_compaction, timestamp, CompactionInput};
use crate::harness::live::{end_run, run_task_id, LiveGeneration, LIVE_DOC};
use crate::harness::prompt::{
  next_system_entries, plan_system_entries, replay_sections, system_cache_breakpoint, SystemDraft,
};
use crate::harness::provider::ensure_provider_session_id;
use crate::harness::tool::{append_tool_result, harness_error, ToolResultMeta};
use crate::harness::types::{
  CompactionReason, CompactionResult, ContextOptions, ContextView, ConversationStreamOptions,
  GenerationHooks, ModelRef, PromptInput, RequestMessages, Settings, ThresholdTokens,
};
use crate::session::{SessionError, SessionResult, Tx};
use crate::tasks::{define_task, NextTaskState, RunningTask, Task, TaskDefinition, TaskRuntime};
use crate::types::{
  EntryDraft, EntryId, EntryQuery, JoinPolicy, SubmissionSettlement, TaskAbortReason, TaskId,
  TaskOutcome, TaskOutcomeError,
};

pub use self::force::ForcedToolError;
pub use self::resend::IDEMPOTENCY_KEY_HEADER;
pub use self::visibility::Replies;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenerationInput {
  #[serde(default, skip_serializing_if = "Rounds::is_first")]
  pub(crate) rounds: Rounds,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  feedback: Option<EntryId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RequestRebase {
  Waiting {
    child: TaskId<CompactionResult>,
    overflow: String,
    suffix: Arc<[Message]>,
  },
  Ready(Arc<[Message]>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "camelCase")]
pub enum GenerationCheckpoint {
  #[serde(rename_all = "camelCase")]
  Prepare {
    attempt: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    compacted: Option<TaskId<CompactionResult>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    overflow: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    threshold: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    forced: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<RetryNote>,
    #[serde(default, skip_serializing_if = "is_zero")]
    streams: u32,
  },
  #[serde(rename_all = "camelCase")]
  Request {
    attempt: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    compacted: Option<TaskId<CompactionResult>>,
    model: ModelRef,
    thinking_level: ModelThinkingLevel,
    stream_options: ConversationStreamOptions,
    cutoff: EntryId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    replies: Option<Replies>,
    #[serde(default, skip_serializing_if = "is_zero")]
    forced: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<RetryNote>,
    #[serde(default, skip_serializing_if = "is_zero")]
    streams: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    sends: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rebase: Option<RequestRebase>,
  },
  #[serde(rename_all = "camelCase")]
  Retry {
    attempt: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    compacted: Option<TaskId<CompactionResult>>,
    until: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    forced: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<RetryNote>,
    #[serde(default, skip_serializing_if = "is_zero")]
    streams: u32,
  },
  #[serde(rename_all = "camelCase")]
  Poll {
    attempt: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    compacted: Option<TaskId<CompactionResult>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    replies: Option<Replies>,
    model: ModelRef,
    cutoff: EntryId,
    handle: DeferredHandle,
    poll_at: f64,
    sent_at: f64,
    deadline: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    failures: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    forced: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    force: Option<Forcing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<RetryNote>,
    #[serde(default, skip_serializing_if = "is_zero")]
    streams: u32,
  },
  #[serde(rename_all = "camelCase")]
  Tools {
    assistant: EntryId,
    tools: Vec<TaskId>,
    pending: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    warning: Option<Box<EntryDraft>>,
  },
}

#[expect(
  clippy::trivially_copy_pass_by_ref,
  reason = "serde `skip_serializing_if` passes the field by reference"
)]
fn is_zero(count: &u32) -> bool {
  *count == 0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerationResult {
  pub entry_id: EntryId,
}

pub type GenerationTask =
  Task<GenerationInput, GenerationCheckpoint, GenerationResult, GenerationHooks>;

pub(crate) type Runtime =
  TaskRuntime<GenerationInput, GenerationCheckpoint, GenerationResult, GenerationHooks>;
type Current = RunningTask<GenerationInput, GenerationCheckpoint, GenerationResult>;
pub(crate) type Next = NextTaskState<GenerationCheckpoint, GenerationResult>;

struct RequestHistory {
  runtime: Runtime,
  cutoff: EntryId,
  view: OnceCell<Arc<ContextView>>,
}

impl RequestHistory {
  fn new(runtime: &Runtime, cutoff: EntryId) -> Arc<Self> {
    Arc::new(Self {
      runtime: runtime.clone(),
      cutoff,
      view: OnceCell::new(),
    })
  }

  async fn view(&self, cx: &Context) -> SessionResult<&Arc<ContextView>> {
    self
      .view
      .get_or_try_init(|| async {
        let options = ContextOptions {
          at: Some(self.cutoff),
        };
        self
          .runtime
          .context(self.runtime.conversation_id(), cx, options)
          .await
          .map(Arc::new)
      })
      .await
  }

  async fn offered_tools(&self, cx: &Context) -> SessionResult<HashSet<String>> {
    Ok(
      get_current_tools(&self.view(cx).await?.messages)
        .into_iter()
        .map(|tool| tool.name)
        .collect(),
    )
  }
}

static MONITOR_HISTORY: LazyLock<ContextKey<Arc<RequestHistory>>> =
  LazyLock::new(|| create_context_key("pi.generation.monitorHistory"));

/// # Errors
pub async fn monitor_context(cx: &Context) -> SessionResult<Option<Arc<ContextView>>> {
  let Some(history) = cx.value(&MONITOR_HISTORY) else {
    return Ok(None);
  };
  Ok(Some(Arc::clone(history.view(cx).await?)))
}

pub(crate) struct Request {
  attempt: u64,
  compacted: Option<TaskId<CompactionResult>>,
  model: ModelRef,
  history: Arc<RequestHistory>,
  replies: Option<Replies>,
  sent_at: f64,
  deadline: f64,
  poll: Option<Polled>,
  forced: u32,
  force: Option<Forcing>,
  note: Option<RetryNote>,
  streams: u32,
}

struct Polled {
  at: f64,
  handle: DeferredHandle,
  failures: u32,
}

#[must_use]
pub fn turns_model(stop_reason: StopReason) -> bool {
  matches!(
    stop_reason,
    StopReason::Stop | StopReason::Length | StopReason::ToolUse
  )
}

pub static GENERATION_TASK: LazyLock<GenerationTask> = LazyLock::new(|| {
  define_task(
    TaskDefinition::new(
      "pi.generation",
      1,
      |_input: &GenerationInput| {
        Ok(GenerationCheckpoint::Prepare {
          attempt: 1,
          compacted: None,
          overflow: None,
          threshold: false,
          forced: 0,
          note: None,
          streams: 0,
        })
      },
      abort,
    )
    .phase("prepare", prepare)
    .phase("request", request)
    .phase("retry", retry)
    .phase("poll", poll)
    .phase("tools", tools),
  )
});

fn phase_mismatch(expected: &str) -> SessionError {
  SessionError::type_error(format!(
    "pi.generation checkpoint is not in phase {expected}"
  ))
}

fn live_generation(attempt: u64) -> LiveGeneration {
  LiveGeneration {
    attempt,
    message: None,
    retry: None,
    deferred: None,
  }
}

fn resolve_model(runtime: &Runtime, reference: &ModelRef) -> Option<Model> {
  runtime
    .models()
    .get_model(&reference.provider, &reference.model_id)
}

enum HookFlow {
  Continue,
  Ended,
}

async fn finish_hooks(
  runtime: &Runtime,
  hooked: SessionResult<()>,
  stage: &str,
  cx: &Context,
) -> SessionResult<HookFlow> {
  let Err(error) = hooked else {
    return Ok(HookFlow::Continue);
  };
  if cx.aborted() {
    return Err(error);
  }
  fail_model_error(runtime, format!("A {stage} hook failed: {error}"), cx).await?;
  Ok(HookFlow::Ended)
}

#[expect(
  clippy::too_many_lines,
  reason = "one TS phase, kept whole to read against it"
)]
async fn prepare(task: Current, runtime: Runtime, cx: Context) -> SessionResult<()> {
  let GenerationCheckpoint::Prepare {
    attempt,
    compacted,
    overflow,
    threshold: blocked,
    forced,
    note,
    streams,
  } = task.checkpoint
  else {
    return Err(phase_mismatch("prepare"));
  };
  let conversation_id = runtime.conversation_id();
  let place = AtomicBool::new(false);
  let visible = AtomicBool::new(false);
  let foreground = !task.background && task.owner.is_none();
  let api = runtime.hook_api();
  let hooked = runtime
    .hooks()
    .each_required(
      |hooks: &GenerationHooks| {
        let prepare = hooks.before_prepare.as_ref();
        let replies = hooks.visible_replies.as_ref().filter(|_| foreground);
        (prepare.is_some() || replies.is_some()).then(|| (prepare.cloned(), replies.cloned()))
      },
      |(prepare, replies)| {
        let (place, visible, api, cx) = (&place, &visible, &api, &cx);
        async move {
          if let Some(hook) = prepare {
            if hook(api, cx).await?.is_some() {
              place.store(true, Ordering::Relaxed);
            }
          }
          if let Some(hook) = replies {
            if hook(api, cx).await? {
              visible.store(true, Ordering::Relaxed);
            }
          }
          Ok(())
        }
      },
    )
    .await;
  if let HookFlow::Ended = finish_hooks(&runtime, hooked, "prepare", &cx).await? {
    return Ok(());
  }
  let visible = visible.into_inner();
  if place.into_inner() {
    let modes = queue_modes(&runtime);
    let now = timestamp(runtime.now()?)?;
    let task_id = runtime.task_id().erase();
    runtime
      .commit(
        move |tx, _current| async move {
          let mut boundary = prepare_boundary(&tx, conversation_id, modes).await?;
          let reset = has_queued_reset(boundary.items()?.value()?.as_array().unwrap_or_default());
          if reset {
            return Ok(None);
          }
          let outcome = apply_boundary(&tx, &mut boundary, BoundaryAt::PostTools, now).await?;
          let live = tx.doc(&LIVE_DOC, conversation_id).await?;
          outcome.join_run(&live, task_id)?;
          Ok(None)
        },
        &cx,
      )
      .await?;
  }
  let agent = runtime.agent(&cx).await?;
  let settings = runtime.settings();
  let reference = agent.model.clone();
  let resolved = reference
    .as_ref()
    .and_then(|reference| resolve_model(&runtime, reference));
  let (Some(model), Some(resolved)) = (reference.clone(), resolved) else {
    return fail_no_model(&runtime, reference.as_ref(), &cx).await;
  };
  let thinking_level = note
    .as_ref()
    .and_then(RetryNote::lowered)
    .unwrap_or(agent.thinking_level);
  // The compaction this preparation waited for, if it resumes after one.
  let waited = compacted.and_then(|child| {
    overflow
      .is_some()
      .then_some((child, Compaction::Overflow))
      .or_else(|| blocked.then_some((child, Compaction::Threshold)))
  });
  if let Some((child, compaction)) = waited {
    let outcomes = runtime.outcomes::<CompactionResult>(&[child], &cx).await?;
    let (ended, failure) = compaction_end(outcomes.first());
    if after_compaction(compaction, ended).is_err() {
      let text = overflow
        .or(failure)
        .unwrap_or_else(|| "Compaction found nothing to compact".to_owned());
      return fail_model_error(&runtime, text, &cx).await;
    }
  }
  let view = runtime
    .context(conversation_id, &cx, ContextOptions::default())
    .await?;
  let shown = replay_sections(&view.messages);
  let report_runtime = runtime.clone();
  let report = move |error: SessionError| report_runtime.report(error);
  let env = runtime.env(&cx).await.or_else(|error| {
    if cx.aborted() {
      Err(error)
    } else {
      report(error)?;
      Ok(None)
    }
  })?;
  let tokenizer = model_tokenizer(&resolved);
  let input = PromptInput {
    conversation_id,
    agent: Arc::clone(&agent),
    tokenizer: Arc::clone(&tokenizer),
    env,
    shown,
    read: Arc::new(runtime.clone()),
  };
  let now = timestamp(runtime.now()?)?;
  let entries = next_system_entries(&input, &view, &report, now, &cx).await?;
  let at = Counts {
    attempt,
    notes: note.as_ref().map_or(0, |note| note.spent),
    streams,
    waited: 0,
    compacted: compacted.is_some(),
  };
  let policy = &settings.compaction;
  let threshold = if at.compacted || !policy.enabled || resolved.context_window == 0 {
    Over::Under
  } else {
    let first = task.input.rounds.is_first();
    let instructions: Vec<_> = request_instructions(
      note.as_ref().filter(|_| !visible || !first),
      settings.max_tool_rounds.get(),
      task.input.rounds.count,
      None,
      None,
    )
    .map(|text| {
      Message::User(UserMessage {
        content: UserContent::Text(text),
        timestamp: now,
      })
    })
    .collect();
    let extra = planned_messages(&entries).chain(&instructions);
    let counted = match policy.token_count {
      ThresholdTokens::Local => None,
      ThresholdTokens::Provider => {
        provider_tokens(&runtime, &resolved, &settings.stream, &view, extra.clone()).await
      }
    };
    // Only the first request reads the previous turn's threshold. Later
    // requests guard the window without rewriting the active turn.
    let active = Some((conversation_id, &resolved));
    let (tokens, last) = counted.map_or_else(
      || {
        let (tokens, last) = measured_context(&view, extra.clone(), &tokenizer, active);
        (tokens, if first { last } else { 0 })
      },
      |tokens| {
        (
          tokens,
          if first {
            last_turn_tokens(&view, active)
          } else {
            0
          },
        )
      },
    );
    let options = settings.stream.simple_stream_options();
    let headroom = output_headroom(&resolved, &options, || {
      view
        .messages
        .iter()
        .map(AsRef::as_ref)
        .chain(extra)
        .cloned()
        .collect()
    });
    plan(
      &view,
      policy,
      resolved.context_window,
      tokens.saturating_add(headroom),
      last,
      &tokenizer,
    )
    .over
  };
  let prepared = before_request(at, threshold);
  let compaction = runtime.registry().builtins().compaction.clone();
  let task_id = runtime.task_id().erase();
  let Prepared::Request { background } = prepared else {
    return runtime
      .commit(
        move |tx, _current| async move {
          let child = create_compaction(
            &tx,
            &compaction,
            conversation_id,
            CompactionInput {
              reason: CompactionReason::Threshold,
              instructions: None,
            },
            Some(task_id),
          )
          .await?;
          let checkpoint = GenerationCheckpoint::Prepare {
            attempt,
            compacted: Some(child),
            overflow: None,
            threshold: true,
            forced,
            note,
            streams,
          };
          Ok(Some(Next::Waiting {
            checkpoint,
            on: vec![child.erase()],
            policy: JoinPolicy::AllSettled,
          }))
        },
        &cx,
      )
      .await;
  };
  let user = if visible && task.input.rounds.is_first() {
    visibility::latest_user(&view)?
  } else {
    None
  };
  let stream_options = settings.stream;
  runtime
    .commit(
      move |tx, _current| async move {
        let mut cutoff = tx
          .scan_entries(EntryQuery::new(conversation_id), 1, None)
          .await?
          .items
          .first()
          .map(|entry| entry.id);
        let replies = if visible {
          let live = tx.doc(&LIVE_DOC, conversation_id).await?;
          if run_task_id(&live)? == Some(task_id) {
            Replies::for_request(&live.child("run")?, &tx, user).await?
          } else {
            None
          }
        } else {
          None
        };
        for entry in entries {
          cutoff = Some(
            tx.append_typed_entry(&SYSTEM_ENTRY, conversation_id, entry)
              .await?
              .id,
          );
        }
        let Some(cutoff) = cutoff else {
          return Err(SessionError::error(format!(
            "Conversation {conversation_id} has no entries to send"
          )));
        };
        if background
          && tx
            .doc(&LIVE_DOC, conversation_id)
            .await?
            .get("compactions")?
            .is_none()
          && !has_queued_summary(
            tx.doc(&INBOX_DOC, conversation_id)
              .await?
              .child("items")?
              .value()?
              .as_array()
              .unwrap_or_default(),
          )
        {
          create_compaction(
            &tx,
            &compaction,
            conversation_id,
            CompactionInput {
              reason: CompactionReason::Threshold,
              instructions: None,
            },
            None,
          )
          .await?;
        }
        Ok(Some(Next::Running {
          checkpoint: GenerationCheckpoint::Request {
            attempt,
            compacted,
            model,
            thinking_level,
            stream_options,
            cutoff,
            replies,
            forced,
            note,
            streams,
            sends: 0,
            key: None,
            rebase: None,
          },
        }))
      },
      &cx,
    )
    .await
}

async fn compact_request(
  runtime: &Runtime,
  overflow: String,
  suffix: Arc<[Message]>,
  force: Option<Forcing>,
  cx: &Context,
) -> SessionResult<()> {
  let conversation_id = runtime.conversation_id();
  let compaction = runtime.registry().builtins().compaction.clone();
  let task_id = runtime.task_id().erase();
  runtime
    .commit(
      move |tx, mut current| async move {
        let GenerationCheckpoint::Request {
          stream_options,
          sends,
          rebase,
          ..
        } = &mut current.checkpoint
        else {
          return Err(phase_mismatch("request"));
        };
        tx.doc(&LIVE_DOC, conversation_id)
          .await?
          .delete("generation")?;
        let child = create_compaction(
          &tx,
          &compaction,
          conversation_id,
          CompactionInput {
            reason: CompactionReason::Overflow,
            instructions: None,
          },
          Some(task_id),
        )
        .await?;
        stream_options.force_tool = force.map(|force| force.forced);
        *sends = 0;
        *rebase = Some(RequestRebase::Waiting {
          child,
          overflow,
          suffix,
        });
        Ok(Some(Next::Waiting {
          checkpoint: current.checkpoint,
          on: vec![child.erase()],
          policy: JoinPolicy::AllSettled,
        }))
      },
      cx,
    )
    .await
}

async fn rebase_request(
  runtime: &Runtime,
  original: EntryId,
  child: TaskId<CompactionResult>,
  overflow: String,
  suffix: Arc<[Message]>,
  cx: &Context,
) -> SessionResult<()> {
  let outcomes = runtime.outcomes(&[child], cx).await?;
  runtime
    .signal()
    .throw_if_aborted()
    .map_err(SessionError::Aborted)?;
  let (ended, _) = compaction_end(outcomes.first());
  if after_compaction(Compaction::Overflow, ended).is_err() {
    return fail_model_error(runtime, overflow, cx).await;
  }
  let Some(TaskOutcome::Completed {
    result: CompactionResult {
      entry_id: Some(head),
      ..
    },
  }) = outcomes.first()
  else {
    return Err(SessionError::error("Compaction returned no entry"));
  };
  let head = *head;
  let conversation_id = runtime.conversation_id();
  let before = runtime
    .context(conversation_id, cx, ContextOptions { at: Some(original) })
    .await?;
  let after = runtime
    .context(conversation_id, cx, ContextOptions { at: Some(head) })
    .await?;
  let entries = plan_system_entries(
    &after,
    &replay_sections(&before.messages),
    &get_current_tools(&before.messages),
    timestamp(runtime.now()?)?,
  );
  runtime
    .commit(
      move |tx, mut current| async move {
        let GenerationCheckpoint::Request {
          cutoff,
          compacted,
          rebase,
          ..
        } = &mut current.checkpoint
        else {
          return Err(phase_mismatch("request"));
        };
        *cutoff = head;
        for entry in entries {
          *cutoff = tx
            .append_typed_entry(&SYSTEM_ENTRY, conversation_id, entry)
            .await?
            .id;
        }
        *compacted = Some(child);
        *rebase = Some(RequestRebase::Ready(suffix));
        Ok(Some(Next::Running {
          checkpoint: current.checkpoint,
        }))
      },
      cx,
    )
    .await
}

#[expect(
  clippy::too_many_lines,
  reason = "one TS phase, kept whole to read against it"
)]
async fn request(task: Current, runtime: Runtime, cx: Context) -> SessionResult<()> {
  let GenerationCheckpoint::Request {
    attempt,
    compacted,
    model: reference,
    thinking_level,
    stream_options,
    cutoff,
    replies,
    forced,
    note,
    streams,
    sends,
    key,
    rebase,
  } = task.checkpoint
  else {
    return Err(phase_mismatch("request"));
  };
  if let Some(RequestRebase::Waiting {
    child,
    overflow,
    suffix,
  }) = rebase
  {
    return rebase_request(&runtime, cutoff, child, overflow, suffix, &cx).await;
  }
  if sends == 0 {
    kill_point("request", "intended");
  }
  let dedups = runtime
    .models()
    .get_provider(&reference.provider)
    .is_some_and(|provider| provider.dedups_requests);
  let resends = runtime.settings().request_resends;
  match resend::decide(
    sends,
    dedups,
    resends,
    attempt,
    runtime.settings().retry.max_retries,
    Mode::Resume,
  )? {
    Action::Go => {}
    Action::Retry { cut, next } => {
      let target = format!("{}/{}", reference.provider, reference.model_id);
      let next = GenerationCheckpoint::Prepare {
        attempt: next,
        compacted,
        overflow: None,
        threshold: false,
        forced,
        note: None,
        streams,
      };
      return resend::go_on_interrupted(&runtime, attempt, &target, key.as_deref(), cut, next, &cx)
        .await;
    }
    Action::End { cut } => {
      let target = format!("{}/{}", reference.provider, reference.model_id);
      return resend::fail_interrupted(&runtime, attempt, &target, key.as_deref(), cut, &cx).await;
    }
    Action::Silent => {
      return Err(SessionError::error(
        "A resumable provider request owner returned a stop action",
      ));
    }
  }
  let history = RequestHistory::new(&runtime, cutoff);
  let provider_session = ensure_provider_session_id(&runtime, &cx).await?;
  let key =
    key.unwrap_or_else(|| resend::key(&provider_session, runtime.task_id().erase(), attempt));
  let started = GenerationCheckpoint::Request {
    attempt,
    compacted,
    model: reference.clone(),
    thinking_level,
    stream_options: stream_options.clone(),
    cutoff,
    replies,
    forced,
    note: note.clone(),
    streams,
    sends: sends.saturating_add(1),
    key: Some(key.clone()),
    rebase: rebase.clone(),
  };
  let conversation_id = runtime.conversation_id();
  runtime
    .commit(
      move |tx, _current| async move {
        let live = tx.doc(&LIVE_DOC, conversation_id).await?;
        convert_partial(&tx, &live, conversation_id).await?;
        live.set("generation", to_json(&live_generation(attempt))?)?;
        Ok(Some(Next::Running {
          checkpoint: started,
        }))
      },
      &cx,
    )
    .await?;
  kill_point("request", "started");
  let Some(model) = resolve_model(&runtime, &reference) else {
    return fail_no_model(&runtime, Some(&reference), &cx).await;
  };
  let view = history.view(&cx).await?;
  let mut options = stream_options.simple_stream_options();
  let (mut messages, force_tool): (Vec<Message>, _) =
    if let Some(RequestRebase::Ready(suffix)) = rebase {
      let messages = view
        .messages
        .iter()
        .map(AsRef::as_ref)
        .chain(suffix.iter())
        .cloned()
        .collect();
      (messages, stream_options.force_tool)
    } else {
      let shaped = Mutex::new(RequestMessages {
        messages: view.messages.clone(),
        force_tool: stream_options.force_tool.clone(),
      });
      let api = runtime.hook_api();
      let hooked = runtime
        .hooks()
        .each_required(
          |hooks: &GenerationHooks| hooks.before_request.clone(),
          |hook| {
            let current = shaped
              .lock()
              .unwrap_or_else(PoisonError::into_inner)
              .clone();
            let pending = hook(&current, &api, &cx);
            let shaped = &shaped;
            async move {
              if let Some(replaced) = pending.await? {
                *shaped.lock().unwrap_or_else(PoisonError::into_inner) = replaced;
              }
              Ok(())
            }
          },
        )
        .await;
      if let HookFlow::Ended = finish_hooks(&runtime, hooked, "request", &cx).await? {
        return Ok(());
      }
      let RequestMessages {
        messages,
        force_tool,
      } = shaped.into_inner().unwrap_or_else(PoisonError::into_inner);
      (
        messages.into_iter().map(Arc::unwrap_or_clone).collect(),
        force_tool,
      )
    };
  let shaped_len = messages.len();
  options.stream.request.signal = Some(runtime.signal());
  options
    .stream
    .request
    .headers
    .get_or_insert_with(ProviderHeaders::new)
    .insert(resend::IDEMPOTENCY_KEY_HEADER.to_owned(), Some(key));
  if !dedups {
    options.stream.request.max_retries = Some(0);
  }
  options.stream.session_id = Some(provider_session);
  options.reasoning = thinking_level.reasoning();
  options.disable_reasoning = matches!(thinking_level, ModelThinkingLevel::Off);
  options.stream.system_cache_breakpoint =
    system_cache_breakpoint(&runtime.agent(&cx).await?.sections, &messages);
  let force = force_tool.map(|option| Forcing::of(option, &model, options.reasoning));
  let max = runtime.settings().max_tool_rounds.get();
  let done = task.input.rounds.count;
  let replies = match replies {
    Some(Replies::Checkpoint) if force.is_some() || done >= max - 1 => Some(Replies::Steered),
    other => other,
  };
  let checkpoint = replies == Some(Replies::Checkpoint);
  for text in request_instructions(note.as_ref(), max, done, replies, force.as_ref()) {
    messages.push(Message::User(UserMessage {
      content: UserContent::Text(text),
      timestamp: timestamp(runtime.now()?)?,
    }));
  }
  if checkpoint {
    options.tool_choice = Some(ToolChoice::None);
  } else if let Some(force) = force.as_ref().filter(|force| {
    infer_force::flag(
      forced,
      Offer {
        native: force.escalation.native,
        free: force.escalation.free,
      },
    )
  }) {
    options.tool_choice = Some(ToolChoice::Tool(force.forced.tool.clone()));
  }
  if let Some(RetryNote {
    cause: NoteCause::Stalled { idle_ms },
    ..
  }) = &note
  {
    options.stream.request.stream_idle_timeout_ms = Some(ms_f64(idle_after_stall(*idle_ms)));
  }
  let overflow = request_overflow(&runtime, &model, view, &messages, &options);
  runtime
    .signal()
    .throw_if_aborted()
    .map_err(SessionError::Aborted)?;
  if let Some(overflow) = overflow {
    let at = Counts {
      attempt,
      notes: note.as_ref().map_or(0, |note| note.spent),
      streams,
      waited: 0,
      compacted: compacted.is_some(),
    };
    let settings = runtime.settings();
    let cut = settings.compaction.enabled
      && sends == 0
      && messages[..shaped_len]
        .iter()
        .take(view.messages.len())
        .eq(view.messages.iter().map(AsRef::as_ref))
      && select_cut(
        view,
        &settings.compaction,
        model.context_window,
        &model_tokenizer(&model),
      )
      .is_some_and(|cut| {
        view.contributions[..cut]
          .iter()
          .flat_map(|messages| messages.iter())
          .any(|message| matches!(message.as_ref(), Message::Assistant(_)))
      });
    if decide::after_reply(
      at,
      decide::Reply::<()>::Overflow { cut },
      false,
      &limits(&settings, 0),
    ) != decide::Step::Compact
    {
      return fail_model_error(&runtime, overflow, &cx).await;
    }
    let suffix = messages.drain(view.messages.len()..shaped_len).collect();
    return compact_request(&runtime, overflow, suffix, force, &cx).await;
  }
  let mut monitors = Monitors::open(&history, task.input, &cx).await?;
  runtime
    .signal()
    .throw_if_aborted()
    .map_err(SessionError::Aborted)?;
  let window = if let Some(DeferredRequest::Window(Some(window))) = stream_options.deferred {
    window
  } else {
    DeferredWindow::Hours24
  };
  let window_ms = if window == DeferredWindow::Minutes15 {
    15.0 * 60_000.0
  } else if window == DeferredWindow::Hours1 {
    60.0 * 60_000.0
  } else {
    24.0 * 60.0 * 60_000.0
  };
  let sent_at = runtime.now()?;
  let (message, interruption) = stream_response(
    &runtime,
    &model,
    messages,
    options,
    attempt,
    &mut monitors,
    &cx,
  )
  .await?;
  if let Some(feedback) = interruption {
    return retry_with_feedback(&runtime, feedback, &cx).await;
  }
  let request = Request {
    attempt,
    compacted,
    model: reference,
    history,
    replies,
    sent_at,
    deadline: sent_at + window_ms,
    poll: None,
    forced,
    force,
    note,
    streams,
  };
  classify(&runtime, request, message, monitors, &cx).await?;
  kill_point("request", "finished");
  Ok(())
}

async fn retry(task: Current, runtime: Runtime, cx: Context) -> SessionResult<()> {
  let GenerationCheckpoint::Retry {
    attempt,
    compacted,
    until,
    forced,
    note,
    streams,
  } = task.checkpoint
  else {
    return Err(phase_mismatch("retry"));
  };
  runtime.sleep(until, &cx).await?;
  let conversation_id = runtime.conversation_id();
  runtime
    .commit(
      move |tx, _current| async move {
        let live = tx.doc(&LIVE_DOC, conversation_id).await?;
        live.set("generation", to_json(&live_generation(attempt + 1))?)?;
        Ok(Some(Next::Running {
          checkpoint: GenerationCheckpoint::Prepare {
            attempt: attempt + 1,
            compacted,
            overflow: None,
            threshold: false,
            forced,
            note,
            streams,
          },
        }))
      },
      &cx,
    )
    .await
}

async fn poll(task: Current, runtime: Runtime, cx: Context) -> SessionResult<()> {
  let GenerationCheckpoint::Poll {
    attempt,
    compacted,
    model: reference,
    cutoff,
    replies,
    handle,
    poll_at,
    sent_at,
    deadline,
    failures,
    forced,
    force,
    note,
    streams,
  } = task.checkpoint
  else {
    return Err(phase_mismatch("poll"));
  };
  let Some(model) = resolve_model(&runtime, &reference) else {
    return fail_no_model(&runtime, Some(&reference), &cx).await;
  };
  runtime.sleep(poll_at, &cx).await?;
  let options = DeferredFetchOptions {
    request: ProviderRequestOptions {
      signal: Some(runtime.signal()),
      stream_idle_timeout_ms: runtime.settings().stream.stream_idle_timeout_ms,
      ..ProviderRequestOptions::default()
    },
    ..DeferredFetchOptions::default()
  };
  let message = runtime
    .models()
    .fetch_deferred(&model, &handle, options.into())
    .await;
  let request = Request {
    attempt,
    compacted,
    model: reference,
    history: RequestHistory::new(&runtime, cutoff),
    replies,
    sent_at,
    deadline,
    poll: Some(Polled {
      at: poll_at,
      handle,
      failures,
    }),
    forced,
    force,
    note,
    streams,
  };
  let monitors = if turns_model(message.stop_reason) {
    Monitors::open(&request.history, task.input, &cx).await?
  } else {
    Monitors::default()
  };
  classify(&runtime, request, message, monitors, &cx).await
}

async fn cancel_job(
  runtime: &Runtime,
  reference: &ModelRef,
  handle: &DeferredHandle,
) -> SessionResult<()> {
  let Some(model) = resolve_model(runtime, reference) else {
    return Ok(());
  };
  let options = DeferredCancelOptions {
    signal: Some(runtime.signal()),
    ..DeferredCancelOptions::default()
  };
  if let Err(error) = runtime
    .models()
    .cancel_deferred(&model, handle, options.into())
    .await
  {
    runtime.report(SessionError::other(error))?;
  }
  Ok(())
}

async fn tools(task: Current, runtime: Runtime, cx: Context) -> SessionResult<()> {
  let GenerationCheckpoint::Tools {
    assistant,
    tools,
    pending,
    warning,
  } = task.checkpoint
  else {
    return Err(phase_mismatch("tools"));
  };
  let mut pending = pending.into_iter();
  let Some(next) = pending.next() else {
    return finish_tool_round(&runtime, assistant, tools, task.input.rounds, warning, &cx).await;
  };
  start_next_call(
    &runtime,
    assistant,
    tools,
    next,
    pending.collect(),
    warning,
    &cx,
  )
  .await
}

async fn abort(task: Current, runtime: Runtime, cx: Context) -> SessionResult<()> {
  let checkpoint = task.checkpoint;
  let (unstarted, cut) = match &checkpoint {
    GenerationCheckpoint::Poll { model, handle, .. } => {
      cancel_job(&runtime, model, handle).await?;
      (Vec::new(), None)
    }
    GenerationCheckpoint::Tools {
      assistant, pending, ..
    } => (read_calls(&runtime, *assistant, pending, &cx).await?, None),
    GenerationCheckpoint::Request {
      attempt,
      sends,
      model,
      key,
      ..
    } if task.abort_reason == Some(TaskAbortReason::Restart) => (
      Vec::new(),
      resend::cut_by_stop(
        &runtime,
        *attempt,
        &format!("{}/{}", model.provider, model.model_id),
        key.as_deref(),
        *sends,
      )?,
    ),
    GenerationCheckpoint::Prepare { .. }
    | GenerationCheckpoint::Request { .. }
    | GenerationCheckpoint::Retry { .. } => (Vec::new(), None),
  };
  let conversation_id = runtime.conversation_id();
  let commit_runtime = runtime.clone();
  runtime
    .commit(
      move |tx, _current| async move {
        let runtime = commit_runtime;
        let live = tx.doc(&LIVE_DOC, conversation_id).await?;
        convert_partial(&tx, &live, conversation_id).await?;
        if let Some(effect) = &cut {
          note_unknown(&tx, conversation_id, effect).await?;
        }
        for call in &unstarted {
          let result = harness_error("aborted", &format!("Tool {} was aborted", call.name));
          let meta = ToolResultMeta {
            timestamp: runtime.now()?,
            duration_ms: None,
          };
          append_tool_result(&tx, conversation_id, call, &result, meta).await?;
        }
        end_run(
          &tx,
          &live,
          runtime.task_id().erase(),
          &SubmissionSettlement::Unanswered {
            reason: "aborted".to_owned(),
            detail: None,
          },
        )?;
        Ok(Some(Next::Terminal {
          outcome: TaskOutcome::Aborted {
            reason: None,
            result: None,
          },
        }))
      },
      &cx,
    )
    .await
}

fn compaction_end(outcome: Option<&TaskOutcome<CompactionResult>>) -> (Compacted, Option<String>) {
  match outcome {
    Some(TaskOutcome::Completed { result }) if result.entry_id.is_some() => {
      (Compacted::Entry, None)
    }
    None | Some(TaskOutcome::Completed { .. }) => (Compacted::Nothing, None),
    Some(TaskOutcome::Failed { error, .. } | TaskOutcome::Faulted { error }) => (
      Compacted::Failed,
      Some(format!("Compaction failed: {}", error.message)),
    ),
    Some(TaskOutcome::Orphaned { reason }) => (
      Compacted::Failed,
      Some(format!("Compaction failed: {reason}")),
    ),
    Some(TaskOutcome::Aborted { .. }) => {
      (Compacted::Failed, Some("Compaction was aborted".to_owned()))
    }
  }
}

fn request_instructions(
  note: Option<&RetryNote>,
  max: u32,
  done: u32,
  replies: Option<Replies>,
  force: Option<&Forcing>,
) -> impl Iterator<Item = String> {
  note
    .filter(|_| replies != Some(Replies::Checkpoint))
    .map(RetryNote::text)
    .into_iter()
    .chain(stop::rounds_note(max, done))
    .chain(replies.and_then(Replies::instruction).map(str::to_owned))
    .chain(force.map(|force| soft_prompt(&force.forced.tool)))
}

fn output_headroom(
  model: &Model,
  options: &SimpleStreamOptions,
  messages: impl FnOnce() -> Vec<Message>,
) -> u64 {
  if KnownApi::parse(model.api.as_str()).is_none() {
    return options.stream.max_tokens.unwrap_or_default();
  }
  let transcript = TranscriptContext::from_normalized_messages(messages());
  build_base_options(model, &transcript, Some(options), None)
    .max_tokens
    .unwrap_or_default()
}

fn request_overflow(
  runtime: &Runtime,
  model: &Model,
  view: &ContextView,
  messages: &[Message],
  options: &SimpleStreamOptions,
) -> Option<String> {
  let window = model.context_window;
  if window == 0 {
    return None;
  }
  let tokenizer = model_tokenizer(model);
  let active = Some((runtime.conversation_id(), model));
  let (measured, _) = measured_context(view, std::iter::empty(), &tokenizer, active);
  let common = view
    .messages
    .iter()
    .zip(messages)
    .take_while(|(old, new)| old.as_ref() == *new)
    .count();
  let local = |message: &Message| message_tokens(&tokenizer, message);
  let prefix = messages[..common]
    .iter()
    .map(local)
    .fold(0, u64::saturating_add);
  let replaced = view.messages[common..]
    .iter()
    .map(|message| local(message))
    .fold(0, u64::saturating_add);
  let base = prefix.max(measured.saturating_sub(replaced));
  let input = messages[common..]
    .iter()
    .map(local)
    .fold(base, u64::saturating_add);
  let output = output_headroom(model, options, || messages.to_vec());
  let projected = overflow::Reply {
    stop: overflow::Stop::Stop,
    message: "",
    provider: model.provider.as_str(),
    window,
    input: input.saturating_add(output),
    cache_read: 0,
    output: 0,
  };
  overflow::is_overflow(&projected).then(|| format!(
    "Request exceeds the context window of {window} tokens for {}/{} ({input} input, {output} output)", model.provider, model.id
  ))
}

fn planned_messages(planned: &[SystemDraft]) -> impl Iterator<Item = &Message> + Clone {
  planned
    .iter()
    .flat_map(|entry| entry.model.iter().flatten())
}

#[tracing::instrument(skip_all, fields(provider = %model.provider, model = %model.id))]
async fn provider_tokens<'a>(
  runtime: &Runtime,
  model: &Model,
  stream: &ConversationStreamOptions,
  view: &'a ContextView,
  extra: impl Iterator<Item = &'a Message>,
) -> Option<u64> {
  let messages = view
    .messages
    .iter()
    .map(AsRef::as_ref)
    .chain(extra)
    .cloned()
    .collect();
  let messages = if runtime.settings().privacy_anonymize_remote
    && !eukhe_ai::privacy::is_local(&model.base_url)
  {
    eukhe_ai::privacy::Scrubber::new(
      &runtime.settings().privacy_terms,
      eukhe_ai::privacy::TokenMap::default(),
    )
    .scrub_messages(messages)
  } else {
    messages
  };
  let mut request = stream.simple_stream_options().stream.request;
  request.signal = Some(runtime.signal());
  let options = ModelsCapabilityOptions::from(CapabilityOptions { request });
  (runtime
    .models()
    .count_tokens(model, request_context(messages), options)
    .await)
    .map_or_else(
      |error| {
        tracing::warn!(
            provider = %model.provider,
            model = %model.id,
            %error,
            "provider token count failed; the compaction threshold uses the local count"
        );
        None
      },
      |count| Some(count.input_tokens),
    )
}

#[derive(Serialize)]
struct FailureDetail<'a> {
  reason: &'a str,
}

fn failed(message: String, reason: &str) -> SessionResult<Next> {
  Ok(Next::Terminal {
    outcome: TaskOutcome::Failed {
      error: TaskOutcomeError {
        message,
        detail: Some(to_json(&FailureDetail { reason })?),
      },
      result: None,
    },
  })
}

async fn fail_run(
  runtime: &Runtime,
  message: String,
  reason: &'static str,
  detail: impl FnOnce(&str) -> SessionResult<Option<JsonValue>> + Send + 'static,
  cx: &Context,
) -> SessionResult<()> {
  let conversation_id = runtime.conversation_id();
  let commit_runtime = runtime.clone();
  runtime
    .commit(
      move |tx, _current| async move {
        let runtime = commit_runtime;
        let boundary = prepare_boundary(&tx, conversation_id, queue_modes(&runtime)).await?;
        let live = tx.doc(&LIVE_DOC, conversation_id).await?;
        let settlement = SubmissionSettlement::Unanswered {
          reason: reason.to_owned(),
          detail: detail(&message)?,
        };
        end_failed_run(&tx, &runtime, &live, boundary, &settlement).await?;
        failed(message, reason).map(Some)
      },
      cx,
    )
    .await
}

async fn fail_model_error(runtime: &Runtime, text: String, cx: &Context) -> SessionResult<()> {
  fail_run(
    runtime,
    text,
    "model_error",
    |text| Ok(Some(to_json(text)?)),
    cx,
  )
  .await
}

async fn fail_no_model(
  runtime: &Runtime,
  reference: Option<&ModelRef>,
  cx: &Context,
) -> SessionResult<()> {
  let message = reference.map_or_else(
    || "No model is configured".to_owned(),
    |reference| {
      format!(
        "Model {}/{} is not available",
        reference.provider, reference.model_id
      )
    },
  );
  fail_run(runtime, message, "no_model", |_| Ok(None), cx).await
}

async fn end_failed_run(
  tx: &Tx,
  runtime: &Runtime,
  live: &Draft,
  mut boundary: Boundary,
  settlement: &SubmissionSettlement,
) -> SessionResult<()> {
  end_run(tx, live, runtime.task_id().erase(), settlement)?;
  let outcome = apply_boundary(
    tx,
    &mut boundary,
    BoundaryAt::Final,
    timestamp(runtime.now()?)?,
  )
  .await?;
  let registry = runtime.registry();
  outcome
    .start_next(
      tx,
      &registry.builtins().generation,
      runtime.conversation_id(),
      live,
    )
    .await
}

fn limits(settings: &Settings, max_wait: u64) -> Limits {
  Limits {
    max_rounds: settings.max_tool_rounds,
    max_wait,
    max_retries: settings.retry.max_retries,
    max_stream_retries: settings.stream_retries,
    max_notes: MAX_NOTES,
  }
}

#[expect(
  clippy::cast_possible_truncation,
  clippy::cast_sign_loss,
  reason = "the cast saturates: a negative span is 0, a span past u64::MAX is u64::MAX"
)]
fn ms_u64(span: f64) -> u64 {
  span as u64
}

#[expect(
  clippy::cast_precision_loss,
  reason = "a time or deadline in ms, far below 2^53, where the cast is exact"
)]
fn ms_f64(ms: u64) -> f64 {
  ms as f64
}
