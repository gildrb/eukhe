use eukhe_bend::wire::{Writer, NAT_MAX};
use eukhe_bend::Entry;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Prior {
  pub(crate) stalls: u64,
  pub(crate) work: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Last {
  pub(crate) same_run: bool,
  pub(crate) stalls: u64,
  pub(crate) work: u64,
}

pub(crate) fn compared(last: Option<Last>) -> Option<Prior> {
  let mut request = Writer::new();
  request.optional(last, |writer, last| {
    writer
      .bool(last.same_run)
      .nat(last.stalls.min(NAT_MAX))
      .nat(last.work.min(NAT_MAX))
  });
  Entry::Work.evaluate(&mut request, |reader| {
    reader.optional(|reader| {
      Ok(Prior {
        stalls: reader.nat()?,
        work: reader.nat()?,
      })
    })
  })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stall {
  Go { stalls: u64 },
  Stop { stalls: u64 },
  Steer { stalls: u64 },
}

impl Stall {
  pub(crate) fn stalls(self) -> u64 {
    {
      let (Self::Go { stalls } | Self::Stop { stalls } | Self::Steer { stalls }) = self;
      stalls
    }
  }
}

pub(crate) fn stall_check(cap: u64, prior: Option<Prior>, work: u64) -> Stall {
  let mut request = Writer::new();
  request.nat(NAT_MAX).nat(cap.min(NAT_MAX));
  request.optional(prior, |writer, prior| {
    writer
      .nat(prior.stalls.min(NAT_MAX))
      .nat(prior.work.min(NAT_MAX))
  });
  request.nat(work.min(NAT_MAX));
  Entry::Progress.evaluate(&mut request, |reader| {
    let tag = reader.tag_of(3, "a run check")?;
    let stalls = reader.nat()?;
    Ok(match tag {
      0 => Stall::Go { stalls },
      1 => Stall::Stop { stalls },
      _ => Stall::Steer { stalls },
    })
  })
}
