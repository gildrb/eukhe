use super::{derived, Derived};

/// The compiled core answers the base values eukhe ships.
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
