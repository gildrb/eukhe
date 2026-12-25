//! Workflow tree facts, scope ownership, budget allocation and handback.

use std::path::PathBuf;

use eukhe_bend::rules::agent_tree::{Lim, Patch};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::batch::{Batch, LeafPlace, Limit, Room};

/// A writing scope has at least one path and no blank paths. Script calls
/// trim them; kernel callers retain the original spelling in the task line.
pub(super) fn scope(value: &Value, spelling: impl Fn(&str) -> &str) -> Option<Vec<String>> {
  let paths = value.as_array().filter(|paths| !paths.is_empty())?;
  paths
    .iter()
    .map(|path| {
      let path = path.as_str().filter(|path| !path.trim().is_empty())?;
      Some(spelling(path).to_owned())
    })
    .collect()
}

/// The session's write scope and the room a new batch gets in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Facts {
  pub(crate) write_scope: Vec<String>,
  /// The session's workspace root, for resolving absolute scope paths.
  pub(crate) cwd: Option<PathBuf>,
  pub(crate) room: Room,
}

/// Why a facts reply does not read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("rlm.tree_facts: {0}")]
pub(crate) struct FactsError(&'static str);

/// The facts of an `rlm.tree_facts` reply. The batch's root sits one
/// level below the session; its limit is the session's free less the
/// tenth the session keeps for itself.
///
/// # Errors
///
/// A missing or mistyped field.
pub(crate) fn facts(reply: &Value) -> Result<Facts, FactsError> {
  let Some(list) = reply.get("writeScope").and_then(Value::as_array) else {
    return Err(FactsError("writeScope must be a list"));
  };
  let Some(write_scope) = list
    .iter()
    .map(|path| path.as_str().map(str::to_owned))
    .collect::<Option<Vec<_>>>()
  else {
    return Err(FactsError("writeScope must hold paths"));
  };
  let Some(path) = reply.get("path").and_then(Value::as_str) else {
    return Err(FactsError("path must be a string"));
  };
  let path = path.to_owned();
  let limit = crate::durable::rlm::optional(
    reply.get("free"),
    |free| {
      let budget = free.get("budget")?.as_object()?;
      if budget.len() != 1 {
        return None;
      }
      let (key, value) = budget.iter().next()?;
      let amount = budget_amount(key, value)?;
      Some(Limit {
        key: key.clone(),
        amount: amount - amount / 10,
      })
    },
    || FactsError("free must name one budget amount"),
  )?;
  let deadline = crate::durable::rlm::optional(reply.get("deadlineMs"), Value::as_u64, || {
    FactsError("deadlineMs must be a whole number")
  })?;
  Ok(Facts {
    write_scope,
    cwd: reply.get("cwd").and_then(Value::as_str).map(PathBuf::from),
    room: Room {
      path,
      limit,
      deadline,
    },
  })
}

/// Read a budget amount in its ledger units, matching child allocation.
#[expect(
  clippy::cast_precision_loss,
  clippy::cast_possible_truncation,
  clippy::cast_sign_loss,
  reason = "budget amounts are bounded below 2^53"
)]
fn budget_amount(key: &str, value: &Value) -> Option<u64> {
  use eukhe_types::budget::BUDGET_AMOUNT_MAX;
  let scale = match key {
    "cost_usd" => 1_000_000.0,
    "time_s" => 1_000.0,
    "tokens" | "tool_calls" | "requests" => {
      return value.as_u64().filter(|amount| *amount <= BUDGET_AMOUNT_MAX);
    }
    _ => return None,
  };
  let value = value.as_f64()?;
  let amount = (value * scale).round();
  (0.0..=BUDGET_AMOUNT_MAX as f64)
    .contains(&amount)
    .then_some(amount as u64)
}

#[expect(clippy::cast_precision_loss, reason = "budget amounts are below 2^53")]
fn budget_value(key: &str, amount: u64) -> Value {
  match key {
    "cost_usd" => json!(amount as f64 / 1_000_000.0),
    "time_s" => json!(amount as f64 / 1_000.0),
    _ => json!(amount),
  }
}

/// The durable key of a writing batch.
pub(crate) fn batch_key(run_id: &str, batch: u32) -> String {
  format!("{run_id}:{batch}")
}

/// The nodes a batch of `agents` writing agents holds: its leaves and
/// its integrators.
pub(crate) fn nodes(agents: usize) -> u64 {
  u64::try_from(agents.saturating_mul(2).saturating_sub(1)).unwrap_or(u64::MAX)
}

/// The `node` and `budget` kwargs of a writing leaf's spawn. Its path runs
/// from the tree's root through its session and the batch's root.
pub(crate) fn leaf_kwargs(batch: &Batch, place: &LeafPlace) -> Map<String, Value> {
  let path = format!("{}L{}", batch.room.path, place.path);
  let role = if path.ends_with('L') { "left" } else { "right" };
  let mut node = json!({
      "role": role,
      "path": path,
      "units": batch.units,
      "scope": place.mask,
  });
  if let Lim::Value(deadline) = place.deadline {
    node["deadline_ms"] = json!(deadline);
  }
  let mut kwargs = Map::new();
  kwargs.insert("node".to_owned(), node);
  if let (Some(limit), Lim::Value(amount)) = (&batch.room.limit, place.limit) {
    kwargs.insert(
      "budget".to_owned(),
      json!({ limit.key.as_str(): budget_value(&limit.key, amount) }),
    );
  }
  kwargs
}

/// What a writing agent's children wrote: the patch over the batch's
/// units, and the paths that came back as conflicts (written outside the
/// agent's scope, or changed by both sides).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Written {
  pub(crate) patch: Patch,
  pub(crate) conflicts: Vec<String>,
}

fn paths(value: Option<&Value>) -> impl Iterator<Item = &str> {
  value
    .and_then(Value::as_array)
    .into_iter()
    .flatten()
    .filter_map(Value::as_str)
}

fn patch(value: Option<&Value>) -> Patch {
  value
    .and_then(|patch| Patch::deserialize(patch).ok())
    .unwrap_or_default()
}

/// What the settled child of an `rlm.answer` state wrote: its scoped
/// hand-back when it finished, its unapplied patch when it failed.
pub(crate) fn written(state: &Value) -> Written {
  if let Some(handback) = state
    .get("scopedHandback")
    .filter(|handback| !handback.is_null())
  {
    Written {
      patch: patch(handback.get("patch")),
      conflicts: paths(handback.get("outside"))
        .chain(paths(handback.get("conflicts")))
        .map(str::to_owned)
        .collect(),
    }
  } else {
    Written {
      patch: patch(state.get("patch")),
      conflicts: Vec::new(),
    }
  }
}

impl Written {
  /// This and a later child's writes of the same agent: per unit the
  /// later version where it wrote one; the conflicts of both.
  pub(crate) fn then(self, later: Written) -> Written {
    let units = self.patch.len().max(later.patch.len());
    let patch = (0..units)
      .map(|unit| {
        later
          .patch
          .get(unit)
          .copied()
          .flatten()
          .or_else(|| self.patch.get(unit).copied().flatten())
      })
      .collect();
    let mut conflicts = self.conflicts;
    for path in later.conflicts {
      if !conflicts.contains(&path) {
        conflicts.push(path);
      }
    }
    Written { patch, conflicts }
  }

  /// The batch end of this agent: its patch over `units` units.
  pub(crate) fn patch_over(&self, units: usize) -> Patch {
    if let 0 = self.patch.len() {
      vec![None; units]
    } else {
      self.patch.clone()
    }
  }
}
