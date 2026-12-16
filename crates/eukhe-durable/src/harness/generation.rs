//! Built-in generation task (`harness/generation.ts`, spec §7.4, §8.2-8.5):
//! prepares the positional system prompt and tool loadout, requests or polls
//! the model, retries, and classifies the response. The run's inputs live in
//! `pi.live.run`.
//!
//! `startRun`, `createGeneration`, `handOver`, `convertPartial`, and
//! `appendAssistant` live in [`crate::harness::live::run`] so admission and
//! conversations do not depend on this module.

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

use std::collections::HashSet;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use eukhe_ai::capabilities::CapabilityOptions;
use eukhe_ai::models::ModelsCapabilityOptions;
use eukhe_ai::types::{
    DeferredCancelOptions, DeferredFetchOptions, DeferredRequest, DeferredWindow,
    ProviderRequestOptions,
};
use eukhe_ai::utils::context_tokens::model_tokenizer;
use eukhe_ai::utils::transcript::get_current_tools;
use eukhe_bend::rules::infer_force::{self, Offer};
use eukhe_bend::rules::infer_threshold::Over;
use eukhe_bend::rules::once::Mode;
use eukhe_chord::context::{create_context_key, Context, ContextKey};
use eukhe_chord::delta::Draft;
use eukhe_chord::json::{to_json, JsonValue};
use eukhe_types::pi_ai::{
    DeferredHandle, Message, Model, ModelThinkingLevel, ProviderHeaders, StopReason, ToolChoice,
    UserContent, UserMessage,
};
use eukhe_types::platform::kill_point::kill_point;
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
use crate::harness::compaction::{last_turn_tokens, measured_context, plan};
use crate::harness::effects::note_unknown;
use crate::harness::inbox::{
    apply_boundary, has_queued_reset, has_queued_summary, prepare_boundary, Boundary, BoundaryAt,
    INBOX_DOC,
};
use crate::harness::live::run::{
    convert_partial, create_compaction, start_run, timestamp, CompactionInput,
};
use crate::harness::live::{end_run, run_task_id, LiveGeneration, LIVE_DOC};
use crate::harness::prompt::{
    next_system_entries, replay_sections, system_cache_breakpoint, SystemDraft,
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

/// Input of `pi.generation` (TS `Record<string, never>`): `{}` for a run's
/// first generation; the next ones carry the run's finished rounds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenerationInput {
    #[serde(default, skip_serializing_if = "Rounds::is_first")]
    pub(crate) rounds: Rounds,
    /// The corrective entry that prompted this generation. Only a
    /// continuation from a monitor carries it, never a new user turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    feedback: Option<EntryId>,
}

/// Checkpoint of `pi.generation`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "camelCase")]
pub enum GenerationCheckpoint {
    #[serde(rename_all = "camelCase")]
    Prepare {
        attempt: u64,
        /// The blocking compaction this generation waited for; it starts no
        /// other compaction (spec §8.3).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compacted: Option<TaskId<CompactionResult>>,
        /// Error text of the overflow that started `compacted`; checked once
        /// when `prepare` resumes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        overflow: Option<String>,
        /// Set when `compacted` is a blocking threshold compaction; checked
        /// once when `prepare` resumes.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        threshold: bool,
        /// Requests of the forced tool call before this one that went
        /// without the call ([`ConversationStreamOptions::force_tool`]).
        #[serde(default, skip_serializing_if = "is_zero")]
        forced: u32,
        /// The note the request ends with (H4.7), after a noted reply.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<RetryNote>,
        /// The stream retries the generation spent so far
        /// (`model.streamRetries`).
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
        /// The settings' request options when preparation committed; a
        /// resend after recovery uses them unchanged.
        stream_options: ConversationStreamOptions,
        /// Newest entry included in the request.
        cutoff: EntryId,
        #[serde(default, skip_serializing_if = "is_zero")]
        forced: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<RetryNote>,
        /// The stream retries the generation spent so far
        /// (`model.streamRetries`).
        #[serde(default, skip_serializing_if = "is_zero")]
        streams: u32,
        /// The times the request went out before (the starts on record of
        /// its effect, spec O1): each time a restart found it sent and
        /// unanswered.
        #[serde(default, skip_serializing_if = "is_zero")]
        sends: u32,
        /// The idempotency key every send of the request carries (spec
        /// O7): derived from its intent (the provider session, the
        /// generation and its attempt) and committed with its first send,
        /// so every resend after a restart reads the same key back.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Retry {
        attempt: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compacted: Option<TaskId<CompactionResult>>,
        until: f64,
        #[serde(default, skip_serializing_if = "is_zero")]
        forced: u32,
        /// The note the retry's request ends with ([`decide::retry_note`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<RetryNote>,
        /// The stream retries the generation spent so far, this one
        /// included when it spent one (`model.streamRetries`).
        #[serde(default, skip_serializing_if = "is_zero")]
        streams: u32,
    },
    #[serde(rename_all = "camelCase")]
    Poll {
        attempt: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compacted: Option<TaskId<CompactionResult>>,
        model: ModelRef,
        cutoff: EntryId,
        handle: DeferredHandle,
        poll_at: f64,
        /// When the request this polls for went out (the harness clock,
        /// ms).
        sent_at: f64,
        /// When the request's deferred job's time ends (H4.4): its
        /// provider's expiry, else the end of its window.
        deadline: f64,
        /// The fetches of the job that failed in a row (H4.4); a reply
        /// that is still deferred sets it to 0.
        #[serde(default, skip_serializing_if = "is_zero")]
        failures: u32,
        #[serde(default, skip_serializing_if = "is_zero")]
        forced: u32,
        /// The forced tool call of the request this polls for and its
        /// escalation, pinned with it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        force: Option<Forcing>,
        /// The note of the request this polls for, pinned with it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<RetryNote>,
        /// The stream retries the generation spent so far
        /// (`model.streamRetries`).
        #[serde(default, skip_serializing_if = "is_zero")]
        streams: u32,
    },
    /// Waiting on the round's tool tasks, which the generation owns (spec
    /// §8.5).
    #[serde(rename_all = "camelCase")]
    Tools {
        /// The tool-calling answer.
        assistant: EntryId,
        /// Tool tasks created so far, in call order; grows by one per started
        /// call of a sequential round.
        tools: Vec<TaskId>,
        /// Calls of a sequential round not started yet, in call order.
        pending: Vec<String>,
        /// Delivered after the last result, never between a call and its result.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        warning: Option<Box<EntryDraft>>,
    },
}

/// Serde `skip_serializing_if` of the `forced` counters: a generation that
/// forces no tool keeps its records unchanged.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde `skip_serializing_if` passes the field by reference"
)]
fn is_zero(count: &u32) -> bool {
    *count == 0
}

/// Result of `pi.generation`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerationResult {
    pub entry_id: EntryId,
}

/// The typed `pi.generation` task.
pub type GenerationTask =
    Task<GenerationInput, GenerationCheckpoint, GenerationResult, GenerationHooks>;

pub(crate) type Runtime =
    TaskRuntime<GenerationInput, GenerationCheckpoint, GenerationResult, GenerationHooks>;
type Current = RunningTask<GenerationInput, GenerationCheckpoint, GenerationResult>;
pub(crate) type Next = NextTaskState<GenerationCheckpoint, GenerationResult>;

/// One immutable cutoff shared by monitors, the provider request and
/// classification. Deferred polls that need no history never read it.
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
        self.view
            .get_or_try_init(|| async {
                let options = ContextOptions {
                    at: Some(self.cutoff),
                };
                self.runtime
                    .context(self.runtime.conversation_id(), cx, options)
                    .await
                    .map(Arc::new)
            })
            .await
    }

    async fn offered_tools(&self, cx: &Context) -> SessionResult<HashSet<String>> {
        Ok(get_current_tools(&self.view(cx).await?.messages)
            .into_iter()
            .map(|tool| tool.name)
            .collect())
    }
}

static MONITOR_HISTORY: LazyLock<ContextKey<Arc<RequestHistory>>> =
    LazyLock::new(|| create_context_key("pi.generation.monitorHistory"));

/// The committed context of the request being monitored, before request
/// hooks and transient notes. Absent outside a response monitor.
///
/// # Errors
///
/// Returns the session error if the committed context cannot be read.
pub async fn monitor_context(cx: &Context) -> SessionResult<Option<Arc<ContextView>>> {
    let Some(history) = cx.value(&MONITOR_HISTORY) else {
        return Ok(None);
    };
    Ok(Some(Arc::clone(history.view(cx).await?)))
}

/// What classification needs from the request that produced a message.
pub(crate) struct Request {
    attempt: u64,
    compacted: Option<TaskId<CompactionResult>>,
    model: ModelRef,
    history: Arc<RequestHistory>,
    /// When the request went out (the harness clock, ms).
    sent_at: f64,
    /// When the request's deferred job's time ends (H4.4): the end of the
    /// requested window, until the job's handle gives the provider's
    /// expiry.
    deadline: f64,
    /// The poll that gave the message; none for the request itself.
    poll: Option<Polled>,
    /// Earlier requests of the forced call that went without it.
    forced: u32,
    /// The request's forced tool call, when it forces one.
    force: Option<Forcing>,
    /// The note the request ended with.
    note: Option<RetryNote>,
    /// The stream retries the generation spent so far
    /// (`model.streamRetries`).
    streams: u32,
}

/// The poll of a deferred job that gave a message.
struct Polled {
    /// When it was due, so a job that is still deferred polls strictly
    /// later.
    at: f64,
    /// The job's handle.
    handle: DeferredHandle,
    /// The fetches of the job that failed in a row before this one.
    failures: u32,
}

/// Whether a message with this stop reason ends the model's turn: the stop
/// reasons whose reply classification reads (stop, length, tool use).
fn turns_model(stop_reason: StopReason) -> bool {
    matches!(
        stop_reason,
        StopReason::Stop | StopReason::Length | StopReason::ToolUse
    )
}

/// Built-in generation task: prepares the positional system prompt and tool
/// loadout, requests or polls the model, retries, and classifies the
/// response. The run's inputs live in `pi.live.run`.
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

/// The checkpoint a phase handler was dispatched for; the scheduler
/// dispatches by `phase`, so another variant is a corrupt record.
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

/// The model a [`ModelRef`] names, if the registry resolves it.
fn resolve_model(runtime: &Runtime, reference: &ModelRef) -> Option<Model> {
    runtime
        .models()
        .get_model(&reference.provider, &reference.model_id)
}

/// Whether a phase continues after its required hooks ran.
enum HookFlow {
    Continue,
    Ended,
}

/// A failed required hook aborts the phase with its own error when the run is
/// already aborting; otherwise the hook failure ends the run as a model error.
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

/// Render the system prompt and tool loadout and append the positional
/// `pi.system` entries they need, then move to `request`. The agent and
/// settings resolved here are fixed for this request. Only the Harness
/// writes to a busy conversation, so the transcript read here is still the
/// tail at the commit.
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
    // A hook may hold the preparation (a paused run waits here) and then ask
    // that the inputs queued meanwhile join this request: the queued steers
    // and writes are placed as the `postTools` boundary places them, before
    // the context is read. A queued reset waits for the next boundary, which
    // ends the run at it.
    let place = Mutex::new(None);
    let api = runtime.hook_api();
    let hooked = runtime
        .hooks()
        .each_required(
            |hooks: &GenerationHooks| hooks.before_prepare.clone(),
            |hook| {
                let pending = hook(&api, &cx);
                let place = &place;
                async move {
                    if let Some(asked) = pending.await? {
                        *place.lock().unwrap_or_else(PoisonError::into_inner) = Some(asked);
                    }
                    Ok(())
                }
            },
        )
        .await;
    if let HookFlow::Ended = finish_hooks(&runtime, hooked, "prepare", &cx).await? {
        return Ok(());
    }
    if place
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
        .is_some()
    {
        let modes = queue_modes(&runtime);
        let now = timestamp(runtime.now()?)?;
        let task_id = runtime.task_id().erase();
        runtime
            .commit(
                move |tx, _current| async move {
                    let mut boundary = prepare_boundary(&tx, conversation_id, modes).await?;
                    let reset =
                        has_queued_reset(boundary.items()?.value()?.as_array().unwrap_or_default());
                    if reset {
                        return Ok(None);
                    }
                    let outcome =
                        apply_boundary(&tx, &mut boundary, BoundaryAt::PostTools, now).await?;
                    // The placed inputs are the run's: its answer settles them.
                    let live = tx.doc(&LIVE_DOC, conversation_id).await?;
                    if !outcome.users.is_empty() && run_task_id(&live)? == Some(task_id) {
                        let users = outcome
                            .users
                            .iter()
                            .map(to_json)
                            .collect::<Result<Vec<_>, _>>()?;
                        live.child("run")?.child("inputs")?.push(users)?;
                    }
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
    // The length ladder's last rung lowers the level of this one request
    // (its note's); every other request thinks at the agent's level.
    let thinking_level = note
        .as_ref()
        .and_then(RetryNote::lowered)
        .unwrap_or(agent.thinking_level);
    // The compaction this preparation waited for, if it resumes after one.
    let waited = match (compacted, &overflow) {
        (Some(child), Some(_)) => Some((child, Compaction::Overflow)),
        (Some(child), None) if blocked => Some((child, Compaction::Threshold)),
        _ => None,
    };
    if let Some((child, compaction)) = waited {
        let outcomes = runtime.outcomes::<CompactionResult>(&[child], &cx).await?;
        let (ended, failure) = compaction_end(outcomes.first());
        if after_compaction(compaction, ended).is_err() {
            let text = match (overflow, failure) {
                (Some(overflow), _) => overflow,
                (None, Some(failure)) => failure,
                (None, None) => "Compaction found nothing to compact".to_owned(),
            };
            return fail_model_error(&runtime, text, &cx).await;
        }
    }
    let view = runtime
        .context(conversation_id, &cx, ContextOptions::default())
        .await?;
    let shown = replay_sections(&view.messages);
    let report_runtime = runtime.clone();
    let report = move |error: SessionError| report_runtime.report(error);
    let env = match runtime.env(&cx).await {
        Ok(env) => env,
        Err(error) => {
            if cx.aborted() {
                return Err(error);
            }
            report(error)?;
            None
        }
    };
    let tokenizer = model_tokenizer(&resolved);
    let input = PromptInput {
        conversation_id,
        agent: Arc::clone(&agent),
        tokenizer: Arc::clone(&tokenizer),
        env,
        shown,
        read: Arc::new(runtime.clone()),
    };
    let entries =
        next_system_entries(&input, &view, &report, timestamp(runtime.now()?)?, &cx).await?;
    let at = Counts {
        attempt,
        notes: note.as_ref().map_or(0, |note| note.spent),
        streams,
        waited: 0,
        compacted: compacted.is_some(),
    };
    let policy = &settings.compaction;
    // A compacted generation skips measurement, including the provider
    // request (law `run_prepare_compacted_reads_no_threshold`).
    let threshold = if at.compacted || !policy.enabled || resolved.context_window == 0 {
        Over::Under
    } else {
        let counted = match policy.token_count {
            ThresholdTokens::Local => None,
            ThresholdTokens::Provider => {
                provider_tokens(&runtime, &resolved, &settings.stream, &view, &entries).await
            }
        };
        // Only the first request reads the previous turn's threshold. Later
        // requests guard the window without rewriting the active turn.
        let (tokens, last) = match (counted, task.input.rounds.is_first()) {
            (Some(tokens), true) => (tokens, last_turn_tokens(&view)),
            (Some(tokens), false) => (tokens, 0),
            (None, first) => {
                let (tokens, last) =
                    measured_context(&view, planned_messages(&entries), &tokenizer);
                (tokens, if first { last } else { 0 })
            }
        };
        plan(
            &view,
            policy,
            resolved.context_window,
            tokens,
            last,
            &tokenizer,
        )
        .over
    };
    let prepared = before_request(at, threshold);
    let compaction = runtime.registry().builtins().compaction.clone();
    let task_id = runtime.task_id().erase();
    let Prepared::Request { background } = prepared else {
        // Compact first and prepare again; the transcript is unchanged until
        // the compaction appends.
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
                // Checked in this commit, so a compaction admitted during
                // preparation counts. A queued summary is a compaction not yet
                // placed: another would summarize the history it replaces.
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
                        forced,
                        note,
                        streams,
                        sends: 0,
                        key: None,
                    },
                }))
            },
            &cx,
        )
        .await
}

#[expect(
    clippy::too_many_lines,
    reason = "one TS phase, kept whole to read against it"
)]
async fn request(task: Current, runtime: Runtime, cx: Context) -> SessionResult<()> {
    // The checkpoint with one more send (and the request's key) on record:
    // committed before the request goes out (spec O1: started before each
    // launch).
    let mut started = task.checkpoint.clone();
    if let GenerationCheckpoint::Request { sends, .. } = &mut started {
        *sends = sends.saturating_add(1);
    }
    let GenerationCheckpoint::Request {
        attempt,
        compacted,
        model: reference,
        thinking_level,
        stream_options,
        cutoff,
        forced,
        note,
        streams,
        sends,
        key,
    } = task.checkpoint
    else {
        return Err(phase_mismatch("request"));
    };
    // Exactly-once (spec O2, O4, O7): a first send launches; after a
    // restart found the request sent and unanswered, the compiled core
    // says whether it goes out again under the same idempotency key (only
    // to a provider that drops every repeat of it) or ends interrupted
    // (`resend`). An interrupted request leaves the run going on with a
    // new request, the next attempt, while `retry.maxRetries` allows.
    if sends == 0 {
        kill_point("request", "intended");
    }
    let dedups = runtime
        .models()
        .get_provider(&reference.provider)
        .is_some_and(|provider| provider.dedups_requests);
    let resends = runtime.settings().request_resends;
    match resend::decide(sends, dedups, resends, Mode::Resume)? {
        resend::Send::Go => {}
        resend::Send::Interrupted | resend::Send::Unsent => {
            let target = format!("{}/{}", reference.provider, reference.model_id);
            let cut = resend::Cut::of(Mode::Resume, dedups);
            if attempt > u64::from(runtime.settings().retry.max_retries) {
                return resend::fail_interrupted(
                    &runtime,
                    attempt,
                    &target,
                    key.as_deref(),
                    cut,
                    &cx,
                )
                .await;
            }
            let next = GenerationCheckpoint::Prepare {
                attempt: attempt + 1,
                compacted,
                overflow: None,
                threshold: false,
                forced,
                note: None,
                streams,
            };
            return resend::go_on_interrupted(
                &runtime,
                attempt,
                &target,
                key.as_deref(),
                cut,
                next,
                &cx,
            )
            .await;
        }
    }
    let history = RequestHistory::new(&runtime, cutoff);
    let mut monitors = Monitors::open(&history, task.input, &cx).await?;
    let provider_session = ensure_provider_session_id(&runtime, &cx).await?;
    // Every send of this request carries one idempotency key (spec O7): the
    // provider's session, then the generation and its attempt. The first
    // send commits it with its start; a resend reads it back from there.
    let key =
        key.unwrap_or_else(|| resend::key(&provider_session, runtime.task_id().erase(), attempt));
    if let GenerationCheckpoint::Request { key: recorded, .. } = &mut started {
        *recorded = Some(key.clone());
    }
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
    // The hooks see and may replace the messages and the forced tool; the
    // settings' forced tool is the first value. They share the view's
    // messages: a hook copies only a message it changes.
    let shaped = Mutex::new(RequestMessages {
        messages: view.messages.clone(),
        force_tool: stream_options.force_tool.clone(),
    });
    let api = runtime.hook_api();
    // A failed hook ends the run: the request it would have shaped never
    // goes out in another form.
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
    let mut messages: Vec<Message> = messages.into_iter().map(Arc::unwrap_or_clone).collect();
    let mut options = stream_options.simple_stream_options();
    options.stream.request.signal = Some(runtime.signal());
    options
        .stream
        .request
        .headers
        .get_or_insert_with(ProviderHeaders::new)
        .insert(resend::IDEMPOTENCY_KEY_HEADER.to_owned(), Some(key));
    // One transmission per launch (sr165): the transport sends the request
    // again on its own only to a provider that drops every repeat of its
    // key; to any other, a failed send is the request's outcome.
    if !dedups {
        options.stream.request.max_retries = Some(0);
    }
    options.stream.session_id = Some(provider_session);
    options.reasoning = thinking_level.reasoning();
    // Thinking off is the caller turning reasoning off.
    options.disable_reasoning = matches!(thinking_level, ModelThinkingLevel::Off);
    // eukhe addition: the leading prompt's shared prefix ends a cache mark
    // of its own, the same in every session.
    options.stream.system_cache_breakpoint =
        system_cache_breakpoint(&runtime.agent(&cx).await?.sections, &messages);
    // The note of a retry after a noted reply (H4.7), the rounds left once
    // few remain (the round cap, `stop::rounds_note`), then a forced
    // call's soft prompt, end the request; the native flag follows the
    // escalation. None of them is committed to the transcript.
    let force = force_tool.map(|option| Forcing::of(option, &model, options.reasoning));
    let rounds = stop::rounds_note(
        runtime.settings().max_tool_rounds.get(),
        task.input.rounds.count,
    );
    let ends = note.iter().map(RetryNote::text).chain(rounds);
    for text in ends.chain(force.iter().map(|force| soft_prompt(&force.forced.tool))) {
        messages.push(Message::User(UserMessage {
            content: UserContent::Text(text),
            timestamp: timestamp(runtime.now()?)?,
        }));
    }
    // The native flag of this request: the compiled core decides
    // (`infer_force::flag`, law `infer_force_steps`).
    if let Some(force) = force.as_ref().filter(|force| {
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
    // The retry after a stall (M3) has twice the idle deadline it stalled
    // under: the same deadline would stall the same request again.
    if let Some(RetryNote {
        cause: NoteCause::Stalled { idle_ms },
        ..
    }) = &note
    {
        options.stream.request.stream_idle_timeout_ms = Some(ms_f64(idle_after_stall(*idle_ms)));
    }
    // The time a deferred job of the request may run (H4.4), until its
    // handle gives the provider's expiry: the requested window, else the
    // longest window of the API.
    let window = match stream_options.deferred {
        Some(DeferredRequest::Window(Some(window))) => window,
        Some(DeferredRequest::Window(None) | DeferredRequest::Flag(_)) | None => {
            DeferredWindow::Hours24
        }
    };
    let window_ms = match window {
        DeferredWindow::Minutes15 => 15.0 * 60_000.0,
        DeferredWindow::Hours1 => 60.0 * 60_000.0,
        DeferredWindow::Hours24 => 24.0 * 60.0 * 60_000.0,
    };
    let sent_at = runtime.now()?;
    // A remote provider sees tokens, not the memory's text, and its answer
    // comes back restored: the provider runtime scrubs every stream request
    // and restores its terminal message (`privacy.anonymizeRemote`).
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

/// Cancel the deferred job of `handle` at its provider. A failed
/// cancellation is reported, not raised: the run ends either way.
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
        return finish_tool_round(&runtime, assistant, tools, task.input.rounds, warning, &cx)
            .await;
    };
    // Sequential round: start the next call and wait for it.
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
    if let GenerationCheckpoint::Poll { model, handle, .. } = &checkpoint {
        cancel_job(&runtime, model, handle).await?;
    }
    let conversation_id = runtime.conversation_id();
    // Runs after the round's tool tasks are terminal; calls never started get
    // `aborted` results (spec §8.5).
    let unstarted = match &checkpoint {
        GenerationCheckpoint::Tools {
            assistant, pending, ..
        } => read_calls(&runtime, *assistant, pending, &cx).await?,
        GenerationCheckpoint::Prepare { .. }
        | GenerationCheckpoint::Request { .. }
        | GenerationCheckpoint::Retry { .. }
        | GenerationCheckpoint::Poll { .. } => Vec::new(),
    };
    // A request a dead process sent and no reply answered ends unknown
    // when its run is stopped (spec O4): the stop notes it.
    let cut = match &checkpoint {
        GenerationCheckpoint::Request {
            attempt,
            sends,
            model,
            key,
            ..
        } if task.abort_reason == Some(TaskAbortReason::Restart) => resend::cut_by_stop(
            &runtime,
            *attempt,
            &format!("{}/{}", model.provider, model.model_id),
            key.as_deref(),
            *sends,
        )?,
        GenerationCheckpoint::Prepare { .. }
        | GenerationCheckpoint::Request { .. }
        | GenerationCheckpoint::Retry { .. }
        | GenerationCheckpoint::Poll { .. }
        | GenerationCheckpoint::Tools { .. } => None,
    };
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
                    let result =
                        harness_error("aborted", &format!("Tool {} was aborted", call.name));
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

/// How the compaction a preparation waited for ended, with the failure
/// text of one that did not complete.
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

/// The model messages of the system entries preparation plans to append.
fn planned_messages(planned: &[SystemDraft]) -> impl Iterator<Item = &Message> {
    planned
        .iter()
        .flat_map(|entry| entry.model.iter().flatten())
}

/// The input tokens of the request being prepared, by the provider's own
/// counter ([`ThresholdTokens::Provider`]): the transcript and the planned
/// system entries, in the context the request sends. The count request
/// takes the request options of the stream (`stream`: timeout, retries,
/// headers), so it obeys the same limits and sends the same headers. When
/// the provider has no counter or the count fails, this logs a warning and
/// leaves the count to the local tokenizer. A reported zero is a count.
#[tracing::instrument(skip_all, fields(provider = %model.provider, model = %model.id))]
async fn provider_tokens(
    runtime: &Runtime,
    model: &Model,
    stream: &ConversationStreamOptions,
    view: &ContextView,
    planned: &[SystemDraft],
) -> Option<u64> {
    let messages = view
        .messages
        .iter()
        .map(AsRef::as_ref)
        .chain(planned_messages(planned))
        .cloned()
        .collect();
    // The count request reaches the provider: it reads pseudonyms too.
    // Nothing of its answer is restored, so its scrub numbers the values
    // in a map of its own, which goes with the count.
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
    match runtime
        .models()
        .count_tokens(model, request_context(messages), options)
        .await
    {
        Ok(count) => Some(count.input_tokens),
        Err(error) => {
            tracing::warn!(
                provider = %model.provider,
                model = %model.id,
                %error,
                "provider token count failed; the compaction threshold uses the local count"
            );
            None
        }
    }
}

/// `{ reason }` failure detail.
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

/// Settle the run's inputs `unanswered` with `reason` and fail with
/// `message`. `detail` builds the settlement's detail from the message
/// inside the commit, after the boundary and live reads.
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
                let boundary =
                    prepare_boundary(&tx, conversation_id, queue_modes(&runtime)).await?;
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

/// Settle the run's inputs `unanswered` with `model_error` and fail with
/// `text`.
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

/// Settle the run's inputs `unanswered` with `no_model` and fail.
async fn fail_no_model(
    runtime: &Runtime,
    reference: Option<&ModelRef>,
    cx: &Context,
) -> SessionResult<()> {
    let message = match reference {
        None => "No model is configured".to_owned(),
        Some(reference) => format!(
            "Model {}/{} is not available",
            reference.provider, reference.model_id
        ),
    };
    fail_run(runtime, message, "no_model", |_| Ok(None), cx).await
}

/// End the failed run of the runtime's task as a final answer ends one:
/// settle its inputs with `settlement`, then the final boundary places the
/// queued items and the user items it selects start the next run (the
/// run-limit end does the same). A steer or follow-up queued behind a run
/// that fails is delivered, not stranded until the next submission (TS
/// `AgentSession.#drainStrandedQueuedMessages` drains the queues whenever
/// the session settles, an error end included). `boundary` was prepared at
/// the start of the commit, before its first table write.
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
    if !outcome.users.is_empty() {
        let generation = runtime.registry().builtins().generation.clone();
        start_run(
            tx,
            &generation,
            runtime.conversation_id(),
            live,
            outcome.users,
        )
        .await?;
    }
    Ok(())
}

/// The limits of the run's decisions, read when they are decided:
/// `max_wait` is the ms the request's deferred job may run.
fn limits(settings: &Settings, max_wait: u64) -> Limits {
    Limits {
        max_rounds: settings.max_tool_rounds,
        max_wait,
        max_retries: settings.retry.max_retries,
        max_stream_retries: settings.stream_retries,
        max_notes: MAX_NOTES,
    }
}

/// A span of the harness clock as whole ms; a negative span is 0.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the cast saturates: a negative span is 0, a span past u64::MAX is u64::MAX"
)]
fn ms_u64(span: f64) -> u64 {
    span as u64
}

/// Whole ms as a time or span of the harness clock.
#[expect(
    clippy::cast_precision_loss,
    reason = "a time or deadline in ms, far below 2^53, where the cast is exact"
)]
fn ms_f64(ms: u64) -> f64 {
    ms as f64
}
