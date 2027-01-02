use crate::rules::once::{Mode, Seen, Verdict};
use crate::wire::{Reader, WireError, Writer};
use crate::{Entry, Error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
  Write,
  Edit,
  Git,
  Job,
  Spawn,
  Queue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobCause {
  None,
  NotRepeatSafe,
  RunStopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobAction {
  Ran,
  NotRun(JobCause),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnAction {
  Reuse,
  OpenSaved,
  Create,
  Reject,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueResult {
  Aborted,
  AlreadyPlaced,
  Settled,
  NotFound,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueAction {
  Continue,
  Reject,
}

fn kind_tag(kind: Kind) -> u64 {
  match kind {
    Kind::Write => 0,
    Kind::Edit => 1,
    Kind::Git => 2,
    Kind::Job => 3,
    Kind::Spawn => 4,
    Kind::Queue => 5,
  }
}

fn mode_tag(mode: Mode) -> u64 {
  match mode {
    Mode::Resume => 0,
    Mode::Stop => 1,
  }
}

fn flag(value: bool) -> u64 {
  u64::from(value)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flag {
  No,
  Yes,
}

impl Flag {
  #[must_use]
  pub fn of(value: bool) -> Self {
    if value {
      Self::Yes
    } else {
      Self::No
    }
  }

  fn wire(self) -> u64 {
    match self {
      Self::No => 0,
      Self::Yes => 1,
    }
  }
}

/// # Errors
pub fn probe(kind: Kind, landed: bool, clean: bool) -> Result<Seen, Error> {
  let mut request = Writer::new();
  request
    .nat(0)
    .nat(kind_tag(kind))
    .nat(flag(landed))
    .nat(flag(clean));
  Entry::Owner.query(&mut request, parse_seen)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RestartFacts {
  pub stored_safe: Flag,
  pub current_safe: Flag,
  pub seen: Seen,
}

/// # Errors
pub fn restart(kind: Kind, mode: Mode, facts: RestartFacts) -> Result<Verdict, Error> {
  let mut request = Writer::new();
  request
    .nat(1)
    .nat(kind_tag(kind))
    .nat(mode_tag(mode))
    .nat(facts.stored_safe.wire())
    .nat(facts.current_safe.wire())
    .nat(flag(facts.seen == Seen::Landed))
    .nat(flag(facts.seen == Seen::Clean));
  Entry::Owner.query(&mut request, parse_verdict)
}

/// # Errors
pub fn job(mode: Mode, exit: bool) -> Result<JobAction, Error> {
  let mut request = Writer::new();
  request.nat(2).nat(mode_tag(mode)).nat(flag(exit));
  Entry::Owner.query(&mut request, |reader| {
    let action = reader.nat()?;
    let cause = reader.nat()?;
    match (action, cause) {
      (0, _) => Ok(JobAction::Ran),
      (1, 0) => Ok(JobAction::NotRun(JobCause::None)),
      (1, 1) => Ok(JobAction::NotRun(JobCause::NotRepeatSafe)),
      (1, 2) => Ok(JobAction::NotRun(JobCause::RunStopped)),
      _ => Err(WireError::malformed("a job owner action")),
    }
  })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpawnFacts {
  pub spawned: Flag,
  pub done: Flag,
  pub resident: Flag,
  pub saved: Flag,
}

/// # Errors
pub fn spawn(facts: SpawnFacts) -> Result<SpawnAction, Error> {
  let mut request = Writer::new();
  request
    .nat(3)
    .nat(facts.spawned.wire())
    .nat(facts.done.wire())
    .nat(facts.resident.wire())
    .nat(facts.saved.wire());
  Entry::Owner.query(&mut request, |reader| {
    Ok(match reader.nat()? {
      0 => SpawnAction::Reuse,
      1 => SpawnAction::OpenSaved,
      2 => SpawnAction::Create,
      _ => SpawnAction::Reject,
    })
  })
}

/// # Errors
pub fn queue(result: QueueResult) -> Result<QueueAction, Error> {
  let mut request = Writer::new();
  let tag = match result {
    QueueResult::Aborted => 0,
    QueueResult::AlreadyPlaced => 1,
    QueueResult::Settled => 2,
    QueueResult::NotFound => 3,
  };
  request.nat(4).nat(tag);
  Entry::Owner.query(&mut request, |reader| {
    Ok(match reader.nat()? {
      0 => QueueAction::Continue,
      _ => QueueAction::Reject,
    })
  })
}

fn parse_seen(reader: &mut Reader<'_>) -> Result<Seen, WireError> {
  reader.choice(
    "a probe's seen state",
    &[Seen::Dark, Seen::Landed, Seen::Clean],
  )
}

fn parse_verdict(reader: &mut Reader<'_>) -> Result<Verdict, WireError> {
  reader.choice(
    "an owner restart verdict",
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
