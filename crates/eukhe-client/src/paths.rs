use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use eukhe_types::platform::daemon_socket::default_daemon_socket_path;
use eukhe_types::platform::dirs::expand_tilde;

pub const ENV_DAEMON_SOCKET: &str = "EUKHE_DAEMON_SOCKET";

#[must_use]
pub fn resolve_daemon_socket_path(explicit: Option<&Path>) -> PathBuf {
  let socket_path = explicit
    .map(|path| expand_tilde_os(path.as_os_str()))
    .or_else(|| {
      std::env::var_os(ENV_DAEMON_SOCKET)
        .filter(|value| !value.is_empty())
        .as_deref()
        .map(expand_tilde_os)
    })
    .unwrap_or_else(default_daemon_socket_path);
  std::env::current_dir()
    .unwrap_or_else(|_| PathBuf::from("."))
    .join(socket_path)
}

fn expand_tilde_os(value: &OsStr) -> PathBuf {
  value
    .to_str()
    .map_or_else(|| PathBuf::from(value), expand_tilde)
}

#[cfg(test)]
#[path = "paths_tests.rs"]
mod tests;
