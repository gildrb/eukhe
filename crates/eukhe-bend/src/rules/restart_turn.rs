use crate::wire::{WireError, Writer};
use crate::Entry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prior {
  Clear,
  Unsettled,
  Ended,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reopened {
  Continue { n: u64 },
  End { n: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GaveUp {
  Relaunch,
  Retire,
}

#[must_use]
pub fn reopened(made: u64) -> Reopened {
  Entry::RestartTurn.evaluate(Writer::new().nat(0).nat(made), |reader| {
    let tag = reader.tag_of(2, "what follows a reopen")?;
    let n = reader.nat()?;
    Ok(if tag == 0 {
      Reopened::Continue { n }
    } else {
      Reopened::End { n }
    })
  })
}

#[must_use]
pub fn gave_up(prior: Prior) -> GaveUp {
  let tag = prior as u64 + 1;
  Entry::RestartTurn.evaluate(Writer::new().nat(tag), |reader| {
    match reader.tag_of(4, "what follows a give-up")? {
      2 => Ok(GaveUp::Relaunch),
      3 => Ok(GaveUp::Retire),
      _continue_or_end => Err(WireError::malformed("a give-up answer")),
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_core_continues_three_times_then_ends() {
    assert_eq!(
      (0..5).map(reopened).collect::<Vec<_>>(),
      [
        Reopened::Continue { n: 1 },
        Reopened::Continue { n: 2 },
        Reopened::Continue { n: 3 },
        Reopened::End { n: 3 },
        Reopened::End { n: 4 },
      ]
    );
    assert_eq!(
      [Prior::Clear, Prior::Unsettled, Prior::Ended].map(gave_up),
      [GaveUp::Relaunch, GaveUp::Retire, GaveUp::Retire]
    );
  }
}
