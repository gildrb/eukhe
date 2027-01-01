use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceCollision {
  pub resource_type: &'static str,
  pub name: String,
  pub winner_path: String,
  pub loser_path: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ResourceDiagnostic {
  Warning {
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
  },
  Error {
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
  },
  Collision {
    message: String,
    path: String,
    collision: ResourceCollision,
  },
}

impl std::fmt::Display for ResourceDiagnostic {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Warning { message, path } | Self::Error { message, path } => match path {
        Some(path) => write!(f, "{path}: {message}"),
        None => f.write_str(message),
      },
      Self::Collision { message, .. } => f.write_str(message),
    }
  }
}

pub(super) fn warning(path: &std::path::Path, message: impl Into<String>) -> ResourceDiagnostic {
  ResourceDiagnostic::Warning {
    message: message.into(),
    path: Some(path.display().to_string()),
  }
}
