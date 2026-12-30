use std::collections::HashMap;

use eukhe_types::daemon::agent_roster::AgentRosterStatus;
use serde_json::Value;

use crate::agents::agents_view_forest::{session_title, NO_MESSAGES_PLACEHOLDER};
use crate::agents::agents_view_search::score_search;
use crate::render::width::str_width;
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
    let status = crate::agents::subagents::explicit_status(entry);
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
          || crate::agents::subagents::is_subagent_summary(summary)));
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

pub use crate::agents::agents_view_search::{
  parse_search_query, ParsedSearchQuery, SessionSearchText,
};

pub(crate) fn parent_keys(record: &UnifiedRecord) -> Vec<String> {
  let mut keys = record
    .daemon
    .as_ref()
    .map_or_else(Vec::new, crate::agents::subagents::summary_parent_keys);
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
    let ch_width = crate::render::width::char_width(ch);
    if used + ch_width > width {
      break;
    }
    out.push(ch);
    used += ch_width;
  }
  out
}

pub(crate) fn now_ms() -> u64 {
  crate::status::budget_text::now_ms()
}

fn pad_start(value: &str, width: usize) -> String {
  format!(
    "{}{value}",
    " ".repeat(width.saturating_sub(str_width(value)))
  )
}

#[must_use]
pub fn build_layout(
  rows: &[crate::agents::agents_view_forest::AgentsViewRow],
  width: usize,
) -> RowLayout<'_> {
  let rows: Vec<_> = rows
    .iter()
    .filter(|row| row.kind != crate::agents::agents_view_forest::RowKind::Code)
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
mod tests;
