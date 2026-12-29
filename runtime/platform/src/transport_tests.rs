use super::*;

/// These tests bind but never accept through the listener: its peer
/// rule never runs.
fn never_accepts(_: u32, _: u32) -> PeerVerdict {
  PeerVerdict::Drop
}

/// The rule of these tests: same uid only.
fn same_uid(peer: u32, own: u32) -> PeerVerdict {
  if peer == own {
    PeerVerdict::Accept
  } else {
    PeerVerdict::Drop
  }
}

/// The server rule of these tests (the compiled core's, which
/// eukhe-platform does not link): this uid, a record, the recorded pid.
fn recorded_own(peer: u32, own: u32, pid: u32, recorded: u32) -> ServerVerdict {
  if peer != own {
    ServerVerdict::OtherUid
  } else if recorded == 0 {
    ServerVerdict::NoRecord
  } else if pid == recorded {
    ServerVerdict::Served
  } else {
    ServerVerdict::OtherPid
  }
}

fn never_served(_: u32, _: u32, _: u32, _: u32) -> ServerVerdict {
  ServerVerdict::OtherUid
}

/// This user's own listeners.
const OWN: PeerRules = PeerRules {
  peer: same_uid,
  server: recorded_own,
};

/// No listener.
const NONE: PeerRules = PeerRules {
  peer: never_accepts,
  server: never_served,
};

/// A directory whose full path length is exactly `target` bytes.
///
/// The ambient `TMPDIR` can already be deep (this very harness keeps long
/// temp paths), so the base falls back to `/tmp` when needed to stay short.
fn dir_of_exact_len(tag: &str, target: usize) -> PathBuf {
  let tag = format!("pa-transport-sun-path-{tag}-{}", std::process::id());
  let base = std::env::temp_dir().join(&tag);
  let base = if base.as_os_str().len() + 21 <= target {
    base
  } else {
    Path::new("/tmp").join(&tag)
  };
  let mut dir = base;
  while dir.as_os_str().len() + 22 < target {
    dir = dir.join("d".repeat(20));
  }
  // Pad one final component: appending adds a separator plus the name.
  let pad = target
    .checked_sub(dir.as_os_str().len() + 1)
    .expect("base must leave room for a file name");
  dir = dir.join("d".repeat(pad));
  assert_eq!(dir.as_os_str().len(), target);
  std::fs::create_dir_all(&dir).expect("create deep dir");
  dir
}

/// On Linux an endpoint is an abstract socket: no file appears at its
/// path, both connects reach it, and a second bind of the name fails.
/// Elsewhere it is a socket file.
#[tokio::test]
async fn an_endpoint_binds_by_its_path_and_both_connects_reach_it() {
  use tokio::io::{AsyncReadExt, AsyncWriteExt};
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("daemon.sock");
  let listener = bind_transport(&socket, same_uid).await.expect("bind");
  assert_eq!(
    super::super::endpoints::is_socket_file(&socket),
    ENDPOINTS_ARE_FILES
  );
  assert!(bind_transport(&socket, never_accepts).await.is_err());
  let client = connect_transport(&socket, OWN).await.expect("connect");
  let server = listener.accept().await.expect("accept");
  let (_reader, mut writer) = server.split();
  writer.write_all(b"ping").await.expect("write");
  let (mut reader, _writer) = client.split();
  let mut buf = [0u8; 4];
  reader.read_exact(&mut buf).await.expect("read");
  assert_eq!(&buf, b"ping");
  let blocking = connect_blocking(&socket, OWN);
  assert!(blocking.is_ok(), "{blocking:?}");
  let _ = std::fs::remove_file(&socket);
}

/// A client refuses a listener whose uid the rule drops, before a frame.
#[tokio::test]
async fn a_client_refuses_a_listener_the_rule_drops() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("daemon.sock");
  let _listener = bind_tokio(&socket).expect("bind");
  let error = connect_transport(&socket, NONE)
    .await
    .err()
    .expect("refused");
  assert!(error.to_string().contains("not by this user"), "{error}");
  let error = connect_blocking(&socket, NONE).expect_err("refused");
  assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
  let _ = std::fs::remove_file(&socket);
}

/// A socket file another program (or an earlier release) bound is
/// reached when no abstract socket of that name listens.
#[tokio::test]
async fn a_socket_file_is_reached_when_no_abstract_socket_listens() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("legacy.sock");
  let _listener = tokio::net::UnixListener::bind(&socket).expect("bind a file");
  assert!(connect_transport(&socket, OWN).await.is_ok());
  assert!(connect_blocking(&socket, OWN).is_ok());
}

/// An abstract endpoint's listener records its pid once bound and
/// takes the record away when it closes; a client accepts it only as
/// the recorded process: a listener with no record, or another pid on
/// record (a squatter of this uid), is refused, the error naming why.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn an_abstract_listener_is_accepted_only_as_the_recorded_process() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("daemon.sock");
  let record = record_path(&socket);
  assert_eq!(record, dir.path().join("daemon.sock.pid"));
  let listener = bind_transport(&socket, same_uid).await.expect("bind");
  assert_eq!(read_record(&record), std::process::id());
  assert!(connect_transport(&socket, OWN).await.is_ok());
  drop(listener);
  assert!(!record.exists());

  // A squatter: the name bound without a record.
  let _squatter =
    tokio::net::UnixListener::bind(abstract_address(&socket).expect("name")).expect("bind");
  let error = connect_transport(&socket, OWN)
    .await
    .err()
    .expect("refused");
  assert!(
    error.to_string().contains("no Eukhe process is recorded"),
    "{error}"
  );
  let error = connect_blocking(&socket, OWN).expect_err("refused");
  assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
  // Another pid on record.
  std::fs::write(&record, format!("{}\n", std::process::id() + 1)).expect("record");
  let error = connect_transport(&socket, OWN)
    .await
    .err()
    .expect("refused");
  assert!(
    error
      .to_string()
      .contains("not by the Eukhe process recorded"),
    "{error}"
  );
  // The squatter's own pid on record: it is this process.
  std::fs::write(&record, format!("{}\n", std::process::id())).expect("record");
  assert!(connect_transport(&socket, OWN).await.is_ok());
}

/// A client waits for a listener that bound but has not recorded its
/// pid yet.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_client_waits_for_the_record_of_a_listener_that_just_bound() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("daemon.sock");
  let _listener =
    tokio::net::UnixListener::bind(abstract_address(&socket).expect("name")).expect("bind");
  let late = socket.clone();
  let recorder = tokio::spawn(async move {
    tokio::time::sleep(Duration::from_millis(100)).await;
    write_record(&late).expect("record");
  });
  assert!(connect_transport(&socket, OWN).await.is_ok());
  recorder.await.expect("recorder");
}

/// The `/proc/self/fd` re-anchor of a deep socket file exists on Linux
/// only.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_deep_socket_file_is_reached_through_its_dir() {
  let dir = dir_of_exact_len("deep", 120);
  let socket = dir.join("daemon.sock");
  let _ = std::fs::remove_file(&socket);
  assert!(socket.as_os_str().len() > MAX_SUN_PATH);
  let address = UnixSocketAddress::new(&socket).expect("re-anchor");
  let _listener = tokio::net::UnixListener::bind(address.effective()).expect("bind");
  assert!(super::super::endpoints::is_socket_file(&socket));
  assert!(connect_transport(&socket, OWN).await.is_ok());
  let _ = std::fs::remove_dir_all(&dir);
}

/// A path past the name limit errors clearly.
#[tokio::test]
async fn an_endpoint_path_past_the_limit_errors_clearly() {
  let dir = dir_of_exact_len("toolong", 120);
  let socket = dir.join("n".repeat(120));
  let error = bind_transport(&socket, never_accepts)
    .await
    .err()
    .expect("no address names it");
  assert!(error.to_string().contains("exceeds"), "{error}");
  let _ = std::fs::remove_dir_all(&dir);
}
