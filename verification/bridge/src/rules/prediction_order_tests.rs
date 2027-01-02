use super::{Comparisons, Decision, Equal, Error, Greater, Less};

#[test]
fn earlier_evidence_outweighs_opposing_comparisons() -> Result<(), Error> {
  for (orders, expected) in [
    ([Less, Greater, Greater, Greater], Less),
    ([Equal, Greater, Less, Less], Greater),
    ([Equal, Equal, Less, Greater], Less),
    ([Equal, Equal, Equal, Greater], Greater),
    ([Equal, Equal, Equal, Equal], Equal),
  ] {
    let [context, in_draft, frequency, recency] = orders;
    let decision = Decision::try_from(Comparisons {
      context,
      in_draft,
      frequency,
      recency,
      has_context: false,
      conflict: false,
    })?;
    assert_eq!(decision, Decision::Prefer(expected));
  }
  Ok(())
}

#[test]
fn conflicting_tails_need_more_than_the_anchor() -> Result<(), Error> {
  for (has_context, conflict, expected) in [
    (false, true, Decision::Abstain),
    (true, true, Decision::Prefer(Greater)),
    (true, false, Decision::Prefer(Greater)),
    (false, false, Decision::Prefer(Greater)),
    (false, true, Decision::Abstain),
  ] {
    let decision = Decision::try_from(Comparisons {
      context: Equal,
      in_draft: Greater,
      frequency: Greater,
      recency: Greater,
      has_context,
      conflict,
    })?;
    assert_eq!(decision, expected);
  }
  Ok(())
}
