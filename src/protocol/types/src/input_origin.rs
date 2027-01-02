use serde::{Deserialize, Serialize};

use crate::job::{BashStopper, CellStatus, JobId};
use crate::pi_ai::StreamFailureKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalContextKind {
  Continuation,
  BudgetLimit,
  ObjectiveUpdated,
}

impl GoalContextKind {
  #[must_use]
  pub fn label(self) -> &'static str {
    match self {
      Self::Continuation => "continuation",
      Self::BudgetLimit => "budget-limit",
      Self::ObjectiveUpdated => "objective-updated",
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum InputOrigin {
  User,
  Goal { context: GoalContextKind },
  Loop { iteration: u64 },
  Autonomous { nudge: AutonomousNudge },
  Director,
  QuotaResume,
  CompactionResume,
  RestartResume,
  Report { report: Report },
}

impl InputOrigin {
  #[must_use]
  pub fn hidden_custom_type(&self) -> Option<&'static str> {
    match self {
      Self::User | Self::Loop { .. } | Self::Report { .. } => None,
      Self::Goal { .. } => Some("goal_prompt"),
      Self::Autonomous { .. } => Some("autonomous_continuation"),
      Self::Director => Some("director_continuation"),
      Self::QuotaResume => Some("quota_resume"),
      Self::CompactionResume => Some("compaction_resume"),
      Self::RestartResume => Some("restart_resume"),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AutonomousNudge {
  Continuation,
  GateFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChildExit {
  Cancelled,
  NoReply,
}

impl ChildExit {
  #[must_use]
  pub fn label(self) -> &'static str {
    match self {
      Self::Cancelled => "cancelled",
      Self::NoReply => "no-reply",
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  tag = "cause",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum ChildFailure {
  Provider { kind: StreamFailureKind },
  Aborted,
  Interrupted,
  WorkerExited,
  Undelivered,
  Acceptance,
  Handback,
  Stalled,
  Unreachable,
}

impl std::fmt::Display for ChildFailure {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Provider { kind } => write!(formatter, "provider-{kind}"),
      Self::Aborted => formatter.write_str("aborted"),
      Self::Interrupted => formatter.write_str("interrupted"),
      Self::WorkerExited => formatter.write_str("worker-exited"),
      Self::Undelivered => formatter.write_str("undelivered"),
      Self::Acceptance => formatter.write_str("acceptance"),
      Self::Handback => formatter.write_str("handback"),
      Self::Stalled => formatter.write_str("stalled"),
      Self::Unreachable => formatter.write_str("unreachable"),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kin {
  Parent,
  Child,
  Peer,
  User,
}

impl Kin {
  #[must_use]
  pub fn sender_label(self, name: &str) -> String {
    match self {
      Self::Parent => format!("parent:{name}"),
      Self::Child => format!("child:{name}"),
      Self::Peer => format!("peer:{name}"),
      Self::User => name.to_owned(),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "report", rename_all = "camelCase")]
pub enum Report {
  AgentMessage {
    from: Kin,
    name: String,
  },
  ChildExited {
    child: String,
    exit: ChildExit,
  },
  ChildStopped {
    child: String,
    left: usize,
    items: usize,
  },
  ChildFailed {
    child: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    failure: Option<ChildFailure>,
  },
  Heartbeat {
    schedule: String,
    run: u64,
  },
  #[serde(rename_all = "camelCase")]
  BashDone {
    pid: u32,
    exit_code: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stopped_by: Option<BashStopper>,
  },
  JobSettled {
    job: JobId,
    status: CellStatus,
  },
}

impl Report {
  #[must_use]
  pub fn header(&self) -> String {
    match self {
      Self::AgentMessage { from, name } => {
        format!("[agent-message from {}]", from.sender_label(name))
      }
      Self::ChildExited { child, exit } => {
        format!("[child-exited: {} child:{child}]", exit.label())
      }
      Self::ChildStopped { child, left, items } => {
        format!("[child-stopped: {left} of {items} items left child:{child}]")
      }
      Self::ChildFailed {
        child,
        failure: Some(failure),
      } => format!("[child-failed: {failure} child:{child}]"),
      Self::ChildFailed {
        child,
        failure: None,
      } => format!("[child-failed child:{child}]"),
      Self::Heartbeat { schedule, run } => format!("[heartbeat: {schedule} run#{run}]"),
      Self::BashDone {
        pid,
        exit_code,
        stopped_by: None,
      } => format!("[bash-done pid:{pid} exit:{exit_code}]"),
      Self::BashDone {
        pid,
        exit_code,
        stopped_by: Some(stopper),
      } => format!(
        "[bash-done pid:{pid} exit:{exit_code} stopped-by:{}]",
        stopper.label()
      ),
      Self::JobSettled { job, status } => {
        format!("[job-settled job:{job} status:{}]", status.label())
      }
    }
  }

  #[must_use]
  pub fn render(&self, body: &str) -> String {
    let header = self.header();
    match (self.resumes(), body.is_empty()) {
      (false, true) => header,
      (false, false) => format!("{header}\n\n{body}"),
      (true, true) => format!("{header}\n\n{RESUME_ALONE}"),
      (true, false) => format!("{header}\n\n{RESUME_LINE}\n\n{body}"),
    }
  }

  #[must_use]
  pub fn resumes(&self) -> bool {
    matches!(
      self,
      Self::BashDone { .. }
        | Self::JobSettled { .. }
        | Self::ChildStopped { .. }
        | Self::ChildFailed { .. }
        | Self::ChildExited {
          exit: ChildExit::NoReply,
          ..
        }
    )
  }

  /// # Errors
  pub fn body<'a>(&self, text: &'a str) -> Result<&'a str, ReportTextError> {
    let header = self.header();
    let Some(rest) = text.strip_prefix(&header) else {
      return Err(::core::convert::Into::into(ReportTextError { header }));
    };
    let rest = rest.strip_prefix("\n\n").unwrap_or(rest);
    if !self.resumes() {
      return Ok(rest);
    }
    if rest == RESUME_ALONE {
      return Ok("");
    }
    Ok(
      rest
        .strip_prefix(RESUME_LINE)
        .map_or(rest, |after| after.strip_prefix("\n\n").unwrap_or(after)),
    )
  }
}

pub const RESUME_LINE: &str = "Resume your work using the result below.";
pub const RESUME_ALONE: &str = "Resume your work.";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("report text does not start with its header {header}")]
pub struct ReportTextError {
  header: String,
}

impl<'de> Deserialize<'de> for Report {
  fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    use Report as ReportRecord;

    #[derive(Deserialize)]
    #[serde(remote = "ReportRecord", tag = "report", rename_all = "camelCase")]
    enum StoredReport {
      #[serde(deserialize_with = "deserialize_sender")]
      AgentMessage {
        from: Kin,
        name: String,
      },
      ChildExited {
        child: String,
        exit: ChildExit,
      },
      ChildStopped {
        child: String,
        left: usize,
        items: usize,
      },
      ChildFailed {
        child: String,
        #[serde(default)]
        failure: Option<ChildFailure>,
      },
      Heartbeat {
        schedule: String,
        run: u64,
      },
      #[serde(rename_all = "camelCase")]
      BashDone {
        pid: u32,
        exit_code: i64,
        #[serde(default)]
        stopped_by: Option<BashStopper>,
      },
      JobSettled {
        job: JobId,
        status: CellStatus,
      },
    }

    StoredReport::deserialize(deserializer)
  }
}

fn deserialize_sender<'de, D: serde::Deserializer<'de>>(
  deserializer: D,
) -> Result<(Kin, String), D::Error> {
  #[derive(Default, Deserialize)]
  #[serde(default)]
  struct AgentMessage {
    from: Option<Kin>,
    name: Option<String>,
    sender: Option<String>,
  }

  let AgentMessage { from, name, sender } = AgentMessage::deserialize(deserializer)?;
  let (None, Some(label)) = (from, sender) else {
    return Ok((from.unwrap_or(Kin::User), name.unwrap_or_default()));
  };
  Ok(match label.split_once(':') {
    Some(("child", child)) => (Kin::Child, child.to_owned()),
    Some(("parent", parent)) => (Kin::Parent, parent.to_owned()),
    Some(("peer", peer)) => (Kin::Peer, peer.to_owned()),
    _ => (Kin::User, label),
  })
}

#[cfg(test)]
#[path = "input_origin_tests.rs"]
mod tests;
