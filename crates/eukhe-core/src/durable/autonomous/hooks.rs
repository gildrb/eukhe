use std::sync::Arc;

use eukhe_bend::rules::work_left::Reading;
use eukhe_chord::context::Context;
use eukhe_durable::harness::define::hook;
use eukhe_durable::harness::types::{
  GenerationHooks, HookApi, HookRegistration, RequestMessages, YieldContinuation,
};
use eukhe_durable::harness::{Conversation, ForcedToolError, GENERATION_TASK};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::types::{EntryDraft, EntryId, SubmissionId, TaskId};
use eukhe_types::custom_type::OUTPUT_LIMIT_NOTICE_CUSTOM_TYPE;
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::pi_ai::{AssistantContentBlock, AssistantMessage, StopReason, UserContent};
use futures::FutureExt;

use super::docs::{
  open_doc, read_doc, write_doc, RunProgress, YieldOutcome, YieldRecord, AUTONOMOUS_DOC, LOOP_DOC,
};
use super::host::AutonomousHost;
use super::ops::{budget_report, continuation_held, run_input};
use super::run::{answer_of, decide, AutonomousDocState, AutonomousYield};
use crate::autonomous::{no_progress_reason, now_millis, AutonomousStop, SessionBudget};
use crate::durable::acceptance::{checks_at, AnswerChecks};
use crate::durable::directors::{
  compared, found_left, judge_answer, left_continuation, left_notice, newest_input, read_work,
  stall_check, DirectorLimits, DirectorState, End, Last, Layer, LayerKind, Loop, RunLoop, Stall,
  Verdict, DIRECTORS_DOC, DIRECTOR_NOTICE_CUSTOM_TYPE,
};
use crate::durable::entries::custom_entry_draft;

pub(crate) fn generation_hooks(host: &AutonomousHost) -> HookRegistration {
  let after = host.clone();
  let yielded = host.clone();
  hook(
    &*GENERATION_TASK,
    GenerationHooks {
      before_request: Some(Arc::new(move |request, api, cx| {
        let request = request.clone();
        let api = api.clone();
        let cx = cx.clone();
        async move {
          let forced = read_doc(&api, &DIRECTORS_DOC, api.conversation_id(), &cx)
            .await?
            .and_then(|state: DirectorState| state.forced_tool());
          Ok(forced.map(|force_tool| RequestMessages {
            messages: request.messages,
            force_tool: Some(force_tool),
          }))
        }
        .boxed()
      })),
      after_response: Some(Arc::new(move |message, api, cx| {
        let host = after.clone();
        let message = message.clone();
        let api = api.clone();
        let cx = cx.clone();
        async move { host.mark_forced_response(&message, &api, &cx).await }.boxed()
      })),
      on_yield: Some(Arc::new(move |message, api, cx| {
        let host = yielded.clone();
        let message = message.clone();
        let api = api.clone();
        let cx = cx.clone();
        async move {
          Ok(
            host
              .on_yield(&message, &api, &cx)
              .await?
              .map(|(text, origin)| YieldContinuation {
                r#continue: UserContent::Text(text),
                origin,
              }),
          )
        }
        .boxed()
      })),
      on_truncated: Some(Arc::new(|warning: &str, _: &HookApi, _: &Context| {
        let row = custom_entry_draft(
          OUTPUT_LIMIT_NOTICE_CUSTOM_TYPE,
          UserContent::Text(warning.to_owned()),
          /*display*/ true,
          None,
          now_millis(),
        );
        async move { Ok(Some(row?)) }.boxed()
      })),
      ..GenerationHooks::default()
    },
  )
}

impl YieldRecord {
  fn into_continuation(self) -> Option<(String, InputOrigin)> {
    match self.outcome {
      YieldOutcome::Continue { text, origin } => Some((text, origin)),
      YieldOutcome::End => None,
    }
  }
}

impl AutonomousHost {
  #[tracing::instrument(skip_all)]
  async fn on_yield(
    &self,
    answer: &AssistantMessage,
    api: &HookApi,
    cx: &Context,
  ) -> SessionResult<Option<(String, InputOrigin)>> {
    let conversation_id = api.conversation_id();
    let task_id = api.task_id();
    let loop_state = read_doc(api, &LOOP_DOC, conversation_id, cx)
      .await?
      .unwrap_or_default();
    let recorded = loop_state
      .yield_record
      .filter(|record| record.task_id == task_id);
    if let Some(record) = recorded {
      return Ok(record.into_continuation());
    }
    if continuation_held(api, conversation_id, cx).await? {
      return Ok(None);
    }
    let input = run_input(api, conversation_id, cx).await?;
    let autonomous = read_doc(api, &AUTONOMOUS_DOC, conversation_id, cx).await?;
    let state = read_doc(api, &DIRECTORS_DOC, conversation_id, cx)
      .await?
      .unwrap_or_default();
    let limits = (self.limits)();
    if state.stack.is_empty() && !autonomous.as_ref().is_some_and(|run| run.enabled) {
      return Ok(None);
    }
    let conversation = self.conversation(conversation_id, cx).await?;
    let work = read_work(&self.work, &conversation, cx).await?;
    let budget = SessionBudget::of(budget_report(&self.budget).await?.as_ref());
    let checks = checks_at(api, conversation_id, task_id, cx).await?;
    let (reading, left) = self
      .read_passing_claim(answer, autonomous.as_ref(), checks, budget, api, cx)
      .await?;
    let newest_input = newest_input(&conversation, cx).await?;
    let Step {
      continuation,
      abort,
    } = commit_step(
      &conversation,
      StepInput {
        task_id,
        input,
        autonomous,
        answer: AnswerAt {
          stop_reason: answer.stop_reason,
          checks,
          reading,
          left,
        },
        limits,
        work,
        newest_input,
        session: SessionTerms { budget },
      },
      cx,
    )
    .await?;
    match abort {
      Some(error) => Err(SessionError::other(error)),
      None => Ok(continuation),
    }
  }

  async fn read_passing_claim(
    &self,
    answer: &AssistantMessage,
    autonomous: Option<&AutonomousDocState>,
    checks: AnswerChecks,
    budget: SessionBudget,
    api: &HookApi,
    cx: &Context,
  ) -> SessionResult<(Reading, Vec<String>)> {
    let Some(autonomous) = autonomous else {
      return Ok((Reading::Unread, Vec::new()));
    };
    Ok(
      match decide(
        autonomous,
        answer.stop_reason,
        checks,
        budget.rule(),
        Reading::Unread,
      )? {
        AutonomousYield::Ask => judge_answer(&*self.judge, api.conversation_id(), answer, cx).await,
        AutonomousYield::Inactive
        | AutonomousYield::Continue { .. }
        | AutonomousYield::Stop { .. }
        | AutonomousYield::Finish { .. } => (Reading::Unread, Vec::new()),
      },
    )
  }

  #[tracing::instrument(skip_all)]
  async fn mark_forced_response(
    &self,
    message: &AssistantMessage,
    api: &HookApi,
    cx: &Context,
  ) -> SessionResult<()> {
    if answer_of(message.stop_reason) != Some(eukhe_bend::rules::autonomous::Answer::Settled) {
      return Ok(());
    }
    let conversation_id = api.conversation_id();
    let forced = read_doc(api, &DIRECTORS_DOC, conversation_id, cx)
      .await?
      .and_then(|state| state.forced_tool());
    if forced.is_none() {
      return Ok(());
    }
    let calls: Vec<String> = message
      .content
      .iter()
      .filter_map(|block| match block {
        AssistantContentBlock::ToolCall(call) => Some(call.name.clone()),
        AssistantContentBlock::Text(_) | AssistantContentBlock::Thinking(_) => None,
      })
      .collect();
    self
      .conversation(conversation_id, cx)
      .await?
      .commit(
        move |tx| async move {
          let (draft, mut state) = open_doc(&tx, &DIRECTORS_DOC, conversation_id).await?;
          for index in (0..state.stack.len()).rev() {
            let LayerKind::ForceTool {
              tool,
              tries,
              called,
              missed,
            } = &mut state.stack[index].kind
            else {
              continue;
            };
            if *called {
              continue;
            }
            let failed = if calls.contains(tool) {
              *called = true;
              None
            } else {
              *missed += 1;
              (*missed > *tries).then(|| ForcedToolError::NotCalled {
                tool: tool.clone(),
                attempts: *missed,
              })
            };
            if let Some(error) = failed {
              state.stack.remove(index);
              tx.append_entry(conversation_id, forced_call_failure(&error)?)
                .await?;
            }
            return write_doc(&draft, &state);
          }
          Ok(())
        },
        cx,
      )
      .await
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SessionTerms {
  budget: SessionBudget,
}

#[derive(Debug, Default, PartialEq)]
struct Pass {
  verdicts: Vec<Verdict>,
  reminders: Vec<String>,
  continuation: Option<(String, InputOrigin)>,
  autonomous_continued: Option<AutonomousDocState>,
  left_row: Option<EntryDraft>,
  autonomous_stopped: Option<AutonomousDocState>,
  abort: Option<ForcedToolError>,
  stall: Option<Stall>,
  notice: Option<(String, EntryDraft)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RunCheck {
  stall: Stall,
  cap: u64,
}

fn run_check(
  prior: Option<&RunProgress>,
  input: Option<SubmissionId>,
  work: u64,
  cap: u64,
) -> RunCheck {
  let last = prior.map(|prior| Last {
    same_run: prior.input == input,
    stalls: prior.stalls,
    work: prior.work,
  });
  RunCheck {
    stall: stall_check(cap, compared(last), work),
    cap,
  }
}

fn no_progress_notice(stalls: u64, now: u64) -> SessionResult<(String, EntryDraft)> {
  let reason = no_progress_reason(stalls);
  let row = custom_entry_draft(
    DIRECTOR_NOTICE_CUSTOM_TYPE,
    UserContent::Text(format!("The autonomous run ended, not done: {reason}.")),
    true,
    Some(serde_json::json!({ "stop": "noProgress", "stalls": stalls })),
    now,
  )?;
  Ok((reason, row))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AnswerAt {
  stop_reason: StopReason,
  checks: AnswerChecks,
  reading: Reading,
  left: Vec<String>,
}

fn begin(
  mut stack: Vec<Layer>,
  previous: Option<RunLoop>,
  input: Option<SubmissionId>,
  autonomous: &AutonomousDocState,
  limits: DirectorLimits,
) -> Loop {
  let left = if let Some(run) = previous.filter(|run| run.input == input && run.end.is_none()) {
    run.left
  } else {
    stack
      .iter_mut()
      .filter(|layer| layer.kind == LayerKind::Autonomous)
      .for_each(|layer| layer.budget = limits.max_steps);
    limits.max_steps
  };
  if autonomous.enabled
    && !stack
      .iter()
      .any(|layer| layer.kind == LayerKind::Autonomous)
  {
    stack.insert(
      0,
      Layer {
        kind: LayerKind::Autonomous,
        budget: limits.max_steps,
      },
    );
  }
  Loop {
    left,
    stack,
    end: None,
  }
}

fn judge(
  stack: &[Layer],
  autonomous: &AutonomousDocState,
  answer: &AnswerAt,
  check: RunCheck,
  session: SessionTerms,
  now: u64,
) -> SessionResult<Pass> {
  let mut pass = Pass::default();
  for layer in stack.iter().rev() {
    let verdict = match &layer.kind {
      LayerKind::Autonomous => {
        if autonomous.enabled {
          autonomous_verdict(&mut pass, autonomous, answer, check, session, now)?
        } else {
          Verdict::Leave
        }
      }
      LayerKind::Reminder { text } => {
        pass.reminders.push(text.clone());
        Verdict::Lead
      }
      LayerKind::ForceTool {
        tool,
        called,
        missed,
        ..
      } => {
        if *called {
          Verdict::Leave
        } else if layer.budget > 0 {
          pass.continuation = Some((
            format!("[director: forced call to `{tool}`]"),
            InputOrigin::Director,
          ));
          Verdict::Again
        } else {
          pass.abort = Some(ForcedToolError::NotCalled {
            tool: tool.clone(),
            attempts: *missed,
          });
          Verdict::Abort
        }
      }
    };
    let decisive = !matches!(verdict, Verdict::Defer | Verdict::Leave | Verdict::Lead);
    pass.verdicts.push(verdict);
    if decisive {
      break;
    }
  }
  Ok(pass)
}

fn autonomous_verdict(
  pass: &mut Pass,
  autonomous: &AutonomousDocState,
  answer: &AnswerAt,
  check: RunCheck,
  session: SessionTerms,
  now: u64,
) -> SessionResult<Verdict> {
  let (text, origin, next, left_row) = match decide(
    autonomous,
    answer.stop_reason,
    answer.checks,
    session.budget.rule(),
    answer.reading,
  )? {
    AutonomousYield::Inactive | AutonomousYield::Ask => return Ok(Verdict::Yield),
    AutonomousYield::Stop { next, .. } => {
      pass.autonomous_stopped = Some(next);
      return Ok(Verdict::Yield);
    }
    AutonomousYield::Continue { text, nudge, next } => {
      (text, InputOrigin::Autonomous { nudge }, next, None)
    }
    AutonomousYield::Finish { next } => (
      left_continuation(&answer.left),
      InputOrigin::Director,
      next,
      Some(left_notice(&answer.left)?),
    ),
  };
  pass.stall = Some(check.stall);
  let end = check.cap.saturating_mul(2);
  let text = match check.stall {
        Stall::Stop { stalls } => {
            pass.autonomous_stopped = Some(AutonomousDocState {
                last_stop: Some(AutonomousStop::NoProgress { stalls }),
                ..autonomous.clone()
            });
            pass.notice = Some(no_progress_notice(stalls, now)?);
            return Ok(Verdict::Yield);
        }
        Stall::Go { stalls: 0 } => text,
        Stall::Go { stalls } => format!(
            "{text}\n\n[autonomous: no progress] {stalls} autonomous continuations in a row made no tool call with a new result. Take one concrete step that changes something now. At {end} in a row the run ends, not done."
        ),
        Stall::Steer { stalls } => format!(
            "{text}\n\n[autonomous: change approach] {stalls} autonomous continuations in a row made no tool call with a new result: the current approach is not working. Change it: try another method, use a read-only helper to investigate, or re-plan the remaining work, then keep going. At {end} continuations in a row with no progress the run ends, not done."
        ),
    };
  pass.continuation = Some((text, origin));
  pass.autonomous_continued = Some(next);
  pass.left_row = left_row;
  Ok(Verdict::Again)
}

#[derive(Debug)]
struct StepInput {
  task_id: TaskId,
  input: Option<SubmissionId>,
  autonomous: Option<AutonomousDocState>,
  answer: AnswerAt,
  limits: DirectorLimits,
  work: u64,
  newest_input: Option<EntryId>,
  session: SessionTerms,
}

#[derive(Debug)]
struct Step {
  continuation: Option<(String, InputOrigin)>,
  abort: Option<ForcedToolError>,
}

#[tracing::instrument(skip_all)]
async fn commit_step(
  conversation: &Conversation,
  step: StepInput,
  cx: &Context,
) -> SessionResult<Step> {
  let conversation_id = conversation.id();
  conversation
    .commit(
      move |tx| async move {
        let StepInput {
          task_id,
          input,
          autonomous,
          answer,
          limits,
          work,
          newest_input,
          session,
        } = step;
        let now = now_millis();
        let (loop_draft, mut loop_state) = open_doc(&tx, &LOOP_DOC, conversation_id).await?;
        let (autonomous_draft, autonomous_state) = match autonomous {
          Some(_) => {
            let (draft, state) = open_doc(&tx, &AUTONOMOUS_DOC, conversation_id).await?;
            (Some(draft), state)
          }
          None => (None, AutonomousDocState::initial()),
        };
        let (directors_draft, mut state) = open_doc(&tx, &DIRECTORS_DOC, conversation_id).await?;
        let run = begin(state.stack, state.run, input, &autonomous_state, limits);
        let check = run_check(
          loop_state.progress.as_ref(),
          input,
          work,
          limits.stall_steps,
        );
        let pass = judge(&run.stack, &autonomous_state, &answer, check, session, now)?;
        let ticked = run.tick(&pass.verdicts, limits.bound());
        state.stack = ticked.stack;
        state.run = Some(RunLoop {
          input,
          left: ticked.left,
          end: ticked.end,
        });
        let (no_progress, notice) = pass.notice.unzip();
        state.found_left = found_left(
          state.found_left.as_ref(),
          input,
          no_progress,
          answer.reading,
          &answer.left,
          newest_input,
        );
        write_doc(&directors_draft, &state)?;
        if let Some(stall) = pass.stall {
          loop_state.progress = Some(RunProgress {
            input,
            work,
            stalls: stall.stalls(),
          });
        }
        let (outcome, next, left_row) = match (ticked.end, pass.continuation) {
          (None, Some((text, origin))) => {
            let mut parts = pass.reminders;
            parts.push(text);
            let text = parts.join("\n\n");
            (
              YieldOutcome::Continue { text, origin },
              pass.autonomous_continued,
              pass.left_row,
            )
          }
          (None, None) | (Some(End::Hand | End::Failed), _) => {
            (YieldOutcome::End, pass.autonomous_stopped, None)
          }
        };
        if let (Some(next), Some(draft)) = (next, autonomous_draft) {
          write_doc(&draft, &next)?;
        }
        loop_state.yield_record = Some(YieldRecord { task_id, outcome });
        write_doc(&loop_draft, &loop_state)?;
        if let Some(left_row) = left_row {
          tx.append_entry(conversation_id, left_row).await?;
        }
        if let Some(notice) = notice {
          tx.append_entry(conversation_id, notice).await?;
        }
        let abort = pass.abort.filter(|_| ticked.end == Some(End::Failed));
        if let Some(error) = &abort {
          tx.append_entry(conversation_id, forced_call_failure(error)?)
            .await?;
        }
        Ok(Step {
          continuation: loop_state
            .yield_record
            .and_then(YieldRecord::into_continuation),
          abort,
        })
      },
      cx,
    )
    .await
}

fn forced_call_failure(error: &ForcedToolError) -> SessionResult<EntryDraft> {
  Ok(custom_entry_draft(
    DIRECTOR_NOTICE_CUSTOM_TYPE,
    UserContent::Text(format!("{error}. The forced call left the Director stack.")),
    true,
    Some(serde_json::to_value(error).map_err(SessionError::other)?),
    now_millis(),
  )?)
}

#[cfg(test)]
mod tests {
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

  fn working() -> SessionTerms {
    SessionTerms {
      budget: SessionBudget::Working,
    }
  }

  fn check(stall: Stall) -> RunCheck {
    RunCheck {
      stall,
      cap: crate::durable::directors::DEFAULT_STALL_STEPS,
    }
  }

  fn answer() -> AnswerAt {
    AnswerAt {
      stop_reason: StopReason::Stop,
      checks: AnswerChecks::Unchecked,
      reading: Reading::Unread,
      left: Vec::new(),
    }
  }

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
            crate::autonomous::autonomous_continuation_text(&run.continuation_prompt),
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

  #[test]
  fn a_stalled_autonomous_run_is_steered_then_ends_not_done() {
    let run = running();
    let stack = autonomous_stack();
    let at = |stall| judge(&stack, &run, &answer(), check(stall), working(), 7).expect("judge");
    let prompt = crate::autonomous::autonomous_continuation_text(&run.continuation_prompt);
    let continuation = |stalls| match at(Stall::Go { stalls }).continuation {
      Some((text, _)) => text,
      None => panic!("a continuation"),
    };
    assert_eq!(continuation(0), prompt);
    assert_eq!(
            continuation(2),
            format!("{prompt}\n\n[autonomous: no progress] 2 autonomous continuations in a row made no tool call with a new result. Take one concrete step that changes something now. At 6 in a row the run ends, not done.")
        );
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
}
