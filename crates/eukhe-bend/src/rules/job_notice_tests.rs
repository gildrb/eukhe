use super::*;

/// The table comes from the compiled core: only an end the agent did
/// not stop and whose result no call took wakes the session.
#[test]
fn the_core_wakes_only_on_news() {
  let stoppers = [
    None,
    Some(Stopper::Agent),
    Some(Stopper::User),
    Some(Stopper::Interrupt),
  ];
  let table: Vec<(Option<Stopper>, bool, Notice)> = [false, true]
    .into_iter()
    .flat_map(|taken| stoppers.map(|by| (by, taken, notice(by, taken))))
    .collect();
  assert_eq!(
    table,
    vec![
      (None, false, Notice::Wake),
      (Some(Stopper::Agent), false, Notice::Drop),
      (Some(Stopper::User), false, Notice::Wake),
      (Some(Stopper::Interrupt), false, Notice::Wake),
      (None, true, Notice::Drop),
      (Some(Stopper::Agent), true, Notice::Drop),
      (Some(Stopper::User), true, Notice::Drop),
      (Some(Stopper::Interrupt), true, Notice::Drop),
    ]
  );
}
