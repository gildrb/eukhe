use super::*;

/// A supervisor that fails before it serves (a full disk at its first
/// write) fails the start at once with what it printed, not with the
/// startup timeout and its `shutdown --force` advice.
#[tokio::test]
async fn a_supervisor_that_exits_before_it_serves_fails_the_start_with_its_error() {
  let dir = tempfile::tempdir().unwrap();
  let socket = dir.path().join("daemon.sock");
  let mut command = Command::new("sh");
  command.args([
            "-c",
            "echo 'Error: write /agent/supervisor-config.tmp-7: No space left on device (os error 28)' >&2; exit 1",
        ]);
  let launcher = ProcessLauncher::new(command, &socket, "eukhe shutdown --force");
  let started = Instant::now();
  let error = launcher.ensure_background(Build::THIS).await.unwrap_err();
  assert_eq!(
            (
                error.to_string(),
                started.elapsed() < Duration::from_millis(DAEMON_STARTUP_TIMEOUT_MS)
            ),
            (
                format!(
                    "The Eukhe daemon exited before it served {} (exit status: 1): Error: write /agent/supervisor-config.tmp-7: No space left on device (os error 28)",
                    socket.display()
                ),
                true
            )
        );
}

/// A supervisor that exits while a listener accepts but never greets
/// fails with its own stderr at once, not after the startup timeout.
#[tokio::test]
async fn a_supervisor_that_exits_beside_a_silent_listener_fails_with_its_error() {
  let dir = tempfile::tempdir().unwrap();
  let socket = dir.path().join("daemon.sock");
  let listener = std::sync::Arc::new(std::sync::Mutex::new(None));
  let held = std::sync::Arc::clone(&listener);
  let mut command = Command::new("sh");
  command.args([
    "-c",
    "echo 'Error: the socket holder never greeted' >&2; exit 1",
  ]);
  let launcher = ProcessLauncher::new(command, &socket, "eukhe shutdown --force").with_spawn_check(
    move |socket| {
      let bound = eukhe_types::platform::transport::bind_tokio(socket)?;
      *held.lock().expect("listener slot") = Some(bound);
      Ok(())
    },
  );
  let started = Instant::now();
  let error = launcher.ensure_background(Build::THIS).await.unwrap_err();
  assert_eq!(
            (
                error.to_string(),
                started.elapsed() < Duration::from_secs(5)
            ),
            (
                format!(
                    "The Eukhe daemon exited before it served {} (exit status: 1): Error: the socket holder never greeted",
                    socket.display()
                ),
                true
            )
        );
}

/// A connect refusal by the peer rules is a foreign holder, not an
/// absent socket; a timeout is transient.
#[test]
fn probe_connect_failures_keep_foreign_absent_and_transient_distinct() {
  let denied = anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
    .context("Failed to connect to the Eukhe daemon.");
  assert!(matches!(
    classify_probe_failure(&denied),
    DaemonProbe::Foreign(_)
  ));
  for kind in [
    std::io::ErrorKind::NotFound,
    std::io::ErrorKind::ConnectionRefused,
  ] {
    let absent = anyhow::Error::new(std::io::Error::from(kind))
      .context("Failed to connect to the Eukhe daemon.");
    assert!(matches!(
      classify_probe_failure(&absent),
      DaemonProbe::Absent
    ));
  }
  let foreign = anyhow::Error::new(crate::daemon_client::ForeignDaemon {
    socket_path: PathBuf::from("/tmp/daemon.sock"),
    greeting: crate::daemon_client::ForeignGreeting::Protocol("other".to_string()),
  });
  assert!(matches!(
    classify_probe_failure(&foreign),
    DaemonProbe::Foreign(_)
  ));
  let timeout = anyhow!("Timed out after 15000ms waiting for the Eukhe daemon handshake.");
  assert!(matches!(
    classify_probe_failure(&timeout),
    DaemonProbe::Unresponsive(_)
  ));
}
