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
    match self {
      LoopPhase::Armed | LoopPhase::Turn | LoopPhase::Judging | LoopPhase::Paused => true,
      LoopPhase::Off | LoopPhase::Ended { .. } => false,
    }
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
mod tests {
  use super::*;

  #[test]
  fn a_status_round_trips_in_its_wire_shape() {
    let status = LoopStatus {
      state: LoopState {
        phase: LoopPhase::Ended {
          end: LoopEnd::Satisfied,
        },
        iteration: 3,
        remaining: Some(7),
        deadline_ms: None,
        condition: Some(LoopCondition {
          command: "test -f done".to_owned(),
          until: true,
          stated: false,
        }),
        prompt: "fix it".to_owned(),
        failures: 0,
        last_check: Some(LoopCheck {
          iteration: 3,
          evidence: LoopEvidence::Exited { code: 0 },
        }),
      },
      limit: Some(LoopLimit::Iterations { iterations: 10 }),
      started_at_ms: Some(5),
      verdict: Some(LoopVerdict::Confirmed),
      message: None,
    };
    let text = serde_json::to_string(&status).expect("encode");
    assert_eq!(
      text,
      r#"{"phase":{"state":"ended","end":"satisfied"},"iteration":3,"remaining":7,"condition":{"command":"test -f done","until":true},"prompt":"fix it","failures":0,"lastCheck":{"iteration":3,"evidence":{"kind":"exited","code":0}},"limit":{"kind":"iterations","iterations":10},"startedAtMs":5,"verdict":0}"#
    );
    assert_eq!(
      serde_json::from_str::<LoopStatus>(&text).expect("decode"),
      status
    );
  }

  #[test]
  fn a_stated_condition_and_a_ruling_round_trip() {
    let check = LoopCheck {
      iteration: 2,
      evidence: LoopEvidence::Ruled { met: false },
    };
    let condition = LoopCondition {
      command: "the tests pass".to_owned(),
      until: true,
      stated: true,
    };
    let text = serde_json::to_string(&(&condition, check)).expect("encode");
    assert_eq!(
      text,
      r#"[{"command":"the tests pass","until":true,"stated":true},{"iteration":2,"evidence":{"kind":"ruled","met":false}}]"#
    );
    assert_eq!(
      serde_json::to_string(&LoopEvidence::Unruled).expect("encode"),
      r#"{"kind":"unruled"}"#
    );
    let old: LoopCondition =
      serde_json::from_str(r#"{"command":"test -f done","until":false}"#).expect("decode");
    assert!(!old.stated);
  }
}
