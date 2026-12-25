use crate::wire::{Reader, Writer, NAT_MAX};
use crate::Entry;

/// The threshold a request compacts at (`Over`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
  /// None: no compaction.
  Under,
  /// The background threshold: compaction runs beside the request.
  Background,
  /// The blocking threshold: the request waits for compaction.
  Blocking,
}

/// The compaction policy as the decision reads it, in whole tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Compaction {
  /// Automatic compaction is on.
  pub enabled: bool,
  /// The model's context window; 0: unknown.
  pub window: u64,
  /// The room kept free for the answer: the limit is `window - reserve`.
  pub reserve: i64,
  /// How far below the limit background compaction starts; a margin
  /// that is not positive never starts it.
  pub margin: i64,
  /// The most tokens a compaction keeps (`keepRecentTokens`).
  pub keep: u64,
}

/// The transcript after the compaction head, as the cut reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range<'a> {
  /// The request's tokens: it blocks past the window, and a compaction
  /// cuts them down to the target.
  pub tokens: u64,
  /// The tokens the last turn since the head reached (its request and
  /// answer, as the provider counted them): the thresholds read them.
  /// 0 reads no turn: none since the head, or a later request of the
  /// same run (a turn compacts once it ended).
  pub last: u64,
  /// The entries' tokens, newest first.
  pub sizes: &'a [u64],
  /// The numbers of newest entries a cut may keep (`k`: the cut keeps
  /// the `k` newest entries), in any order.
  pub cuts: &'a [u64],
  /// A cut keeping `k` entries leaves something to summarize when
  /// `k < full`: the oldest entry with a message is the `full`-th
  /// newest (0: no entry has one).
  pub full: u64,
}

/// The decision for one context (`Plan`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
  /// The threshold the context compacts at.
  pub over: Over,
  /// How many of the newest entries a compaction keeps; `None`: no cut.
  pub cut: Option<u64>,
}

/// A token count of the policy in whole tokens: rounded up, NaN as 0,
/// saturated at the ends of `i64`. A context of whole tokens is compared
/// strictly with the policy's thresholds (`tokens > window - reserve`,
/// `tokens > window - reserve - margin`), so a reserve rounded up decides
/// exactly as itself, and so does a margin when the reserve is whole.
#[must_use]
#[expect(
  clippy::cast_possible_truncation,
  reason = "a float to integer cast saturates, and reads NaN as 0"
)]
pub fn whole(tokens: f64) -> i64 {
  tokens.ceil() as i64
}

/// A whole number on the wire (`Z`): 0 then n for n, 1 then n for -(1+n);
/// magnitudes past [`NAT_MAX`] saturate (no context reaches 10^14 tokens).
fn signed(request: &mut Writer, n: i64) {
  if let Ok(up) = u64::try_from(n) {
    request.tag(0).nat(up.min(NAT_MAX))
  } else {
    request.tag(1).nat((-(n + 1)).unsigned_abs().min(NAT_MAX))
  };
}

impl Compaction {
  /// The threshold `range` compacts at and where a compaction cuts it
  /// (`plan`).
  #[must_use]
  pub fn plan(self, range: &Range<'_>) -> Plan {
    let mut request = Writer::new();
    request
      .bool(self.enabled)
      .nat(range.tokens.min(NAT_MAX))
      .nat(range.last.min(NAT_MAX))
      .nat(self.window.min(NAT_MAX));
    signed(&mut request, self.reserve);
    signed(&mut request, self.margin);
    request
      .nat(self.keep.min(NAT_MAX))
      .nat(range.full.min(NAT_MAX))
      .count(range.sizes.len());
    for size in range.sizes {
      request.nat((*size).min(NAT_MAX));
    }
    request.list(range.cuts, |w, cut| {
      w.nat((*cut).min(NAT_MAX));
    });
    Entry::InferThreshold.evaluate(&mut request, |reader| {
      let over = reader.choice(
        "a compaction threshold",
        &[Over::Under, Over::Background, Over::Blocking],
      )?;
      let cut = reader.optional(Reader::nat)?;
      Ok(Plan { over, cut })
    })
  }
}

#[cfg(test)]
#[path = "infer_threshold_tests.rs"]
mod tests;
