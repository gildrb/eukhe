#![allow(dead_code)] // each including test binary uses its own subset

use std::path::Path;
use std::time::Duration;

use super::process::Daemon;

pub struct Supervisor {
  daemon: Daemon,
}

impl Supervisor {
  pub fn start(
    socket: &Path,
    agent_dir: &Path,
    log: &Path,
    env: &[(String, String)],
  ) -> Supervisor {
    let log = std::fs::OpenOptions::new()
      .create(true)
      .append(true)
      .open(log)
      .expect("supervisor log");
    let mut command = super::daemon::supervisor_command(socket, agent_dir);
    command
      .stderr(log)
      .env_remove("EUKHE_CODING_AGENT_DIR")
      .env(
        eukhe_daemon::worker::WORKER_SUPERVISOR_LOST_EXIT_MS_ENV,
        "30000",
      )
      .env("EUKHE_DAEMON_WORKER_CONNECT_TIMEOUT_MS", "90000")
      .envs(env.iter().map(|(name, value)| (name, value)));
    Supervisor {
      daemon: Daemon::spawn_listening(&mut command, socket, Duration::from_mins(3)),
    }
  }

  pub fn kill(&mut self) {
    self.daemon.kill_supervisor();
  }
}
