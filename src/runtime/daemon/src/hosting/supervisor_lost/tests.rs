use super::*;

/// The window parse is the TS `workerSupervisorLostExitMs` contract:
/// any finite non-negative number wins, everything else (absent,
/// garbage, negative, NaN) falls back to the default.
#[test]
fn lost_exit_window_parses_the_ts_contract() {
  let parsed = [
    None,
    Some("garbage"),
    Some("-1"),
    Some("NaN"),
    Some("0"),
    Some("15000"),
    Some("15000.5"),
  ]
  .map(lost_exit_ms_from);
  let default = crate::timeouts::derived().worker_lost_exit_default_ms;
  assert_eq!(
    parsed,
    [default, default, default, default, 0, 15_000, 15_000]
  );
}

/// The Rust codec of the orphan call: the work's tag, the window's
/// `Maybe`, the reply's flag and exit tag reach the compiled model and
/// come back (the laws pin the decision itself).
#[test]
fn the_orphan_decision_crosses_the_core() {
  use crate::hosting::work_gate::Work;
  assert_eq!(
    orphan_decision(Some(15_000), 30_000, Work::Ongoing),
    (true, OrphanExit::Handover)
  );
  assert_eq!(
    orphan_decision(Some(15_000), 29_999, Work::Ongoing),
    (false, OrphanExit::Handover)
  );
  assert_eq!(
    orphan_decision(Some(15_000), 15_000, Work::Idle),
    (true, OrphanExit::Close)
  );
  assert_eq!(
    orphan_decision(None, NAT_MAX, Work::Idle),
    (false, OrphanExit::Close)
  );
}
