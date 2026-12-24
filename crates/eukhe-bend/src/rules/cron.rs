use crate::wire::{Reader, WireError, Writer, NAT_MAX};
use crate::Entry;

const TIME_MAX: u64 = NAT_MAX / 2;

pub use eukhe_types::cron::JobStatus as Status;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
  Once,
  Every(u64),
  Rule,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fact {
  pub status: Status,
  pub plan: Plan,
  pub next: Option<u64>,
  pub streak: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
  None,
  At(u64),
  Roll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Took {
  Keep,
  Roll(Next),
  Claim(Next),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
  Mine { running: bool },
  Theirs { dead: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Back {
  Kept,
  Interrupted { status: Status, next: Option<u64> },
  Refire,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Become {
  pub status: Status,
  pub next: Next,
  pub streak: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finished {
  Untouched,
  Ran(Become),
  Skipped(Become),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cut {
  Same,
  Cut { status: Status, next: Option<u64> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Again {
  Resumed(Become),
  Ended,
  NotRecurring,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Halt {
  Pause,
  Stop,
  Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
  Locked,
  Edited { status: Status, next: Option<u64> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Made {
  pub status: Status,
  pub next: u64,
  pub streak: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
  Read,
  Update,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
  pub key: u64,
  pub fact: Fact,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
  Held { key: Option<u64>, who: Who },
  Unheld,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pin {
  Pinned { key: Option<u64>, hit: bool },
  Unpinned,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Swept {
  pub keep: Vec<bool>,
  pub jobs: Vec<Back>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Closed {
  pub keep: Vec<bool>,
  pub jobs: Vec<Finished>,
}

fn time(ms: u64) -> u64 {
  ms.min(TIME_MAX)
}

fn put_fact(request: &mut Writer, fact: &Fact) {
  request.tag(fact.status as u32);
  match fact.plan {
    Plan::Once => request.tag(0),
    Plan::Every(ms) => request.tag(1).nat(time(ms)),
    Plan::Rule => request.tag(2),
  };
  request.optional(fact.next.map(time), Writer::nat);
  request.nat(u64::from(fact.streak));
}

fn get_status(reader: &mut Reader<'_>) -> Result<Status, WireError> {
  reader.choice(
    "a cron job status",
    &[
      Status::Active,
      Status::Paused,
      Status::Completed,
      Status::Cancelled,
    ],
  )
}

fn get_next(reader: &mut Reader<'_>) -> Result<Next, WireError> {
  Ok(match reader.tag_of(3, "a cron next run")? {
    0 => Next::None,
    1 => Next::At(reader.nat()?),
    _ => Next::Roll,
  })
}

fn get_status_next(reader: &mut Reader<'_>) -> Result<(Status, Option<u64>), WireError> {
  Ok((get_status(reader)?, reader.optional(Reader::nat)?))
}

fn get_become(reader: &mut Reader<'_>) -> Result<Become, WireError> {
  let status = get_status(reader)?;
  let next = get_next(reader)?;
  let streak = u32::try_from(reader.nat()?).unwrap_or(u32::MAX);
  Ok(Become {
    status,
    next,
    streak,
  })
}

fn get_tagged<T, P>(
  reader: &mut Reader<'_>,
  expected: &'static str,
  none: T,
  first: fn(P) -> T,
  second: fn(P) -> T,
  payload: fn(&mut Reader<'_>) -> Result<P, WireError>,
) -> Result<T, WireError> {
  let wrap = match reader.tag_of(3, expected)? {
    0 => return Ok(none),
    1 => first,
    _ => second,
  };
  Ok(wrap(payload(reader)?))
}

fn get_took(reader: &mut Reader<'_>) -> Result<Took, WireError> {
  get_tagged(
    reader,
    "a claim pass",
    Took::Keep,
    Took::Roll,
    Took::Claim,
    get_next,
  )
}

fn get_finished(reader: &mut Reader<'_>) -> Result<Finished, WireError> {
  get_tagged(
    reader,
    "a finish step",
    Finished::Untouched,
    Finished::Ran,
    Finished::Skipped,
    get_become,
  )
}

fn get_cut(reader: &mut Reader<'_>) -> Result<Cut, WireError> {
  if reader.tag_of(2, "a cancel")? == 0 {
    return Ok(Cut::Same);
  }
  let (status, next) = get_status_next(reader)?;
  Ok(Cut::Cut { status, next })
}

#[must_use]
pub fn take(fact: &Fact, claimed: bool, due: u64, now: u64) -> Took {
  let mut request = Writer::new();
  request.tag(0);
  put_fact(&mut request, fact);
  request.bool(claimed).nat(time(due)).nat(time(now));
  Entry::Cron.evaluate(&mut request, get_took)
}

#[must_use]
pub fn cancel(fact: &Fact) -> Cut {
  let mut request = Writer::new();
  request.tag(4);
  put_fact(&mut request, fact);
  Entry::Cron.evaluate(&mut request, get_cut)
}

#[must_use]
pub fn resume(fact: &Fact, now: u64) -> Again {
  let mut request = Writer::new();
  request.tag(5);
  put_fact(&mut request, fact);
  request.nat(time(now));
  Entry::Cron.evaluate(&mut request, |reader| {
    Ok(match reader.tag_of(3, "a resume")? {
      0 => Again::Resumed(get_become(reader)?),
      1 => Again::Ended,
      _ => Again::NotRecurring,
    })
  })
}

#[must_use]
pub fn halt(fact: &Fact, how: Halt) -> Cut {
  let mut request = Writer::new();
  request.tag(6);
  put_fact(&mut request, fact);
  request.tag(how as u32);
  Entry::Cron.evaluate(&mut request, get_cut)
}

#[must_use]
pub fn edit(fact: &Fact, first: Option<u64>) -> Edit {
  let mut request = Writer::new();
  request.tag(7);
  put_fact(&mut request, fact);
  request.optional(first.map(time), Writer::nat);
  Entry::Cron.evaluate(&mut request, |reader| {
    if reader.tag_of(2, "an edit")? == 0 {
      return Ok(Edit::Locked);
    }
    let (status, next) = get_status_next(reader)?;
    Ok(Edit::Edited { status, next })
  })
}

#[must_use]
pub fn make(first: u64) -> Made {
  let mut request = Writer::new();
  request.tag(8).nat(time(first));
  Entry::Cron.evaluate(&mut request, |reader| {
    let status = get_status(reader)?;
    let next = reader.nat()?;
    let streak = u32::try_from(reader.nat()?).unwrap_or(u32::MAX);
    Ok(Made {
      status,
      next,
      streak,
    })
  })
}

#[must_use]
pub fn moves_aside(reading: Reading) -> bool {
  let mut request = Writer::new();
  request.tag(9).bool(match reading {
    Reading::Read => false,
    Reading::Update => true,
  });
  Entry::Cron.evaluate(&mut request, crate::wire::read_bool)
}

fn put_slots(request: &mut Writer, slots: &[Slot]) {
  request.list(slots, |w, slot| {
    w.nat(slot.key);
    put_fact(w, &slot.fact);
  });
}

#[must_use]
pub fn take_all(slots: &[Slot], claims: &[Option<u64>], due: u64, now: u64) -> Vec<Took> {
  let mut request = Writer::new();
  request.tag(0);
  put_slots(&mut request, slots);
  request.list(claims, |w, key| {
    w.optional(*key, Writer::nat);
  });
  request.nat(time(due)).nat(time(now));
  Entry::CronFile.evaluate(&mut request, |reader| reader.list(get_took))
}

#[must_use]
pub fn recover_all(slots: &[Slot], claims: &[Hold]) -> Swept {
  let mut request = Writer::new();
  request.tag(1);
  put_slots(&mut request, slots);
  request.list(claims, |w, claim| match claim {
    Hold::Held { key, who } => {
      w.tag(0);
      w.optional(*key, Writer::nat);
      match who {
        Who::Mine { running } => w.tag(0).bool(*running),
        Who::Theirs { dead } => w.tag(1).bool(*dead),
      };
    }
    Hold::Unheld => {
      w.tag(1);
    }
  });
  Entry::CronFile.evaluate(&mut request, |reader| {
    let keep = reader.list(Reader::bool)?;
    let jobs = reader.list(|reader| {
      Ok(match reader.tag_of(3, "a recovery")? {
        0 => Back::Kept,
        1 => {
          let (status, next) = get_status_next(reader)?;
          Back::Interrupted { status, next }
        }
        _ => Back::Refire,
      })
    })?;
    Ok(Swept { keep, jobs })
  })
}

#[must_use]
pub fn finish_all(slots: &[Slot], claims: &[Pin], ran: bool, failed: bool, now: u64) -> Closed {
  let mut request = Writer::new();
  request.tag(2);
  put_slots(&mut request, slots);
  request.list(claims, |w, claim| match claim {
    Pin::Pinned { key, hit } => {
      w.tag(0);
      w.optional(*key, Writer::nat);
      w.bool(*hit);
    }
    Pin::Unpinned => {
      w.tag(1);
    }
  });
  request.bool(ran).bool(failed).nat(time(now));
  Entry::CronFile.evaluate(&mut request, |reader| {
    let keep = reader.list(Reader::bool)?;
    let jobs = reader.list(get_finished)?;
    Ok(Closed { keep, jobs })
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_cron_decisions_come_from_the_compiled_core() {
    let every = Fact {
      status: Status::Active,
      plan: Plan::Every(600_000),
      next: Some(1_000),
      streak: 3,
    };
    let paused = Fact {
      status: Status::Paused,
      next: None,
      ..every
    };
    let done = Fact {
      status: Status::Completed,
      ..every
    };
    assert_eq!(
      (
        take(&every, false, 1_000, 1_000),
        cancel(&every),
        resume(&every, 9),
        (
          halt(&every, Halt::Pause),
          halt(&done, Halt::Stop),
          halt(&done, Halt::Delete)
        ),
        (edit(&paused, Some(5_000)), edit(&done, None)),
        make(7_000),
        (moves_aside(Reading::Read), moves_aside(Reading::Update)),
      ),
      (
        Took::Claim(Next::At(601_000)),
        Cut::Cut {
          status: Status::Cancelled,
          next: None,
        },
        Again::Resumed(Become {
          status: Status::Active,
          next: Next::At(600_009),
          streak: 0,
        }),
        (
          Cut::Cut {
            status: Status::Paused,
            next: None,
          },
          Cut::Same,
          Cut::Cut {
            status: Status::Cancelled,
            next: None,
          },
        ),
        (
          Edit::Edited {
            status: Status::Paused,
            next: None,
          },
          Edit::Locked,
        ),
        Made {
          status: Status::Active,
          next: 7_000,
          streak: 0,
        },
        (false, true),
      )
    );
  }

  #[test]
  fn the_cron_file_passes_come_from_the_compiled_core() {
    let every = Fact {
      status: Status::Active,
      plan: Plan::Every(600_000),
      next: Some(1_000),
      streak: 3,
    };
    let slots = [
      Slot {
        key: 0,
        fact: every,
      },
      Slot {
        key: 1,
        fact: every,
      },
    ];
    assert_eq!(
      (
        take_all(&slots, &[Some(1)], 1_000, 1_000),
        recover_all(
          &slots,
          &[
            Hold::Held {
              key: Some(0),
              who: Who::Theirs { dead: true },
            },
            Hold::Held {
              key: Some(1),
              who: Who::Theirs { dead: false },
            },
            Hold::Unheld,
          ],
        ),
        finish_all(
          &slots,
          &[
            Pin::Pinned {
              key: Some(0),
              hit: false,
            },
            Pin::Pinned {
              key: Some(1),
              hit: true,
            },
          ],
          true,
          true,
          5_000,
        ),
      ),
      (
        vec![
          Took::Claim(Next::At(601_000)),
          Took::Roll(Next::At(601_000))
        ],
        Swept {
          keep: vec![false, true, true],
          jobs: vec![
            Back::Interrupted {
              status: Status::Active,
              next: Some(1_000),
            },
            Back::Kept,
          ],
        },
        Closed {
          keep: vec![true, false],
          jobs: vec![
            Finished::Untouched,
            Finished::Ran(Become {
              status: Status::Active,
              next: Next::At(965_000),
              streak: 4,
            }),
          ],
        },
      )
    );
  }

  #[test]
  fn a_recovered_one_shot_is_fired_again() {
    let once = Fact {
      status: Status::Active,
      plan: Plan::Once,
      next: None,
      streak: 0,
    };
    assert_eq!(
      recover_all(
        &[Slot { key: 0, fact: once }],
        &[Hold::Held {
          key: Some(0),
          who: Who::Mine { running: false },
        }],
      ),
      Swept {
        keep: vec![false],
        jobs: vec![Back::Refire],
      }
    );
  }
}
