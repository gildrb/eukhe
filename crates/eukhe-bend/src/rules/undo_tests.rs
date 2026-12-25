use super::*;

/// Turns 1 and 2, `/undo` (2 restored), turn 3: two more `/undo`
/// restore 3 then 1, a third is refused; `/diff all` compares with 1.
#[test]
fn the_core_keeps_the_snapshot_stack() {
  let events = [
    Event::TurnStart { turn: 1 },
    Event::TurnStart { turn: 2 },
    Event::Undo,
    Event::TurnStart { turn: 3 },
    Event::Undo,
    Event::Diff(DiffScope::All),
    Event::Undo,
    Event::Undo,
  ];
  let (_, acts) = events.iter().fold(
    (Snapshots::default(), Vec::new()),
    |(state, mut acts), event| {
      let (next, act) = step(&state, *event).unwrap();
      acts.push(act);
      (next, acts)
    },
  );
  assert_eq!(
    acts,
    vec![
      Act::Took,
      Act::Took,
      Act::Restore { turn: 2 },
      Act::Took,
      Act::Restore { turn: 3 },
      Act::Compare { turn: 1 },
      Act::Restore { turn: 1 },
      Act::Refused,
    ]
  );
}

/// Added, removed, changed, unchanged and held paths.
#[test]
fn the_core_decides_each_path() {
  let row = |before, now, reach| Row { before, now, reach };
  let rows = [
    row(None, Some(1), Reach::Open),
    row(Some(2), None, Reach::Open),
    row(Some(3), Some(4), Reach::Open),
    row(Some(5), Some(5), Reach::Open),
    row(Some(6), None, Reach::Held),
  ];
  assert_eq!(
    (fixes(&rows).unwrap(), seens(&rows).unwrap()),
    (
      vec![Fix::Remove, Fix::Write, Fix::Write, Fix::Keep, Fix::Keep],
      vec![
        Seen::Differs,
        Seen::Differs,
        Seen::Differs,
        Seen::Same,
        Seen::Skipped
      ]
    )
  );
}
