use std::path::{Path, PathBuf};

use anyhow::Result;
pub(crate) use eukhe_core::platform::socket_dir::prepare_socket_dir;
#[cfg(test)]
pub(crate) use eukhe_core::platform::socket_dir::SocketDir;

use crate::paths::hash_key;

/// # Errors
pub fn check_daemon_socket_dir(socket_path: &Path) -> Result<()> {
  match socket_path.parent() {
    Some(parent) if !parent.as_os_str().is_empty() => prepare_socket_dir(parent).map(|_| ()),
    Some(_) | None => Ok(()),
  }
}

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
