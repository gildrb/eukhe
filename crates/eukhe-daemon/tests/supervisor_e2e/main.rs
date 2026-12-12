//! End-to-end supervisor tests against the real `eukhe-daemon` binary: spawn the
//! supervisor on a temp socket, drive it with a JSONL socket client, verify
//! session lifecycle and streamed events with the scripted engine.
// Pedantic-gate dispositions (fleet-uniform ruling; see this lane's PR for
// the full rationale).
// Stack-resident futures by design on the daemon's hot paths; boxing the
// call sites for a lint tick is a perf regression with zero correctness gain.
#![allow(clippy::large_futures)]
// 64-bit-only targets; the narrowing casts sit at OS boundaries
// (pid/fd/time/size) where the values are bounded by the kernel - the
// dead-guard expect()s would add panic paths where silent wrap was
// deliberate.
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

#[path = "../support/daemon.rs"]
mod daemon;
#[path = "../support/process.rs"]
mod process;
#[path = "../support/process_table.rs"]
mod process_table;
use daemon::supervisor_command;
use process::Daemon;

mod attach;
mod compaction;
mod create;
mod event_order;
mod lifecycle;
mod read_goldens;
mod shutdown;
mod side_questions;
mod tool_results;

fn spawn_daemon(socket: &std::path::Path, agent_dir: &std::path::Path) -> Daemon {
    Daemon::spawn_bound(
        supervisor_command(socket, agent_dir)
            // A supervisor killed at teardown must not leak its session workers
            // into later test binaries: the worker's supervisor-lost exit (TS
            // `exitIfSupervisorOrphanedForTooLong`) runs on this short window
            // instead of the 5-minute default.
            .env(
                eukhe_daemon::worker::WORKER_SUPERVISOR_LOST_EXIT_MS_ENV,
                "15000",
            ),
        socket,
        Duration::from_secs(10),
    )
}

#[path = "../support/command_client.rs"]
mod command_client;
type Client = command_client::Client<15, 20, 5>;

#[path = "../support/buffered_lines.rs"]
mod buffered_lines;
