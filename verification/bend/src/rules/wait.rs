use crate::wire::{Reader, WireError};
use crate::{expect_core, Entry, Stepper};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Ready {
  pub work: bool,
  pub cancel: bool,
  pub deadline: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
  Work,
  Cancel,
  Deadline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deadline {
  Never,
  Set,
}

#[derive(Debug)]
pub struct Wait {
  stepper: Stepper,
}

impl Wait {
  #[must_use]
  pub fn open(deadline: Deadline) -> (Self, Option<End>) {
    let opened = Stepper::open_with(
      Entry::WaitRace,
      |w| match deadline {
        Deadline::Never => {
          w.none();
        }
        Deadline::Set => {
          w.some().nat(1);
        }
      },
      get_end,
    );
    let (stepper, end) = expect_core(Entry::WaitRace, opened);
    (Wait { stepper }, end)
  }

  pub fn poll(&mut self, ready: Ready) -> Option<End> {
    self.stepper.decide(
      |w| {
        w.bool(ready.work).bool(ready.cancel).bool(ready.deadline);
      },
      get_end,
    )
  }
}

fn get_end(r: &mut Reader<'_>) -> Result<Option<End>, WireError> {
  r.optional(|r| r.choice("a race's end", &[End::Work, End::Deadline, End::Cancel]))
}

#[cfg(test)]
#[path = "wait_tests.rs"]
mod tests;
