use super::*;

fn amt(cost: u64, tok: u64, calls: u64, reqs: u64) -> Amt {
  Amt {
    cost,
    tok,
    calls,
    reqs,
  }
}

fn ask_of(amt: Amt, ms: u64) -> Ask {
  Ask { amt, ms }
}

fn funded(free: Amt, until: u64) -> Acct {
  Acct {
    free,
    until,
    ..Acct::default()
  }
}

#[test]
fn work_takes_the_first_offer_that_fits_and_leaves_the_reserves() {
  let acct = funded(amt(10, 10, 10, 10), 100);
  let take = |step| {
    reserve(
      Use::Work,
      Phase::Working,
      7,
      0,
      ask_of(amt(1, 0, 0, 0), 0),
      ask_of(amt(1, 2, 2, 0), 5),
      step,
      ask_of(amt(9, 1, 1, 1), 10),
      &[ask_of(amt(8, 1, 1, 1), 10)],
      &acct,
    )
    .unwrap()
  };
  let granted = |low| Grant::Granted {
    index: 1,
    ask: ask_of(amt(8, 1, 1, 1), 10),
    acct: Acct {
      free: amt(2, 9, 9, 9),
      holds: vec![Hold {
        id: 7,
        amt: amt(8, 1, 1, 1),
      }],
      until: 100,
      ..Acct::default()
    },
    low,
  };
  assert_eq!(take(ask_of(amt(1, 1, 1, 1), 10)), granted(false));
  assert_eq!(take(Ask::default()), granted(false));
  // two steps of 5 with the reserves of 2 are past 10: low
  assert_eq!(take(ask_of(amt(5, 1, 1, 1), 10)), granted(true));
}

#[test]
fn work_that_fits_nowhere_wraps_the_agent_up_and_then_only_a_final_answer_is_admitted() {
  let acct = funded(amt(10, 10, 10, 10), 100);
  let none = Ask::default();
  let keep = ask_of(amt(2, 2, 2, 0), 0);
  assert_eq!(
    reserve(
      Use::Work,
      Phase::Working,
      1,
      0,
      none,
      keep,
      none,
      ask_of(amt(9, 9, 9, 9), 0),
      &[],
      &acct
    )
    .unwrap(),
    Grant::Refused {
      why: Why::Short(Dim::Cost),
      phase: Phase::WrapUp
    }
  );
  assert_eq!(
    reserve(
      Use::Work,
      Phase::WrapUp,
      2,
      0,
      none,
      none,
      none,
      ask_of(amt(1, 1, 1, 1), 0),
      &[],
      &acct
    )
    .unwrap(),
    Grant::Refused {
      why: Why::Stopped,
      phase: Phase::WrapUp
    }
  );
  let last = reserve(
    Use::Final,
    Phase::WrapUp,
    3,
    0,
    none,
    keep,
    none,
    ask_of(amt(10, 10, 10, 0), 0),
    &[],
    &acct,
  )
  .unwrap();
  assert!(matches!(last, Grant::Granted { index: 0, .. }));
  // a final answer that fits nowhere exhausts the agent
  assert_eq!(
    reserve(
      Use::Final,
      Phase::WrapUp,
      4,
      0,
      none,
      none,
      none,
      ask_of(amt(1, 1, 1, 11), 0),
      &[],
      &acct
    )
    .unwrap(),
    Grant::Refused {
      why: Why::Short(Dim::Requests),
      phase: Phase::Exhausted
    }
  );
}

#[test]
fn a_side_request_leaves_the_final_answer_reserve_and_never_moves_the_phase() {
  let acct = funded(amt(10, 10, 10, 10), 100);
  let none = Ask::default();
  let keep = ask_of(amt(2, 2, 2, 0), 0);
  // it must leave keep like work: 9 + 2 is past 10, so it is short and
  // the agent stays Working
  assert_eq!(
    reserve(
      Use::Side,
      Phase::Working,
      1,
      0,
      none,
      keep,
      none,
      ask_of(amt(9, 1, 1, 1), 0),
      &[],
      &acct
    )
    .unwrap(),
    Grant::Refused {
      why: Why::Short(Dim::Cost),
      phase: Phase::Working
    }
  );
  // a WrapUp agent is admitted a side request that fits, and one that
  // does not leaves it in WrapUp
  assert!(matches!(
    reserve(
      Use::Side,
      Phase::WrapUp,
      2,
      0,
      none,
      keep,
      none,
      ask_of(amt(8, 1, 1, 1), 0),
      &[],
      &acct
    )
    .unwrap(),
    Grant::Granted { index: 0, .. }
  ));
  assert_eq!(
    reserve(
      Use::Side,
      Phase::WrapUp,
      3,
      0,
      none,
      keep,
      none,
      ask_of(amt(9, 1, 1, 1), 0),
      &[],
      &acct
    )
    .unwrap(),
    Grant::Refused {
      why: Why::Short(Dim::Cost),
      phase: Phase::WrapUp
    }
  );
  // an exhausted agent is stopped
  assert_eq!(
    reserve(
      Use::Side,
      Phase::Exhausted,
      4,
      0,
      none,
      none,
      none,
      ask_of(amt(1, 1, 1, 1), 0),
      &[],
      &acct
    )
    .unwrap(),
    Grant::Refused {
      why: Why::Stopped,
      phase: Phase::Exhausted
    }
  );
}

#[test]
fn an_ask_that_runs_past_the_deadline_is_short_of_time() {
  let acct = funded(amt(10, 10, 10, 10), 1_000);
  let none = Ask::default();
  // 900 + 60 + 50 (the reserve above) runs past 1000
  assert_eq!(
    reserve(
      Use::Final,
      Phase::Working,
      1,
      900,
      ask_of(Amt::default(), 50),
      none,
      none,
      ask_of(amt(1, 1, 1, 1), 60),
      &[],
      &acct
    )
    .unwrap(),
    Grant::Refused {
      why: Why::Short(Dim::Time),
      phase: Phase::Exhausted
    }
  );
  // a shorter offer ends in time
  assert!(matches!(
    reserve(
      Use::Final,
      Phase::Working,
      1,
      900,
      ask_of(Amt::default(), 50),
      none,
      none,
      ask_of(amt(1, 1, 1, 1), 60),
      &[ask_of(amt(1, 1, 1, 1), 50)],
      &acct
    )
    .unwrap(),
    Grant::Granted { index: 1, .. }
  ));
}

#[test]
fn a_settlement_returns_the_rest_once() {
  let held = Acct {
    free: amt(5, 5, 5, 9),
    holds: vec![Hold {
      id: 7,
      amt: amt(5, 5, 5, 1),
    }],
    until: 50,
    ..Acct::default()
  };
  let settled = settle(7, amt(3, 2, 1, 1), &held).unwrap();
  assert_eq!(
    settled,
    Acct {
      free: amt(7, 8, 9, 9),
      spent: amt(3, 2, 1, 1),
      until: 50,
      ..Acct::default()
    }
  );
  assert_eq!(settle(7, amt(3, 2, 1, 1), &settled).unwrap(), settled);
}

#[test]
fn a_spend_past_its_hold_is_taken_from_free_and_then_recorded_as_an_overrun() {
  let held = Acct {
    free: amt(1, 0, 0, 0),
    holds: vec![Hold {
      id: 1,
      amt: amt(2, 0, 0, 0),
    }],
    ..Acct::default()
  };
  assert_eq!(
    settle(1, amt(5, 0, 0, 0), &held).unwrap(),
    Acct {
      spent: amt(5, 0, 0, 0),
      over: amt(2, 0, 0, 0),
      ..Acct::default()
    }
  );
}

#[test]
fn a_carve_lends_the_allotment_and_a_close_returns_what_is_left() {
  let parent = funded(amt(10, 10, 10, 10), 1_000);
  let base = ask_of(amt(1, 1, 1, 0), 50);
  let Carve::Carved { parent, child } = carve(
    Phase::Working,
    100,
    ask_of(amt(4, 4, 4, 1), 300),
    base,
    &parent,
  )
  .unwrap() else {
    panic!("a carve that fits was refused");
  };
  assert_eq!(
    parent,
    Acct {
      free: amt(6, 6, 6, 9),
      lent: amt(4, 4, 4, 1),
      until: 1_000,
      ..Acct::default()
    }
  );
  assert_eq!(child, funded(amt(4, 4, 4, 1), 400));
  let spent = Acct {
    free: amt(1, 4, 4, 1),
    spent: amt(3, 0, 0, 0),
    until: 400,
    ..Acct::default()
  };
  assert_eq!(
    close(&spent, &parent).unwrap(),
    Close::Closed {
      parent: Acct {
        free: amt(7, 10, 10, 10),
        spent: amt(3, 0, 0, 0),
        until: 1_000,
        ..Acct::default()
      },
      child: Acct::default(),
    }
  );
  let busy = Acct {
    holds: vec![Hold {
      id: 1,
      amt: amt(1, 0, 0, 0),
    }],
    ..spent
  };
  assert_eq!(close(&busy, &parent).unwrap(), Close::Busy);
  assert_eq!(
    carve(
      Phase::Working,
      100,
      ask_of(amt(10, 1, 1, 1), 0),
      base,
      &parent
    )
    .unwrap(),
    Carve::Kept(Why::Short(Dim::Cost))
  );
  assert_eq!(
    carve(
      Phase::Working,
      100,
      ask_of(amt(1, 1, 1, 1), 900),
      base,
      &parent
    )
    .unwrap(),
    Carve::Kept(Why::Short(Dim::Time))
  );
  assert_eq!(
    carve(
      Phase::WrapUp,
      100,
      ask_of(amt(1, 1, 1, 1), 0),
      base,
      &parent
    )
    .unwrap(),
    Carve::Kept(Why::Stopped)
  );
}

#[test]
fn funding_repays_an_overrun_first_and_extends_the_deadline() {
  let overrun = Acct {
    over: amt(1, 0, 0, 0),
    until: 100,
    ..Acct::default()
  };
  assert_eq!(
    fund(ask_of(amt(3, 3, 3, 3), 50), &overrun).unwrap(),
    funded(amt(2, 3, 3, 3), 150)
  );
}

#[test]
fn a_number_past_the_wire_is_an_error_not_a_stop() {
  let acct = funded(amt(u64::MAX, 0, 0, 0), 0);
  assert!(settle(0, Amt::default(), &acct).is_err());
}

/// The bench of `budget_share_example`: 12 free in money and 120 in
/// tokens, each agent keeping (2, 20) for its own answer, offering
/// (8, 80), (4, 40), (2, 20), (1, 10), one call and one request each.
fn share_of(n: u64, use_: Use, free: Amt) -> usize {
  let offer = |cost, tok| ask_of(amt(cost, tok, 1, 1), 10);
  share_start(
    n,
    use_,
    Ask::default(),
    ask_of(amt(2, 20, 0, 0), 0),
    offer(8, 80),
    &[offer(4, 40), offer(2, 20), offer(1, 10)],
    free,
    0,
    1000,
  )
  .unwrap()
}

#[test]
fn four_agents_each_start_from_the_first_offer_within_a_quarter() {
  // a share of (10, 100) / 4 = (2, 25): (2, 20) is the first within
  assert_eq!(share_of(4, Use::Work, amt(12, 120, 10, 10)), 2);
  // with one sibling, (5, 50): (4, 40)
  assert_eq!(share_of(2, Use::Side, amt(12, 120, 10, 10)), 1);
}

#[test]
fn with_no_offer_within_the_share_the_smallest_that_fits_is_taken() {
  // (10, 100) / 20 = (0, 5): none is within, (1, 10) fits
  assert_eq!(share_of(20, Use::Work, amt(12, 120, 10, 10)), 3);
}

#[test]
fn with_no_offer_that_fits_the_start_is_the_wanted_one() {
  assert_eq!(share_of(4, Use::Work, amt(1, 120, 10, 10)), 0);
}

#[test]
fn a_final_answer_is_not_shared() {
  assert_eq!(share_of(4, Use::Final, amt(12, 120, 10, 10)), 0);
}

#[test]
fn a_lone_agent_starts_from_the_first_offer_that_fits() {
  assert_eq!(share_of(1, Use::Work, amt(12, 120, 10, 10)), 0);
  // n = 0 counts the asker alone
  assert_eq!(share_of(0, Use::Work, amt(12, 120, 10, 10)), 0);
  // alone, (8, 80) is past what is free: the first that fits, (4, 40)
  assert_eq!(share_of(1, Use::Work, amt(7, 120, 10, 10)), 1);
}
