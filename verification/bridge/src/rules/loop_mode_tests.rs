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

/// The acts of one whole loop, each step through the compiled core
/// with the state the step before answered (the rule itself is pinned
/// by `laws/loop/`): start, a refuting check, a restart, a confirming
/// check, a late event.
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

/// Every state shape survives the wire: the Rust writer and reader
/// agree with the entry's reader and writer (a restart changes
/// nothing: `loop_restart_changes_nothing`).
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

/// The verdict table comes from the compiled core
/// (`loop_verdict_table`).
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

/// A stated condition is decided by the judge's ruling only: an exit
/// status is no evidence about words, a judge that could not rule is a
/// broken check; and a ruling is no evidence about a command
/// (`loop_said_table`, `loop_command_ignores_rulings`).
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

/// The text after the flag is a command only when its first word was
/// quoted or names something the shell runs; else the whole text is a
/// stated condition (`loop_classify_table`).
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
