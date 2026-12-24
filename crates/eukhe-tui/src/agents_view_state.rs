use std::collections::HashMap;

use eukhe_types::daemon::agent_roster::AgentRosterStatus;
use serde_json::Value;

use crate::agents_view_forest::{session_title, NO_MESSAGES_PLACEHOLDER};
use crate::agents_view_search::score_search;
use crate::width::str_width;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
  Running,
  Idle,
  Inactive,
}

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

#[derive(Debug, Clone, PartialEq)]
pub struct UnifiedRecord {
  pub daemon: Option<Value>,
  pub saved: Option<Value>,
  pub status: Option<AgentRosterStatus>,
  pub summary: Value,
  pub identity: String,
  pub aliases: Vec<String>,
  pub section: Section,
  pub search: SessionSearchText,
  pub search_score: Option<f64>,
}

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

fn file_identity(path: &str) -> String {
  format!("file:{path}")
}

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

const SESSION_NAME_COLUMN_MAX_CELLS: usize = 28;

const SESSION_TITLE_MAX_CELLS: usize = SESSION_NAME_COLUMN_MAX_CELLS - 2;

fn session_search_name(summary: &Value) -> String {
  truncate_text(&session_title(summary), SESSION_TITLE_MAX_CELLS)
}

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

#[must_use]
pub fn summary_for_record(record: &UnifiedRecord) -> Value {
  record.summary.clone()
}

fn merge_summary(daemon: Option<&Value>, saved: Option<&Value>) -> Value {
  if let Some(daemon) = daemon {
    let mut merged = daemon.clone();
    if let Some(saved) = saved {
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
    if let Some(level) = saved.get("thinkingLevel").filter(|value| !value.is_null()) {
      summary["thinkingLevel"] = level.clone();
    }
    summary
  }
}

fn json_model(model: &Value) -> Value {
  serde_json::json!({ "id": &model["modelId"], "provider": &model["provider"] })
}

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

fn is_test_saved_row(saved: &Value) -> bool {
  get_str(saved, "cwd").is_some_and(is_temp_test_cwd)
    || saved
      .get("model")
      .and_then(|model| get_str(model, "provider"))
      .is_some_and(|provider| provider == "faux")
}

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

#[must_use]
pub fn filter_unified_sessions(
  records: &[UnifiedRecord],
  query: &ParsedSearchQuery,
) -> Vec<UnifiedRecord> {
  let by_alias = alias_indices(records);
  let mut retained = vec![false; records.len()];
  let mut scores = vec![None; records.len()];
  for index in 0..records.len() {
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

pub(crate) fn iso_to_unix_ms(iso: &str) -> Option<i64> {
  let stamp = eukhe_types::calendar::UtcPrefix::<i64>::parse(iso)?;
  let [hour, minute, second] = stamp.clock;
  let mut millis = 0;
  if let Some(fraction) = stamp.suffix.strip_prefix('.') {
    let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 {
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
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |d| d.as_millis() as u64)
}

fn pad_start(value: &str, width: usize) -> String {
  format!(
    "{}{value}",
    " ".repeat(width.saturating_sub(str_width(value)))
  )
}

#[must_use]
pub fn build_layout(
  rows: &[crate::agents_view_forest::AgentsViewRow],
  width: usize,
) -> RowLayout<'_> {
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
mod tests {
  use super::*;
  use crate::agents_view_forest::session_title;
  use serde_json::json;

  fn roster_entry(agent: &str, status: &str, summary: &Value) -> Value {
    json!({ "agentId": agent, "status": status, "summary": summary })
  }

  #[test]
  fn reconcile_joins_live_and_saved_by_alias() {
    let roster = vec![roster_entry(
      "s1",
      "idle",
      &json!({ "sessionId": "s1", "lifecycle": "live", "activeSessionId": "a1", "sessionFile": "/x/s1.jsonl", "firstMessage": "fix the bug" }),
    )];
    let saved = vec![json!({
        "id": "s1",
        "path": "/x/s1.jsonl",
        "name": "Bug fix",
        "messageCount": 4,
    })];
    let records = reconcile_unified_sessions(&roster, &saved);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].section, Section::Idle);
    assert_eq!(records[0].identity, "file:/x/s1.jsonl");
    assert_eq!(records[0].search.name, "Bug fix");
    assert_eq!(records[0].search.id, "s1");
    let summary = summary_for_record(&records[0]);
    assert_eq!(summary["firstMessage"], "fix the bug");
    assert_eq!(summary["sessionName"], "Bug fix");
  }

  #[test]
  fn reconcile_hides_draft_roster_rows() {
    let roster = vec![
      roster_entry(
        "draft",
        "idle",
        &json!({
            "sessionId": "draft",
            "lifecycle": "draft",
            "activeSessionId": "d1",
            "sessionFile": "/x/draft.jsonl",
        }),
      ),
      roster_entry(
        "child",
        "idle",
        &json!({
            "sessionId": "child",
            "lifecycle": "live",
            "runtimeKind": "subagent",
            "rlmChildId": "kid",
            "parentSessionPath": "/x/parent.jsonl",
            "messageCount": 0,
        }),
      ),
    ];
    let records = reconcile_unified_sessions(&roster, &[]);
    assert_eq!(records.len(), 1);
    assert_eq!(
      get_str(records[0].daemon.as_ref().unwrap(), "sessionId"),
      Some("child")
    );
  }

  #[test]
  fn summary_merges_the_saved_thinking_level() {
    let roster = vec![roster_entry(
      "s1",
      "idle",
      &json!({
          "sessionId": "s1", "lifecycle": "live", "activeSessionId": "a1",
          "sessionFile": "/x/s1.jsonl",
          "model": { "id": "mock-1", "provider": "battery" },
      }),
    )];
    let saved = vec![json!({
        "id": "s1",
        "path": "/x/s1.jsonl",
        "model": { "provider": "battery", "modelId": "mock-1" },
        "thinkingLevel": "high",
        "messageCount": 2,
    })];
    let records = reconcile_unified_sessions(&roster, &saved);
    let summary = summary_for_record(&records[0]);
    assert_eq!(summary["thinkingLevel"], json!("high"));
    let roster_with_level = vec![roster_entry(
      "s1",
      "idle",
      &json!({
          "sessionId": "s1", "lifecycle": "live", "activeSessionId": "a1",
          "sessionFile": "/x/s1.jsonl",
          "model": { "id": "mock-1", "provider": "battery" },
          "thinkingLevel": "medium",
      }),
    )];
    let records = reconcile_unified_sessions(&roster_with_level, &saved);
    let summary = summary_for_record(&records[0]);
    assert_eq!(summary["thinkingLevel"], json!("medium"));

    let saved_only = vec![json!({
        "id": "s2",
        "path": "/x/s2.jsonl",
        "model": { "provider": "battery", "modelId": "mock-1" },
        "thinkingLevel": "high",
        "messageCount": 3,
    })];
    let records = reconcile_unified_sessions(&[], &saved_only);
    let summary = summary_for_record(&records[0]);
    assert_eq!(summary["thinkingLevel"], json!("high"));
    assert_eq!(
      crate::agents_view_forest::session_model(&summary),
      "mock-1:high"
    );
    let bare = vec![json!({ "id": "s3", "path": "/x/s3.jsonl", "messageCount": 3 })];
    let records = reconcile_unified_sessions(&[], &bare);
    assert!(summary_for_record(&records[0])
      .get("thinkingLevel")
      .is_none());
  }

  #[test]
  fn saved_only_rows_are_inactive_and_survive_the_empty_filter() {
    let saved = vec![json!({
        "id": "s2",
        "path": "/x/s2.jsonl",
        "firstMessage": "hello world",
        "messageCount": 3,
    })];
    let records = reconcile_unified_sessions(&[], &saved);
    assert_eq!(records[0].section, Section::Inactive);
    let filtered = filter_empty_sessions(&records, &[]);
    assert_eq!(filtered.len(), 1);
    let empty = vec![json!({ "id": "s3", "path": "/x/s3.jsonl", "messageCount": 0 })];
    let records = reconcile_unified_sessions(&[], &empty);
    assert_eq!(filter_empty_sessions(&records, &[]).len(), 0);
    assert_eq!(filter_empty_sessions(&records, &["s3"]).len(), 1);
  }

  #[test]
  fn inactive_test_artifacts_are_filtered_unless_preserved() {
    let saved = vec![
      json!({
          "id": "temp",
          "path": "/x/temp.jsonl",
          "cwd": "/tmp/.tmpabc123",
          "firstMessage": "run tests",
          "messageCount": 2,
      }),
      json!({
          "id": "mac-temp",
          "path": "/x/mac-temp.jsonl",
          "cwd": "/var/folders/ab/cd/T/.tmpXYZ",
          "firstMessage": "run tests",
          "messageCount": 2,
      }),
      json!({
          "id": "faux",
          "path": "/x/faux.jsonl",
          "cwd": "/work/repo",
          "model": { "provider": "faux", "modelId": "faux-1" },
          "firstMessage": "test",
          "messageCount": 2,
      }),
      json!({
          "id": "real",
          "path": "/x/real.jsonl",
          "cwd": "/work/repo",
          "model": { "provider": "anthropic", "modelId": "claude" },
          "firstMessage": "real work",
          "messageCount": 2,
      }),
    ];
    let records = reconcile_unified_sessions(&[], &saved);
    let filtered = filter_empty_sessions(&records, &[]);
    let identities: Vec<&str> = filtered
      .iter()
      .map(|record| record.identity.as_str())
      .collect();
    assert_eq!(identities, vec!["file:/x/real.jsonl"]);
    let anchored = filter_empty_sessions(&records, &["temp"]);
    assert!(anchored
      .iter()
      .any(|record| record.identity == "file:/x/temp.jsonl"));
  }

  #[test]
  fn rows_sort_by_section_then_recency() {
    let roster = vec![
      roster_entry(
        "idle-old",
        "idle",
        &json!({ "sessionId": "i", "lifecycle": "live", "created": "2024-01-01T00:00:00.000Z" }),
      ),
      roster_entry(
        "run",
        "running",
        &json!({ "sessionId": "r", "lifecycle": "live" }),
      ),
    ];
    let saved = vec![json!({
        "id": "arch",
        "path": "/x/arch.jsonl",
        "firstMessage": "old chat",
        "messageCount": 2,
    })];
    let records = reconcile_unified_sessions(&roster, &saved);
    let rows = crate::agents_view_forest::build_rows::<std::collections::hash_map::RandomState>(
      &records,
      None,
      &std::collections::HashSet::default(),
      &std::collections::HashSet::default(),
      &std::collections::HashMap::default(),
      None,
    );
    assert_eq!(rows[0].section, Section::Running);
    assert_eq!(rows[1].section, Section::Idle);
    assert_eq!(rows[2].section, Section::Inactive);
    assert_eq!(rows[2].model, "-");
  }

  #[test]
  fn search_matches_the_restricted_corpus_case_insensitively() {
    let saved = vec![json!({
        "id": "sess-alpha",
        "path": "/x/alpha.jsonl",
        "name": "RoSTER worker",
        "firstMessage": "deploy the Gateway",
        "allMessagesText": "the gateway probe returned 503 twice",
        "cwd": "/home/u/API-server",
        "parentSessionPath": "/x/parent.jsonl",
    })];
    let records = reconcile_unified_sessions(&[], &saved);
    let targets = &records[0].search;
    for query in ["alpha", "roster", "ROSTER", "api-server", "sess-al"] {
      let parsed = parse_search_query(query);
      assert!(
        score_search(targets, &parsed).is_some(),
        "query {query:?} should match the restricted corpus"
      );
    }
    assert!(score_search(targets, &parse_search_query("rtwr")).is_some());
    for query in [
      "deploy the gateway",
      "GATEWAY PROBE",
      "gateway deploy finished",
      "alpha.jsonl",
      "parent.jsonl",
      "503",
      "zebra",
    ] {
      let parsed = parse_search_query(query);
      assert!(
        score_search(targets, &parsed).is_none(),
        "query {query:?} must not match content or path fields"
      );
    }
  }

  #[test]
  fn merged_records_take_the_live_name() {
    let roster = vec![roster_entry(
      "s1",
      "idle",
      &json!({
          "sessionId": "s1",
          "lifecycle": "live",
          "activeSessionId": "a1",
          "sessionFile": "/x/s1.jsonl",
          "sessionName": "tuned retry policy",
          "cwd": "/work/retry",
      }),
    )];
    let saved = vec![json!({
        "id": "s1",
        "path": "/x/s1.jsonl",
        "name": "stale catalog name",
        "allMessagesText": "we bumped the backoff ceiling to 30s",
    })];
    let records = reconcile_unified_sessions(&roster, &saved);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].search.name, "tuned retry policy");
    assert_eq!(records[0].search.id, "s1");
    assert_eq!(records[0].search.cwd, "/work/retry");
    assert!(score_search(&records[0].search, &parse_search_query("retry")).is_some());
    assert!(score_search(&records[0].search, &parse_search_query("backoff")).is_none());
  }

  #[test]
  fn search_retains_the_ancestors_of_a_match() {
    let saved = vec![
      json!({
          "id": "parent",
          "path": "/x/parent.jsonl",
          "name": "root agent",
          "firstMessage": "orchestrate",
          "messageCount": 1,
      }),
      json!({
          "id": "child",
          "path": "/x/child.jsonl",
          "parentSessionPath": "/x/parent.jsonl",
          "name": "child agent",
          "firstMessage": "find the fibonacci bug",
          "messageCount": 1,
      }),
    ];
    let records = reconcile_unified_sessions(&[], &saved);
    let filtered = filter_unified_sessions(&records, &parse_search_query("child"));
    let titles: Vec<&str> = filtered
      .iter()
      .map(|record| {
        get_str(record.saved.as_ref().unwrap_or(&Value::Null), "name").unwrap_or_default()
      })
      .collect();
    assert_eq!(titles, vec!["root agent", "child agent"]);
    assert_eq!(
      filter_unified_sessions(&records, &parse_search_query("zebra")).len(),
      0
    );
    let parent_only = filter_unified_sessions(&records, &parse_search_query("root"));
    assert_eq!(parent_only.len(), 1);
    assert_eq!(
      get_str(parent_only[0].saved.as_ref().unwrap(), "name"),
      Some("root agent")
    );
  }

  #[test]
  fn title_prefers_name_then_first_message() {
    let named = json!({ "sessionId": "s1", "sessionName": "  My  session ", "cwd": "/a/b" });
    assert_eq!(session_title(&named), "My session");
    let from_cwd = json!({ "sessionId": "s1", "cwd": "/a/b" });
    assert_eq!(session_title(&from_cwd), "b");
    let bare = json!({ "sessionId": "s1" });
    assert_eq!(session_title(&bare), "s1");
  }

  #[test]
  fn relative_age_buckets() {
    let base = 1_735_689_600u64;
    let iso = |seconds: i64, minutes: i64| {
      let total = base as i64 + seconds + minutes * 60;
      let days = total.div_euclid(86_400);
      let secs_of_day = total.rem_euclid(86_400);
      let (year, month, day) = civil_test(days);
      format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.000Z",
        secs_of_day / 3600,
        (secs_of_day % 3600) / 60,
        secs_of_day % 60
      )
    };
    let now = base * 1000;
    assert_eq!(relative_age(Some(&iso(-30, 0)), now), "30s");
    assert_eq!(relative_age(Some(&iso(0, -5)), now), "5m");
    assert_eq!(relative_age(Some(&iso(0, -3 * 60)), now), "3h");
    assert_eq!(relative_age(Some(&iso(0, -30 * 60 * 24)), now), "30d");
    assert_eq!(relative_age(None, now), "");
  }

  fn civil_test(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
  }

  #[test]
  fn layout_legend_and_details() {
    let roster = vec![roster_entry(
      "s1",
      "running",
      &json!({
          "sessionId": "s1",
          "lifecycle": "live",
          "usage": { "cost": 1.5 },
      }),
    )];
    let records = reconcile_unified_sessions(&roster, &[]);
    let rows = crate::agents_view_forest::build_rows::<std::collections::hash_map::RandomState>(
      &records,
      None,
      &std::collections::HashSet::default(),
      &std::collections::HashSet::default(),
      &std::collections::HashMap::default(),
      None,
    );
    let layout = build_layout(&rows, 120);
    assert!(layout.legend.contains("Session"));
    assert!(layout.legend.contains("Model"));
    assert!(layout.legend.contains("Cost"));
    assert_eq!(layout.details["session:s1"].trim_end(), "$1.50");
  }

  #[test]
  fn saved_only_age_reads_modified_first_and_falls_back_to_created() {
    let now = now_ms();
    let iso = |ms: i64| {
      let total = ms.div_euclid(1000);
      let days = total.div_euclid(86_400);
      let secs_of_day = total.rem_euclid(86_400);
      let (year, month, day) = civil_test(days);
      format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.000Z",
        secs_of_day / 3600,
        (secs_of_day % 3600) / 60,
        secs_of_day % 60
      )
    };
    let created_days_ago = iso(now as i64 - 3 * 86_400_000);
    let modified_minutes_ago = iso(now as i64 - 5 * 60_000);
    let saved = vec![json!({
        "id": "old-record",
        "path": "/x/old-record.jsonl",
        "firstMessage": "old task",
        "messageCount": 2,
        "created": created_days_ago,
        "modified": modified_minutes_ago,
    })];
    let records = reconcile_unified_sessions(&[], &saved);
    let rows = crate::agents_view_forest::build_rows::<std::collections::hash_map::RandomState>(
      &records,
      None,
      &std::collections::HashSet::default(),
      &std::collections::HashSet::default(),
      &std::collections::HashMap::default(),
      None,
    );
    let age = rows
      .iter()
      .find(|row| row.identity.contains("old-record"))
      .map_or_else(
        || {
          panic!(
            "no row for the old record, identities: {:?}",
            rows.iter().map(|row| &row.identity).collect::<Vec<_>>()
          )
        },
        |row| row.age.clone(),
      );
    assert_eq!(age, "5m");
  }

  #[test]
  fn an_unnamed_sessions_prompt_derived_title_matches() {
    let roster = vec![roster_entry(
      "hey",
      "idle",
      &json!({
          "sessionId": "hey-01", "lifecycle": "live",
          "sessionFile": "/x/hey-01.jsonl",
          "firstMessage": "hey",
      }),
    )];
    let records = reconcile_unified_sessions(&roster, &[]);
    assert_eq!(records[0].search.name, "hey");
    for query in ["hey", "HEY", "Hey"] {
      let filtered = filter_unified_sessions(&records, &parse_search_query(query));
      assert_eq!(
        filtered.len(),
        1,
        "{query:?} finds the prompt-derived title"
      );
      assert!(
        filtered[0].search_score.is_some(),
        "{query:?} carries a match score"
      );
    }
  }

  #[test]
  fn placeholder_first_message_falls_through_the_title_ladder() {
    let roster = vec![roster_entry(
      "placeholder",
      "idle",
      &json!({
          "sessionId": "placeholder-01", "lifecycle": "live",
          "sessionFile": "/x/placeholder-01.jsonl",
          "firstMessage": "(no messages)",
          "cwd": "/work/fallback",
      }),
    )];
    let records = reconcile_unified_sessions(&roster, &[]);
    assert_eq!(records[0].search.name, "fallback");
    assert_eq!(session_title(&summary_for_record(&records[0])), "fallback");
  }

  #[test]
  fn long_first_prompts_enter_only_the_visible_title_head() {
    let prompt = format!(
      "fix the agents view search{}",
      " and then also check the queue lane backoff ceiling because CI is red".repeat(3)
    );
    let roster = vec![roster_entry(
      "sprawl",
      "idle",
      &json!({
          "sessionId": "sprawl-01", "lifecycle": "live",
          "sessionFile": "/x/sprawl-01.jsonl",
          "firstMessage": prompt,
          "cwd": "/work/ops",
      }),
    )];
    let records = reconcile_unified_sessions(&roster, &[]);
    let title = session_title(&summary_for_record(&records[0]));
    let visible = truncate_text(&title, SESSION_TITLE_MAX_CELLS);
    assert_eq!(records[0].search.name, visible);
    assert!(
      score_search(
        &records[0].search,
        &parse_search_query("agents view search")
      )
      .is_some(),
      "the visible title head matches"
    );
    for query in ["backoff ceiling", "queue lane", "CI is red"] {
      assert!(
        score_search(&records[0].search, &parse_search_query(query)).is_none(),
        "{query:?} lives past the column clip and must not match"
      );
    }
  }

  #[test]
  fn the_corpus_name_is_the_sessions_column_title() {
    let roster = vec![
      roster_entry(
        "named",
        "idle",
        &json!({
            "sessionId": "named-01", "lifecycle": "live",
            "sessionFile": "/x/named-01.jsonl",
            "sessionName": "gateway worker",
        }),
      ),
      roster_entry(
        "prompted",
        "idle",
        &json!({
            "sessionId": "prompted-01", "lifecycle": "live",
            "sessionFile": "/x/prompted-01.jsonl",
            "firstMessage": "deploy the gateway now",
        }),
      ),
      roster_entry(
        "bare",
        "idle",
        &json!({
            "sessionId": "bare-01", "lifecycle": "live",
            "sessionFile": "/x/bare-01.jsonl",
            "cwd": "/work/gateway",
        }),
      ),
    ];
    let saved = vec![json!({
        "id": "archived-01", "path": "/x/archived-01.jsonl",
        "firstMessage": "orchestrate the fleet", "messageCount": 2,
    })];
    let records = reconcile_unified_sessions(&roster, &saved);
    assert_eq!(records[0].search.name, "gateway worker");
    assert_eq!(records[1].search.name, "deploy the gateway now");
    assert_eq!(records[2].search.name, "gateway");
    assert_eq!(records[3].search.name, "orchestrate the fleet");
    for record in &records {
      let title = session_title(&summary_for_record(record));
      assert_eq!(
        record.search.name,
        truncate_text(&title, SESSION_TITLE_MAX_CELLS),
        "the corpus equals the SESSION column's title"
      );
    }
  }

  #[test]
  fn a_named_sessions_first_message_stays_out_of_the_corpus() {
    let roster = vec![roster_entry(
      "named",
      "idle",
      &json!({
          "sessionId": "named-01", "lifecycle": "live",
          "sessionFile": "/x/named-01.jsonl",
          "sessionName": "gateway worker",
          "firstMessage": "deploy the gateway and then chase the flaky backoff in CI",
          "cwd": "/work/gateway",
      }),
    )];
    let records = reconcile_unified_sessions(&roster, &[]);
    assert_eq!(records[0].search.name, "gateway worker");
    assert!(
      score_search(&records[0].search, &parse_search_query("gateway")).is_some(),
      "the name still matches"
    );
    for query in ["deploy", "backoff", "flaky"] {
      assert!(
        score_search(&records[0].search, &parse_search_query(query)).is_none(),
        "{query:?} lives in the first prompt, not the displayed title"
      );
    }
  }
}
