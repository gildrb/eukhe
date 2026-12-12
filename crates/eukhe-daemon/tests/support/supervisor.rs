use std::path::Path;
use std::time::Duration;

#[path = "daemon.rs"]
mod daemon;
#[path = "process.rs"]
pub(super) mod process;
use daemon::supervisor_command;
use process::Daemon;

/// Bound orphan lifetime if teardown kills the supervisor before its workers.
pub(super) fn spawn_supervisor(socket: &Path, agent_dir: &Path) -> Daemon {
    std::fs::create_dir_all(agent_dir).expect("agent dir");
    Daemon::spawn_bound(
        supervisor_command(socket, agent_dir)
            .env_remove("EUKHE_CODING_AGENT_DIR")
            .env(
                eukhe_daemon::worker::WORKER_SUPERVISOR_LOST_EXIT_MS_ENV,
                "15000",
            ),
        socket,
        Duration::from_secs(10),
    )
}
