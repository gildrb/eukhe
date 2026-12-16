//! Persisted schedule state shared with the cron rule.

use serde::{Deserialize, Serialize};

/// The job file stores these names; the compiled rule uses their declaration order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Active,
    Paused,
    Completed,
    Cancelled,
}
