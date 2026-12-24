use std::sync::LazyLock;

use eukhe_bend::wire::Writer;
use eukhe_bend::Entry;
use eukhe_core::kernel::shared::{
  HOST_REQUEST_SHUTDOWN_TIMEOUT_MS, KERNEL_KILL_VERIFY_MS, KERNEL_SHUTDOWN_TIMEOUT_MS,
  KERNEL_TERM_GRACE_MS, SNAPSHOT_EXECUTION_TIMEOUT_MS,
};
use eukhe_types::daemon::timing::{
  CLIENT_RELAUNCH_WITHIN_MS, DAEMON_STARTUP_TIMEOUT_MS, WORKER_LOST_EXIT_SLACK_MS,
  WORKER_SUPERVISOR_CHECK_MS,
};

pub const HARNESS_CLOSE_MS: u64 = 2_000;

pub const WORKER_TERM_GRACE_MS: u64 = 2_000;

pub const WORKER_KILL_VERIFY_MS: u64 = 1_000;

pub const LAUNCHER_DRAIN_MARGIN_MS: u64 = 2_000;

pub const QUIESCE_ANSWER_MS: u64 = 5_000;

pub const BUSY_REFRESH_MS: u64 = 5 * 60_000;

pub const REVIVAL_BOOT_WINDOW_MS: u64 = 25 * 60_000;

pub const RESTART_GIVE_UP_AFTER: u32 = 5;

pub const RESTART_BASE_BACKOFF_MS: u64 = 250;

pub const RESTART_MAX_BACKOFF_MS: u64 = 30_000;

pub const RESTART_CRASH_LOOP_MS: u64 = 120_000;

pub const WORKER_PROBE_INTERVAL_MS: u64 = 5_000;

pub const WORKER_UNRESPONSIVE_MS: u64 = 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Derived {
  pub kernel_teardown_ms: u64,
  pub stop_grace_ms: u64,
  pub supervisor_drain_ms: u64,
  pub launcher_shutdown_wait_ms: u64,
  pub rlm_child_kill_timeout_ms: u64,
  pub worker_lost_exit_default_ms: u64,
  pub revival_busy_evidence_max_age_ms: u64,
  pub quiesce_hold_ms: u64,
  pub restart_window_ms: u64,
}

#[must_use]
pub fn derived() -> &'static Derived {
  static DERIVED: LazyLock<Derived> = LazyLock::new(derive);
  &DERIVED
}

fn derive() -> Derived {
  let mut request = Writer::new();
  request
    .nat(SNAPSHOT_EXECUTION_TIMEOUT_MS)
    .nat(HOST_REQUEST_SHUTDOWN_TIMEOUT_MS)
    .nat(KERNEL_SHUTDOWN_TIMEOUT_MS)
    .nat(KERNEL_TERM_GRACE_MS)
    .nat(KERNEL_KILL_VERIFY_MS)
    .nat(HARNESS_CLOSE_MS)
    .nat(WORKER_TERM_GRACE_MS)
    .nat(WORKER_KILL_VERIFY_MS)
    .nat(LAUNCHER_DRAIN_MARGIN_MS)
    .nat(BUSY_REFRESH_MS)
    .nat(REVIVAL_BOOT_WINDOW_MS)
    .nat(CLIENT_RELAUNCH_WITHIN_MS)
    .nat(DAEMON_STARTUP_TIMEOUT_MS)
    .nat(WORKER_SUPERVISOR_CHECK_MS)
    .nat(WORKER_LOST_EXIT_SLACK_MS)
    .nat(u64::from(RESTART_GIVE_UP_AFTER))
    .nat(RESTART_MAX_BACKOFF_MS)
    .nat(RESTART_CRASH_LOOP_MS)
    .nat(QUIESCE_ANSWER_MS);
  Entry::Timeouts.evaluate(&mut request, |reader| {
    Ok(Derived {
      kernel_teardown_ms: reader.nat()?,
      stop_grace_ms: reader.nat()?,
      supervisor_drain_ms: reader.nat()?,
      launcher_shutdown_wait_ms: reader.nat()?,
      rlm_child_kill_timeout_ms: reader.nat()?,
      worker_lost_exit_default_ms: reader.nat()?,
      revival_busy_evidence_max_age_ms: reader.nat()?,
      quiesce_hold_ms: reader.nat()?,
      restart_window_ms: reader.nat()?,
    })
  })
}

#[cfg(test)]
mod tests {
  use super::{derived, Derived};

  #[test]
  fn the_core_derives_the_shipped_timeouts() {
    assert_eq!(
      *derived(),
      Derived {
        kernel_teardown_ms: 28_000,
        stop_grace_ms: 30_000,
        supervisor_drain_ms: 33_000,
        launcher_shutdown_wait_ms: 35_000,
        rlm_child_kill_timeout_ms: 65_000,
        worker_lost_exit_default_ms: 300_000,
        revival_busy_evidence_max_age_ms: 1_800_000,
        quiesce_hold_ms: 35_000,
        restart_window_ms: 900_000,
      }
    );
  }
}
