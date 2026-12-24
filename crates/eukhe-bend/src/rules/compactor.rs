use crate::wire::{saturate, Reader, Writer};
use crate::{Entry, WireError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line {
  left: u64,
  made: u64,
  best: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fin {
  Whole,
  CutReply,
  CutBest,
  CutInput,
  Lost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
  Ends { calls: u64, fin: Fin },
  Asks(Line),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
  Erred,
  Says(usize),
}

#[must_use]
pub fn open(tries: usize) -> Next {
  Entry::Compactor.evaluate(Writer::new().tag(0).nat(saturate(tries)), next_of)
}

impl Line {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pend {
  Made,
  Owed(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
  Built,
  Failed,
  Disk,
  Stopped,
}

impl Pend {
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
        _ => Pend::Owed(reader.u32()?),
      })
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_compactor_decisions_come_from_the_compiled_core() {
    let Next::Asks(line) = open(5) else {
      panic!("a line of 5 tries asks");
    };
    let Next::Asks(follow_up) = line.read(512, Reply::Says(700)) else {
      panic!("an over-long first reply asks again");
    };
    assert_eq!(
      (
        follow_up,
        follow_up.read(512, Reply::Says(512)),
        follow_up.read(512, Reply::Erred),
        Pend::Owed(0).after(Outcome::Failed),
        Pend::Owed(2).after(Outcome::Disk),
      ),
      (
        Line {
          left: 4,
          made: 1,
          best: Some(700)
        },
        Next::Ends {
          calls: 2,
          fin: Fin::Whole
        },
        Next::Ends {
          calls: 2,
          fin: Fin::Lost
        },
        Pend::Made,
        Pend::Owed(2),
      )
    );
  }
}
