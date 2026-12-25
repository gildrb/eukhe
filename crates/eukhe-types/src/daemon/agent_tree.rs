//! A node's place in the agent tree: the runtime metadata a tree node's
//! session carries from its spawn (`treeRole`, `treeScope`, `treePath`,
//! `treeDeadline`), and the node's status its roster row shows.

use serde::{Deserialize, Serialize};

/// A node's role in its tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TreeRole {
  /// The tree's root: the whole scope.
  Root,
  /// A split's left child.
  Left,
  /// A split's right child.
  Right,
  /// A read-only leaf: no write scope.
  Help,
  /// A harness-run internal node of a workflow's tree.
  Integrator,
}

/// A node's place, as its spawn's runtime metadata names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreePlace {
  #[serde(rename = "treeRole")]
  pub role: TreeRole,
  /// Paths relative to the workspace root (`""` = everything).
  #[serde(rename = "treeScope")]
  pub scope: Vec<String>,
  /// Left/right steps from the root (`""` = the root, `"L"`, `"LR"`); a
  /// help leaf: its node's path.
  #[serde(rename = "treePath")]
  pub path: String,
  /// The node's deadline (Unix ms); `None`: unlimited.
  #[serde(
    rename = "treeDeadline",
    default,
    skip_serializing_if = "Option::is_none"
  )]
  pub deadline: Option<u64>,
}

/// Where a node stands: running, or how its last run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TreeStatus {
  Running,
  /// The last run answered.
  Finished,
  /// The last run ended on an error.
  Failed,
  /// The last run was aborted (a tree cancel, a deadline, an abort).
  Cancelled,
}

/// How a node's check (`agentTree.checkCommand`, else the detected one)
/// ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum CheckOutcome {
  /// Exit 0.
  Passed,
  /// Another exit code; `None`: killed by a signal, or the command did
  /// not start (the output says why).
  Failed { code: Option<i32> },
  /// Killed at the timeout.
  TimedOut,
}

impl CheckOutcome {
  /// `passed`, `failed (exit 1)`, `failed (no exit code)`, `timed out`.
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

/// Where a child's hand-back runs a check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CheckPlace {
  /// In the child's checkout, over what it changed.
  Checkout,
  /// In the parent's workspace, over what the integration took.
  Integration,
}

/// A check's state, as its process shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum CheckPhase {
  /// The process runs; `last_line`: the last line it printed.
  #[serde(rename_all = "camelCase")]
  Running { last_line: Option<String> },
  /// The process ended; `last_lines`: the last lines of its output.
  #[serde(rename_all = "camelCase")]
  Ended {
    outcome: CheckOutcome,
    last_lines: Vec<String>,
  },
}

/// One report of a child's hand-back check: at its start, at each
/// interval while it runs, and at its end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckProgress {
  /// The child whose hand-back runs the check (its RLM child id).
  pub child: String,
  pub place: CheckPlace,
  pub command: String,
  /// Since the process started.
  pub elapsed_ms: u64,
  pub phase: CheckPhase,
}

impl CheckProgress {
  /// The status line: `check running 12m 30s: <command> (<child>'s
  /// checkout); last line: <line>`, at the end `check failed (exit 1)
  /// in 12m 30s: <command> (...); last lines: <line> | <line>`.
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

/// `ms` as `1h 2m 3s`, `12m 30s`, `45s`.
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
