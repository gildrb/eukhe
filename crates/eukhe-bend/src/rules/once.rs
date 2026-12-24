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
mod tests {
  use super::*;

  #[test]
  fn a_cut_effect_is_decided_by_policy_and_world() {
    let cut = || [Record::Intended, Record::Started];
    let table: Vec<(Mode, Policy, Seen, Verdict)> = [
      (Mode::Resume, Policy::Never, Seen::Dark),
      (Mode::Resume, Policy::Safe, Seen::Dark),
      (Mode::Stop, Policy::Safe, Seen::Dark),
      (Mode::Resume, Policy::Never, Seen::Landed),
      (Mode::Stop, Policy::Never, Seen::Landed),
      (Mode::Resume, Policy::Never, Seen::Clean),
      (Mode::Stop, Policy::Never, Seen::Clean),
    ]
    .into_iter()
    .map(|(mode, policy, seen)| (mode, policy, seen, restart(cut(), mode, policy, seen).1))
    .collect();
    assert_eq!(
      table,
      vec![
        (Mode::Resume, Policy::Never, Seen::Dark, Verdict::Interrupt),
        (Mode::Resume, Policy::Safe, Seen::Dark, Verdict::Launch),
        (Mode::Stop, Policy::Safe, Seen::Dark, Verdict::Interrupt),
        (Mode::Resume, Policy::Never, Seen::Landed, Verdict::Adopt),
        (Mode::Stop, Policy::Never, Seen::Landed, Verdict::Adopt),
        (Mode::Resume, Policy::Never, Seen::Clean, Verdict::Launch),
        (Mode::Stop, Policy::Never, Seen::Clean, Verdict::Abandon),
      ]
    );
  }

  #[test]
  fn every_prefix_of_a_journal_has_its_verdict() {
    let journal = [
      Record::Intended,
      Record::Started,
      Record::Finished,
      Record::Started,
      Record::Unknown,
    ];
    let seen: Vec<(Life, Verdict)> = (0..=journal.len())
      .map(|n| {
        restart(
          journal[..n].iter().copied(),
          Mode::Resume,
          Policy::Never,
          Seen::Dark,
        )
      })
      .collect();
    assert_eq!(
      seen,
      vec![
        (Life::Absent, Verdict::Skip),
        (Life::Pending, Verdict::Launch),
        (Life::Running { again: 0 }, Verdict::Interrupt),
        (Life::Ran, Verdict::Settled),
        (Life::Ran, Verdict::Settled),
        (Life::Ran, Verdict::Settled),
      ]
    );
  }

  #[test]
  fn a_keyed_effect_is_sent_again_up_to_its_cap() {
    let mut effect = Effect::of([Record::Intended, Record::Started]);
    let policy = Policy::Keyed {
      dedup: Dedup::Lasting,
      cap: 2,
    };
    let mut verdicts = Vec::new();
    for _ in 0..3 {
      let verdict = effect.restart(Mode::Resume, policy, Seen::Dark);
      verdicts.push((effect.life(), verdict));
      if verdict == Verdict::Launch {
        effect.record(Record::Started);
      }
    }
    assert_eq!(
      verdicts,
      vec![
        (Life::Running { again: 0 }, Verdict::Launch),
        (Life::Running { again: 1 }, Verdict::Launch),
        (Life::Running { again: 2 }, Verdict::Interrupt),
      ]
    );
  }

  #[test]
  fn a_keyed_effect_without_a_lasting_declaration_is_sent_once() {
    let mut effect = Effect::of([Record::Intended, Record::Started]);
    let policy = Policy::Keyed {
      dedup: Dedup::Undeclared,
      cap: 5,
    };
    assert_eq!(
      effect.restart(Mode::Resume, policy, Seen::Dark),
      Verdict::Interrupt
    );
  }

  #[test]
  fn keys_of_different_effects_differ() {
    assert_eq!(key("s1", "t:9"), "2,s13,t:9");
    assert_ne!(key("ab", "c"), key("a", "bc"));
    assert_eq!(key("séance", ""), "6,séance0,");
    assert_eq!(
      key("request", "request:0123456789abcdef:12"),
      "7,request27,request:0123456789abcdef:12"
    );
  }
}
