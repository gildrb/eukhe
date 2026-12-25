use eukhe_bend::wire::NAT_MAX;
use eukhe_bend::Entry;

/// How fast a frame reveals the backlog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaceRate {
  /// The characters each frame reveals at least (while there is a
  /// backlog).
  pub min: usize,
  /// A frame reveals `1/(1+lag)` of the backlog when that is more than
  /// `min`.
  pub lag: usize,
}

impl PaceRate {
  /// The default rate, tuned for the 16 ms frame gate: a steady stream
  /// of `R` characters a second trails by about `4R/62` characters
  /// (some 60 ms), and a burst of 400 characters shows in 19 frames
  /// (about 300 ms).
  pub const DEFAULT: PaceRate = PaceRate { min: 2, lag: 3 };
}

impl Default for PaceRate {
  fn default() -> Self {
    PaceRate::DEFAULT
  }
}

/// What arrived and what the screen shows, in characters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pace {
  recv: usize,
  shown: usize,
}

impl Pace {
  /// A pace whose `chars` characters all arrived and all show (a
  /// message the screen already holds whole when its pace starts).
  /// Outside the model, which starts every pace empty.
  #[must_use]
  pub fn caught_up(chars: usize) -> Self {
    Pace {
      recv: chars,
      shown: chars,
    }
  }

  /// The characters that arrived.
  #[must_use]
  pub fn recv(self) -> usize {
    self.recv
  }

  /// The characters the screen shows.
  #[must_use]
  pub fn shown(self) -> usize {
    self.shown
  }

  /// Whether every character that arrived shows.
  #[must_use]
  pub fn drained(self) -> bool {
    self.shown >= self.recv
  }

  /// `more` characters arrived, then the renderer draws a frame (model
  /// `Chunk{more}` then `Frame{}`): the frame reveals part of the
  /// backlog.
  ///
  /// Each count goes to the core saturated at the wire's largest Nat
  /// ([`NAT_MAX`], some 10^14): a lag or a minimum at the cap reveals as
  /// one past every backlog would (law `pace_reveal_formula`: the share
  /// `b / (1 + lag)` of a backlog `b` is 0 for every lag at least `b`), and a message
  /// never holds 10^14 characters, so `recv` and `more` stay exact.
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

  /// The text was replaced by a shorter one (a provider snapshot can
  /// shrink): the pace restarts at what still exists. Outside the
  /// model, which only grows.
  pub fn shrink_to(&mut self, recv: usize) {
    self.recv = recv;
    self.shown = self.shown.min(recv);
  }
}

#[cfg(test)]
#[path = "pace_tests.rs"]
mod tests;
