use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub const LOOP_STOP_COMMAND: &str = "/loop --stop";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopCondition {
  pub command: String,
  pub until: bool,
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  pub stated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LoopEvidence {
  Exited { code: u64 },
  NoStatus,
  TimedOut,
  SpawnFailed,
  Cancelled,
  Ruled { met: bool },
  Unruled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum LoopVerdict {
  Confirmed = 0,
  Refuted = 1,
  Broken = 2,
  Unjudged = 3,
}

impl LoopVerdict {
  #[must_use]
  pub fn tag(self) -> u8 {
    self as u8
  }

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
    pub enum LoopEnd {
        Satisfied => "satisfied",
        CheckBroke => "check_broke",
        OutOfTurns => "out_of_turns",
        OutOfTime => "out_of_time",
        TurnsFailed => "turns_failed",
        OutOfBudget => "out_of_budget",
        Stopped => "stopped",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LoopPhase {
  Off,
  Armed,
  Turn,
  Judging,
  Paused,
  Ended { end: LoopEnd },
}

impl LoopPhase {
  #[must_use]
  pub fn is_on(self) -> bool {
    matches!(
      self,
      LoopPhase::Armed | LoopPhase::Turn | LoopPhase::Judging | LoopPhase::Paused
    )
  }
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopCheck {
  pub iteration: u64,
  pub evidence: LoopEvidence,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopState {
  pub phase: LoopPhase,
  pub iteration: u64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub remaining: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub deadline_ms: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub condition: Option<LoopCondition>,
  pub prompt: String,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopStatus {
  #[serde(flatten)]
  pub state: LoopState,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub limit: Option<LoopLimit>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub started_at_ms: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub verdict: Option<LoopVerdict>,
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
