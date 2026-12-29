use crate::wire::{Reader, WireError};
use crate::{expect_core, Entry, Stepper};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cut {
  pub chunks: u64,
  pub period: u32,
}

#[derive(Debug)]
pub struct Guard {
  core: Stepper,
}

impl Guard {
  #[must_use]
  pub fn new(limit: u32) -> Guard {
    let opened = Stepper::open_with(
      Entry::InferGuard,
      |w| {
        w.u32(limit);
      },
      |_| Ok(()),
    );
    let (core, ()) = expect_core(Entry::InferGuard, opened);
    Guard { core }
  }

  pub fn feed(&mut self, chunk: u64) -> Option<Cut> {
    self.core.decide(
      |w| {
        w.nat(chunk);
      },
      get_cut,
    )
  }
}

fn get_cut(reader: &mut Reader<'_>) -> Result<Option<Cut>, WireError> {
  Ok(if reader.tag_of(2, "a guard's answer")? == 0 {
    None
  } else {
    Some(Cut {
      chunks: reader.nat()?,
      period: reader.u32()?,
    })
  })
}

#[cfg(test)]
#[path = "infer_guard_tests.rs"]
mod tests;
