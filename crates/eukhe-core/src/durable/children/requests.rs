//! The `rlm.*` kernel host requests over the durable children registry:
//! the spawns of [`super::spawn`] (`rlm.run`, `rlm.split`, and the tree
//! facts of a crown its caller keeps), `rlm.find_models`,
//! `rlm.list_subagents`, `rlm.delete_subagent`, `rlm.collect`,
//! `rlm.answer`, and `rlm.progress.note` (`rlm.rename` lives in
//! [`super::rename`]).

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail};
use eukhe_ai::auth::AuthOperationOptions;
use eukhe_bend::rules::agent_tree::{self, Action, View};
use eukhe_bend::rules::worker::GateKind;
use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_durable::harness::Harness;
use eukhe_durable::session::{CommitListener, DocumentWatch, SessionResult, Tx};
use eukhe_durable::types::{
    CommitChange, CommitPublication, ConversationId, DocumentObserverExt, InputSubmission,
    SubmissionState, TaskId, TaskStatus, ROOT_CONVERSATION_ID,
};
use futures::FutureExt;
use serde_json::{json, Value};
use tokio::sync::Notify;

use super::host::{RlmChildDeleteRequest, RlmChildListing, RlmChildVerdict, RlmSubagentHost};
use super::notice::DELETED_BY_PARENT;
use super::progress::{tx_note, utf16_length, NoteOutcome, RLM_PROGRESS_NOTE_MAX_LENGTH};
use super::registry::{
    read_children, resolve, tx_update_row, ChildDeletion, ChildRow, ChildrenState, HandbackOutcome,
    CHILDREN_DOC,
};
use super::task::report_request_id;
use super::wire::{RlmChildResult, RlmDeleteSubagentResult, RlmSubagentActivity, RlmSubagentEntry};
use super::work_list::Stopped;
use super::Children;
use crate::durable::deps::{HostCall, HostCallHandler, HostRequestRegistry};
use crate::kernel::cancellation::AbortSignal;
use crate::kernel::rlm_runtime::{
    find_rlm_model_matches, RlmModelInfo, DEFAULT_RLM_MODEL_SEARCH_LIMIT,
    MAX_RLM_MODEL_SEARCH_LIMIT,
};

/// Register every `rlm.*` handler of `children` onto `registry`. A spawn
/// (`rlm.run`, `rlm.split`) first asks at the run pause's gate: a paused
/// session starts none until it runs again. A spawn that fails shows the
/// user its error once ([`super::spawn::show_spawn_failure`]); the model
/// reads it as the tool's result.
pub(super) fn register(registry: &HostRequestRegistry, children: &Arc<Children>) {
    fn handler<F>(
        children: &Arc<Children>,
        run: fn(Arc<Children>, HostCall) -> F,
    ) -> HostCallHandler
    where
        F: Future<Output = anyhow::Result<Value>> + Send + 'static,
    {
        let children = Arc::clone(children);
        Arc::new(move |call| run(Arc::clone(&children), call).boxed())
    }

    async fn spawning<F>(
        children: Arc<Children>,
        call: HostCall,
        operation: &'static str,
        run: fn(Arc<Children>, HostCall) -> F,
    ) -> anyhow::Result<Value>
    where
        F: Future<Output = anyhow::Result<Value>>,
    {
        children.pause.gate(GateKind::Spawn, &cx()).await?;
        let api = call.call.clone();
        let spawned = run(Arc::clone(&children), call).await;
        if let Err(error) = &spawned {
            super::spawn::show_spawn_failure(&children, api, operation, error).await;
        }
        spawned
    }

    registry.register("rlm.find_models", handler(children, find_models));
    registry.register("rlm.progress.note", handler(children, progress_note));
    registry.register("rlm.items", handler(children, items));
    registry.register(
        "rlm.run",
        handler(children, |children, call| {
            spawning(children, call, "rlm.spawn", super::spawn::run)
        }),
    );
    registry.register(
        "rlm.split",
        handler(children, |children, call| {
            spawning(children, call, "rlm.split", super::spawn::split)
        }),
    );
    registry.register(
        "rlm.tree_facts",
        handler(children, super::spawn::tree_facts),
    );
    registry.register("rlm.tree_lend", handler(children, super::spawn::tree_lend));
    registry.register(
        "rlm.tree_return",
        handler(children, super::spawn::tree_return),
    );
    registry.register("rlm.list_subagents", handler(children, list_subagents));
    registry.register("rlm.delete_subagent", handler(children, delete_subagent));
    registry.register("rlm.collect", handler(children, collect));
    registry.register("rlm.answer", handler(children, answer));
    registry.register("rlm.rename", handler(children, super::rename::rename));
}

pub(super) fn cx() -> Context {
    BACKGROUND_CONTEXT.clone()
}

pub(super) fn trimmed(value: &Value) -> Option<&str> {
    value
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn target<'a>(call: &'a HostCall, operation: &str) -> anyhow::Result<&'a str> {
    call.data
        .get("target")
        .and_then(trimmed)
        .ok_or_else(|| anyhow!("{operation} target must be a non-empty string"))
}

/// An omitted or null argument takes its default. A present value must
/// have the requested type, with the caller's own diagnostic.
pub(super) fn optional_argument<'a, T, E>(
    value: Option<&'a Value>,
    parse: impl FnOnce(&'a Value) -> Option<T>,
    invalid: impl FnOnce() -> E,
) -> Result<Option<T>, E> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => parse(value).map(Some).ok_or_else(invalid),
    }
}

pub(super) fn list_argument(
    value: Option<&Value>,
    invalid: impl FnOnce() -> anyhow::Error,
) -> anyhow::Result<&[Value]> {
    Ok(optional_argument(value, Value::as_array, invalid)?.map_or_default(Vec::as_slice))
}

pub(super) fn optional_count(
    value: Option<&Value>,
    operation: &str,
    key: &str,
) -> anyhow::Result<Option<u64>> {
    optional_argument(value, Value::as_u64, || {
        anyhow!("{operation} {key} must be a non-negative integer")
    })
}

/// Spawn admission and collection both wake on changes to the children registry.
pub(super) async fn watch_children(
    harness: &Harness,
    conversation_id: ConversationId,
) -> SessionResult<(Arc<Notify>, Option<DocumentWatch>)> {
    let changed = Arc::new(Notify::new());
    let watch = harness
        .watch_doc(&CHILDREN_DOC, conversation_id, &cx())
        .await?;
    if let Some(watch) = &watch {
        let changed = Arc::clone(&changed);
        watch.start(Arc::new(move |_value, _ops, _cx| {
            changed.notify_one();
            futures::future::ready(Ok(())).boxed()
        }))?;
    }
    Ok((changed, watch))
}

/// The conversation a request acts on: the calling tool's, else the root.
pub(super) fn conversation_of(call: &HostCall) -> ConversationId {
    call.call
        .as_ref()
        .map_or(ROOT_CONVERSATION_ID, |api| api.conversation_id())
}

#[expect(
    clippy::cast_precision_loss,
    reason = "epoch milliseconds stay below 2^53"
)]
pub(super) fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_millis() as f64)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a non-negative whole number of milliseconds"
)]
pub(super) fn whole_ms(value: f64) -> u64 {
    value.max(0.0) as u64
}

/// Commit through the conversation `conversation_id` of the open Harness.
pub(super) async fn commit<T, F, Fut>(
    harness: &Harness,
    conversation_id: ConversationId,
    change: F,
) -> anyhow::Result<T>
where
    T: Send + 'static,
    F: FnOnce(Tx) -> Fut + Send + 'static,
    Fut: Future<Output = SessionResult<T>> + Send + 'static,
{
    let conversation = harness
        .conversation(conversation_id, &cx())
        .await?
        .ok_or_else(|| anyhow!("Conversation {conversation_id} does not exist"))?;
    Ok(conversation.commit(change, &cx()).await?)
}

/// The registry row of `task_id`: rows are keyed by the task's decimal id.
fn row_of(state: &ChildrenState, task_id: TaskId) -> Option<&ChildRow> {
    state.children.get(&task_id.to_string())
}

// ---------------------------------------------------------------------------
// rlm.find_models / rlm.progress.note
// ---------------------------------------------------------------------------

async fn find_models(children: Arc<Children>, call: HostCall) -> anyhow::Result<Value> {
    let data = &call.data;
    let Some(query) = data.get("query").and_then(Value::as_str) else {
        bail!("rlm.find_models query must be a string");
    };
    let limit = optional_argument(
        data.get("limit"),
        |value| {
            value
                .as_u64()
                .filter(|limit| (1..=MAX_RLM_MODEL_SEARCH_LIMIT as u64).contains(limit))
        },
        || {
            anyhow!(
                "rlm.find_models limit must be an integer from 1 to {MAX_RLM_MODEL_SEARCH_LIMIT}"
            )
        },
    )?
    .unwrap_or(DEFAULT_RLM_MODEL_SEARCH_LIMIT as u64);
    let available = children
        .models
        .get_available(None, AuthOperationOptions::default())
        .await
        .map_err(|error| anyhow!("{error}"))?;
    let models: Vec<RlmModelInfo> = available
        .into_iter()
        .map(|model| RlmModelInfo {
            name: if model.name.is_empty() {
                model.id.to_string()
            } else {
                model.name.to_string()
            },
            provider: model.provider.as_str().to_owned(),
            id: model.id.to_string(),
        })
        .collect();
    let limit = usize::try_from(limit)?;
    Ok(json!({ "models": find_rlm_model_matches(query, &models, limit) }))
}

async fn progress_note(children: Arc<Children>, call: HostCall) -> anyhow::Result<Value> {
    let Some(message) = call.data.get("message").and_then(trimmed) else {
        bail!("rlm.progress.note message must be a non-empty string");
    };
    if utf16_length(message) > RLM_PROGRESS_NOTE_MAX_LENGTH {
        bail!(
            "rlm.progress.note message must be at most {RLM_PROGRESS_NOTE_MAX_LENGTH} characters"
        );
    }
    let harness = children.harness.require()?;
    let conversation_id = conversation_of(&call);
    let now = now_ms();
    let noted = message.to_owned();
    let outcome = commit(&harness, conversation_id, move |tx| async move {
        tx_note(&tx, conversation_id, &noted, now).await
    })
    .await?;
    Ok(match outcome {
        NoteOutcome::Accepted => {
            if let Some(sink) = &children.progress_note {
                sink(message, now);
            }
            json!({ "accepted": true })
        }
        NoteOutcome::Throttled { retry_after_ms } => json!({
            "accepted": false,
            "retry_after_ms": retry_after_ms
        }),
    })
}

/// `rlm.items`: the child's account of its work list, merged into its
/// `eukhe.rlm.items` document; answers how many items it holds.
async fn items(children: Arc<Children>, call: HostCall) -> anyhow::Result<Value> {
    let marks = super::work_list::marks(&call.data)?;
    let harness = children.harness.require()?;
    let conversation_id = conversation_of(&call);
    let accounted = commit(&harness, conversation_id, move |tx| async move {
        super::work_list::tx_account(&tx, conversation_id, marks).await
    })
    .await?;
    Ok(json!({ "accounted": accounted }))
}

// ---------------------------------------------------------------------------
// rlm.list_subagents / rlm.delete_subagent / rlm.collect
// ---------------------------------------------------------------------------

/// The roster row of `row`, overlaid with the host's live facts.
pub(super) fn entry(
    row: &ChildRow,
    listing: Option<&RlmChildListing>,
    now: f64,
) -> RlmSubagentEntry {
    let running = !row.status.is_terminal();
    let activity = running.then(|| RlmSubagentActivity {
        kind: listing
            .and_then(|listing| listing.activity)
            .map_or("executing", |kind| kind.as_str()),
        tool_name: listing.and_then(|listing| listing.tool_name.clone()),
    });
    RlmSubagentEntry {
        rlm_child_id: row.rlm_child_id.clone(),
        active_session_id: row.active_session_id.clone(),
        session_id: Some(row.session_id.clone()),
        session_name: row.session_name.clone(),
        session_dir: row.session_dir.clone().unwrap_or_default(),
        status: row.status.roster_status(),
        activity,
        tool_use_count: listing.and_then(|listing| listing.tool_use_count),
        duration_ms: Some(whole_ms(now - row.started_at)),
        answer_preview: row.answer_preview.clone(),
        replied_since_task: None,
        progress_note: listing.and_then(|listing| listing.progress_note.clone()),
        label: (!row.label.is_empty()).then(|| row.label.clone()),
        last_activity_at: Some(
            listing
                .and_then(|listing| listing.last_activity_at)
                .unwrap_or_else(|| whole_ms(row.started_at)),
        ),
        activity_stale_ms: None,
        handback: row.handback.as_ref().map(HandbackOutcome::text),
        items_left: row.stopped.as_ref().map(Stopped::summary),
    }
}

/// `rlm.list_subagents`: the roster. A listing is no read ([`mark_read`]):
/// it shows a settled child's compacted answer preview, never its full
/// answer, so the child's report still reaches the parent.
async fn list_subagents(children: Arc<Children>, call: HostCall) -> anyhow::Result<Value> {
    let harness = children.harness.require()?;
    let state = read_children(&harness, conversation_of(&call), &cx()).await?;
    let listings = children.services.host.list().await?;
    let now = now_ms();
    let subagents: Vec<RlmSubagentEntry> = state
        .live()
        .map(|row| {
            let listing = listings
                .iter()
                .find(|listing| listing.session_id == row.session_id);
            let mut entry = entry(row, listing, now);
            // A spawned child the host has no live facts about was spawned
            // by an earlier process of this session (a restarted parent):
            // its recorded routing id named a worker that is gone, so the
            // row carries the durable session id, the selector that
            // reaches the child resident or not (TS relists a passive
            // child by its session id).
            if listing.is_none() {
                entry.active_session_id = entry.active_session_id.map(|_| row.session_id.clone());
            }
            entry
        })
        .collect();
    Ok(json!({ "subagents": subagents }))
}

fn missing(target: &str, kind: &str) -> anyhow::Error {
    anyhow!("No direct RLM {kind} matches \"{target}\" in the current parent session")
}

/// `rlm.delete_subagent`: abort a live child's task (its abort delivers the
/// cancelled notice a running child is owed), tear the session down at the
/// host, then leave a tombstone `rlm.collect` answers with a settled
/// cancelled envelope. A failed teardown keeps the child selectable so the
/// caller can retry.
async fn delete_subagent(children: Arc<Children>, call: HostCall) -> anyhow::Result<Value> {
    let target = target(&call, "rlm.delete_subagent")?;
    let harness = children.harness.require()?;
    let result = delete_child_row(
        &harness,
        children.services.host.as_ref(),
        conversation_of(&call),
        target,
        &cx(),
    )
    .await?;
    Ok(serde_json::to_value(&result)?)
}

/// Delete the live child `target` selects in `conversation_id` (the body of
/// `rlm.delete_subagent`, shared with the host's `delete_rlm_subagent`
/// command).
pub(super) async fn delete_child_row(
    harness: &Harness,
    host: &dyn RlmSubagentHost,
    conversation_id: ConversationId,
    target: &str,
    cx: &Context,
) -> anyhow::Result<RlmDeleteSubagentResult> {
    let state = read_children(harness, conversation_id, cx).await?;
    let row = state
        .select(target, "subagent")?
        .ok_or_else(|| missing(target, "subagent"))?;
    let task_id = row.task_id();
    if !row.settled {
        commit(harness, conversation_id, move |tx| async move {
            tx_update_row(&tx, conversation_id, task_id, |row| {
                row.deletion = Some(ChildDeletion::Requested);
            })
            .await
            .map(drop)
        })
        .await?;
        abort_tasks(harness, &[row.live_task()], cx).await?;
    }
    host.delete(RlmChildDeleteRequest {
        idempotency_key: format!("rlm:{task_id}:delete"),
        session_id: row.session_id.clone(),
        rlm_child_id: row.rlm_child_id.clone(),
    })
    .await
    .map_err(|error| error.context(format!("kill RLM child \"{target}\"")))?;
    let deleted = commit(harness, conversation_id, move |tx| async move {
        tx_update_row(&tx, conversation_id, task_id, |row| {
            row.mark_deleted(DELETED_BY_PARENT);
        })
        .await
    })
    .await?;
    Ok(RlmDeleteSubagentResult {
        subagent: entry(&deleted, None, now_ms()),
        outcome: Some("deleted"),
    })
}

fn collect_result(row: &ChildRow, now: f64) -> RlmChildResult {
    // TS `_rlmDeletedCollectEntryForRun`: a delete accepted the cancellation,
    // so the entry reports it as a settled answer.
    let (status, settled, error) = if row.is_deleted() {
        (
            "cancelled",
            true,
            Some(row.error.as_deref().unwrap_or(DELETED_BY_PARENT)),
        )
    } else {
        (
            row.status.collect_status(),
            row.status.is_terminal(),
            row.error.as_deref(),
        )
    };
    RlmChildResult {
        rlm_child_id: row.rlm_child_id.clone(),
        session_name: Some(row.session_name.clone()),
        session_dir: row.session_dir.clone(),
        status,
        settled,
        answer_preview: row.answer_preview.clone(),
        error: error.map(str::to_owned),
        duration_ms: Some(whole_ms(now - row.started_at)),
        tool_use_count: None,
        replied_since_task: None,
        handback: row.handback.as_ref().map(HandbackOutcome::text),
        acceptance: row.acceptance.as_ref().map(RlmChildVerdict::summary),
        items_left: row.stopped.as_ref().map(Stopped::summary),
    }
}

/// `rlm.collect`: typed fan-in. Running children are awaited inside one
/// shared wait, `timeout_ms` clamped to the cap of every wait on the
/// agent's work (30 minutes, the compiled core's `wait_any` timeout; the
/// kernel keeps a cell inside it from detaching at its blocking budget);
/// a timeout returns current snapshots, never an error. The agent tree's
/// next action ends the wait (T10): a queued message first, then the
/// first result that arrived. A wait the message ended answers
/// `end: "message"` and leaves the children running, their reports owed.
/// `arrived` names the waited children settled and unread when the wait
/// ended. An abort of the turn that stops the waiting cell (Esc) cancels
/// the children it waited on ([`cancel_waited`]) and fails the wait.
async fn collect(children: Arc<Children>, call: HostCall) -> anyhow::Result<Value> {
    let targets = list_argument(call.data.get("targets"), || {
        anyhow!("rlm.collect targets must be an array of child ids or names")
    })?
    .iter()
    .map(|item| {
        trimmed(item).ok_or_else(|| anyhow!("rlm.collect targets must be non-empty strings"))
    })
    .collect::<anyhow::Result<Vec<_>>>()?;
    let requested = Duration::from_millis(
        optional_count(call.data.get("timeout_ms"), "rlm.collect", "timeout_ms")?
            .unwrap_or_default(),
    );
    let timeout = requested.min(Duration::from_secs(
        eukhe_bend::rules::wait_any::timeout_secs(None),
    ));
    let harness = children.harness.require()?;
    let conversation_id = conversation_of(&call);
    let state = read_children(&harness, conversation_id, &cx()).await?;
    let mut live: Vec<TaskId> = Vec::new();
    let mut deleted: Vec<TaskId> = Vec::new();
    if targets.is_empty() {
        live.extend(state.live().map(ChildRow::task_id));
    }
    for target in targets {
        // A live row owns its selector; a tombstone answers only a selector
        // no live child holds.
        let Some(row) = state.select(target, "child")? else {
            let tombstones = state.children.values().filter(|row| row.is_deleted());
            let row = resolve(tombstones, target)
                .selected(target, "child")?
                .ok_or_else(|| missing(target, "child"))?;
            deleted.push(row.task_id());
            continue;
        };
        live.push(row.task_id());
    }
    let deadline = tokio::time::Instant::now() + timeout;
    let mut waited = wait_for_verdicts(
        &harness,
        conversation_id,
        &live,
        deadline,
        call.signal.as_ref(),
    )
    .await?;
    if waited == Waited::Stopped {
        if turn_aborted(&harness, &call).await? {
            cancel_waited(&harness, conversation_id, &live).await?;
            bail!("rlm.collect aborted: the turn was cancelled");
        }
        // A stop that is no abort request (a closing session signals the
        // call without marking it) leaves the children running; the wait
        // goes on as before it.
        waited = wait_for_verdicts(&harness, conversation_id, &live, deadline, None).await?;
    }
    let state = read_children(&harness, conversation_id, &cx()).await?;
    let rows: Vec<&ChildRow> = live
        .iter()
        .filter_map(|task_id| row_of(&state, *task_id))
        .collect();
    let arrived: Vec<&str> = rows
        .iter()
        .filter(|row| row.unread_result())
        .map(|row| row.rlm_child_id.as_str())
        .collect();
    mark_read(&harness, conversation_id, &call, rows.iter().copied()).await?;
    let now = now_ms();
    let results: Vec<RlmChildResult> = rows
        .iter()
        .copied()
        .chain(
            deleted
                .iter()
                .filter_map(|task_id| row_of(&state, *task_id)),
        )
        .map(|row| collect_result(row, now))
        .collect();
    Ok(match waited {
        Waited::Message => json!({ "results": results, "arrived": arrived, "end": "message" }),
        Waited::Over | Waited::Arrived | Waited::Stopped => {
            json!({ "results": results, "arrived": arrived })
        }
    })
}

/// The parent read the outcome of each settled child of `rows` through a
/// cell of its own tool call (`call`): its report reached the parent. Each
/// unread one turns read and its queued report is withdrawn (`Collect` in
/// `bend/child.bend`), so its report phase ends without waking the parent
/// for a turn that restates what it read. A request outside a tool call (a
/// detached job's) reads for nobody.
async fn mark_read<'a>(
    harness: &Harness,
    conversation_id: ConversationId,
    call: &HostCall,
    rows: impl IntoIterator<Item = &'a ChildRow>,
) -> anyhow::Result<()> {
    if call.call.is_none() {
        return Ok(());
    }
    let task_ids: Vec<TaskId> = rows
        .into_iter()
        .filter(|row| row.unread_result())
        .map(ChildRow::task_id)
        .collect();
    if task_ids.is_empty() {
        return Ok(());
    }
    let queued = commit(harness, conversation_id, move |tx| async move {
        let mut queued = Vec::new();
        for task_id in task_ids {
            let row = tx_update_row(&tx, conversation_id, task_id, |row| row.read = true).await?;
            queued.extend(row.report_submission);
        }
        Ok(queued)
    })
    .await?;
    for submission in queued {
        harness
            .abort_submission(submission, Some(conversation_id), &cx())
            .await?;
    }
    Ok(())
}

/// How [`wait_for_verdicts`] ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Waited {
    /// Every child reached its verdict, or the deadline passed.
    Over,
    /// A child's result arrived while others still run.
    Arrived,
    /// A message for the parent is queued: it reads it first.
    Message,
    /// The requesting cell's stop signal fired first.
    Stopped,
}

/// Wait on the children of `task_ids` until the agent tree's next action
/// is no wait (T10: a queued message, else a result that arrived: a
/// child's verdict the parent has not read), every child reached its
/// verdict (its row left `spawning`/`running`) or its task ended, or
/// `deadline` passed, or `stop` (the requesting cell's stop signal) fired.
/// The row, not the task: a settled child's task stays live while its
/// report waits behind the parent's busy turn — possibly the very turn
/// that waits here.
async fn wait_for_verdicts(
    harness: &Harness,
    conversation_id: ConversationId,
    task_ids: &[TaskId],
    deadline: tokio::time::Instant,
    stop: Option<&AbortSignal>,
) -> anyhow::Result<Waited> {
    if task_ids.is_empty() || tokio::time::Instant::now() >= deadline {
        return Ok(Waited::Over);
    }
    let (changed, watch) = watch_children(harness, conversation_id).await?;
    let inputs = {
        let changed = Arc::clone(&changed);
        let listener: CommitListener = Arc::new(move |publication, _| {
            if moves_inputs(publication, conversation_id) {
                changed.notify_one();
            }
        });
        harness.subscribe_commits(listener)?
    };
    let outcome = async {
        loop {
            let state = read_children(harness, conversation_id, &cx()).await?;
            let mut pending = None;
            let mut arrived: u64 = 0;
            for task_id in task_ids {
                let row = row_of(&state, *task_id);
                let running = row.is_some_and(|row| !row.status.is_terminal());
                let live = row.map_or(*task_id, ChildRow::live_task);
                let ended = harness
                    .get_task(live, &cx())
                    .await?
                    .is_none_or(|record| record.state.status() == TaskStatus::Terminal);
                if running && !ended {
                    pending.get_or_insert(live);
                } else if row.is_some_and(ChildRow::unread_result) {
                    arrived += 1;
                }
            }
            let Some(task_id) = pending else {
                return anyhow::Ok(Waited::Over);
            };
            let view = View {
                message: message_queued(harness, conversation_id).await?,
                arrived,
                own_work: false,
            };
            match agent_tree::next(view) {
                Action::ReadMessage => return Ok(Waited::Message),
                Action::Integrate => return Ok(Waited::Arrived),
                Action::WorkOwn | Action::Wait => {}
            }
            let woke = tokio::time::timeout_at(deadline, async {
                tokio::select! {
                    () = changed.notified() => Ok(None),
                    ended = harness.wait_for_task(task_id, &cx()) => ended.map(|_| None),
                    () = stopped(stop) => Ok(Some(Waited::Stopped)),
                }
            })
            .await;
            let Ok(woke) = woke else {
                return Ok(Waited::Over);
            };
            let Some(waited) = woke? else {
                continue;
            };
            return Ok(waited);
        }
    }
    .await;
    inputs.unsubscribe();
    if let Some(watch) = watch {
        watch.stop().await;
    }
    outcome
}

/// Whether `publication` queues, places or settles an input of
/// `conversation_id`.
fn moves_inputs(publication: &CommitPublication, conversation_id: ConversationId) -> bool {
    publication.changes.iter().any(|change| match change {
        CommitChange::Submission(record) => record.conversation_id == conversation_id,
        CommitChange::Conversation(_)
        | CommitChange::Entry(_)
        | CommitChange::Task(_)
        | CommitChange::Document(_) => false,
    })
}

/// Whether an input other than a child's report waits queued for
/// `conversation_id`: a user message or steer, a peer's message, a job
/// notice. A report is a child's result, read through its row.
async fn message_queued(
    harness: &Harness,
    conversation_id: ConversationId,
) -> anyhow::Result<bool> {
    let inspection = harness.inspect(&cx()).await?;
    Ok(inspection.submissions.iter().any(|submission| {
        submission.conversation_id == conversation_id
            && matches!(
                submission.state,
                SubmissionState::Input(InputSubmission::Queued)
            )
            && !submission.request_id.as_deref().is_some_and(is_report)
    }))
}

/// Whether `request_id` names a child's report ([`report_request_id`]).
fn is_report(request_id: &str) -> bool {
    request_id
        .strip_prefix("rlm:")
        .and_then(|rest| rest.split_once(":report:"))
        .and_then(|(task, ordinal)| task.parse::<u64>().ok().zip(ordinal.parse::<u32>().ok()))
        .is_some_and(|(task, ordinal)| {
            report_request_id(TaskId::from_number(task), ordinal) == request_id
        })
}

/// Resolves when `stop` fires; never without one.
async fn stopped(stop: Option<&AbortSignal>) {
    match stop {
        Some(stop) => stop.cancelled().await,
        None => std::future::pending().await,
    }
}

/// Whether the stop of the cell `call` runs is an abort of its turn: the
/// `python` call carries an abort request's mark (a closing session signals
/// the call without marking it, and a restart's mark is no abort request).
async fn turn_aborted(harness: &Harness, call: &HostCall) -> anyhow::Result<bool> {
    let Some(api) = &call.call else {
        return Ok(false);
    };
    let record = harness.get_task(api.task_id(), &cx()).await?;
    Ok(record.is_some_and(|record| record.abort_requested && record.abort_reason.is_none()))
}

/// Cancel the children of `task_ids` still running: the turn whose cell
/// waited on them was aborted, and an aborted wait cancels every handle it
/// awaited, then waits for each to settle. Each child task's abort cancels the
/// child's run at the host and marks its row cancelled, owing no report
/// (`task::abort`); a child that reached its verdict keeps it.
async fn cancel_waited(
    harness: &Harness,
    conversation_id: ConversationId,
    task_ids: &[TaskId],
) -> anyhow::Result<()> {
    let state = read_children(harness, conversation_id, &cx()).await?;
    let running: Vec<TaskId> = task_ids
        .iter()
        .filter_map(|task_id| row_of(&state, *task_id))
        .filter(|row| !row.settled && !row.status.is_terminal())
        .map(ChildRow::live_task)
        .collect();
    Ok(abort_tasks(harness, &running, &cx()).await?)
}

/// Mark the entire group before waiting for any abort handler to finish.
pub(super) async fn abort_tasks(
    harness: &Harness,
    task_ids: &[TaskId],
    cx: &Context,
) -> SessionResult<()> {
    for &task_id in task_ids {
        harness.abort_task(task_id, cx).await?;
    }
    for &task_id in task_ids {
        harness.wait_for_task(task_id, cx).await?;
    }
    Ok(())
}

/// `rlm.answer`: the settled-or-not state of the one live child `target`
/// selects, with its full final answer when it kept one (a silent
/// child's): `{status, settled, sessionId, answer?, error?, failure?,
/// scopedHandback?, patch?}`: a finished writer's hand-back by its scope,
/// a failed or cancelled writer's partial patch (not applied).
async fn answer(children: Arc<Children>, call: HostCall) -> anyhow::Result<Value> {
    let target = target(&call, "rlm.answer")?;
    let harness = children.harness.require()?;
    let conversation_id = conversation_of(&call);
    let state = read_children(&harness, conversation_id, &cx()).await?;
    let row = state
        .select(target, "child")?
        .ok_or_else(|| missing(target, "child"))?;
    mark_read(&harness, conversation_id, &call, [row]).await?;
    let scoped = row
        .handback
        .as_ref()
        .and_then(HandbackOutcome::integrated)
        .map(|result| &result.handback);
    Ok(json!({
        "status": row.status.collect_status(),
        "settled": row.status.is_terminal(),
        "sessionId": row.session_id,
        "answer": row.answer.as_ref().or(row.answer_preview.as_ref()),
        "error": row.error,
        "failure": row.failure,
        "scopedHandback": scoped,
        "patch": row.patch,
    }))
}
