use std::io::Write as _;

use anyhow::Context as _;

use super::{fs, Deserialize, HashMap, Path, PathBuf, Result, Serialize, Value};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyRlmSubagentEntry {
  #[serde(default)]
  pub child_id: String,
  #[serde(default)]
  pub session_name: String,
  #[serde(default)]
  pub session_file: String,
  #[serde(default)]
  pub rlm_depth: u32,
  #[serde(default)]
  pub status: String,
  #[serde(default)]
  pub session_dir: String,
  #[serde(default)]
  pub parent_session_id: String,
  #[serde(default)]
  pub parent_session_file: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub rlm_parent_node_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub prompt: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub spawn_code: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub model: Option<Value>,
  #[serde(default)]
  pub created_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RlmSubagentDisplayEntry {
  #[serde(rename = "type")]
  pub type_tag: DisplayTag,
  #[serde(default)]
  pub child_id: String,
  #[serde(default)]
  pub session_name: String,
  #[serde(default)]
  pub session_dir: String,
  #[serde(default)]
  pub session_file: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub rlm_parent_node_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub prompt: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub spawn_code: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub model: Option<Value>,
  pub status: DisplayStatus,
  #[serde(default)]
  pub created_at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DisplayTag {
  #[serde(rename = "rlm_subagent")]
  RlmSubagent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DisplayStatus {
  Running,
  Completed,
  Deleted,
}

#[must_use]
pub fn read_rlm_subagent_display(child_session_dir: &Path) -> Option<RlmSubagentDisplayEntry> {
  let content = fs::read_to_string(child_session_dir.join("rlm-subagent.json")).ok()?;
  serde_json::from_str(&content).ok()
}

/// # Errors
pub fn write_rlm_subagent_display(entry: &RlmSubagentDisplayEntry) -> Result<bool> {
  if entry.status != DisplayStatus::Deleted
    && read_rlm_subagent_display(Path::new(&entry.session_dir))
      .is_some_and(|current| current.status == DisplayStatus::Deleted)
  {
    return Ok(false);
  }
  let dir = Path::new(&entry.session_dir);
  fs::create_dir_all(dir)?;
  let payload = serde_json::to_string(entry)?;
  let temp = dir.join(format!(
    "rlm-subagent.json.{}.{}.tmp",
    std::process::id(),
    uuid::Uuid::new_v4().simple()
  ));
  let mut options = fs::OpenOptions::new();
  options.create(true).write(true).truncate(true);
  eukhe_core::platform::perms::set_private_mode(&mut options);
  let mut file = options.open(&temp)?;
  file.write_all(format!("{payload}\n").as_bytes())?;
  file.sync_all()?;
  std::fs::rename(&temp, dir.join("rlm-subagent.json"))
    .with_context(|| format!("persist rlm-subagent display at {}", dir.display()))?;
  Ok(true)
}

pub(super) const LEGACY_REGISTRY_HEADER_READ_MAX_BYTES: usize = 64 * 1024;

pub(super) fn legacy_registry_path(session_file: &Path) -> Option<PathBuf> {
  let line = crate::session_store::read_first_line_bounded(
    session_file,
    LEGACY_REGISTRY_HEADER_READ_MAX_BYTES,
  )?;
  let text = std::str::from_utf8(&line).ok()?;
  let header: Value = serde_json::from_str(text.trim()).ok()?;
  let header_id = header.get("id")?.as_str()?;
  let artifacts_root = session_file.parent()?.parent()?.join("session-artifacts");
  Some(artifacts_root.join(header_id).join("rlm-subagents.jsonl"))
}

pub(crate) fn read_legacy_registry(session_file: &Path) -> HashMap<String, LegacyRlmSubagentEntry> {
  let mut latest = HashMap::new();
  let Some(registry) = legacy_registry_path(session_file) else {
    return latest;
  };
  let Ok(content) = fs::read_to_string(&registry) else {
    return latest;
  };
  for line in content.lines() {
    let trimmed = line.trim();
    let Ok(entry) = serde_json::from_str::<LegacyRlmSubagentEntry>(trimmed) else {
      continue;
    };
    if entry.child_id.is_empty()
      || entry.session_file.is_empty()
      || !matches!(entry.status.as_str(), "running" | "completed" | "deleted")
    {
      continue;
    }
    latest.insert(entry.child_id.clone(), entry);
  }
  latest
}
