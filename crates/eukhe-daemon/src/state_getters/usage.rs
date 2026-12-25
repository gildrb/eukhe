use std::collections::HashMap;

use super::{json, IndexMap, ModelRegistry, Value};
use crate::session_store::{EntryType, SessionEntry};
use crate::types::{message_role, MessageRole};
use eukhe_durable::harness::usage::{add_usage as add_ledger_usage, UsageState};
use eukhe_types::pi_ai::Usage;

/// The worker's model registry (auth storage + `models.json`).
pub(crate) fn worker_model_registry(agent_dir: &std::path::Path) -> ModelRegistry {
  let auth = eukhe_core::auth::AuthStorage::create(agent_dir);
  ModelRegistry::create(auth, agent_dir.join("models.json"))
}

/// The TS `Usage` wire shape (the TS `emptyUsage`).
pub(crate) fn empty_usage() -> Value {
  json!({
      "input": 0,
      "output": 0,
      "cacheRead": 0,
      "cacheWrite": 0,
      "totalTokens": 0,
      "cost": {
          "input": 0,
          "output": 0,
          "cacheRead": 0,
          "cacheWrite": 0,
          "total": 0,
      },
  })
}

/// The wire form of a durable `Usage` (the TS `Usage` shape: token
/// counters, `totalTokens`, and the `cost` block).
fn wire_usage(usage: &Usage) -> Value {
  serde_json::to_value(usage).unwrap_or_else(|_| empty_usage())
}

/// A conversation's own spend from its `pi.usage` ledger: every bucket
/// summed (`ownUsage`), and the per-model breakdown (`ownUsageByModel`,
/// first-seen order, keyed `provider/modelId`) when every spend names its
/// model. Tool-result spend carries no model identity, so a ledger with
/// tool usage omits the breakdown: buckets that cannot add up to the
/// node's total are worse than none.
pub(crate) fn ledger_usage(state: &UsageState) -> (Value, Option<Vec<Value>>) {
  let mut own = Usage::default();
  for usage in state.models.values().chain(state.tools.values()) {
    add_ledger_usage(&mut own, usage);
  }
  let by_model = state.tools.is_empty().then(|| {
    state
      .models
      .iter()
      .map(|(key, usage)| {
        let (provider, model_id) = key.split_once('/').unwrap_or((key.as_str(), ""));
        json!({ "provider": provider, "id": model_id, "ownUsage": wire_usage(usage) })
      })
      .collect()
  });
  (wire_usage(&own), by_model)
}

const TOKENS: [&str; 5] = ["input", "output", "cacheRead", "cacheWrite", "totalTokens"];
const COSTS: [&str; 5] = ["input", "output", "cacheRead", "cacheWrite", "total"];

/// The legacy wire starts with integer zero costs. After any charge or
/// attribution it emits float costs, even when every amount is zero.
#[derive(Clone, Copy, Default)]
struct Charges {
  tokens: [u64; 5],
  costs: Option<[f64; 5]>,
}

impl Charges {
  fn read(row: &Value) -> Self {
    let cost = &row["cost"];
    Self {
      tokens: TOKENS.map(|name| row[name].as_u64().unwrap_or_default()),
      costs: Some(COSTS.map(|name| cost[name].as_f64().unwrap_or_default())),
    }
  }

  // A non-finite intermediate cost was null on the wire and reads as zero.
  fn amounts(&self) -> [f64; 5] {
    self
      .costs
      .unwrap_or_default()
      .map(|n| if n.is_finite() { n } else { 0.0 })
  }

  fn add(&mut self, other: &Self) {
    self.tokens = std::array::from_fn(|i| self.tokens[i].saturating_add(other.tokens[i]));
    let (left, right) = (self.amounts(), other.amounts());
    self.costs = Some(std::array::from_fn(|i| left[i] + right[i]));
  }

  fn subtract(&mut self, other: &Self) {
    self.tokens = std::array::from_fn(|i| self.tokens[i].saturating_sub(other.tokens[i]));
    let (left, right) = (self.amounts(), other.amounts());
    self.costs = Some(std::array::from_fn(|i| (left[i] - right[i]).max(0.0)));
  }

  fn write(self, mut row: Value) -> Value {
    for (name, count) in TOKENS.into_iter().zip(self.tokens) {
      row[name] = count.into();
    }
    if let Some(costs) = self.costs {
      let cost = &mut row["cost"];
      for (name, amount) in COSTS.into_iter().zip(costs) {
        cost[name] = amount.into();
      }
    }
    row
  }
}

/// Add children to the root's core counters, preserving optional ledger fields.
pub(super) fn tree_total(own: &Value, children: &[Value]) -> Value {
  let mut totals = children
    .iter()
    .filter_map(|node| node.get("totalUsage"))
    .peekable();
  if totals.peek().is_none() {
    return own.clone();
  }
  let mut total = Charges::read(own);
  for child in totals {
    total.add(&Charges::read(child));
  }
  total.write(own.clone())
}

pub(crate) struct BranchUsage {
  pub(crate) own: Value,
  pub(crate) total: Value,
  pub(crate) by_model: Option<Vec<Value>>,
}

type ModelKey<'a> = (&'a str, &'a str);

fn billing_model<'a>(row: &'a Value, field: &str) -> Option<ModelKey<'a>> {
  let provider = row.get("provider")?.as_str()?;
  let model = row.get(field)?.as_str()?;
  (!provider.is_empty() && !model.is_empty()).then_some((provider, model))
}

/// The branch pays for assistant and summary rows. Each row's serving model
/// outranks the model-change timeline, seeded at the retained window boundary.
pub(crate) fn branch_usage(
  branch: &[&SessionEntry],
  all_entries: &[SessionEntry],
  initial_model: Option<&(String, String)>,
) -> BranchUsage {
  let mut total = Charges::default();
  let mut current = initial_model.map(|(provider, id)| (provider.as_str(), id.as_str()));
  let mut buckets = Some(IndexMap::<_, Charges>::new());
  let mut targets = HashMap::new();
  for entry in branch {
    let (row, field, target) = match &entry.type_ {
      EntryType::ModelChange => {
        current = billing_model(&entry.fields, "modelId");
        continue;
      }
      EntryType::Message => {
        let Some(message) = entry.fields.get("message") else {
          continue;
        };
        if message_role(message) != Some(MessageRole::Assistant) {
          continue;
        }
        // Even an unbilled assistant can be an attribution target.
        let target = targets.entry(entry.id.as_str()).or_insert(None);
        (message, "model", Some(target))
      }
      EntryType::Compaction | EntryType::BranchSummary => (&entry.fields, "modelId", None),
      EntryType::Session
      | EntryType::CustomMessage
      | EntryType::Custom
      | EntryType::ThinkingLevelChange
      | EntryType::ServiceTierChange
      | EntryType::SessionInfo
      | EntryType::SessionState
      | EntryType::Label
      | EntryType::ChildUsageAttributed
      | EntryType::Other(_) => continue,
    };
    let Some(usage) = row.get("usage") else {
      continue;
    };
    let charge = Charges::read(usage);
    total.add(&charge);
    let Some(by_model) = &mut buckets else {
      continue;
    };
    let Some(key) = billing_model(row, field).or(current) else {
      buckets = None;
      continue;
    };
    by_model.entry(key).or_default().add(&charge);
    if let Some(target) = target {
      *target = Some(key);
    }
  }

  let mut own = total;
  // A target without a billed row reduces only the combined pool.
  for entry in all_entries {
    if entry.type_ != EntryType::ChildUsageAttributed {
      continue;
    }
    let Some(target) = entry
      .fields
      .get("targetId")
      .and_then(Value::as_str)
      .and_then(|id| targets.get(id))
    else {
      continue;
    };
    let Some(child) = entry.fields.get("childUsage") else {
      continue;
    };
    let charge = Charges::read(child);
    own.subtract(&charge);
    if let (Some(model), Some(by_model)) = (target, &mut buckets) {
      by_model[model].subtract(&charge);
    }
  }
  let by_model = buckets.and_then(|buckets| reconciled(buckets, &own));
  BranchUsage {
    own: own.write(empty_usage()),
    total: total.write(empty_usage()),
    by_model,
  }
}

/// Per-model subtraction clamps locally, unlike the branch-wide subtraction.
/// Omit a breakdown that overstates spend; allow rounding in cost sums.
fn reconciled(buckets: IndexMap<ModelKey<'_>, Charges>, own: &Charges) -> Option<Vec<Value>> {
  let mut summed = Charges::default();
  for bucket in buckets.values() {
    summed.add(bucket);
  }
  if summed.tokens != own.tokens {
    return None;
  }
  for (a, b) in summed.amounts().into_iter().zip(own.amounts()) {
    if (a - b).abs() > 1e-9 * (1.0 + a.max(b)) {
      return None;
    }
  }
  Some(
        buckets
            .into_iter()
            .map(|((provider, model_id), usage)| {
                json!({ "provider": provider, "id": model_id, "ownUsage": usage.write(empty_usage()) })
            })
            .collect(),
    )
}

#[cfg(test)]
#[path = "usage_usage_tests_tests.rs"]
mod usage_tests;
