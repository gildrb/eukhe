use crate::wire::{Reader, WireError, Writer, NAT_MAX};
use crate::{Entry, Error};

pub use eukhe_types::acceptance::CheckVerdict as Verdict;

fn read_verdict(reader: &mut Reader<'_>) -> Result<Verdict, WireError> {
  reader.choice(
    "a verdict",
    &[
      Verdict::Confirmed,
      Verdict::Refuted,
      Verdict::Broken,
      Verdict::Unjudged,
    ],
  )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evidence {
  Exited(u64),
  NoStatus,
  TimedOut,
  SpawnFailed,
  Cancelled,
}

impl Evidence {
  fn write(self, request: &mut Writer) {
    match self {
      Evidence::Exited(code) => request.tag(0).nat(code.min(NAT_MAX)),
      Evidence::NoStatus => request.tag(1),
      Evidence::TimedOut => request.tag(2),
      Evidence::SpawnFailed => request.tag(3),
      Evidence::Cancelled => request.tag(4),
    };
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
  Yes,
  No,
  Unreadable,
  Unavailable,
  Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
  Open,
  Judged { verdict: Verdict, at: u64 },
}

impl Slot {
  fn write(self, request: &mut Writer) {
    match self {
      Slot::Open => request.tag(0),
      Slot::Judged { verdict, at } => request.tag(1).tag(verdict as u32).nat(at.min(NAT_MAX)),
    };
  }

  fn read(reader: &mut Reader<'_>) -> Result<Self, WireError> {
    Ok(match reader.tag_of(2, "a slot")? {
      0 => Slot::Open,
      _ => Slot::Judged {
        verdict: read_verdict(reader)?,
        at: reader.nat()?,
      },
    })
  }
}

pub(crate) fn write_slots(request: &mut Writer, slots: &[Slot]) {
  request.list(slots, |w, slot| {
    slot.write(w);
  });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actor {
  Owner,
  Worker,
  Verifier,
}

impl Actor {
  pub(crate) fn tag(self) -> u32 {
    self as u32
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
  Assign {
    checks: u64,
  },
  Claim,
  Record {
    revision: u64,
    index: u64,
    verdict: Verdict,
    at: u64,
  },
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Acceptance {
  pub revision: u64,
  pub slots: Vec<Slot>,
  pub claimed: bool,
  pub tries: u64,
}

impl Acceptance {
  fn write(&self, request: &mut Writer) {
    request.nat(self.revision.min(NAT_MAX));
    write_slots(request, &self.slots);
    request.bool(self.claimed).nat(self.tries.min(NAT_MAX));
  }

  fn read(reader: &mut Reader<'_>) -> Result<Self, WireError> {
    let revision = reader.nat()?;
    let slots = reader.list(Slot::read)?;
    Ok(Acceptance {
      revision,
      slots,
      claimed: reader.bool()?,
      tries: reader.nat()?,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Label {
  Verified,
  Failed,
  Unverified,
  Passed,
}

impl Label {
  pub(super) fn tag(self) -> u32 {
    self as u32
  }

  pub(super) fn read(reader: &mut Reader<'_>) -> Result<Self, WireError> {
    reader.choice(
      "a label",
      &[Self::Verified, Self::Failed, Self::Unverified, Self::Passed],
    )
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
  Rest,
  Run { index: u64 },
  Return,
  End(Label),
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DefaultFacts {
  pub assigned: bool,
  pub changed: bool,
  pub trusted: bool,
  pub discovered: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Defaults {
  Keep,
  Intent,
  Test,
}

/// # Errors
pub fn defaults(facts: DefaultFacts) -> Result<Defaults, Error> {
  let mut request = Writer::new();
  request
    .bool(facts.assigned)
    .bool(facts.changed)
    .bool(facts.trusted)
    .bool(facts.discovered);
  Entry::VerifyDefaults.query(&mut request, |reader| {
    reader.choice(
      "a verification default",
      &[Defaults::Keep, Defaults::Intent, Defaults::Test],
    )
  })
}

/// # Errors
pub fn grade_command(expect: u64, intact: bool, evidence: Evidence) -> Result<Verdict, Error> {
  let mut request = Writer::new();
  request.tag(4).nat(expect.min(NAT_MAX)).bool(intact);
  evidence.write(&mut request);
  Entry::Verify.query(&mut request, read_verdict)
}

/// # Errors
pub fn grade_until(evidence: Evidence) -> Result<Verdict, Error> {
  let mut request = Writer::new();
  request.tag(5);
  evidence.write(&mut request);
  Entry::Verify.query(&mut request, read_verdict)
}

/// # Errors
pub fn grade_judge(answer: Answer) -> Result<Verdict, Error> {
  let tag = answer as u32;
  let mut request = Writer::new();
  request.tag(6).tag(tag);
  Entry::Verify.query(&mut request, read_verdict)
}

/// # Errors
pub fn act(who: Actor, op: Op, acceptance: &Acceptance) -> Result<(bool, Acceptance), Error> {
  let mut request = Writer::new();
  request.tag(0).tag(who.tag());
  match op {
    Op::Assign { checks } => request.tag(0).nat(checks.min(NAT_MAX)),
    Op::Claim => request.tag(1),
    Op::Record {
      revision,
      index,
      verdict,
      at,
    } => request
      .tag(2)
      .nat(revision.min(NAT_MAX))
      .nat(index.min(NAT_MAX))
      .tag(verdict as u32)
      .nat(at.min(NAT_MAX)),
  };
  acceptance.write(&mut request);
  Entry::Verify.query(&mut request, |reader| {
    Ok((reader.bool()?, Acceptance::read(reader)?))
  })
}

/// # Errors
pub fn advance(now: u64, cap: u64, acceptance: &Acceptance) -> Result<(Action, Acceptance), Error> {
  let mut request = Writer::new();
  request.tag(1).nat(now.min(NAT_MAX)).nat(cap.min(NAT_MAX));
  acceptance.write(&mut request);
  Entry::Verify.query(&mut request, |reader| {
    let action = match reader.tag_of(4, "a verifier action")? {
      0 => Action::Rest,
      1 => Action::Run {
        index: reader.nat()?,
      },
      2 => Action::Return,
      _ => Action::End(Label::read(reader)?),
    };
    Ok((action, Acceptance::read(reader)?))
  })
}

// Each flag is an independent fact the rule reads.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnswerFacts {
  pub held: bool,
  pub checked: bool,
  pub claimed: bool,
  pub ended: bool,
}

/// # Errors
pub fn claims(facts: AnswerFacts) -> Result<bool, Error> {
  let mut request = Writer::new();
  request
    .tag(7)
    .bool(facts.held)
    .bool(facts.checked)
    .bool(facts.claimed)
    .bool(facts.ended);
  Entry::Verify.query(&mut request, crate::wire::read_bool)
}

/// # Errors
pub fn label(now: u64, slots: &[Slot]) -> Result<Label, Error> {
  let mut request = Writer::new();
  request.tag(2).nat(now.min(NAT_MAX));
  write_slots(&mut request, slots);
  Entry::Verify.query(&mut request, Label::read)
}

/// # Errors
pub fn exit(base: u64, now: u64, slots: &[Slot]) -> Result<u64, Error> {
  let mut request = Writer::new();
  request.tag(3).nat(base.min(NAT_MAX)).nat(now.min(NAT_MAX));
  write_slots(&mut request, slots);
  Entry::Verify.query(&mut request, crate::wire::read_nat)
}

#[cfg(test)]
#[path = "verify_tests.rs"]
mod tests;
