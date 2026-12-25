use crate::wire::{Writer, NAT_MAX, STR_MAX};
use crate::{Entry, Error};

/// The largest Nat the compiled core holds (2^48 - 1): forming a larger one
/// stops the process.
pub const CORE_NAT_MAX: u64 = (1 << 48) - 1;

/// Why a batch has no decision.
#[derive(Debug, thiserror::Error)]
pub enum PlanError {
  /// Under a set budget the batch's input bytes, each saturated to
  /// [`NAT_MAX`], add up past [`CORE_NAT_MAX`]: the core would name that
  /// sum in its refusal and stop the process, so it is not asked.
  #[error(
        "rlm.query batch of {calls} calls sends more input bytes than the compiled core can count ({CORE_NAT_MAX})"
    )]
  TooLarge { calls: usize },
  /// The compiled core failed (an inconsistent build).
  #[error("the compiled Bend core failed on rlm.query: {0}")]
  Core(#[from] Error),
}

/// The facts a batch of rlm.query calls is admitted on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlanFacts<'a> {
  /// The session's query calls in flight now.
  pub running: u64,
  /// The session's query concurrency cap.
  pub cap: u64,
  /// The caller's `concurrency=`; 0: as wide as allowed.
  pub width: u64,
  /// `rlm.queryBudgetBytes`; 0: no budget.
  pub budget: u64,
  /// The input bytes the session's queries already sent.
  pub used: u64,
  /// The input bytes of each call of the batch, in order.
  pub sizes: &'a [u64],
}

/// The decision on a batch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
  /// The batch runs in waves, one after another: wave `i` runs the next
  /// `waves[i]` calls of the batch at once. Every call is in one wave.
  Admit { waves: Vec<usize> },
  /// Nothing runs; the text says why (the error the caller shows).
  Refuse(String),
}

/// Where a result is cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cut {
  /// The whole text is within the limit.
  Fits,
  /// Keep the text's first bytes up to this index: a char boundary, at
  /// most the limit.
  At(usize),
}

/// The decision on the batch `facts`, from the compiled core.
///
/// # Errors
///
/// [`PlanError::TooLarge`] when a budget is set and the sizes, each
/// saturated to [`NAT_MAX`], add up past [`CORE_NAT_MAX`] (the core is not
/// called); [`PlanError::Core`] when the core fails.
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

/// Where `text` is cut under `max_bytes` UTF-8 bytes, from the compiled
/// core. The text goes to the core in pieces of at most [`STR_MAX`] chars,
/// and of at most one char more than the room left (a char takes a byte at
/// least, so a longer piece cannot fit): a piece that is cut decides the
/// cut, a piece that fits leaves the room less its bytes to the rest
/// (`rlm_query_cut_append`).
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
#[path = "rlm_query_tests.rs"]
mod tests;
