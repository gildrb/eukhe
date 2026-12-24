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
mod tests {
  use super::*;

  #[test]
  fn the_guard_runs_in_the_compiled_core() {
    let mut guard = Guard::new(8);
    let fed: Vec<Option<Cut>> = [1, 2, 1, 2, 1, 2, 1, 2, 3]
      .into_iter()
      .map(|chunk| guard.feed(chunk))
      .collect();
    let cut = Some(Cut {
      chunks: 8,
      period: 2,
    });
    assert_eq!(fed, [None, None, None, None, None, None, None, cut, cut]);
  }

  #[test]
  fn the_largest_window_reads_chunks() {
    let mut guard = Guard::new(u32::MAX);
    let fed: Vec<Option<Cut>> = [7, 7, 7, 7, 7]
      .into_iter()
      .map(|chunk| guard.feed(chunk))
      .collect();
    assert_eq!(fed, [None; 5]);
  }
}
