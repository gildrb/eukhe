use crate::wire::{WireError, Writer, NAT_MAX};
use crate::{Entry, Error};

pub struct Checkpoint {
  pub original: u64,
  pub replacement: u64,
  pub allowance: u64,
  pub preserves: bool,
  pub omissions_marked: bool,
}

pub struct Observation {
  pub cancelled: bool,
  pub expired: bool,
  pub automatic: bool,
  pub checkpoint: Option<Checkpoint>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
  Cancel,
  Proceed,
  Recover,
  Fail,
}

impl TryFrom<Observation> for Decision {
  type Error = Error;

  fn try_from(observation: Observation) -> Result<Self, Error> {
    let mut request = Writer::new();
    request
      .bool(observation.cancelled)
      .bool(observation.expired)
      .bool(observation.automatic);
    let checkpoint = match observation.checkpoint {
      Some(p) => {
        for value in [p.original, p.replacement, p.allowance] {
          if value > NAT_MAX {
            return Err(WireError::NatTooLarge(value).into());
          }
        }
        Some(p)
      }
      None => None,
    };
    request.optional(checkpoint, |writer, p| {
      writer
        .nat(p.original)
        .nat(p.replacement)
        .nat(p.allowance)
        .bool(p.preserves)
        .bool(p.omissions_marked)
    });
    Entry::CompactDeadline.query(&mut request, |reader| {
      reader.choice(
        "a compaction deadline decision",
        &[Self::Cancel, Self::Proceed, Self::Recover, Self::Fail],
      )
    })
  }
}
