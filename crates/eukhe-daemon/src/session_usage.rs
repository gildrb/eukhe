use std::borrow::Cow;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::Path;

use eukhe_types::ai::{Usage, UsageCost};
use eukhe_types::pi_ai::IndexMap;
use eukhe_types::JsNumber;

use crate::session_store::EntryType;
use crate::types::MessageRole;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionUsageSummary {
  pub input_tokens: u64,
  pub output_tokens: u64,
  pub cost: f64,
}

impl Eq for SessionUsageSummary {}

#[must_use]
pub fn session_usage_summary_from(usage: &Usage) -> Option<SessionUsageSummary> {
  let input_tokens = usage
    .input
    .saturating_add(usage.cache_read)
    .saturating_add(usage.cache_write);
  if input_tokens == 0 && usage.output == 0 && usage.cost.total.as_f64() == 0.0 {
    return None;
  }
  Some(SessionUsageSummary {
    input_tokens,
    output_tokens: usage.output,
    cost: usage.cost.total.as_f64(),
  })
}

mod assistant_rows {
  use super::{IndexMap, PersistedUsage, Usage};
  use serde::de::{SeqAccess, Visitor};
  use serde::{Deserializer, Serializer};

  pub(super) fn serialize<S: Serializer>(
    entries: &IndexMap<String, Usage>,
    serializer: S,
  ) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(
      entries
        .iter()
        .map(|(id, usage)| (id, PersistedUsage::from(*usage))),
    )
  }

  struct Rows;

  impl<'de> Visitor<'de> for Rows {
    type Value = IndexMap<String, Usage>;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
      formatter.write_str("a sequence of assistant IDs and usage records")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut rows: A) -> Result<Self::Value, A::Error> {
      let mut entries = IndexMap::new();
      while let Some((id, usage)) = rows.next_element::<(String, PersistedUsage)>()? {
        entries.insert(id, Usage::from(usage));
      }
      Ok(entries)
    }
  }

  pub(super) fn deserialize<'de, D: Deserializer<'de>>(
    deserializer: D,
  ) -> Result<IndexMap<String, Usage>, D::Error> {
    deserializer.deserialize_seq(Rows)
  }
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ScanUsage {
  #[serde(default)]
  input: u64,
  #[serde(default)]
  output: u64,
  #[serde(default)]
  cache_read: u64,
  #[serde(default)]
  cache_write: u64,
  #[serde(default)]
  total_tokens: u64,
  #[serde(default)]
  cost: ScanUsageCost,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScanUsageCost {
  #[serde(default)]
  input: JsNumber,
  #[serde(default)]
  output: JsNumber,
  #[serde(default)]
  cache_read: JsNumber,
  #[serde(default)]
  cache_write: JsNumber,
  #[serde(default)]
  total: JsNumber,
}

impl From<ScanUsage> for Usage {
  fn from(scan: ScanUsage) -> Usage {
    Usage {
      input: scan.input,
      output: scan.output,
      cache_read: scan.cache_read,
      cache_write: scan.cache_write,
      total_tokens: scan.total_tokens,
      cost: UsageCost {
        input: scan.cost.input,
        output: scan.cost.output,
        cache_read: scan.cost.cache_read,
        cache_write: scan.cost.cache_write,
        total: scan.cost.total,
      },
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SessionUsageTotals {
  pub own: Usage,
  pub total: Usage,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedUsage {
  input: u64,
  output: u64,
  cache_read: u64,
  cache_write: u64,
  total_tokens: u64,
  cost_input: u64,
  cost_output: u64,
  cost_cache_read: u64,
  cost_cache_write: u64,
  cost_total: u64,
}

impl From<Usage> for PersistedUsage {
  fn from(usage: Usage) -> Self {
    Self {
      input: usage.input,
      output: usage.output,
      cache_read: usage.cache_read,
      cache_write: usage.cache_write,
      total_tokens: usage.total_tokens,
      cost_input: usage.cost.input.as_f64().to_bits(),
      cost_output: usage.cost.output.as_f64().to_bits(),
      cost_cache_read: usage.cost.cache_read.as_f64().to_bits(),
      cost_cache_write: usage.cost.cache_write.as_f64().to_bits(),
      cost_total: usage.cost.total.as_f64().to_bits(),
    }
  }
}

impl From<PersistedUsage> for Usage {
  fn from(persisted: PersistedUsage) -> Self {
    Usage {
      input: persisted.input,
      output: persisted.output,
      cache_read: persisted.cache_read,
      cache_write: persisted.cache_write,
      total_tokens: persisted.total_tokens,
      cost: UsageCost {
        input: JsNumber(f64::from_bits(persisted.cost_input)),
        output: JsNumber(f64::from_bits(persisted.cost_output)),
        cache_read: JsNumber(f64::from_bits(persisted.cost_cache_read)),
        cache_write: JsNumber(f64::from_bits(persisted.cost_cache_write)),
        total: JsNumber(f64::from_bits(persisted.cost_total)),
      },
    }
  }
}

mod usage_bits {
  use super::{PersistedUsage, Usage};
  use serde::{Deserialize, Deserializer, Serialize, Serializer};

  // serde's `serialize_with` contract pins `&T` - the lint's by-value
  // form would not be callable as a serde attribute helper.
  #[allow(clippy::trivially_copy_pass_by_ref)]
  pub(super) fn serialize<S: Serializer>(value: &Usage, serializer: S) -> Result<S::Ok, S::Error> {
    PersistedUsage::from(*value).serialize(serializer)
  }

  pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Usage, D::Error> {
    PersistedUsage::deserialize(deserializer).map(Usage::from)
  }
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct UsageScan {
  #[serde(with = "assistant_rows")]
  assistant_usage_by_id: IndexMap<String, Usage>,
  #[serde(with = "usage_bits")]
  attributed_child_usage: Usage,
  #[serde(with = "usage_bits")]
  summarization_usage: Usage,
}

impl UsageScan {
  pub(crate) fn retained_entries(&self) -> usize {
    self.assistant_usage_by_id.len()
  }

  pub(crate) fn fold_assistant(&mut self, id: Cow<'_, str>, usage: Option<Usage>) {
    if let Some(usage) = usage {
      self.assistant_usage_by_id.insert(id.into_owned(), usage);
    }
  }

  pub(crate) fn fold_child_attribution(
    &mut self,
    target_id: Option<&str>,
    child_usage: Option<Usage>,
    aggregate_usage: Option<Usage>,
  ) {
    let (Some(target_id), Some(child_usage), Some(aggregate_usage)) =
      (target_id, child_usage, aggregate_usage)
    else {
      return;
    };
    if let Some(usage) = self.assistant_usage_by_id.get_mut(target_id) {
      *usage = aggregate_usage;
      self.attributed_child_usage.add_usage(&child_usage);
    }
  }

  pub(crate) fn fold_summarization(&mut self, usage: Option<Usage>) {
    if let Some(usage) = usage {
      self.summarization_usage.add_usage(&usage);
    }
  }

  #[must_use]
  pub fn totals(&self) -> SessionUsageTotals {
    let mut total = Usage::default();
    for usage in self.assistant_usage_by_id.values() {
      total.add_usage(usage);
    }
    total.add_usage(&self.summarization_usage);
    let mut own = total;
    own.subtract_usage(&self.attributed_child_usage);
    SessionUsageTotals { own, total }
  }

  #[must_use]
  pub fn summary(&self) -> Option<SessionUsageSummary> {
    session_usage_summary_from(&self.totals().own)
  }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScanEntry<'a> {
  #[serde(rename = "type", default)]
  type_: EntryType,
  #[serde(borrow, default)]
  id: Cow<'a, str>,
  #[serde(borrow, default)]
  message: Option<ScanMessage<'a>>,
  #[serde(default)]
  usage: Option<ScanUsage>,
  #[serde(borrow, default)]
  target_id: Option<Cow<'a, str>>,
  #[serde(default)]
  child_usage: Option<ScanUsage>,
  #[serde(default)]
  aggregate_usage: Option<ScanUsage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScanMessage<'a> {
  #[serde(borrow, default)]
  role: Option<Cow<'a, str>>,
  #[serde(default)]
  usage: Option<ScanUsage>,
}

impl ScanEntry<'_> {
  fn fold_into(self, scan: &mut UsageScan) {
    match self.type_ {
      EntryType::Message => {
        let Some(message) = self.message else {
          return;
        };
        if message.role.as_deref().map(MessageRole::parse) == Some(MessageRole::Assistant) {
          scan.fold_assistant(self.id, message.usage.map(Usage::from));
        }
      }
      EntryType::ChildUsageAttributed => scan.fold_child_attribution(
        self.target_id.as_deref(),
        self.child_usage.map(Usage::from),
        self.aggregate_usage.map(Usage::from),
      ),
      EntryType::Compaction | EntryType::BranchSummary => {
        scan.fold_summarization(self.usage.map(Usage::from));
      }
      EntryType::Session
      | EntryType::CustomMessage
      | EntryType::Custom
      | EntryType::ModelChange
      | EntryType::ThinkingLevelChange
      | EntryType::ServiceTierChange
      | EntryType::SessionInfo
      | EntryType::SessionState
      | EntryType::Label
      | EntryType::Other(_) => {}
    }
  }
}

fn scan_file(path: &Path) -> Option<UsageScan> {
  let file = fs::File::open(path).ok()?;
  let mut scan = UsageScan::default();
  let mut reader = BufReader::new(file);
  let mut line = String::new();
  loop {
    line.clear();
    if reader.read_line(&mut line).ok()? == 0 {
      break;
    }
    let trimmed = line.trim();
    if trimmed.is_empty() {
      continue;
    }
    let Ok(entry) = serde_json::from_str::<ScanEntry>(trimmed) else {
      continue;
    };
    entry.fold_into(&mut scan);
  }
  Some(scan)
}

#[must_use]
pub fn read_own_usage_summary(path: &Path) -> Option<SessionUsageSummary> {
  scan_file(path).and_then(|scan| scan.summary())
}

#[must_use]
pub fn read_session_usage(path: &Path) -> Option<SessionUsageTotals> {
  scan_file(path).map(|scan| scan.totals())
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::{json, Value};

  fn usage(input: u64, output: u64, total: f64) -> Usage {
    serde_json::from_value(json!({
            "input": input, "output": output, "cacheRead": 0, "cacheWrite": 0,
            "totalTokens": input + output,
            "cost": { "input": 0.0, "output": total, "cacheRead": 0.0, "cacheWrite": 0.0, "total": total }
        }))
        .unwrap()
  }

  fn scan_summary(lines: &[Value]) -> Option<SessionUsageSummary> {
    let mut scan = UsageScan::default();
    for line in lines {
      let text = line.to_string();
      let entry: ScanEntry = serde_json::from_str(&text).unwrap();
      entry.fold_into(&mut scan);
    }
    scan.summary()
  }

  fn message(id: &str, role: &str, usage: &Value) -> Value {
    json!({ "type": "message", "id": id, "message": { "role": role, "usage": usage } })
  }

  fn attribution(target: &str, child: Usage, aggregate: Usage) -> Value {
    json!({
        "type": "child_usage_attributed", "targetId": target,
        "childUsage": child, "aggregateUsage": aggregate
    })
  }

  #[test]
  fn latest_aggregate_replaces_raw_and_child_usage_accumulates() {
    let summary = scan_summary(&[
      message(
        "a",
        "assistant",
        &json!({
            "input": 100, "output": 10, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 110,
            "cost": { "input": 0.0, "output": 1.0, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 1.0 }
        }),
      ),
      attribution("a", usage(20, 2, 0.2), usage(120, 12, 1.2)),
      attribution("a", usage(30, 3, 0.3), usage(150, 15, 1.5)),
      message(
        "b",
        "assistant",
        &json!({
            "input": 50, "output": 5, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 55,
            "cost": { "input": 0.0, "output": 0.5, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 0.5 }
        }),
      ),
    ]);
    assert_eq!(
      summary,
      Some(SessionUsageSummary {
        input_tokens: 150,
        output_tokens: 15,
        cost: 1.5
      })
    );
  }

  #[test]
  fn attribution_without_a_present_target_folds_nothing() {
    let assistant = message(
      "a",
      "assistant",
      &json!({
          "input": 40, "output": 4, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 44,
          "cost": { "input": 0.0, "output": 0.4, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 0.4 }
      }),
    );
    let orphan = attribution("a", usage(30, 3, 0.3), usage(70, 7, 0.7));
    let ahead_of_target = attribution("z", usage(1, 1, 0.1), usage(41, 5, 0.5));

    let before = scan_summary(&[orphan.clone(), ahead_of_target.clone(), assistant.clone()]);
    let after = scan_summary(&[assistant, orphan, ahead_of_target]);
    assert_eq!(
      before,
      Some(SessionUsageSummary {
        input_tokens: 40,
        output_tokens: 4,
        cost: 0.4
      })
    );
    assert_eq!(
      after,
      Some(SessionUsageSummary {
        input_tokens: 40,
        output_tokens: 4,
        cost: 0.7 - 0.3
      })
    );
  }

  #[test]
  fn summarization_usage_is_added() {
    let summary = scan_summary(&[
      message(
        "a",
        "assistant",
        &json!({
            "input": 100, "output": 10, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 110,
            "cost": { "input": 0.0, "output": 1.0, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 1.0 }
        }),
      ),
      json!({
          "type": "compaction", "id": "c",
          "usage": { "input": 200, "output": 20, "cacheRead": 5, "cacheWrite": 0,
                     "totalTokens": 225,
                     "cost": { "input": 0.1, "output": 0.2, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 0.3 } }
      }),
      json!({
          "type": "branch_summary", "id": "b",
          "usage": { "input": 50, "output": 5, "cacheRead": 0, "cacheWrite": 0,
                     "totalTokens": 55,
                     "cost": { "input": 0.0, "output": 0.1, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 0.1 } }
      }),
    ]);
    assert_eq!(
      summary,
      Some(SessionUsageSummary {
        input_tokens: 355,
        output_tokens: 35,
        cost: 1.0 + (0.3 + 0.1)
      })
    );
  }

  #[test]
  fn no_billable_work_is_none() {
    assert_eq!(scan_summary(&[]), None);
    assert_eq!(
      scan_summary(&[
        message(
          "u",
          "user",
          &json!({ "input": 10, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 10, "cost": { "input": 0.0, "output": 0.0, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 0.0 } })
        ),
        message(
          "a",
          "assistant",
          &json!({ "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 0, "cost": { "input": 0.0, "output": 0.0, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 0.0 } })
        ),
      ]),
      None
    );
  }

  #[test]
  fn child_attribution_drift_clamps_at_zero() {
    let summary = scan_summary(&[
      message(
        "a",
        "assistant",
        &json!({
            "input": 10, "output": 1, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 11,
            "cost": { "input": 0.0, "output": 0.1, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 0.1 }
        }),
      ),
      attribution("a", usage(900, 90, 0.9), usage(10, 1, 0.1)),
    ]);
    assert_eq!(summary, None);
  }

  #[test]
  fn cost_sums_follow_insertion_order() {
    let line = |id: &str, cost: f64| {
      message(
        id,
        "assistant",
        &json!({
            "input": 10, "output": 1, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 11,
            "cost": { "input": 0.0, "output": cost, "cacheRead": 0.0, "cacheWrite": 0.0, "total": cost }
        }),
      )
    };
    let summary = scan_summary(&[line("a", 0.1), line("b", 0.2), line("c", 0.3)]);
    let cost = summary.as_ref().map(|summary| summary.cost);
    assert_eq!(cost, Some(0.1 + 0.2 + 0.3));
    assert_eq!(cost, Some(0.600_000_000_000_000_1));
  }

  #[test]
  fn partial_usage_objects_keep_the_row() {
    let summary = scan_summary(&[
      message("u", "user", &json!(null)),
      message(
        "a",
        "assistant",
        &json!({ "input": 5, "output": 1, "totalTokens": 6 }),
      ),
    ]);
    assert_eq!(
      summary,
      Some(SessionUsageSummary {
        input_tokens: 5,
        output_tokens: 1,
        cost: 0.0
      })
    );
  }

  #[test]
  fn overflowing_usage_saturates_never_panics() {
    let line = |id: &str| {
      message(
        id,
        "assistant",
        &json!({
            "input": u64::MAX, "output": 1, "cacheRead": 0, "cacheWrite": 0,
            "totalTokens": u64::MAX,
            "cost": { "input": 0.0, "output": 0.0, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 0.0 }
        }),
      )
    };
    let summary = scan_summary(&[line("a"), line("b")]);
    assert_eq!(
      summary,
      Some(SessionUsageSummary {
        input_tokens: u64::MAX,
        output_tokens: 2,
        cost: 0.0
      })
    );
  }

  #[test]
  fn read_own_usage_summary_scans_a_file() {
    let dir = std::env::temp_dir().join(format!("session-usage-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("session.jsonl");
    std::fs::write(
            &path,
            concat!(
                "{\"type\":\"session\",\"id\":\"s\",\"timestamp\":\"2026-09-23T00:00:00.000Z\",\"cwd\":\"/t\"}\n",
                "{\"type\":\"message\",\"id\":\"a\",\"message\":{\"role\":\"assistant\",\"usage\":{\"input\":100,\"output\":10,\"cacheRead\":0,\"cacheWrite\":0,\"totalTokens\":110,\"cost\":{\"input\":0.0,\"output\":1.0,\"cacheRead\":0.0,\"cacheWrite\":0.0,\"total\":1.0}}}}\n",
                "{\"type\":\"child_usage_attributed\",\"targetId\":\"a\",\"childUsage\":{\"input\":30,\"output\":3,\"cacheRead\":0,\"cacheWrite\":0,\"totalTokens\":33,\"cost\":{\"input\":0.0,\"output\":0.3,\"cacheRead\":0.0,\"cacheWrite\":0.0,\"total\":0.3}},\"aggregateUsage\":{\"input\":130,\"output\":13,\"cacheRead\":0,\"cacheWrite\":0,\"totalTokens\":143,\"cost\":{\"input\":0.0,\"output\":1.3,\"cacheRead\":0.0,\"cacheWrite\":0.0,\"total\":1.3}}}\n",
                "not json at all\n",
            ),
        )
        .unwrap();
    assert_eq!(
      read_own_usage_summary(&path),
      Some(SessionUsageSummary {
        input_tokens: 100,
        output_tokens: 10,
        cost: 1.0
      })
    );
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  #[ignore = "needs a captured session fixture (SAVED_USAGE_FIXTURE)"]
  fn captured_session_summary_matches_the_ts_fold() {
    let Some(path) = std::env::var_os("SAVED_USAGE_FIXTURE") else {
      return;
    };
    let summary = read_own_usage_summary(Path::new(&path));
    assert_eq!(
      summary,
      Some(SessionUsageSummary {
        input_tokens: 1_505_509,
        output_tokens: 14_472,
        cost: 0.0
      })
    );
  }
}
