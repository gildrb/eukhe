use crate::wire::{reject_error, Reader, WireError, Writer};
use crate::{call, expect_core, Entry, Stepper};

/// How the run of an effect comes back after a restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
  /// The run goes on.
  Resume,
  /// The run was ended: nothing of it starts any more.
  Stop,
}

/// What the target of a keyed effect declares of a repeat of its
/// idempotency key: a declaration the principal or the target's operator
/// made, never one a model or a generic tool wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dedup {
  /// No such declaration, or one that drops a repeat only within a
  /// window (only the harness's own clock could tell that a relaunch
  /// falls inside it): a repeat may take hold again.
  Undeclared,
  /// Every repeat of the key is dropped, whenever it comes.
  Lasting,
}

/// What a second launch of an effect would do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
  /// It may change state and nothing drops a repeat: it is never
  /// launched twice.
  Never,
  /// A repeat leaves the world as one run does (a read, a write of a
  /// known content): it may run again.
  Safe,
  /// Every launch carries its idempotency key ([`key`]); it is sent again
  /// under it only when its target's declaration `dedup` is
  /// [`Dedup::Lasting`], at most `cap` more times
  /// (`once_undeduped_sends_once`, `once_keyed_sends_capped`).
  Keyed { dedup: Dedup, cap: u32 },
}

/// What the world shows of a started effect at a restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
  /// Nothing can be asked, or the answer is unclear.
  Dark,
  /// Its effect is there.
  Landed,
  /// Its effect is certainly not there, and its launcher is dead: it can
  /// never land.
  Clean,
}

/// A record of an effect's journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Record {
  /// Written before anything of the effect happens.
  Intended,
  /// Written before each launch.
  Started,
  /// Written after the effect ended, with its result.
  Finished,
  /// A restart could not tell whether it ran: treated as not run.
  Unknown,
  /// A restart knows it never ran: reported not started.
  Unstarted,
}

/// An effect as its journal tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Life {
  /// No record.
  Absent,
  /// Intended, never launched.
  Pending,
  /// Launched `1 + again` times, no end on record.
  Running { again: u64 },
  /// Finished.
  Ran,
  /// Settled unknown: treated as not run.
  Lost,
  /// Settled unstarted.
  Void,
}

/// What a restart does with an effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
  /// No record of it: nothing to do.
  Skip,
  /// Journal [`Record::Started`], then run it (a first launch, or one
  /// more).
  Launch,
  /// Journal [`Record::Finished`]: it ran; its effect in the world is its
  /// result.
  Adopt,
  /// Journal [`Record::Unknown`]: treat it as not run (never run it,
  /// never report it done) and list it once in its run's end-of-run
  /// report; the run goes on, nobody is asked.
  Interrupt,
  /// Journal [`Record::Unstarted`]: report it not started; never run it.
  Abandon,
  /// It ended before: report what the journal says; never run it.
  Settled,
}

/// One effect, its life kept in the compiled core.
#[derive(Debug)]
pub struct Effect {
  stepper: Stepper,
  life: Life,
}

impl Effect {
  /// An effect with no record yet.
  #[must_use]
  pub fn open() -> Effect {
    let opened = Stepper::open_with(Entry::Once, |_| {}, get_life);
    let (stepper, life) = expect_core(Entry::Once, opened);
    Effect { stepper, life }
  }

  /// The effect whose journal holds `records`, in order.
  #[must_use]
  pub fn of(records: impl IntoIterator<Item = Record>) -> Effect {
    let mut effect = Effect::open();
    for record in records {
      effect.record(record);
    }
    effect
  }

  /// The next record of the journal: the life after it.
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

  /// The life the records read so far tell.
  #[must_use]
  pub fn life(&self) -> Life {
    self.life
  }

  /// What a restart of the effect's run (`mode`) does with it, the effect
  /// of `policy`, the world showing `seen`. The caller journals the
  /// record the verdict names (through [`Effect::record`], and durably)
  /// before it acts on it.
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

/// What a restart of a run (`mode`) does with the effect whose journal
/// holds `records`, in order: its life and the verdict.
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

/// The idempotency key every send of the effect `id` of `scope` (its
/// session) carries: the scope, then the id, each spelled with its length
/// in chars, so two effects never share a key.
#[must_use]
pub fn key(scope: &str, id: &str) -> String {
  expect_core(Entry::Once, key_call(scope, id))
}

fn key_call(scope: &str, id: &str) -> Result<String, crate::Error> {
  let request = Writer::new().str(scope).str(id).finish()?;
  let reply = call(Entry::Once, &request)?;
  // The reply is the key as text (not a wire value), or the error form.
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
    // `tag_of` answers a tag below 6: this is 5.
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
