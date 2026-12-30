use super::*;

fn forced(called: bool, budget: u64, missed: u32) -> Layer {
  Layer {
    kind: LayerKind::ForceTool {
      tool: "lookup".to_owned(),
      tries: 1,
      called,
      missed,
    },
    budget,
  }
}

/// The session terms of a budget that admits work.
fn working() -> SessionTerms {
  SessionTerms {
    budget: SessionBudget::Working,
  }
}

fn check(stall: Stall) -> RunCheck {
  RunCheck {
    stall,
    cap: crate::orchestration::directors::DEFAULT_STALL_STEPS,
  }
}

/// A settled final answer without checks.
fn answer() -> AnswerAt {
  AnswerAt {
    stop_reason: StopReason::Stop,
    checks: AnswerChecks::Unchecked,
    reading: Reading::Unread,
    left: Vec::new(),
  }
}

/// `judge` of `stack` with no autonomous run.
fn judged(stack: &[Layer]) -> Pass {
  judge(
    stack,
    &AutonomousDocState::initial(),
    &answer(),
    check(Stall::Go { stalls: 0 }),
    working(),
    0,
  )
  .expect("judge")
}

#[test]
fn a_forced_call_not_made_continues_while_it_has_budget_then_aborts() {
  assert_eq!(
    judged(&[forced(false, 1, 0)]),
    Pass {
      verdicts: vec![Verdict::Again],
      continuation: Some((
        "[director: forced call to `lookup`]".to_owned(),
        InputOrigin::Director,
      )),
      ..Pass::default()
    }
  );
  // The error counts the forced requests that missed the call.
  assert_eq!(
    judged(&[forced(false, 0, 2)]),
    Pass {
      verdicts: vec![Verdict::Abort],
      abort: Some(ForcedToolError::NotCalled {
        tool: "lookup".to_owned(),
        attempts: 2,
      }),
      ..Pass::default()
    }
  );
}

#[test]
fn made_calls_and_reminders_leave_and_the_next_layer_decides() {
  let reminder = Layer {
    kind: LayerKind::Reminder {
      text: "Run the tests.".to_owned(),
    },
    budget: 0,
  };
  // Bottom first: the disabled autonomous run leaves too.
  let stack = [
    Layer {
      kind: LayerKind::Autonomous,
      budget: 3,
    },
    forced(false, 0, 2),
    forced(true, 1, 0),
    reminder,
  ];
  assert_eq!(
    judged(&stack),
    Pass {
      verdicts: vec![Verdict::Lead, Verdict::Leave, Verdict::Abort],
      reminders: vec!["Run the tests.".to_owned()],
      abort: Some(ForcedToolError::NotCalled {
        tool: "lookup".to_owned(),
        attempts: 2,
      }),
      ..Pass::default()
    }
  );
}

fn running() -> AutonomousDocState {
  AutonomousDocState {
    enabled: true,
    ..AutonomousDocState::initial()
  }
}

fn autonomous_stack() -> [Layer; 1] {
  [Layer {
    kind: LayerKind::Autonomous,
    budget: 3,
  }]
}

/// An autonomous run: without checks it continues with its prompt; a
/// claim the checks returned yields to their return, adding nothing;
/// a claim that ended stops the run with its label.
#[test]
fn the_autonomous_layer_follows_the_core() {
  let run = running();
  let stack = autonomous_stack();
  let at = |checks| {
    judge(
      &stack,
      &run,
      &AnswerAt {
        stop_reason: StopReason::Stop,
        checks,
        reading: Reading::Unread,
        left: Vec::new(),
      },
      check(Stall::Go { stalls: 0 }),
      working(),
      0,
    )
    .expect("judge")
  };
  let stop = AutonomousStop::Checks(eukhe_types::acceptance::AcceptanceLabel::Failed);
  assert_eq!(
    [
      at(AnswerChecks::Unchecked),
      at(AnswerChecks::Returned),
      at(AnswerChecks::Ended(
        eukhe_types::acceptance::AcceptanceLabel::Failed
      )),
    ],
    [
      Pass {
        verdicts: vec![Verdict::Again],
        continuation: Some((
          crate::orchestration::autonomous::config::autonomous_continuation_text(
            &run.continuation_prompt
          ),
          InputOrigin::Autonomous {
            nudge: eukhe_types::input_origin::AutonomousNudge::Continuation,
          },
        )),
        autonomous_continued: Some(AutonomousDocState {
          continuations_used: 1,
          ..run.clone()
        }),
        stall: Some(Stall::Go { stalls: 0 }),
        ..Pass::default()
      },
      Pass {
        verdicts: vec![Verdict::Yield],
        ..Pass::default()
      },
      Pass {
        verdicts: vec![Verdict::Yield],
        autonomous_stopped: Some(AutonomousDocState {
          last_stop: Some(stop),
          ..run.clone()
        }),
        ..Pass::default()
      },
    ]
  );
}

/// The progress check's verdict reaches the autonomous continuation:
/// a stalled one carries the count, the cap asks once for another
/// approach and goes on, and twice the cap ends the run not done with
/// its display row; nothing waits for anyone.
#[test]
fn a_stalled_autonomous_run_is_steered_then_ends_not_done() {
  let run = running();
  let stack = autonomous_stack();
  let at = |stall| judge(&stack, &run, &answer(), check(stall), working(), 7).expect("judge");
  let prompt = crate::orchestration::autonomous::config::autonomous_continuation_text(
    &run.continuation_prompt,
  );
  let continuation = |stalls| {
    if let Some((text, _)) = at(Stall::Go { stalls }).continuation {
      text
    } else {
      panic!("a continuation")
    }
  };
  assert_eq!(continuation(0), prompt);
  let stalled = continuation(2);
  assert!(stalled.starts_with(&format!(
    "{prompt}\n\n[autonomous: no progress] 2 autonomous continuations in a row made no tool call with a new result."
  )));
  assert!(stalled.contains("If only an answer is needed, give it directly."));
  assert!(stalled.contains("At 6 in a row the run ends, not done."));
  let steered = at(Stall::Steer { stalls: 3 });
  assert_eq!(
            (steered.verdicts, steered.continuation.map(|(text, _)| text)),
            (
                vec![Verdict::Again],
                Some(format!("{prompt}\n\n[autonomous: change approach] 3 autonomous continuations in a row made no tool call with a new result: the current approach is not working. Change it: try another method, use a read-only helper to investigate, or re-plan the remaining work, then keep going. At 6 continuations in a row with no progress the run ends, not done."))
            )
        );
  assert_eq!(
    at(Stall::Stop { stalls: 6 }),
    Pass {
      verdicts: vec![Verdict::Yield],
      autonomous_stopped: Some(AutonomousDocState {
        last_stop: Some(AutonomousStop::NoProgress { stalls: 6 }),
        ..run.clone()
      }),
      stall: Some(Stall::Stop { stalls: 6 }),
      notice: Some(no_progress_notice(6, 7).expect("row")),
      ..Pass::default()
    }
  );
}
