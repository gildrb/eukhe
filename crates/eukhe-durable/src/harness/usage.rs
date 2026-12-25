use eukhe_chord::delta::{Draft, DraftItem};
use eukhe_chord::json::{to_json, JsonValue};
use eukhe_types::pi_ai::{IndexMap, Usage};
use serde::{Deserialize, Serialize};

use crate::documents::{ConversationDoc, DocDefinition};
use crate::session::{SessionError, SessionResult, Tx};
use crate::types::{ConversationId, LatestFork};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageState {
  pub models: IndexMap<String, Usage>,
  pub tools: IndexMap<String, Usage>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UsageBucket {
  Models,
  Tools,
}

impl UsageBucket {
  #[must_use]
  pub fn key(self) -> &'static str {
    ["models", "tools"][self as usize]
  }
}

pub static USAGE_DOC: ConversationDoc<UsageState> = if let Ok(token) = ConversationDoc::define(
  DocDefinition {
    kind: "pi.usage",
    version: 1,
    initial: UsageState::default,
    migrate: None,
    checkpoint_when: Some(|_, _, _| true),
  },
  LatestFork::Initial,
) {
  token
} else {
  panic!("pi.usage has a valid version")
};

/// # Errors
pub async fn record_usage(
  tx: &Tx,
  conversation_id: ConversationId,
  bucket: UsageBucket,
  key: &str,
  usage: &Usage,
) -> SessionResult<()> {
  let totals = tx
    .doc(&USAGE_DOC, conversation_id)
    .await?
    .child(bucket.key())?;
  // Own keys only: a tool may be called `toString`.
  if let Some(total) = totals.get(key)?.and_then(DraftItem::into_draft) {
    add_usage_to_draft(&total, usage)?;
  } else {
    // Optional counters are omitted; drafts take strict JSON.
    totals.set(key, to_json(usage)?)?;
  }
  Ok(())
}

fn number(value: f64) -> SessionResult<JsonValue> {
  JsonValue::try_from(value).map_err(SessionError::from)
}

fn add_counter(draft: &Draft, key: &str, amount: f64) -> SessionResult<()> {
  let current = draft
    .get(key)?
    .and_then(|item| item.as_value().and_then(JsonValue::as_f64))
    .unwrap_or(0.0);
  draft.set(key, number(current + amount)?)?;
  Ok(())
}

#[expect(
  clippy::cast_precision_loss,
  reason = "token counts are JS numbers, far below 2^53"
)]
fn tokens(count: u64) -> f64 {
  count as f64
}

fn add_usage_to_draft(total: &Draft, usage: &Usage) -> SessionResult<()> {
  add_counter(total, "input", tokens(usage.input))?;
  add_counter(total, "output", tokens(usage.output))?;
  add_counter(total, "cacheRead", tokens(usage.cache_read))?;
  add_counter(total, "cacheWrite", tokens(usage.cache_write))?;
  add_counter(total, "totalTokens", tokens(usage.total_tokens))?;
  if let Some(value) = usage.cache_write_1h {
    add_counter(total, "cacheWrite1h", tokens(value))?;
  }
  if let Some(value) = usage.reasoning {
    add_counter(total, "reasoning", tokens(value))?;
  }
  let cost = total.child("cost")?;
  add_counter(&cost, "input", usage.cost.input)?;
  add_counter(&cost, "output", usage.cost.output)?;
  add_counter(&cost, "cacheRead", usage.cost.cache_read)?;
  add_counter(&cost, "cacheWrite", usage.cost.cache_write)?;
  add_counter(&cost, "total", usage.cost.total)?;
  Ok(())
}

pub fn add_usage(total: &mut Usage, usage: &Usage) {
  let add_optional = |current: Option<u64>, next: Option<u64>| {
    next.map_or(current, |n| {
      Some(current.unwrap_or_default().saturating_add(n))
    })
  };

  total.input = total.input.saturating_add(usage.input);
  total.output = total.output.saturating_add(usage.output);
  total.cache_read = total.cache_read.saturating_add(usage.cache_read);
  total.cache_write = total.cache_write.saturating_add(usage.cache_write);
  total.total_tokens = total.total_tokens.saturating_add(usage.total_tokens);
  total.cache_write_1h = add_optional(total.cache_write_1h, usage.cache_write_1h);
  total.reasoning = add_optional(total.reasoning, usage.reasoning);
  total.cost.input += usage.cost.input;
  total.cost.output += usage.cost.output;
  total.cost.cache_read += usage.cost.cache_read;
  total.cost.cache_write += usage.cost.cache_write;
  total.cost.total += usage.cost.total;
}

pub fn add_usage_state(sum: &mut UsageState, state: &UsageState) {
  for (totals, bucket) in [
    (&mut sum.models, &state.models),
    (&mut sum.tools, &state.tools),
  ] {
    for (key, usage) in bucket {
      if let Some(total) = totals.get_mut(key) {
        add_usage(total, usage);
      } else {
        {
          totals.insert(key.clone(), *usage);
        }
      }
    }
  }
}
