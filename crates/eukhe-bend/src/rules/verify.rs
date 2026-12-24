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
mod tests {
  use super::*;

  fn confirmed(at: u64) -> Slot {
    Slot::Judged {
      verdict: Verdict::Confirmed,
      at,
    }
  }

  #[test]
  fn a_claim_is_verified_only_by_the_verifiers_records_on_the_final_state() {
    let empty = Acceptance::default();
    let (admitted, set) = act(Actor::Owner, Op::Assign { checks: 2 }, &empty).expect("assign");
    assert!(admitted);
    assert_eq!(
      set,
      Acceptance {
        revision: 1,
        slots: vec![Slot::Open, Slot::Open],
        claimed: false,
        tries: 0,
      }
    );
    assert_eq!(
      act(Actor::Worker, Op::Assign { checks: 0 }, &set).expect("assign"),
      (false, set.clone())
    );
    let record = |index, verdict, at| Op::Record {
      revision: 1,
      index,
      verdict,
      at,
    };
    assert_eq!(
      act(Actor::Worker, record(0, Verdict::Confirmed, 7), &set).expect("record"),
      (false, set.clone())
    );
    let (_, claimed) = act(Actor::Worker, Op::Claim, &set).expect("claim");
    assert_eq!(
      advance(7, 3, &claimed).expect("advance").0,
      Action::Run { index: 0 }
    );
    let (_, first) =
      act(Actor::Verifier, record(0, Verdict::Confirmed, 7), &claimed).expect("record");
    assert_eq!(
      advance(7, 3, &first).expect("advance").0,
      Action::Run { index: 1 }
    );
    let (_, both) = act(Actor::Verifier, record(1, Verdict::Confirmed, 7), &first).expect("record");
    let (action, ended) = advance(7, 3, &both).expect("advance");
    assert_eq!(action, Action::End(Label::Passed));
    assert_eq!(
      ended,
      Acceptance {
        revision: 1,
        slots: vec![confirmed(7), confirmed(7)],
        claimed: false,
        tries: 0,
      }
    );
    assert_eq!(label(7, &ended.slots).expect("label"), Label::Passed);
    assert_eq!(label(8, &ended.slots).expect("label"), Label::Unverified);
    assert_eq!(exit(0, 7, &ended.slots).expect("exit"), 0);
    assert_eq!(exit(0, 8, &ended.slots).expect("exit"), 1);
    assert_eq!(exit(0, 8, &[]).expect("exit"), 0);
  }

  #[test]
  fn a_refuted_claim_returns_then_ends_failed() {
    let refuted = Acceptance {
      revision: 1,
      slots: vec![Slot::Judged {
        verdict: Verdict::Refuted,
        at: 4,
      }],
      claimed: true,
      tries: 0,
    };
    let (action, back) = advance(4, 1, &refuted).expect("advance");
    assert_eq!(action, Action::Return);
    assert_eq!(
      back,
      Acceptance {
        claimed: false,
        tries: 1,
        ..refuted.clone()
      }
    );
    let (_, again) = act(Actor::Worker, Op::Claim, &back).expect("claim");
    let (action, ended) = advance(4, 1, &again).expect("advance");
    assert_eq!(action, Action::End(Label::Failed));
    assert_eq!(
      ended,
      Acceptance {
        claimed: false,
        tries: 0,
        ..refuted
      }
    );
  }

  #[test]
  fn the_core_says_when_an_answer_is_a_claim() {
    let plain = AnswerFacts {
      held: false,
      checked: true,
      claimed: false,
      ended: false,
    };
    assert_eq!(
      [
        claims(plain),
        claims(AnswerFacts {
          held: true,
          ..plain
        }),
        claims(AnswerFacts {
          checked: false,
          ..plain
        }),
        claims(AnswerFacts {
          ended: true,
          ..plain
        }),
        claims(AnswerFacts {
          claimed: true,
          ended: true,
          ..plain
        }),
        claims(AnswerFacts {
          held: true,
          claimed: true,
          ..plain
        }),
      ]
      .map(|claim| claim.expect("a decision")),
      [true, false, false, false, true, false]
    );
  }

  #[test]
  fn the_core_grades_the_evidence() {
    assert_eq!(
      [
        grade_command(0, true, Evidence::Exited(0)),
        grade_command(0, true, Evidence::Exited(101)),
        grade_command(3, true, Evidence::Exited(3)),
        grade_command(0, false, Evidence::Exited(0)),
        grade_command(0, true, Evidence::TimedOut),
        grade_command(0, true, Evidence::SpawnFailed),
        grade_command(0, true, Evidence::NoStatus),
        grade_command(0, true, Evidence::Cancelled),
        grade_until(Evidence::Exited(0)),
        grade_until(Evidence::Exited(1)),
        grade_until(Evidence::Exited(2)),
        grade_until(Evidence::Exited(127)),
        grade_judge(Answer::Yes),
        grade_judge(Answer::No),
        grade_judge(Answer::Unreadable),
        grade_judge(Answer::Unavailable),
        grade_judge(Answer::Stopped),
      ]
      .map(|verdict| verdict.expect("a verdict")),
      [
        Verdict::Confirmed,
        Verdict::Refuted,
        Verdict::Confirmed,
        Verdict::Refuted,
        Verdict::Broken,
        Verdict::Broken,
        Verdict::Broken,
        Verdict::Unjudged,
        Verdict::Confirmed,
        Verdict::Refuted,
        Verdict::Refuted,
        Verdict::Broken,
        Verdict::Confirmed,
        Verdict::Refuted,
        Verdict::Broken,
        Verdict::Broken,
        Verdict::Unjudged,
      ]
    );
  }
}
