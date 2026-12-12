//! Supervisor startup variants used by separate integration binaries.
#![allow(dead_code)] // Each binary selects its readiness and environment policy.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

#[path = "daemon.rs"]
pub(super) mod daemon;
#[path = "process.rs"]
pub(super) mod process;
use process::Daemon;

/// Bound orphan lifetime if teardown kills the supervisor before its workers.
fn command(socket: &Path, agent_dir: &Path) -> Command {
    let mut command = daemon::supervisor_command(socket, agent_dir);
    command.env(
        eukhe_daemon::worker::WORKER_SUPERVISOR_LOST_EXIT_MS_ENV,
        "15000",
    );
    command
}

pub(super) fn spawn_supervisor(socket: &Path, agent_dir: &Path) -> Daemon {
    std::fs::create_dir_all(agent_dir).expect("agent dir");
    Daemon::spawn_bound(
        command(socket, agent_dir).env_remove("EUKHE_CODING_AGENT_DIR"),
        socket,
        Duration::from_secs(10),
    )
}

pub(super) fn spawn_daemon(socket: &Path, agent_dir: &Path) -> Daemon {
    Daemon::spawn_bound(
        &mut command(socket, agent_dir),
        socket,
        Duration::from_secs(10),
    )
}

/// Restart can leave a stale socket path. Wait for accepts, not existence.
pub(super) fn spawn_listening(socket: &Path, agent_dir: &Path) -> Daemon {
    Daemon::spawn_listening(
        &mut command(socket, agent_dir),
        socket,
        Duration::from_secs(15),
    )
}

pub(super) fn spawn_local(socket: &Path, agent_dir: &Path) -> Daemon {
    Daemon::spawn_listening(
        command(socket, agent_dir).env("EUKHE_CODING_AGENT_DIR", agent_dir),
        socket,
        Duration::from_secs(15),
    )
}
