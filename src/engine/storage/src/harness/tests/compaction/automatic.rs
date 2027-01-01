use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_ai::providers::faux::faux_tool_call;
use eukhe_chord::json::{to_json, JsonValue};
use eukhe_types::pi_ai::{
  JsonObject as PiJsonObject, Message, StopReason, TextContent, UserContent, UserContentBlock,
  UserMessage,
};
use futures::FutureExt;

use super::{
  answer, compact, compaction_tasks, fails_before_the_request, failure, first_user_text, gated,
  history, kinds, live, open, result, step, submission, submission_id, submit, summary, text,
  text_tool, tool_with, turn, user_text, with_stop, Chat, OpenOptions, BACKGROUND, BLOCKING,
  MANUAL, OVERFLOW,
};
use crate::harness::events::{watch_events, AgentEvent};
use crate::harness::live::CompactionStatus;
use crate::harness::tests::chat_support::{all_entries, tools_named, wait_for};
use crate::harness::tests::support::{
  add_hooks, add_section, add_tool, compaction_task, context, generation_task,
};
use crate::harness::tests::task_support::deferred;
use crate::harness::types::{
  AgentChange, BackgroundMargin, CompactionDecision, CompactionHooks, CompactionPolicy,
  CompactionReason, CompactionResult, ConversationAbortOptions, FieldChange, GenerationHooks,
  ToolsChange,
};
use crate::types::{AnyTaskRecord, SubmissionStatus, TaskId, TaskOutcome, TaskState};

fn declining() -> CompactionHooks {
  CompactionHooks {
    before_compact: Some(Arc::new(|_, _, _| {
      futures::future::ready(Ok(Some(CompactionDecision::Decline))).boxed()
    })),
  }
}

fn task_id(record: &AnyTaskRecord) -> TaskId<CompactionResult> {
  TaskId::from_number(record.id.get())
}

fn status(task: TaskId, blocking: bool) -> CompactionStatus {
  CompactionStatus {
    task_id: task,
    reason: CompactionReason::Threshold,
    blocking,
    attempt: 1,
    retry: None,
  }
}

fn threshold_input() -> JsonValue {
  JsonValue::parse(r#"{"reason":"threshold"}"#).unwrap()
}

async fn settled_input(
  handle: &crate::harness::SubmissionHandle,
) -> (SubmissionStatus, Option<String>, Option<JsonValue>) {
  let record = handle.wait(context()).await.unwrap();
  (
    record.state.status(),
    record.state.reason().map(str::to_owned),
    record.state.detail().cloned(),
  )
}

fn model_error(detail: Option<&str>) -> (SubmissionStatus, Option<String>, Option<JsonValue>) {
  (
    SubmissionStatus::Unanswered,
    Some("model_error".to_owned()),
    detail.map(JsonValue::from),
  )
}

#[tokio::test]
async fn starts_above_the_background_threshold_without_blocking_the_run_idle_waits_and_esc_ignore_it(
) {
  let chat = open(OpenOptions {
    context_window: Some(2000),
    ..OpenOptions::default()
  })
  .await;
  history(&chat).await;
  chat.set_policy(BACKGROUND);
  let gate = deferred();
  let reached = deferred();
  chat
    .faux
    .summary(gated(&gate, summary("SUMMARY"), Some(&reached)));
  turn(&chat, &text("u4", 100), &text("a4", 100)).await;
  reached.wait().await;
  let tasks = compaction_tasks(&chat).await;
  let task = &tasks[0];
  assert!(task.background);
  assert_eq!(task.input, threshold_input());
  assert_eq!(task.owner, None);
  assert_eq!(
    live(&chat).await.compactions,
    Some(vec![status(task.id, false)])
  );
  chat.root.wait_for_idle(context()).await.unwrap();
  chat
    .root
    .abort(ConversationAbortOptions::default(), context())
    .await
    .unwrap();
  let record = chat
    .harness
    .get_task(task.id, context())
    .await
    .unwrap()
    .unwrap();
  assert!(matches!(record.state, TaskState::Running { .. }));
  gate.resolve(());
  let outcome = result(&chat, task_id(task)).await;
  assert!(matches!(outcome, TaskOutcome::Completed { .. }));
  assert_eq!(kinds(&chat.root).await.last().unwrap(), "pi.compaction");
  let messages = chat
    .root
    .context(context(), crate::harness::types::ContextOptions::default())
    .await
    .unwrap()
    .messages;
  assert!(first_user_text(&messages).contains("SUMMARY"));
  chat.harness.close(context()).await.unwrap();
}

#[tokio::test]
async fn starts_above_a_window_percent_background_threshold() {
  let chat = open(OpenOptions {
    context_window: Some(2000),
    ..OpenOptions::default()
  })
  .await;
  history(&chat).await;
  chat.set_policy(CompactionPolicy {
    background: BackgroundMargin::WindowPercent(50.0),
    ..BACKGROUND
  });
  let gate = deferred();
  let reached = deferred();
  chat
    .faux
    .summary(gated(&gate, summary("SUMMARY"), Some(&reached)));
  turn(&chat, &text("u4", 100), &text("a4", 100)).await;
  reached.wait().await;
  let tasks = compaction_tasks(&chat).await;
  assert_eq!(
    tasks
      .iter()
      .map(|task| (task.background, task.input.clone()))
      .collect::<Vec<_>>(),
    vec![(true, threshold_input())]
  );
  assert_eq!(
    live(&chat).await.compactions,
    Some(vec![status(tasks[0].id, false)])
  );
  gate.resolve(());
  let outcome = result(&chat, task_id(&tasks[0])).await;
  assert!(matches!(outcome, TaskOutcome::Completed { .. }));
  chat.harness.close(context()).await.unwrap();
}

async fn does_not_start(policy: CompactionPolicy) {
  let chat = open(OpenOptions {
    context_window: Some(2000),
    ..OpenOptions::default()
  })
  .await;
  history(&chat).await;
  chat.set_policy(policy);
  turn(&chat, &text("u4", 100), &text("a4", 100)).await;
  assert_eq!(compaction_tasks(&chat).await.len(), 0);
  assert!(chat.faux.summary_requests().is_empty());
  chat.harness.close(context()).await.unwrap();
}

#[tokio::test]
async fn does_not_start_when_disabled() {
  does_not_start(CompactionPolicy {
    enabled: false,
    ..BACKGROUND
  })
  .await;
}

#[tokio::test]
async fn does_not_start_when_the_background_margin_is_0() {
  does_not_start(CompactionPolicy {
    background: BackgroundMargin::Tokens(0.0),
    ..BACKGROUND
  })
  .await;
}

#[tokio::test]
async fn does_not_start_when_there_is_no_cut() {
  let chat = open(OpenOptions {
    context_window: Some(2000),
    ..OpenOptions::default()
  })
  .await;
  chat.set_policy(CompactionPolicy {
    keep_recent_tokens: 100_000.0,
    ..BACKGROUND
  });
  turn(&chat, &text("u1", 800), "a1").await;
  assert_eq!(compaction_tasks(&chat).await.len(), 0);
  assert!(chat.faux.summary_requests().is_empty());
  chat.harness.close(context()).await.unwrap();
}

#[tokio::test]
async fn does_not_start_while_another_compaction_is_listed() {
  let chat = open(OpenOptions {
    context_window: Some(2000),
    ..OpenOptions::default()
  })
  .await;
  history(&chat).await;
  let reached = deferred();
  chat
    .faux
    .summary(gated(&deferred(), summary("SUMMARY"), Some(&reached)));
  let manual = compact(&chat, None).await;
  reached.wait().await;
  chat.set_policy(BACKGROUND);
  turn(&chat, &text("u4", 100), &text("a4", 100)).await;
  assert_eq!(
    compaction_tasks(&chat)
      .await
      .iter()
      .map(|task| task.id)
      .collect::<Vec<_>>(),
    [manual.erase()]
  );
  chat
    .harness
    .abort_task(manual.erase(), context())
    .await
    .unwrap();
  chat.harness.close(context()).await.unwrap();
}

#[tokio::test]
async fn stops_through_abort_task_and_conversation_abort_with_background() {
  for stop_task in [true, false] {
    let chat = open(OpenOptions {
      context_window: Some(2000),
      ..OpenOptions::default()
    })
    .await;
    history(&chat).await;
    chat.set_policy(BACKGROUND);
    let reached = deferred();
    chat
      .faux
      .summary(gated(&deferred(), summary("SUMMARY"), Some(&reached)));
    turn(&chat, &text("u4", 100), &text("a4", 100)).await;
    reached.wait().await;
    let task = compaction_tasks(&chat).await.remove(0);
    if stop_task {
      chat.harness.abort_task(task.id, context()).await.unwrap();
    } else {
      chat
        .root
        .abort(ConversationAbortOptions { background: true }, context())
        .await
        .unwrap();
    }
    assert!(matches!(
      result(&chat, task_id(&task)).await,
      TaskOutcome::Aborted { .. }
    ));
    assert_eq!(live(&chat).await.compactions, None);
    chat.harness.close(context()).await.unwrap();
  }
}

fn sections_of(message: &eukhe_types::pi_ai::Message) -> Vec<(String, Option<String>)> {
  match message {
    eukhe_types::pi_ai::Message::System(system) => system
      .sections
      .iter()
      .flatten()
      .map(|(key, value)| (key.clone(), value.clone()))
      .collect(),
    _ => Vec::new(),
  }
}

#[tokio::test]
async fn waits_for_its_compaction_which_appends_the_summary_before_the_request() {
  let chat = open(OpenOptions {
    context_window: Some(1000),
    ..OpenOptions::default()
  })
  .await;
  history(&chat).await;
  chat.set_policy(BLOCKING);
  add_section(
    &chat.setup.registry,
    "extra",
    |_, _| async { Ok(Some("EXTRA".to_owned())) }.boxed(),
    None,
    None,
  )
  .unwrap();
  let gate = deferred();
  let reached = deferred();
  chat
    .faux
    .summary(gated(&gate, summary("SUMMARY"), Some(&reached)));
  chat.faux.agent(answer("a4"));
  let input = submit(&chat, &text("u4", 200)).await;
  reached.wait().await;
  let child = compaction_tasks(&chat).await.remove(0);
  let generation = live(&chat).await.run.unwrap().task_id;
  assert_eq!(child.owner, Some(generation));
  assert!(!child.background);
  assert_eq!(child.input, threshold_input());
  let record = chat
    .harness
    .get_task(generation, context())
    .await
    .unwrap()
    .unwrap();
  let TaskState::Waiting { checkpoint, on, .. } = record.state else {
    panic!("the generation waits");
  };
  assert_eq!(on, [child.id]);
  assert_eq!(checkpoint["phase"], JsonValue::from("prepare"));
  assert_eq!(checkpoint["attempt"], JsonValue::from(1_u32));
  assert_eq!(checkpoint["compacted"], to_json(&child.id).unwrap());
  assert_eq!(
    live(&chat).await.compactions,
    Some(vec![status(child.id, true)])
  );
  assert_eq!(kinds(&chat.root).await.last().unwrap(), "pi.user");
  gate.resolve(());
  assert_eq!(
    input.wait(context()).await.unwrap().state.status(),
    SubmissionStatus::Done
  );
  assert!(matches!(
    result(&chat, task_id(&child)).await,
    TaskOutcome::Completed { .. }
  ));
  let kinds = kinds(&chat.root).await;
  assert_eq!(
    kinds[kinds.len() - 3..],
    ["pi.compaction", "pi.system", "pi.assistant"]
  );
  let request = chat.faux.last_agent_messages();
  assert!(first_user_text(&request).contains("SUMMARY"));
  let systems: Vec<_> = request
    .iter()
    .filter(|message| matches!(message, eukhe_types::pi_ai::Message::System(_)))
    .collect();
  assert_eq!(systems.len(), 1);
  let sections = sections_of(systems[0]);
  assert!(sections.contains(&("preamble".to_owned(), Some("You are helpful.".to_owned()))));
  assert!(sections.contains(&(
    "extra".to_owned(),
    Some("<extra>\nEXTRA\n</extra>".to_owned())
  )));
  chat.harness.close(context()).await.unwrap();
}

#[tokio::test]
async fn a_compaction_keeps_the_system_prompt_and_tools_leading_the_request() {
  let chat = open(OpenOptions {
    context_window: Some(1000),
    ..OpenOptions::default()
  })
  .await;
  add_tool(&chat.setup.registry, text_tool("read", ""), None).unwrap();
  chat
    .root
    .configure(
      AgentChange {
        tools: FieldChange::Set(ToolsChange::Exactly(tools_named(&chat.setup, &["read"]))),
        ..AgentChange::default()
      },
      context(),
    )
    .await
    .unwrap();
  history(&chat).await;
  let before = chat.faux.last_agent_messages();
  chat.set_policy(CompactionPolicy {
    keep_recent_tokens: 400.0,
    ..BLOCKING
  });
  chat.faux.summary(summary("SUMMARY"));
  turn(&chat, &text("u4", 150), "a4").await;
  let after = chat.faux.last_agent_messages();
  assert_eq!(chat.faux.summary_requests().len(), 1);
  assert!(after
    .iter()
    .any(|message| matches!(message, Message::Assistant(_))));
  let lead = |messages: &[Message]| match messages.first() {
    Some(Message::System(system)) => (
      system.content.clone(),
      system.sections.clone(),
      system.tools_added.clone(),
      system.tools_removed.clone(),
    ),
    other => panic!("a request leads with its system prompt: {other:?}"),
  };
  assert_eq!(lead(&after), lead(&before));
  assert!(user_text(after.get(1)).contains("SUMMARY"));
  chat.harness.close(context()).await.unwrap();
}

#[tokio::test]
async fn compacts_at_the_next_run_never_between_the_requests_of_a_run() {
  let chat = open(OpenOptions {
    context_window: Some(1000),
    ..OpenOptions::default()
  })
  .await;
  add_tool(
    &chat.setup.registry,
    text_tool("read", &text("r", 200)),
    None,
  )
  .unwrap();
  chat
    .root
    .configure(
      AgentChange {
        tools: FieldChange::Set(ToolsChange::Exactly(tools_named(&chat.setup, &["read"]))),
        ..AgentChange::default()
      },
      context(),
    )
    .await
    .unwrap();
  turn(&chat, &text("u1", 100), &text("a1", 100)).await;
  turn(&chat, &text("u2", 100), &text("a2", 100)).await;
  chat.set_policy(BLOCKING);
  chat.faux.agent(with_stop(
    vec![faux_tool_call("read", PiJsonObject::new(), None)],
    StopReason::ToolUse,
  ));
  turn(&chat, &text("u3", 250), "a3").await;
  let within_the_run = chat.faux.summary_requests().len();
  chat.faux.summary(summary("SUMMARY"));
  turn(&chat, &text("u4", 50), "a4").await;
  assert_eq!((within_the_run, chat.faux.summary_requests().len()), (0, 1));
  assert!(first_user_text(&chat.faux.last_agent_messages()).contains("SUMMARY"));
  chat.harness.close(context()).await.unwrap();
}

async fn install_large_read(chat: &Chat) -> Arc<AtomicUsize> {
  let tools = Arc::new(AtomicUsize::new(0));
  let calls = Arc::clone(&tools);
  add_tool(
    &chat.setup.registry,
    tool_with("read", move || {
      calls.fetch_add(1, Ordering::Relaxed);
      async {
        vec![UserContentBlock::Text(TextContent::new(text(
          "result", 1800,
        )))]
      }
    }),
    None,
  )
  .unwrap();
  chat
    .root
    .configure(
      AgentChange {
        tools: FieldChange::Set(ToolsChange::Exactly(tools_named(&chat.setup, &["read"]))),
        ..AgentChange::default()
      },
      context(),
    )
    .await
    .unwrap();
  tools
}

fn install_retry_hook(chat: &Chat, hook_tokens: usize) -> Arc<AtomicUsize> {
  let hooks = Arc::new(AtomicUsize::new(0));
  let requests = Arc::clone(&hooks);
  add_hooks(
    &chat.setup.registry,
    generation_task(),
    GenerationHooks {
      before_request: Some(Arc::new(move |messages, _, _| {
        let replacement = (requests.fetch_add(1, Ordering::Relaxed) == 2).then(|| {
          let mut shaped = messages.clone();
          shaped.messages.push(Arc::new(Message::User(UserMessage {
            content: UserContent::Text(text("hook", hook_tokens)),
            timestamp: 1,
          })));
          shaped
        });
        futures::future::ready(Ok(replacement)).boxed()
      })),
      ..GenerationHooks::default()
    },
    None,
  )
  .unwrap();
  hooks
}

async fn post_hook_retry(hook_tokens: usize) -> Chat {
  retry_with_history(hook_tokens, None).await
}

async fn retry_with_history(hook_tokens: usize, compacted: Option<&str>) -> Chat {
  let chat = open(OpenOptions {
    context_window: Some(3000),
    policy: Some(CompactionPolicy {
      trigger_tokens: Some(1500.0),
      keep_recent_tokens: 10_000.0,
      ..BLOCKING
    }),
    ..OpenOptions::default()
  })
  .await;
  let tools = install_large_read(&chat).await;
  if let Some(content) = compacted {
    history(&chat).await;
    chat.set_policy(CompactionPolicy {
      trigger_tokens: Some(2900.0),
      keep_recent_tokens: 1900.0,
      ..BLOCKING
    });
    chat.faux.summary(summary(content));
  }
  let prior = chat.faux.agent_requests().len();
  let hooks = install_retry_hook(&chat, hook_tokens);
  chat.faux.agent(with_stop(
    vec![faux_tool_call("read", PiJsonObject::new(), None)],
    StopReason::ToolUse,
  ));
  chat.faux.agent(with_stop(Vec::new(), StopReason::Stop));
  chat.faux.agent(answer("done"));
  let input = submit(&chat, "go").await;
  let (status, reason, detail) = settled_input(&input).await;
  assert_eq!(tools.load(Ordering::Relaxed), 1);
  assert_eq!(hooks.load(Ordering::Relaxed), 3);
  let payloads = chat.faux.agent_requests();
  let payloads = &payloads[prior..];
  assert!(payloads[1]
    .messages
    .iter()
    .any(|message| matches!(message, Message::ToolResult(_))));
  assert_eq!(
    chat.faux.summary_requests().len(),
    usize::from(compacted.is_some())
  );
  if status == SubmissionStatus::Done && compacted.is_some() {
    let messages = &payloads[2].messages;
    assert!(first_user_text(messages).contains("RECOVERED"));
    assert_eq!(
      sections_of(&messages[0]),
      sections_of(&payloads[1].messages[0])
    );
    let Message::System(system) = &messages[0] else {
      panic!("missing system")
    };
    assert!(system
      .tools_added
      .iter()
      .flatten()
      .any(|tool| tool.name == "read"));
    assert!(messages
      .iter()
      .any(|message| matches!(message, Message::ToolResult(_))));
  }
  if status == SubmissionStatus::Done {
    assert_eq!(payloads.len(), 3);
    assert_eq!(
      payloads[2].options.as_ref().unwrap().stream.max_tokens,
      payloads[1].options.as_ref().unwrap().stream.max_tokens
    );
    let messages = &payloads[2].messages;
    let tokenizer = eukhe_tokens::Tokenizer::unknown_model();
    let counts: Vec<_> = messages
      .iter()
      .map(|message| eukhe_ai::utils::context_tokens::message_tokens(&tokenizer, message))
      .collect();
    assert!(counts.iter().sum::<u64>() <= 3000, "{counts:?}");
    assert_eq!(
      user_text(messages.get(messages.len() - 2)),
      text("hook", hook_tokens)
    );
    assert!(user_text(messages.last()).contains("no text and no tool call"));
  } else {
    assert!(detail
      .as_ref()
      .and_then(JsonValue::as_str)
      .is_some_and(|text| text.contains("context window")));
    assert_eq!(
      (status, reason.as_deref()),
      (SubmissionStatus::Unanswered, Some("model_error"))
    );
  }
  chat
}

#[tokio::test]
async fn post_hook_retry_compacts_once_and_rebases_without_rerunning_effects() {
  for hook_tokens in [525, 650] {
    let chat = retry_with_history(hook_tokens, Some("RECOVERED")).await;
    assert_eq!(chat.faux.agent_requests().len(), 6);
    chat.harness.close(context()).await.unwrap();
  }
}

#[tokio::test]
async fn post_hook_retry_stops_if_the_rebased_summary_still_overflows() {
  let chat = retry_with_history(650, Some(&text("too large", 1000))).await;
  assert_eq!(chat.faux.agent_requests().len(), 5);
  chat.harness.close(context()).await.unwrap();
}

#[tokio::test]
async fn faux_never_receives_oversized_post_hook_retry() {
  let chat = post_hook_retry(1300).await;
  assert_eq!(chat.faux.agent_requests().len(), 2);
  chat.harness.close(context()).await.unwrap();
}

#[tokio::test]
async fn faux_receives_unchanged_fitting_post_hook_retry() {
  let chat = post_hook_retry(30).await;
  assert_eq!(chat.faux.agent_requests().len(), 3);
  chat.harness.close(context()).await.unwrap();
}

#[tokio::test]
async fn post_hook_retry_counts_provider_usage_and_the_note_at_the_window_boundary() {
  use eukhe_ai::utils::context_tokens::message_tokens;

  let probe = post_hook_retry(30).await;
  let messages = probe.faux.last_agent_messages();
  let tokenizer = eukhe_tokens::Tokenizer::unknown_model();
  let accounted = |messages: &[Message]| {
    let (index, assistant) = messages
      .iter()
      .enumerate()
      .find_map(|(i, m)| m.as_assistant().map(|assistant| (i, assistant)))
      .unwrap();
    assistant.usage.total_tokens
      + messages[index + 1..]
        .iter()
        .map(|message| message_tokens(&tokenizer, message))
        .sum::<u64>()
  };
  let usage = accounted(&messages);
  let local: u64 = messages
    .iter()
    .map(|message| message_tokens(&tokenizer, message))
    .sum();
  assert!(usage > local);
  let at_limit = usize::try_from(3000 - usage).unwrap() + 30;
  probe.harness.close(context()).await.unwrap();

  let fits = post_hook_retry(at_limit).await;
  assert_eq!(fits.faux.agent_requests().len(), 3);
  let final_messages = fits.faux.last_agent_messages();
  assert_eq!(accounted(&final_messages), 3000);
  fits.harness.close(context()).await.unwrap();

  let over = post_hook_retry(at_limit + 1).await;
  assert_eq!(over.faux.agent_requests().len(), 2);
  over.harness.close(context()).await.unwrap();
}

#[tokio::test]
async fn refuses_an_oversized_summary_without_sending_or_recompacting() {
  let chat = open(OpenOptions {
    context_window: Some(1000),
    ..OpenOptions::default()
  })
  .await;
  history(&chat).await;
  chat.set_policy(BLOCKING);
  chat.faux.summary(summary(&text("summary", 1000)));
  chat.faux.agent(answer("unsafe"));
  let input = submit(&chat, &text("next", 200)).await;
  let (status, reason, _) = settled_input(&input).await;
  assert_eq!(
    (status, reason.as_deref()),
    (SubmissionStatus::Unanswered, Some("model_error"))
  );
  assert_eq!(chat.faux.agent_requests().len(), 3);
  assert_eq!(chat.faux.summary_requests().len(), 1);
  assert_eq!(
    kinds(&chat.root)
      .await
      .iter()
      .filter(|kind| *kind == "pi.compaction")
      .count(),
    1
  );
  chat.harness.close(context()).await.unwrap();
}

#[tokio::test]
async fn refuses_an_oversized_first_request_without_auto_compaction() {
  let chat = open(OpenOptions {
    context_window: Some(300),
    ..OpenOptions::default()
  })
  .await;
  chat.faux.agent(answer("unsafe"));
  let input = submit(&chat, &text("prompt", 301)).await;
  let (status, reason, _) = settled_input(&input).await;
  assert_eq!(
    (status, reason.as_deref()),
    (SubmissionStatus::Unanswered, Some("model_error"))
  );
  assert!(chat.faux.agent_requests().is_empty());
  assert_eq!(compaction_tasks(&chat).await.len(), 0);
  chat.harness.close(context()).await.unwrap();
}

#[tokio::test]
async fn sends_the_request_once_without_a_second_compaction_when_the_kept_part_is_still_above_the_threshold(
) {
  let chat = open(OpenOptions {
    context_window: Some(1000),
    ..OpenOptions::default()
  })
  .await;
  history(&chat).await;
  chat.set_policy(CompactionPolicy {
    keep_recent_tokens: 700.0,
    ..BLOCKING
  });
  chat.faux.summary(summary("SUMMARY"));
  turn(&chat, &text("u4", 400), "a4").await;
  assert_eq!(chat.faux.summary_requests().len(), 1);
  assert_eq!(
    kinds(&chat.root)
      .await
      .iter()
      .filter(|kind| *kind == "pi.compaction")
      .count(),
    1
  );
  chat.harness.close(context()).await.unwrap();
}

#[tokio::test]
async fn sends_the_request_anyway_when_its_compaction_declines() {
  let chat = open(OpenOptions {
    context_window: Some(1000),
    ..OpenOptions::default()
  })
  .await;
  history(&chat).await;
  chat.set_policy(BLOCKING);
  add_hooks(&chat.setup.registry, compaction_task(), declining(), None).unwrap();
  turn(&chat, &text("u4", 200), "a4").await;
  assert!(!kinds(&chat.root)
    .await
    .iter()
    .any(|kind| kind == "pi.compaction"));
  assert_eq!(
    first_user_text(&chat.faux.last_agent_messages()),
    text("u1", 100)
  );
  chat.harness.close(context()).await.unwrap();
}

#[tokio::test]
async fn fails_the_run_with_model_error_when_its_blocking_compaction_fails() {
  let chat = open(OpenOptions {
    context_window: Some(1000),
    ..OpenOptions::default()
  })
  .await;
  history(&chat).await;
  chat.set_policy(BLOCKING);
  chat.faux.summary(failure("bad request"));
  let input = submit(&chat, &text("u4", 200)).await;
  fails_before_the_request(
    &chat,
    &input,
    "Compaction failed: Summarization failed: bad request",
  )
  .await;
  chat.harness.close(context()).await.unwrap();
}

#[tokio::test]
async fn fails_the_run_with_model_error_when_its_blocking_compaction_is_aborted_directly() {
  let chat = open(OpenOptions {
    context_window: Some(1000),
    ..OpenOptions::default()
  })
  .await;
  history(&chat).await;
  chat.set_policy(BLOCKING);
  let reached = deferred();
  chat
    .faux
    .summary(gated(&deferred(), summary("SUMMARY"), Some(&reached)));
  let input = submit(&chat, &text("u4", 200)).await;
  reached.wait().await;
  let child = compaction_tasks(&chat).await.remove(0);
  chat.harness.abort_task(child.id, context()).await.unwrap();
  fails_before_the_request(&chat, &input, "Compaction was aborted").await;
  chat.harness.close(context()).await.unwrap();
}

pub(super) async fn record_events(
  chat: &Chat,
) -> (
  crate::harness::events::AgentEventStream,
  Arc<Mutex<Vec<AgentEvent>>>,
) {
  let events: Arc<Mutex<Vec<AgentEvent>>> = Arc::default();
  let stream = watch_events(&chat.harness, chat.id(), context())
    .await
    .unwrap();
  let sink = Arc::clone(&events);
  stream
    .start(Arc::new(move |batch, _cx| {
      sink
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .extend(batch.iter().cloned());
      async { Ok(()) }.boxed()
    }))
    .unwrap();
  (stream, events)
}

pub(super) fn event_kinds(events: &Mutex<Vec<AgentEvent>>) -> Vec<&'static str> {
  events
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .iter()
    .map(AgentEvent::kind)
    .collect()
}

#[tokio::test]
async fn is_aborted_with_its_generation_by_esc_before_the_generations_abort_handler() {
  let chat = open(OpenOptions {
    context_window: Some(1000),
    ..OpenOptions::default()
  })
  .await;
  history(&chat).await;
  chat.set_policy(BLOCKING);
  let reached = deferred();
  chat
    .faux
    .summary(gated(&deferred(), summary("SUMMARY"), Some(&reached)));
  let (stream, events) = record_events(&chat).await;
  let input = submit(&chat, &text("u4", 200)).await;
  reached.wait().await;
  let child = compaction_tasks(&chat).await.remove(0);
  chat
    .root
    .abort(ConversationAbortOptions::default(), context())
    .await
    .unwrap();
  let (status, reason, _) = settled_input(&input).await;
  assert_eq!(
    (status, reason.as_deref()),
    (SubmissionStatus::Unanswered, Some("aborted"))
  );
  let record = chat
    .harness
    .get_task(child.id, context())
    .await
    .unwrap()
    .unwrap();
  assert!(matches!(
    record.state,
    TaskState::Terminal {
      outcome: TaskOutcome::Aborted { .. }
    }
  ));
  wait_for(|| async { event_kinds(&events).contains(&"run_end") }, 5000).await;
  let kinds = event_kinds(&events);
  let position = |kind: &str| kinds.iter().position(|candidate| *candidate == kind);
  assert!(position("compaction_end") < position("run_end"));
  stream.stop().await;
  chat.harness.close(context()).await.unwrap();
}

#[tokio::test]
async fn wins_over_a_background_compaction_still_in_flight_which_then_settles_stale() {
  let chat = open(OpenOptions {
    context_window: Some(2000),
    ..OpenOptions::default()
  })
  .await;
  history(&chat).await;
  chat.set_policy(BACKGROUND);
  let gate = deferred();
  let reached = deferred();
  chat
    .faux
    .summary(gated(&gate, summary("BACKGROUND"), Some(&reached)));
  turn(&chat, &text("u4", 100), &text("a4", 100)).await;
  reached.wait().await;
  let background = compaction_tasks(&chat).await.remove(0);
  chat.faux.summary(summary("BLOCKING"));
  turn(&chat, &text("u5", 1400), "a5").await;
  let messages = chat
    .root
    .context(context(), crate::harness::types::ContextOptions::default())
    .await
    .unwrap()
    .messages;
  assert!(first_user_text(&messages).contains("BLOCKING"));
  gate.resolve(());
  let outcome = result(&chat, task_id(&background)).await;
  let record = submission(&chat, submission_id(&outcome))
    .await
    .status(context())
    .await
    .unwrap();
  assert_eq!(record.state.status(), SubmissionStatus::Unanswered);
  assert_eq!(record.state.reason(), Some("stale"));
  chat.harness.close(context()).await.unwrap();
}

#[tokio::test]
async fn starts_no_background_compaction_while_a_summary_is_queued() {
  let chat = open(OpenOptions {
    context_window: Some(2000),
    ..OpenOptions::default()
  })
  .await;
  history(&chat).await;
  chat.set_policy(BACKGROUND);
  chat.set_retry(1, 1.0);
  chat.faux.summary(summary("FIRST"));
  chat.faux.summary(summary("SECOND"));
  let gate = deferred();
  let reached = deferred();
  chat
    .faux
    .agent(gated(&gate, failure("overloaded"), Some(&reached)));
  let started: Arc<Mutex<Option<Option<usize>>>> = Arc::default();
  let (harness, id, seen) = (chat.harness.clone(), chat.id(), Arc::clone(&started));
  chat.faux.agent(step(move |_| {
    let (harness, seen) = (harness.clone(), Arc::clone(&seen));
    async move {
      let live: crate::harness::live::LiveState =
        super::doc(&harness, &crate::harness::live::LIVE_DOC, id)
          .await
          .unwrap_or_default();
      *seen.lock().unwrap_or_else(PoisonError::into_inner) =
        Some(live.compactions.map(|list| list.len()));
      answer("a4")
    }
  }));
  let input = submit(&chat, &text("u4", 100)).await;
  reached.wait().await;
  let first = compaction_tasks(&chat).await.remove(0);
  let outcome = result(&chat, task_id(&first)).await;
  let queued = submission(&chat, submission_id(&outcome))
    .await
    .status(context())
    .await
    .unwrap();
  assert_eq!(queued.state.status(), SubmissionStatus::Queued);
  gate.resolve(());
  assert_eq!(
    input.wait(context()).await.unwrap().state.status(),
    SubmissionStatus::Done
  );
  assert_eq!(
    *started.lock().unwrap_or_else(PoisonError::into_inner),
    Some(None)
  );
  assert_eq!(chat.faux.summary_requests().len(), 1);
  let messages = chat
    .root
    .context(context(), crate::harness::types::ContextOptions::default())
    .await
    .unwrap()
    .messages;
  assert!(first_user_text(&messages).contains("FIRST"));
  chat.harness.close(context()).await.unwrap();
}

const ENABLED: CompactionPolicy = CompactionPolicy {
  enabled: true,
  ..MANUAL
};

#[tokio::test]
async fn compacts_and_retries_with_the_same_attempt_leaving_the_error_out_of_the_retry() {
  let chat = open(OpenOptions::default()).await;
  history(&chat).await;
  chat.set_policy(ENABLED);
  chat.faux.summary(summary("SUMMARY"));
  let attempt: Arc<Mutex<Option<u64>>> = Arc::default();
  chat.faux.agent(failure(OVERFLOW));
  let (harness, id, seen) = (chat.harness.clone(), chat.id(), Arc::clone(&attempt));
  chat.faux.agent(step(move |_| {
    let (harness, seen) = (harness.clone(), Arc::clone(&seen));
    async move {
      let live: crate::harness::live::LiveState =
        super::doc(&harness, &crate::harness::live::LIVE_DOC, id)
          .await
          .unwrap_or_default();
      *seen.lock().unwrap_or_else(PoisonError::into_inner) =
        live.generation.map(|generation| generation.attempt);
      answer("fits")
    }
  }));
  let input = submit(&chat, &text("u4", 100)).await;
  assert_eq!(
    input.wait(context()).await.unwrap().state.status(),
    SubmissionStatus::Done
  );
  assert_eq!(
    *attempt.lock().unwrap_or_else(PoisonError::into_inner),
    Some(1)
  );
  let kinds = kinds(&chat.root).await;
  assert_eq!(
    kinds[kinds.len() - 5..],
    [
      "pi.user",
      "pi.assistant",
      "pi.compaction",
      "pi.system",
      "pi.assistant"
    ]
  );
  let compaction = all_entries(&chat.root, context())
    .await
    .unwrap()
    .into_iter()
    .find(|record| record.kind == "pi.compaction")
    .unwrap();
  assert_eq!(
    compaction.data,
    Some(JsonValue::parse(r#"{"reason":"overflow"}"#).unwrap())
  );
  let retry = chat.faux.last_agent_messages();
  assert!(first_user_text(&retry).contains("SUMMARY"));
  assert!(!retry.iter().any(|message| matches!(
      message,
      eukhe_types::pi_ai::Message::Assistant(assistant)
          if assistant.stop_reason == eukhe_types::pi_ai::StopReason::Error
  )));
  chat.harness.close(context()).await.unwrap();
}

#[tokio::test]
async fn fails_a_second_overflow_with_its_error_entry() {
  let chat = open(OpenOptions::default()).await;
  history(&chat).await;
  chat.set_policy(ENABLED);
  chat.faux.summary(summary("SUMMARY"));
  chat.faux.agent(failure(OVERFLOW));
  chat.faux.agent(failure(OVERFLOW));
  let input = submit(&chat, &text("u4", 100)).await;
  assert_eq!(settled_input(&input).await, model_error(Some(OVERFLOW)));
  let kinds = kinds(&chat.root).await;
  assert_eq!(
    kinds.iter().filter(|kind| *kind == "pi.compaction").count(),
    1
  );
  assert_eq!(kinds.last().unwrap(), "pi.assistant");
  chat.harness.close(context()).await.unwrap();
}

#[tokio::test]
async fn fails_without_compacting_when_compaction_is_disabled_even_for_a_retryable_looking_overflow(
) {
  let chat = open(OpenOptions::default()).await;
  history(&chat).await;
  chat.faux.agent(failure(&format!("overloaded: {OVERFLOW}")));
  let input = submit(&chat, &text("u4", 100)).await;
  let (status, reason, _) = settled_input(&input).await;
  assert_eq!(
    (status, reason.as_deref()),
    (SubmissionStatus::Unanswered, Some("model_error"))
  );
  assert_eq!(chat.faux.agent_requests().len(), 4);
  assert!(chat.faux.summary_requests().is_empty());
  chat.harness.close(context()).await.unwrap();
}

#[tokio::test]
async fn fails_after_a_blocking_threshold_compaction_in_the_same_generation() {
  let chat = open(OpenOptions {
    context_window: Some(1000),
    ..OpenOptions::default()
  })
  .await;
  history(&chat).await;
  chat.set_policy(BLOCKING);
  chat.faux.summary(summary("SUMMARY"));
  chat.faux.agent(failure(OVERFLOW));
  let input = submit(&chat, &text("u4", 200)).await;
  let (status, reason, _) = settled_input(&input).await;
  assert_eq!(
    (status, reason.as_deref()),
    (SubmissionStatus::Unanswered, Some("model_error"))
  );
  assert_eq!(chat.faux.summary_requests().len(), 1);
  chat.harness.close(context()).await.unwrap();
}

async fn fails_with_the_overflow_text(prepare: impl FnOnce(&Chat), requests: usize) {
  let chat = open(OpenOptions::default()).await;
  turn(&chat, &text("u1", 100), &text("a1", 100)).await;
  chat.set_policy(ENABLED);
  prepare(&chat);
  chat.faux.agent(failure(OVERFLOW));
  let input = submit(&chat, &text("u4", 100)).await;
  assert_eq!(settled_input(&input).await, model_error(Some(OVERFLOW)));
  assert_eq!(chat.faux.summary_requests().len(), requests);
  chat.harness.close(context()).await.unwrap();
}

#[tokio::test]
async fn fails_with_the_overflow_text_when_compaction_declines() {
  fails_with_the_overflow_text(
    |chat| {
      add_hooks(&chat.setup.registry, compaction_task(), declining(), None).unwrap();
    },
    0,
  )
  .await;
}

#[tokio::test]
async fn fails_with_the_overflow_text_when_compaction_fails() {
  fails_with_the_overflow_text(|chat| chat.faux.summary(failure("bad request")), 1).await;
}

#[tokio::test]
async fn fails_with_the_overflow_text_when_compaction_cannot_cut() {
  fails_with_the_overflow_text(
    |chat| {
      chat.set_policy(CompactionPolicy {
        keep_recent_tokens: 100_000.0,
        ..ENABLED
      });
    },
    0,
  )
  .await;
}
