#![allow(
  clippy::large_futures,
  clippy::too_many_lines,
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]
#![cfg_attr(test, allow(clippy::float_cmp))]

pub mod admission;
pub mod agent_messaging;
mod html;
// RLM kernel subsystem: persistent IPython kernel lifecycle.
pub mod agent_log;
pub mod auth;
pub mod autonomous;
pub(crate) mod autoresearch;
pub mod child_workspace;
pub mod cron;
pub mod durable;
pub mod export_html;
pub mod image_dimensions;
pub mod kernel;
pub mod mcp;
pub mod memory;
pub mod models;
pub mod packages;
pub mod platform;
pub mod prompts;
pub mod read_path;
pub mod refinement;
pub mod resources;
pub mod session;
pub mod settings;
pub mod skills;
pub mod slash_command_args;
pub mod state_list;
pub mod theme_rules;
pub mod tiny;
pub mod undo;
pub mod workspace_snapshot;
pub use kernel::ReplKernelManager;
