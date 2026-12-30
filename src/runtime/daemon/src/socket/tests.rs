use super::*;
use eukhe_platform::transport::bind_transport;

/// The socket file outlives the fd with nobody listening - exactly a
/// crashed worker's residue.
fn bind_stale_socket(path: &Path) {
  drop(bind_dead_socket(path));
}

/// The stale fixture refuses connects while another descriptor copy
/// of its socket lives (a concurrent test's fork before its exec): a
/// probe can never mistake the residue for a live listener.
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

/// Dropping the bound listener is the graceful close the exit
/// cleanups run before their unlink (the TS `server.close` step,
/// daemon-mode.ts:8011-8018): the bind releases (a fresh connect is
/// refused) while the socket FILE survives (the close never
/// unlinks), an in-flight accepted stream keeps serving across the
/// close, and the listener's own fd is closed while the in-flight
/// stream's fd stays open - no fd is leaked on the bound socket
/// across the exit sequence.
/// The fd-leak oracle reads `/proc/self/fd`, so it runs where that
/// exists (`target_os = "linux"`).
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
  // One accepted connection in flight: the client connected, the
  // listener accepted; the stream must survive the listener's close.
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
  // The in-flight stream still moves bytes across the close.
  client.write_all(b"ping").unwrap();
  let mut buffer = [0u8; 4];
  accepted.read_exact(&mut buffer).await.unwrap();
  assert_eq!(&buffer, b"ping");
  assert!(accepted.flush().await.is_ok());
}

/// The exit cleanup after the owner's listener closed spares a LIVE
/// successor even when the expected identity matches that
/// successor's file exactly - the poisoned capture a replacement
/// landing in the bind->capture window produces - and still unlinks
/// the dead file the matching identity describes (the still-ours
/// direction: a respawn does not wait out the stale-socket path).
/// Socket files on every platform: the cleanup's subject (an abstract
/// endpoint leaves none).
#[tokio::test]
async fn exit_cleanup_after_close_spares_a_live_successor_with_a_matching_identity() {
  let dir = tempfile::TempDir::new().unwrap();
  let socket = dir.path().join("daemon.sock");
  // The owner's own bind, closed exactly like the exit sequences
  // close it before their cleanup.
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

/// The still-ours direction of the close cleanup: the matching
/// identity now describes a dead file the probe passed as definitely
/// closed. Linux-only because `unix_listener_definitely_closed` only
/// rules `ECONNREFUSED` definitive there (a saturated BSD/macOS
/// backlog also refuses, so those platforms never reach this arm).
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

/// Off Linux the refused probe is ambiguous (a saturated backlog
/// also refuses), so the close cleanup preserves the dead still-ours
/// file; the next bind's stale-socket prepare clears it instead.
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

/// A full accept queue is not proof of a dead listener: the successor's
/// inode can exactly match a poisoned bind-time identity capture.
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
  // Never accept: hold each successful connection until the queue fills.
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

/// A socket file deeper than the 108-byte address limit (bound here
/// through its dir's `/proc/self/fd` path, as an earlier release bound
/// it) still unlinks once its listener closed.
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
  // The dangling link itself survives the refusal.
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
  // The live socket file survives untouched and still accepts.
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
  // The cleanup must not unlink while the rival holds the lock.
  assert!(
    tokio::time::timeout(Duration::from_millis(150), &mut pending)
      .await
      .is_err()
  );
  // The rival releases: the queued cleanup proceeds and frees the lock.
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
  // A rival's live lock skips the cleanup: the socket file survives.
  cleanup_socket_path(&socket, Some(identity.clone()));
  assert!(socket.exists());
  // Once the rival releases, the same cleanup removes the socket.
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
  // A lock whose holder crashed (mtime past LOCK_STALE_AFTER) is
  // reclaimed instead of waiting out the full retry budget.
  tokio::time::timeout(Duration::from_secs(2), prepare_socket_path(&socket))
    .await
    .unwrap()
    .unwrap();
  assert!(!socket.exists(), "stale socket file must be unlinked");
}

/// The supervisor-start sweep removes exactly this supervisor's dead
/// worker endpoints and orphaned lock dirs: a live worker (Linux: its
/// abstract endpoint's pid record), a dead endpoint whose lock a live
/// process holds, another supervisor's endpoint, and a non-socket
/// file keep their entries.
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
  let held_lock = eukhe_platform::LockDir::path_for(&held);
  std::fs::create_dir(&held_lock).unwrap();
  let orphan_lock =
    eukhe_platform::LockDir::path_for(&worker_socket_path(&supervisor, "gone00000000"));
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
  let live_entry = if eukhe_platform::transport::ENDPOINTS_ARE_FILES {
    live
  } else {
    eukhe_platform::transport::record_path(&live)
  };
  let mut expected = vec![live_entry, held, held_lock, foreign, not_a_socket];
  expected.sort();
  assert_eq!(remaining, expected);
}

/// A dir past every endpoint name limit (108 bytes with a socket name),
/// with the agent dir (whose run dir holds the short endpoints) a fresh
/// short dir. Nextest runs each test in its own process.
fn deep_dir() -> (tempfile::TempDir, tempfile::TempDir, std::path::PathBuf) {
  let root = tempfile::TempDir::new().unwrap();
  let deep = root.path().join("d".repeat(60)).join("e".repeat(60));
  let agent = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
  std::env::set_var(eukhe_platform::dirs::ENV_AGENT_DIR, agent.path());
  (root, agent, deep)
}

/// A socket path past the endpoint name limit binds at a short endpoint
/// in the run dir it links to and takes connections through the link;
/// a live owner keeps it, and once the owner is gone the link goes (at
/// the owner's exit cleanup on Linux, at the next prepare everywhere)
/// and the path binds again.
#[tokio::test]
async fn a_socket_past_the_name_limit_binds_through_a_link() {
  let (_root, agent, deep) = deep_dir();
  let socket = deep.join("daemon.sock");
  assert!(!eukhe_platform::transport::is_addressable(&socket));
  prepare_socket_path(&socket).await.unwrap();
  let owner = eukhe_core::providers::local_transport::endpoint::bind_endpoint(&socket)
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
  assert!(eukhe_platform::endpoints::endpoint_exists(&socket));
  assert_eq!(
    eukhe_platform::endpoints::endpoints_in(&deep),
    vec![socket.clone()]
  );
  let in_use = prepare_socket_path(&socket).await.unwrap_err();
  assert!(in_use.to_string().contains("already in use"), "{in_use:#}");

  drop(owner);
  cleanup_socket_path_after_close(&socket, identity);
  assert_eq!(
    std::fs::symlink_metadata(&socket).is_ok(),
    eukhe_platform::transport::ENDPOINTS_ARE_FILES,
    "the exit cleanup removes the link where the endpoint's close is definite"
  );
  prepare_socket_path(&socket).await.unwrap();
  assert!(std::fs::symlink_metadata(&socket).is_err());
  let _successor = eukhe_core::providers::local_transport::endpoint::bind_endpoint(&socket)
    .await
    .unwrap();
  assert!(can_connect(&socket, Duration::from_secs(5)).await);
}

/// The start sweep reaps a dead worker's link (a worker socket past the
/// name limit) and keeps a live one's.
#[tokio::test]
async fn the_start_sweep_reaps_a_dead_workers_link() {
  let (_root, _agent, deep) = deep_dir();
  let supervisor = deep.join("daemon.sock");
  crate::platform::prepare_socket_dir(&deep).unwrap();
  let dead = worker_socket_path(&supervisor, "dead00000000");
  let live = worker_socket_path(&supervisor, "live00000000");
  drop(
    eukhe_core::providers::local_transport::endpoint::bind_endpoint(&dead)
      .await
      .unwrap(),
  );
  let _live = eukhe_core::providers::local_transport::endpoint::bind_endpoint(&live)
    .await
    .unwrap();

  assert_eq!(reap_stale_worker_sockets(&supervisor).await, 1);
  assert!(std::fs::symlink_metadata(&dead).is_err());
  assert!(can_connect(&live, Duration::from_secs(5)).await);
}
