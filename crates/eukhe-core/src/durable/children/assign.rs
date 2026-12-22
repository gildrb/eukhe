use std::sync::Arc;

use eukhe_chord::json::to_json;
use eukhe_durable::harness::types::{ToolExecutionApi, ToolExecutionApiExt};
use eukhe_durable::session::{SessionError, SessionResult, TaskDefinitionRef, Tx};
use eukhe_durable::types::{ConversationId, TaskId};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::host::ChildMessageKind;
use super::notice::rlm_child_label;
use super::registry::{resolve, tx_children, tx_put_row, ChildRow, ChildStatus, Resolved};
use super::requests::cx;
use super::task::{child_options, ChildTaskInput, ReportMode, TreeSpawn};
use super::Children;

/// One re-task: the prompt, what it is to the child, its base row details
/// (without the assigned worker name), and main's user entries it hands over.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Assignment {
  pub(super) prompt: String,
  #[serde(default)]
  pub(super) kind: ChildMessageKind,
  #[serde(default)]
  pub(super) details: Map<String, Value>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub(super) user_entries: Vec<u64>,
  #[serde(default)]
  pub(super) forward_cursor: u64,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub(super) items: Vec<String>,
}

impl Assignment {
  pub(super) fn details_on(&self, worker: &str) -> Map<String, Value> {
    let mut details = self.details.clone();
    details.insert("worker".to_owned(), Value::from(worker));
    details
  }
}

impl Children {
  /// A spawn or re-task anchors to the parent's in-flight model request;
  /// the tool call id stands in without a recorder.
  pub(super) fn request_anchor(&self, api: &dyn ToolExecutionApi) -> String {
    self
      .services
      .semantic_edges
      .as_ref()
      .and_then(|recorder| recorder.last_turn_request_id())
      .unwrap_or_else(|| api.call_id().to_owned())
  }
}

fn child_busy(name: &str) -> String {
  format!("Agent \"{name}\" is still on its task: wait for its report, or send context or a redirect to the running work")
}

/// The input of a re-task on `row`, starting at its prompt phase.
pub(super) fn retask_input(
  row: &ChildRow,
  assignment: &Assignment,
  anchor: &str,
  max_depth: u32,
) -> ChildTaskInput {
  ChildTaskInput {
    prompt: assignment.prompt.clone(),
    model: None,
    thinking: None,
    spawned_by_request_id: Some(anchor.to_owned()),
    max_depth: Some(max_depth),
    tree: row.worker.then(TreeSpawn::root),
    owed: None,
    report: ReportMode::Inbox,
    child: Some(row.task_id),
    kind: assignment.kind,
    details: Some(assignment.details_on(&row.session_name)),
    user_entries: assignment.user_entries.clone(),
    worker: row.worker,
    accept: None,
    items: assignment.items.clone(),
    queue_target: None,
  }
}

/// Reset the per-task fields of `row` for the task `task_id`.
pub(super) fn begin_task(row: &mut ChildRow, task_id: TaskId, prompt: &str) {
  row.status = ChildStatus::Running;
  row.task = Some(task_id.get());
  row.settled = false;
  row.replied_since_task = false;
  row.reporter = None;
  row.error = None;
  row.failure = None;
  row.answer_preview = None;
  row.answer = None;
  row.read = false;
  row.report_submission = None;
  row.stopped = None;
  row.patch = None;
  row.handback = None;
  row.acceptance = None;
  row.label = rlm_child_label(prompt);
}

/// Create the child task of `assignment` on `row` inside a commit.
pub(super) async fn assign_in_tx(
  tx: &Tx,
  conversation_id: ConversationId,
  task: Arc<dyn TaskDefinitionRef>,
  row: &mut ChildRow,
  assignment: &Assignment,
  anchor: &str,
  max_depth: u32,
) -> SessionResult<TaskId> {
  let input = retask_input(row, assignment, anchor, max_depth);
  let task_id = tx
    .create_task(task, to_json(&input)?, child_options(conversation_id))
    .await?;
  begin_task(row, task_id, &assignment.prompt);
  Ok(task_id)
}

/// Start a new watched task on the live child `target` selects; the child
/// must be available.
pub(super) async fn assign(
  children: &Children,
  api: &Arc<dyn ToolExecutionApi>,
  target: String,
  assignment: Assignment,
) -> SessionResult<u64> {
  let task = children.task.as_definition_ref();
  let conversation_id = api.conversation_id();
  let max_depth = children.services.rlm_max_depth;
  let spawned_by_request_id = children.request_anchor(api.as_ref());
  api
    .commit(
      move |tx| async move {
        let state = tx_children(&tx, conversation_id).await?;
        let mut row = match resolve(state.live(), &target) {
          Resolved::One(row) => row.clone(),
          Resolved::None => {
            return Err(SessionError::error(format!(
              "No direct agent matches \"{target}\" in this session"
            )))
          }
          Resolved::Ambiguous => {
            return Err(SessionError::error(format!(
              "Agent selector \"{target}\" is ambiguous in this session"
            )))
          }
        };
        if !row.available() {
          return Err(SessionError::error(child_busy(&row.session_name)));
        }
        let task_id = assign_in_tx(
          &tx,
          conversation_id,
          task,
          &mut row,
          &assignment,
          &spawned_by_request_id,
          max_depth,
        )
        .await?;
        tx_put_row(&tx, conversation_id, &row).await?;
        super::worker_queue::tx_hand_over(&tx, conversation_id, assignment.forward_cursor).await?;
        Ok(task_id.get())
      },
      &cx(),
    )
    .await
}
