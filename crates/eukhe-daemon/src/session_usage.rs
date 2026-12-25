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

/// TS `SessionUsageSummary` (`sessionUsageSummaryFrom`): the token/cost
/// summary rows publish. `inputTokens` folds cache reads and writes into
/// the input total; `cost` is the provider-billed total.
///
/// `Eq` is manual: `cost` is the f64 under `JsNumber`, and JSON numbers are
/// always finite (a NaN never round-trips `serde_json`), so equality is
/// total.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionUsageSummary {
  pub input_tokens: u64,
  pub output_tokens: u64,
  pub cost: f64,
}

impl Eq for SessionUsageSummary {}

/// TS `sessionUsageSummaryFrom`: `None` — an absent wire field — when the
/// session recorded no billable work at all.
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

/// Replacing an assistant keeps its first position: cost additions follow
/// insertion order, including after a sidecar reload.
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

/// The scan-side wire shape of a usage block. Persisted files carry
/// partial objects (`{input, output, totalTokens}` without
/// `cacheRead`/`cacheWrite`/`cost`), and TS `JSON.parse` never rejects
/// one — the fold keeps the row and every field it does not find
/// defaults to zero, instead of dropping the message (its count, model,
/// and search text) with the block.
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

/// The fold's two billable totals (TS PR #2506's `usageTotal`
/// projection): `own` subtracts every attributed child block (the child's
/// own row carries it), `total` keeps the child spend (the session-tree
/// spend including settled children).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SessionUsageTotals {
  pub own: Usage,
  pub total: Usage,
}

/// The persisted form of one usage block (the scan-state sidecar's
/// encoding): token counts unchanged, the five cost floats as
/// `to_bits()` integers. The workspace's `serde_json` runs without
/// `float_roundtrip`, and its decimal parse need not round-trip every
/// shortest-repr float — a one-ulp drift in a persisted block would make
/// a resumed fold's sums differ from a full scan's. The window sidecar
/// encodes its floats the same way (eukhe-core `window_cache::float_bits`).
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

/// `#[serde(with)]` for every persisted `Usage` field: the bits encoding
/// above, behind the plain `Usage` field type.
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

/// The streaming whole-file own-usage accumulator: feed one entry at a
/// time in file order, then read [`summary`](Self::summary). Line order is
/// the fold's authority — an attribution folds only when its target is
/// already in the map (the assistant entry precedes its children's settle
/// in the file). Serialize is the persisted sidecar's form: every cost
/// float rides as `to_bits()` ([`PersistedUsage`]) so a resumed fold sums
/// bit-identical floats to a full scan. Persisted in
/// `<stem>.info-cache.json`: any change to this fold's semantics or fields
/// must bump `info_sidecar::INFO_SIDECAR_VERSION`, or old sessions keep
/// the old build's prefix fold.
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
  /// TS `storeSessionScanState`'s retained-usage accounting: the number of
  /// per-assistant-message records the scan state keeps resident.
  pub(crate) fn retained_entries(&self) -> usize {
    self.assistant_usage_by_id.len()
  }

  /// Record the billed assistant, moving an escaped ID out of the parser.
  pub(crate) fn fold_assistant(&mut self, id: Cow<'_, str>, usage: Option<Usage>) {
    if let Some(usage) = usage {
      self.assistant_usage_by_id.insert(id.into_owned(), usage);
    }
  }

  /// TS `foldSessionScanLine`: a `child_usage_attributed` entry folds
  /// only when its target is already in the map — the latest aggregate
  /// replaces the raw block while every child block accumulates. A
  /// malformed attribution (missing aggregate or child block)
  /// contributes nothing; well-formed files always carry both.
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

  /// TS `foldSessionScanLine`: a `compaction` or `branch_summary`
  /// entry's own usage (the summarization call's billed block).
  pub(crate) fn fold_summarization(&mut self, usage: Option<Usage>) {
    if let Some(usage) = usage {
      self.summarization_usage.add_usage(&usage);
    }
  }

  /// The totals behind [`summary`](Self::summary): `own` subtracts the
  /// attributed child spend, `total` keeps it (the deletion capture reads
  /// both from the child's frozen file).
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

  /// TS `snapshotSessionInfo`'s total: the assistant aggregates plus the
  /// summarization calls, minus every attributed child block (clamped
  /// at zero to absorb attribution drift).
  #[must_use]
  pub fn summary(&self) -> Option<SessionUsageSummary> {
    session_usage_summary_from(&self.totals().own)
  }
}

/// The standalone scanner's minimal entry parse: only the usage fold's
/// fields, so unknown (and large) content is skipped by serde.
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
  /// The standalone scanner's dispatch: fold this parsed entry into a
  /// scan (the same fold the listing scan drives).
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

/// Whole-file scan over every parsable line: invalid lines contribute
/// nothing, exactly like the listing scan.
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

/// Whole-file own usage (the saved-row summary) for the one-off readers
/// outside the resumable scan: the saved-delete capture
/// (`saved_session_commands`), which reads the file once while it is
/// still alive. The listing surfaces, the worker's live row, and the
/// spawn ledger's tombstone fallback (`rlm_ledger`) all read the
/// resumable `session_store::read_session_info` instead.
#[must_use]
pub fn read_own_usage_summary(path: &Path) -> Option<SessionUsageSummary> {
  scan_file(path).and_then(|scan| scan.summary())
}

/// Whole-file own + total usage (the deletion capture reads both from the
/// child's frozen file: `own` for the child's own row, `total` for the
/// spend the parent's attribution carries).
#[must_use]
pub fn read_session_usage(path: &Path) -> Option<SessionUsageTotals> {
  scan_file(path).map(|scan| scan.totals())
}

#[cfg(test)]
#[path = "session_usage_tests.rs"]
mod tests;
