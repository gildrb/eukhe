use super::*;

/// The gate's, the commit's and the adoption's decisions come from the
/// compiled core: an idle worker's quiesce closes its gate and a run
/// start then waits; a busy answer refuses the commit; only the
/// supervisor's build is adopted.
#[test]
fn the_replacement_decisions_come_from_the_compiled_core() {
  let mut gate = WorkGate::default();
  let open = gate.admits();
  let answer = gate.quiesce(Work::Idle);
  assert_eq!(
    (
      open,
      answer,
      gate.admits(),
      idle_shutdown_commits(&[QuiesceAnswer::Quiesced, QuiesceAnswer::Busy]),
      adopts(Some(true)),
      adopts(None),
    ),
    (true, QuiesceAnswer::Quiesced, false, false, true, false)
  );
}
