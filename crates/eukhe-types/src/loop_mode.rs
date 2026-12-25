use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The prompt text that stops a session's loop and never starts one.
pub const LOOP_STOP_COMMAND: &str = "/loop --stop";

/// The condition of a loop. A command (`stated` false): a shell command
/// whose exit status decides. A stated condition (`stated`): the condition
/// the user wrote in words, in `command`, decided by a model judge; no word
/// of it runs. `until`: the loop stops once the condition holds; else
/// (`--while`) once it no longer holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopCondition {
  pub command: String,
  pub until: bool,
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  pub stated: bool,
}

/// What one check of the condition showed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LoopEvidence {
  /// The command exited with this status.
  Exited { code: u64 },
  /// The command ended with no exit status (a signal).
  NoStatus,
  /// The command outran `loop.conditionTimeoutMs`.
  TimedOut,
  /// The command could not start.
  SpawnFailed,
  /// The check was cancelled before it answered.
  Cancelled,
  /// The judge of a stated condition ruled: `met`, the condition holds.
  Ruled { met: bool },
  /// The judge of a stated condition could not rule (its request failed,
  /// or its reply answered neither).
  Unruled,
}

/// What a piece of evidence says of the loop's stop condition. On the wire
/// it is the number shared with the verified-done pillar: 0 confirmed,
/// 1 refuted, 2 broken, 3 unjudged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum LoopVerdict {
  /// The stop condition holds.
  Confirmed = 0,
  /// The stop condition does not hold yet.
  Refuted = 1,
  /// The check itself is broken: never read as either.
  Broken = 2,
  /// Nothing was learned (the check was cancelled).
  Unjudged = 3,
}

impl LoopVerdict {
  /// The wire number.
  #[must_use]
  pub fn tag(self) -> u8 {
    self as u8
  }

  /// The verdict of a wire number.
  #[must_use]
  pub fn from_tag(tag: u8) -> Option<Self> {
    [Self::Confirmed, Self::Refuted, Self::Broken, Self::Unjudged]
      .get(usize::from(tag))
      .copied()
  }
}

impl Serialize for LoopVerdict {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_u8(self.tag())
  }
}

impl<'de> Deserialize<'de> for LoopVerdict {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    let tag = u8::deserialize(deserializer)?;
    LoopVerdict::from_tag(tag)
      .ok_or_else(|| serde::de::Error::custom(format!("a loop verdict is 0 to 3, not {tag}")))
  }
}

crate::pi_ai::string_enum! {
    /// Why a loop ended.
    pub enum LoopEnd {
        /// Its stop condition was confirmed: by the condition command, or for
        /// a stated condition by the judge's ruling.
        Satisfied => "satisfied",
        /// The check broke: the condition command could not run (exit 126 or
        /// 127: it cannot run or is not found), no status, a timeout, a failed
        /// start; or the judge of a stated condition could not rule.
        CheckBroke => "check_broke",
        /// The iteration count is used up.
        OutOfTurns => "out_of_turns",
        /// The time is used up.
        OutOfTime => "out_of_time",
        /// Three turns failed in a row.
        TurnsFailed => "turns_failed",
        /// The budget funds no further turn.
        OutOfBudget => "out_of_budget",
        /// The user stopped it.
        Stopped => "stopped",
    }
}

/// Where a loop is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LoopPhase {
  /// No loop.
  Off,
  /// On, waiting for the prompt to repeat.
  Armed,
  /// An iteration's turn is in flight.
  Turn,
  /// The turn settled; the condition is checked.
  Judging,
  /// Suspended by the user's interrupt, waiting for a new prompt.
  Paused,
  /// Over.
  Ended { end: LoopEnd },
}

impl LoopPhase {
  /// Whether a loop is on (armed, in a turn, judging or paused).
  #[must_use]
  pub fn is_on(self) -> bool {
    matches!(
      self,
      LoopPhase::Armed | LoopPhase::Turn | LoopPhase::Judging | LoopPhase::Paused
    )
  }
}

/// The bound given at `/loop`: a count of automatic iterations or a span.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  tag = "kind",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum LoopLimit {
  Iterations { iterations: u64 },
  Duration { duration_ms: u64 },
}

/// The last evidence a loop read, and the iteration it was read after.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopCheck {
  pub iteration: u64,
  pub evidence: LoopEvidence,
}

/// The state of one session's loop: the value the compiled core steps
/// (`bend/loop.bend` `St`), kept in the session's durable storage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopState {
  pub phase: LoopPhase,
  /// The iterations started (the first turn is 1).
  pub iteration: u64,
  /// The automatic iterations left; absent with no count.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub remaining: Option<u64>,
  /// The deadline, in milliseconds since the epoch; absent with no span.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub deadline_ms: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub condition: Option<LoopCondition>,
  /// The prompt repeated; empty while armed or paused.
  pub prompt: String,
  /// The turns that failed in a row.
  pub failures: u64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub last_check: Option<LoopCheck>,
}

impl Default for LoopState {
  /// No loop.
  fn default() -> Self {
    Self {
      phase: LoopPhase::Off,
      iteration: 0,
      remaining: None,
      deadline_ms: None,
      condition: None,
      prompt: String::new(),
      failures: 0,
      last_check: None,
    }
  }
}

/// What every surface shows of a loop: its state, the bound it was started
/// with, the verdict of its last evidence (why it is still running, or why
/// it ended), and the last line the loop reported.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopStatus {
  #[serde(flatten)]
  pub state: LoopState,
  /// The bound given at `/loop`.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub limit: Option<LoopLimit>,
  /// When the loop was started, in milliseconds since the epoch.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub started_at_ms: Option<u64>,
  /// The verdict of `lastCheck` on the loop's stop condition (0
  /// confirmed, 1 refuted, 2 broken, 3 unjudged). The check is fresh
  /// (read after the last turn) exactly when `lastCheck.iteration ==
  /// iteration`.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub verdict: Option<LoopVerdict>,
  /// The last line the loop reported (its start, its end).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub message: Option<String>,
}

impl Default for LoopStatus {
  /// No loop.
  fn default() -> Self {
    Self {
      state: LoopState::default(),
      limit: None,
      started_at_ms: None,
      verdict: None,
      message: None,
    }
  }
}

#[cfg(test)]
#[path = "loop_mode_tests.rs"]
mod tests;
