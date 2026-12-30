use eukhe_types::acceptance::AcceptanceLabel;
use eukhe_types::input_origin::GoalContextKind;

use crate::orchestration::autonomous::config::AutonomousStop;

use super::*;

fn migrated(text: &str, from: u64) -> LoopState {
  let value = JsonValue::parse(text).expect("json");
  migrate_loop(value.as_object().expect("object"), from).expect("migrate")
}

/// A version 2 record of the removed no-progress backoff loads: the
/// migration drops it, so the rerun decides again; the removed goal's
/// accounted generation goes too.
#[test]
fn a_wait_record_of_the_removed_backoff_is_dropped() {
  let old = r#"{"accounted":7,"yield":{"taskId":7,"outcome":{"type":"wait","until":20000}}}"#;
  assert_eq!(migrated(old, 2), LoopState::default());
}

/// A version 3 record of an old session: its continuation (with the
/// removed goal's origin, which old sessions still hold) is kept; the
/// removed goal's progress check and accounted generation go, so the
/// run's own check starts its count.
#[test]
fn a_version_3_record_keeps_its_continuation_and_drops_the_goal_check() {
  let old = r#"{"accounted":7,"progress":{"goalId":"g1","work":4,"stalls":2},"yield":{"taskId":7,"outcome":{"type":"continue","text":"go on","origin":{"kind":"goal","context":"continuation"}}}}"#;
  assert_eq!(
    migrated(old, 3),
    LoopState {
      yield_record: Some(YieldRecord {
        task_id: TaskId::from_number(7),
        outcome: YieldOutcome::Continue {
          text: "go on".to_owned(),
          origin: InputOrigin::Goal {
            context: GoalContextKind::Continuation,
          },
        },
      }),
      progress: None,
    }
  );
}

fn migrated_run(text: &str) -> AutonomousDocState {
  let value = JsonValue::parse(text).expect("json");
  migrate_autonomous(value.as_object().expect("object"), 1).expect("migrate")
}

/// A version 1 run held its own limits, gates and their counts: the
/// migration drops them and keeps the run, its continuations, start
/// and prompt; a stop by a gate reads as the checks' end (passed, or
/// failed when its retries ran out), one by a limit as the budget's.
#[test]
fn a_version_1_autonomous_run_drops_its_own_limits_and_gates() {
  let v1 = |stop: &str| {
    format!(
      r#"{{"enabled":true,"continuationsUsed":2,"turnsUsed":3,"tokensUsed":900,"startedAt":5,"limits":{{"maxContinuations":3,"maxTurns":12,"maxTokens":80000,"timeoutMs":1800000}},"continuationPrompt":"go on","gates":{{"commands":["make test"],"maxRetries":3,"timeoutMs":60000}},"gateAttempts":{{"make test":1}},"subagentKeepAliveMs":0{stop}}}"#
    )
  };
  let run = |last_stop| AutonomousDocState {
    enabled: true,
    continuations_used: 2,
    started_at: Some(5),
    continuation_prompt: "go on".to_owned(),
    last_stop,
  };
  assert_eq!(
    [
      migrated_run(&v1("")),
      migrated_run(&v1(r#","lastStop":"gatePassed""#)),
      migrated_run(&v1(r#","lastStop":"gateRetryExhausted""#)),
      migrated_run(&v1(r#","lastStop":"maxTurns""#)),
      migrated_run(&v1(r#","lastStop":"budget""#)),
    ],
    [
      run(None),
      run(Some(AutonomousStop::Checks(
        AcceptanceLabel::ChecksPassedUnconfined
      ))),
      run(Some(AutonomousStop::Checks(AcceptanceLabel::Failed))),
      run(Some(AutonomousStop::Budget)),
      run(Some(AutonomousStop::Budget)),
    ]
  );
}

/// A version 1 run that was never enabled, without a prompt, migrates
/// to the initial run.
#[test]
fn a_version_1_run_without_a_prompt_takes_the_default() {
  assert_eq!(
    migrated_run(r#"{"enabled":false,"continuationsUsed":0}"#),
    AutonomousDocState::initial()
  );
}
