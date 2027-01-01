use std::fmt::Write as _;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use eukhe_ai::api::simple_options::MIN_ANSWER_TOKENS;
use eukhe_types::pi_ai::{AssistantMessage, ContentBlockText, Message, UserContent, UserMessage};
use futures::future::BoxFuture;
use futures::FutureExt as _;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

use super::*;
use crate::session::admission::{
  AdmissionError, AdmissionRegistry, AdmissionSnapshot, LocalAdmission, ModelPermit,
  ProviderAdmission,
};
use crate::session::memory::{chat_dir, Kind, Memory, MemoryStatus, NODE, SETTLE_TIMEOUT};

/// A reply that starts, then stalls.
const STALLED: &str = concat!(
  "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\r\n",
  r#"data: {"id":"c","object":"chat.completion.chunk","created":0,"model":"m","#,
  r#""choices":[{"index":0,"delta":{"content":"li"},"finish_reason":null}]}"#,
  "\n\n",
);

/// Fail instead of hanging when a step never comes.
async fn within<F: Future>(future: F) -> F::Output {
  tokio::time::timeout(Duration::from_secs(30), future)
    .await
    .expect("the step comes")
}

/// One HTTP request's JSON body.
async fn read_body(socket: &mut TcpStream) -> Value {
  let mut request = Vec::new();
  let mut buffer = [0u8; 8192];
  loop {
    let read = socket.read(&mut buffer).await.unwrap();
    assert_ne!(read, 0, "the request ends before its body");
    request.extend_from_slice(&buffer[..read]);
    let Some(end) = request.windows(4).position(|window| window == b"\r\n\r\n") else {
      continue;
    };
    let length = std::str::from_utf8(&request[..end])
      .unwrap()
      .lines()
      .find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name
          .eq_ignore_ascii_case("content-length")
          .then(|| value.trim().parse::<usize>())
      })
      .expect("a sized body")
      .unwrap();
    let body = end + 4;
    if request.len() >= body + length {
      return serde_json::from_slice(&request[body..body + length]).unwrap();
    }
  }
}

/// Answer one request with `content`, then close the connection.
async fn reply_with(mut socket: TcpStream, content: &str) {
  let mut answer =
    String::from("HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n");
  for (delta, finish_reason) in [
    (json!({"role": "assistant", "content": content}), None),
    (json!({}), Some("stop")),
  ] {
    let chunk = json!({
        "id": "c",
        "object": "chat.completion.chunk",
        "created": 0,
        "model": "m",
        "choices": [{"index": 0, "delta": delta, "finish_reason": finish_reason}]
    });
    write!(answer, "data: {chunk}\n\n").unwrap();
  }
  answer.push_str("data: [DONE]\n\n");
  socket.write_all(answer.as_bytes()).await.unwrap();
}

/// Whether the client closed `socket` (a reset closes it as well as an
/// end of stream).
async fn closed(socket: &mut TcpStream) -> bool {
  let mut rest = [0u8; 1];
  within(socket.read(&mut rest)).await.unwrap_or(0) == 0
}

fn context(text: &str) -> Context {
  Context {
    system_prompt: None,
    messages: vec![Message::User(UserMessage {
      content: UserContent::Text(text.to_string()),
      timestamp: 0,
    })],
    tools: None,
  }
}

fn text(reply: &AssistantMessage) -> String {
  reply
    .content
    .iter()
    .filter_map(ContentBlockText::text_block)
    .collect()
}

/// The tests' admission authority: a registry of its own (never the
/// process's shared one) at the agent dir's limits, reporting the class
/// of every request that has to wait.
struct Watched {
  inner: LocalAdmission,
  queued: mpsc::UnboundedSender<AdmissionPriority>,
}

impl ProviderAdmission for Watched {
  async fn acquire(&self, request: AdmissionRequest) -> Result<ModelPermit, AdmissionError> {
    let AdmissionRequest {
      provider_id,
      priority,
      on_queued,
    } = request;
    let queued = self.queued.clone();
    self
      .inner
      .acquire(AdmissionRequest {
        provider_id,
        priority,
        on_queued: QueuedNotice::new(move || {
          on_queued.notify();
          queued.send(priority).unwrap();
        }),
      })
      .await
  }
}

/// An agent dir whose compactor model `local/m` is served by
/// `listener`, with `settings` (the global settings beside
/// `memory.model`).
struct Setup {
  dir: TempDir,
  listener: TcpListener,
  registry: Arc<AdmissionRegistry>,
  admission: AdmissionHandle,
  queued: mpsc::UnboundedReceiver<AdmissionPriority>,
}

async fn setup(mut settings: Value) -> Setup {
  let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
  let port = listener.local_addr().unwrap().port();
  let dir = tempfile::tempdir().unwrap();
  settings["memory"] = json!({"model": "local/m"});
  std::fs::write(dir.path().join("settings.json"), settings.to_string()).unwrap();
  let models = json!({"providers": {"local": {
      "baseUrl": format!("http://127.0.0.1:{port}/v1"),
      "apiKey": "local-key",
      "api": "openai-completions",
      "models": [{"id": "m", "contextWindow": 262_144, "maxTokens": 131_072}]
  }}});
  std::fs::write(dir.path().join("models.json"), models.to_string()).unwrap();
  let registry = Arc::new(AdmissionRegistry::default());
  let settings_dir = dir.path().to_path_buf();
  let inner = LocalAdmission::new(Arc::clone(&registry), move || {
    crate::resources::settings::SettingsManager::create(&settings_dir, &settings_dir)
      .get_admission_limits()
  });
  let (sender, queued) = mpsc::unbounded_channel();
  Setup {
    dir,
    listener,
    registry,
    admission: AdmissionHandle::new(Arc::new(Watched {
      inner,
      queued: sender,
    })),
    queued,
  }
}

impl Setup {
  fn summarizer(&self) -> SettingsSummarizer {
    SettingsSummarizer::new(self.dir.path().to_path_buf(), self.admission.clone())
  }

  fn snapshot(&self) -> AdmissionSnapshot {
    self.registry.controller("local").snapshot()
  }

  /// A session's request to the compactor's provider.
  fn interactive(&self) -> BoxFuture<'static, Result<ModelPermit, AdmissionError>> {
    self.admission.acquire(AdmissionRequest {
      provider_id: "local".to_string(),
      priority: AdmissionPriority::Interactive,
      on_queued: QueuedNotice::new(|| {}),
    })
  }

  async fn accept(&self) -> TcpStream {
    within(self.listener.accept()).await.unwrap().0
  }
}

struct Recording {
  reports: std::sync::mpsc::Sender<AdmissionFeedback>,
  invalidate: Option<PathBuf>,
}

impl ProviderAdmission for Recording {
  fn acquire(
    &self,
    request: AdmissionRequest,
  ) -> impl Future<Output = Result<ModelPermit, AdmissionError>> + Send {
    assert_eq!(request.priority, AdmissionPriority::Background);
    if let Some(settings) = &self.invalidate {
      request.on_queued.notify();
      std::fs::write(settings, r#"{"memory":{"model":"local/gone"}}"#).unwrap();
    }
    let reports = self.reports.clone();
    std::future::ready(Ok(ModelPermit::reporting_feedback(
      tokio_util::sync::CancellationToken::new(),
      move |feedback| reports.send(feedback).unwrap(),
    )))
  }
}

fn recording_call(
  setup: &Setup,
  invalidate: Option<PathBuf>,
) -> (
  SummarizerFuture,
  std::sync::mpsc::Receiver<AdmissionFeedback>,
) {
  let (reports, feedback) = std::sync::mpsc::channel();
  let admission = AdmissionHandle::new(Arc::new(Recording {
    reports,
    invalidate,
  }));
  let summarizer = SettingsSummarizer::new(setup.dir.path().to_path_buf(), admission);
  let call = summarizer.complete(context("hi"), ResponseStarted::default());
  (call, feedback)
}

#[tokio::test]
async fn completed_call_reports_success_once() {
  let setup = setup(json!({})).await;
  let (call, reports) = recording_call(&setup, None);
  let call = tokio::spawn(call);
  let mut socket = setup.accept().await;
  within(read_body(&mut socket)).await;
  reply_with(socket, "summary").await;
  assert_eq!(text(&within(call).await.unwrap().unwrap()), "summary");
  assert_eq!(
    reports.try_iter().collect::<Vec<_>>(),
    [AdmissionFeedback::from(AdmissionOutcome::Success)]
  );
}

#[tokio::test]
async fn rate_limited_call_reports_retry_after_in_milliseconds_once() {
  let setup = setup(json!({})).await;
  let (call, reports) = recording_call(&setup, None);
  let call = tokio::spawn(call);
  let mut socket = setup.accept().await;
  within(read_body(&mut socket)).await;
  let answer = concat!(
    "HTTP/1.1 429 Too Many Requests\r\ncontent-type: application/json\r\n",
    "Retry-After: 7\r\nconnection: close\r\n\r\n",
    r#"{"error":{"message":"Rate limit reached","type":"rate_limit_error"}}"#,
  );
  socket.write_all(answer.as_bytes()).await.unwrap();
  drop(socket);
  assert_eq!(
    within(call).await.unwrap().unwrap().stop_reason,
    pi_ai::StopReason::Error
  );
  assert_eq!(
    reports.try_iter().collect::<Vec<_>>(),
    [AdmissionFeedback {
      outcome: AdmissionOutcome::RateLimited,
      retry_after_ms: Some(7_000),
    }]
  );
}

#[tokio::test]
async fn dropping_a_streaming_call_reports_cancellation_once() {
  let setup = setup(json!({})).await;
  let (call, reports) = recording_call(&setup, None);
  let call = tokio::spawn(call);
  let mut socket = setup.accept().await;
  within(read_body(&mut socket)).await;
  socket.write_all(STALLED.as_bytes()).await.unwrap();
  call.abort();
  assert!(within(call).await.unwrap_err().is_cancelled());
  assert_eq!(
    reports.try_iter().collect::<Vec<_>>(),
    [AdmissionFeedback::from(AdmissionOutcome::Cancelled)]
  );
}

#[tokio::test]
async fn failing_to_resolve_after_queueing_reports_rejection_once() {
  let setup = setup(json!({})).await;
  let (call, reports) = recording_call(&setup, Some(setup.dir.path().join("settings.json")));
  let error = within(call).await.unwrap_err();
  assert!(error.to_string().contains("local/gone"));
  assert_eq!(
    reports.try_iter().collect::<Vec<_>>(),
    [AdmissionFeedback::from(AdmissionOutcome::Rejected)]
  );
}

/// A compactor call asks for at most the default `high` thinking budget
/// plus [`MIN_ANSWER_TOKENS`] (16384 + 1024), however large the
/// model's own budget, and dropping it mid-stream closes its request:
/// the provider streams on a task of its own.
#[tokio::test]
async fn a_compactor_call_is_capped_and_closes_its_request_when_dropped() {
  let setup = setup(json!({"providerMaxInFlight": {}})).await;
  let call = tokio::spawn(
    setup
      .summarizer()
      .complete(context("hi"), ResponseStarted::default()),
  );
  let mut socket = setup.accept().await;
  let body = within(read_body(&mut socket)).await;
  socket.write_all(STALLED.as_bytes()).await.unwrap();
  call.abort();
  assert_eq!(
    (
      body["max_completion_tokens"].clone(),
      closed(&mut socket).await
    ),
    (json!(17_408), true)
  );
}

/// Regression: the compactor cap follows the user's
/// `thinkingBudgets.high`. The old fixed cap (16384 + 1024) is below a
/// user budget of 30000 and left the call no answer room; the cap is
/// now that budget plus [`MIN_ANSWER_TOKENS`], and the request carries
/// the budgets the provider fits into it.
#[test]
fn the_compactor_cap_leaves_answer_room_over_a_user_thinking_budget() {
  let budgets = ThinkingBudgets {
    high: Some(30_000),
    ..ThinkingBudgets::default()
  };
  let expected = SimpleStreamOptions {
    stream: StreamOptions {
      session_id: Some(COMPACTOR_SESSION.to_string()),
      max_tokens: Some(31_024),
      ..StreamOptions::default()
    },
    reasoning: Some(pi_ai::ThinkingLevel::Medium),
    thinking_budgets: Some(budgets.clone()),
    ..SimpleStreamOptions::default()
  };
  let built = request_options(131_072, ModelThinkingLevel::Medium, Some(budgets));
  let old_cap: u64 = 16_384 + 1024;
  assert_eq!(
    (
      old_cap.checked_sub(30_000),
      format!("{built:?}"),
      built.stream.max_tokens.map(|cap| cap - 30_000)
    ),
    (None, format!("{expected:?}"), Some(MIN_ANSWER_TOKENS))
  );
}

/// The user's `thinkingBudgets.high` in settings reaches the compactor's
/// request cap on the wire.
#[tokio::test]
async fn a_compactor_call_cap_follows_the_users_thinking_budget() {
  let setup = setup(json!({
      "providerMaxInFlight": {},
      "thinkingBudgets": {"high": 30_000}
  }))
  .await;
  let call = tokio::spawn(
    setup
      .summarizer()
      .complete(context("hi"), ResponseStarted::default()),
  );
  let mut socket = setup.accept().await;
  let body = within(read_body(&mut socket)).await;
  call.abort();
  assert_eq!(body["max_completion_tokens"], json!(31_024));
}

/// A compactor call signals its response's start at the first streamed
/// event, while the response still runs: the calls waiting for its
/// prefix go then, not at its end (§3.3).
#[tokio::test]
async fn a_compactor_call_signals_its_response_start_before_it_ends() {
  let setup = setup(json!({"providerMaxInFlight": {}})).await;
  let (started, response) = ResponseStarted::channel();
  let call = tokio::spawn(setup.summarizer().complete(context("hi"), started));
  let mut socket = setup.accept().await;
  within(read_body(&mut socket)).await;
  socket.write_all(STALLED.as_bytes()).await.unwrap();
  within(response).await.unwrap();
  assert!(!call.is_finished());
  call.abort();
}

/// The compactor's calls take slots of their provider: past
/// `providerMaxInFlight` the next call waits, and goes out once the
/// slot frees.
#[tokio::test]
async fn compactor_calls_count_against_the_providers_limit() {
  let mut setup = setup(json!({"providerMaxInFlight": {"local": 1}})).await;
  let first = tokio::spawn(
    setup
      .summarizer()
      .complete(context("first"), ResponseStarted::default()),
  );
  let mut held = setup.accept().await;
  within(read_body(&mut held)).await;
  let second = tokio::spawn(
    setup
      .summarizer()
      .complete(context("second"), ResponseStarted::default()),
  );
  let waited = within(setup.queued.recv()).await;
  let while_held = setup.snapshot();
  reply_with(held, "one").await;
  let first = text(&within(first).await.unwrap().unwrap());
  let mut next = setup.accept().await;
  let body = within(read_body(&mut next)).await;
  reply_with(next, "two").await;
  let second = text(&within(second).await.unwrap().unwrap());
  assert_eq!(
    (
      waited,
      while_held,
      body["messages"].to_string().contains("second"),
      first,
      second,
      setup.snapshot()
    ),
    (
      Some(AdmissionPriority::Background),
      AdmissionSnapshot {
        background_active: 1,
        background_waiting: 1,
        ..AdmissionSnapshot::default()
      },
      true,
      "one".to_string(),
      "two".to_string(),
      AdmissionSnapshot::default()
    )
  );
}

/// A session request that comes while the compactor's call holds the
/// provider's only slot is admitted at once, and the call's request
/// stops; the call waits while the session's request runs, then goes
/// out again and builds its node: a preemption is no failure.
#[tokio::test]
async fn a_session_request_preempts_a_compactor_call_which_resumes_after_it() {
  let mut setup = setup(json!({"providerMaxInFlight": {"local": 1}})).await;
  let memory = Memory::open(chat_dir(setup.dir.path()), Arc::new(setup.summarizer()))
    .await
    .unwrap();
  memory.append(Kind::Echo, &"y".repeat(NODE)).await.unwrap();
  // A turn (a subagent's: the whole view) makes the line due.
  let turn = tokio::spawn({
    let memory = memory.clone();
    async move { memory.settled_history(SETTLE_TIMEOUT, 0).await }
  });
  let mut preempted = setup.accept().await;
  within(read_body(&mut preempted)).await;
  preempted.write_all(STALLED.as_bytes()).await.unwrap();
  let session = setup
    .interactive()
    .now_or_never()
    .expect("admitted at once")
    .expect("a slot");
  let stopped = closed(&mut preempted).await;
  let waited = within(setup.queued.recv()).await;
  let while_session_runs = setup.snapshot();
  drop(session);
  let mut resumed = setup.accept().await;
  within(read_body(&mut resumed)).await;
  reply_with(resumed, "echo: many y").await;
  assert_eq!(
    (
      stopped,
      waited,
      while_session_runs,
      within(turn).await.unwrap().unwrap().text,
      memory.status().await.unwrap()
    ),
    (
      true,
      Some(AdmissionPriority::Background),
      AdmissionSnapshot {
        active: 1,
        background_waiting: 1,
        ..AdmissionSnapshot::default()
      },
      "<chat>\n0+1|echo: many y\n</chat>".to_string(),
      MemoryStatus {
        messages: 1,
        nodes: 1,
        view_lines: 1,
        view_bytes: "echo: many y".len() as u64,
        unsummarized: 0,
        running: 0,
        last_error: None,
      }
    )
  );
}

/// Regression (audit H4): with no `memory.model`, a saved default
/// missing from the catalog moved the compactor to the next startup
/// default in silence. Now the call fails and names the saved default
/// and the reason.
#[test]
fn a_saved_default_missing_from_the_catalog_fails_the_compactor() {
  let dir = TempDir::new().unwrap();
  let settings = json!({"defaultProvider": "local", "defaultModel": "gone"});
  std::fs::write(dir.path().join("settings.json"), settings.to_string()).unwrap();
  let models = json!({"providers": {"local": {
      "baseUrl": "http://127.0.0.1:9/v1",
      "apiKey": "local-key",
      "api": "openai-completions",
      "models": [{"id": "m"}]
  }}});
  std::fs::write(dir.path().join("models.json"), models.to_string()).unwrap();
  let Err(error) = resolve(dir.path()) else {
    panic!("the compactor ran on another model");
  };
  assert_eq!(
            error.to_string(),
            "the saved default model local/gone did not run the memory compactor: the model catalog does not have it. Fix the default, or set memory.model (provider/model-id) in settings.json."
        );
}
