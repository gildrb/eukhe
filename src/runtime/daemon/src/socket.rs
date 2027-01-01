use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::anyhow;
use anyhow::{Context as _, Result};

use eukhe_platform::socket_identity;
use eukhe_types::daemon::SocketIdentity;

pub use crate::platform::worker_socket_path;

pub async fn can_connect(path: &Path, timeout: Duration) -> bool {
  let connect =
    eukhe_platform::transport::connect_transport(path, eukhe_bend::rules::server_peer::PEER_RULES);
  match tokio::time::timeout(timeout, connect).await {
    Ok(Ok(stream)) => {
      drop(stream);
      true
    }
    _ => false,
  }
}

const LOCK_STALE_AFTER: Duration = Duration::from_secs(5);
const LOCK_RETRY_INTERVAL: Duration = Duration::from_millis(25);
const LOCK_RETRIES: u32 = 600;

async fn acquire_cleanup_lock(path: &Path) -> Result<eukhe_platform::LockDir> {
  for attempt in 0..=LOCK_RETRIES {
    match eukhe_platform::LockDir::acquire(path, LOCK_STALE_AFTER) {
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

/// # Errors
pub async fn prepare_socket_path(path: &Path) -> Result<()> {
  if let Some(parent) = path.parent() {
    crate::platform::prepare_socket_dir(parent)?;
  }
  if !eukhe_platform::transport::ENDPOINTS_ARE_FILES
    && tokio::time::timeout(
      Duration::from_millis(250),
      eukhe_platform::transport::connect_tokio(path),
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

async fn prepare_locked_socket_path(path: &Path) -> Result<()> {
  use std::os::unix::fs::FileTypeExt;
  let Ok(metadata) = std::fs::symlink_metadata(path) else {
    return Ok(());
  };
  if eukhe_platform::endpoints::is_endpoint_link(path) {
    if can_connect(path, Duration::from_millis(250)).await {
      return Err(anyhow!("Daemon socket already in use: {}", path.display()));
    }
    eukhe_core::providers::local_transport::endpoint::remove_link(path)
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

pub fn cleanup_socket_path(path: &Path, expected_identity: Option<SocketIdentity>) {
  if !path.exists() {
    return;
  }
  let Ok(_cleanup_lock) = eukhe_platform::LockDir::acquire(path, LOCK_STALE_AFTER) else {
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

pub fn cleanup_socket_path_after_close(path: &Path, expected_identity: Option<SocketIdentity>) {
  let Some(expected) = &expected_identity else {
    return;
  };
  if eukhe_platform::endpoints::is_endpoint_link(path) {
    cleanup_link_after_close(path, expected);
    return;
  }
  if !path.exists() || !eukhe_platform::transport::unix_listener_definitely_closed(path) {
    return;
  }
  cleanup_socket_path(path, expected_identity);
}

fn cleanup_link_after_close(path: &Path, expected: &SocketIdentity) {
  if eukhe_platform::transport::ENDPOINTS_ARE_FILES {
    return;
  }
  let endpoint = eukhe_platform::transport::endpoint_behind(path);
  if eukhe_platform::endpoints::listening_abstract(&endpoint).is_some() {
    return;
  }
  let Ok(_cleanup_lock) = eukhe_platform::LockDir::acquire(path, LOCK_STALE_AFTER) else {
    return;
  };
  if socket_identity(path).as_ref() == Some(expected) {
    let _ = eukhe_core::providers::local_transport::endpoint::remove_link(path);
  }
}

pub const BIND_CAPTURE_GAP_ENV: &str = "EUKHE_DAEMON_BIND_CAPTURE_GAP_MS";

pub async fn bind_capture_gap() {
  #[cfg(debug_assertions)]
  if let Ok(raw) = std::env::var(BIND_CAPTURE_GAP_ENV) {
    if let Ok(ms @ 1..=2_000) = raw.parse::<u64>() {
      tokio::time::sleep(Duration::from_millis(ms)).await;
    }
  }
}

fn worker_endpoints(
  dir: &Path,
  prefix: &str,
  entries: impl Iterator<Item = io::Result<std::fs::DirEntry>>,
  mut report: impl FnMut(io::Error),
) -> BTreeSet<PathBuf> {
  let mut endpoints = BTreeSet::new();
  for entry in entries {
    let entry = match entry {
      Ok(entry) => entry,
      Err(error) => {
        report(error);
        continue;
      }
    };
    let Ok(name) = entry.file_name().into_string() else {
      continue;
    };
    let socket_name = name.strip_suffix(".lock").unwrap_or(&name);
    if socket_name.starts_with(prefix)
      && Path::new(socket_name)
        .extension()
        .is_some_and(|ext| ext == "sock")
    {
      endpoints.insert(dir.join(socket_name));
    }
  }
  endpoints
}

#[cfg(test)]
pub(crate) async fn reap_stale_worker_sockets(supervisor_socket: &Path) -> usize {
  reap_stale_worker_sockets_with_report(supervisor_socket, |error| {
    tracing::warn!(%error, socket = %supervisor_socket.display(), "boot reap: failed to read worker socket directory");
  })
  .await
}

pub(crate) async fn reap_stale_worker_sockets_with_report(
  supervisor_socket: &Path,
  mut report: impl FnMut(io::Error),
) -> usize {
  use std::os::unix::fs::FileTypeExt;
  let dir = match supervisor_socket.parent() {
    Some(parent) if !parent.as_os_str().is_empty() => parent,
    _ => Path::new("."),
  };
  let prefix = crate::platform::worker_socket_prefix(supervisor_socket);
  let entries = match std::fs::read_dir(dir) {
    Ok(entries) => entries,
    Err(error) => {
      report(error);
      return 0;
    }
  };
  let endpoints = worker_endpoints(dir, &prefix, entries, report);
  let mut removed = 0;
  for endpoint in endpoints {
    let Ok(_cleanup_lock) = eukhe_platform::LockDir::acquire(&endpoint, LOCK_STALE_AFTER) else {
      continue;
    };
    let is_link = eukhe_platform::endpoints::is_endpoint_link(&endpoint);
    let reapable = is_link
      || std::fs::symlink_metadata(&endpoint)
        .is_ok_and(|metadata| metadata.file_type().is_socket());
    let Some(probed) = socket_identity(&endpoint).filter(|_| reapable) else {
      continue;
    };
    if !can_connect(&endpoint, Duration::from_millis(250)).await
      && socket_identity(&endpoint) == Some(probed)
      && if is_link {
        eukhe_core::providers::local_transport::endpoint::remove_link(&endpoint).is_ok()
      } else {
        std::fs::remove_file(&endpoint).is_ok()
      }
    {
      removed += 1;
    }
  }
  removed
}

#[cfg(test)]
pub(crate) fn bind_dead_socket(path: &Path) -> socket2::Socket {
  let socket = socket2::Socket::new(socket2::Domain::UNIX, socket2::Type::STREAM, None)
    .expect("dead socket fixture: create");
  let address = socket2::SockAddr::unix(path).expect("dead socket fixture: address");
  socket.bind(&address).expect("dead socket fixture: bind");
  socket
}

#[test]
fn worker_scan_reports_errors_and_keeps_later_endpoints() -> io::Result<()> {
  let dir = tempfile::tempdir()?;
  let endpoint = dir.path().join("worker-one.sock");
  std::fs::write(&endpoint, [])?;
  std::fs::create_dir(dir.path().join("worker-one.sock.lock"))?;
  let failure = io::ErrorKind::PermissionDenied;
  let entries = std::iter::once(Err(failure.into())).chain(std::fs::read_dir(dir.path())?);
  let mut errors = Vec::new();
  let endpoints = worker_endpoints(dir.path(), "worker-", entries, |error| {
    errors.push(error.kind());
  });
  assert_eq!(errors, [failure]);
  assert_eq!(endpoints, BTreeSet::from([endpoint]));
  Ok(())
}

#[tokio::test]
async fn worker_scan_reports_unreadable_directory_before_returning_zero() -> io::Result<()> {
  let dir = tempfile::tempdir()?;
  let socket = dir.path().join("missing/daemon.sock");
  let mut errors = Vec::new();
  let removed =
    reap_stale_worker_sockets_with_report(&socket, |error| errors.push(error.kind())).await;
  assert_eq!(removed, 0);
  assert_eq!(errors, [io::ErrorKind::NotFound]);
  Ok(())
}

#[cfg(test)]
mod tests;
