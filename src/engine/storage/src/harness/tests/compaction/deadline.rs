use std::sync::Arc;
use std::time::Duration;

use eukhe_ai::providers::faux::{faux_text, faux_thinking};
use eukhe_chord::json::JsonValue;
use eukhe_types::pi_ai::{Message, StopReason};
use futures::FutureExt;
use tokio::time::{advance, sleep, timeout, Instant};

use super::{
  answer, compact, failure, first_user_text, gated, kinds, live, open, result, step, submit, text,
  turn, user_text, window_setup, with_stop, Chat, OpenOptions, BLOCKING, OVERFLOW,
};
use crate::harness::live::LiveState;
use crate::harness::tests::chat_support::all_entries;
use crate::harness::tests::support::{add_hooks, compaction_task, context};
use crate::harness::tests::task_support::deferred;
use crate::harness::types::{CompactionHooks, CompactionPolicy, ConversationAbortOptions};
use crate::types::{SubmissionStatus, TaskOutcome};

const FIRST: &str = "Preserve the original path: /tmp/café.\nDo not rename it.";
const SECOND: &str = "Keep both  spaces in the filename.";
const TIMED: CompactionPolicy = CompactionPolicy {
  max_request_ms: 50.0,
  ..BLOCKING
};

async fn session(window: u64) -> Chat {
  let setup = window_setup(window);
  let start = Instant::now();
  setup.set_now(move || 1_000.0 + (start.elapsed().as_secs_f64() * 1_000.0).round());
  open(OpenOptions {
    setup: Some(setup),
    ..OpenOptions::default()
  })
  .await
}

async fn prepared(window: u64) -> Chat {
  let chat = session(window).await;
  chat.faux.agent(with_stop(
    vec![
      faux_thinking("private reasoning"),
      faux_text(text("old answer", 300)),
    ],
    StopReason::Stop,
  ));
  let first = submit(&chat, FIRST).await;
  assert_eq!(
    first.wait(context()).await.unwrap().state.status(),
    SubmissionStatus::Done
  );
  turn(&chat, SECOND, &text("another answer", 300)).await;
  turn(
    &chat,
    &text("retained question", 65),
    &text("retained reply", 65),
  )
  .await;
  chat.set_policy(TIMED);
  chat
}

// Deliberately ignore the abort signal: settling must not depend on provider cooperation.
fn late_summary(chat: &Chat, delay_ms: u64) {
  chat.faux.summary(step(move |_| async move {
    sleep(Duration::from_millis(delay_ms)).await;
    answer("late provider reply")
  }));
}

async fn recovers(chat: Chat, reason: &str, agent_sends: usize, summary_sends: usize) {
  let before = all_entries(&chat.root, context()).await.unwrap();
  let current = text("current input", 65);
  chat.faux.agent(answer("finished"));
  let input = submit(&chat, &current).await;
  let settled = timeout(Duration::from_millis(100), input.wait(context()))
    .await
    .expect("the generation must resume without waiting for a late reply")
    .unwrap();
  assert_eq!(settled.state.status(), SubmissionStatus::Done);
  let request = chat.faux.last_agent_messages();
  let checkpoint = first_user_text(&request);
  assert!(checkpoint.contains(FIRST));
  assert!(checkpoint.contains(SECOND));
  assert!(!checkpoint.contains("private reasoning"));
  assert!(!checkpoint.contains("late provider reply"));
  assert!(!checkpoint.contains("retained question"));
  assert!(!checkpoint.contains(&current));
  assert!(matches!(request.first(), Some(Message::System(_))));
  assert_eq!(
    request[2..]
      .iter()
      .map(|message| user_text(Some(message)))
      .collect::<Vec<_>>(),
    [
      text("retained question", 65),
      text("retained reply", 65),
      current
    ]
  );
  let after = all_entries(&chat.root, context()).await.unwrap();
  assert_eq!(after[..before.len()], before);
  let mut markers = after.iter().filter(|entry| entry.kind == "pi.compaction");
  let marker = markers.next().expect("a durable checkpoint");
  assert!(markers.next().is_none());
  assert_eq!(
    marker.data.as_ref().unwrap()["reason"],
    JsonValue::from(reason)
  );
  assert_eq!(
    user_text(marker.model.as_ref().and_then(|model| model.first())),
    checkpoint
  );
  advance(Duration::from_secs(1)).await;
  assert_eq!(all_entries(&chat.root, context()).await.unwrap(), after);
  assert_eq!(chat.faux.agent_requests().len(), agent_sends);
  assert_eq!(chat.faux.summary_requests().len(), summary_sends);
  assert_eq!(live(&chat).await, LiveState::default());
  chat.harness.close(context()).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn threshold_timeout_resumes_once_without_waiting_for_a_late_provider() {
  let chat = prepared(1100).await;
  late_summary(&chat, 500);
  recovers(chat, "threshold", 4, 1).await;
}

#[tokio::test(start_paused = true)]
async fn overflow_timeout_retries_the_input_once_with_the_local_checkpoint() {
  let chat = prepared(100_000).await;
  chat.faux.agent(failure(OVERFLOW));
  late_summary(&chat, 500);
  recovers(chat, "overflow", 5, 1).await;
}

fn delayed_hook(chat: &Chat, delay_ms: u64) {
  add_hooks(
    &chat.setup.registry,
    compaction_task(),
    CompactionHooks {
      before_compact: Some(Arc::new(move |_, _, _| {
        async move {
          sleep(Duration::from_millis(delay_ms)).await;
          Ok(None)
        }
        .boxed()
      })),
    },
    None,
  )
  .unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_stalled_hook_cannot_start_another_summary_after_the_deadline() {
  let chat = prepared(1100).await;
  delayed_hook(&chat, 500);
  recovers(chat, "threshold", 4, 0).await;
}

#[tokio::test(start_paused = true)]
async fn a_hook_returning_none_does_not_restart_the_provider_budget() {
  let chat = prepared(1100).await;
  delayed_hook(&chat, 35);
  late_summary(&chat, 35);
  recovers(chat, "threshold", 4, 1).await;
}

#[tokio::test(start_paused = true)]
async fn manual_timeout_reports_failure_instead_of_substituting_a_checkpoint() {
  let chat = prepared(1100).await;
  late_summary(&chat, 500);
  let id = compact(&chat, Some("focus on paths")).await;
  let outcome = timeout(Duration::from_millis(100), result(&chat, id))
    .await
    .unwrap();
  let TaskOutcome::Failed { error, .. } = outcome else {
    panic!("expected a manual timeout, got {outcome:?}");
  };
  assert_eq!(
    error.detail.unwrap()["reason"],
    JsonValue::from("summary_deadline")
  );
  assert_eq!(chat.faux.summary_requests().len(), 1);
  assert!(!kinds(&chat.root)
    .await
    .iter()
    .any(|kind| kind == "pi.compaction"));
  assert_eq!(live(&chat).await, LiveState::default());
  chat.harness.close(context()).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn no_smaller_safe_checkpoint_fails_without_losing_the_user_request() {
  let chat = session(1100).await;
  turn(&chat, &text("mandatory", 750), "ok").await;
  turn(&chat, &text("recent", 65), &text("reply", 65)).await;
  chat.set_policy(TIMED);
  late_summary(&chat, 500);
  let input = submit(&chat, &text("current", 65)).await;
  let settled = input.wait(context()).await.unwrap();
  assert_eq!(settled.state.status(), SubmissionStatus::Unanswered);
  assert_eq!(settled.state.reason(), Some("model_error"));
  assert_eq!(chat.faux.summary_requests().len(), 1);
  assert_eq!(chat.faux.agent_requests().len(), 2);
  assert!(!kinds(&chat.root)
    .await
    .iter()
    .any(|kind| kind == "pi.compaction"));
  assert_eq!(live(&chat).await, LiveState::default());
  chat.harness.close(context()).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn cancellation_before_the_deadline_never_places_a_late_checkpoint() {
  let chat = prepared(1100).await;
  let reached = deferred();
  let gate = deferred();
  chat
    .faux
    .summary(gated(&gate, answer("late provider reply"), Some(&reached)));
  let input = submit(&chat, &text("current", 65)).await;
  timeout(Duration::from_millis(50), reached.wait())
    .await
    .unwrap();
  chat
    .root
    .abort(ConversationAbortOptions::default(), context())
    .await
    .unwrap();
  let settled = input.wait(context()).await.unwrap();
  assert_eq!(settled.state.status(), SubmissionStatus::Unanswered);
  assert_eq!(settled.state.reason(), Some("aborted"));
  gate.resolve(());
  advance(Duration::from_secs(1)).await;
  assert_eq!(chat.faux.agent_requests().len(), 3);
  assert!(!kinds(&chat.root)
    .await
    .iter()
    .any(|kind| kind == "pi.compaction"));
  assert_eq!(live(&chat).await, LiveState::default());
  chat.harness.close(context()).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn zero_deadline_accepts_the_provider_reply_even_after_the_default_limit() {
  let chat = prepared(1100).await;
  chat.set_policy(CompactionPolicy {
    max_request_ms: 0.0,
    ..BLOCKING
  });
  late_summary(&chat, 301_000);
  turn(&chat, &text("current", 65), "finished").await;
  assert!(first_user_text(&chat.faux.last_agent_messages()).contains("late provider reply"));
  assert_eq!(chat.faux.summary_requests().len(), 1);
  chat.harness.close(context()).await.unwrap();
}
