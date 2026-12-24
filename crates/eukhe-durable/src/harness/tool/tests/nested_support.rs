use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use eukhe_chord::context::Context;
use futures::future::BoxFuture;

use eukhe_ai::providers::faux::FauxResponseStep;
use eukhe_chord::json::{from_json, JsonValue};
use eukhe_types::pi_ai::{
  AssistantMessage, JsonObject as PiJsonObject, Message, TextContent, ToolResultMessage,
  UserContentBlock,
};
use futures::FutureExt;

use super::support::{calls, done, submit_and_wait, tool_with};
use crate::entries::TOOL_RESULT_ENTRY;
use crate::harness::define::define_tool;
use crate::harness::events::{watch_events, AgentEvent, AgentEventStream};
use crate::harness::live::{LiveState, LIVE_DOC};
use crate::harness::tests::chat_support::{all_entries, open_chat, ChatSetup, OpenChat};
use crate::harness::tests::support::{add_tool, context, empty_object_schema};
use crate::harness::tool::ToolTaskInput;
use crate::harness::types::{
  ExecuteToolOptions, NestedToolExecutionResult, ToolDiagnostic, ToolExecutionApi,
  ToolExecutionResult, ToolRegistration,
};
use crate::harness::{Conversation, Harness};
use crate::session::SessionResult;
pub(crate) use crate::storage::test_support::{jsonl, store_path};
use crate::storage::MemoryStorage;
use crate::types::{AnyTaskRecord, ConversationId, EntryRecord, SubmissionStatus, TaskQuery};

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
  mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn json(text: &str) -> JsonValue {
  JsonValue::parse(text).expect("valid JSON literal")
}

pub(crate) fn object(value: serde_json::Value) -> PiJsonObject {
  let serde_json::Value::Object(object) = value else {
    panic!("an object literal");
  };
  object
}

pub(crate) fn returning(
  name: &str,
  result: ToolExecutionResult,
  extra: impl FnOnce(&mut ToolRegistration),
) -> Arc<ToolRegistration> {
  let mut registration =
    ToolRegistration::new(name, name, empty_object_schema(), move |_, _, _| {
      let result = result.clone();
      async move { Ok(result) }
    });
  extra(&mut registration);
  define_tool(registration)
}

pub(crate) fn call(name: &str) -> AssistantMessage {
  calls(&[(name, serde_json::json!({}), "c1")])
}

pub(crate) type Received = Arc<Mutex<Vec<NestedToolExecutionResult>>>;

pub(crate) fn probe(list: Vec<(&str, serde_json::Value)>) -> (Arc<ToolRegistration>, Received) {
  let received: Received = Arc::default();
  let list: Vec<(String, PiJsonObject)> = list
    .into_iter()
    .map(|(name, args)| (name.to_owned(), object(args)))
    .collect();
  let sink = Arc::clone(&received);
  let registration = define_tool(ToolRegistration::new(
    "probe",
    "probe",
    empty_object_schema(),
    move |_, api, cx| {
      let (list, sink) = (list.clone(), Arc::clone(&sink));
      async move {
        for (name, args) in list {
          let result = api
            .execute_tool(&name, args, &cx, ExecuteToolOptions::default())
            .await?;
          lock(&sink).push(result);
        }
        Ok(ToolExecutionResult::default())
      }
    },
  ));
  (registration, received)
}

pub(crate) async fn run_probe(setup: &ChatSetup) -> OpenChat {
  let steps: Vec<FauxResponseStep> = vec![call("probe").into(), done().into()];
  setup.faux.set_responses(steps);
  let chat = open_chat(Arc::new(MemoryStorage::new()), setup, None)
    .await
    .unwrap();
  submit_and_wait(&chat.root, "go").await;
  chat
}

pub(crate) async fn nested(setup: &ChatSetup, name: &str) -> NestedToolExecutionResult {
  let (registration, received) = probe(vec![(name, serde_json::json!({}))]);
  add_tool(&setup.registry, registration, None).unwrap();
  let chat = run_probe(setup).await;
  chat.harness.close(context()).await.unwrap();
  let mut received = lock(&received);
  received.pop().expect("the probe received a result")
}

pub(crate) async fn direct(setup: &ChatSetup, name: &str) -> ToolResultMessage {
  setup
    .faux
    .set_responses(vec![call(name).into(), done().into()]);
  let chat = open_chat(Arc::new(MemoryStorage::new()), setup, None)
    .await
    .unwrap();
  submit_and_wait(&chat.root, "go").await;
  let entries = all_entries(&chat.root, context()).await.unwrap();
  chat.harness.close(context()).await.unwrap();
  let entry = entries
    .iter()
    .find(|candidate| TOOL_RESULT_ENTRY.is(Some(candidate)))
    .expect("a tool result entry");
  match entry.model.as_deref() {
    Some([Message::ToolResult(message), ..]) => message.clone(),
    other => panic!("tool result entry without a tool result message: {other:?}"),
  }
}

pub(crate) fn codes(diagnostics: &[ToolDiagnostic]) -> Vec<Option<&str>> {
  diagnostics
    .iter()
    .map(|diagnostic| diagnostic.code.as_deref())
    .collect()
}

pub(crate) fn text_item(value: &str) -> UserContentBlock {
  UserContentBlock::Text(TextContent::new(value))
}

pub(crate) fn text_result(value: &str) -> ToolExecutionResult {
  ToolExecutionResult {
    output: Some(vec![text_item(value)]),
    ..ToolExecutionResult::default()
  }
}

pub(crate) fn echo_tool(
  extra: impl FnOnce(&mut ToolRegistration),
) -> (Arc<ToolRegistration>, Arc<AtomicUsize>) {
  let runs = Arc::new(AtomicUsize::new(0));
  let counted = Arc::clone(&runs);
  let registration = tool_with(
    "echo",
    move |args, _, _| {
      counted.fetch_add(1, Ordering::SeqCst);
      let text = args["text"].as_str().unwrap_or_default().to_owned();
      async move { Ok(text_result(&format!("echo {text}"))) }
    },
    extra,
  );
  (registration, runs)
}

pub(crate) fn call_with(name: &str, args: serde_json::Value, id: &str) -> AssistantMessage {
  calls(&[(name, args, id)])
}

pub(crate) fn nested_text(result: &NestedToolExecutionResult) -> String {
  result
    .structured_output
    .as_ref()
    .and_then(JsonValue::as_str)
    .unwrap_or_default()
    .to_owned()
}

pub(crate) async fn tool_tasks(harness: &Harness) -> Vec<AnyTaskRecord> {
  harness
    .commit(
      |tx| async move {
        tx.scan_tasks(
          TaskQuery {
            kind: Some("pi.tool".to_owned()),
            ..TaskQuery::default()
          },
          100,
          None,
        )
        .await
      },
      context(),
    )
    .await
    .expect("scan tool tasks")
    .items
}

pub(crate) fn input_of(record: &AnyTaskRecord) -> ToolTaskInput {
  from_json(&record.input).expect("a tool task input")
}

pub(crate) fn is_nested(record: &AnyTaskRecord) -> bool {
  matches!(input_of(record), ToolTaskInput::Nested { .. })
}

pub(crate) async fn nested_tasks(harness: &Harness) -> Vec<AnyTaskRecord> {
  tool_tasks(harness)
    .await
    .into_iter()
    .filter(is_nested)
    .collect()
}

pub(crate) struct Ran {
  pub(crate) harness: Harness,
  pub(crate) root: Conversation,
  pub(crate) status: SubmissionStatus,
  pub(crate) entries: Vec<EntryRecord>,
}

pub(crate) async fn run_once(setup: &ChatSetup, responses: Vec<AssistantMessage>) -> Ran {
  setup
    .faux
    .set_responses(responses.into_iter().map(Into::into).collect());
  let OpenChat { harness, root } = open_chat(Arc::new(MemoryStorage::new()), setup, None)
    .await
    .unwrap();
  let status = submit_and_wait(&root, "go").await;
  let entries = all_entries(&root, context()).await.unwrap();
  Ran {
    harness,
    root,
    status,
    entries,
  }
}

pub(crate) fn results(entries: &[EntryRecord]) -> Vec<ToolResultMessage> {
  super::support::results(entries)
}

pub(crate) type Events = Arc<Mutex<Vec<AgentEvent>>>;

pub(crate) async fn listen(
  harness: &Harness,
  conversation: ConversationId,
) -> (AgentEventStream, Events) {
  let stream = watch_events(harness, conversation, context())
    .await
    .unwrap();
  let events: Events = Arc::default();
  let sink = Arc::clone(&events);
  stream
    .start(Arc::new(move |batch, _| {
      lock(&sink).extend(batch.iter().cloned());
      futures::future::ready(Ok(())).boxed()
    }))
    .unwrap();
  (stream, events)
}

pub(crate) fn end_of(events: &Events, call_id: &str) -> Option<AgentEvent> {
  lock(events)
        .iter()
        .find(|event| {
            matches!(event, AgentEvent::ToolExecutionEnd { call, .. } if call.tool_call_id == call_id)
        })
        .cloned()
}

pub(crate) fn end_result(events: &Events, call_id: &str) -> Option<NestedToolExecutionResult> {
  match end_of(events, call_id) {
    Some(AgentEvent::ToolExecutionEnd { result, .. }) => result,
    _ => None,
  }
}

pub(crate) fn starts_and_ends(events: &Events) -> Vec<(&'static str, String, Option<String>)> {
  lock(events)
    .iter()
    .filter_map(|event| match event {
      AgentEvent::ToolExecutionStart { call, .. } | AgentEvent::ToolExecutionEnd { call, .. } => {
        Some((
          event.kind(),
          call.tool_call_id.clone(),
          call.parent_tool_call_id.clone(),
        ))
      }
      _ => None,
    })
    .collect()
}

pub(crate) async fn live(harness: &Harness, conversation: ConversationId) -> Option<LiveState> {
  harness
    .snapshot(&LIVE_DOC, conversation, context())
    .await
    .unwrap()
    .map(|value| from_json(&JsonValue::Object(value)).unwrap())
}

pub(crate) async fn assert_live_empty(harness: &Harness, conversation: ConversationId) {
  let value = harness
    .snapshot(&LIVE_DOC, conversation, context())
    .await
    .unwrap()
    .map(JsonValue::Object);
  assert_eq!(value, Some(JsonValue::object()));
}

pub(crate) fn exec(
  api: &Arc<dyn ToolExecutionApi>,
  name: &str,
  args: serde_json::Value,
  cx: &Context,
) -> BoxFuture<'static, SessionResult<NestedToolExecutionResult>> {
  api.execute_tool(name, object(args), cx, ExecuteToolOptions::default())
}

pub(crate) fn exec_key(
  api: &Arc<dyn ToolExecutionApi>,
  name: &str,
  args: serde_json::Value,
  cx: &Context,
  key: &str,
) -> BoxFuture<'static, SessionResult<NestedToolExecutionResult>> {
  let options = ExecuteToolOptions {
    key: Some(key.to_owned()),
    progress: None,
  };
  api.execute_tool(name, object(args), cx, options)
}

pub(crate) fn plain<T: serde::Serialize>(value: &T) -> serde_json::Value {
  serde_json::to_value(value).expect("serializable")
}

pub(crate) type Slot<T> = Arc<Mutex<Option<T>>>;

pub(crate) fn taken<T: Clone>(slot: &Slot<T>) -> T {
  lock(slot).clone().expect("the slot was filled")
}

pub(crate) async fn hang(cx: &Context) -> crate::session::SessionError {
  crate::harness::tests::task_support::aborted(&cx.abort_signal().expect("a call signal")).await
}

pub(crate) async fn open_jsonl(path: &std::path::Path, setup: &ChatSetup) -> OpenChat {
  open_chat(jsonl(path).await, setup, None).await.unwrap()
}

pub(crate) async fn submit_go(root: &Conversation) -> crate::types::SubmissionId {
  root
    .submit(
      crate::harness::types::InputSubmissionDraft::new("go"),
      context(),
    )
    .await
    .unwrap()
    .id()
}

pub(crate) async fn settle(harness: &Harness, id: crate::types::SubmissionId) -> SubmissionStatus {
  harness
    .submission(id, context())
    .await
    .unwrap()
    .expect("the submission exists")
    .wait(context())
    .await
    .unwrap()
    .state
    .status()
}
