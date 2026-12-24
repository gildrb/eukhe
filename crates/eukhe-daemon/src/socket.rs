use std::path::Path;
use std::time::Duration;

use anyhow::anyhow;
use anyhow::{Context as _, Result};

pub use crate::platform::{socket_identity, worker_socket_path, SocketIdentity};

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

const LOCK_STALE_AFTER: Duration = Duration::from_secs(5);
const LOCK_RETRY_INTERVAL: Duration = Duration::from_millis(25);
const LOCK_RETRIES: u32 = 600;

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

/// # Errors
pub async fn prepare_socket_path(path: &Path) -> Result<()> {
  if let Some(parent) = path.parent() {
    crate::platform::prepare_socket_dir(parent)?;
  }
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

pub const BIND_CAPTURE_GAP_ENV: &str = "EUKHE_DAEMON_BIND_CAPTURE_GAP_MS";

pub async fn bind_capture_gap() {
  #[cfg(debug_assertions)]
  if let Ok(raw) = std::env::var(BIND_CAPTURE_GAP_ENV) {
    if let Ok(ms @ 1..=2_000) = raw.parse::<u64>() {
      tokio::time::sleep(Duration::from_millis(ms)).await;
    }
  }
}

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

#[cfg(test)]
pub(crate) fn bind_dead_socket(path: &Path) -> socket2::Socket {
  let socket = socket2::Socket::new(socket2::Domain::UNIX, socket2::Type::STREAM, None)
    .expect("dead socket fixture: create");
  let address = socket2::SockAddr::unix(path).expect("dead socket fixture: address");
  socket.bind(&address).expect("dead socket fixture: bind");
  socket
}

#[cfg(test)]
mod tests {
  use super::*;
  use eukhe_types::platform::transport::bind_transport;

  fn bind_stale_socket(path: &Path) {
    drop(bind_dead_socket(path));
  }

  #[tokio::test]
  async fn the_stale_fixture_refuses_connects_while_a_descriptor_copy_lives() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("daemon.sock");
    let forked_copy = bind_dead_socket(&socket).try_clone().unwrap();
    assert!(!can_connect(&socket, Duration::from_millis(250)).await);
    drop(forked_copy);
  }

  #[tokio::test]
  async fn missing_path_prepares_as_a_no_op() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("daemon.sock");
    prepare_socket_path(&socket).await.unwrap();
    assert!(!socket.exists());
  }

  #[cfg(target_os = "linux")]
  #[tokio::test]
  async fn dropping_the_listener_is_the_graceful_exit_close() {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn fd_exists(fd: std::os::fd::RawFd) -> bool {
      std::fs::read_link(format!("/proc/self/fd/{fd}")).is_ok()
    }

    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("daemon.sock");
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    let mut client = std::os::unix::net::UnixStream::connect(&socket).unwrap();
    let mut accepted = listener.accept().await.unwrap().0;
    let listener_fd = listener.as_raw_fd();
    let accepted_fd = accepted.as_raw_fd();
    assert!(fd_exists(listener_fd));
    let listener_target = std::fs::read_link(format!("/proc/self/fd/{listener_fd}"))
      .expect("the bound listener's fd target before the drop");
    drop(listener);
    let leaked_at_fd = std::fs::read_link(format!("/proc/self/fd/{listener_fd}"));
    assert!(
            !matches!(&leaked_at_fd, Ok(target) if *target == listener_target),
            "the listener's socket object is no longer referenced at the dropped fd: no fd leaked on the bound socket"
        );
    assert!(
      fd_exists(accepted_fd),
      "the in-flight accepted stream's fd survives the close"
    );
    assert!(socket.exists(), "the close never unlinks the file");
    assert!(
      !can_connect(&socket, Duration::from_millis(250)).await,
      "the bind released at the drop"
    );
    client.write_all(b"ping").unwrap();
    let mut buffer = [0u8; 4];
    accepted.read_exact(&mut buffer).await.unwrap();
    assert_eq!(&buffer, b"ping");
    assert!(accepted.flush().await.is_ok());
  }

  #[tokio::test]
  async fn exit_cleanup_after_close_spares_a_live_successor_with_a_matching_identity() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("daemon.sock");
    let owner = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    drop(owner);
    let aside = dir.path().join("owner.sock");
    std::fs::rename(&socket, &aside).unwrap();
    let successor = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let poisoned = socket_identity(&socket).unwrap();
    cleanup_socket_path_after_close(&socket, Some(poisoned.clone()));
    assert!(
      socket.exists(),
      "a live successor is never unlinked, even with a matching identity"
    );
    assert!(can_connect(&socket, Duration::from_millis(250)).await);
    drop(successor);
    std::fs::remove_file(&aside).unwrap();
  }

  #[cfg(target_os = "linux")]
  #[tokio::test]
  async fn exit_cleanup_after_close_unlinks_the_dead_still_ours_file() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("daemon.sock");
    let owner = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let identity = socket_identity(&socket).unwrap();
    drop(owner);
    cleanup_socket_path_after_close(&socket, Some(identity));
    assert!(!socket.exists(), "the dead still-ours file is unlinked");
  }

  #[cfg(not(target_os = "linux"))]
  #[tokio::test]
  async fn exit_cleanup_off_linux_preserves_the_dead_file_until_the_next_bind() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("daemon.sock");
    let owner = bind_transport(&socket, eukhe_bend::rules::fsmode::peer_verdict)
      .await
      .unwrap();
    let identity = socket_identity(&socket).unwrap();
    drop(owner);
    cleanup_socket_path_after_close(&socket, Some(identity));
    assert!(
      socket.exists(),
      "off Linux the close cleanup never claims a dead file from the probe alone"
    );
    prepare_socket_path(&socket).await.unwrap();
    assert!(
      !socket.exists(),
      "the next bind's stale-socket prepare clears the preserved dead file"
    );
  }

  #[cfg(target_os = "linux")]
  #[tokio::test]
  async fn exit_cleanup_preserves_a_backlogged_successor_with_a_matching_identity() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("daemon.sock");
    let owner = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    drop(owner);
    let aside = dir.path().join("owner.sock");
    std::fs::rename(&socket, &aside).unwrap();
    let successor = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    socket2::SockRef::from(&successor).listen(1).unwrap();
    let poisoned = socket_identity(&socket).unwrap();
    let mut queued = Vec::new();
    for _ in 0..4 {
      match tokio::time::timeout(
        Duration::from_millis(100),
        tokio::net::UnixStream::connect(&socket),
      )
      .await
      {
        Ok(Ok(stream)) => queued.push(stream),
        _ => break,
      }
    }
    assert!(!queued.is_empty());
    assert!(
      !can_connect(&socket, Duration::from_millis(100)).await,
      "the successor's queue must be saturated for this oracle"
    );
    cleanup_socket_path_after_close(&socket, Some(poisoned.clone()));
    assert!(
      socket.exists(),
      "a live backlogged successor must not be unlinked"
    );
    drop(successor);
    cleanup_socket_path_after_close(&socket, Some(poisoned));
    assert!(
      !socket.exists(),
      "the same inode unlinks after its listener closes"
    );
    drop(queued);
    std::fs::remove_file(&aside).unwrap();
  }

  #[cfg(target_os = "linux")]
  #[tokio::test]
  async fn exit_cleanup_unlinks_a_closed_listener_on_a_long_socket_path() {
    use std::os::fd::AsRawFd;
    let dir = tempfile::TempDir::new().unwrap();
    let deep = dir.path().join("a".repeat(80)).join("b".repeat(80));
    std::fs::create_dir_all(&deep).unwrap();
    let socket = deep.join("daemon.sock");
    let deep_fd = std::fs::File::open(&deep).unwrap();
    let owner = std::os::unix::net::UnixListener::bind(format!(
      "/proc/self/fd/{}/daemon.sock",
      deep_fd.as_raw_fd()
    ))
    .unwrap();
    let identity = socket_identity(&socket).unwrap();
    drop(owner);
    cleanup_socket_path_after_close(&socket, Some(identity));
    assert!(!socket.exists(), "deep stale path still unlinks");
  }

  #[tokio::test]
  async fn a_dangling_symlink_is_rejected_as_not_a_socket() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("daemon.sock");
    std::os::unix::fs::symlink(dir.path().join("missing.sock"), &socket).unwrap();
    let error = prepare_socket_path(&socket).await.unwrap_err();
    assert!(error.to_string().contains("not a socket"), "{error}");
    assert!(std::fs::symlink_metadata(&socket).is_ok());
  }

  #[tokio::test]
  async fn non_socket_file_at_the_path_is_refused_and_preserved() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("daemon.sock");
    std::fs::write(&socket, b"not a socket").unwrap();
    let error = prepare_socket_path(&socket).await.unwrap_err();
    assert!(error.to_string().contains("not a socket"), "{error}");
    assert!(socket.exists());
  }

  #[tokio::test]
  async fn live_listener_is_never_unlinked() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("daemon.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let error = prepare_socket_path(&socket).await.unwrap_err();
    assert!(error.to_string().contains("already in use"), "{error}");
    assert!(socket.exists());
    assert!(can_connect(&socket, Duration::from_millis(250)).await);
    drop(listener);
  }

  #[tokio::test]
  async fn stale_socket_file_is_removed_and_the_path_rebinds() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("daemon.sock");
    bind_stale_socket(&socket);
    assert!(socket.exists());
    prepare_socket_path(&socket).await.unwrap();
    assert!(!socket.exists(), "stale socket file must be unlinked");
    bind_transport(&socket, eukhe_bend::rules::fsmode::peer_verdict)
      .await
      .expect("bind after stale cleanup");
  }

  #[tokio::test]
  async fn unlink_refuses_a_live_listener_even_when_marked_stale() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("daemon.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let stale = socket_identity(&socket).unwrap();
    let error = unlink_stale_socket(&socket, stale).await.unwrap_err();
    assert!(error.to_string().contains("already in use"), "{error}");
    assert!(socket.exists());
    drop(listener);
  }

  #[tokio::test]
  async fn unlink_refuses_a_replaced_file_with_a_new_identity() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("daemon.sock");
    bind_stale_socket(&socket);
    let stale = socket_identity(&socket).unwrap();
    let aside = dir.path().join("probed.sock");
    std::fs::rename(&socket, &aside).unwrap();
    bind_stale_socket(&socket);
    assert_ne!(socket_identity(&socket).unwrap(), stale);
    let error = unlink_stale_socket(&socket, stale).await.unwrap_err();
    assert!(error.to_string().contains("changed ownership"), "{error}");
    assert!(socket.exists(), "the replacement socket file must survive");
    std::fs::remove_file(&aside).unwrap();
  }

  #[tokio::test]
  async fn unlink_is_a_no_op_when_the_file_is_already_gone() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("daemon.sock");
    unlink_stale_socket(&socket, SocketIdentity { dev: 0, ino: 0 })
      .await
      .unwrap();
  }

  #[tokio::test]
  async fn cleanup_waits_while_a_rival_startup_holds_the_lock() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("daemon.sock");
    bind_stale_socket(&socket);
    let rival_lock = dir.path().join("daemon.sock.lock");
    std::fs::create_dir(&rival_lock).unwrap();
    let socket_arg = socket.clone();
    let mut pending = tokio::spawn(async move { prepare_socket_path(&socket_arg).await });
    assert!(
      tokio::time::timeout(Duration::from_millis(150), &mut pending)
        .await
        .is_err()
    );
    std::fs::remove_dir(&rival_lock).unwrap();
    pending.await.unwrap().unwrap();
    assert!(!socket.exists(), "stale socket file must be unlinked");
    assert!(
      !rival_lock.exists(),
      "the cleanup lock must be released after use"
    );
  }

  #[test]
  fn cleanup_is_deferred_while_a_rival_holds_the_lock() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("daemon.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let identity = socket_identity(&socket).unwrap();
    let rival_lock = dir.path().join("daemon.sock.lock");
    std::fs::create_dir(&rival_lock).unwrap();
    cleanup_socket_path(&socket, Some(identity.clone()));
    assert!(socket.exists());
    std::fs::remove_dir(&rival_lock).unwrap();
    cleanup_socket_path(&socket, Some(identity));
    assert!(!socket.exists());
    drop(listener);
  }

  #[tokio::test]
  async fn a_stale_cleanup_lock_of_a_crashed_holder_is_reclaimed() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("daemon.sock");
    bind_stale_socket(&socket);
    let crashed_lock = dir.path().join("daemon.sock.lock");
    std::fs::create_dir(&crashed_lock).unwrap();
    let six_seconds_ago =
      filetime::FileTime::from_system_time(std::time::SystemTime::now() - LOCK_STALE_AFTER);
    filetime::set_file_mtime(&crashed_lock, six_seconds_ago).unwrap();
    tokio::time::timeout(Duration::from_secs(2), prepare_socket_path(&socket))
      .await
      .unwrap()
      .unwrap();
    assert!(!socket.exists(), "stale socket file must be unlinked");
  }

  #[tokio::test]
  async fn the_start_sweep_reaps_only_this_supervisors_dead_worker_endpoints() {
    let dir = tempfile::TempDir::new().unwrap();
    let supervisor = dir.path().join("d.sock");
    let dead = worker_socket_path(&supervisor, "dead00000000");
    bind_stale_socket(&dead);
    let live = worker_socket_path(&supervisor, "live00000000");
    let _live_listener = bind_transport(&live, eukhe_bend::rules::fsmode::peer_verdict)
      .await
      .unwrap();
    let held = worker_socket_path(&supervisor, "held00000000");
    bind_stale_socket(&held);
    let held_lock = eukhe_core::platform::LockDir::path_for(&held);
    std::fs::create_dir(&held_lock).unwrap();
    let orphan_lock =
      eukhe_core::platform::LockDir::path_for(&worker_socket_path(&supervisor, "gone00000000"));
    std::fs::create_dir(&orphan_lock).unwrap();
    let crashed =
      filetime::FileTime::from_system_time(std::time::SystemTime::now() - 2 * LOCK_STALE_AFTER);
    filetime::set_file_mtime(&orphan_lock, crashed).unwrap();
    let foreign = worker_socket_path(&dir.path().join("other.sock"), "dead00000000");
    bind_stale_socket(&foreign);
    let not_a_socket = worker_socket_path(&supervisor, "file00000000");
    std::fs::write(&not_a_socket, b"not a socket").unwrap();

    assert_eq!(reap_stale_worker_sockets(&supervisor).await, 1);

    let mut remaining: Vec<std::path::PathBuf> = std::fs::read_dir(dir.path())
      .unwrap()
      .map(|entry| entry.unwrap().path())
      .collect();
    remaining.sort();
    let live_entry = if eukhe_types::platform::transport::ENDPOINTS_ARE_FILES {
      live
    } else {
      eukhe_types::platform::transport::record_path(&live)
    };
    let mut expected = vec![live_entry, held, held_lock, foreign, not_a_socket];
    expected.sort();
    assert_eq!(remaining, expected);
  }

  fn deep_dir() -> (tempfile::TempDir, tempfile::TempDir, std::path::PathBuf) {
    let root = tempfile::TempDir::new().unwrap();
    let deep = root.path().join("d".repeat(60)).join("e".repeat(60));
    let agent = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
    std::env::set_var(eukhe_types::platform::dirs::ENV_AGENT_DIR, agent.path());
    (root, agent, deep)
  }

  #[tokio::test]
  async fn a_socket_past_the_name_limit_binds_through_a_link() {
    let (_root, agent, deep) = deep_dir();
    let socket = deep.join("daemon.sock");
    assert!(!eukhe_types::platform::transport::is_addressable(&socket));
    prepare_socket_path(&socket).await.unwrap();
    let owner = eukhe_core::platform::endpoint::bind_endpoint(&socket)
      .await
      .unwrap();
    let identity = socket_identity(&socket);
    assert_eq!(
      std::fs::read_link(&socket)
        .unwrap()
        .parent()
        .map(Path::to_path_buf),
      Some(agent.path().join("run").join("sock"))
    );
    assert!(can_connect(&socket, Duration::from_secs(5)).await);
    assert!(eukhe_types::platform::endpoints::endpoint_exists(&socket));
    assert_eq!(
      eukhe_types::platform::endpoints::endpoints_in(&deep),
      vec![socket.clone()]
    );
    let in_use = prepare_socket_path(&socket).await.unwrap_err();
    assert!(in_use.to_string().contains("already in use"), "{in_use:#}");

    drop(owner);
    cleanup_socket_path_after_close(&socket, identity);
    assert_eq!(
      std::fs::symlink_metadata(&socket).is_ok(),
      eukhe_types::platform::transport::ENDPOINTS_ARE_FILES,
      "the exit cleanup removes the link where the endpoint's close is definite"
    );
    prepare_socket_path(&socket).await.unwrap();
    assert!(std::fs::symlink_metadata(&socket).is_err());
    let _successor = eukhe_core::platform::endpoint::bind_endpoint(&socket)
      .await
      .unwrap();
    assert!(can_connect(&socket, Duration::from_secs(5)).await);
  }

  #[tokio::test]
  async fn the_start_sweep_reaps_a_dead_workers_link() {
    let (_root, _agent, deep) = deep_dir();
    let supervisor = deep.join("daemon.sock");
    crate::platform::prepare_socket_dir(&deep).unwrap();
    let dead = worker_socket_path(&supervisor, "dead00000000");
    let live = worker_socket_path(&supervisor, "live00000000");
    drop(
      eukhe_core::platform::endpoint::bind_endpoint(&dead)
        .await
        .unwrap(),
    );
    let _live = eukhe_core::platform::endpoint::bind_endpoint(&live)
      .await
      .unwrap();

    assert_eq!(reap_stale_worker_sockets(&supervisor).await, 1);
    assert!(std::fs::symlink_metadata(&dead).is_err());
    assert!(can_connect(&live, Duration::from_secs(5)).await);
  }
}
