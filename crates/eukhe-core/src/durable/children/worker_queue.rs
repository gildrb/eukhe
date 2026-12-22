//! Main's durable assignment queue (`eukhe.workers`, with the hand-over
//! cursor and the pause state).
//!
//! One task runs per worker at a time. An assignment that is eligible for a
//! free worker starts in the commit that accepts it; one that waits is kept
//! in queue order (FIFO among assignments eligible for the same worker) with
//! a stable id. A free worker takes the oldest queued assignment it can run
//! in the same commit that frees it. The queue holds at most its configured
//! bound (`workerQueueBound`, default 64): at the bound an offer that cannot
//! start at once is refused, changing nothing.

use std::sync::Arc;

use eukhe_chord::context::Context;
use eukhe_chord::delta::Draft;
use eukhe_chord::json::to_json;
use eukhe_durable::documents::ConversationDoc;
use eukhe_durable::harness::types::{ToolExecutionApi, ToolExecutionApiExt};
use eukhe_durable::harness::Harness;
use eukhe_durable::session::{SessionError, SessionResult, TaskDefinitionRef, Tx};
use eukhe_durable::types::{ConversationId, LatestFork};
use serde::{Deserialize, Serialize};

use super::assign::{assign_in_tx, Assignment};
use super::depth::read_max_depth_override;
use super::notice::rlm_child_label;
use super::registry::{
  child_identity, tx_children, tx_put_row, ChildRow, ChildStatus, ChildrenState,
};
use super::requests::now_ms;
use super::task::{child_options, ChildTaskInput, ReportMode, TreeSpawn, CHILD_TASK_KIND};
use super::Children;
use crate::durable::autonomous::{conversation_of, open_doc, read_doc, write_doc};
use crate::durable::{v1_doc, Checkpoint};

/// Where a queued assignment runs when it reaches the front of the queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum QueueTarget {
  /// Any available worker.
  Any,
  /// A new worker, spawned when the queue reaches it.
  Fresh,
  /// The worker named `name` (or a new worker of that name when it does
  /// not exist yet).
  Worker { name: String },
}

/// One accepted assignment waiting for a worker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QueuedAssignment {
  pub(crate) id: u64,
  pub(crate) target: QueueTarget,
  pub(crate) assignment: Assignment,
  /// The request anchor of the offer, kept for a worker spawned later.
  pub(crate) anchor: String,
  /// The depth bound in force at the offer, kept for a worker spawned
  /// later.
  pub(crate) max_depth: u32,
  /// The worker model configured at the offer, kept for a worker spawned
  /// later.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) worker_model: Option<String>,
  /// The parent session identity a worker spawned later derives its
  /// child id from.
  pub(crate) parent_session_id: String,
}

/// Main's hand-over and queue state (`eukhe.workers` on the calling
/// conversation).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkersState {
  /// The newest user message (its entry id) handed to a worker or
  /// accepted into the queue.
  #[serde(default)]
  pub(crate) cursor: u64,
  /// The user paused the worker tree (`pause_workers`); a resume or a
  /// forward clears it.
  #[serde(default)]
  pub(crate) paused: bool,
  /// Accepted assignments waiting for a worker, in arrival order.
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub(crate) queue: Vec<QueuedAssignment>,
  /// The highest queue id ever assigned.
  #[serde(default)]
  pub(crate) next_id: u64,
}

pub(crate) static WORKERS_DOC: ConversationDoc<WorkersState> = v1_doc(
  "eukhe.workers",
  // A fork's messages were handed over by the conversation it forked.
  LatestFork::Current,
  Checkpoint::Default,
);

/// What one accepted assignment did.
pub(super) enum OfferOutcome {
  /// A worker started it at once.
  Assigned {
    name: String,
    task_id: u64,
    created: bool,
  },
  /// It waits in the queue at `position` (1-based) of `length`.
  Queued {
    position: usize,
    length: usize,
    target: QueueTarget,
  },
}

struct Dispatched {
  worker: String,
  task_id: u64,
  created: bool,
}

enum Plan {
  Assign { worker: String },
  Spawn { name: String },
}

/// The committed worker state of `conversation_id`.
///
/// # Errors
///
/// Document read failures.
pub(crate) async fn read_state(
  reader: &(impl eukhe_durable::types::DocumentReader + ?Sized),
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<WorkersState> {
  Ok(
    read_doc(reader, &WORKERS_DOC, conversation_id, cx)
      .await?
      .unwrap_or_default(),
  )
}

pub(super) async fn tx_state(
  tx: &Tx,
  conversation_id: ConversationId,
) -> SessionResult<(Draft, WorkersState)> {
  open_doc(tx, &WORKERS_DOC, conversation_id).await
}

pub(super) fn tx_write_state(draft: &Draft, state: &WorkersState) -> SessionResult<()> {
  write_doc(draft, state)
}

/// Inside a commit: the user's messages through `cursor` are handed
/// over. The cursor never moves backwards.
pub(super) async fn tx_hand_over(
  tx: &Tx,
  conversation_id: ConversationId,
  cursor: u64,
) -> SessionResult<()> {
  let (draft, mut state) = tx_state(tx, conversation_id).await?;
  if cursor > state.cursor {
    state.cursor = cursor;
    tx_write_state(&draft, &state)?;
  }
  Ok(())
}

/// Set the paused flag of the worker tree of `conversation_id`.
pub(super) async fn set_paused(
  harness: &Harness,
  conversation_id: ConversationId,
  paused: bool,
  cx: &Context,
) -> SessionResult<()> {
  conversation_of(harness, conversation_id, cx)
    .await?
    .commit(
      move |tx| async move {
        let (draft, mut state) = tx_state(&tx, conversation_id).await?;
        if state.paused != paused {
          state.paused = paused;
          tx_write_state(&draft, &state)?;
        }
        Ok(())
      },
      cx,
    )
    .await
}

/// Offer `assignment` to `target` on the calling conversation: start it on
/// an available worker, or keep it in the bounded queue. The hand-over
/// cursor moves in the commit that accepts the offer (whether it starts or
/// queues); a refusal changes nothing.
///
/// # Errors
///
/// The hand-over raced another assignment, the queue is full, the target
/// worker cannot be resolved, or the commit failed.
pub(super) async fn offer_assignment(
  children: &Arc<Children>,
  api: &Arc<dyn ToolExecutionApi>,
  target: QueueTarget,
  assignment: Assignment,
  expected_cursor: u64,
  cx: &Context,
) -> SessionResult<OfferOutcome> {
  let conversation_id = api.conversation_id();
  let harness = children.harness.require()?;
  let anchor = children.request_anchor(api.as_ref());
  let max_depth = read_max_depth_override(&harness, conversation_id, cx)
    .await?
    .unwrap_or(children.services.rlm_max_depth);
  let worker_model = children.services.settings.manager().get_worker_model();
  let queue_bound = children
    .services
    .settings
    .manager()
    .get_worker_queue_bound();
  let parent_session_id = children.services.parent_session_id.clone();
  let child_depth = children.services.rlm_depth + 1;
  let task = children.task.as_definition_ref();
  let forward_cursor = assignment.forward_cursor;
  api
    .commit(
      move |tx| async move {
        let (draft, mut state) = tx_state(&tx, conversation_id).await?;
        if state.cursor != expected_cursor {
          return Err(SessionError::error(
            "The user's messages changed during the hand-over; retry the worker assignment.",
          ));
        }
        let mut children_state = tx_children(&tx, conversation_id).await?;
        if let QueueTarget::Worker { name } = &target {
          let named = children_state.live().any(|row| &row.session_name == name);
          let named_worker = children_state
            .live()
            .any(|row| row.worker && &row.session_name == name);
          if named && !named_worker {
            return Err(SessionError::error(super::spawn::spawn_name_unavailable(
              name,
              child_depth,
            )));
          }
        }
        if !state.paused {
          dispatch_available(&tx, conversation_id, &task, &mut children_state, &mut state).await?;
        }
        let id = state
          .next_id
          .max(state.queue.iter().map(|item| item.id).max().unwrap_or(0))
          .saturating_add(1);
        state.next_id = id;
        let item = QueuedAssignment {
          id,
          target: target.clone(),
          assignment,
          anchor,
          max_depth,
          worker_model,
          parent_session_id,
        };
        let outcome = if state.paused {
          queue_item(&mut state, item, forward_cursor, queue_bound)?
        } else if let Some(plan) = plan_item(&item, &state.queue, &children_state) {
          let dispatched = apply_plan(
            &tx,
            conversation_id,
            &task,
            &mut children_state,
            &item,
            plan,
          )
          .await?;
          state.cursor = state.cursor.max(forward_cursor);
          OfferOutcome::Assigned {
            name: dispatched.worker,
            task_id: dispatched.task_id,
            created: dispatched.created,
          }
        } else {
          queue_item(&mut state, item, forward_cursor, queue_bound)?
        };
        tx_write_state(&draft, &state)?;
        Ok(outcome)
      },
      cx,
    )
    .await
}

fn queue_item(
  state: &mut WorkersState,
  item: QueuedAssignment,
  forward_cursor: u64,
  bound: usize,
) -> SessionResult<OfferOutcome> {
  if state.queue.len() >= bound {
    return Err(SessionError::error(queue_full_message(&item.target, bound)));
  }
  let target = item.target.clone();
  state.cursor = state.cursor.max(forward_cursor);
  state.queue.push(item);
  let length = state.queue.len();
  Ok(OfferOutcome::Queued {
    position: length,
    length,
    target,
  })
}

fn queue_full_message(target: &QueueTarget, bound: usize) -> String {
  let who = match target {
    QueueTarget::Any => "the next free worker".to_owned(),
    QueueTarget::Fresh => "a fresh worker".to_owned(),
    QueueTarget::Worker { name } => format!("worker \"{name}\""),
  };
  format!(
    "The worker queue is full ({bound} waiting, its declared bound): {who} has no room now. Wait for a worker's report or send context/redirect to the running work."
  )
}

/// A free worker takes the oldest queued assignment it can run, in the
/// same commit that freed it. Returns how many assignments started.
pub(super) async fn dispatch_after_worker(
  tx: &Tx,
  conversation_id: ConversationId,
  task: &Arc<dyn TaskDefinitionRef>,
) -> SessionResult<usize> {
  let (draft, mut state) = tx_state(tx, conversation_id).await?;
  if state.paused || state.queue.is_empty() {
    return Ok(0);
  }
  let mut children_state = tx_children(tx, conversation_id).await?;
  let dispatched =
    dispatch_available(tx, conversation_id, task, &mut children_state, &mut state).await?;
  if dispatched > 0 {
    tx_write_state(&draft, &state)?;
  }
  Ok(dispatched)
}

/// Dispatch the queue of `conversation_id` in its own commit (resume,
/// restart, deletion recovery). Returns how many assignments started.
///
/// # Errors
///
/// The child task definition is missing, the conversation is gone, or the
/// commit failed.
pub(crate) async fn dispatch_queued(
  harness: &Harness,
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<usize> {
  let state = read_state(harness, conversation_id, cx).await?;
  if state.paused || state.queue.is_empty() {
    return Ok(0);
  }
  let task = harness
    .task_definition(CHILD_TASK_KIND)
    .ok_or_else(|| SessionError::error(format!("{CHILD_TASK_KIND} is not defined")))?
    .as_definition_ref();
  let conversation = conversation_of(harness, conversation_id, cx).await?;
  conversation
    .commit(
      move |tx| async move { dispatch_after_worker(&tx, conversation_id, &task).await },
      cx,
    )
    .await
}

async fn dispatch_available(
  tx: &Tx,
  conversation_id: ConversationId,
  task: &Arc<dyn TaskDefinitionRef>,
  children: &mut ChildrenState,
  state: &mut WorkersState,
) -> SessionResult<usize> {
  let mut count = 0;
  while let Some((index, plan)) = state
    .queue
    .iter()
    .enumerate()
    .find_map(|(index, item)| plan_item(item, &state.queue, children).map(|plan| (index, plan)))
  {
    let item = state.queue.remove(index);
    apply_plan(tx, conversation_id, task, children, &item, plan).await?;
    count += 1;
  }
  Ok(count)
}

fn plan_item(
  item: &QueuedAssignment,
  queue: &[QueuedAssignment],
  children: &ChildrenState,
) -> Option<Plan> {
  let live_workers: Vec<&ChildRow> = children.live().filter(|row| row.worker).collect();
  match &item.target {
    QueueTarget::Any => {
      if let Some(row) = pick_available_worker(&live_workers, queue) {
        return Some(Plan::Assign {
          worker: row.session_name.clone(),
        });
      }
      if live_workers.is_empty() {
        return Some(Plan::Spawn {
          name: fresh_worker_name(children),
        });
      }
      None
    }
    QueueTarget::Fresh => Some(Plan::Spawn {
      name: fresh_worker_name(children),
    }),
    QueueTarget::Worker { name } => {
      if let Some(row) = live_workers.iter().find(|row| &row.session_name == name) {
        return row.available().then(|| Plan::Assign {
          worker: row.session_name.clone(),
        });
      }
      if children.live().any(|row| &row.session_name == name) {
        return None;
      }
      Some(Plan::Spawn { name: name.clone() })
    }
  }
}

fn pick_available_worker<'a>(
  workers: &[&'a ChildRow],
  queue: &[QueuedAssignment],
) -> Option<&'a ChildRow> {
  workers
    .iter()
    .copied()
    .filter(|row| row.available())
    .min_by_key(|row| {
      let targeted = queue
        .iter()
        .filter(|item| {
          matches!(
            &item.target,
            QueueTarget::Worker { name } if name == &row.session_name
          )
        })
        .count();
      (targeted, row.task_id)
    })
}

fn fresh_worker_name(children: &ChildrenState) -> String {
  let names: Vec<&str> = children
    .live()
    .map(|row| row.session_name.as_str())
    .collect();
  if !names.contains(&"worker") {
    return "worker".to_owned();
  }
  let last = u32::try_from(names.len())
    .unwrap_or(u32::MAX)
    .saturating_add(2);
  (2..=last)
    .map(|n| format!("worker-{n}"))
    .find(|name| !names.contains(&name.as_str()))
    .unwrap_or_else(|| "worker".to_owned())
}

async fn apply_plan(
  tx: &Tx,
  conversation_id: ConversationId,
  task: &Arc<dyn TaskDefinitionRef>,
  children: &mut ChildrenState,
  item: &QueuedAssignment,
  plan: Plan,
) -> SessionResult<Dispatched> {
  match plan {
    Plan::Assign { worker } => {
      let row = children
        .children
        .values_mut()
        .find(|row| row.worker && row.session_name == worker && row.available())
        .ok_or_else(|| {
          SessionError::error(format!("worker \"{worker}\" is no longer available"))
        })?;
      let task_id = assign_in_tx(
        tx,
        conversation_id,
        Arc::clone(task),
        row,
        &item.assignment,
        &item.anchor,
        item.max_depth,
      )
      .await?;
      tx_put_row(tx, conversation_id, row).await?;
      Ok(Dispatched {
        worker,
        task_id: task_id.get(),
        created: false,
      })
    }
    Plan::Spawn { name } => {
      let input = ChildTaskInput {
        prompt: item.assignment.prompt.clone(),
        model: item.worker_model.clone(),
        thinking: None,
        spawned_by_request_id: Some(item.anchor.clone()),
        max_depth: Some(item.max_depth),
        tree: Some(TreeSpawn::root()),
        owed: None,
        report: ReportMode::Inbox,
        child: None,
        kind: item.assignment.kind,
        details: Some(item.assignment.details_on(&name)),
        user_entries: item.assignment.user_entries.clone(),
        worker: true,
        accept: None,
        items: item.assignment.items.clone(),
        queue_target: Some(item.target.clone()),
      };
      let task_id = tx
        .create_task(
          Arc::clone(task),
          to_json(&input)?,
          child_options(conversation_id),
        )
        .await?;
      let identity = child_identity(&item.parent_session_id, task_id);
      let row = ChildRow {
        task_id: task_id.get(),
        rlm_child_id: identity.rlm_child_id,
        session_id: identity.session_id,
        session_name: name.clone(),
        label: rlm_child_label(&input.prompt),
        started_at: now_ms(),
        status: ChildStatus::Spawning,
        active_session_id: None,
        session_dir: None,
        model: None,
        answer_preview: None,
        error: None,
        failure: None,
        replied_since_task: false,
        deletion: None,
        settled: false,
        read: false,
        report_submission: None,
        usage: None,
        progress: None,
        reporter: None,
        handback: None,
        phase: None,
        answer: None,
        task: None,
        worker: true,
        acceptance: None,
        patch: None,
        stopped: None,
      };
      tx_put_row(tx, conversation_id, &row).await?;
      children.children.insert(task_id.to_string(), row);
      Ok(Dispatched {
        worker: name,
        task_id: task_id.get(),
        created: true,
      })
    }
  }
}

/// A queued worker task whose host spawn failed returns its assignment to
/// the front of the queue under its original target, so an accepted
/// assignment is never lost. Recovery puts it back even if racing offers
/// filled the queue meanwhile; new offers stay refused until it drains
/// below the bound.
pub(super) async fn requeue_failed_spawn(
  tx: &Tx,
  conversation_id: ConversationId,
  input: &ChildTaskInput,
  parent_session_id: &str,
  max_depth: u32,
) -> SessionResult<()> {
  let Some(target) = input.queue_target.clone() else {
    return Ok(());
  };
  let (draft, mut state) = tx_state(tx, conversation_id).await?;
  let id = state
    .next_id
    .max(state.queue.iter().map(|item| item.id).max().unwrap_or(0))
    .saturating_add(1);
  state.next_id = id;
  let item = QueuedAssignment {
    id,
    target,
    assignment: Assignment {
      prompt: input.prompt.clone(),
      kind: input.kind,
      details: input.details.clone().unwrap_or_default(),
      user_entries: input.user_entries.clone(),
      forward_cursor: 0,
      items: input.items.clone(),
    },
    anchor: input.spawned_by_request_id.clone().unwrap_or_default(),
    max_depth: input.max_depth.unwrap_or(max_depth),
    worker_model: input.model.clone(),
    parent_session_id: parent_session_id.to_owned(),
  };
  state.queue.insert(0, item);
  tx_write_state(&draft, &state)?;
  Ok(())
}

/// When the worker row `worker_name` is deleted, queued assignments pinned
/// to that name become free for any worker; nothing accepted is dropped.
pub(super) async fn retarget_deleted(
  tx: &Tx,
  conversation_id: ConversationId,
  worker_name: &str,
) -> SessionResult<bool> {
  let (draft, mut state) = tx_state(tx, conversation_id).await?;
  let mut changed = false;
  for item in &mut state.queue {
    if matches!(
      &item.target,
      QueueTarget::Worker { name } if name == worker_name
    ) {
      item.target = QueueTarget::Any;
      changed = true;
    }
  }
  if changed {
    tx_write_state(&draft, &state)?;
  }
  Ok(changed)
}

#[cfg(test)]
mod tests {
  use eukhe_chord::json::{from_json, JsonValue};

  use super::*;

  const DEFAULT_WORKER_QUEUE_BOUND: usize = 64;

  fn assignment(prompt: &str) -> Assignment {
    Assignment {
      prompt: prompt.to_owned(),
      kind: super::super::host::ChildMessageKind::Task,
      details: serde_json::Map::new(),
      user_entries: Vec::new(),
      forward_cursor: 0,
      items: Vec::new(),
    }
  }

  fn worker_row(name: &str, task_id: u64, available: bool) -> ChildRow {
    ChildRow {
      task_id,
      rlm_child_id: format!("sub-{task_id}"),
      session_id: format!("session-{task_id}"),
      session_name: name.to_owned(),
      label: name.to_owned(),
      started_at: 0.0,
      status: if available {
        ChildStatus::Done
      } else {
        ChildStatus::Running
      },
      active_session_id: None,
      session_dir: None,
      model: None,
      answer_preview: None,
      error: None,
      failure: None,
      replied_since_task: false,
      deletion: None,
      settled: available,
      read: false,
      report_submission: None,
      usage: None,
      progress: None,
      reporter: None,
      handback: None,
      phase: None,
      answer: None,
      task: None,
      worker: true,
      acceptance: None,
      patch: None,
      stopped: None,
    }
  }

  fn queued(id: u64, target: QueueTarget) -> QueuedAssignment {
    QueuedAssignment {
      id,
      target,
      assignment: assignment("wait"),
      anchor: "call-1".to_owned(),
      max_depth: 2,
      worker_model: None,
      parent_session_id: "parent-session".to_owned(),
    }
  }

  #[test]
  fn a_fresh_worker_name_skips_live_names_and_starts_at_worker() {
    let children = ChildrenState {
      children: [("1".to_owned(), worker_row("worker", 1, false))]
        .into_iter()
        .collect(),
    };
    assert_eq!(fresh_worker_name(&children), "worker-2");
  }

  #[test]
  fn any_worker_choice_takes_the_least_targeted_then_the_lowest_id() {
    let first = worker_row("worker", 1, true);
    let second = worker_row("worker-2", 2, true);
    let busy = worker_row("worker-3", 3, false);
    let workers = [&first, &second, &busy];
    let targeted_twice: Vec<QueuedAssignment> = (1..=2)
      .map(|id| {
        queued(
          id,
          QueueTarget::Worker {
            name: "worker".to_owned(),
          },
        )
      })
      .collect();
    assert_eq!(
      pick_available_worker(&workers, &targeted_twice).map(|row| row.session_name.as_str()),
      Some("worker-2")
    );
    assert_eq!(
      pick_available_worker(&workers, &[]).map(|row| row.session_name.as_str()),
      Some("worker")
    );
  }

  #[test]
  fn a_queued_assignment_is_serialized_with_its_target_and_details() {
    let item = QueuedAssignment {
      id: 7,
      target: QueueTarget::Worker {
        name: "worker".to_owned(),
      },
      assignment: assignment("ship it"),
      anchor: "call-1".to_owned(),
      max_depth: 2,
      worker_model: Some("faux/faux-1".to_owned()),
      parent_session_id: "parent-session".to_owned(),
    };
    let state = WorkersState {
      cursor: 3,
      paused: false,
      queue: vec![item],
      next_id: 7,
    };
    let encoded = JsonValue::from(serde_json::to_value(&state).unwrap());
    let decoded: WorkersState = from_json(&encoded).unwrap();
    assert_eq!(decoded, state);
  }

  #[test]
  fn a_configured_bound_limits_the_waiting_queue() {
    let mut state = WorkersState::default();
    assert!(queue_item(&mut state, queued(1, QueueTarget::Any), 0, 0).is_err());
    assert_eq!(state.queue.len(), 0);
    assert!(queue_item(&mut state, queued(1, QueueTarget::Any), 0, 1).is_ok());
    let before = state.clone();
    assert!(queue_item(&mut state, queued(2, QueueTarget::Any), 0, 1).is_err());
    assert_eq!(state, before);
  }

  #[test]
  fn a_full_queue_refuses_an_assignment_without_changing_the_queue() {
    let mut state = WorkersState {
      cursor: 1,
      paused: false,
      queue: (1..=u64::try_from(DEFAULT_WORKER_QUEUE_BOUND).unwrap())
        .map(|id| queued(id, QueueTarget::Any))
        .collect(),
      next_id: u64::try_from(DEFAULT_WORKER_QUEUE_BOUND).unwrap(),
    };
    let before = state.clone();
    let refused = queue_item(
      &mut state,
      queued(before.next_id + 1, QueueTarget::Any),
      9,
      DEFAULT_WORKER_QUEUE_BOUND,
    );
    assert!(refused.is_err());
    assert_eq!(state, before);
  }
}
