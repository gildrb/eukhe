use eukhe_chord::context::Context;
use eukhe_durable::harness::Harness;
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::{ConversationId, DocumentReader};

use super::host::RlmSubagentHost;
use super::registry::{read_children, tx_children, tx_put_row, ChildRow};
use super::requests::{abort_tasks, commit, delete_child_row, entry, now_ms};
use super::wire::RlmSubagentEntry;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteChildOutcome {
  Deleted(Box<RlmSubagentEntry>),
  Running,
  NotFound,
}

/// # Errors
pub async fn delete_inactive_child(
  harness: &Harness,
  host: &dyn RlmSubagentHost,
  conversation_id: ConversationId,
  target: &str,
  cx: &Context,
) -> anyhow::Result<DeleteChildOutcome> {
  let state = read_children(harness, conversation_id, cx).await?;
  match state.select(target, "subagent")? {
    None => return Ok(DeleteChildOutcome::NotFound),
    Some(row) if !row.settled() => return Ok(DeleteChildOutcome::Running),
    Some(_) => {}
  }
  let result = delete_child_row(harness, host, conversation_id, target, cx).await?;
  Ok(DeleteChildOutcome::Deleted(Box::new(result.subagent)))
}

/// # Errors
pub async fn cancel_tree(
  harness: &Harness,
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<()> {
  let state = read_children(harness, conversation_id, cx).await?;
  let running = state
    .live()
    .filter(|row| !row.worker && !row.status().is_terminal());
  for row in running {
    harness.abort_task(row.live_task(), cx).await?;
  }
  Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RlmChildRecord {
  pub entry: RlmSubagentEntry,
  pub run_status: &'static str,
  pub model: Option<String>,
  pub settled: bool,
}

impl RlmChildRecord {
  fn of(row: &ChildRow, now: f64) -> Self {
    Self {
      entry: entry(row, None, now),
      run_status: row.run.collect_status(),
      model: row.model.clone(),
      settled: row.settled(),
    }
  }
}

/// # Errors
pub async fn list_children(
  reader: &(impl DocumentReader + ?Sized),
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<Vec<RlmChildRecord>> {
  let state = read_children(reader, conversation_id, cx).await?;
  let now = now_ms();
  Ok(
    state
      .live()
      .map(|row| RlmChildRecord::of(row, now))
      .collect(),
  )
}

/// # Errors
pub async fn find_child(
  reader: &(impl DocumentReader + ?Sized),
  conversation_id: ConversationId,
  target: &str,
  cx: &Context,
) -> anyhow::Result<Option<RlmChildRecord>> {
  let state = read_children(reader, conversation_id, cx).await?;
  let row = state.select(target, "subagent")?;
  Ok(row.map(|row| RlmChildRecord::of(row, now_ms())))
}

/// # Errors
pub async fn cancel_child(
  harness: &Harness,
  conversation_id: ConversationId,
  target: &str,
  cx: &Context,
) -> anyhow::Result<Option<RlmSubagentEntry>> {
  let state = read_children(harness, conversation_id, cx).await?;
  let Some(row) = state
    .select(target, "subagent")?
    .filter(|row| !row.settled())
  else {
    return Ok(None);
  };
  abort_tasks(harness, &[row.live_task()], cx).await?;
  let after = read_children(harness, conversation_id, cx).await?;
  let row = after.children.get(&row.task_id.to_string()).unwrap_or(row);
  Ok(Some(entry(row, None, now_ms())))
}

/// # Errors
pub async fn mark_child_replied(
  harness: &Harness,
  conversation_id: ConversationId,
  sender_ids: Vec<String>,
) -> anyhow::Result<bool> {
  commit(harness, conversation_id, move |tx| async move {
    let state = tx_children(&tx, conversation_id).await?;
    let Some(mut row) = state
      .children
      .into_values()
      .filter(|row| !row.is_deleted() && !row.settled())
      .find(|row| sender_ids.iter().any(|id| row.matches_id(id)))
    else {
      return Ok(false);
    };
    if !row.replied_since_task {
      row.replied_since_task = true;
      tx_put_row(&tx, conversation_id, &row).await?;
    }
    Ok(true)
  })
  .await
}
