use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use eukhe_ai::models::{create_models, CreateModelsOptions, Models};
use eukhe_ai::providers::faux::{
  faux_assistant_message, faux_provider, faux_text, FauxAssistantMessageOptions,
  FauxProviderHandle, FauxResponseStep, RegisterFauxProviderOptions,
};
use eukhe_ai::utils::event_stream::AssistantMessageEventStream;
use eukhe_ai::utils::text::MessageContent;
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_durable::entries::{CompactionData, CompactionSummary, COMPACTION_ENTRY};
use eukhe_durable::harness::types::{CompactionReason, ContextOptions};
use eukhe_durable::harness::types::{InputSubmissionDraft, ModelRef};
use eukhe_durable::harness::{ConversationEntryQuery, SubmissionHandle, COMPACTION_TASK};
use eukhe_durable::types::{
  CommitChange, CommitPublication, EntryHead, SubmissionStatus, TaskOutcome, TaskStatus,
  TypedEntryDraft,
};
use eukhe_types::pi_ai::{
  AssistantMessage, AssistantMessageEvent, Message, StopReason, UserContent, UserMessage,
};
use tempfile::TempDir;
use tokio::sync::Notify;

use super::head;
use crate::session::{open_session, EukheSession, SessionConfig, SessionStorage};

fn cx() -> &'static eukhe_chord::context::Context {
  &BACKGROUND_CONTEXT
}

struct Fixture {
  dir: TempDir,
  faux: FauxProviderHandle,
  models: Models,
  deltas: Arc<Mutex<Vec<String>>>,
}

impl Fixture {
  fn new() -> Self {
    let dir = TempDir::new().expect("temp dir");
    for sub in ["agent", "work"] {
      std::fs::create_dir_all(dir.path().join(sub)).expect("fixture dir");
    }
    std::fs::write(
      dir.path().join("agent").join("settings.json"),
      r#"{"compaction":{"keepRecentTokens":1}}"#,
    )
    .expect("settings file");
    let faux = faux_provider(RegisterFauxProviderOptions::default());
    let models = create_models(CreateModelsOptions::default());
    models.set_provider(faux.provider.clone());
    Self {
      dir,
      faux,
      models,
      deltas: Arc::new(Mutex::new(Vec::new())),
    }
  }

  async fn open(&self) -> EukheSession {
    self.open_with(|_| {}).await
  }

  async fn open_with(&self, configure: impl FnOnce(&mut SessionConfig)) -> EukheSession {
    let mut config = SessionConfig::new(
      self.dir.path().join("agent"),
      self.dir.path().join("work"),
      "019a0000-0000-7000-8000-00000000000c",
      SessionStorage::Jsonl {
        dir: self.dir.path().join("sessions").join("session-c"),
        fsync: false,
      },
    );
    config.models = Some(self.models.clone());
    config.model = Some(
      ModelRef {
        provider: "faux".to_owned(),
        model_id: "faux-1".to_owned(),
      }
      .into(),
    );
    let deltas = Arc::clone(&self.deltas);
    config.summary_delta = Some(Arc::new(move |delta: &str| {
      deltas
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(delta.to_owned());
    }));
    configure(&mut config);
    open_session(config, cx()).await.expect("session opens")
  }

  fn reply(&self, text: &str) {
    self.faux.append_responses(vec![stop_message(text).into()]);
  }

  async fn submit(&self, session: &EukheSession, prompt: &str) -> SubmissionHandle {
    session
      .root()
      .submit(
        InputSubmissionDraft {
          request_id: None,
          content: UserContent::Text(prompt.to_owned()),
          when_busy: None,
          origin: eukhe_types::input_origin::InputOrigin::User,
          entry: None,
        },
        cx(),
      )
      .await
      .unwrap()
  }

  async fn turn(&self, session: &EukheSession, prompt: &str, reply_text: &str) {
    self.reply(reply_text);
    self.submit(session, prompt).await;
    session.root().wait_for_idle(cx()).await.unwrap();
  }
}

fn stop_message(text: &str) -> AssistantMessage {
  faux_assistant_message(
    vec![faux_text(text)],
    FauxAssistantMessageOptions {
      stop_reason: Some(StopReason::Stop),
      ..FauxAssistantMessageOptions::default()
    },
  )
}

async fn newest_summary_text(session: &EukheSession) -> Option<String> {
  let root = session.root();
  let mut cursor = None;
  loop {
    let page = root
      .entries(ConversationEntryQuery::default(), 64, cursor, cx())
      .await
      .unwrap();
    if let Some(entry) = page
      .items
      .iter()
      .find(|entry| entry.kind == "pi.compaction")
    {
      let [Message::User(user), ..] = entry.model.as_deref()? else {
        return None;
      };
      return Some(user.content.content_text("").into_owned());
    }
    cursor = Some(page.next?);
  }
}

#[tokio::test]
async fn the_summary_lands_wrapped_and_streams_its_deltas() {
  let fixture = Fixture::new();
  let session = fixture.open().await;
  fixture
    .turn(&session, "tell me a story", "once upon a time")
    .await;
  fixture.reply("the story of the turn");
  session.root().compact(None, cx()).await.unwrap();
  session.root().wait_for_idle(cx()).await.unwrap();
  let text = newest_summary_text(&session)
    .await
    .expect("compaction entry");
  assert!(text.starts_with(
    "The conversation history before this point was compacted into the following summary:"
  ));
  assert!(text.contains("[compaction-summary]"));
  assert!(text.contains("the story of the turn"));
  assert!(text.contains("<summary>"));
  let deltas = fixture
    .deltas
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .clone();
  assert_eq!(deltas.concat(), "the story of the turn".to_owned());
  session.close(cx()).await.unwrap();
}

fn emit_delta(stream: &AssistantMessageEventStream, text: &str) {
  stream.push_partial(&stop_message(text), |partial| {
    AssistantMessageEvent::TextDelta {
      content_index: 0,
      delta: text.to_owned(),
      partial,
    }
  });
}

#[tokio::test]
async fn abort_and_deadline_drop_a_stalled_summary_without_placing_or_forwarding_late_text() {
  for abort in [true, false] {
    let fixture = Fixture::new();
    std::fs::write(
      fixture.dir.path().join("agent").join("settings.json"),
      r#"{"compaction":{"keepRecentTokens":1,"maxRequestMs":50}}"#,
    )
    .expect("summary deadline");
    let now = Arc::new(AtomicU32::new(1_000));
    let clock = Arc::clone(&now);
    let (send_delta, mut deltas) = tokio::sync::mpsc::unbounded_channel();
    let session = fixture
      .open_with(move |config| {
        config.now = Some(Arc::new(move || f64::from(clock.load(Ordering::SeqCst))));
        config.summary_delta = Some(Arc::new(move |text| {
          send_delta.send(text.to_owned()).expect("delta receiver");
        }));
      })
      .await;
    fixture.turn(&session, "keep this request", "answer").await;
    let root = session.root();
    let before = root.context(cx(), ContextOptions::default()).await.unwrap();
    let (send, mut calls) = tokio::sync::mpsc::unbounded_channel();
    let mut provider = fixture.faux.provider.clone();
    provider.stream_simple = Arc::new(move |_, _, options| {
      let stream = AssistantMessageEventStream::new();
      let signal = options
        .stream
        .request
        .signal
        .expect("provider cancellation");
      send.send((stream.clone(), signal)).expect("call receiver");
      stream
    });
    session.deps().models.set_provider(provider);
    tokio::time::timeout(Duration::from_secs(5), async {
      let task = root.compact(None, cx()).await.unwrap();
      let (stream, signal) = calls.recv().await.expect("summary request");
      emit_delta(&stream, "unfinished");
      assert_eq!(deltas.recv().await.as_deref(), Some("unfinished"));
      assert!(!signal.aborted());
      if abort {
        session
          .harness()
          .abort_task(task.erase(), cx())
          .await
          .unwrap();
      } else {
        now.store(1_050, Ordering::SeqCst);
      }
      let settled = session.harness().wait_for_task(task, cx()).await.unwrap();
      if abort {
        assert!(matches!(settled.outcome, TaskOutcome::Aborted { .. }));
      } else {
        assert!(matches!(settled.outcome, TaskOutcome::Failed { .. }));
      }
      signal.cancelled().await;
      emit_delta(&stream, "late text");
      if abort {
        stream.end(Some(stop_message("late summary")));
      }
      // On timeout the provider never sends a terminal event. Its receiver
      // must still disappear, rather than keep a detached drain alive.
      let receiver = stream.downgrade();
      drop(stream);
      receiver.closed().await;
      root.wait_for_idle(cx()).await.unwrap();
      assert_eq!(
        root.context(cx(), ContextOptions::default()).await.unwrap(),
        before
      );
      assert!(calls.is_empty(), "unexpected second summary request");
      assert!(deltas.is_empty(), "summary delta escaped after settlement");
    })
    .await
    .expect("compaction must settle before the provider responds");
    session.close(cx()).await.unwrap();
  }
}

#[tokio::test]
async fn empty_summaries_leave_the_previous_summary_and_new_instructions_intact() {
  let fixture = Fixture::new();
  let session = fixture.open().await;
  let root = session.root();
  fixture.turn(&session, "one", "answer one").await;
  fixture.reply("keep the original constraints");
  root.compact(None, cx()).await.unwrap();
  root.wait_for_idle(cx()).await.unwrap();
  fixture
    .turn(&session, "never change the API", "noted")
    .await;
  let before = root.context(cx(), ContextOptions::default()).await.unwrap();
  assert_eq!(
    head::compaction_summary_text(before.head.as_deref().expect("previous summary")).unwrap(),
    "keep the original constraints"
  );
  let empty_length = faux_assistant_message(
    vec![],
    FauxAssistantMessageOptions {
      stop_reason: Some(StopReason::Length),
      ..FauxAssistantMessageOptions::default()
    },
  );
  let mut aborted = stop_message("partial summary that must not replace history");
  aborted.stop_reason = StopReason::Aborted;
  for reply in [
    empty_length,
    aborted,
    stop_message(""),
    stop_message(" \n\t"),
  ] {
    let calls = fixture.faux.state().call_count;
    fixture.faux.append_responses(vec![reply.into()]);
    let task = root
      .compact(Some("retain all constraints".to_owned()), cx())
      .await
      .unwrap();
    let settled = session.harness().wait_for_task(task, cx()).await.unwrap();
    assert!(matches!(settled.outcome, TaskOutcome::Completed { .. }));
    assert_eq!(fixture.faux.state().call_count, calls + 1);
    assert_eq!(
      root.context(cx(), ContextOptions::default()).await.unwrap(),
      before
    );
  }
  session.close(cx()).await.unwrap();
}

#[tokio::test]
async fn a_nonempty_length_summary_uses_custom_instructions_and_preserves_the_reply() {
  let fixture = Fixture::new();
  let session = fixture.open().await;
  fixture.turn(&session, "one", "answer one").await;
  let instructions = "Remember verbatim:\nAPI v2";
  let text = "## Goal\nKeep API v2\n";
  let mut reply = stop_message(text);
  reply.stop_reason = StopReason::Length;
  let requests = Arc::default();
  fixture
    .faux
    .append_responses(vec![recorded(&requests, &Arc::new(Notify::new()), reply)]);
  session
    .root()
    .compact(Some(instructions.to_owned()), cx())
    .await
    .unwrap();
  session.root().wait_for_idle(cx()).await.unwrap();
  {
    let requests = requests.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(Message::User(prompt)) = requests[0].0.messages().last() else {
      panic!("expected a user summary request");
    };
    let prompt = prompt.content.content_text("");
    assert!(prompt.contains("<user-instructions>"));
    assert!(prompt.contains(&format!("\n{instructions}\n</user-instructions>")));
  }
  let view = session
    .root()
    .context(cx(), ContextOptions::default())
    .await
    .unwrap();
  let summary = view.head.as_deref().expect("compaction entry");
  assert_eq!(head::compaction_summary_text(summary).unwrap(), text);
  session.close(cx()).await.unwrap();
}

#[tokio::test]
async fn a_second_compaction_summarizes_in_update_mode_over_the_previous_summary() {
  let fixture = Fixture::new();
  let session = fixture.open().await;
  fixture.turn(&session, "one", "answer one").await;
  fixture.turn(&session, "two", "answer two").await;
  fixture.reply("first summary");
  session.root().compact(None, cx()).await.unwrap();
  session.root().wait_for_idle(cx()).await.unwrap();
  fixture.turn(&session, "three", "answer three").await;
  fixture.reply("updated summary");
  session.root().compact(None, cx()).await.unwrap();
  session.root().wait_for_idle(cx()).await.unwrap();
  let text = newest_summary_text(&session).await.expect("second summary");
  assert!(text.contains("updated summary"), "newest summary: {text}");
  session.close(cx()).await.unwrap();
}

#[tokio::test]
async fn an_unused_auxiliary_model_shows_a_notice_once() {
  let fixture = Fixture::new();
  std::fs::write(
    fixture.dir.path().join("agent").join("settings.json"),
    r#"{"compaction":{"keepRecentTokens":1},"auxiliaryModel":"faux/missing"}"#,
  )
  .expect("settings file");
  let session = fixture.open().await;
  for round in ["one", "two"] {
    fixture.turn(&session, round, "an answer").await;
    fixture.reply("a summary");
    session.root().compact(None, cx()).await.unwrap();
    session.root().wait_for_idle(cx()).await.unwrap();
  }
  let notices = custom_rows(
    &session,
    super::auxiliary_model::AUXILIARY_MODEL_NOTICE_CUSTOM_TYPE,
  )
  .await;
  assert_eq!(
        notices,
        vec![crate::storage::entries::CustomEntryData {
            custom_type: super::auxiliary_model::AUXILIARY_MODEL_NOTICE_CUSTOM_TYPE.to_owned(),
            content: Some(UserContent::Text(
                "The auxiliaryModel setting \"faux/missing\" was not used for the compaction summary: no model with a configured key has this name. The session model faux/faux-1 ran it."
                    .to_owned()
            )),
            display: true,
            details: None,
            input: false,
            origin: None,
        }]
    );
  session.close(cx()).await.unwrap();
}

#[tokio::test]
async fn each_compaction_publishes_its_terminal_record_once() {
  let fixture = Fixture::new();
  let session = fixture.open().await;
  let terminal: Arc<Mutex<Vec<u64>>> = Arc::default();
  let seen = Arc::clone(&terminal);
  let subscription = session
    .harness()
    .subscribe_commits(Arc::new(
      move |publication: &CommitPublication, _cx: &eukhe_chord::context::Context| {
        for change in &publication.changes {
          if let CommitChange::Task(record) = change {
            if record.kind == COMPACTION_TASK.definition().name()
              && record.state.status() == TaskStatus::Terminal
            {
              seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(record.id.get());
            }
          }
        }
      },
    ))
    .unwrap();
  let root = session.root().clone();
  fixture.turn(&session, "one", "answer one").await;
  fixture.turn(&session, "two", "answer two").await;
  fixture.reply("first summary");
  let first = root.compact(None, cx()).await.unwrap();
  session.harness().wait_for_task(first, cx()).await.unwrap();
  fixture.turn(&session, "three", "answer three").await;
  fixture.reply("updated summary");
  let second = root.compact(None, cx()).await.unwrap();
  session.harness().wait_for_task(second, cx()).await.unwrap();
  session
    .harness()
    .conversation(root.id(), cx())
    .await
    .unwrap();
  drop(subscription);

  assert_eq!(
    *terminal.lock().unwrap_or_else(PoisonError::into_inner),
    [first.get(), second.get()]
  );
  session.close(cx()).await.unwrap();
}

#[tokio::test]
async fn update_mode_carries_the_previous_typed_summary_and_its_file_lists() {
  let fixture = Fixture::new();
  let session = fixture.open().await;
  fixture.turn(&session, "one", "answer one").await;
  let previous = CompactionSummary {
    summary: "prior work".to_owned(),
    read_files: vec!["/a.rs".to_owned()],
    modified_files: vec!["/b.rs".to_owned()],
  };
  let root = session.root().clone();
  let answer = root
    .entries(ConversationEntryQuery::default(), 1, None, cx())
    .await
    .unwrap()
    .items[0]
    .id;
  let draft = COMPACTION_ENTRY
    .draft(&TypedEntryDraft {
      model: Some(vec![Message::User(UserMessage {
        content: UserContent::Text(head::rendered_summary(&previous)),
        timestamp: 1,
      })]),
      data: CompactionData {
        reason: CompactionReason::Manual,
        summary: Some(previous),
      },
      head: Some(EntryHead::Entry(answer)),
      edits: None,
    })
    .unwrap();
  let conversation_id = root.id();
  root
    .commit(
      move |tx| async move {
        tx.append_entry(conversation_id, draft).await?;
        Ok(())
      },
      cx(),
    )
    .await
    .unwrap();
  fixture.turn(&session, "two", "answer two").await;
  let requests: Arc<Mutex<Vec<String>>> = Arc::default();
  let recorded = Arc::clone(&requests);
  fixture
    .faux
    .append_responses(vec![FauxResponseStep::Factory(Arc::new(
      move |context, _, _, _| {
        recorded
          .lock()
          .unwrap_or_else(PoisonError::into_inner)
          .push(serde_json::to_string(context.messages()).unwrap());
        Box::pin(async { Ok(stop_message("updated summary")) })
      },
    ))]);
  root.compact(None, cx()).await.unwrap();
  root.wait_for_idle(cx()).await.unwrap();

  let request = requests
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .concat();
  assert!(
    request.contains("<previous-summary>\\nprior work\\n</previous-summary>"),
    "summarizer request: {request}"
  );
  let newest = root
    .entries(ConversationEntryQuery::default(), 1, None, cx())
    .await
    .unwrap()
    .items
    .remove(0);
  let compaction = COMPACTION_ENTRY.narrow(newest).unwrap().unwrap();
  assert_eq!(
    compaction.data().summary.clone(),
    Some(CompactionSummary {
      summary: "updated summary".to_owned(),
      read_files: vec!["/a.rs".to_owned()],
      modified_files: vec!["/b.rs".to_owned()],
    })
  );
  session.close(cx()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn input_and_reads_proceed_while_the_summary_is_in_flight() {
  let fixture = Fixture::new();
  let session = fixture.open().await;
  fixture.turn(&session, "one", "answer one").await;
  let reached = Arc::new(Notify::new());
  let release = Arc::new(Notify::new());
  let (gate_reached, gate_release) = (Arc::clone(&reached), Arc::clone(&release));
  fixture
    .faux
    .append_responses(vec![FauxResponseStep::Factory(Arc::new(
      move |_, _, _, _| {
        let (reached, release) = (Arc::clone(&gate_reached), Arc::clone(&gate_release));
        Box::pin(async move {
          reached.notify_one();
          release.notified().await;
          Ok(stop_message("gated summary"))
        })
      },
    ))]);
  session.root().compact(None, cx()).await.unwrap();
  reached.notified().await;

  let page = session
    .root()
    .entries(ConversationEntryQuery::default(), 64, None, cx())
    .await
    .unwrap();
  assert_ne!(page.items.len(), 0);
  fixture.reply("answer two");
  let input = fixture.submit(&session, "two").await;
  assert_eq!(
    input.wait(cx()).await.unwrap().state.status(),
    SubmissionStatus::Done
  );
  assert_eq!(newest_summary_text(&session).await, None);

  release.notify_one();
  session.root().wait_for_idle(cx()).await.unwrap();
  let text = newest_summary_text(&session).await.expect("summary placed");
  assert!(text.contains("gated summary"), "summary: {text}");
  session.close(cx()).await.unwrap();
}

type Captured = (
  eukhe_types::pi_ai::TranscriptContext,
  eukhe_ai::types::SimpleStreamOptions,
);

fn recorded(
  requests: &Arc<Mutex<Vec<Captured>>>,
  seen: &Arc<Notify>,
  reply: AssistantMessage,
) -> FauxResponseStep {
  let (requests, seen) = (Arc::clone(requests), Arc::clone(seen));
  FauxResponseStep::factory(move |context, options, _, _| {
    requests
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .push((context.clone(), options.cloned().unwrap_or_default()));
    seen.notify_one();
    Ok(reply.clone())
  })
}

fn unmarked(mut body: serde_json::Value) -> serde_json::Value {
  fn strip(value: &mut serde_json::Value) {
    match value {
      serde_json::Value::Object(object) => {
        object.remove("cache_control");
        if let Some(serde_json::Value::String(text)) = object.get("content") {
          let block = serde_json::json!([{ "type": "text", "text": text }]);
          object.insert("content".to_owned(), block);
        }
        object.values_mut().for_each(strip);
      }
      serde_json::Value::Array(items) => items.iter_mut().for_each(strip),
      serde_json::Value::Null
      | serde_json::Value::Bool(_)
      | serde_json::Value::Number(_)
      | serde_json::Value::String(_) => {}
    }
  }
  strip(&mut body);
  body
}

async fn wire(request: &Captured) -> (serde_json::Value, Vec<serde_json::Value>) {
  let mut body =
    unmarked(crate::session::open::tests::anthropic_body(&request.0, &request.1).await);
  let messages = body["messages"].as_array().expect("messages").clone();
  assert!(messages.iter().all(|message| message["role"] != "system"));
  body.as_object_mut().expect("body").remove("messages");
  (body, messages)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_review_continues_the_sessions_request() {
  let fixture = Fixture::new();
  std::fs::write(
    fixture.dir.path().join("agent").join("settings.json"),
    r#"{"compaction":{"enabled":true,"reserveTokens":1,"keepRecentTokens":10}}"#,
  )
  .expect("settings file");
  let requests: Arc<Mutex<Vec<Captured>>> = Arc::default();
  let arrived = Arc::new(Notify::new());
  let overflow = faux_assistant_message(
    vec![faux_text("")],
    FauxAssistantMessageOptions {
      stop_reason: Some(StopReason::Error),
      error_message: Some("prompt is too long: 213462 tokens > 200000 maximum".to_owned()),
      ..FauxAssistantMessageOptions::default()
    },
  );
  fixture.faux.set_responses(
    [
      stop_message("seed reply"),
      overflow,
      stop_message("the summary"),
      stop_message("recovered reply"),
      stop_message(r#"{"shouldRefine": false, "rationale": "one-off"}"#),
      stop_message("next reply"),
    ]
    .into_iter()
    .map(|reply| recorded(&requests, &arrived, reply))
    .collect(),
  );
  let session = fixture.open().await;
  let seed = format!("seed turn {}", "x".repeat(48_000));
  let probe = format!("overflow probe {}", "x".repeat(48_000));
  fixture.submit(&session, &seed).await;
  session.root().wait_for_idle(cx()).await.unwrap();
  fixture.submit(&session, &probe).await;
  session.root().wait_for_idle(cx()).await.unwrap();
  let count = || {
    requests
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .len()
  };
  while count() < 5 {
    arrived.notified().await;
  }
  fixture.submit(&session, "next prompt").await;
  session.root().wait_for_idle(cx()).await.unwrap();
  session.close(cx()).await.unwrap();

  let requests = requests
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .clone();
  let [_, _, _, retried, review, next] = &requests[..] else {
    panic!("six requests: {}", requests.len());
  };
  let review_messages = review.0.messages();
  let Some(Message::User(prompt)) = review_messages.last() else {
    panic!("the review prompt ends the review");
  };
  assert!(matches!(&prompt.content, UserContent::Text(text)
        if text.starts_with(crate::orchestration::refinement::planner::AUTO_REFINE_REVIEW_SYSTEM_PROMPT)));
  let Some(Message::Assistant(answer)) = review_messages.iter().rev().nth(1) else {
    panic!("the answer precedes the review prompt");
  };
  assert_eq!(
    answer
      .content
      .iter()
      .map(|block| match block {
        eukhe_types::pi_ai::AssistantContentBlock::Text(text) => {
          (text.text.as_ref(), text.cache_breakpoint)
        }
        eukhe_types::pi_ai::AssistantContentBlock::Thinking(_)
        | eukhe_types::pi_ai::AssistantContentBlock::ToolCall(_) => ("", None),
      })
      .collect::<Vec<_>>(),
    vec![(
      "recovered reply",
      Some(eukhe_types::pi_ai::CacheBreakpoint::Ephemeral)
    )]
  );

  let (retried_body, retried_messages) = wire(retried).await;
  let (review_body, review_wire) = wire(review).await;
  let (next_body, next_wire) = wire(next).await;
  assert_eq!(review_body, retried_body);
  assert_eq!(next_body, review_body);
  assert_eq!(review_wire[..retried_messages.len()], retried_messages[..]);
  let shared = review_wire.len() - 1;
  assert_eq!(next_wire.len(), shared + 1);
  assert_eq!(next_wire[..shared], review_wire[..shared]);
}

const PROVIDER_WINDOW: usize = 128_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Counted {
  summary: bool,
  overflow: bool,
  clamped: bool,
}

fn counting_provider(log: &Arc<Mutex<Vec<Counted>>>, reply: &str) -> FauxResponseStep {
  let (log, reply) = (Arc::clone(log), reply.to_owned());
  FauxResponseStep::factory(move |context, _, _, _| {
    let wire: Vec<String> = context
      .messages()
      .iter()
      .map(|message| serde_json::to_string(message).expect("message json"))
      .collect();
    let tokens: usize = wire.iter().map(|json| json.chars().count()).sum();
    let counted = Counted {
      summary: wire
        .iter()
        .any(|json| json.contains("You are a context summarization assistant")),
      overflow: tokens > PROVIDER_WINDOW,
      clamped: wire
        .iter()
        .any(|json| json.contains("more characters truncated]")),
    };
    log
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .push(counted);
    Ok(if counted.overflow {
      faux_assistant_message(
        vec![faux_text("")],
        FauxAssistantMessageOptions {
          stop_reason: Some(StopReason::Error),
          error_message: Some(format!(
            "prompt is too long: {tokens} tokens > {PROVIDER_WINDOW} maximum"
          )),
          ..FauxAssistantMessageOptions::default()
        },
      )
    } else if counted.summary {
      stop_message("the summary")
    } else {
      stop_message(&reply)
    })
  })
}

async fn custom_rows(
  session: &EukheSession,
  kind: &str,
) -> Vec<crate::storage::entries::CustomEntryData> {
  let mut rows = Vec::new();
  let mut cursor = None;
  loop {
    let page = session
      .root()
      .entries(ConversationEntryQuery::default(), 64, cursor, cx())
      .await
      .unwrap();
    rows.extend(
      page
        .items
        .into_iter()
        .filter_map(|entry| {
          crate::storage::entries::CUSTOM_ENTRY
            .narrow(entry)
            .expect("custom data")
        })
        .filter(|entry| entry.data().custom_type == kind)
        .map(|entry| entry.data().clone()),
    );
    match page.next {
      Some(next) => cursor = Some(next),
      None => break,
    }
  }
  rows.reverse();
  rows
}

async fn compaction_outcome_rows(session: &EukheSession) -> Vec<String> {
  custom_rows(
    session,
    crate::session::context::messages::COMPACTION_OUTCOME_CUSTOM_TYPE,
  )
  .await
  .into_iter()
  .filter_map(|data| match data.content {
    Some(UserContent::Text(text)) => Some(text),
    Some(UserContent::Blocks(_)) | None => None,
  })
  .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_oversized_prompt_leaves_the_session_usable() {
  let fixture = Fixture::new();
  std::fs::write(
    fixture.dir.path().join("agent").join("settings.json"),
    r#"{"compaction":{"enabled":true}}"#,
  )
  .expect("settings file");
  let log: Arc<Mutex<Vec<Counted>>> = Arc::default();
  fixture.faux.set_responses(
    (0..16)
      .map(|_| counting_provider(&log, "small reply"))
      .collect(),
  );
  let session = fixture.open().await;
  let mut statuses = Vec::new();
  for prompt in [
    " the".repeat(41_000),
    "Reply with exactly: SMALL1-OK".to_owned(),
    "Reply with exactly: SMALL2-OK".to_owned(),
  ] {
    let input = fixture.submit(&session, &prompt).await;
    statuses.push(input.wait(cx()).await.unwrap().state.status());
    session.root().wait_for_idle(cx()).await.unwrap();
  }
  let rows = compaction_outcome_rows(&session).await;
  session.close(cx()).await.unwrap();

  assert_eq!(
    statuses,
    vec![
      SubmissionStatus::Unanswered,
      SubmissionStatus::Done,
      SubmissionStatus::Done
    ]
  );
  assert_eq!(
    rows,
    vec![super::observer::OVERFLOW_TURN_TOO_LARGE.to_owned()]
  );
  let log = log.lock().unwrap_or_else(PoisonError::into_inner).clone();
  let agent_overflow = Counted {
    summary: false,
    overflow: true,
    clamped: false,
  };
  assert_eq!(
    log[..4],
    [
      agent_overflow,
      agent_overflow,
      Counted {
        summary: true,
        overflow: true,
        clamped: false,
      },
      Counted {
        summary: true,
        overflow: false,
        clamped: true,
      },
    ],
    "requests: {log:?}"
  );
  assert!(
    log[4..].iter().all(|request| !request.overflow),
    "requests: {log:?}"
  );
}
