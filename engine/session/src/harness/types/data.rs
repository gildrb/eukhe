use serde::{Deserialize, Serialize};

pub use eukhe_types::daemon::CompactionReason;
pub use eukhe_types::output::{OmittedAt, OmittedOutput};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolDiagnosticSeverity {
  Info,
  Warn,
  Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolDiagnostic {
  pub severity: ToolDiagnosticSeverity,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub code: Option<String>,
  pub message: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub omitted: Option<OmittedOutput>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub artifact: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub lines: Option<LineSpan>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LineSpan {
  pub first: u64,
  pub last: u64,
}
