//! Regression coverage for the re-executed PTY helper path: the helper must
//! become its own session leader (so `setsid` succeeds), claim the PTY slave,
//! and let F12 force-kill the whole process group.

use std::time::{Duration, Instant};

use eukhe_tui::tty_pane::{TtyPane, TtyStatus};
use nix::sys::signal::kill;
use nix::unistd::Pid;

async fn wait_for(pane: &mut TtyPane, mut ready: impl FnMut(&TtyPane) -> bool) {
    let wake = pane.wake();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        pane.drain();
        if ready(pane) {
            return;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(!left.is_zero(), "pty pane did not reach the expected state");
        let _ = tokio::time::timeout(left, wake.notified()).await;
    }
}

#[tokio::test]
async fn helper_path_claims_tty_and_force_kills_group() {
    std::env::set_var("EUKHE_PTY_HELPER", env!("CARGO_BIN_EXE_eukhe-tui-replay"));
    let dir = tempfile::tempdir().expect("tempdir");
    let pid_path = dir.path().join("child.pid");
    let mut pane = TtyPane::spawn(
        "sleep 30 & echo $! > child.pid; echo READY; wait",
        dir.path(),
        40,
        4,
    )
    .expect("spawn helper pty pane");
    wait_for(&mut pane, |pane| {
        pane.status() == TtyStatus::Running
            && std::fs::read_to_string(&pid_path)
                .ok()
                .and_then(|text| text.trim().parse::<i32>().ok())
                .is_some()
    })
    .await;
    let pid = std::fs::read_to_string(&pid_path)
        .expect("pid file")
        .trim()
        .parse::<i32>()
        .expect("pid");
    pane.kill();
    assert_eq!(pane.status(), TtyStatus::Exited(None));
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if let Err(nix::errno::Errno::ESRCH) = kill(Pid::from_raw(pid), None) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "process {pid} survived force-kill"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
