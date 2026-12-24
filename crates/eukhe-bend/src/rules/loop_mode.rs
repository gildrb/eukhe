use eukhe_types::loop_mode::{
  LoopCheck, LoopCondition, LoopEnd, LoopEvidence, LoopLimit, LoopPhase, LoopState, LoopVerdict,
};

use crate::wire::{Reader, WireError, Writer};
use crate::{Entry, Error};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnOutcome {
  Ran,
  Errored,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoopEvent {
  Enter {
    limit: Option<LoopLimit>,
    condition: Option<LoopCondition>,
    prompt: Option<String>,
    now_ms: u64,
  },
  Stop,
  Abort,
  Prompt {
    text: String,
  },
  Settled {
    iteration: u64,
    outcome: TurnOutcome,
    blocked: bool,
    now_ms: u64,
    funded: bool,
  },
  Judged {
    iteration: u64,
    evidence: LoopEvidence,
    blocked: bool,
    now_ms: u64,
    funded: bool,
  },
  Restart,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoopAct {
  Rest,
  Submit { iteration: u64, text: String },
  Adopt { iteration: u64 },
  Judge { iteration: u64 },
  Resume { iteration: u64, text: String },
  Report(LoopEnd),
  Defer,
}

const STEP: u32 = 0;
const VERDICT: u32 = 1;
const SAID: u32 = 2;
const CLASSIFY: u32 = 3;

/// # Errors
pub fn step(state: &LoopState, event: &LoopEvent) -> Result<(LoopState, LoopAct), Error> {
  let mut w = Writer::new();
  w.tag(STEP);
  put_state(&mut w, state);
  match event {
    LoopEvent::Enter {
      limit,
      condition,
      prompt,
      now_ms,
    } => {
      w.tag(0);
      match limit {
        None => w.tag(0),
        Some(LoopLimit::Iterations { iterations }) => w.tag(1).nat(*iterations),
        Some(LoopLimit::Duration { duration_ms }) => w.tag(2).nat(*duration_ms),
      };
      put_condition(&mut w, condition.as_ref());
      w.optional(prompt.as_deref(), Writer::str);
      w.nat(*now_ms);
    }
    LoopEvent::Stop => {
      w.tag(1);
    }
    LoopEvent::Abort => {
      w.tag(2);
    }
    LoopEvent::Prompt { text } => {
      w.tag(3).str(text);
    }
    LoopEvent::Settled {
      iteration,
      outcome,
      blocked,
      now_ms,
      funded,
    } => {
      w.tag(4)
        .nat(*iteration)
        .tag(*outcome as u32)
        .bool(*blocked)
        .nat(*now_ms)
        .bool(*funded);
    }
    LoopEvent::Judged {
      iteration,
      evidence,
      blocked,
      now_ms,
      funded,
    } => {
      w.tag(5).nat(*iteration);
      put_evidence(&mut w, *evidence);
      w.bool(*blocked).nat(*now_ms).bool(*funded);
    }
    LoopEvent::Restart => {
      w.tag(6);
    }
  }
  Entry::Loop.query(&mut w, |r| {
    let next = read_state(r)?;
    let act = match r.tag_of(7, "a loop act")? {
      0 => LoopAct::Rest,
      1 => LoopAct::Submit {
        iteration: r.nat()?,
        text: r.str()?.to_owned(),
      },
      2 => LoopAct::Adopt {
        iteration: r.nat()?,
      },
      3 => LoopAct::Judge {
        iteration: r.nat()?,
      },
      4 => LoopAct::Resume {
        iteration: r.nat()?,
        text: r.str()?.to_owned(),
      },
      5 => LoopAct::Report(read_end(r)?),
      _ => LoopAct::Defer,
    };
    Ok((next, act))
  })
}

/// # Errors
pub fn verdict(condition: &LoopCondition, evidence: LoopEvidence) -> Result<LoopVerdict, Error> {
  let mut w = Writer::new();
  w.tag(if condition.stated { SAID } else { VERDICT })
    .bool(condition.until);
  put_evidence(&mut w, evidence);
  Entry::Loop.query(&mut w, |r| {
    r.choice(
      "a loop verdict",
      &[
        LoopVerdict::Confirmed,
        LoopVerdict::Refuted,
        LoopVerdict::Broken,
        LoopVerdict::Unjudged,
      ],
    )
  })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConditionText<'a> {
  pub until: bool,
  pub word: &'a str,
  pub raw: &'a str,
  pub quoted: bool,
  pub found: bool,
}

/// # Errors
pub fn classify(text: &ConditionText<'_>) -> Result<LoopCondition, Error> {
  let mut w = Writer::new();
  w.tag(CLASSIFY)
    .bool(text.until)
    .str(text.word)
    .str(text.raw)
    .bool(text.quoted)
    .bool(text.found);
  let condition = Entry::Loop.query(&mut w, read_condition)?;
  Ok(condition.ok_or(WireError::malformed("a loop condition"))?)
}

fn put_condition(w: &mut Writer, condition: Option<&LoopCondition>) {
  match condition {
    None => w.tag(0),
    Some(LoopCondition {
      command,
      until,
      stated: true,
    }) => w.tag(3).bool(*until).str(command),
    Some(LoopCondition {
      command,
      until: true,
      stated: false,
    }) => w.tag(1).str(command),
    Some(LoopCondition {
      command,
      until: false,
      stated: false,
    }) => w.tag(2).str(command),
  };
}

fn read_condition(r: &mut Reader<'_>) -> Result<Option<LoopCondition>, WireError> {
  Ok(match r.tag_of(4, "a loop condition")? {
    0 => None,
    1 => Some(LoopCondition {
      command: r.str()?.to_owned(),
      until: true,
      stated: false,
    }),
    2 => Some(LoopCondition {
      command: r.str()?.to_owned(),
      until: false,
      stated: false,
    }),
    _ => {
      let until = r.bool()?;
      Some(LoopCondition {
        command: r.str()?.to_owned(),
        until,
        stated: true,
      })
    }
  })
}

fn put_evidence(w: &mut Writer, evidence: LoopEvidence) {
  match evidence {
    LoopEvidence::Exited { code } => w.tag(0).nat(code),
    LoopEvidence::NoStatus => w.tag(1),
    LoopEvidence::TimedOut => w.tag(2),
    LoopEvidence::SpawnFailed => w.tag(3),
    LoopEvidence::Cancelled => w.tag(4),
    LoopEvidence::Ruled { met } => w.tag(5).bool(met),
    LoopEvidence::Unruled => w.tag(6),
  };
}

fn read_evidence(r: &mut Reader<'_>) -> Result<LoopEvidence, WireError> {
  Ok(match r.tag_of(7, "loop evidence")? {
    0 => LoopEvidence::Exited { code: r.nat()? },
    1 => LoopEvidence::NoStatus,
    2 => LoopEvidence::TimedOut,
    3 => LoopEvidence::SpawnFailed,
    4 => LoopEvidence::Cancelled,
    5 => LoopEvidence::Ruled { met: r.bool()? },
    _ => LoopEvidence::Unruled,
  })
}

fn read_end(r: &mut Reader<'_>) -> Result<LoopEnd, WireError> {
  r.choice(
    "a loop end",
    &[
      LoopEnd::Satisfied,
      LoopEnd::CheckBroke,
      LoopEnd::OutOfTurns,
      LoopEnd::OutOfTime,
      LoopEnd::TurnsFailed,
      LoopEnd::OutOfBudget,
      LoopEnd::Stopped,
    ],
  )
}

fn put_state(w: &mut Writer, state: &LoopState) {
  match state.phase {
    LoopPhase::Off => w.tag(0),
    LoopPhase::Armed => w.tag(1),
    LoopPhase::Turn => w.tag(2),
    LoopPhase::Judging => w.tag(3),
    LoopPhase::Paused => w.tag(4),
    LoopPhase::Ended { end } => w.tag(5).tag(end as u32),
  };
  w.nat(state.iteration);
  w.optional(state.remaining, Writer::nat);
  w.optional(state.deadline_ms, Writer::nat);
  put_condition(w, state.condition.as_ref());
  w.str(&state.prompt).nat(state.failures);
  w.optional(state.last_check, |w, check| {
    w.nat(check.iteration);
    put_evidence(w, check.evidence);
    w
  });
}

fn read_state(r: &mut Reader<'_>) -> Result<LoopState, WireError> {
  let phase = match r.tag_of(6, "a loop phase")? {
    0 => LoopPhase::Off,
    1 => LoopPhase::Armed,
    2 => LoopPhase::Turn,
    3 => LoopPhase::Judging,
    4 => LoopPhase::Paused,
    _ => LoopPhase::Ended { end: read_end(r)? },
  };
  let iteration = r.nat()?;
  let remaining = r.optional(Reader::nat)?;
  let deadline_ms = r.optional(Reader::nat)?;
  let condition = read_condition(r)?;
  let prompt = r.str()?.to_owned();
  let failures = r.nat()?;
  let last_check = if r.tag_of(2, "a loop check")? == 0 {
    None
  } else {
    Some(LoopCheck {
      iteration: r.nat()?,
      evidence: read_evidence(r)?,
    })
  };
  Ok(LoopState {
    phase,
    iteration,
    remaining,
    deadline_ms,
    condition,
    prompt,
    failures,
    last_check,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn until(command: &str) -> LoopCondition {
    LoopCondition {
      command: command.to_owned(),
      until: true,
      stated: false,
    }
  }

  fn command(until: bool) -> LoopCondition {
    LoopCondition {
      command: "test -f done".to_owned(),
      until,
      stated: false,
    }
  }

  fn stated(until: bool) -> LoopCondition {
    LoopCondition {
      command: "the tests pass".to_owned(),
      until,
      stated: true,
    }
  }

  #[test]
  fn a_loop_runs_to_its_confirmed_end_in_the_core() {
    let events = [
      LoopEvent::Enter {
        limit: Some(LoopLimit::Iterations { iterations: 1 }),
        condition: Some(until("test -f done")),
        prompt: Some("fix it".to_owned()),
        now_ms: 5,
      },
      LoopEvent::Settled {
        iteration: 1,
        outcome: TurnOutcome::Ran,
        blocked: false,
        now_ms: 6,
        funded: true,
      },
      LoopEvent::Judged {
        iteration: 1,
        evidence: LoopEvidence::Exited { code: 1 },
        blocked: false,
        now_ms: 7,
        funded: true,
      },
      LoopEvent::Restart,
      LoopEvent::Settled {
        iteration: 2,
        outcome: TurnOutcome::Ran,
        blocked: false,
        now_ms: 8,
        funded: true,
      },
      LoopEvent::Judged {
        iteration: 2,
        evidence: LoopEvidence::Exited { code: 0 },
        blocked: false,
        now_ms: 9,
        funded: true,
      },
      LoopEvent::Settled {
        iteration: 2,
        outcome: TurnOutcome::Ran,
        blocked: false,
        now_ms: 10,
        funded: true,
      },
    ];
    let mut state = LoopState::default();
    let mut acts = Vec::new();
    for event in &events {
      let (next, act) = step(&state, event).expect("a step");
      state = next;
      acts.push(act);
    }
    assert_eq!(
      acts,
      vec![
        LoopAct::Submit {
          iteration: 1,
          text: "fix it".to_owned()
        },
        LoopAct::Judge { iteration: 1 },
        LoopAct::Submit {
          iteration: 2,
          text: "fix it".to_owned()
        },
        LoopAct::Resume {
          iteration: 2,
          text: "fix it".to_owned()
        },
        LoopAct::Judge { iteration: 2 },
        LoopAct::Report(LoopEnd::Satisfied),
        LoopAct::Rest,
      ]
    );
    assert_eq!(
      state,
      LoopState {
        phase: LoopPhase::Ended {
          end: LoopEnd::Satisfied
        },
        iteration: 2,
        remaining: Some(0),
        deadline_ms: None,
        condition: Some(until("test -f done")),
        prompt: "fix it".to_owned(),
        failures: 0,
        last_check: Some(LoopCheck {
          iteration: 2,
          evidence: LoopEvidence::Exited { code: 0 }
        }),
      }
    );
  }

  #[test]
  fn every_state_shape_survives_the_wire() {
    let phases = [
      LoopPhase::Off,
      LoopPhase::Armed,
      LoopPhase::Turn,
      LoopPhase::Judging,
      LoopPhase::Paused,
      LoopPhase::Ended {
        end: LoopEnd::Satisfied,
      },
      LoopPhase::Ended {
        end: LoopEnd::CheckBroke,
      },
      LoopPhase::Ended {
        end: LoopEnd::OutOfTurns,
      },
      LoopPhase::Ended {
        end: LoopEnd::OutOfTime,
      },
      LoopPhase::Ended {
        end: LoopEnd::TurnsFailed,
      },
      LoopPhase::Ended {
        end: LoopEnd::OutOfBudget,
      },
      LoopPhase::Ended {
        end: LoopEnd::Stopped,
      },
    ];
    let evidence = [
      LoopEvidence::Exited { code: 137 },
      LoopEvidence::NoStatus,
      LoopEvidence::TimedOut,
      LoopEvidence::SpawnFailed,
      LoopEvidence::Cancelled,
      LoopEvidence::Ruled { met: true },
      LoopEvidence::Ruled { met: false },
      LoopEvidence::Unruled,
    ];
    for (index, phase) in phases.into_iter().enumerate() {
      let state = LoopState {
        phase,
        iteration: 9,
        remaining: (index % 2 == 0).then_some(4),
        deadline_ms: (index % 3 == 0).then_some(1_700_000_000_000),
        condition: match index % 4 {
          0 => None,
          1 => Some(until("grep -q 'a b' f, é")),
          2 => Some(LoopCondition {
            command: "true".to_owned(),
            until: false,
            stated: false,
          }),
          _ => Some(stated(index % 8 == 3)),
        },
        prompt: "do, the\nthing é".to_owned(),
        failures: 2,
        last_check: (index % 2 == 1).then_some(LoopCheck {
          iteration: 8,
          evidence: evidence[index % evidence.len()],
        }),
      };
      let (next, _) = step(&state, &LoopEvent::Restart).expect("a step");
      assert_eq!(next, state);
    }
  }

  #[test]
  fn the_core_reads_exit_status_only() {
    use LoopVerdict::{Broken, Confirmed, Refuted, Unjudged};
    let table: Vec<LoopVerdict> = [true, false]
      .into_iter()
      .flat_map(|until| {
        [
          LoopEvidence::Exited { code: 0 },
          LoopEvidence::Exited { code: 1 },
          LoopEvidence::Exited { code: 2 },
          LoopEvidence::Exited { code: 126 },
          LoopEvidence::Exited { code: 127 },
          LoopEvidence::NoStatus,
          LoopEvidence::TimedOut,
          LoopEvidence::SpawnFailed,
          LoopEvidence::Cancelled,
        ]
        .map(|evidence| verdict(&command(until), evidence).expect("a verdict"))
      })
      .collect();
    assert_eq!(
      table,
      vec![
        Confirmed, Refuted, Refuted, Broken, Broken, Broken, Broken, Broken, Unjudged, Refuted,
        Confirmed, Confirmed, Broken, Broken, Broken, Broken, Broken, Unjudged,
      ]
    );
  }

  #[test]
  fn a_stated_condition_reads_the_judges_ruling_only() {
    use LoopVerdict::{Broken, Confirmed, Refuted, Unjudged};
    let evidence = [
      LoopEvidence::Ruled { met: true },
      LoopEvidence::Ruled { met: false },
      LoopEvidence::Unruled,
      LoopEvidence::Cancelled,
      LoopEvidence::Exited { code: 0 },
      LoopEvidence::Exited { code: 1 },
    ];
    let read = |condition: LoopCondition| -> Vec<LoopVerdict> {
      evidence
        .map(|evidence| verdict(&condition, evidence).expect("a verdict"))
        .to_vec()
    };
    assert_eq!(
      read(stated(true)),
      vec![Confirmed, Refuted, Broken, Unjudged, Broken, Broken]
    );
    assert_eq!(
      read(stated(false)),
      vec![Refuted, Confirmed, Broken, Unjudged, Broken, Broken]
    );
    assert_eq!(read(command(true))[..3], [Broken, Broken, Broken]);
    assert_eq!(read(command(false))[..3], [Broken, Broken, Broken]);
  }

  #[test]
  fn the_core_classifies_the_text_after_the_flag() {
    let text = "you should definitely be iterating on that skill";
    let classify = |until: bool, word: &str, raw: &str, quoted: bool, found: bool| {
      super::classify(&ConditionText {
        until,
        word,
        raw,
        quoted,
        found,
      })
      .expect("a condition")
    };
    assert_eq!(
      classify(true, "you", text, false, false),
      LoopCondition {
        command: text.to_owned(),
        until: true,
        stated: true,
      }
    );
    assert_eq!(
      classify(false, "you", text, false, false),
      LoopCondition {
        command: text.to_owned(),
        until: false,
        stated: true,
      }
    );
    assert_eq!(
      classify(true, "bun test", "'bun test' fix it", true, false),
      until("bun test")
    );
    assert_eq!(
      classify(false, "true", "true keep going", false, true),
      LoopCondition {
        command: "true".to_owned(),
        until: false,
        stated: false,
      }
    );
  }
}
