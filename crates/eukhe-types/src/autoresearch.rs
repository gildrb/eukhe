use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "bool", into = "bool")]
pub enum Direction {
  Lower,
  Higher,
}

impl From<bool> for Direction {
  fn from(higher: bool) -> Self {
    if higher {
      Self::Higher
    } else {
      Self::Lower
    }
  }
}

impl From<Direction> for bool {
  fn from(direction: Direction) -> Self {
    direction == Direction::Higher
  }
}

crate::pi_ai::string_enum! {
    pub enum Status {
        Keep => "keep",
        Discard => "discard",
        Crash => "crash",
        ChecksFailed => "checks_failed",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "ModeRecord", into = "ModeRecord")]
pub enum Mode {
  On,
  Off,
}

#[derive(Serialize, Deserialize)]
struct ModeRecord {
  on: bool,
}

impl From<ModeRecord> for Mode {
  fn from(record: ModeRecord) -> Self {
    if record.on {
      Self::On
    } else {
      Self::Off
    }
  }
}

impl From<Mode> for ModeRecord {
  fn from(mode: Mode) -> Self {
    Self {
      on: mode == Mode::On,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
  pub name: String,
  pub goal: String,
  pub metric: String,
  pub unit: String,
  #[serde(rename = "higher_is_better")]
  pub direction: Direction,
  pub secondary: Vec<String>,
  pub scope: Vec<String>,
  pub off_limits: Vec<String>,
  pub max_iterations: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
  Init {
    config: Config,
    new_segment: bool,
    harness: bool,
  },
  Start {
    run: u32,
  },
  Line {
    text: String,
  },
  Finish {
    exit_code: i32,
    timed_out: bool,
  },
  Log {
    status: Status,
    description: String,
    justification: Option<String>,
    deviations: u32,
  },
  Flag {
    run: u32,
    reason: String,
  },
  #[serde(rename = "mode")]
  SetMode(Mode),
}
