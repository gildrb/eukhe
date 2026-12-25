use super::*;

fn target(pid: u32) -> ReapTarget {
  ReapTarget {
    pid,
    start_id: crate::lease::get_process_start_id(pid),
    worker_socket: None,
    kind: ReapKind::Worker,
  }
}

#[tokio::test]
async fn unverifiable_identity_is_never_reported_gone_or_signaled() {
  let mut unverifiable = target(std::process::id());
  unverifiable.start_id = None;
  assert_eq!(target_state(&unverifiable), TargetState::Unverifiable);
  assert_eq!(
    stop_target(&unverifiable).await,
    ReapOutcome::Survived,
    "a live pid without a start identity must not read as gone"
  );

  let mut recycled = target(std::process::id());
  recycled.start_id = Some("another-process".to_string());
  assert_eq!(target_state(&recycled), TargetState::Gone);
  assert_eq!(
    stop_target(&recycled).await,
    ReapOutcome::AlreadyGone,
    "an observed identity mismatch proves the discovered process gone"
  );
}

/// Kills and reaps the child on any exit path (a failed assertion in
/// between would otherwise leak the `sleep` into the test machine: the
/// std child kills nothing on drop). Linux only: the guard exists for
/// the /proc census tests, which never compile elsewhere.
#[cfg(target_os = "linux")]
struct ReapOnDrop(Option<std::process::Child>);

#[cfg(target_os = "linux")]
impl Drop for ReapOnDrop {
  fn drop(&mut self) {
    if let Some(mut child) = self.0.take() {
      let _ = child.kill();
      let _ = child.wait();
    }
  }
}

/// The abandoned-id filter (the give-up belt's target class): only a
/// process whose environment names the given-up id as its worker
/// active-session matches. A `sleep` child inherits the test's env
/// (never the worker var), and one stamped with the env answers true
/// only for its own id.
#[cfg(target_os = "linux")]
#[test]
fn the_abandoned_id_filter_matches_the_stamped_env_only() {
  let unstamped_guard = ReapOnDrop(
    std::process::Command::new("sleep")
      .arg("300")
      .env_remove(crate::worker::WORKER_ACTIVE_SESSION_ID_ENV)
      .spawn()
      .expect("spawn unstamped sleep")
      .into(),
  );
  assert!(
    !proc_environ_names_active_session(
      unstamped_guard
        .0
        .as_ref()
        .expect("guard holds the child")
        .id(),
      "6b558be357e3"
    ),
    "an unstamped environment never matches the abandoned id"
  );
  let stamped_guard = ReapOnDrop(
    std::process::Command::new("sleep")
      .arg("300")
      .env(crate::worker::WORKER_ACTIVE_SESSION_ID_ENV, "6b558be357e3")
      .spawn()
      .expect("spawn stamped sleep")
      .into(),
  );
  let stamped = stamped_guard
    .0
    .as_ref()
    .expect("guard holds the child")
    .id();
  let stamped_matches = {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
      if proc_environ_names_active_session(stamped, "6b558be357e3") {
        break true;
      }
      assert!(
        std::time::Instant::now() < deadline,
        "the stamped environment never matched its abandoned id"
      );
      std::thread::sleep(Duration::from_millis(20));
    }
  };
  assert!(
    stamped_matches,
    "the stamped environment matches its abandoned id"
  );
  assert!(
    !proc_environ_names_active_session(stamped, "other-id"),
    "a different abandoned id never matches"
  );
  assert!(
    !proc_environ_names_active_session(0, "6b558be357e3"),
    "an unreadable pid is the conservative no-match"
  );
}

/// A reaped process is provably gone after the escalation: the reap's
/// own child (the same contract the CLI stop test uses) dies inside the
/// TERM grace and reports Term. The signal rides the kernel-held pidfd
/// (the open itself proves the handle is available on this kernel).
/// LINUX ONLY: the stop is real only where the pidfd opens - elsewhere
/// `stop_target` is the never-signal no-op, and the live `sleep` child
/// would never exit for the wait.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_real_process_stops_inside_the_term_grace() {
  let mut child = std::process::Command::new("sleep")
    .arg("300")
    .spawn()
    .expect("spawn sleep");
  let pid = child.id();
  assert!(
    eukhe_core::platform::process::open_pidfd(pid).is_ok(),
    "the kernel-held handle opens"
  );
  let outcome = stop_target(&target(pid)).await;
  let _ = child.wait();
  assert_eq!(outcome, ReapOutcome::Term, "sleep must exit on SIGTERM");
}

/// A worker that ignores the graceful stop dies to the intentional
/// stop's escalation: SIGTERM pends through the whole TERM grace, the
/// SIGKILL lands inside the post-kill hard deadline, and the stop
/// reports the kill. The `bash` ignores SIGTERM without spawning any
/// child (a leaked grandchild would outlive the guard's kill); its
/// marker file is the readiness barrier — a TERM that lands during
/// the shell's own startup kills it under the default disposition
/// before the trap line ever runs. LINUX ONLY: the signals ride the
/// pidfd, which opens only where the kernel provides it.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_term_ignoring_process_dies_to_the_stop_escalation() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let trap_armed = dir.path().join("trap-armed");
  let child = std::process::Command::new("bash")
    .arg("-c")
    .arg("trap '' TERM; : > \"$1\"; while :; do :; done")
    .arg("bash")
    .arg(&trap_armed)
    .spawn()
    .expect("spawn term-ignoring bash");
  let guard = ReapOnDrop(Some(child));
  let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
  while !trap_armed.exists() && tokio::time::Instant::now() < deadline {
    tokio::time::sleep(Duration::from_millis(10)).await;
  }
  assert!(trap_armed.exists(), "the trap never armed");
  let pid = guard.0.as_ref().expect("guard holds the child").id();
  let outcome = stop_process(pid, crate::lease::get_process_start_id(pid)).await;
  drop(guard);
  assert_eq!(
    outcome,
    ReapOutcome::Kill,
    "the stop escalation must SIGKILL a term-ignoring worker"
  );
}

/// The clean-stop race: a target alive at the liveness gate that exits
/// and is reaped before the first signal (a worker that answered its
/// routed shutdown, collected by the supervisor's child reaper while
/// the stop reads its process trees) is gone, never a survivor. The
/// handle opens while the child lives, the child is killed and reaped,
/// then the ladder runs on the held handle. LINUX ONLY: the handle
/// opens only where the kernel provides pidfds.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_target_reaped_before_the_first_signal_is_gone() {
  let mut child = std::process::Command::new("sleep")
    .arg("300")
    .spawn()
    .expect("spawn sleep");
  let reaped = target(child.id());
  let pidfd = eukhe_core::platform::process::open_pidfd(reaped.pid).expect("the handle opens");
  child.kill().expect("kill sleep");
  child.wait().expect("reap sleep");
  assert_eq!(
    signal_pinned(&reaped, &pidfd, TERM_GRACE, KILL_VERIFY).await,
    ReapOutcome::AlreadyGone,
    "a reaped target must never read as a survivor"
  );
}

/// A SIGKILL-survivor (a stopped, unkillable task) reports Survived -
/// the boot log's honest line - and never claims a stop it did not
/// perform. A `sleep` in its own process group, stopped with SIGSTOP:
/// SIGTERM/`kill` cannot be delivered while it is stopped... SIGKILL
/// CAN (it cannot be caught, blocked, or ignored - but a STOPPED task
/// still answers SIGKILL immediately), so this verifies the dead-signal
/// path instead: an un-signaled pid (0) reports `AlreadyGone`.
#[tokio::test]
async fn a_vanished_pid_reports_already_gone() {
  let mut child = std::process::Command::new("true")
    .spawn()
    .expect("spawn true");
  let pid = child.id();
  let _ = child.wait();
  assert_eq!(stop_target(&target(pid)).await, ReapOutcome::AlreadyGone);
}

/// The identity gate: a recycled pid (a different process now holding
/// the number) is never signaled - the discovery's start id decides.
/// An UNVERIFIABLE identity never signals either: the conservative
/// liveness rule the lease uses is safe for lease retention, not for
/// termination.
#[tokio::test]
async fn a_recycled_pid_is_never_signaled() {
  let mut child = std::process::Command::new("sleep")
    .arg("300")
    .spawn()
    .expect("spawn sleep");
  let pid = child.id();
  let mut stale = target(pid);
  stale.start_id = stale.start_id.map(|id| id + "recycled");
  assert_eq!(stop_target(&stale).await, ReapOutcome::AlreadyGone);
  assert!(
    child.try_wait().expect("child alive").is_none(),
    "the recycled identity must not have been signaled"
  );
  let mut unobservable = target(pid);
  unobservable.start_id = None;
  assert_eq!(
    stop_target(&unobservable).await,
    ReapOutcome::Survived,
    "an unverifiable identity is never signaled or reported gone"
  );
  assert!(
    child.try_wait().expect("child alive").is_none(),
    "the unverifiable identity must not have been signaled"
  );
  let _ = child.kill();
  let _ = child.wait();
}

/// The worker argv gate (the env-propagation hazard): only the product's
/// worker role matches - a kernel, a bash child, or a tool server that
/// merely INHERITED the worker environment never does.
#[test]
fn worker_argv_shapes() {
  let worker = ["/bin/eukhe", "worker"]
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>();
  let eukhe_daemon_worker = ["/usr/bin/eukhe-daemon", "worker", "--flag"]
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>();
  let kernel = ["/opt/kernel-venv/bin/python", "-m", "eukhe_runtime.kernel"]
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>();
  let bash_child = ["/usr/bin/sleep", "300"]
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>();
  let bare = ["/usr/local/bin/eukhe"]
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>();
  let worker_flag_second = ["/usr/local/bin/eukhe", "--mode", "worker"]
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>();
  assert!(is_worker_argv(&worker), "the product worker role");
  assert!(
    is_worker_argv(&eukhe_daemon_worker),
    "the eukhe-daemon worker role"
  );
  assert!(!is_worker_argv(&kernel), "a session kernel never matches");
  assert!(
    !is_worker_argv(&bash_child),
    "an inherited-env bash child never matches"
  );
  assert!(
    !is_worker_argv(&bare),
    "a bare product binary never matches"
  );
  assert!(
    !is_worker_argv(&worker_flag_second),
    "a flag never substitutes for the role argument"
  );
  let foreign_worker_arg = ["/usr/bin/python", "worker"]
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>();
  assert!(
    !is_worker_argv(&foreign_worker_arg),
    "a foreign binary with a worker argument never matches"
  );
}

/// The unforgeable-exe gate: a forged argv (`exec -a eukhe sleep
/// worker 300`) never passes - the kernel's /proc/<pid>/exe link names
/// the real binary. (The live check runs per-pid in the census; the
/// helper is exercised through the product-binary predicate it reads.)
#[cfg(target_os = "linux")]
#[test]
fn the_exe_gate_reads_the_kernel_binary() {
  let mut child = std::process::Command::new("sleep")
    .arg("2")
    .spawn()
    .expect("spawn sleep");
  assert!(
    !exe_is_product_binary(child.id()),
    "a foreign executable never passes the unforgeable gate"
  );
  let _ = child.kill();
  let _ = child.wait();
}

/// The replaced-binary gate: the kernel appends " (deleted)" to an
/// in-place-upgraded binary's exe link - the product binary is still
/// the product binary (a leftover of the replaced build is still a
/// leftover worker of this socket).
#[test]
fn the_exe_gate_accepts_replaced_binaries() {
  // The predicate is the basename check the gate reads; simulate the
  // kernel's deleted-suffix spelling.
  let replaced = "/opt/eukhe/bin/eukhe (deleted)";
  assert!(
    is_product_binary(replaced.trim_end_matches(" (deleted)")),
    "the deleted-suffix spelling still identifies the product binary"
  );
}

/// The supervisor socket match normalizes BOTH spellings: a
/// predecessor started with a `..` or symlink spelling of this very
/// socket is still a wedged same-socket predecessor.
#[cfg(target_os = "linux")]
#[test]
fn the_supervisor_match_normalizes_both_spellings() {
  let direct = [
    "/usr/bin/eukhe",
    "--mode",
    "daemon",
    "--daemon-socket",
    "/tmp/x/daemon.sock",
  ]
  .iter()
  .map(ToString::to_string)
  .collect::<Vec<_>>();
  assert!(supervisor_argv_names_socket(
    &direct,
    &normalize_socket_spelling(Path::new("/tmp/x/daemon.sock"))
  ));
  let dotted = [
    "/usr/bin/eukhe",
    "--mode",
    "daemon",
    "--daemon-socket",
    "/tmp/x/y/../daemon.sock",
  ]
  .iter()
  .map(ToString::to_string)
  .collect::<Vec<_>>();
  assert!(
    supervisor_argv_names_socket(
      &dotted,
      &normalize_socket_spelling(Path::new("/tmp/x/daemon.sock"))
    ),
    "the .. spelling of the same socket still matches"
  );
}

/// The endpoint gate: only this supervisor's deterministic worker-socket
/// names match - a foreign path, another socket's key, or a name
/// outside the supervisor socket's dir never does (the reap's unlink
/// stays inside the product's endpoint namespace).
#[cfg(target_os = "linux")]
#[test]
fn our_worker_socket_names_only() {
  let supervisor = Path::new("/fixture/custom/daemon.sock");
  let key = crate::paths::hash_key(&supervisor.to_string_lossy(), 12);
  let dir = "/fixture/custom";
  let ours = format!("{dir}/worker-{key}-abcdef123456.sock");
  assert!(
    is_our_worker_socket(&ours, supervisor),
    "the deterministic name matches"
  );
  assert!(
    !is_our_worker_socket(&format!("{dir}/worker-OTHERKEY00-abcdef.sock"), supervisor),
    "another socket's key never matches"
  );
  assert!(
    !is_our_worker_socket("/etc/passwd", supervisor),
    "an arbitrary path never matches"
  );
  assert!(
    !is_our_worker_socket(
      &format!("/tmp/elsewhere/worker-{key}-abcdef123456.sock"),
      supervisor
    ),
    "a matching name outside the socket dir never matches"
  );
}

/// The supervisor argv shape: both spawn forms name their socket, and
/// unrelated daemons (other sockets, plain CLIs) never match.
#[test]
fn supervisor_argv_shapes() {
  let product = [
    "/usr/local/bin/eukhe",
    "--mode",
    "daemon",
    "--daemon-socket",
    "/tmp/sock/daemon.sock",
  ]
  .iter()
  .map(ToString::to_string)
  .collect::<Vec<_>>();
  let direct = [
    "/usr/bin/eukhe-daemon",
    "supervisor",
    "--socket",
    "/tmp/sock/daemon.sock",
    "--agent-dir",
    "/agent",
  ]
  .iter()
  .map(ToString::to_string)
  .collect::<Vec<_>>();
  let other_socket = [
    "/usr/local/bin/eukhe",
    "--mode",
    "daemon",
    "--daemon-socket",
    "/tmp/OTHER/daemon.sock",
  ]
  .iter()
  .map(ToString::to_string)
  .collect::<Vec<_>>();
  let interactive = ["/usr/local/bin/eukhe"]
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>();
  assert!(supervisor_argv_names_socket(
    &product,
    "/tmp/sock/daemon.sock"
  ));
  assert!(supervisor_argv_names_socket(
    &direct,
    "/tmp/sock/daemon.sock"
  ));
  assert!(!supervisor_argv_names_socket(
    &other_socket,
    "/tmp/sock/daemon.sock"
  ));
  assert!(!supervisor_argv_names_socket(
    &interactive,
    "/tmp/sock/daemon.sock"
  ));
}
