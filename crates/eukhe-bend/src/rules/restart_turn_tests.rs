use super::*;

/// The table comes from the compiled core: three continues a turn,
/// then the end; a give-up relaunches only after a clear relaunch.
#[test]
fn the_core_continues_three_times_then_ends() {
  assert_eq!(
    (0..5).map(reopened).collect::<Vec<_>>(),
    [
      Reopened::Continue { n: 1 },
      Reopened::Continue { n: 2 },
      Reopened::Continue { n: 3 },
      Reopened::End { n: 3 },
      Reopened::End { n: 4 },
    ]
  );
  assert_eq!(
    [Prior::Clear, Prior::Unsettled, Prior::Ended].map(gave_up),
    [GaveUp::Relaunch, GaveUp::Retire, GaveUp::Retire]
  );
}
