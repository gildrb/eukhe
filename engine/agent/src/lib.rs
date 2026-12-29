#![allow(
  clippy::large_futures,
  clippy::too_many_lines,
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]
#![cfg_attr(test, allow(clippy::float_cmp))]

pub mod acceptance;
pub mod admission;
pub mod agent_log;
pub mod agent_messaging;
pub mod auth;
pub mod autonomous;
pub(crate) mod autoresearch;
pub mod budget;
pub mod child_workspace;
pub mod context;
pub mod cron;
pub mod execution;
pub mod export_html;
pub mod history;
mod html;
pub mod image_dimensions;
pub mod kernel;
pub mod lifecycle;
pub mod local_transport;
pub mod mcp;
pub mod memory;
pub mod models;
pub mod observe;
pub mod orchestration;
pub mod packages;
pub mod prompts;
pub mod read_path;
pub mod refinement;
pub mod resources;
pub mod settings;
pub mod skills;
pub mod slash_command_args;
pub mod state_list;
pub mod storage;
pub mod theme_rules;
pub mod tiny;
pub mod undo;
pub mod workspace_snapshot;
pub use kernel::ReplKernelManager;
