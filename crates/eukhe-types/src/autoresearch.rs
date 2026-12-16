//! Inputs shared by the experiment log and the compiled lab. Direction,
//! status and mode are in numeric tag order; the log uses its original JSON names.

use serde::{Deserialize, Serialize};

/// Which way the primary metric improves.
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
    /// What a logged run became.
    pub enum Status {
        Keep => "keep",
        Discard => "discard",
        Crash => "crash",
        ChecksFailed => "checks_failed",
    }
}

/// Whether the autoresearch loop runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "ModeRecord", into = "ModeRecord")]
pub enum Mode {
    On,
    Off,
}

// A mode event carries an `on` field alongside its event tag.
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

/// The experiment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub name: String,
    pub goal: String,
    /// The primary metric's name, as its `METRIC` lines spell it.
    pub metric: String,
    pub unit: String,
    #[serde(rename = "higher_is_better")]
    pub direction: Direction,
    pub secondary: Vec<String>,
    pub scope: Vec<String>,
    pub off_limits: Vec<String>,
    /// The most runs a segment logs; then the step stops the loop.
    pub max_iterations: Option<u32>,
}

/// What happens to the lab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// `autoresearch.init()`: the configuration, whether it opens a new
    /// segment, whether the benchmark harness exists.
    Init {
        config: Config,
        new_segment: bool,
        harness: bool,
    },
    /// A run starts.
    Start { run: u32 },
    /// A line of its output.
    Line { text: String },
    /// It ended.
    Finish { exit_code: i32, timed_out: bool },
    /// `autoresearch.log()`.
    Log {
        status: Status,
        description: String,
        justification: Option<String>,
        /// How many changed paths leave the scope.
        deviations: u32,
    },
    /// A logged run is flagged: its metric no longer counts.
    Flag { run: u32, reason: String },
    /// The user turned the loop on or off.
    #[serde(rename = "mode")]
    SetMode(Mode),
}
