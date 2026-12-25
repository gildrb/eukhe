use super::*;

fn on() -> AutonomousDocState {
  AutonomousDocState::initial().on(&AgentAutonomousConfig::default())
}

/// The core's step reaches the run: a continuation counts, a stop is
/// recorded with its cause (the label the checks ended the claim with,
/// not certified included), a return or a broken answer adds nothing; a
/// passing claim asks for the final-answer judge's reading, goes on
/// (counted) when the answer states work left and stops when it states
/// none.
#[test]
fn the_core_decides_each_final_answer() {
  let run = on();
  let passed = AnswerChecks::Ended(AcceptanceLabel::ChecksPassedNotCertified);
  let got = [
    decide(
      &run,
      StopReason::Stop,
      AnswerChecks::Unchecked,
      Budget::Working,
      Reading::Unread,
    ),
    decide(
      &run,
      StopReason::Stop,
      AnswerChecks::Returned,
      Budget::Working,
      Reading::Unread,
    ),
    decide(
      &run,
      StopReason::Stop,
      passed,
      Budget::Working,
      Reading::Finished,
    ),
    decide(
      &run,
      StopReason::ToolUse,
      AnswerChecks::Unchecked,
      Budget::Short,
      Reading::Unread,
    ),
    decide(
      &run,
      StopReason::Error,
      AnswerChecks::Unchecked,
      Budget::Working,
      Reading::Unread,
    ),
    decide(
      &AutonomousDocState::initial(),
      StopReason::Stop,
      AnswerChecks::Unchecked,
      Budget::Working,
      Reading::Unread,
    ),
    decide(
      &run,
      StopReason::Stop,
      passed,
      Budget::Working,
      Reading::Unread,
    ),
    decide(
      &run,
      StopReason::Stop,
      passed,
      Budget::Working,
      Reading::Left,
    ),
  ]
  .map(Result::unwrap);
  let stopped = |stop| AutonomousYield::Stop {
    stop,
    next: AutonomousDocState {
      last_stop: Some(stop),
      ..run.clone()
    },
  };
  let counted = AutonomousDocState {
    continuations_used: 1,
    ..run.clone()
  };
  assert_eq!(
    got,
    [
      AutonomousYield::Continue {
        text: autonomous_continuation_text(DEFAULT_AUTONOMOUS_CONTINUATION_PROMPT),
        nudge: AutonomousNudge::Continuation,
        next: counted.clone(),
      },
      AutonomousYield::Inactive,
      stopped(AutonomousStop::Checks(
        AcceptanceLabel::ChecksPassedNotCertified
      )),
      stopped(AutonomousStop::Budget),
      AutonomousYield::Inactive,
      AutonomousYield::Inactive,
      AutonomousYield::Ask,
      AutonomousYield::Finish { next: counted },
    ]
  );
}
