//! The usage math (moved with its concern): the model registry resolution
//! the create path shares, the TS `Usage` wire shape (`empty_usage`), the
//! add/subtract folds, and the own/total + by-model attribution computations;
//! the unit battery rides inline.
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
        self.costs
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
mod usage_tests {
    use super::*;

    fn entry(fields: Value, id: &str) -> SessionEntry {
        SessionEntry {
            type_: fields["type"].as_str().expect("type").into(),
            id: id.to_owned(),
            parent_id: None,
            timestamp: "2024-01-01T00:00:00.000Z".to_owned(),
            fields,
        }
    }

    fn usage(input: u64, output: u64) -> Value {
        json!({
            "input": input, "output": output, "cacheRead": 0, "cacheWrite": 0,
            "totalTokens": input + output,
            "cost": {"input": 0.1, "output": 0.2, "cacheRead": 0, "cacheWrite": 0, "total": 0.3},
        })
    }

    #[test]
    fn root_charges_saturate_and_keep_the_ledgers_optional_counters() {
        let mut own = empty_usage();
        own["input"] = json!(u64::MAX);
        own["reasoning"] = json!(0);
        let child = json!({"totalUsage": {"input": 1, "output": 4, "cost": {"total": 0.125}}});
        let mut expected = own.clone();
        expected["output"] = json!(4);
        expected["cost"] = json!({"input": 0.0, "output": 0.0, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 0.125});
        assert_eq!(tree_total(&own, &[child]), expected);
    }

    /// The own/total split (TS `computeOwnAndTotalUsage`): attributions
    /// subtract from own usage only, matched by target across every entry.
    #[test]
    fn own_usage_subtracts_child_attributions() {
        let assistant = json!({
            "type": "message", "id": "m1",
            "message": {
                "role": "assistant", "content": "text",
                "usage": {
                    "input": 100, "output": 10, "cacheRead": 0, "cacheWrite": 0,
                    "totalTokens": 110,
                    "cost": { "input": 1, "output": 2, "cacheRead": 0, "cacheWrite": 0, "total": 3 },
                },
            },
        });
        let attribution = json!({
            "type": "child_usage_attributed", "id": "a1",
            "targetId": "m1",
            "childUsage": {
                "input": 40, "output": 5, "cacheRead": 0, "cacheWrite": 0,
                "totalTokens": 45,
                "cost": { "input": 0.5, "output": 1, "cacheRead": 0, "cacheWrite": 0, "total": 1.5 },
            },
        });
        let assistant_entry = entry(assistant, "m1");
        let attribution_entry = entry(attribution, "a1");
        let entries = vec![
            assistant_entry.clone(),
            attribution_entry.clone(),
            attribution_entry.clone(),
        ];
        let branch_refs: Vec<&SessionEntry> = entries.iter().collect();
        let BranchUsage { own, total, .. } = branch_usage(&branch_refs, &entries, None);
        assert_eq!(total["input"], json!(100));
        assert_eq!(total["totalTokens"], json!(110));
        assert_eq!(own["input"], json!(20), "two attributions subtract twice");
        // Subtraction clamps at zero instead of going negative (TS
        // attribution-drift guard).
        let entries_more = vec![
            assistant_entry,
            attribution_entry.clone(),
            attribution_entry.clone(),
            attribution_entry.clone(),
            attribution_entry.clone(),
            attribution_entry,
        ];
        let branch_refs_more: Vec<&SessionEntry> = entries_more.iter().collect();
        let own = branch_usage(&branch_refs_more, &entries_more, None).own;
        assert_eq!(own["input"], json!(0));
        assert_eq!(own["cost"]["total"].as_f64(), Some(0.0));
    }

    /// A `branch_summary` row served by an auxiliary model (TS #2411)
    /// bills on the model its entry records, not the branch timeline's
    /// current model: the routed call billed at the auxiliary model's
    /// rates, so its spend belongs to that model's bucket while the
    /// buckets still reconcile with the plain own-usage fold (the
    /// Macroscope wrong-bucket round).
    #[test]
    fn branch_summary_usage_bills_on_the_row_recorded_auxiliary_model() {
        let entries = vec![
            entry(
                json!({"type": "model_change", "provider": "openai", "modelId": "gpt-a"}),
                "m0",
            ),
            entry(
                json!({
                    "type": "message",
                    "message": {"role": "assistant", "content": "on it", "provider": "openai", "model": "gpt-a", "usage": usage(100, 10)},
                }),
                "e1",
            ),
            entry(
                json!({
                    "type": "branch_summary",
                    "summary": "explored",
                    "usage": usage(50, 5),
                    "provider": "anthropic",
                    "modelId": "aux-opus-4",
                }),
                "b1",
            ),
        ];
        let branch: Vec<&SessionEntry> = entries.iter().collect();
        let breakdown = branch_usage(&branch, &entries, None)
            .by_model
            .expect("resolved");
        assert_eq!(breakdown.len(), 2);
        assert_eq!(breakdown[0]["provider"], json!("openai"));
        assert_eq!(breakdown[0]["id"], json!("gpt-a"));
        assert_eq!(breakdown[0]["ownUsage"]["totalTokens"], json!(110));
        // The auxiliary summary lands on the routed model's bucket, not
        // the timeline's current model.
        assert_eq!(breakdown[1]["provider"], json!("anthropic"));
        assert_eq!(breakdown[1]["id"], json!("aux-opus-4"));
        assert_eq!(breakdown[1]["ownUsage"]["totalTokens"], json!(55));
    }

    /// A windowed load (a reopened compacted session) seeds the timeline
    /// with the retained-window boundary's model: retained usage rows
    /// before the branch's first `model_change` still resolve a bucket and
    /// the breakdown is served instead of omitted — the target case this
    /// change exists for (the Bugbot windowed-omission round). The same
    /// walk without a seed (a full-history foreign file without
    /// `model_change` rows) keeps omitting the breakdown.
    #[test]
    fn window_seed_resolves_rows_before_the_first_model_change() {
        // The retained branch starts at the compaction boundary: the
        // summarizer's usage row carries no model of its own (an
        // unattributed row) and no `model_change` row precedes it on the walk.
        let entries = vec![
            entry(
                json!({"type": "branch_summary", "summary": "cut", "usage": usage(30, 3)}),
                "b1",
            ),
            entry(
                json!({
                    "type": "message",
                    "message": {"role": "assistant", "content": "resumed", "provider": "openai", "model": "gpt-a", "usage": usage(100, 10)},
                }),
                "e1",
            ),
        ];
        let branch: Vec<&SessionEntry> = entries.iter().collect();
        let seeded = branch_usage(
            &branch,
            &entries,
            Some(&("openai".to_string(), "gpt-a".to_string())),
        )
        .by_model
        .expect("the seed resolves the boundary rows");
        assert_eq!(seeded.len(), 1);
        assert_eq!(seeded[0]["provider"], json!("openai"));
        assert_eq!(seeded[0]["id"], json!("gpt-a"));
        assert_eq!(seeded[0]["ownUsage"]["totalTokens"], json!(143));
        // The unseeded walk keeps the foreign-file contract: a branch
        // whose usage rows resolve to no model omits the breakdown.
        assert_eq!(branch_usage(&branch, &entries, None).by_model, None);
    }
}
