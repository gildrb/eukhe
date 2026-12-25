use super::*;

fn facts(running: u64, width: u64, budget: u64, used: u64, sizes: &[u64]) -> PlanFacts<'_> {
  PlanFacts {
    running,
    cap: 4,
    width,
    budget,
    used,
    sizes,
  }
}

fn decide(facts: &PlanFacts<'_>) -> Plan {
  plan(facts).expect("the core decides")
}

fn admit(waves: &[usize]) -> Plan {
  Plan::Admit {
    waves: waves.to_vec(),
  }
}

/// The anchors of `rlm_query_plan_example` and `rlm_query_text_example`:
/// ten calls under the cap 4 run 4, 4, 2; with width 3, 3, 3, 3, 1;
/// with 3 of 4 running, one at a time; a batch over budget and a full
/// cap are refused; a budget exactly met admits; no calls, no waves.
#[test]
fn the_core_plans_batches() {
  let ten = [1; 10];
  assert_eq!(
            [
                decide(&facts(0, 0, 0, 0, &ten)),
                decide(&facts(0, 3, 0, 0, &ten)),
                decide(&facts(3, 0, 0, 0, &[1, 1, 1])),
                decide(&facts(0, 0, 10, 4, &[5, 5])),
                decide(&facts(0, 0, 10, 4, &[3, 3])),
                decide(&facts(4, 0, 0, 0, &[1])),
                decide(&facts(0, 0, 0, 0, &[])),
            ],
            [
                admit(&[4, 4, 2]),
                admit(&[3, 3, 3, 1]),
                admit(&[1, 1, 1]),
                Plan::Refuse(
                    "rlm.query needs 10 bytes of input; the session's query budget has 6 of 10 bytes left (rlm.queryBudgetBytes)"
                        .to_owned()
                ),
                admit(&[2]),
                Plan::Refuse("rlm.query concurrency limit 4 is already full".to_owned()),
                admit(&[]),
            ]
        );
}

/// Regression (ATTACK `0,0,4,0,0,0,3,99999999999999,...` and
/// `0,0,4,0,1000000,0,1,5,`): numbers that pass the runtime's 2^48 - 1
/// when added never stop the process. A large budget, or no budget with
/// sizes adding up past it, decides; spent bytes plus sizes past it
/// decide; a refusal naming exactly 2^48 - 1 bytes decides; one byte
/// more under a set budget is refused before the core is asked.
#[test]
fn sums_past_the_core_bound_never_stop_the_process() {
  let huge = [NAT_MAX, NAT_MAX, u64::MAX];
  let edge = [NAT_MAX, NAT_MAX, CORE_NAT_MAX - 2 * NAT_MAX];
  let past = [NAT_MAX, NAT_MAX, CORE_NAT_MAX - 2 * NAT_MAX + 1];
  assert_eq!(
            [
                decide(&facts(0, 0, 1_000_000, 0, &[5])),
                decide(&facts(0, 0, 0, 0, &huge)),
                decide(&facts(0, 0, NAT_MAX, NAT_MAX, &[NAT_MAX, 1, 1])),
                decide(&facts(0, 0, 1, NAT_MAX, &edge)),
            ],
            [
                admit(&[1]),
                admit(&[3]),
                Plan::Refuse(
                    "rlm.query needs 100000000000001 bytes of input; the session's query budget has 0 of 99999999999999 bytes left (rlm.queryBudgetBytes)"
                        .to_owned()
                ),
                Plan::Refuse(
                    "rlm.query needs 281474976710655 bytes of input; the session's query budget has 0 of 1 bytes left (rlm.queryBudgetBytes)"
                        .to_owned()
                ),
            ]
        );
  assert!(matches!(
    plan(&facts(0, 0, 1, 0, &past)),
    Err(PlanError::TooLarge { calls: 3 })
  ));
  assert!(matches!(
    plan(&facts(0, 0, 1, 0, &huge)),
    Err(PlanError::TooLarge { calls: 3 })
  ));
}

/// The anchors of `rlm_query_cut_example`: "héllo" under 2 keeps "h",
/// "ab" under 2 fits, an emoji past the limit is dropped whole, and the
/// chars U+7F, U+80, U+7FF, U+800, U+FFFF, U+10000 take 1, 2, 2, 3, 3
/// and 4 bytes.
#[test]
fn the_core_cuts_results() {
  let wide = "\u{7f}\u{80}\u{7ff}\u{800}\u{ffff}\u{10000}";
  assert_eq!(
    [
      cut(2, "héllo"),
      cut(2, "ab"),
      cut(3, "a😀"),
      cut(0, "a"),
      cut(1, wide),
      cut(4, wide),
      cut(5, wide),
      cut(10, wide),
      cut(14, wide),
      cut(15, wide),
    ],
    [
      Cut::At(1),
      Cut::Fits,
      Cut::At(1),
      Cut::At(0),
      Cut::At(1),
      Cut::At(3),
      Cut::At(5),
      Cut::At(8),
      Cut::At(11),
      Cut::Fits,
    ]
  );
}

/// A text past [`STR_MAX`] chars goes in pieces and cuts as the whole.
#[test]
fn a_long_text_cuts_in_pieces() {
  let text = "é".repeat(STR_MAX + 3);
  let all = u64::try_from(text.len()).unwrap_or(u64::MAX);
  assert_eq!(
    [cut(all, &text), cut(all - 1, &text), cut(5, &text)],
    [Cut::Fits, Cut::At(text.len() - 2), Cut::At(4)]
  );
}
