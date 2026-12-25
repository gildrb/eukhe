use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use eukhe_types::platform::daemon_socket::default_daemon_socket_path;
use eukhe_types::platform::dirs::expand_tilde;

/// `EUKHE_DAEMON_SOCKET`: the daemon socket path when no explicit one is
/// given.
pub const ENV_DAEMON_SOCKET: &str = "EUKHE_DAEMON_SOCKET";

/// The daemon socket path: `explicit` (the `--daemon-socket` flag) wins,
/// then a non-empty [`ENV_DAEMON_SOCKET`], then the per-user default
/// (`<agent dir>/run/daemon.sock`, default `~/.eukhe/run/daemon.sock`).
/// A leading `~`/`~/` expands against the home dir. A relative path
/// resolves against the current directory
/// (TS `normalizeSocketPath`), so the daemon binds, and the OS listener
/// census reports, the same absolute path every client and `shutdown`
/// resolve.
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

/// [`expand_tilde`] over a raw path: a tilde-prefixed UTF-8 value expands
/// against the home dir; anything else passes through as the original
/// bytes (a lossy conversion would rewrite a non-UTF-8 socket path and
/// point the client at a socket nobody serves).
fn expand_tilde_os(value: &OsStr) -> PathBuf {
  value
    .to_str()
    .map_or_else(|| PathBuf::from(value), expand_tilde)
}

#[cfg(test)]
#[path = "paths_tests.rs"]
mod tests;
