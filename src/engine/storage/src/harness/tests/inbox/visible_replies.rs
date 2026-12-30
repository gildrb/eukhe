use eukhe_ai::providers::faux::faux_thinking;
use eukhe_ai::types::ToolChoice;
use eukhe_types::input_origin::{InputOrigin, Report};
use eukhe_types::pi_ai::{TextContent, UserContentBlock};

use super::*;
use crate::harness::types::InputEntry;

#[derive(Debug, PartialEq, Eq)]
enum Request {
  Ordinary,
  Prompted,
  TextOnly,
}

use Request::{Ordinary, Prompted, TextOnly};

#[derive(Default)]
struct Observed {
  requests: Vec<Request>,
  calls: Vec<String>,
  yields: usize,
}

struct Work {
  setup: ChatSetup,
  gate: Deferred,
  observed: Arc<Mutex<Observed>>,
}

impl Work {
  fn new() -> Self {
    let setup = chat_setup(RegisterFauxProviderOptions::default());
    let gate = deferred();
    let observed = Arc::new(Mutex::new(Observed::default()));
    let yields = Arc::clone(&observed);
    add_hooks(
      &setup.registry,
      generation_task(),
      GenerationHooks {
        visible_replies: Some(Arc::new(|_, _| futures::future::ready(Ok(true)).boxed())),
        on_yield: Some(Arc::new(move |_, _, _| {
          yields.lock().unwrap().yields += 1;
          futures::future::ready(Ok(None)).boxed()
        })),
        ..GenerationHooks::default()
      },
      None,
    )
    .unwrap();
    let calls = Arc::clone(&observed);
    let release = gate.clone();
    let tick = define_tool(ToolRegistration::new(
      "tick",
      "Report a completed step",
      empty_object_schema(),
      move |_, api, _| {
        calls.lock().unwrap().calls.push(api.call_id().to_owned());
        let wait = release.wait();
        async move {
          wait.await;
          Ok(ToolExecutionResult {
            output: Some(vec![UserContentBlock::Text(TextContent::new(
              api.call_id(),
            ))]),
            ..ToolExecutionResult::default()
          })
        }
      },
    ));
    add_tool(&setup.registry, tick, None).unwrap();
    Self {
      setup,
      gate,
      observed,
    }
  }

  fn step(&self, message: AssistantMessage) -> FauxResponseStep {
    let observed = Arc::clone(&self.observed);
    FauxResponseStep::factory(move |request, options, _, _| {
      let choice = options.and_then(|options| options.tool_choice.as_ref());
      let mode = if matches!(choice, Some(ToolChoice::None)) {
        TextOnly
      } else if matches!(request.messages(), [.., Message::User(_), Message::User(_)]) {
        Prompted
      } else {
        Ordinary
      };
      observed.lock().unwrap().requests.push(mode);
      Ok(message.clone())
    })
  }
}

fn calls(ids: &[&str]) -> AssistantMessage {
  faux_assistant_message(
    ids
      .iter()
      .map(|id| faux_tool_call("tick", PiJsonObject::new(), Some((*id).to_owned())))
      .collect::<Vec<_>>(),
    FauxAssistantMessageOptions {
      stop_reason: Some(StopReason::ToolUse),
      ..FauxAssistantMessageOptions::default()
    },
  )
}

fn custom(draft: InputSubmissionDraft) -> InputSubmissionDraft {
  InputSubmissionDraft {
    entry: Some(InputEntry {
      kind: "card".to_owned(),
      data: None,
    }),
    ..draft
  }
}

#[tokio::test]
async fn a_custom_user_steer_requests_text_during_a_director_run() {
  let work = Work::new();
  work.setup.faux.set_responses(vec![
    work.step(calls(&["a"])),
    work.step(calls(&["b"])),
    work.step(answer("two files")),
    work.step(answer("complete")),
  ]);
  let OpenChat { harness, root } = open_chat(memory(), &work.setup, None).await.unwrap();
  let task = submit(
    &root,
    InputSubmissionDraft {
      origin: InputOrigin::Director,
      ..input("index files")
    },
  )
  .await;
  tool_running(&harness, &root).await;
  let steer = submit(&root, custom(input_when("status", WhenBusy::Steer))).await;
  work.gate.resolve(());
  let settled = settle(&steer).await;
  let entries = all_entries(&root, context()).await.unwrap();
  assert_eq!(
    last(&transcript(&entries), 5),
    [
      "card:status",
      "pi.assistant",
      "pi.tool-result",
      "pi.assistant:two files",
      "pi.assistant:complete",
    ]
  );
  let final_id = entries.last().unwrap().id;
  assert_done(&settled, Some(final_id));
  assert_done(&status(&task).await, Some(final_id));
  harness.close(context()).await.unwrap();
  let observed = work.observed.lock().unwrap();
  assert_eq!(observed.requests, [Ordinary, Prompted, TextOnly, Ordinary]);
  assert_eq!(observed.yields, 1);
}

#[tokio::test]
async fn answers_a_busy_steer_between_tool_rounds_without_settling_or_draining_follow_ups() {
  let work = Work::new();
  let finish = gated(answer("complete"));
  work.setup.faux.set_responses(vec![
    work.step(calls(&["a", "b"])),
    work.step(calls(&["c", "d"])),
    work.step(answer("two files")),
    work.step(calls(&["e"])),
    finish.step.clone(),
    work.step(answer("next")),
  ]);
  let OpenChat { harness, root } = open_chat(memory(), &work.setup, None).await.unwrap();
  let task = submit(&root, input("index files")).await;
  tool_running(&harness, &root).await;
  let later = submit(&root, input_when("later", WhenBusy::FollowUp)).await;
  let steer = submit(&root, input_when("how many so far", WhenBusy::Steer)).await;
  assert_eq!(
    status(&steer).await.state.status(),
    SubmissionStatus::Queued
  );
  work.gate.resolve(());
  wait_for(|| async { finish.reached.is_settled() }, 5000).await;
  for submission in [&task, &steer] {
    assert_eq!(
      status(submission).await.state.status(),
      SubmissionStatus::Placed
    );
  }
  assert_eq!(inbox(&harness, &root).await, [(later.id(), "followUp")]);
  assert_eq!(work.observed.lock().unwrap().yields, 0);
  finish.release();
  let settled = settle(&later).await;
  let entries = all_entries(&root, context()).await.unwrap();
  assert_eq!(
    transcript(&entries),
    [
      "pi.user:index files",
      "pi.assistant",
      "pi.tool-result",
      "pi.tool-result",
      "pi.user:how many so far",
      "pi.assistant",
      "pi.tool-result",
      "pi.tool-result",
      "pi.assistant:two files",
      "pi.assistant",
      "pi.tool-result",
      "pi.assistant:complete",
      "pi.user:later",
      "pi.assistant:next",
    ]
  );
  let answers = assistant_entries(&entries);
  for submission in [&task, &steer] {
    assert_done(&status(submission).await, Some(answers[4].id));
  }
  assert_done(&settled, Some(answers[5].id));
  harness.close(context()).await.unwrap();
  let mut observed = work.observed.lock().unwrap();
  observed.calls.sort_unstable();
  assert_eq!(observed.calls, ["a", "b", "c", "d", "e"]);
  assert_eq!(
    observed.requests,
    [Ordinary, Prompted, TextOnly, Ordinary, Ordinary]
  );
  assert_eq!(observed.yields, 2);
}

#[tokio::test]
async fn answering_alongside_a_call_keeps_tools_available_without_an_extra_turn() {
  let work = Work::new();
  let mut reply = calls(&["b"]);
  reply.content.insert(0, faux_text("one file"));
  work.setup.faux.set_responses(vec![
    work.step(calls(&["a"])),
    work.step(reply),
    work.step(calls(&["c"])),
    work.step(answer("complete")),
  ]);
  let OpenChat { harness, root } = open_chat(memory(), &work.setup, None).await.unwrap();
  let task = submit(&root, input("index files")).await;
  tool_running(&harness, &root).await;
  let steer = submit(&root, input_when("status", WhenBusy::Steer)).await;
  work.gate.resolve(());
  let settled = settle(&steer).await;
  let entries = all_entries(&root, context()).await.unwrap();
  let final_id = entries.last().unwrap().id;
  assert_done(&settled, Some(final_id));
  assert_done(&status(&task).await, Some(final_id));
  assert_eq!(
    last(&transcript(&entries), 5),
    [
      "pi.assistant:one file",
      "pi.tool-result",
      "pi.assistant",
      "pi.tool-result",
      "pi.assistant:complete",
    ]
  );
  harness.close(context()).await.unwrap();
  let observed = work.observed.lock().unwrap();
  assert_eq!(observed.requests, [Ordinary, Prompted, Ordinary, Ordinary]);
  assert_eq!(observed.calls, ["a", "b", "c"]);
}

#[tokio::test]
async fn a_queued_custom_user_starts_updates_after_a_silent_custom_report_run() {
  let work = Work::new();
  let mut responses: Vec<_> = (0..8)
    .map(|id| work.step(calls(&[&id.to_string()])))
    .collect();
  responses.push(work.step(answer("report processed")));
  let step = FauxResponseStep::factory(|_, options, state, _| {
    let choice = options.and_then(|options| options.tool_choice.as_ref());
    if matches!(choice, Some(ToolChoice::None)) {
      Ok(answer("working"))
    } else {
      Ok(calls(&[&state.call_count.to_string()]))
    }
  });
  responses.extend(std::iter::repeat_n(step, 8));
  responses.push(answer("complete").into());
  work.setup.faux.set_responses(responses);
  let OpenChat { harness, root } = open_chat(memory(), &work.setup, None).await.unwrap();
  let report = submit(
    &root,
    custom(InputSubmissionDraft {
      origin: InputOrigin::Report {
        report: Report::BashDone {
          pid: 7,
          exit_code: 0,
          stopped_by: None,
        },
      },
      ..input("job finished")
    }),
  )
  .await;
  tool_running(&harness, &root).await;
  let user = submit(&root, custom(input_when("index files", WhenBusy::FollowUp))).await;
  work.gate.resolve(());
  let settled = settle(&user).await;
  let entries = all_entries(&root, context()).await.unwrap();
  let rows = transcript(&entries);
  assert!(rows
    .windows(2)
    .any(|pair| pair == ["pi.assistant:report processed", "card:index files"]));
  assert!(rows.iter().any(|row| row == "pi.assistant:working"));
  assert_done(&status(&report).await, None);
  assert_done(&settled, Some(entries.last().unwrap().id));
  harness.close(context()).await.unwrap();
  let observed = work.observed.lock().unwrap();
  assert!(observed.requests.iter().all(|mode| *mode == Ordinary));
  assert_eq!(observed.yields, 2);
}

#[tokio::test]
async fn prolonged_silence_gets_recurring_updates_without_resetting_the_tool_cap() {
  recurring_updates(input("index files"), None).await;
}

#[tokio::test]
async fn a_custom_user_turn_gets_updates_during_prolonged_silence() {
  recurring_updates(custom(input("index files")), None).await;
}

#[tokio::test]
async fn a_thinking_only_first_attempt_does_not_disable_updates_on_retry() {
  let thinking = faux_assistant_message(
    vec![faux_thinking("I should check the files.")],
    FauxAssistantMessageOptions::default(),
  );
  recurring_updates(input("index files"), Some(thinking)).await;
}

async fn recurring_updates(draft: InputSubmissionDraft, initial: Option<AssistantMessage>) {
  let work = Work::new();
  work.gate.resolve(());
  work
    .setup
    .settings
    .update(|settings| settings.max_tool_rounds = Some(16));
  let step = FauxResponseStep::factory(|_, options, state, _| {
    let choice = options.and_then(|options| options.tool_choice.as_ref());
    if matches!(choice, Some(ToolChoice::None)) {
      Ok(answer("working"))
    } else {
      Ok(calls(&[&state.call_count.to_string()]))
    }
  });
  let responses = initial
    .into_iter()
    .map(FauxResponseStep::from)
    .chain(std::iter::repeat_n(step, 32))
    .collect();
  work.setup.faux.set_responses(responses);
  let OpenChat { harness, root } = open_chat(memory(), &work.setup, None).await.unwrap();
  let task = submit(&root, draft).await;
  assert_unanswered(&settle(&task).await, "run_limit");
  let entries = all_entries(&root, context()).await.unwrap();
  let mut since_update = 0;
  let mut updates = 0;
  for row in transcript(&entries) {
    match row.as_str() {
      "pi.tool-result" => since_update += 1,
      "pi.assistant:working" => {
        assert!(since_update > 1);
        since_update = 0;
        updates += 1;
      }
      _ => {}
    }
  }
  assert!(updates >= 2);
  assert_eq!(work.observed.lock().unwrap().calls.len(), 16);
  harness.close(context()).await.unwrap();
}

#[tokio::test]
async fn a_background_report_and_a_queued_follow_up_do_not_request_an_answer_mid_run() {
  let work = Work::new();
  let mut responses: Vec<_> = (0..8)
    .map(|id| work.step(calls(&[&id.to_string()])))
    .collect();
  responses.extend([work.step(answer("finished")), work.step(answer("next"))]);
  work.setup.faux.set_responses(responses);
  let OpenChat { harness, root } = open_chat(memory(), &work.setup, None).await.unwrap();
  let task = submit(
    &root,
    InputSubmissionDraft {
      origin: InputOrigin::Director,
      ..input("run")
    },
  )
  .await;
  tool_running(&harness, &root).await;
  let report = submit(
    &root,
    InputSubmissionDraft {
      origin: InputOrigin::Report {
        report: Report::BashDone {
          pid: 7,
          exit_code: 0,
          stopped_by: None,
        },
      },
      ..input_when("ready?", WhenBusy::Steer)
    },
  )
  .await;
  let later = submit(&root, input_when("later", WhenBusy::FollowUp)).await;
  work.gate.resolve(());
  let settled = settle(&later).await;
  let entries = all_entries(&root, context()).await.unwrap();
  let answers = assistant_entries(&entries);
  assert_done(&status(&task).await, Some(answers[8].id));
  assert_done(&status(&report).await, Some(answers[8].id));
  assert_done(&settled, Some(answers[9].id));
  harness.close(context()).await.unwrap();
  let observed = work.observed.lock().unwrap();
  assert!(observed.requests.iter().all(|mode| *mode == Ordinary));
  assert_eq!(observed.calls.len(), 8);
}

#[tokio::test]
async fn a_reopened_checkpoint_rejects_an_invalid_call_then_resumes_after_text() {
  let work = Work::new();
  let interrupted = gated(answer("lost"));
  work.setup.faux.set_responses(vec![
    work.step(calls(&["first"])),
    work.step(calls(&["second"])),
    interrupted.step.clone(),
    work.step(calls(&["forbidden"])),
    work.step(answer("two files")),
    work.step(calls(&["third"])),
    work.step(answer("complete")),
  ]);
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("session");
  let OpenChat { harness, root } = open_chat(jsonl(&path).await, &work.setup, None)
    .await
    .unwrap();
  let task = submit(&root, input("index files")).await.id();
  tool_running(&harness, &root).await;
  let steer = submit(&root, input_when("status", WhenBusy::Steer))
    .await
    .id();
  work.gate.resolve(());
  wait_for(|| async { interrupted.reached.is_settled() }, 5000).await;
  harness.close(context()).await.unwrap();

  let OpenChat { harness, root } = open_chat(jsonl(&path).await, &work.setup, None)
    .await
    .unwrap();
  harness.wait_for_idle(context()).await.unwrap();
  let entries = all_entries(&root, context()).await.unwrap();
  assert_eq!(
    last(&transcript(&entries), 4),
    [
      "pi.assistant:two files",
      "pi.assistant",
      "pi.tool-result",
      "pi.assistant:complete",
    ]
  );
  for id in [task, steer] {
    let handle = harness.submission(id, context()).await.unwrap().unwrap();
    assert_done(&status(&handle).await, Some(entries.last().unwrap().id));
  }
  harness.close(context()).await.unwrap();
  let observed = work.observed.lock().unwrap();
  assert_eq!(observed.calls, ["first", "second", "third"]);
  assert_eq!(
    observed.requests,
    [Ordinary, Prompted, TextOnly, TextOnly, Ordinary, Ordinary]
  );
  assert_eq!(observed.yields, 1);
}

#[tokio::test]
async fn repeated_invalid_checkpoints_fail_without_executing_or_restricting_the_next_run() {
  let work = Work::new();
  let mut responses = vec![work.step(calls(&["first"])), work.step(calls(&["second"]))];
  responses.extend((0..10).map(|id| work.step(calls(&[&format!("forbidden{id}")]))));
  work.setup.faux.set_responses(responses);
  let OpenChat { harness, root } = open_chat(memory(), &work.setup, None).await.unwrap();
  let task = submit(&root, input("index files")).await;
  tool_running(&harness, &root).await;
  let steer = submit(&root, input_when("status", WhenBusy::Steer)).await;
  work.gate.resolve(());
  assert_unanswered(&settle(&task).await, "model_error");
  assert_unanswered(&status(&steer).await, "model_error");
  assert!(work.setup.faux.get_pending_response_count() > 0);

  work.setup.faux.set_responses(vec![
    work.step(calls(&["fresh"])),
    work.step(answer("finished")),
  ]);
  let next = submit(&root, input("new task")).await;
  assert_done(&settle(&next).await, None);
  harness.close(context()).await.unwrap();
  let observed = work.observed.lock().unwrap();
  assert_eq!(observed.calls, ["first", "second", "fresh"]);
  assert!(matches!(
    observed.requests.as_slice(),
    [Ordinary, Prompted, TextOnly, TextOnly, retries @ .., Ordinary, Ordinary]
      if retries.iter().all(|mode| *mode == TextOnly)
  ));
  assert_eq!(observed.yields, 1);
}
