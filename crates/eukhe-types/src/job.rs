use std::fmt;

use serde::{Deserialize, Serialize};

use crate::input_origin::Report;

/// A job's id, unique within its session. It is a report header value, so
/// it holds no brackets, whitespace, commas, or colons.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct JobId(String);

/// A job id with a character a report header cannot carry.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("job id {0:?} is empty or holds a bracket, whitespace, comma, or colon")]
pub struct JobIdError(String);

impl JobId {
  /// # Errors
  ///
  /// `id` is empty or holds a bracket, whitespace, comma, or colon.
  pub fn new(id: impl Into<String>) -> Result<Self, JobIdError> {
    let id = id.into();
    let header_safe = !id.is_empty()
      && !id
        .chars()
        .any(|c| c.is_whitespace() || matches!(c, '[' | ']' | ',' | ':'));
    if header_safe {
      Ok(Self(id))
    } else {
      Err(JobIdError(id))
    }
  }

  #[must_use]
  pub fn as_str(&self) -> &str {
    &self.0
  }
}

impl fmt::Display for JobId {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.0)
  }
}

impl TryFrom<String> for JobId {
  type Error = JobIdError;

  fn try_from(id: String) -> Result<Self, Self::Error> {
    Self::new(id)
  }
}

impl From<JobId> for String {
  fn from(id: JobId) -> Self {
    id.0
  }
}

/// How a detached cell or `bash` tool script ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CellStatus {
  /// The cell ran to its end.
  Ok,
  /// The cell raised.
  Error,
  /// The cell honored a cancel's interrupt.
  Aborted,
  /// The cell ignored a cancel's interrupt past the grace, so its kernel
  /// was killed: its effects are unknown (ADR 0011).
  Killed,
  /// The job's process died with the worker that ran it (a crash or a
  /// restart): it may have partly run, its output is lost, and it is
  /// never run again (exactly-once effects: interrupted).
  Interrupted,
}

impl CellStatus {
  /// The status as a report header value.
  #[must_use]
  pub fn label(self) -> &'static str {
    match self {
      Self::Ok => "ok",
      Self::Error => "error",
      Self::Aborted => "aborted",
      Self::Killed => "killed",
      Self::Interrupted => "interrupted",
    }
  }
}

/// Who stopped a background kernel `bash()` command before it settled. A
/// command that exits nonzero after a stop was stopped, not failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BashStopper {
  /// The agent's own code (`handle.kill()`).
  Agent,
  /// The user, from the bash view.
  User,
  /// A cancelled one-shot `await bash(...)` (an interrupt).
  Interrupt,
}

impl BashStopper {
  /// The stopper as a report header value.
  #[must_use]
  pub fn label(self) -> &'static str {
    match self {
      Self::Agent => "agent",
      Self::User => "user",
      Self::Interrupt => "interrupt",
    }
  }
}

/// One settled job: the row that wakes the session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum JobSettled {
  /// A detached `python` cell ended; `output` is its whole projection,
  /// bounded once by the producer (ADR 0009).
  Cell {
    job: JobId,
    status: CellStatus,
    output: String,
  },
  /// A detached `bash` tool script ended (`Ok`: it finished with status
  /// 0; `Error`: another status, an `exit`, or a refused step;
  /// `Killed`: its job's kill); `output` is its whole projection,
  /// bounded once by the producer.
  Shell {
    job: JobId,
    status: CellStatus,
    output: String,
  },
  /// A background kernel `bash()` command exited; its output stays with
  /// the handle. `stopped_by` is set when its nonzero exit followed a
  /// stop request.
  #[serde(rename_all = "camelCase")]
  Bash {
    pid: u32,
    command: String,
    exit_code: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stopped_by: Option<BashStopper>,
  },
}

impl JobSettled {
  /// The report the woken input carries.
  #[must_use]
  pub fn report(&self) -> Report {
    match self {
      Self::Cell { job, status, .. } | Self::Shell { job, status, .. } => Report::JobSettled {
        job: job.clone(),
        status: *status,
      },
      Self::Bash {
        pid,
        exit_code,
        stopped_by,
        ..
      } => Report::BashDone {
        pid: *pid,
        exit_code: *exit_code,
        stopped_by: *stopped_by,
      },
    }
  }
}

#[cfg(test)]
#[path = "job_tests.rs"]
mod tests;
