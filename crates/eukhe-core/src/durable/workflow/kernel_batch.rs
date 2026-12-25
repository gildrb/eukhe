//! Writing batches for kernel callers (the factory executor), under the
//! same rules as a workflow's writing `agent()` calls ([`super::batch`]):
//! each agent names its files; the harness builds the balanced tree and
//! runs its integrators. The caller does the session's IO itself
//! (`rlm.tree_facts`, `rlm.run`, `rlm.answer`); these requests keep the batch:
//! - `tree.batch {key, facts, agents: [{scope}]}`: admit the agents as one
//!   batch, all or none; `{key, leaves: [{kwargs, head}]}`: per-agent spawn
//!   kwargs (`node`, `budget`) and the task line that names its files;
//! - `tree.batch_end {key, ordinal, state}`: record agent `ordinal`'s end
//!   from its settled `rlm.answer` state; `{conflicts, settled}`;
//! - `tree.batch_drop {key}`: drop a batch before any child starts.

use std::sync::Arc;

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_durable::harness::Conversation;
use eukhe_durable::session::SessionError;
use futures::FutureExt;
use serde_json::{json, Value};

use super::batch::{crown, place, Outcome, NEEDS_FILES};
use super::batch_doc::{tx_batches, tx_end, tx_put_batch, tx_remove_batch};
use super::globals::{access_line, Access};
use super::tree;
use crate::durable::deps::{HarnessCell, HostCall, HostCallHandler, HostRequestRegistry};
use crate::kernel::cancellation::AbortSignal;

struct Services {
  harness: HarnessCell,
  answer: Option<HostCallHandler>,
}

impl Services {
  fn conversation(&self) -> anyhow::Result<Conversation> {
    self
      .harness
      .root()
      .ok_or_else(|| anyhow::anyhow!("Harness is closed"))
  }
}

/// The scopes of a `tree.batch` request's agents, in order.
fn scopes(data: &Value) -> anyhow::Result<Vec<Vec<String>>> {
  let Some(agents) = data
    .get("agents")
    .and_then(Value::as_array)
    .filter(|agents| !agents.is_empty())
  else {
    return Err(anyhow::anyhow!(
      "tree.batch: agents must be a non-empty list"
    ));
  };
  agents
    .iter()
    .map(|agent| {
      agent
        .get("scope")
        .and_then(|scope| tree::scope(scope, |path| path))
        .ok_or_else(|| anyhow::anyhow!(NEEDS_FILES))
    })
    .collect()
}

/// The batch key of a kernel caller's `key`.
fn batch_key(data: &Value) -> anyhow::Result<String> {
  data
    .get("key")
    .and_then(Value::as_str)
    .filter(|key| !key.is_empty())
    .map(|key| format!("kernel:{key}"))
    .ok_or_else(|| anyhow::anyhow!("tree.batch: key must be a non-empty string"))
}

/// `tree.batch`: see the module doc.
async fn admit(services: Arc<Services>, call: HostCall) -> anyhow::Result<Value> {
  let conversation = services.conversation()?;
  let key = batch_key(&call.data)?;
  let scopes = scopes(&call.data)?;
  let facts = tree::facts(call.data.get("facts").unwrap_or(&Value::Null))?;
  let agents: Vec<(u32, Vec<String>)> = (1..).zip(scopes.iter().cloned()).collect();
  let conversation_id = conversation.id();
  let stored = key.clone();
  let signal = call.signal;
  let batch = conversation
    .commit(
      move |tx| async move {
        let batches = tx_batches(&tx, conversation_id).await?;
        if batches.batches.contains_key(&stored) {
          return Ok(Err(format!("tree.batch: batch {stored} exists")));
        }
        if signal.as_ref().is_some_and(AbortSignal::is_aborted) {
          return Err(SessionError::error("tree.batch: admission cancelled"));
        }
        let batch = match batches.admit(&facts, &agents) {
          Ok(batch) => batch,
          Err(refusal) => return Ok(Err(refusal.to_string())),
        };
        tx_put_batch(&tx, conversation_id, &stored, &batch).await?;
        Ok(Ok(batch))
      },
      &BACKGROUND_CONTEXT,
    )
    .await?
    .map_err(anyhow::Error::msg)?;
  let crowned = crown(&batch)?;
  let leaves = (1_u32..)
    .zip(scopes)
    .map(|(ordinal, scope)| {
      let Some(leaf) = place(&batch, &crowned, ordinal) else {
        return Err(::core::convert::Into::into(anyhow::anyhow!(
          "tree.batch: agent {ordinal} has no place"
        )));
      };
      Ok(json!({
          "kwargs": tree::leaf_kwargs(&batch, &leaf),
          "head": access_line(&Access::Writes(scope)),
      }))
    })
    .collect::<anyhow::Result<Vec<_>>>()?;
  Ok(json!({ "key": key, "leaves": leaves }))
}

/// `tree.batch_end`: see the module doc.
async fn end(services: Arc<Services>, call: HostCall) -> anyhow::Result<Value> {
  let conversation = services.conversation()?;
  let key = batch_key(&call.data)?;
  let Some(ordinal) = call
    .data
    .get("ordinal")
    .and_then(Value::as_u64)
    .and_then(|ordinal| u32::try_from(ordinal).ok())
  else {
    return Err(::core::convert::Into::into(anyhow::anyhow!(
      "tree.batch_end: ordinal must be a whole number"
    )));
  };
  let state = call.data.get("state").unwrap_or(&Value::Null);
  if state.get("settled") != Some(&Value::Bool(true)) {
    anyhow::bail!("tree.batch_end: agent {ordinal} has not settled");
  }
  // A background factory reads for its session, never for a tool call
  // that happens to be active now. Re-read named children before releasing
  // their files; a caller's old snapshot is not proof they have settled.
  let state = match state.get("sessionId").and_then(Value::as_str) {
    Some(session_id) => {
      let Some(answer) = services.answer.as_ref() else {
        return Err(::core::convert::Into::into(anyhow::anyhow!(
          "tree.batch_end: rlm.answer is not registered"
        )));
      };
      answer(HostCall {
        data: json!({ "target": session_id }),
        cell_source_code: None,
        call: None,
        signal: None,
      })
      .await?
    }
    // The factory sends this only for an unstarted leaf, or after the
    // child's deletion succeeded. Neither path has a hand-back to apply.
    None if state.get("status").and_then(Value::as_str) == Some("cancelled") => {
      json!({ "settled": true, "status": "cancelled" })
    }
    None => anyhow::bail!("tree.batch_end: a child state must name its sessionId"),
  };
  if state.get("settled") != Some(&Value::Bool(true)) {
    anyhow::bail!("tree.batch_end: agent {ordinal} has not settled");
  }
  let outcome = if state.get("status").and_then(Value::as_str) == Some("done") {
    Outcome::Finished
  } else {
    Outcome::Failed
  };
  let tree::Written { patch, conflicts } = tree::written(&state);
  let conversation_id = conversation.id();
  let settled = conversation
    .commit(
      move |tx| async move { tx_end(&tx, conversation_id, &key, ordinal, outcome, patch).await },
      &BACKGROUND_CONTEXT,
    )
    .await?;
  Ok(json!({ "conflicts": conflicts, "settled": settled }))
}

/// `tree.batch_drop`: see the module doc.
async fn drop_batch(services: Arc<Services>, call: HostCall) -> anyhow::Result<Value> {
  let conversation = services.conversation()?;
  let key = batch_key(&call.data)?;
  let conversation_id = conversation.id();
  conversation
    .commit(
      move |tx| async move { tx_remove_batch(&tx, conversation_id, &key).await },
      &BACKGROUND_CONTEXT,
    )
    .await?;
  Ok(Value::Null)
}

/// Register `tree.batch`, `tree.batch_end` and `tree.batch_drop` onto
/// `registry`.
pub(super) fn register(registry: &HostRequestRegistry, harness: &HarnessCell) {
  let services = Arc::new(Services {
    harness: harness.clone(),
    answer: registry.get("rlm.answer"),
  });
  let admitting = Arc::clone(&services);
  registry.register(
    "tree.batch",
    Arc::new(move |call: HostCall| admit(Arc::clone(&admitting), call).boxed()),
  );
  let ending = Arc::clone(&services);
  registry.register(
    "tree.batch_end",
    Arc::new(move |call: HostCall| end(Arc::clone(&ending), call).boxed()),
  );
  registry.register(
    "tree.batch_drop",
    Arc::new(move |call: HostCall| drop_batch(Arc::clone(&services), call).boxed()),
  );
}

#[cfg(test)]
mod tests;
