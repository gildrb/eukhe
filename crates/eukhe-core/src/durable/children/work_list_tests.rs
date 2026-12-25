use super::*;

fn ids(items: &[&str]) -> Vec<String> {
  items.iter().map(|id| (*id).to_owned()).collect()
}

/// A child that did 4 of 11 items, left 2 with a reason and never
/// accounted for 5, hands back stopped with all 7, in its parent's
/// order; its account of an item it was not given changes nothing.
#[test]
fn open_items_hand_back_stopped_in_order() {
  let items = ids(&[
    "S2", "M1", "M2", "U1", "U3", "U4", "U6", "A3", "A4", "A5", "A10",
  ]);
  let mut account = ItemAccount::default();
  for id in ["U3", "U6", "M1", "A10", "Z9"] {
    account.items.insert(id.to_owned(), ItemMark::Done);
  }
  for id in ["S2", "U1"] {
    account.items.insert(
      id.to_owned(),
      ItemMark::Left {
        reason: "too risky".to_owned(),
      },
    );
  }
  let left = |id: &str, why: LeftWhy| LeftItem {
    id: id.to_owned(),
    why,
  };
  let risky = || LeftWhy::Left {
    reason: "too risky".to_owned(),
  };
  let stopped = Stopped {
    items: 11,
    left: vec![
      left("S2", risky()),
      left("M2", LeftWhy::Unaccounted),
      left("U1", risky()),
      left("U4", LeftWhy::Unaccounted),
      left("A3", LeftWhy::Unaccounted),
      left("A4", LeftWhy::Unaccounted),
      left("A5", LeftWhy::Unaccounted),
    ],
  };
  assert_eq!(
    HandBack::of(&items, Some(&account)),
    HandBack::Stopped(stopped.clone())
  );
  assert_eq!(
            stopped.summary(),
            "stopped: 7 of 11 items left: S2 (left: too risky), M2 (no account), U1 (left: too risky), U4 (no account), A3 (no account), A4 (no account), A5 (no account)"
        );
}

/// No account leaves every item; a full account of done items, and no
/// items at all, finish.
#[test]
fn only_a_full_account_finishes() {
  let items = ids(&["a", "b"]);
  let done = ItemAccount {
    items: items
      .iter()
      .map(|id| (id.clone(), ItemMark::Done))
      .collect(),
  };
  assert_eq!(
    [
      HandBack::of(&items, None),
      HandBack::of(&items, Some(&done)),
      HandBack::of(&[], None),
    ],
    [
      HandBack::Stopped(Stopped {
        items: 2,
        left: vec![
          LeftItem {
            id: "a".to_owned(),
            why: LeftWhy::Unaccounted,
          },
          LeftItem {
            id: "b".to_owned(),
            why: LeftWhy::Unaccounted,
          },
        ],
      }),
      HandBack::Finished,
      HandBack::Finished,
    ]
  );
}
