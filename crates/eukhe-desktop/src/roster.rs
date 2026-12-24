use serde::{Deserialize, Serialize};

use crate::geometry::GlobalRect;
use crate::types::{Pid, WindowId};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Listing {
  Listed,
  Unlisted,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RosterWindow {
  pub id: WindowId,
  pub pid: Pid,
  pub app: String,
  pub title: String,
  pub bounds: GlobalRect,
  pub layer: i32,
  pub alpha: f64,
  pub listing: Listing,
}
