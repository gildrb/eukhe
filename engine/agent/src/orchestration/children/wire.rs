#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RlmSpawnHandle {
  pub rlm_child_id: String,
  pub name: String,
  pub session_dir: String,
  pub model: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RlmSubagentEntry {
  pub rlm_child_id: String,
  pub active_session_id: Option<String>,
  pub session_id: Option<String>,
  pub session_name: String,
  pub session_dir: String,
  pub status: &'static str,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub activity: Option<RlmSubagentActivity>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub tool_use_count: Option<u64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub duration_ms: Option<u64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub answer_preview: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub replied_since_task: Option<bool>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub progress_note: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub label: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub last_activity_at: Option<u64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub activity_stale_ms: Option<u64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub handback: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub items_left: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RlmSubagentActivity {
  pub kind: &'static str,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub tool_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RlmDeleteSubagentResult {
  pub subagent: RlmSubagentEntry,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub outcome: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RlmChildResult {
  pub rlm_child_id: String,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub session_name: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub session_dir: Option<String>,
  pub status: &'static str,
  pub settled: bool,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub answer_preview: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub error: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub duration_ms: Option<u64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub tool_use_count: Option<u64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub replied_since_task: Option<bool>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub handback: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub acceptance: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub items_left: Option<String>,
}
