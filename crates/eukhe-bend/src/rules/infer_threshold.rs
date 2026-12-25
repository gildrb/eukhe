use crate::wire::{Reader, Writer, NAT_MAX};
use crate::Entry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
  Under,
  Background,
  Blocking,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Compaction {
  pub enabled: bool,
  pub window: u64,
  pub reserve: i64,
  pub margin: i64,
  pub keep: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range<'a> {
  pub tokens: u64,
  pub last: u64,
  pub sizes: &'a [u64],
  pub cuts: &'a [u64],
  pub full: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
  pub over: Over,
  pub cut: Option<u64>,
}

#[must_use]
#[expect(
  clippy::cast_possible_truncation,
  reason = "a float to integer cast saturates, and reads NaN as 0"
)]
pub fn whole(tokens: f64) -> i64 {
  tokens.ceil() as i64
}

fn signed(request: &mut Writer, n: i64) {
  if let Ok(up) = u64::try_from(n) {
    request.tag(0).nat(up.min(NAT_MAX))
  } else {
    request.tag(1).nat((-(n + 1)).unsigned_abs().min(NAT_MAX))
  };
}

impl Compaction {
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
