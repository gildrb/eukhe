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
pub mod acp;
pub mod agent_message_broadcast;
pub mod agent_message_ingest;
pub mod agent_messaging;
pub mod branch_navigation;
mod commands;
pub mod compaction;
pub mod descriptor;
pub mod headless_parent;
pub mod hold_refusal;
mod hosting;
pub mod input_pause_lease;
pub mod job_notices;
pub mod journal;
pub mod lease;
pub mod limits_text;
pub mod mcp_connections;
pub mod model_allowlist;
mod models;
mod observation;
pub mod ownership;
pub mod paths;
pub mod platform;
pub mod prompt_admission;
pub mod protocol;
pub mod registration;
pub mod rlm_child_model;
pub mod rlm_children;
pub mod rlm_ledger;
pub mod rlm_surface;
pub mod rpc;
mod scheduling;
pub mod session_export;
pub mod session_input_pause;
pub mod session_navigation;
pub mod session_stats;
pub mod session_store;
pub mod session_usage;
pub mod side_question;
pub mod snapshot_stream;
pub mod socket;
pub mod supervisor;
pub mod supervisor_link;
pub mod timeouts;
mod transport;
pub mod types;
pub mod util;
pub mod worker;
mod workspace;

#[cfg(test)]
pub(crate) mod durable_test_support;
#[cfg(test)]
mod local_access_tests;
