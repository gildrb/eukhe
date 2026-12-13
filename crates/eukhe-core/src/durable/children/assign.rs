//! Re-task an existing child (`assign`): a new `eukhe.rlm.child` task on
//! the child of an earlier spawn. It skips the spawn and starts at the
//! prompt; its own task id names the prompt's idempotency key and its
//! report's request ids (`rlm:{task}:report:{n}`), so a second task's
//! report never collides with the first's, and its watch arms the stall
//! clock for this task only. Between tasks no task watches the child: an
//! idle child is not stalled.

use std::sync::Arc;

use eukhe_chord::json::to_json;
use eukhe_durable::harness::types::{ToolExecutionApi, ToolExecutionApiExt};
use eukhe_durable::session::{SessionError, SessionResult};
use serde_json::{Map, Value};

use super::host::ChildMessageKind;
use super::notice::rlm_child_label;
use super::registry::{resolve, tx_children, tx_put_row, ChildStatus, Resolved};
use super::requests::cx;
use super::spawn::root_running;
use super::task::{child_options, ChildTaskInput, ReportMode, TreeSpawn};
use super::Children;

/// One re-task: the prompt, what it is to the child, its row details, and
/// main's user entries it hands over (their images go along).
pub(crate) struct Assignment {
    pub(crate) prompt: String,
    pub(crate) kind: ChildMessageKind,
    pub(crate) details: Map<String, Value>,
    pub(crate) user_entries: Vec<u64>,
    pub(crate) forward_cursor: u64,
    /// The items of the task's work list; they replace the child's earlier
    /// list. The child's account (`rlm.items`) stays: an item id it
    /// accounted for in an earlier task keeps that account.
    pub(crate) items: Vec<String>,
}

impl Children {
    /// A spawn or re-task anchors to the parent's in-flight model request;
    /// the tool call id stands in without a recorder.
    pub(super) fn request_anchor(&self, api: &dyn ToolExecutionApi) -> String {
        self.services
            .semantic_edges
            .as_ref()
            .and_then(|recorder| recorder.last_turn_request_id())
            .unwrap_or_else(|| api.call_id().to_owned())
    }
}

/// The refusal for a child whose task is still running or owes its
/// report.
pub(crate) fn child_busy(name: &str) -> String {
    format!("Agent \"{name}\" is still on its task: wait for its report, or send context or a redirect to the running work")
}

/// Start a new watched task on the live child `target` selects in the
/// calling tool's conversation; answers the new task's id. The child must
/// be settled (no task running, no report owed): a busy child refuses.
/// The row's re-task fields, and main's hand-over of the user messages
/// the task carries (`forward_cursor`), land in the commit that admits
/// the task.
///
/// # Errors
///
/// No or an ambiguous child, a busy child, or a failed commit.
pub(crate) async fn assign(
    children: &Children,
    api: &Arc<dyn ToolExecutionApi>,
    target: String,
    assignment: Assignment,
) -> SessionResult<u64> {
    let task = children.task.as_definition_ref();
    let conversation_id = api.conversation_id();
    let max_depth = children.services.rlm_max_depth;
    let spawned_by_request_id = children.request_anchor(api.as_ref());
    api.commit(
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
            if !row.idle() {
                return Err(SessionError::error(child_busy(&row.session_name)));
            }
            // A worker is the agent tree's root: one runs at a time.
            if let Some(root) = row.worker.then(|| state.running_root()).flatten() {
                return Err(SessionError::error(root_running(&root.session_name)));
            }
            let label = rlm_child_label(&assignment.prompt);
            let input = ChildTaskInput {
                prompt: assignment.prompt,
                model: None,
                thinking: None,
                spawned_by_request_id: Some(spawned_by_request_id),
                max_depth: Some(max_depth),
                tree: row.worker.then(TreeSpawn::root),
                owed: None,
                report: ReportMode::Inbox,
                child: Some(row.task_id),
                kind: assignment.kind,
                details: Some(assignment.details),
                user_entries: assignment.user_entries,
                worker: row.worker,
                accept: None,
                items: assignment.items,
            };
            let task_id = tx
                .create_task(task, to_json(&input)?, child_options(conversation_id))
                .await?;
            row.status = ChildStatus::Running;
            row.task = Some(task_id.get());
            row.settled = false;
            row.replied_since_task = false;
            row.reporter = None;
            row.error = None;
            row.failure = None;
            row.answer_preview = None;
            row.answer = None;
            row.label = label;
            tx_put_row(&tx, conversation_id, &row).await?;
            super::worker::tx_hand_over(&tx, conversation_id, assignment.forward_cursor).await?;
            Ok(task_id.get())
        },
        &cx(),
    )
    .await
}
