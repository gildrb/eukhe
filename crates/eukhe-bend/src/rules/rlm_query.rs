use crate::wire::{Writer, NAT_MAX, STR_MAX};
use crate::{Entry, Error};

pub const CORE_NAT_MAX: u64 = (1 << 48) - 1;

#[derive(Debug, thiserror::Error)]
pub enum PlanError {
  #[error(
        "rlm.query batch of {calls} calls sends more input bytes than the compiled core can count ({CORE_NAT_MAX})"
    )]
  TooLarge { calls: usize },
  #[error("the compiled Bend core failed on rlm.query: {0}")]
  Core(#[from] Error),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlanFacts<'a> {
  pub running: u64,
  pub cap: u64,
  pub width: u64,
  pub budget: u64,
  pub used: u64,
  pub sizes: &'a [u64],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
  Admit { waves: Vec<usize> },
  Refuse(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cut {
  Fits,
  At(usize),
}

/// # Errors
pub fn plan(facts: &PlanFacts<'_>) -> Result<Plan, PlanError> {
  let countable = facts
    .sizes
    .iter()
    .try_fold(0u64, |sum, size| {
      sum
        .checked_add((*size).min(NAT_MAX))
        .filter(|sum| *sum <= CORE_NAT_MAX)
    })
    .is_some();
  if facts.budget > 0 && !countable {
    return Err(PlanError::TooLarge {
      calls: facts.sizes.len(),
    });
  }
  let mut request = Writer::new();
  request
    .tag(0)
    .nat(facts.running.min(NAT_MAX))
    .nat(facts.cap.min(NAT_MAX))
    .nat(facts.width.min(NAT_MAX))
    .nat(facts.budget.min(NAT_MAX))
    .nat(facts.used.min(NAT_MAX))
    .count(facts.sizes.len());
  for size in facts.sizes {
    request.nat((*size).min(NAT_MAX));
  }
  Entry::RlmQuery
    .query(&mut request, |reader| {
      if reader.tag_of(2, "an rlm.query plan")? != 0 {
        return Ok(Plan::Refuse(reader.str()?.to_owned()));
      }
      let waves = reader.list(crate::wire::read_count)?;
      Ok(Plan::Admit { waves })
    })
    .map_err(PlanError::Core)
}

#[must_use]
pub fn cut(max_bytes: u64, text: &str) -> Cut {
  let mut room = max_bytes.min(NAT_MAX);
  let mut at = 0;
  let mut rest = text;
  loop {
    let limit = usize::try_from(room).map_or(STR_MAX, |r| r.saturating_add(1).min(STR_MAX));
    let piece = rest
      .char_indices()
      .nth(limit)
      .map_or(rest, |(end, _)| &rest[..end]);
    let mut request = Writer::new();
    request.tag(1).nat(room).str(piece);
    let cut = Entry::RlmQuery.evaluate(&mut request, |reader| {
      if reader.tag_of(2, "an rlm.query cut")? == 0 {
        Ok(Cut::Fits)
      } else {
        reader.count().map(Cut::At)
      }
    });
    match cut {
      Cut::At(k) => return Cut::At(at + k),
      Cut::Fits if piece.len() == rest.len() => return Cut::Fits,
      Cut::Fits => {
        at += piece.len();
        room = room.saturating_sub(u64::try_from(piece.len()).unwrap_or(u64::MAX));
        rest = &rest[piece.len()..];
      }
    }
  }
}

#[cfg(test)]
mod tests {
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

  #[test]
  fn a_long_text_cuts_in_pieces() {
    let text = "é".repeat(STR_MAX + 3);
    let all = u64::try_from(text.len()).unwrap_or(u64::MAX);
    assert_eq!(
      [cut(all, &text), cut(all - 1, &text), cut(5, &text)],
      [Cut::Fits, Cut::At(text.len() - 2), Cut::At(4)]
    );
  }
}
