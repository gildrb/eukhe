use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub use eukhe_types::refinement::{RefinementAction, RefinementKind};
use serde::{Deserialize, Serialize};

pub const HARNESS_STATE_DIR_NAME: &str = "harness";
pub const REFINEMENT_HISTORY_FILE_NAME: &str = "refinement_history.jsonl";

pub const DEFAULT_OVERVIEW_CONTENT_LIMIT: usize = 140;

const KINDS: [RefinementKind; 5] = [
  RefinementKind::Prompt,
  RefinementKind::Memory,
  RefinementKind::Skill,
  RefinementKind::Subagent,
  RefinementKind::Factory,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HarnessScope {
  Local,
  Global,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessEntry {
  pub id: String,
  pub kind: RefinementKind,
  pub title: String,
  pub content: String,
  pub path: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub scope: Option<HarnessScope>,
  pub reference: serde_json::Map<String, serde_json::Value>,
  #[serde(rename = "arguments")]
  pub arguments: serde_json::Map<String, serde_json::Value>,
  pub metadata: serde_json::Map<String, serde_json::Value>,
  pub source: String,
  #[serde(rename = "created_at")]
  pub created_at: String,
  #[serde(rename = "updated_at")]
  pub updated_at: String,
  pub version: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessRefinementEvent {
  pub id: String,
  pub trigger: String,
  pub changes: Vec<String>,
  pub evidence: String,
  pub outcome: String,
  #[serde(rename = "created_at")]
  pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HarnessState {
  pub schema: u64,
  pub entries: BTreeMap<RefinementKind, BTreeMap<String, HarnessEntry>>,
  pub refinements: Vec<HarnessRefinementEvent>,
}

#[must_use]
pub fn empty_harness_state() -> HarnessState {
  HarnessState {
    schema: 1,
    entries: KINDS
      .into_iter()
      .map(|kind| (kind, BTreeMap::new()))
      .collect(),
    refinements: Vec::new(),
  }
}

impl HarnessState {
  fn entry(&self, kind: RefinementKind, id: &str) -> Option<&HarnessEntry> {
    self.entries.get(&kind)?.get(id)
  }
}

#[must_use]
pub fn get_global_harness_state_dir(agent_dir: &Path) -> PathBuf {
  agent_dir.join(HARNESS_STATE_DIR_NAME)
}

#[must_use]
pub fn get_local_harness_state_dir(session_artifact_dir: Option<&Path>) -> Option<PathBuf> {
  session_artifact_dir.map(|dir| dir.join(HARNESS_STATE_DIR_NAME))
}

#[must_use]
pub fn get_harness_state_path(harness_state_dir: &Path) -> PathBuf {
  harness_state_dir.join("harness_state.json")
}

pub const FACTORY_SETTINGS_FILE_NAME: &str = "settings.json";

pub const FACTORY_DISABLED_MESSAGE: &str = "the factory is disabled; run /factory on to enable it";

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum HarnessMemory {
  #[default]
  Harness,
  Chat,
}

impl HarnessMemory {
  #[must_use]
  pub fn holds(self, kind: RefinementKind) -> bool {
    if matches!(kind, RefinementKind::Prompt | RefinementKind::Memory) {
      self == HarnessMemory::Harness
    } else {
      true
    }
  }
}

pub const CHAT_MEMORY_MESSAGE: &str = "eukhe's memory is the chat: say it in your reply";

#[must_use]
pub fn factory_enabled(agent_dir: &Path) -> bool {
  let Ok(raw) = std::fs::read_to_string(agent_dir.join(FACTORY_SETTINGS_FILE_NAME)) else {
    return false;
  };
  let Ok(document) = serde_json::from_str::<serde_json::Value>(&raw) else {
    return false;
  };
  document
    .get("factory")
    .and_then(|factory| factory.get("enabled"))
    .and_then(serde_json::Value::as_bool)
    .unwrap_or(false)
}

pub fn load_harness_state(harness_state_dir: &Path, scope: HarnessScope) -> HarnessState {
  let state_path = get_harness_state_path(harness_state_dir);
  let Ok(raw) = std::fs::read_to_string(&state_path) else {
    return empty_harness_state();
  };
  let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&raw) else {
    return empty_harness_state();
  };
  let entries = parsed.get("entries");
  let mut state = empty_harness_state();
  state.schema = parsed
    .get("schema")
    .and_then(serde_json::Value::as_u64)
    .unwrap_or(state.schema);
  for (&kind, target) in &mut state.entries {
    if let Some(records) = entries
      .and_then(|entries| entries.get(kind_name(kind)))
      .and_then(serde_json::Value::as_object)
    {
      for (id, raw_entry) in records {
        let Ok(mut entry) = HarnessEntry::deserialize(raw_entry) else {
          continue;
        };
        entry.scope.get_or_insert(scope);
        target.insert(id.clone(), entry);
      }
    }
  }
  if let Some(refinements) = parsed
    .get("refinements")
    .and_then(serde_json::Value::as_array)
  {
    state.refinements = refinements
      .iter()
      .filter_map(|event| serde::Deserialize::deserialize(event).ok())
      .collect();
  }
  state
}

/// # Panics
#[must_use]
pub fn merge_harness_states(
  global_state: &HarnessState,
  local_state: Option<&HarnessState>,
) -> HarnessState {
  let mut merged = empty_harness_state();
  merged.schema = global_state
    .schema
    .max(local_state.map_or(1, |state| state.schema));
  for (kind, entries) in &mut merged.entries {
    entries.clone_from(&global_state.entries[kind]);
    for entry in entries.values_mut() {
      entry.scope = Some(HarnessScope::Global);
    }
    if let Some(local_entries) = local_state.map(|state| &state.entries[kind]) {
      for (id, entry) in local_entries {
        let mut scoped = entry.clone();
        scoped.scope = Some(HarnessScope::Local);
        let merged_id = if entries.contains_key(id) {
          format!("local:{id}")
        } else {
          id.clone()
        };
        entries.insert(merged_id, scoped);
      }
    }
  }
  merged.refinements.clone_from(&global_state.refinements);
  if let Some(local_state) = local_state {
    merged
      .refinements
      .extend(local_state.refinements.iter().cloned());
  }
  merged
}

/// # Errors
pub fn save_harness_state(
  harness_state_dir: &Path,
  state: &HarnessState,
) -> anyhow::Result<PathBuf> {
  std::fs::create_dir_all(harness_state_dir)?;
  let state_path = get_harness_state_path(harness_state_dir);
  let content = format!("{}\n", serde_json::to_string_pretty(state)?);
  crate::resources::settings::storage::atomic_write_with(
    &state_path,
    &content,
    crate::resources::settings::storage::AtomicWriteOptions { fsync: true },
  )?;
  Ok(state_path)
}

/// # Errors
pub fn update_harness_state<R>(
  harness_state_dir: &Path,
  scope: HarnessScope,
  update: impl FnOnce(&mut HarnessState) -> R,
) -> anyhow::Result<(R, PathBuf)> {
  static IN_PROCESS: std::sync::Mutex<()> = std::sync::Mutex::new(());
  std::fs::create_dir_all(harness_state_dir)?;
  let state_path = get_harness_state_path(harness_state_dir);
  let _in_process = IN_PROCESS
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner);
  let lock = eukhe_platform::lock_dir::LockDir::acquire_owned_retrying(
    &state_path,
    std::time::Duration::from_secs(10),
    250,
    std::time::Duration::from_millis(20),
  )?;
  let mut state = load_harness_state(harness_state_dir, scope);
  let result = update(&mut state);
  lock.ensure_owned()?;
  let written = save_harness_state(harness_state_dir, &state)?;
  Ok((result, written))
}

#[must_use]
pub fn get_refinement_history_path(harness_state_dir: &Path) -> PathBuf {
  harness_state_dir.join(REFINEMENT_HISTORY_FILE_NAME)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefinementResult {
  pub id: String,
  pub summary: String,
  pub rationale: String,
  pub expected_outcome: String,
  pub applied_edits: Vec<AppliedRefinementEdit>,
  pub harness_state_path: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub rollback_of: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub scope: Option<HarnessScope>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppliedRefinementEdit {
  pub action: RefinementAction,
  pub kind: RefinementKind,
  pub id: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub title: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub content: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub path: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub reference: Option<serde_json::Map<String, serde_json::Value>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub arguments: Option<serde_json::Map<String, serde_json::Value>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub metadata: Option<serde_json::Map<String, serde_json::Value>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub before: Option<HarnessEntry>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub after: Option<HarnessEntry>,
  pub applied: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub error: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub reason: Option<String>,
}

impl AppliedRefinementEdit {
  fn entry(&self) -> Option<&HarnessEntry> {
    self.after.as_ref().or(self.before.as_ref())
  }

  fn planned(
    edit: &planner::RefinementEdit,
    action: RefinementAction,
    kind: RefinementKind,
    id: String,
  ) -> Self {
    Self {
      action,
      kind,
      id,
      title: edit.title.clone(),
      content: edit.content.clone(),
      path: edit.path.clone(),
      reference: edit.reference.clone(),
      arguments: edit.arguments.clone(),
      metadata: edit.metadata.clone(),
      before: None,
      after: None,
      applied: false,
      error: None,
      reason: edit.reason.clone(),
    }
  }
}

#[must_use]
pub fn infer_refinement_result_scope(result: &RefinementResult) -> Option<HarnessScope> {
  result.scope.or_else(|| {
    let mut scopes = result
      .applied_edits
      .iter()
      .filter_map(|edit| edit.entry()?.scope);
    let first = scopes.next()?;
    scopes.all(|scope| scope == first).then_some(first)
  })
}

/// # Errors
pub fn append_global_refinement(
  harness_state_dir: &Path,
  result: &RefinementResult,
) -> anyhow::Result<PathBuf> {
  use std::io::Write;
  std::fs::create_dir_all(harness_state_dir)?;
  let history_path = get_refinement_history_path(harness_state_dir);
  let mut line = serde_json::to_string(result)?;
  line.push('\n');
  let mut file = std::fs::OpenOptions::new()
    .create(true)
    .append(true)
    .open(&history_path)?;
  file.write_all(line.as_bytes())?;
  Ok(history_path)
}

#[must_use]
pub fn load_global_refinement_history(harness_state_dir: &Path) -> Vec<RefinementResult> {
  let history_path = get_refinement_history_path(harness_state_dir);
  let Ok(content) = std::fs::read_to_string(&history_path) else {
    return Vec::new();
  };
  content
    .lines()
    .filter_map(|line| serde_json::from_str::<RefinementResult>(line.trim()).ok())
    .map(|mut result| {
      result.scope.get_or_insert(HarnessScope::Global);
      result
    })
    .collect()
}

#[must_use]
pub fn merge_refinement_history(
  global: &[RefinementResult],
  session: &[RefinementResult],
) -> Vec<RefinementResult> {
  let mut by_id = BTreeMap::new();
  for result in global {
    by_id.insert(&result.id, result.clone());
  }
  for result in session {
    let mut merged = result.clone();
    merged.scope = result.scope.or_else(|| by_id.get(&result.id)?.scope);
    by_id.insert(&result.id, merged);
  }
  by_id.into_values().collect()
}

pub(crate) fn compact_text(text: &str, max_length: usize) -> String {
  let normalized: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
  if normalized.chars().count() <= max_length {
    return normalized;
  }
  let keep = max_length.saturating_sub(3);
  let truncated: String = normalized.chars().take(keep).collect();
  format!("{truncated}...")
}

#[must_use]
pub fn format_refinement_notice_body(result: &RefinementResult) -> String {
  let mut lines = vec![compact_text(
    &result.summary,
    DEFAULT_OVERVIEW_CONTENT_LIMIT,
  )];
  for edit in &result.applied_edits {
    if !edit.applied {
      continue;
    }
    let entry = edit.entry();
    let scope = entry
      .and_then(|entry| entry.scope)
      .or(result.scope)
      .unwrap_or(HarnessScope::Local);
    let title = entry.map_or(edit.id.as_str(), |entry| entry.title.as_str());
    let content = entry.map_or_default(|entry| entry.content.as_str());
    lines.push(format!(
      "- {} {} [{}:{}] {}: {}",
      action_name(edit.action),
      kind_name(edit.kind),
      scope_name(scope),
      edit.id,
      title,
      compact_text(content, DEFAULT_OVERVIEW_CONTENT_LIMIT)
    ));
  }
  lines.join("\n")
}

fn action_name(action: RefinementAction) -> &'static str {
  match action {
    RefinementAction::Create => "create",
    RefinementAction::Update => "update",
    RefinementAction::Delete => "delete",
  }
}

fn kind_name(kind: RefinementKind) -> &'static str {
  match kind {
    RefinementKind::Prompt => "prompt",
    RefinementKind::Memory => "memory",
    RefinementKind::Skill => "skill",
    RefinementKind::Subagent => "subagent",
    RefinementKind::Factory => "factory",
  }
}

fn scope_name(scope: HarnessScope) -> &'static str {
  if scope == HarnessScope::Local {
    "local"
  } else {
    "global"
  }
}

pub mod executor;
pub mod planner;

#[cfg(test)]
#[path = "refinement_tests.rs"]
mod tests;
