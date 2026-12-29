use super::*;
use crate::daemon_discovery::DiscoveryScope;
use std::collections::HashSet;
use std::path::PathBuf;

#[test]
fn a_live_pid_alone_cannot_identify_a_tracked_worker() {
  let pid = std::process::id();
  let id = process_start_id(pid).expect("test process start id");
  assert!(start_id_matches(pid, Some(&id)));
  assert!(!start_id_matches(pid, None));
  assert!(!start_id_matches(pid, Some("another process")));
}

/// A state root inside a test-created fixture dir; the ambient
/// environment's real paths are never part of any sweep.
fn fixture_root(dir: &Path) -> DaemonStateRoot {
  let socket_dir = dir.join("agent").join("sockets");
  DaemonStateRoot {
    agent_dir: dir.join("agent"),
    default_socket_path: socket_dir.join("daemon.sock"),
    scope: DiscoveryScope::Default {
      socket_dir,
      legacy_socket_dir: dir.join("legacy-sockets"),
    },
  }
}

#[test]
fn residual_sweep_over_an_empty_fixture_root_reports_nothing() {
  // No product daemon is spawned here: the sweep over an empty listener
  // set completes after the quiet period and reports nothing.
  let tmp = tempfile::tempdir().expect("tempdir");
  let root = fixture_root(tmp.path());
  let mut stopped: Vec<(String, String)> = Vec::new();
  let mut failed: Vec<(String, String)> = Vec::new();
  terminate_verified_residuals(&root, &mut stopped, &mut failed, &HashSet::new());
  assert_eq!(
    stopped,
    [] as [(std::string::String, std::string::String); 0]
  );
  assert_eq!(
    failed,
    [] as [(std::string::String, std::string::String); 0]
  );
}

#[test]
fn residual_sweep_never_touches_a_never_touch_dir() {
  // The ambient mission daemon's workers listen under these dirs; a
  // sweep rooted on them must see no listeners and harm nothing.
  for dir in ["/tmp/mission-tmp/eukhe-1000", "/tmp/eukhe-1000"] {
    let root = DaemonStateRoot {
      agent_dir: PathBuf::from(dir),
      default_socket_path: PathBuf::from(dir).join("daemon.sock"),
      scope: DiscoveryScope::Default {
        socket_dir: PathBuf::from(dir),
        legacy_socket_dir: PathBuf::from(dir),
      },
    };
    let mut stopped: Vec<(String, String)> = Vec::new();
    let mut failed: Vec<(String, String)> = Vec::new();
    terminate_verified_residuals(&root, &mut stopped, &mut failed, &HashSet::new());
    assert!(
      stopped.is_empty(),
      "sweep rooted at {dir} must stop nothing"
    );
    assert!(failed.is_empty(), "sweep rooted at {dir} must fail nothing");
  }
}

fn spawn_term_ignoring_shell() -> std::process::Child {
  std::process::Command::new("sh")
    .arg("-c")
    .arg("trap : TERM; while :; do sleep 1; done")
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null())
    .spawn()
    .expect("spawn a TERM-ignoring shell")
}

#[test]
fn force_kill_daemon_confirms_the_death_of_a_killable_process() {
  let mut child = std::process::Command::new("sleep")
    .arg("60")
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null())
    .spawn()
    .expect("spawn a sleep child");
  assert!(
    force_kill_daemon(child.id()),
    "a TERM-killable process must die before SIGKILL"
  );
  let _ = child.wait();
}

#[test]
fn force_kill_daemon_escalates_to_sigkill_and_waits_for_the_death() {
  let mut child = spawn_term_ignoring_shell();
  // This child ignores the 1s SIGTERM grace, so the confirmed-death
  // verdict can only come from the post-SIGKILL verify loop.
  assert!(
    force_kill_daemon(child.id()),
    "the post-SIGKILL verify loop must confirm the death"
  );
  let _ = child.wait();
}

#[test]
fn force_kill_daemon_reports_an_already_dead_pid_as_dead() {
  let mut child = std::process::Command::new("true")
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null())
    .spawn()
    .expect("spawn a true child");
  let pid = child.id();
  let _ = child.wait();
  assert!(force_kill_daemon(pid));
}

#[test]
fn terminate_verified_listener_confirms_the_death_of_a_live_listener() {
  let mut child = std::process::Command::new("sleep")
    .arg("60")
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null())
    .spawn()
    .expect("spawn a sleep child");
  let pid = child.id();
  let reaper = std::thread::spawn(move || child.wait());
  let listener = DiscoveredDaemonProcess {
    pid,
    socket_path: PathBuf::from("/tmp/never-a-listener.sock"),
    uptime_seconds: None,
  };
  assert!(terminate_verified_listener(&listener));
  let _ = reaper.join();
}

#[test]
fn never_touch_socket_files_are_refused() {
  assert!(!remove_socket_file(Path::new(
    "/tmp/mission-daemon/daemon.sock"
  )));
  assert!(remove_socket_file(Path::new(
    "/tmp/discovery-no-such-socket.sock"
  )));
}
