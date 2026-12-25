use crate::wire::{saturate, Reader, Writer};
use crate::{Entry, WireError};

/// A line being written (`Lst`): the calls it may still make, the calls it
/// made, and the length of the shortest reply so far (each follow-up must
/// be shorter).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line {
  left: u64,
  made: u64,
  best: Option<u64>,
}

/// How a line ends (`Fin`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fin {
  /// The reply just read is the line.
  Whole,
  /// The reply just read, cut to the node's size (the last try).
  CutReply,
  /// The shortest reply before it, cut to the node's size.
  CutBest,
  /// The node's input, cut to the node's size.
  CutInput,
  /// The call failed (a provider error).
  Lost,
}

/// What a line does next (`Next`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
  /// The line ends after `calls` model calls.
  Ends { calls: u64, fin: Fin },
  /// The next model call goes; the reply just read is the shortest.
  Asks(Line),
}

/// One reply of the model, as the line reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
  /// The call failed: a provider error, or a reply that stopped with one.
  Erred,
  /// The reply's text (thinking dropped, trimmed) has this many bytes.
  Says(usize),
}

/// A line of at most `tries` model calls (`line.open`).
#[must_use]
pub fn open(tries: usize) -> Next {
  Entry::Compactor.evaluate(Writer::new().tag(0).nat(saturate(tries)), next_of)
}

impl Line {
  /// The decision on one reply to a line of `node`-byte lines
  /// (`line.step`).
  #[must_use]
  pub fn read(self, node: usize, reply: Reply) -> Next {
    let mut request = Writer::new();
    request
      .tag(1)
      .nat(self.left)
      .nat(self.made)
      .nat(saturate(node));
    request.optional(self.best, Writer::nat);
    match reply {
      Reply::Erred => request.tag(0),
      Reply::Says(len) => request.tag(1).nat(saturate(len)),
    };
    Entry::Compactor.evaluate(&mut request, next_of)
  }
}

fn next_of(reader: &mut Reader<'_>) -> Result<Next, WireError> {
  // `tag_of` answers a tag below 2: 0 the line ends, 1 the next call goes.
  Ok(if reader.tag_of(2, "a line's next step")? == 0 {
    let calls = reader.nat()?;
    let fin = reader.choice(
      "how a line ends",
      &[
        Fin::Whole,
        Fin::CutReply,
        Fin::CutBest,
        Fin::CutInput,
        Fin::Lost,
      ],
    )?;
    Next::Ends { calls, fin }
  } else {
    let left = reader.nat()?;
    let made = reader.nat()?;
    let best = reader.optional(Reader::nat)?;
    Next::Asks(Line { left, made, best })
  })
}

/// A node of the view, as the failure cap counts it (`Pend`): built, or
/// owing its line with the failed calls it has left before the cap builds
/// it from its input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pend {
  Made,
  Owed(u32),
}

/// How a call of a node ended (`Outcome`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
  /// Its line was saved.
  Built,
  /// The model call failed: a provider error, or past its deadline.
  Failed,
  /// The disk failed: the node's input could not be read, or a line not
  /// saved.
  Disk,
  /// A waiting turn stopped it.
  Stopped,
}

impl Pend {
  /// The node after one of its calls ended with `outcome` (`Pend.after`).
  #[must_use]
  pub fn after(self, outcome: Outcome) -> Pend {
    let mut request = Writer::new();
    request.tag(2);
    match self {
      Pend::Made => request.tag(0),
      Pend::Owed(left) => request.tag(1).nat(u64::from(left)),
    };
    request.tag(outcome as u32);
    Entry::Compactor.evaluate(&mut request, |reader| {
      Ok(match reader.tag_of(2, "a pending node")? {
        0 => Pend::Made,
        // `tag_of` answers a tag below 2: this is 1.
        _ => Pend::Owed(reader.u32()?),
      })
    })
  }
}

#[cfg(test)]
#[path = "compactor_tests.rs"]
mod tests;
