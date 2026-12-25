use super::*;
use nix::sys::signal::{raise, Signal};
use std::os::unix::process::ExitStatusExt;

#[test]
fn shield_swallows_sigint_and_restore_returns_the_default_action() {
  const CHILD: &str = "EUKHE_TYPES_SIGINT_SHIELD_CHILD";
  if std::env::var_os(CHILD).is_none() {
    let output = std::process::Command::new(
                std::env::current_exe().expect("test binary"),
            )
            .args([
                "--exact",
                "platform::process::suspend_shield_tests::shield_swallows_sigint_and_restore_returns_the_default_action",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .expect("re-run the shield test in a child");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
      stdout.contains("shield held"),
      "the shield swallowed SIGINT twice before the restore:\n{stdout}{stderr}"
    );
    assert_eq!(
      output.status.signal(),
      Some(libc::SIGINT),
      "the restored default action terminates on SIGINT:\n{stdout}{stderr}"
    );
    return;
  }
  ignore_sigint_for_suspend().expect("shield");
  raise(Signal::SIGINT).expect("raise SIGINT under the shield");
  // A second suspend window re-arms the same handler.
  restore_default_sigint().expect("restore");
  ignore_sigint_for_suspend().expect("re-arm the shield");
  raise(Signal::SIGINT).expect("raise SIGINT under the re-armed shield");
  println!("shield held");
  restore_default_sigint().expect("restore");
  raise(Signal::SIGINT).expect("raise SIGINT after the restore");
  std::thread::sleep(std::time::Duration::from_secs(5));
  panic!("SIGINT did not terminate the process after the restore");
}

/// A SIGINT generated inside the window but still pending when the
/// window closes is swallowed: the restore delivers it under the
/// raised shield. Pinned with a SIGINT pending on the restoring
/// thread itself (raised while that thread blocks it); before the
/// fix the restore lowered the shield first, and the pending signal
/// ran the default action at the unblock -- the TUI that died right
/// after its external editor exited.
#[test]
fn a_sigint_pending_at_the_restore_is_swallowed() {
  const CHILD: &str = "EUKHE_TYPES_SIGINT_PENDING_CHILD";
  if std::env::var_os(CHILD).is_none() {
    let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
      .args([
        "--exact",
        "platform::process::suspend_shield_tests::a_sigint_pending_at_the_restore_is_swallowed",
        "--nocapture",
      ])
      .env(CHILD, "1")
      .output()
      .expect("re-run the pending-SIGINT test in a child");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
      output.status.success() && stdout.contains("pending SIGINT swallowed"),
      "the SIGINT pending at the restore must not terminate the process \
                 ({:?}):\n{stdout}{stderr}",
      output.status
    );
    return;
  }
  let mut sigint = nix::sys::signal::SigSet::empty();
  sigint.add(Signal::SIGINT);
  ignore_sigint_for_suspend().expect("shield");
  sigint.thread_block().expect("block SIGINT on this thread");
  raise(Signal::SIGINT).expect("raise SIGINT inside the window");
  restore_default_sigint().expect("restore");
  sigint
    .thread_unblock()
    .expect("unblock SIGINT on this thread");
  println!("pending SIGINT swallowed");
}
