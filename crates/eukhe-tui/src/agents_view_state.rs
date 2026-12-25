use std::collections::HashMap;

use eukhe_types::daemon::agent_roster::AgentRosterStatus;
use serde_json::Value;

use crate::agents_view_forest::{session_title, NO_MESSAGES_PLACEHOLDER};
use crate::agents_view_search::score_search;
use crate::width::str_width;
/// Apply roster deltas in place: changed entries upsert by `agentId`, then removals win.
pub(crate) fn update_roster(
  roster: &mut Vec<Value>,
  changed: Vec<Value>,
  removed: Vec<String>,
  resync: bool,
) {
  if resync {
    roster.clear();
  }
  for entry in changed {
    let Some(agent_id) = entry.get("agentId").and_then(Value::as_str) else {
      continue;
    };
    if let Some(existing) = roster
      .iter_mut()
      .find(|row| row.get("agentId").and_then(Value::as_str) == Some(agent_id))
    {
      *existing = entry;
    } else {
      roster.push(entry);
    }
  }
  for agent_id in removed {
    roster.retain(|row| row.get("agentId").and_then(Value::as_str) != Some(agent_id.as_str()));
  }
}

/// One of the three sections every unified record sorts into. Declaration order is display priority.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
  Running,
  Idle,
  Inactive,
}

/// The display heading of a section.
#[must_use]
pub fn section_title(section: Section) -> &'static str {
  match section {
    Section::Running => "Running",
    Section::Idle => "Idle",
    Section::Inactive => "Inactive",
  }
}

fn section_from_status(status: AgentRosterStatus) -> Section {
  match status {
    AgentRosterStatus::Running => Section::Running,
    AgentRosterStatus::Idle => Section::Idle,
    AgentRosterStatus::Inactive => Section::Inactive,
  }
}

/// One merged row source: the live roster summary, the saved catalog row, or
/// both. Daemon data stays authoritative; saved data only enriches the
/// durable/search fields.
#[derive(Debug, Clone, PartialEq)]
pub struct UnifiedRecord {
  /// The slim session summary of a roster entry (`summary` field).
  pub daemon: Option<Value>,
  /// One saved-session catalog row (`session_list_item.session`).
  pub saved: Option<Value>,
  /// The supervisor's classification of the roster entry.
  pub status: Option<AgentRosterStatus>,
  /// The merged summary the row renders and acts on: derived once from
  /// `daemon` and `saved` at reconcile, then reused by rendering, filtering
  /// and action lookups instead of re-merging the JSON at every call.
  pub summary: Value,
  /// The stable UI key (first alias).
  pub identity: String,
  /// Every key this record is reachable by (selection survival).
  pub aliases: Vec<String>,
  pub section: Section,
  /// The picker's match targets: the SESSION column's title, the
  /// durable session id, and the cwd (see `agents_view_search`).
  pub search: SessionSearchText,
  /// The query-relevance score behind the ranked list (lower is better);
  /// `None` for retained ancestors and unqueried rosters.
  pub search_score: Option<f64>,
}

/// Aliases accumulate in catalog order. Only the last saved row enriches the summary.
struct PendingUnifiedRecord<'a> {
  daemon: Option<&'a Value>,
  saved: Option<&'a Value>,
  section: Section,
  status: Option<AgentRosterStatus>,
  identity: String,
  aliases: Vec<String>,
}

impl PendingUnifiedRecord<'_> {
  fn finish(self) -> UnifiedRecord {
    let summary = merge_summary(self.daemon, self.saved);
    let search = record_search_text(self.daemon, self.saved, &summary);
    UnifiedRecord {
      daemon: self.daemon.cloned(),
      saved: self.saved.cloned(),
      status: self.status,
      summary,
      identity: self.identity,
      aliases: self.aliases,
      section: self.section,
      search,
      search_score: None,
    }
  }
}

fn get_str<'a>(value: &'a Value, field: &str) -> Option<&'a str> {
  value
    .get(field)
    .and_then(Value::as_str)
    .filter(|s| !s.is_empty())
}

/// The canonical file identity (TS canonicalizes; the saved catalog already
/// serves absolute paths, so lexical normalization is enough here).
fn file_identity(path: &str) -> String {
  format!("file:{path}")
}

/// The aliases of one roster entry summary, in TS order.
fn daemon_aliases(summary: &Value) -> Vec<String> {
  let mut aliases = Vec::new();
  if get_str(summary, "runtimeKind") == Some("subagent") && summary.get("rlmChildId").is_some() {
    let agent_id = eukhe_types::daemon::agent_roster::roster_agent_id_for_summary(summary);
    aliases.push(format!("agent:{agent_id}"));
  }
  if let Some(file) = get_str(summary, "sessionFile") {
    aliases.push(file_identity(file));
  }
  if let Some(id) = get_str(summary, "sessionId") {
    aliases.push(format!("session:{id}"));
  }
  if let Some(active) = get_str(summary, "activeSessionId") {
    aliases.push(format!("active:{active}"));
  }
  if let Some(id) = get_str(summary, "id") {
    aliases.push(format!("active:{id}"));
  }
  aliases
}

fn saved_aliases(saved: &Value) -> Vec<String> {
  let mut aliases = Vec::new();
  if let Some(path) = get_str(saved, "path") {
    aliases.push(file_identity(path));
  }
  if let Some(id) = get_str(saved, "id") {
    aliases.push(format!("session:{id}"));
  }
  aliases
}

/// The SESSION column's width cap (TS `buildCompactAgentsViewLayout`'s
/// `Math.min(28, ...)`, which `build_layout` mirrors): the widest the
/// name column ever renders.
const SESSION_NAME_COLUMN_MAX_CELLS: usize = 28;

/// The widest title the SESSION column renders: the column cap minus the
/// two cells every agent row spends on its icon and gap (nested rows
/// render strictly less).
const SESSION_TITLE_MAX_CELLS: usize = SESSION_NAME_COLUMN_MAX_CELLS - 2;

/// The picker's name target: the SESSION column's own title -- the same
/// `session_title` ladder over the same merged summary the row renders --
/// clipped by the column's own truncation rule at the column's own cap.
/// The corpus never carries text the column cannot display: a
/// prompt-derived title is searchable exactly as far as the column shows
/// it, and the TS transcript corpus (`allMessagesText`) stays excluded.
fn session_search_name(summary: &Value) -> String {
  truncate_text(&session_title(summary), SESSION_TITLE_MAX_CELLS)
}

/// The picker targets of one unified record: the SESSION column's own
/// title as the name target, plus the durable session id and the cwd.
/// Daemon data wins for the id and cwd; a saved row fills the gaps.
fn record_search_text(
  daemon: Option<&Value>,
  saved: Option<&Value>,
  summary: &Value,
) -> SessionSearchText {
  let pick = |live_field: &str, saved_field: &str| {
    daemon
      .and_then(|row| get_str(row, live_field))
      .or_else(|| saved.and_then(|row| get_str(row, saved_field)))
      .unwrap_or_default()
      .to_string()
  };
  SessionSearchText {
    name: session_search_name(summary),
    id: pick("sessionId", "id"),
    cwd: pick("cwd", "cwd"),
  }
}

/// Merge the live roster entries and the saved catalog rows into unified
/// records without inventing runtime ancestry: roster data wins, saved rows
/// only join through a shared alias and enrich search text.
pub fn reconcile_unified_sessions(roster: &[Value], saved: &[Value]) -> Vec<UnifiedRecord> {
  let mut records = Vec::new();
  let mut by_alias: HashMap<String, usize> = HashMap::new();

  for entry in roster {
    let summary = &entry["summary"];
    if get_str(summary, "lifecycle") != Some("live") {
      continue;
    }
    let aliases = daemon_aliases(summary);
    let Some(identity) = aliases.first().cloned() else {
      continue;
    };
    let status = crate::subagents::explicit_status(entry);
    let index = records.len();
    for alias in &aliases {
      by_alias.insert(alias.clone(), index);
    }
    records.push(PendingUnifiedRecord {
      daemon: Some(summary),
      section: status.map_or(Section::Idle, section_from_status),
      saved: None,
      status,
      identity,
      aliases,
    });
  }

  for row in saved {
    let aliases = saved_aliases(row);
    let joined = aliases
      .iter()
      .find_map(|alias| by_alias.get(alias))
      .copied();
    if let Some(index) = joined {
      let record = &mut records[index];
      record.saved = Some(row);
      for alias in &aliases {
        if !record.aliases.contains(alias) {
          record.aliases.push(alias.clone());
        }
        by_alias.insert(alias.clone(), index);
      }
      continue;
    }
    let Some(identity) = aliases.first().cloned() else {
      continue;
    };
    let index = records.len();
    for alias in &aliases {
      by_alias.insert(alias.clone(), index);
    }
    records.push(PendingUnifiedRecord {
      daemon: None,
      saved: Some(row),
      section: Section::Inactive,
      status: None,
      identity,
      aliases,
    });
  }
  records
    .into_iter()
    .map(PendingUnifiedRecord::finish)
    .collect()
}

/// The merged summary a row renders and acts on (TS `summaryForUnifiedRecord`):
/// the live summary when one exists, with saved fields filling the gaps;
/// saved-only records synthesize the archived shape. Records cache the result
/// of this merge at reconcile, so action lookups read the same summary the
/// row rendered instead of re-merging the JSON.
#[must_use]
pub fn summary_for_record(record: &UnifiedRecord) -> Value {
  record.summary.clone()
}

fn merge_summary(daemon: Option<&Value>, saved: Option<&Value>) -> Value {
  if let Some(daemon) = daemon {
    let mut merged = daemon.clone();
    if let Some(saved) = saved {
      // Saved fields only fill gaps in the live summary (TS
      // `summaryForUnifiedRecord`); live data stays authoritative.
      let enrich = |merged: &mut Value, field: &str, source: &str| {
        if merged.get(field).is_none_or(Value::is_null) {
          if let Some(value) = saved.get(source).filter(|value| !value.is_null()) {
            merged[field] = value.clone();
          }
        }
      };
      enrich(&mut merged, "sessionName", "name");
      enrich(&mut merged, "firstMessage", "firstMessage");
      enrich(&mut merged, "usage", "usage");
      enrich(&mut merged, "sessionFile", "sessionFile");
      enrich(&mut merged, "parentSessionPath", "parentSessionPath");
      enrich(&mut merged, "created", "created");
      enrich(&mut merged, "modified", "modified");
      enrich(&mut merged, "lastActivityAt", "modified");
      if merged.get("model").is_none_or(Value::is_null) {
        if let Some(model) = saved.get("model") {
          merged["model"] = json_model(model);
        }
      }
      enrich(&mut merged, "thinkingLevel", "thinkingLevel");
    }
    merged
  } else {
    let saved = saved.unwrap_or(&Value::Null);
    let id = get_str(saved, "id").unwrap_or_default();
    let modified = get_str(saved, "modified").unwrap_or_default();
    let created = get_str(saved, "created").unwrap_or_default();
    let mut summary = serde_json::json!({
        "id": id,
        "sessionId": id,
        "lifecycle": "archived",
        "activity": "idle",
        "isSessionActive": false,
        // TS synthesizes the runtime kind from the saved depth (a saved
        // child with a parent path but no depth is depth 1).
        "runtimeKind": if saved.get("rlmDepth").and_then(Value::as_u64)
            .unwrap_or_else(|| u64::from(saved.get("parentSessionPath").is_some()))
            > 0 { "subagent" } else { "top-level" },
        "cwd": &saved["cwd"],
        "sessionFile": &saved["path"],
        "parentSessionPath": &saved["parentSessionPath"],
        "rlmDepth": &saved["rlmDepth"],
        "sessionName": &saved["name"],
        "isStreaming": false,
        "isCompacting": false,
        "attachedClients": 0,
        "messageCount": &saved["messageCount"],
        "created": created,
        "modified": modified,
        "lastActivityAt": modified,
        "firstMessage": &saved["firstMessage"],
        "model": json_model(&saved["model"]),
    });
    // A saved row without a persisted level stays key-absent, like the
    // daemon's saved-session summary rows.
    if let Some(level) = saved.get("thinkingLevel").filter(|value| !value.is_null()) {
      summary["thinkingLevel"] = level.clone();
    }
    summary
  }
}

fn json_model(model: &Value) -> Value {
  serde_json::json!({ "id": &model["modelId"], "provider": &model["provider"] })
}

/// A tempfile-created test cwd (`/tmp/.tmpXXXX` or macOS
/// `/var/folders/.../T/.tmpXXXX`) belongs to a throwaway test session, not a
/// user conversation.
fn is_temp_test_cwd(cwd: &str) -> bool {
  let path = std::path::Path::new(cwd);
  let Some(name) = path.file_name().and_then(std::ffi::OsStr::to_str) else {
    return false;
  };
  name.starts_with(".tmp")
    && path.parent().is_some_and(|parent| {
      let parent = parent.to_string_lossy();
      parent == "/tmp" || (parent.starts_with("/var/folders/") && parent.ends_with("/T"))
    })
}

/// A saved-only row produced by test harnesses: a tempfile cwd or the faux
/// verification provider. Live roster rows are never classified here.
fn is_test_saved_row(saved: &Value) -> bool {
  get_str(saved, "cwd").is_some_and(is_temp_test_cwd)
    || saved
      .get("model")
      .and_then(|model| get_str(model, "provider"))
      .is_some_and(|provider| provider == "faux")
}

/// Hide abandoned empty catalog rows (TS `filterEmptyAgentsViewSessions`):
/// an inactive row with no messages, name, usage, or transcript stays out
/// unless the session is the view's anchor. Inactive test artifacts (temp cwd
/// or faux provider) stay out even when they recorded messages.
pub fn filter_empty_sessions(records: &[UnifiedRecord], preserved: &[&str]) -> Vec<UnifiedRecord> {
  let by_alias = alias_indices(records);
  let mut retained = vec![false; records.len()];
  for (index, record) in records.iter().enumerate() {
    let summary = &record.summary;
    let preserved_row = get_str(summary, "sessionId").is_some_and(|id| preserved.contains(&id));
    let test_artifact =
      record.daemon.is_none() && record.saved.as_ref().is_some_and(is_test_saved_row);
    let keep_row = preserved_row
      || (!test_artifact
        && (record.section != Section::Inactive
          || get_str(summary, "activeSessionId").is_some()
          || summary.get("isSessionActive") == Some(&Value::Bool(true))
          || summary
            .get("attachedClients")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            > 0
          || summary
            .get("messageCount")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            > 0
          || get_str(summary, "sessionName").is_some()
          || get_str(summary, "firstMessage").is_some_and(|text| {
            let text = text.trim();
            !text.is_empty() && text != NO_MESSAGES_PLACEHOLDER
          })
          || summary
            .get("usage")
            .and_then(|usage| usage.get("cost"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            > 0.0
          || crate::subagents::is_subagent_summary(summary)));
    if keep_row {
      retain_ancestors(records, &by_alias, &mut retained, index);
    }
  }
  records
    .iter()
    .enumerate()
    .filter(|(index, _)| retained[*index])
    .map(|(_, record)| record.clone())
    .collect()
}

pub use crate::agents_view_search::{parse_search_query, ParsedSearchQuery, SessionSearchText};

/// The keys by which a record's parent is referenced (TS `getParentKeys`).
pub(crate) fn parent_keys(record: &UnifiedRecord) -> Vec<String> {
  let mut keys = record
    .daemon
    .as_ref()
    .map_or_else(Vec::new, crate::subagents::summary_parent_keys);
  if let Some(parent) = record
    .saved
    .as_ref()
    .and_then(|saved| get_str(saved, "parentSessionPath"))
  {
    keys.push(file_identity(parent));
  }
  keys
}

/// Map every alias of every record to its index in `records`.
pub(crate) fn alias_indices(records: &[UnifiedRecord]) -> HashMap<&str, usize> {
  records
    .iter()
    .enumerate()
    .flat_map(|(index, record)| {
      record
        .aliases
        .iter()
        .map(move |alias| (alias.as_str(), index))
    })
    .collect()
}

/// Mark `index` and every ancestor reachable through parent aliases retained.
fn retain_ancestors(
  records: &[UnifiedRecord],
  by_alias: &HashMap<&str, usize>,
  retained: &mut [bool],
  index: usize,
) {
  let mut current = Some(index);
  while let Some(position) = current {
    if retained[position] {
      break;
    }
    retained[position] = true;
    current = parent_keys(&records[position])
      .iter()
      .find_map(|key| by_alias.get(key.as_str()))
      .copied();
  }
}

/// TS `filterUnifiedSessions`: keep the matching records plus every
/// ancestor, so the hierarchy leading to a match stays reachable (a child
/// hit keeps its parent rows in the set). Catalog order decides nesting;
/// hits carry their relevance score (`search_score`, lower is better) for
/// the view's ranked rendering, retained ancestors keep `None`.
#[must_use]
pub fn filter_unified_sessions(
  records: &[UnifiedRecord],
  query: &ParsedSearchQuery,
) -> Vec<UnifiedRecord> {
  let by_alias = alias_indices(records);
  let mut retained = vec![false; records.len()];
  let mut scores = vec![None; records.len()];
  for index in 0..records.len() {
    // Every directly matching record carries its score, even one
    // already retained as an ancestor of an earlier hit.
    let Some(score) = score_search(&records[index].search, query) else {
      continue;
    };
    scores[index] = Some(score);
    retain_ancestors(records, &by_alias, &mut retained, index);
  }
  records
    .iter()
    .enumerate()
    .filter(|(index, _)| retained[*index])
    .map(|(index, record)| {
      let mut record = record.clone();
      record.search_score = scores[index];
      record
    })
    .collect()
}

/// Epoch milliseconds from an RFC 3339 timestamp (`YYYY-MM-DDTHH:MM:SS.sssZ`).
pub(crate) fn iso_to_unix_ms(iso: &str) -> Option<i64> {
  let stamp = eukhe_types::calendar::UtcPrefix::<i64>::parse(iso)?;
  let [hour, minute, second] = stamp.clock;
  let mut millis = 0;
  if let Some(fraction) = stamp.suffix.strip_prefix('.') {
    let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 {
      // The original decimal, including the dot, keeps the legacy f64 rounding.
      let fraction: f64 = stamp.suffix[..=digits].parse().ok()?;
      millis = (fraction * 1000.0) as i64;
    }
  }
  let days = eukhe_types::calendar::days_from_civil(stamp.year, stamp.month, stamp.day);
  Some(((days * 86_400 + hour * 3_600 + minute * 60 + second) * 1000) + millis)
}

pub(crate) fn timestamp_ms(value: Option<&str>) -> i64 {
  value.and_then(iso_to_unix_ms).unwrap_or(0)
}

/// Relative age (`s`/`m`/`h`/`d`, TS `formatAgentsViewRelativeTime`).
pub fn relative_age(value: Option<&str>, now_ms: u64) -> String {
  let Some(ms) = value.and_then(iso_to_unix_ms) else {
    return String::new();
  };
  let seconds = ((now_ms as i64 - ms) / 1000).max(0) as u64;
  if seconds < 60 {
    return format!("{seconds}s");
  }
  let minutes = seconds / 60;
  if minutes < 60 {
    return format!("{minutes}m");
  }
  let hours = minutes / 60;
  if hours < 24 {
    return format!("{hours}h");
  }
  format!("{}d", hours / 24)
}

/// The column layout of the list (TS `buildCompactAgentsViewLayout`).
/// Borrowed from the rows it was built from: it lives one draw, and its
/// detail keys ride the rows' identities without re-owning them.
pub struct RowLayout<'a> {
  pub legend: String,
  pub name_width: usize,
  pub model_width: usize,
  pub details: HashMap<&'a str, String>,
}

fn table_cell(value: &str, width: usize) -> String {
  let truncated = truncate_text(value, width);
  format!(
    "{truncated}{}",
    " ".repeat(width.saturating_sub(str_width(&truncated)))
  )
}

/// Hard-truncate to a display width (no ellipsis, TS `truncateToWidth(_, "")`).
pub(crate) fn truncate_text(value: &str, width: usize) -> String {
  let mut out = String::new();
  let mut used = 0usize;
  for ch in value.chars() {
    let ch_width = crate::width::char_width(ch);
    if used + ch_width > width {
      break;
    }
    out.push(ch);
    used += ch_width;
  }
  out
}

pub(crate) fn now_ms() -> u64 {
  crate::budget_text::now_ms()
}

fn pad_start(value: &str, width: usize) -> String {
  format!(
    "{}{value}",
    " ".repeat(width.saturating_sub(str_width(value)))
  )
}

/// Compute the compact column layout for the rows at `width`.
#[must_use]
pub fn build_layout(
  rows: &[crate::agents_view_forest::AgentsViewRow],
  width: usize,
) -> RowLayout<'_> {
  // TS `buildCompactAgentsViewLayout` (:3078) excludes the program's
  // code rows: they contribute no columns and read no detail cell.
  let rows: Vec<_> = rows
    .iter()
    .filter(|row| row.kind != crate::agents_view_forest::RowKind::Code)
    .collect();
  let cost_width = rows
    .iter()
    .map(|row| str_width(&format!("${:.2}", row.cost)))
    .max()
    .unwrap_or(0)
    .max(4);
  let age_width = rows
    .iter()
    .map(|row| str_width(&row.age))
    .max()
    .unwrap_or(0)
    .max(3);
  let details_width = cost_width + 2 + age_width;
  let available = width.saturating_sub(details_width + 4);
  let desired_model = rows
    .iter()
    .map(|row| str_width(&row.model))
    .max()
    .unwrap_or(0)
    .max(12);
  let model_width = desired_model.min(32).min(available.saturating_sub(12));
  let name_width = (available.saturating_sub(model_width)).min(SESSION_NAME_COLUMN_MAX_CELLS);
  let detail_line = |cost: &str, age: &str| {
    format!(
      "{}  {}",
      pad_start(cost, cost_width),
      pad_start(age, age_width)
    )
  };
  let mut headings = vec![
    table_cell("Session", name_width),
    table_cell("Model", model_width),
  ];
  headings.push(detail_line("Cost", "Age"));
  let details = rows
    .iter()
    .map(|row| {
      (
        row.identity.as_str(),
        detail_line(&format!("${:.2}", row.cost), &row.age),
      )
    })
    .collect();
  RowLayout {
    legend: table_cell(&headings.join("  "), width),
    name_width,
    model_width,
    details,
  }
}

#[cfg(test)]
#[path = "agents_view_state_tests.rs"]
mod tests;
