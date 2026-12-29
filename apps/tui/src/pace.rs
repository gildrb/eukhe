use eukhe_bend::wire::NAT_MAX;
use eukhe_bend::Entry;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaceRate {
  pub min: usize,
  pub lag: usize,
}

impl PaceRate {
  pub const DEFAULT: PaceRate = PaceRate { min: 2, lag: 3 };
}

impl Default for PaceRate {
  fn default() -> Self {
    PaceRate::DEFAULT
  }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pace {
  recv: usize,
  shown: usize,
}

impl Pace {
  #[must_use]
  pub fn caught_up(chars: usize) -> Self {
    Pace {
      recv: chars,
      shown: chars,
    }
  }

  #[must_use]
  pub fn recv(self) -> usize {
    self.recv
  }

  #[must_use]
  pub fn shown(self) -> usize {
    self.shown
  }

  #[must_use]
  pub fn drained(self) -> bool {
    self.shown >= self.recv
  }

  pub fn frame(&mut self, rate: PaceRate, more: usize) {
    let cap = |n: usize| u64::try_from(n).map_or(NAT_MAX, |n| n.min(NAT_MAX));
    let recv = cap(self.recv);
    let shown = cap(self.shown);
    let more = cap(more).min(NAT_MAX - recv);
    let (recv, shown) = eukhe_bend::decide(
      Entry::Screen,
      |writer| {
        writer
          .tag(1)
          .nat(cap(rate.min))
          .nat(cap(rate.lag))
          .nat(recv)
          .nat(shown)
          .nat(more);
      },
      |reader| Ok((reader.count()?, reader.count()?)),
    );
    self.recv = recv;
    self.shown = shown;
  }

  pub fn shrink_to(&mut self, recv: usize) {
    self.recv = recv;
    self.shown = self.shown.min(recv);
  }
}

#[cfg(test)]
#[path = "pace_tests.rs"]
mod tests;
