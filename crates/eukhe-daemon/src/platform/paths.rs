use std::path::{Path, PathBuf};

use anyhow::Result;
pub(crate) use eukhe_core::platform::socket_dir::prepare_socket_dir;
#[cfg(test)]
pub(crate) use eukhe_core::platform::socket_dir::SocketDir;

use crate::paths::hash_key;

/// The socket-dir check a supervisor runs before it binds `socket_path`
/// ([`prepare_socket_dir`] on its parent), for a launcher to run before
/// it spawns one: the spawned supervisor's stderr goes nowhere, so a
/// refused dir would otherwise surface only as a startup timeout.
///
/// # Errors
///
/// The refusal [`prepare_socket_dir`] gives the supervisor.
pub fn check_daemon_socket_dir(socket_path: &Path) -> Result<()> {
  match socket_path.parent() {
    Some(parent) if !parent.as_os_str().is_empty() => prepare_socket_dir(parent).map(|_| ()),
    Some(_) | None => Ok(()),
  }
}

/// Worker endpoint next to the supervisor's: in the supervisor socket's own
/// directory (never the per-user default dir, so a daemon on a custom
/// socket keeps every endpoint it mints under that socket's dir), named by
/// [`worker_socket_prefix`] plus the worker id prefix (TS
/// `workerSocketPath`).
#[must_use]
pub fn worker_socket_path(supervisor_socket_path: &Path, worker_id: &str) -> PathBuf {
  supervisor_socket_path
    .parent()
    .unwrap_or_else(|| Path::new(""))
    .join(format!(
      "{}{}.sock",
      worker_socket_prefix(supervisor_socket_path),
      &worker_id[..12.min(worker_id.len())]
    ))
}

/// The file-name prefix every worker endpoint of one supervisor shares:
/// `worker-<hash12(supervisor socket)>-`. The hashed key keeps the workers
/// of several supervisors that share one directory apart.
#[must_use]
pub(crate) fn worker_socket_prefix(supervisor_socket_path: &Path) -> String {
  let key = hash_key(&supervisor_socket_path.to_string_lossy(), 12);
  format!("worker-{key}-")
}

pub use eukhe_types::daemon::SocketIdentity;
pub use eukhe_types::platform::socket_identity;
#[cfg(test)]
#[path = "paths_tests.rs"]
mod tests;
