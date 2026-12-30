use super::*;

/// The table comes from the compiled core: only the base is replaced;
/// other bytes are rebased onto three times, then refused.
#[test]
fn the_core_replaces_only_the_base() {
  let table: Vec<[Step; 3]> = (0..5)
    .map(|rebases| [Seen::Same, Seen::Gone, Seen::Moved].map(|seen| step(rebases, seen)))
    .collect();
  let (place, rebase, refuse) = (Step::Place, Step::Rebase, Step::Refuse);
  assert_eq!(
    table,
    vec![
      [place, refuse, rebase],
      [place, refuse, rebase],
      [place, refuse, rebase],
      [place, refuse, refuse],
      [place, refuse, refuse],
    ]
  );
}
