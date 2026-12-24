use crate::wire::{Writer, NAT_MAX};
use crate::{Entry, Error};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
  Go { stalls: u64 },
  Stop { stalls: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
  Unread,
  Finished,
  Left,
  Unjudged,
}

impl Reading {
  pub(crate) fn tag(self) -> u32 {
    self as u32
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // the independent facts of the wire's request
pub struct Facts {
  pub driven: bool,
  pub queued: bool,
  pub acted: bool,
  pub funded: bool,
  pub progress: Progress,
  pub left: u64,
  pub reading: Reading,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
  Continue { left: u64 },
  Yield,
  Ask,
}

/// # Errors
pub fn step(facts: Facts) -> Result<Step, Error> {
  let mut request = Writer::new();
  request
    .bool(facts.driven)
    .bool(facts.queued)
    .bool(facts.acted)
    .bool(facts.funded);
  match facts.progress {
    Progress::Go { stalls } => request.tag(0).nat(stalls.min(NAT_MAX)),
    Progress::Stop { stalls } => request.tag(1).nat(stalls.min(NAT_MAX)),
  };
  request
    .nat(facts.left.min(NAT_MAX))
    .tag(facts.reading.tag());
  Entry::WorkLeft.query(&mut request, |reader| {
    Ok(match reader.tag_of(3, "a step")? {
      0 => Step::Continue {
        left: reader.nat()?,
      },
      1 => Step::Yield,
      _ => Step::Ask,
    })
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  const OPEN: Facts = Facts {
    driven: false,
    queued: false,
    acted: true,
    funded: true,
    progress: Progress::Go { stalls: 1 },
    left: 3,
    reading: Reading::Left,
  };

  #[test]
  fn the_core_reads_each_fact() {
    let steps = [
      OPEN,
      Facts {
        reading: Reading::Unread,
        ..OPEN
      },
      Facts {
        reading: Reading::Finished,
        ..OPEN
      },
      Facts {
        reading: Reading::Unjudged,
        ..OPEN
      },
      Facts {
        driven: true,
        ..OPEN
      },
      Facts {
        queued: true,
        ..OPEN
      },
      Facts {
        acted: false,
        ..OPEN
      },
      Facts {
        funded: false,
        ..OPEN
      },
      Facts {
        progress: Progress::Stop { stalls: 3 },
        ..OPEN
      },
      Facts { left: 0, ..OPEN },
      Facts {
        left: u64::MAX,
        ..OPEN
      },
    ]
    .map(|facts| step(facts).unwrap());
    assert_eq!(
      steps,
      [
        Step::Continue { left: 2 },
        Step::Ask,
        Step::Yield,
        Step::Yield,
        Step::Yield,
        Step::Yield,
        Step::Yield,
        Step::Yield,
        Step::Yield,
        Step::Yield,
        Step::Continue { left: NAT_MAX - 1 },
      ]
    );
  }
}
