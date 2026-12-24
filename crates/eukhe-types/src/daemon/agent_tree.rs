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
    match tail {
      Some(tail) => head + &tail,
      None => head,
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
mod tests {
  use serde_json::json;

  use super::*;

  #[test]
  fn spawn_metadata_reads_as_the_place() {
    let metadata = json!({
        "kind": "subagent",
        "rlmChildId": "sub-1",
        "treeRole": "left",
        "treeScope": ["crates/eukhe-tui", "docs"],
        "treePath": "L",
        "treeAllowance": 7,
    });
    assert_eq!(
      serde_json::from_value::<TreePlace>(metadata).expect("a place"),
      TreePlace {
        role: TreeRole::Left,
        scope: vec!["crates/eukhe-tui".to_string(), "docs".to_string()],
        path: "L".to_string(),
        deadline: None,
      }
    );
  }

  #[test]
  fn check_progress_reads_as_a_status_line() {
    let progress = |phase| CheckProgress {
      child: "sub-1".to_string(),
      place: CheckPlace::Checkout,
      command: "./check.sh".to_string(),
      elapsed_ms: 750_400,
      phase,
    };
    assert_eq!(
            [
                progress(CheckPhase::Running {
                    last_line: Some("waiting for a slot".to_string()),
                })
                .text(),
                progress(CheckPhase::Ended {
                    outcome: CheckOutcome::Failed { code: Some(1) },
                    last_lines: vec!["FMT FAILED".to_string(), "CHECK EXIT 1".to_string()],
                })
                .text(),
                CheckProgress {
                    place: CheckPlace::Integration,
                    elapsed_ms: 3_723_000,
                    ..progress(CheckPhase::Ended {
                        outcome: CheckOutcome::Passed,
                        last_lines: vec!["ok".to_string()],
                    })
                }
                .text(),
            ],
            [
                "check running 12m 30s: ./check.sh (sub-1's checkout); last line: waiting for a slot",
                "check failed (exit 1) in 12m 30s: ./check.sh (sub-1's checkout); last lines: FMT FAILED | CHECK EXIT 1",
                "check passed in 1h 2m 3s: ./check.sh (after sub-1's integration)",
            ]
        );
  }
}
