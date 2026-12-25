use crate::wire::{reject_error, Reader, WireError, Writer};
use crate::{call, expect_core, Entry, Stepper};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
  Resume,
  Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dedup {
  Undeclared,
  Lasting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
  Never,
  Safe,
  Keyed { dedup: Dedup, cap: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
  Dark,
  Landed,
  Clean,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Record {
  Intended,
  Started,
  Finished,
  Unknown,
  Unstarted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Life {
  Absent,
  Pending,
  Running { again: u64 },
  Ran,
  Lost,
  Void,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
  Skip,
  Launch,
  Adopt,
  Interrupt,
  Abandon,
  Settled,
}

#[derive(Debug)]
pub struct Effect {
  stepper: Stepper,
  life: Life,
}

impl Effect {
  #[must_use]
  pub fn open() -> Effect {
    let opened = Stepper::open_with(Entry::Once, |_| {}, get_life);
    let (stepper, life) = expect_core(Entry::Once, opened);
    Effect { stepper, life }
  }

  #[must_use]
  pub fn of(records: impl IntoIterator<Item = Record>) -> Effect {
    let mut effect = Effect::open();
    for record in records {
      effect.record(record);
    }
    effect
  }

  pub fn record(&mut self, record: Record) -> Life {
    let tag = record as u32;
    self.life = self.stepper.decide(
      |w| {
        w.tag(0).tag(tag);
      },
      get_life,
    );
    self.life
  }

  #[must_use]
  pub fn life(&self) -> Life {
    self.life
  }

  pub fn restart(&mut self, mode: Mode, policy: Policy, seen: Seen) -> Verdict {
    self.stepper.decide(
      |w| {
        w.tag(1).tag(mode as u32);
        match policy {
          Policy::Never => {
            w.tag(0);
          }
          Policy::Safe => {
            w.tag(1);
          }
          Policy::Keyed { dedup, cap } => {
            w.tag(2).nat(u64::from(cap)).tag(dedup as u32);
          }
        }
        w.tag(seen as u32);
      },
      get_verdict,
    )
  }
}

#[must_use]
pub fn restart(
  records: impl IntoIterator<Item = Record>,
  mode: Mode,
  policy: Policy,
  seen: Seen,
) -> (Life, Verdict) {
  let mut effect = Effect::of(records);
  let life = effect.life();
  (life, effect.restart(mode, policy, seen))
}

#[must_use]
pub fn key(scope: &str, id: &str) -> String {
  expect_core(Entry::Once, key_call(scope, id))
}

fn key_call(scope: &str, id: &str) -> Result<String, crate::Error> {
  let request = Writer::new().str(scope).str(id).finish()?;
  let reply = call(Entry::Once, &request)?;
  reject_error(&reply)?;
  Ok(reply)
}

fn get_life(r: &mut Reader<'_>) -> Result<Life, WireError> {
  Ok(match r.tag_of(6, "a life")? {
    0 => Life::Absent,
    1 => Life::Pending,
    2 => Life::Running { again: r.nat()? },
    3 => Life::Ran,
    4 => Life::Lost,
    _ => Life::Void,
  })
}

fn get_verdict(r: &mut Reader<'_>) -> Result<Verdict, WireError> {
  r.choice(
    "a verdict",
    &[
      Verdict::Skip,
      Verdict::Launch,
      Verdict::Adopt,
      Verdict::Interrupt,
      Verdict::Abandon,
      Verdict::Settled,
    ],
  )
}

#[cfg(test)]
#[path = "once_tests.rs"]
mod tests;
