use super::*;

const BOUNDS: Bounds = Bounds {
  max_depth: 3,
  max_nodes: 15,
  margin: 120_000,
};

fn split(at: Vec<Dir>, own: Scope, left: Scope, right: Scope, hold: u64) -> CrownEvent {
  CrownEvent::Tree(Event::Split {
    at,
    own,
    left,
    right,
    hold,
  })
}

/// A root over three units splits: own keeps unit 0, the halves of
/// (100 - 10) go to the children, deadlines keep the margin; the crown
/// round-trips through the core whole.
#[test]
fn a_split_gives_each_child_half_the_room() {
  let root = Crown::root(vec![true; 3], Lim::Value(100), Lim::Value(1_000_000));
  let child = |unit: usize, limit| {
    Box::new(Node::Leaf(Info {
      status: Status::Running,
      scope: (0..3).map(|u| u == unit).collect(),
      limit: Lim::Value(limit),
      spent: 0,
      deadline: Lim::Value(880_000),
      patch: Vec::new(),
    }))
  };
  assert_eq!(
    step(
      BOUNDS,
      &root,
      &split(
        vec![],
        vec![true, false, false],
        vec![false, true, false],
        vec![false, false, true],
        10
      )
    ),
    Ok(Crown {
      tree: Node::Split {
        info: root.tree.info().clone(),
        own: vec![true, false, false],
        left: child(1, 45),
        right: child(2, 45),
      },
      helps: Vec::new(),
    })
  );
}

/// The core names the first failing check: overlapping halves, a
/// split below a split, an event at a missing node, a split past the
/// budget.
#[test]
fn refused_events_name_their_check() {
  let root = Crown::root(vec![true; 2], Lim::Value(5), Lim::Unlimited);
  let halves = split(
    vec![],
    vec![false, false],
    vec![true, false],
    vec![false, true],
    0,
  );
  let crown = step(BOUNDS, &root, &halves).expect("split");
  assert_eq!(
    [
      step(
        BOUNDS,
        &root,
        &split(
          vec![],
          vec![false, false],
          vec![true, true],
          vec![false, true],
          0
        )
      ),
      step(BOUNDS, &crown, &halves),
      step(
        BOUNDS,
        &root,
        &CrownEvent::Tree(Event::Cancel {
          at: vec![Dir::Left]
        })
      ),
      step(
        BOUNDS,
        &root,
        &split(
          vec![],
          vec![false, false],
          vec![true, false],
          vec![false, true],
          4
        )
      ),
    ],
    [
      Err(Refusal::BadScopes),
      Err(Refusal::NotLeaf),
      Err(Refusal::NoNode),
      Err(Refusal::NoBudget),
    ]
  );
}

/// Unspent limit returns: once the left child settles having spent 3
/// of its 5, the parent's free counts 3, not 5.
#[test]
fn a_settled_child_returns_its_unspent_limit() {
  let root = Crown::root(vec![true; 2], Lim::Value(10), Lim::Unlimited);
  let crown = step(
    BOUNDS,
    &root,
    &split(
      vec![],
      vec![false, false],
      vec![true, false],
      vec![false, true],
      0,
    ),
  )
  .and_then(|c| {
    step(
      BOUNDS,
      &c,
      &CrownEvent::Tree(Event::Spend {
        at: vec![Dir::Left],
        amount: 3,
      }),
    )
  })
  .expect("split, spend");
  let settled = step(
    BOUNDS,
    &crown,
    &CrownEvent::Tree(Event::Finish {
      at: vec![Dir::Left],
      patch: vec![Some(7)],
    }),
  )
  .expect("finish");
  assert_eq!(
    [free(&crown, &[]), free(&settled, &[])],
    [Some(Lim::Value(0)), Some(Lim::Value(2))]
  );
}

/// Cancel reaches every descendant and every help leaf below it.
#[test]
fn cancel_reaches_every_descendant_and_help_leaf() {
  let root = Crown::root(vec![true; 3], Lim::Unlimited, Lim::Unlimited);
  let crown = step(
    BOUNDS,
    &root,
    &split(
      vec![],
      vec![true, false, false],
      vec![false, true, false],
      vec![false, false, true],
      0,
    ),
  )
  .and_then(|c| {
    step(
      BOUNDS,
      &c,
      &CrownEvent::Help {
        at: vec![Dir::Left],
        amount: 0,
      },
    )
  })
  .and_then(|c| step(BOUNDS, &c, &CrownEvent::Tree(Event::Cancel { at: vec![] })))
  .expect("split, help, cancel");
  let statuses =
    [vec![], vec![Dir::Left], vec![Dir::Right]].map(|p| crown.tree.at(&p).map(|n| n.info().status));
  assert_eq!(
    (
      statuses,
      crown.helps.iter().map(|h| h.status).collect::<Vec<_>>()
    ),
    ([Some(Status::Cancelled); 3], vec![Status::Cancelled])
  );
}

/// A help leaf takes its limit from the node's free, and its unspent
/// part returns when it settles.
#[test]
fn a_help_leaf_draws_from_free() {
  let root = Crown::root(vec![true], Lim::Value(10), Lim::Unlimited);
  let helped = step(
    BOUNDS,
    &root,
    &CrownEvent::Help {
      at: vec![],
      amount: 4,
    },
  )
  .and_then(|c| {
    step(
      BOUNDS,
      &c,
      &CrownEvent::HelpSpend {
        index: 0,
        amount: 1,
      },
    )
  })
  .expect("help, spend");
  let settled = step(
    BOUNDS,
    &helped,
    &CrownEvent::HelpEnd {
      index: 0,
      outcome: HelpOutcome::Finished,
    },
  )
  .expect("end");
  assert_eq!(
    [
      free(&helped, &[]),
      free(&settled, &[]),
      free(&settled, &[Dir::Left])
    ],
    [Some(Lim::Value(6)), Some(Lim::Value(9)), None]
  );
}

/// Integration takes the child's writes inside its scope and reports
/// the ones outside.
#[test]
fn overlay_keeps_in_scope_writes_and_reports_the_rest() {
  assert_eq!(
    overlay(
      &[Some(1), None, None],
      &[Some(9), Some(2), Some(3)],
      &[false, true, false]
    ),
    Overlay {
      patch: vec![Some(1), Some(2), None],
      conflicts: vec![true, false, true],
    }
  );
}

/// A user message comes first; a node waits only with nothing to do.
#[test]
fn next_action_order() {
  let view = |message, arrived, own_work| View {
    message,
    arrived,
    own_work,
  };
  assert_eq!(
    [
      next(view(true, 2, true)),
      next(view(false, 1, true)),
      next(view(false, 0, true)),
      next(view(false, 0, false)),
    ],
    [
      Action::ReadMessage,
      Action::Integrate,
      Action::WorkOwn,
      Action::Wait
    ]
  );
}
