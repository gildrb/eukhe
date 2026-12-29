#![allow(clippy::large_futures)]
#![allow(
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]
// The fn-length threshold is a style gate, not correctness; the structure
// campaign owns the god-fn splits as a follow-up.
#![allow(clippy::too_many_lines)]
// API-shape opinions, not defects; the surfaces are deliberate.
#![allow(
  clippy::unnecessary_wraps,
  clippy::zero_sized_map_values,
  clippy::struct_excessive_bools,
  clippy::struct_field_names
)]
use std::process::{Child, Command};
use std::time::{Duration, Instant};

#[path = "../support/process_table.rs"]
mod process_table;
#[path = "../support/supervisor.rs"]
mod supervisor;
use supervisor::daemon::supervisor_command;
use supervisor::process::Daemon;
use supervisor::spawn_daemon;

mod attach;
mod compaction;
mod create;
mod event_order;
mod lifecycle;
mod read_goldens;
mod shutdown;
mod side_questions;
mod tool_results;

#[path = "../support/command_client.rs"]
mod command_client;
type Client = command_client::Client<15, 20, 5>;

#[path = "../support/buffered_lines.rs"]
mod buffered_lines;
