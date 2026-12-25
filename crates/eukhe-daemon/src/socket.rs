use std::path::Path;
use std::time::Duration;

use anyhow::anyhow;
use anyhow::{Context as _, Result};

pub use crate::platform::{socket_identity, worker_socket_path, SocketIdentity};

/// Try to connect to an endpoint within `timeout`; true when a peer accepts.
pub async fn can_connect(path: &Path, timeout: Duration) -> bool {
  let connect = eukhe_types::platform::transport::connect_transport(
    path,
    eukhe_bend::rules::server_peer::PEER_RULES,
  );
  match tokio::time::timeout(timeout, connect).await {
    Ok(Ok(stream)) => {
      drop(stream);
      true
    }
    _ => false,
  }
}

/// Staleness after which the cleanup lock of a crashed holder is reclaimed
/// (TS `DAEMON_SOCKET_LOCK_STALE_MS`).
const LOCK_STALE_AFTER: Duration = Duration::from_secs(5);
/// Live-lock retry cadence (TS `DAEMON_SOCKET_RELEASE_POLL_MS`) and cap
/// (TS `acquireDaemonSocketPathLease`'s 600 retries): ~15s total.
const LOCK_RETRY_INTERVAL: Duration = Duration::from_millis(25);
const LOCK_RETRIES: u32 = 600;

/// Acquire the cross-process cleanup lock (TS `acquireDaemonSocketPathLease`):
/// proper-lockfile's empty `{path}.lock` directory. Holding it for the whole
/// probe/unlink sequence is what closes the unlink's check-then-act window -
/// a competing startup worker must queue here, so it cannot pass its own
/// stale probe and bind a live listener between this process's identity
/// check and its unlink.
async fn acquire_cleanup_lock(path: &Path) -> Result<eukhe_core::platform::LockDir> {
  for attempt in 0..=LOCK_RETRIES {
    match eukhe_core::platform::LockDir::acquire(path, LOCK_STALE_AFTER) {
      Ok(lock) => return Ok(lock),
      Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
      Err(error) => return Err(anyhow!("Daemon socket cleanup lock: {error}")),
    }
    if attempt == LOCK_RETRIES {
      break;
    }
    tokio::time::sleep(LOCK_RETRY_INTERVAL).await;
  }
  Err(anyhow!(
    "Timed out waiting for the daemon socket cleanup lock: {}",
    path.display()
  ))
}

/// Remove a stale socket file after verifying nothing is listening.
///
/// A stale socket file blocks `bind`.
///
/// # Errors
///
/// Returns an error when the parent directory is not safe or cannot be
/// created ([`crate::platform::prepare_socket_dir`]), the socket path
/// cannot be stat'ed, a live listener already answers on the socket (in
/// use), the cross-process cleanup lock cannot be acquired, or the locked
/// cleanup itself fails.
pub async fn prepare_socket_path(path: &Path) -> Result<()> {
  if let Some(parent) = path.parent() {
    crate::platform::prepare_socket_dir(parent)?;
  }
  // An abstract endpoint (Linux) leaves no file: a live listener of the
  // name, of any uid, is the one thing that blocks the bind.
  if !eukhe_types::platform::transport::ENDPOINTS_ARE_FILES
    && tokio::time::timeout(
      Duration::from_millis(250),
      eukhe_types::platform::transport::connect_tokio(path),
    )
    .await
    .is_ok_and(|connected| connected.is_ok())
  {
    return Err(anyhow!("Daemon socket already in use: {}", path.display()));
  }
  match std::fs::symlink_metadata(path) {
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
    Err(error) => return Err(anyhow!("Daemon socket path stat failed: {error}")),
    Ok(_) => {}
  }
  if can_connect(path, Duration::from_millis(250)).await {
    return Err(anyhow!("Daemon socket already in use: {}", path.display()));
  }
  let _lock = acquire_cleanup_lock(path).await?;
  prepare_locked_socket_path(path).await
}

/// Probe + grace wait + unlink for a probed-stale socket file (TS
/// `prepareUnixDaemonSocketPath`), or the removal of a link to a short
/// endpoint nothing serves (a path too long to name one,
/// `eukhe_core::platform::endpoint`); the caller owns the cleanup lock.
async fn prepare_locked_socket_path(path: &Path) -> Result<()> {
  use std::os::unix::fs::FileTypeExt;
  let Ok(metadata) = std::fs::symlink_metadata(path) else {
    return Ok(());
  };
  if eukhe_types::platform::endpoints::is_endpoint_link(path) {
    if can_connect(path, Duration::from_millis(250)).await {
      return Err(anyhow!("Daemon socket already in use: {}", path.display()));
    }
    eukhe_core::platform::endpoint::remove_link(path)
      .with_context(|| format!("remove the stale socket link {}", path.display()))?;
    return Ok(());
  }
  if !metadata.file_type().is_socket() {
    return Err(anyhow!(
      "Daemon socket path exists and is not a socket: {}",
      path.display()
    ));
  }
  let stale_identity = SocketIdentity {
    dev: std::os::unix::fs::MetadataExt::dev(&metadata),
    ino: std::os::unix::fs::MetadataExt::ino(&metadata),
  };
  if can_connect(path, Duration::from_millis(250)).await {
    return Err(anyhow!("Daemon socket already in use: {}", path.display()));
  }
  let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
  while tokio::time::Instant::now() < deadline {
    tokio::time::sleep(Duration::from_millis(25)).await;
    if !path.exists() {
      return Ok(());
    }
    match socket_identity(path) {
      None => return Ok(()),
      Some(current) if current == stale_identity => {}
      Some(_) => {
        return Err(anyhow!(
          "Daemon socket changed ownership while waiting for cleanup: {}",
          path.display()
        ))
      }
    }
    if can_connect(path, Duration::from_millis(250)).await {
      return Err(anyhow!("Daemon socket already in use: {}", path.display()));
    }
  }
  unlink_stale_socket(path, stale_identity).await
}

/// Final gate before unlinking a probed-stale socket file: refuse while a
/// live listener answers, and remove only the exact inode that was probed
/// stale - a file replaced between the probe and the unlink stays untouched.
/// The caller holds the cleanup lock, so competing startup workers are
/// serialized out of this check-then-act window; the identity gate covers
/// processes that do not take the lock (non-eukhe-daemon), like the TS gate
/// behind proper-lockfile's lease.
async fn unlink_stale_socket(path: &Path, expected: SocketIdentity) -> Result<()> {
  if can_connect(path, Duration::from_millis(250)).await {
    return Err(anyhow!("Daemon socket already in use: {}", path.display()));
  }
  match socket_identity(path) {
    None => Ok(()),
    Some(current) if current == expected => {
      std::fs::remove_file(path)?;
      Ok(())
    }
    Some(_) => Err(anyhow!(
      "Daemon socket changed ownership while waiting for cleanup: {}",
      path.display()
    )),
  }
}

/// Remove the socket file when it still belongs to this supervisor
/// incarnation.
///
/// The remove runs under the cleanup lock's best-effort twin (TS
/// `cleanupDaemonSocketPath` takes proper-lockfile's sync lock with zero
/// retries): contention means another daemon owns the socket path, so its
/// cleanup - not ours - covers the identity gate's check-then-act window.
pub fn cleanup_socket_path(path: &Path, expected_identity: Option<SocketIdentity>) {
  if !path.exists() {
    return;
  }
  let Ok(_cleanup_lock) = eukhe_core::platform::LockDir::acquire(path, LOCK_STALE_AFTER) else {
    return;
  };
  if let Some(expected) = expected_identity {
    match socket_identity(path) {
      Some(current) if current == expected => {}
      _ => return,
    }
  }
  let _ = std::fs::remove_file(path);
}

/// The exit cleanup after the owner's own listener is closed (the TS
/// graceful-shutdown sequence closes before cleanup). A successor's live
/// listener must survive even when a poisoned bind-time identity capture
/// names the successor's inode. A nonblocking connect can distinguish a
/// definitely closed listener (`ECONNREFUSED`) from a saturated backlog
/// (`EAGAIN` on Linux); unknown outcomes preserve the socket path. Only
/// after definite refusal may the existing cleanup lock and identity gate
/// unlink the stale, still-ours socket. TS cleanup checks identity alone,
/// so the poisoned-capture case remains a disclosed TS difference.
///
/// A caller without a captured identity never unlinks: `None` skips
/// `cleanup_socket_path`'s inode gate, so a replacement that binds the
/// path between this probe and that remove would lose its live file to
/// an identity-less unlink. The worker's exit paths wait for the serve
/// handshake's confirmation - which always follows the identity capture -
/// so a registration-refusal exit inside the bind->capture window still
/// reads its own captured identity; `None` reaches here only from exits
/// before the bind (no listener, no file), and the cleanup stays a no-op.
pub fn cleanup_socket_path_after_close(path: &Path, expected_identity: Option<SocketIdentity>) {
  let Some(expected) = &expected_identity else {
    return;
  };
  if eukhe_types::platform::endpoints::is_endpoint_link(path) {
    cleanup_link_after_close(path, expected);
    return;
  }
  if !path.exists() || !eukhe_types::platform::transport::unix_listener_definitely_closed(path) {
    return;
  }
  cleanup_socket_path(path, expected_identity);
}

/// The exit cleanup of a link to a short endpoint (a path too long to name
/// one): the link goes once nothing listens at its abstract endpoint (the
/// kernel's census, Linux) and it is still the link this owner made. A
/// socket file endpoint (macOS) stays, as a socket file at the path does
/// (a refused connect there is not definitive): the next bind's prepare
/// removes both.
fn cleanup_link_after_close(path: &Path, expected: &SocketIdentity) {
  if eukhe_types::platform::transport::ENDPOINTS_ARE_FILES {
    return;
  }
  let endpoint = eukhe_types::platform::transport::endpoint_behind(path);
  if eukhe_types::platform::endpoints::listening_abstract(&endpoint).is_some() {
    return;
  }
  let Ok(_cleanup_lock) = eukhe_core::platform::LockDir::acquire(path, LOCK_STALE_AFTER) else {
    return;
  };
  if socket_identity(path).as_ref() == Some(expected) {
    let _ = eukhe_core::platform::endpoint::remove_link(path);
  }
}

/// The bind-capture gap seam (the `EUKHE_DAEMON_EVENT_LOG` seam family): a
/// replacement landing between the bind and the bind-time identity capture
/// poisons the captured identity - the exact residual the
/// close-listener exit cleanup exists to survive. Production leaves the
/// gap unset, so the bind and the capture stay back-to-back; the
/// poisoned-capture oracle sets the gap so the replacement provably lands
/// in the window instead of racing microseconds, and the early-signal
/// oracle sets it so a SIGTERM provably lands after the socket accepts
/// connects but before the accept loop runs.
pub const BIND_CAPTURE_GAP_ENV: &str = "EUKHE_DAEMON_BIND_CAPTURE_GAP_MS";

/// Sleep the bounded bind-capture fault-injection gap in debug builds only.
/// Production binaries never pause startup between bind and identity capture.
pub async fn bind_capture_gap() {
  #[cfg(debug_assertions)]
  if let Ok(raw) = std::env::var(BIND_CAPTURE_GAP_ENV) {
    if let Ok(ms @ 1..=2_000) = raw.parse::<u64>() {
      tokio::time::sleep(Duration::from_millis(ms)).await;
    }
  }
}

/// Supervisor-start sweep of this supervisor's leftover worker endpoints:
/// every `worker-<key>-*.sock` beside the supervisor socket (and every
/// orphaned `.lock` dir of one) whose worker is gone - a killed worker
/// cannot unlink its own socket. Live workers answer the probe and keep
/// theirs; other supervisors' endpoints carry another key and are never
/// considered. Each endpoint's cleanup lock is taken without waiting: a
/// fresh lock means a live process is preparing or cleaning it, so the
/// file stays its business; taking it reclaims a crashed holder's stale
/// lock dir, and releasing it removes the dir. Only socket files and links
/// to a short endpoint (a path too long to name one) are unlinked, and
/// only the inode that was probed dead. Returns how many were removed.
pub(crate) async fn reap_stale_worker_sockets(supervisor_socket: &Path) -> usize {
  use std::os::unix::fs::FileTypeExt;
  let dir = match supervisor_socket.parent() {
    Some(parent) if !parent.as_os_str().is_empty() => parent,
    _ => Path::new("."),
  };
  let prefix = crate::platform::worker_socket_prefix(supervisor_socket);
  let Ok(entries) = std::fs::read_dir(dir) else {
    return 0;
  };
  let endpoints: std::collections::BTreeSet<std::path::PathBuf> = entries
    .filter_map(std::result::Result::ok)
    .filter_map(|entry| {
      let name = entry.file_name().into_string().ok()?;
      let socket_name = name.strip_suffix(".lock").unwrap_or(&name);
      (socket_name.starts_with(&prefix)
        && Path::new(socket_name)
          .extension()
          .is_some_and(|ext| ext == "sock"))
      .then(|| dir.join(socket_name))
    })
    .collect();
  let mut removed = 0;
  for endpoint in endpoints {
    let Ok(_cleanup_lock) = eukhe_core::platform::LockDir::acquire(&endpoint, LOCK_STALE_AFTER)
    else {
      continue;
    };
    let is_link = eukhe_types::platform::endpoints::is_endpoint_link(&endpoint);
    let reapable = is_link
      || std::fs::symlink_metadata(&endpoint)
        .is_ok_and(|metadata| metadata.file_type().is_socket());
    let Some(probed) = socket_identity(&endpoint).filter(|_| reapable) else {
      continue;
    };
    if !can_connect(&endpoint, Duration::from_millis(250)).await
      && socket_identity(&endpoint) == Some(probed)
      && if is_link {
        eukhe_core::platform::endpoint::remove_link(&endpoint).is_ok()
      } else {
        std::fs::remove_file(&endpoint).is_ok()
      }
    {
      removed += 1;
    }
  }
  removed
}

/// Test fixture: the socket file a crashed endpoint leaves behind. The
/// socket binds `path` but never listens, so a connect is refused for as
/// long as any descriptor copy lives. A bound-then-dropped LISTENER does
/// not give that guarantee in a test process: a concurrent test's
/// `fork` copies the listener's descriptor, and the copy keeps the socket
/// accepting until that child's `exec` closes it (milliseconds under
/// load), so a probe in that window sees a live listener.
#[cfg(test)]
pub(crate) fn bind_dead_socket(path: &Path) -> socket2::Socket {
  let socket = socket2::Socket::new(socket2::Domain::UNIX, socket2::Type::STREAM, None)
    .expect("dead socket fixture: create");
  let address = socket2::SockAddr::unix(path).expect("dead socket fixture: address");
  socket.bind(&address).expect("dead socket fixture: bind");
  socket
}

#[cfg(test)]
#[path = "socket_tests.rs"]
mod tests;
