use std::path::PathBuf;

use crate::platform::access::current_uid;
use crate::platform::dirs::{agent_dir, RUN_DIR_NAME};

#[must_use]
pub fn socket_dir() -> PathBuf {
  agent_dir().map_or_else(legacy_socket_dir, |dir| dir.join(RUN_DIR_NAME))
}

#[must_use]
pub fn default_daemon_socket_path() -> PathBuf {
  socket_dir().join("daemon.sock")
}

#[must_use]
pub fn legacy_socket_dir() -> PathBuf {
  let tmp = std::env::var_os("TMPDIR").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
  tmp.join(format!("eukhe-{}", current_uid()))
}

#[must_use]
pub fn legacy_daemon_socket_path() -> PathBuf {
  legacy_socket_dir().join("daemon.sock")
}
