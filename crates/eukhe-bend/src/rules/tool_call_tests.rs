use super::{
  enter, recover, stop, AbortCause, Attempt, Begin, CallJournal, Ending, Enter, Intent, Recover,
  Replay, Stop,
};

/// The compiled core is reached: opens, reports before and after the
/// end, each ending, a late end (the rule itself is pinned by
/// `laws/tool_call.bend`).
#[test]
fn the_tool_call_runs_in_the_core() {
  let (mut first, start) = CallJournal::open(Attempt::First);
  let (mut rerun, clear) = CallJournal::open(Attempt::Rerun);
  let (mut aborted, _) = CallJournal::open(Attempt::First);
  let before = first.report();
  let finished = first.end(Ok::<u8, u8>(7), true);
  let after = first.report();
  let late = first.end(Err::<u8, u8>(1), true);
  let failed = rerun.end(Err::<u8, u8>(2), false);
  let cancelled = aborted.end(Err::<u8, u8>(3), true);
  assert_eq!(
    (start, clear, before, after),
    (Begin::Start, Begin::Clear, true, false)
  );
  assert!(matches!(
    (finished, late, failed, cancelled),
    (
      Some(Ending::Finished(7)),
      None,
      Some(Ending::Failed(2)),
      Some(Ending::Cancelled(3))
    )
  ));
}

/// The gate is reached in the compiled core, each answer once (the
/// rule itself is pinned by `laws/tool_call.bend`): the Rust tests'
/// cases of `tool_call_gate_example`.
#[test]
fn the_effect_gate_runs_in_the_core() {
  let entered = [
    enter(Some('c'), Some(('t', Replay::Unsafe))),
    enter(Some('c'), None),
    enter(None, Some(('t', Replay::Safe))),
  ];
  let recovered = [
    recover(Some('c'), Replay::Safe, Some(('t', Replay::Safe))),
    recover(Some('c'), Replay::Safe, Some(('t', Replay::Unsafe))),
    recover(Some('c'), Replay::Unsafe, Some(('t', Replay::Safe))),
    recover(Some('c'), Replay::Safe, None),
    recover(None, Replay::Safe, Some(('t', Replay::Safe))),
  ];
  let stopped = [
    stop(Some('c'), AbortCause::Requested, Intent::Recorded),
    stop(Some('c'), AbortCause::Restart, Intent::Recorded),
    stop(Some('c'), AbortCause::Restart, Intent::Unrecorded),
    stop(None, AbortCause::Requested, Intent::Unrecorded),
  ];
  assert_eq!(
    (entered, recovered, stopped),
    (
      [
        Enter::Run {
          call: 'c',
          tool: 't'
        },
        Enter::Unavailable('c'),
        Enter::Missing
      ],
      [
        Recover::Rerun {
          call: 'c',
          tool: 't'
        },
        Recover::Interrupted {
          call: 'c',
          tool: Some('t')
        },
        Recover::Interrupted {
          call: 'c',
          tool: Some('t')
        },
        Recover::Interrupted {
          call: 'c',
          tool: None
        },
        Recover::Missing
      ],
      [
        Stop::Aborted('c'),
        Stop::Interrupted('c'),
        Stop::Abandoned('c'),
        Stop::Missing
      ]
    )
  );
}
