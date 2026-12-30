use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TreeRole {
  Root,
  Left,
  Right,
  Help,
  Integrator,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreePlace {
  #[serde(rename = "treeRole")]
  pub role: TreeRole,
  #[serde(rename = "treeScope")]
  pub scope: Vec<String>,
  #[serde(rename = "treePath")]
  pub path: String,
  #[serde(
    rename = "treeDeadline",
    default,
    skip_serializing_if = "Option::is_none"
  )]
  pub deadline: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TreeStatus {
  Running,
  Finished,
  Failed,
  Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum CheckOutcome {
  Passed,
  Failed { code: Option<i32> },
  TimedOut,
}

impl CheckOutcome {
  #[must_use]
  pub fn verdict(&self) -> String {
    match self {
      Self::Passed => "passed".to_owned(),
      Self::Failed { code: Some(code) } => format!("failed (exit {code})"),
      Self::Failed { code: None } => "failed (no exit code)".to_owned(),
      Self::TimedOut => "timed out".to_owned(),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CheckPlace {
  Checkout,
  Integration,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum CheckPhase {
  #[serde(rename_all = "camelCase")]
  Running { last_line: Option<String> },
  #[serde(rename_all = "camelCase")]
  Ended {
    outcome: CheckOutcome,
    last_lines: Vec<String>,
  },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckProgress {
  pub child: String,
  pub place: CheckPlace,
  pub command: String,
  pub elapsed_ms: u64,
  pub phase: CheckPhase,
}

impl CheckProgress {
  #[must_use]
  pub fn text(&self) -> String {
    let elapsed = elapsed_text(self.elapsed_ms);
    let place = match self.place {
      CheckPlace::Checkout => format!("{}'s checkout", self.child),
      CheckPlace::Integration => format!("after {}'s integration", self.child),
    };
    let (head, tail) = match &self.phase {
      CheckPhase::Running { last_line } => (
        format!("check running {elapsed}: {} ({place})", self.command),
        last_line
          .as_ref()
          .map(|line| format!("; last line: {line}")),
      ),
      CheckPhase::Ended {
        outcome,
        last_lines,
      } => (
        format!(
          "check {} in {elapsed}: {} ({place})",
          outcome.verdict(),
          self.command
        ),
        match outcome {
          CheckOutcome::Passed => None,
          CheckOutcome::Failed { .. } | CheckOutcome::TimedOut => {
            (!last_lines.is_empty()).then(|| format!("; last lines: {}", last_lines.join(" | ")))
          }
        },
      ),
    };
    if let Some(tail) = tail {
      head + &tail
    } else {
      head
    }
  }
}

#[must_use]
pub fn elapsed_text(ms: u64) -> String {
  let seconds = ms / 1000;
  let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
  match (hours, minutes) {
    (0, 0) => format!("{seconds}s"),
    (0, _) => format!("{minutes}m {seconds}s"),
    _ => format!("{hours}h {minutes}m {seconds}s"),
  }
}

#[cfg(test)]
#[path = "agent_tree_tests.rs"]
mod tests;
