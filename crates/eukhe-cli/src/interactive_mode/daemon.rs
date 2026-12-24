use std::future::Future;

use anyhow::Context as _;
use eukhe_client::daemon_build::{Build, Caller};
use eukhe_client::launcher::{
  socket_released, DaemonReady, Launched, ProcessLauncher, SocketTakeover,
};
use eukhe_daemon::timeouts;

use super::{anyhow, Command, Duration, Path, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SupervisorLife {
  Detached,
  Caller,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Launch {
  Found,
  Started { pid: u32 },
}

static OWNED_SUPERVISORS: std::sync::LazyLock<std::sync::Mutex<Vec<std::process::Child>>> =
  std::sync::LazyLock::new(std::sync::Mutex::default);

pub(crate) type Tell<'a> = &'a (dyn Fn(&str) + Send + Sync);

fn tell_stderr(line: &str) {
  eprintln!("{line}");
}

struct CliTakeover<'a> {
  tell: Tell<'a>,
}

impl SocketTakeover for CliTakeover<'_> {
  fn shutdown_wait(&self) -> Duration {
    shutdown_wait()
  }

  fn stop_holder(&self, socket_path: &Path, why: &str) -> impl Future<Output = Result<()>> + Send {
    stop_socket_holder(socket_path, why)
  }

  fn tell(&self, line: &str) {
    (self.tell)(line);
  }
}

fn shutdown_wait() -> Duration {
  Duration::from_millis(timeouts::derived().launcher_shutdown_wait_ms)
}

#[must_use]
pub(crate) fn cli_launcher(
  exe: &Path,
  socket_path: &Path,
  spawn_cwd: &Path,
  life: SupervisorLife,
) -> ProcessLauncher {
  let mut command = Command::new(exe);
  command
    .args(["--mode", "daemon", "--daemon-socket"])
    .arg(socket_path)
    .current_dir(spawn_cwd)
    .env_remove(eukhe_daemon::worker::WORKER_ROLE_ENV)
    .env_remove(eukhe_daemon::worker::WORKER_TOKEN_ENV)
    .env_remove(eukhe_daemon::worker::WORKER_ACTIVE_SESSION_ID_ENV)
    .env_remove(eukhe_daemon::worker::WORKER_RECOVERY_JOURNAL_ENV)
    .env_remove(eukhe_daemon::worker::WORKER_SUPERVISOR_SOCKET_ENV)
    .env_remove(eukhe_daemon::worker::WORKER_SOCKET_ENV)
    .env_remove(eukhe_daemon::worker::WORKER_INSTANCE_ID_ENV)
    .env_remove(eukhe_daemon::worker::WORKER_SCRIPT_ENV)
    .env_remove(eukhe_daemon::lease::SESSION_LEASE_OWNER_ID_ENV);
  match life {
    SupervisorLife::Detached => command.env_remove(crate::daemon_mode::DAEMON_OWNER_STDIN_ENV),
    SupervisorLife::Caller => command.env(crate::daemon_mode::DAEMON_OWNER_STDIN_ENV, "1"),
  };
  eukhe_daemon::platform::set_allocator_options(&mut command);
  let launcher = ProcessLauncher::new(command, socket_path, shutdown_command(socket_path))
    .with_spawn_check(eukhe_daemon::platform::check_daemon_socket_dir);
  match life {
    SupervisorLife::Detached => launcher,
    SupervisorLife::Caller => launcher.tied_to_caller(),
  }
}

/// # Errors
pub(crate) fn own_launcher(socket_path: &Path, spawn_cwd: &Path) -> Result<ProcessLauncher> {
  let exe = std::env::current_exe().context("resolve the eukhe executable")?;
  Ok(cli_launcher(
    &exe,
    socket_path,
    spawn_cwd,
    SupervisorLife::Detached,
  ))
}

/// # Errors
pub async fn ensure_daemon_running(
  socket_path: &Path,
  spawn_cwd: &Path,
  caller: Caller,
) -> Result<DaemonReady> {
  ensure_daemon_running_telling(socket_path, spawn_cwd, caller, &tell_stderr).await
}

/// # Errors
pub(crate) async fn ensure_daemon_running_telling(
  socket_path: &Path,
  spawn_cwd: &Path,
  caller: Caller,
  tell: Tell<'_>,
) -> Result<DaemonReady> {
  let exe = std::env::current_exe().context("resolve the eukhe executable")?;
  ensure_daemon(
    &exe,
    Build::THIS,
    socket_path,
    spawn_cwd,
    caller,
    SupervisorLife::Detached,
    tell,
  )
  .await
  .map(|(ready, _launch)| ready)
}

/// # Errors
pub async fn ensure_daemon_running_with(
  exe: &Path,
  client: Build<'_>,
  socket_path: &Path,
  spawn_cwd: &Path,
  caller: Caller,
) -> Result<DaemonReady> {
  ensure_daemon(
    exe,
    client,
    socket_path,
    spawn_cwd,
    caller,
    SupervisorLife::Detached,
    &tell_stderr,
  )
  .await
  .map(|(ready, _launch)| ready)
}

/// # Errors
pub(crate) async fn ensure_daemon(
  exe: &Path,
  client: Build<'_>,
  socket_path: &Path,
  spawn_cwd: &Path,
  caller: Caller,
  life: SupervisorLife,
  tell: Tell<'_>,
) -> Result<(DaemonReady, Launch)> {
  let launcher = cli_launcher(exe, socket_path, spawn_cwd, life);
  let Launched { ready, spawned } = match caller {
    Caller::Interactive => {
      launcher
        .launch_interactive(client, &CliTakeover { tell })
        .await?
    }
    Caller::Background => launcher.launch_background(client).await?,
  };
  let launch = match spawned {
    None => Launch::Found,
    Some(supervisor) => {
      let pid = supervisor.id();
      match life {
        SupervisorLife::Caller => OWNED_SUPERVISORS
          .lock()
          .unwrap_or_else(std::sync::PoisonError::into_inner)
          .push(supervisor),
        SupervisorLife::Detached => drop(supervisor),
      }
      Launch::Started { pid }
    }
  };
  Ok((ready, launch))
}

fn shutdown_command(socket_path: &Path) -> String {
  let root = crate::daemon_discovery::current_state_root(None);
  if root.default_socket_path == socket_path && root.scope_contains(socket_path) {
    "eukhe shutdown --force".to_string()
  } else {
    format!(
      "eukhe shutdown --force --daemon-socket '{}'",
      socket_path.display()
    )
  }
}

async fn stop_socket_holder(socket_path: &Path, why: &str) -> Result<()> {
  use crate::daemon_discovery::owner::{socket_holder, SocketHolder};
  let socket = socket_path.to_path_buf();
  let holder = tokio::task::spawn_blocking(move || socket_holder(&socket))
    .await
    .context("look up the daemon socket's holder")?;
  match holder {
        Some(SocketHolder::Daemon(owner)) => {
            let pid = owner.pid;
            let command = owner.command();
            let stopped = tokio::task::spawn_blocking(move || owner.terminate())
                .await
                .context("stop the daemon socket's holder")?;
            if stopped {
                Ok(())
            } else {
                Err(anyhow!(
                    "{why}; its process (pid {pid}: {command}) survived SIGKILL."
                ))
            }
        }
        Some(SocketHolder::Other { owner, reason }) => Err(anyhow!(
            "{why}. The process holding {} (pid {}: {}) was left running because {reason}; stop it, then retry the original command.",
            socket_path.display(),
            owner.pid,
            owner.command()
        )),
        None if socket_released(socket_path, shutdown_wait()).await => Ok(()),
        None => Err(anyhow!(
            "{why}, and the process holding {} could not be identified. Run: {}, then retry the original command.",
            socket_path.display(),
            shutdown_command(socket_path)
        )),
    }
}

#[cfg(test)]
mod tests {
  use std::os::unix::fs::PermissionsExt as _;

  #[test]
  fn an_owned_socket_dir_is_repaired_and_used() {
    let home = tempfile::tempdir().expect("tempdir");
    let run = home.path().join("open");
    std::fs::create_dir(&run).expect("dir");
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o777)).expect("chmod");
    eukhe_core::platform::socket_dir::prepare_socket_dir(&run)
      .expect("the owned socket dir passes after the repair");
    let mode = std::fs::metadata(&run).expect("dir").permissions().mode() & 0o777;
    assert_eq!(
      mode, 0o755,
      "the repair stripped the group and other write bits"
    );
  }
}
