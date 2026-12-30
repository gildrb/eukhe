#![allow(clippy::large_futures)]
#![allow(
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]
// The fn-length threshold is a style gate, not correctness; the structure
// campaign owns the god-fn splits as a follow-up.
#![allow(clippy::too_many_lines)]
// API-shape opinions, not defects; the surfaces are deliberate.
#![allow(
  clippy::unnecessary_wraps,
  clippy::zero_sized_map_values,
  clippy::struct_excessive_bools,
  clippy::struct_field_names
)]
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

#[path = "support/daemon.rs"]
mod daemon;
#[path = "../../../apps/cli/tests/support/durable_store.rs"]
mod durable_store;
#[path = "support/process.rs"]
mod process;
use daemon::supervisor_command;
use process::Daemon;

const FATTENING_TURNS: usize = 3;
const FATTEN_REPLY_CHARS: usize = 4 * 1024 * 1024;

const REVIEW_DELAY_MS: u64 = 6_000;

const SUMMARIZER_DELAY_MS: u64 = 6_000;

const COMPLETION_BOUND_MS: u64 = 2_000;

const REVIEW_DECLINE: &str = r#"{"shouldRefine": false, "rationale": "one-off tool output"}"#;

fn deferral_diagnostics(mock: &StallMock, trace_path: &Path) -> String {
  let requests = mock.requests.lock().expect("mock lock");
  let mut parts: Vec<String> = vec![format!(
    "review_requests={}",
    requests
      .iter()
      .filter(|body| is_review_request(body))
      .count()
  )];
  parts.push(format!(
    "plan_requests={}",
    requests
      .iter()
      .filter(|body| is_refine_plan_request(body))
      .count()
  ));
  parts.push(format!(
    "summarizer_requests={}",
    requests
      .iter()
      .filter(|body| is_summarizer_request(body))
      .count()
  ));
  parts.push(format!("turn_requests={}", mock.turn_request_count()));
  let phases: Vec<String> = read_trace(trace_path)
    .into_iter()
    .filter(|(phase, _)| phase.starts_with("autorefine.") || phase.starts_with("compact."))
    .map(|(phase, at)| format!("{phase}@{at}us"))
    .collect();
  parts.push(format!("trace=[{}]", phases.join(", ")));
  let stderr = std::fs::read_to_string(daemon_stderr_path(trace_path)).unwrap_or_default();
  let tail: Vec<&str> = stderr
    .lines()
    .rev()
    .take(12)
    .collect::<Vec<&str>>()
    .into_iter()
    .rev()
    .collect();
  parts.push(format!("daemon_stderr=[{}]", tail.join(" | ")));
  parts.join(" ")
}

const REVIEW_APPROVE: &str =
  r#"{"shouldRefine": true, "rationale": "the fattening markers recur"}"#;

const REFINE_PLAN: &str = r#"{"edits":[{"action":"create","kind":"memory","title":"Checkpoint","content":"The fixture uses fattening markers."}]}"#;

const CHECKPOINT_SUMMARY: &str = "the checkpoint summary";

struct StallMock {
  requests: Arc<Mutex<Vec<Value>>>,
  turn_requests: Arc<Mutex<Vec<Instant>>>,
  turn_bodies: Arc<Mutex<Vec<Value>>>,
  review_request_at: std::sync::mpsc::Receiver<Instant>,
  review_replied_at: Arc<Mutex<Option<Instant>>>,
  summarizer_delay_ms: Arc<AtomicU64>,
  review_delay_ms: Arc<AtomicU64>,
  approve_review: Arc<AtomicBool>,
  turn_delay_ms: Arc<AtomicU64>,
  port: u16,
}

impl StallMock {
  fn start() -> StallMock {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let turn_requests = Arc::new(Mutex::new(Vec::new()));
    let turn_bodies = Arc::new(Mutex::new(Vec::new()));
    let (review_request_for_thread, review_request_at) = std::sync::mpsc::channel();
    let review_replied_at = Arc::new(Mutex::new(None));
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock");
    let port = listener.local_addr().expect("mock addr").port();
    let requests_for_thread = Arc::clone(&requests);
    let turn_requests_for_thread = Arc::clone(&turn_requests);
    let turn_bodies_for_thread = Arc::clone(&turn_bodies);
    let review_replied_for_thread = Arc::clone(&review_replied_at);
    let summarizer_delay = Arc::new(AtomicU64::new(0));
    let review_delay = Arc::new(AtomicU64::new(REVIEW_DELAY_MS));
    let approve_review = Arc::new(AtomicBool::new(false));
    let turn_delay = Arc::new(AtomicU64::new(0));
    let summarizer_delay_thread = Arc::clone(&summarizer_delay);
    let review_delay_thread = Arc::clone(&review_delay);
    let approve_review_thread = Arc::clone(&approve_review);
    let turn_delay_thread = Arc::clone(&turn_delay);
    std::thread::spawn(move || {
      for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let requests = Arc::clone(&requests_for_thread);
        let turn_requests = Arc::clone(&turn_requests_for_thread);
        let turn_bodies = Arc::clone(&turn_bodies_for_thread);
        let review_request = review_request_for_thread.clone();
        let review_replied = Arc::clone(&review_replied_for_thread);
        let summarizer_delay = Arc::clone(&summarizer_delay_thread);
        let review_delay = Arc::clone(&review_delay_thread);
        let approve_review = Arc::clone(&approve_review_thread);
        let turn_delay = Arc::clone(&turn_delay_thread);
        std::thread::spawn(move || {
          let _ = serve(
            stream,
            &requests,
            &turn_requests,
            &turn_bodies,
            &review_request,
            &review_replied,
            &summarizer_delay,
            &review_delay,
            &approve_review,
            &turn_delay,
          );
        });
      }
    });
    StallMock {
      requests,
      turn_requests,
      turn_bodies,
      review_request_at,
      review_replied_at,
      summarizer_delay_ms: summarizer_delay,
      review_delay_ms: review_delay,
      approve_review,
      turn_delay_ms: turn_delay,
      port,
    }
  }

  fn url(&self) -> String {
    format!("http://127.0.0.1:{}/v1", self.port)
  }

  fn turn_request_count(&self) -> usize {
    self.turn_requests.lock().expect("turn lock").len()
  }

  fn wait_for_review(&self, trace_path: &Path) -> Instant {
    self
      .review_request_at
      .recv_timeout(Duration::from_millis(COMPLETION_BOUND_MS))
      .unwrap_or_else(|error| {
        panic!(
          "review: {error}: {}",
          deferral_diagnostics(self, trace_path)
        )
      })
  }
}

#[path = "support/completion.rs"]
mod completion;
use completion::{chunk, small_usage};

#[path = "support/threshold.rs"]
mod threshold;
use threshold::{crossing_usage, is_summarizer_request};

fn is_status_line_request(body: &Value) -> bool {
  body["messages"].as_array().is_some_and(|messages| {
    messages.iter().any(|message| {
      message["role"] == "system"
        && message["content"]
          .as_str()
          .is_some_and(|text| text.starts_with("You generate a status line"))
    })
  })
}

fn request_contains(body: &Value, needle: &str) -> bool {
  body["messages"].as_array().is_some_and(|messages| {
    messages.iter().any(|message| {
      let content = &message["content"];
      content.as_str().is_some_and(|text| text.contains(needle))
        || content.as_array().is_some_and(|blocks| {
          blocks.iter().any(|block| {
            block["text"]
              .as_str()
              .is_some_and(|text| text.contains(needle))
          })
        })
    })
  })
}

fn is_review_request(body: &Value) -> bool {
  request_contains(body, "automatic /refine review gate")
}

fn is_refine_plan_request(body: &Value) -> bool {
  request_contains(body, "<review>") && request_contains(body, "<local_memory>")
}

fn read_body(reader: &mut BufReader<TcpStream>) -> std::io::Result<Option<Value>> {
  let mut head = String::new();
  loop {
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
      return Ok(None);
    }
    head.push_str(&line);
    if line == "\r\n" {
      break;
    }
  }
  if !head.starts_with("POST ") {
    return Ok(None);
  }
  let mut content_length = 0usize;
  for line in head.lines() {
    let lower = line.to_ascii_lowercase();
    if let Some(value) = lower.strip_prefix("content-length:") {
      content_length = value.trim().parse().unwrap_or_default();
    }
  }
  let mut body_bytes = vec![0u8; content_length];
  if content_length > 0 {
    reader.read_exact(&mut body_bytes)?;
  }
  serde_json::from_slice(&body_bytes)
    .map(Some)
    .map_err(|_| std::io::Error::other("bad body"))
}

fn write_sse(stream: &mut TcpStream, reply: &str, usage: &Value) -> std::io::Result<()> {
  let mut payload = String::new();
  for data in [
    chunk(
      &json!({"role": "assistant", "content": reply}),
      None,
      &small_usage(),
    ),
    chunk(&json!({}), Some("stop"), usage),
    json!({
        "id": "chatcmpl-test",
        "object": "chat.completion.chunk",
        "created": 1_750_000_000,
        "model": "mock-1",
        "choices": [],
        "usage": usage,
    })
    .to_string(),
  ] {
    let _ = write!(payload, "data: {data}\n\n");
  }
  payload.push_str("data: [DONE]\n\n");
  stream.write_all(
    format!(
      "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{payload}"
    )
    .as_bytes(),
  )
}

fn fattening_reply(turn: usize) -> String {
  let mut reply = String::with_capacity(FATTEN_REPLY_CHARS + 1024);
  let payload = " payload".repeat(120);
  for row in 0.. {
    writeln!(reply, "fatten-{turn}-{row}:{payload}").expect("write to String");
    if reply.len() >= FATTEN_REPLY_CHARS {
      break;
    }
  }
  reply
}

#[allow(clippy::too_many_arguments)]
fn serve(
  mut stream: TcpStream,
  requests: &Arc<Mutex<Vec<Value>>>,
  turn_requests: &Arc<Mutex<Vec<Instant>>>,
  turn_bodies: &Arc<Mutex<Vec<Value>>>,
  review_request_at: &std::sync::mpsc::Sender<Instant>,
  review_replied_at: &Arc<Mutex<Option<Instant>>>,
  summarizer_delay_ms: &Arc<AtomicU64>,
  review_delay_ms: &Arc<AtomicU64>,
  approve_review: &Arc<AtomicBool>,
  turn_delay_ms: &Arc<AtomicU64>,
) -> std::io::Result<()> {
  let mut reader = BufReader::new(stream.try_clone()?);
  let Some(body) = read_body(&mut reader)? else {
    return stream
      .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
  };
  requests.lock().expect("mock lock").push(body.clone());
  if is_review_request(&body) {
    let _ = review_request_at.send(Instant::now());
    let delay = review_delay_ms.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(delay));
    *review_replied_at.lock().expect("review lock") = Some(Instant::now());
    let reply = if approve_review.load(Ordering::SeqCst) {
      REVIEW_APPROVE
    } else {
      REVIEW_DECLINE
    };
    return write_sse(&mut stream, reply, &small_usage());
  }
  if is_refine_plan_request(&body) {
    return write_sse(&mut stream, REFINE_PLAN, &small_usage());
  }
  if is_summarizer_request(&body) {
    let delay = summarizer_delay_ms.load(Ordering::SeqCst);
    if delay > 0 {
      std::thread::sleep(Duration::from_millis(delay));
    }
    return write_sse(&mut stream, CHECKPOINT_SUMMARY, &small_usage());
  }
  if is_status_line_request(&body) {
    return write_sse(&mut stream, "idle", &small_usage());
  }
  let index = {
    let mut turns = turn_requests.lock().expect("turn lock");
    turns.push(Instant::now());
    turn_bodies.lock().expect("turn lock").push(body);
    turns.len() - 1
  };
  let crossing_index = FATTENING_TURNS + 1;
  let (reply, usage) = match index {
    0 => ("seed reply".to_string(), small_usage()),
    index if (1..=FATTENING_TURNS).contains(&index) => (fattening_reply(index - 1), small_usage()),
    index if index == crossing_index => ("crossing reply".to_string(), crossing_usage()),
    _ => ("post-review reply".to_string(), small_usage()),
  };
  let turn_delay = turn_delay_ms.load(Ordering::SeqCst);
  if turn_delay > 0 {
    std::thread::sleep(Duration::from_millis(turn_delay));
  }
  write_sse(&mut stream, &reply, &usage)
}

fn daemon_stderr_path(trace_path: &Path) -> std::path::PathBuf {
  trace_path.with_file_name("daemon-stderr.log")
}

fn spawn_supervisor(socket: &Path, agent_dir: &Path, trace_path: &Path) -> Daemon {
  std::fs::create_dir_all(agent_dir).expect("agent dir");
  let stderr_path = daemon_stderr_path(trace_path);
  let stderr_file = std::fs::File::create(&stderr_path).expect("daemon stderr file");
  Daemon::spawn_bound(
    supervisor_command(socket, agent_dir)
      .stderr(Stdio::from(stderr_file))
      .env_remove("EUKHE_CODING_AGENT_DIR")
      .env("EUKHE_COMPACTION_TRACE", trace_path)
      .env(
        eukhe_daemon::worker::WORKER_SUPERVISOR_LOST_EXIT_MS_ENV,
        "15000",
      ),
    socket,
    Duration::from_secs(10),
  )
}

struct TimedClient {
  reader: BufReader<std::os::unix::net::UnixStream>,
  writer: std::os::unix::net::UnixStream,
  events: Vec<(Value, Instant)>,
}

impl TimedClient {
  fn connect(socket: &Path) -> TimedClient {
    let stream = eukhe_platform::transport::connect_std(socket).expect("connect");
    let writer = stream.try_clone().expect("clone");
    let mut client = TimedClient {
      reader: BufReader::new(stream),
      writer,
      events: Vec::new(),
    };
    let hello = client.read_line();
    assert_eq!(hello["type"], "daemon_hello");
    client
  }

  fn send_command(&mut self, id: &str, command: &Value) {
    let envelope = json!({
        "type": "command",
        "id": id,
        "protocol": { "name": "eukhe.daemon", "version": 7 },
        "command": command,
    });
    let mut line = serde_json::to_string(&envelope).expect("serialize");
    line.push('\n');
    self.writer.write_all(line.as_bytes()).expect("send");
    self.writer.flush().expect("flush");
  }

  fn read_line(&mut self) -> Value {
    self.read_line_until(Instant::now() + Duration::from_secs(120))
  }

  fn read_line_until(&mut self, deadline: Instant) -> Value {
    let mut line = String::new();
    self
      .reader
      .get_mut()
      .set_read_timeout(Some(Duration::from_millis(100)))
      .expect("timeout");
    loop {
      match self.reader.read_line(&mut line) {
        Ok(0) => panic!("supervisor closed the connection"),
        Ok(_) if line.trim().is_empty() => line.clear(),
        Ok(_) => return serde_json::from_str(line.trim()).expect("parse line"),
        Err(error) => {
          assert!(
            Instant::now() < deadline,
            "timed out waiting for supervisor line: {error}"
          );
        }
      }
    }
  }

  fn read_response(&mut self, id: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
      assert!(Instant::now() < deadline, "no response for id {id}");
      let line = self.read_line_until(deadline);
      if line.get("id").and_then(Value::as_str) == Some(id) {
        return line;
      }
      if line.get("type").and_then(Value::as_str) == Some("session_event") {
        self.events.push((line["event"].clone(), Instant::now()));
      }
    }
  }

  fn drain_events(&mut self, quiet_ms: u64) {
    let deadline = Instant::now() + Duration::from_millis(quiet_ms);
    self
      .reader
      .get_mut()
      .set_read_timeout(Some(Duration::from_millis(50)))
      .expect("timeout");
    let mut line = String::new();
    loop {
      match self.reader.read_line(&mut line) {
        Ok(0) => return,
        Ok(_) if line.trim().is_empty() => line.clear(),
        Ok(_) => {
          if let Ok(event) = serde_json::from_str::<Value>(line.trim()) {
            if event.get("type").and_then(Value::as_str) == Some("session_event") {
              self.events.push((event["event"].clone(), Instant::now()));
            }
          }
          line.clear();
        }
        Err(_) => {}
      }
      if Instant::now() >= deadline {
        return;
      }
    }
  }
}

fn read_trace(path: &Path) -> Vec<(String, u128)> {
  let content = std::fs::read_to_string(path).unwrap_or_default();
  content
    .lines()
    .filter_map(|line| {
      let rest = line.strip_prefix("compaction-trace: ")?;
      let value: Value = serde_json::from_str(rest).ok()?;
      let phase = value.get("phase")?.as_str()?.to_string();
      let elapsed = u128::from(value.get("elapsedMicros")?.as_u64()?);
      Some((phase, elapsed))
    })
    .collect()
}

fn has_durable_compaction(session_dir: &Path) -> bool {
  let dirs = durable_store::session_dirs(session_dir);
  assert_eq!(dirs.len(), 1, "one session storage: {dirs:?}");
  let stored = durable_store::read_transcript(&dirs[0]);
  let mut previous = None;
  let mut ids = std::collections::HashSet::new();
  for entry in &stored.entries {
    let id = entry["id"].as_u64().expect("entry id");
    assert!(previous.is_none_or(|last| last < id), "entry order at {id}");
    ids.insert(id);
    if let Some(head) = entry["head"].as_u64() {
      assert!(
        ids.contains(&head),
        "entry {id} references missing head {head}"
      );
    }
    previous = Some(id);
  }
  let compactions = stored.of_kind("pi.compaction");
  for entry in &compactions {
    assert_eq!(entry["data"]["summary"]["summary"], CHECKPOINT_SUMMARY);
    assert!(entry["head"].as_u64().is_some());
  }
  !compactions.is_empty()
}

fn write_fixture(agent_dir: &Path, session_dir: &Path, mock_url: &str) {
  std::fs::create_dir_all(session_dir).expect("session dir");
  std::fs::write(
    agent_dir.join("models.json"),
    json!({
        "providers": {
            "local-inference": {
                "api": "openai-completions",
                "baseUrl": mock_url,
                "apiKey": "sk-battery",
                "models": [
                    {
                        "id": "mock-1",
                        "name": "Mock 1",
                        "api": "openai-completions",
                        "contextWindow": 128_000,
                        "maxTokens": 4096,
                    }
                ]
            }
        }
    })
    .to_string(),
  )
  .expect("write models.json");
  std::fs::write(
    agent_dir.join("settings.json"),
    json!({
      "memory": {"chat": false},
      "titles": {"generate": false},
      "compaction": {"enabled": true, "reserveTokens": 500, "keepRecentTokens": 10}
    })
    .to_string(),
  )
  .expect("write settings.json");
}

fn create_and_attach(client: &mut TimedClient, session_dir: &Path) -> String {
  client.send_command(
    "c1",
    &json!({
        "type": "create",
        "config": {
            "cwd": session_dir.to_string_lossy(),
            "sessionDir": session_dir.to_string_lossy(),
            "provider": "local-inference",
            "model": "mock-1",
        },
    }),
  );
  let created = client.read_response("c1");
  assert_eq!(created["success"], true, "create failed: {created}");
  let session_id = created["data"]["id"]
    .as_str()
    .or_else(|| created["data"]["sessionId"].as_str())
    .or_else(|| created["data"]["activeSessionId"].as_str())
    .expect("session id")
    .to_string();
  client.send_command(
    "a1",
    &json!({ "type": "attach", "activeSessionId": session_id }),
  );
  let attached = client.read_response("a1");
  assert_eq!(attached["success"], true, "attach failed: {attached}");
  session_id
}

fn prompt_and_wait(client: &mut TimedClient, id: &str, session_id: &str, message: &str) -> Value {
  client.send_command(
    id,
    &json!({"type": "prompt_and_wait", "activeSessionId": session_id, "message": message}),
  );
  let response = client.read_response(id);
  assert_eq!(response["success"], true, "prompt {id} failed: {response}");
  response
}

fn seed_mega_session(client: &mut TimedClient, session_id: &str, mock: &StallMock) {
  prompt_and_wait(client, "p0", session_id, "seed turn");
  for turn in 0..FATTENING_TURNS {
    prompt_and_wait(
      client,
      &format!("f{turn}"),
      session_id,
      &format!("fattening turn {turn}"),
    );
  }
  prompt_and_wait(client, "cross", session_id, "crossing turn");
  assert_eq!(
    mock.turn_request_count(),
    FATTENING_TURNS + 2,
    "the seeding and threshold-crossing turns"
  );
}

#[test]
#[ignore = "seeds ~12MB; asserts the compaction completion contract"]
fn mocked_slow_review_never_holds_the_settled_compaction() {
  let dir = tempfile::tempdir().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  let mock = StallMock::start();
  write_fixture(&agent_dir, &session_dir, &mock.url());
  let trace_path = dir.path().join("compaction-trace.jsonl");
  let socket = dir.path().join("daemon.sock");
  let _supervisor = spawn_supervisor(&socket, &agent_dir, &trace_path);
  let mut client = TimedClient::connect(&socket);
  let session_id = create_and_attach(&mut client, &session_dir);
  seed_mega_session(&mut client, &session_id, &mock);

  let settle_started = Instant::now();
  prompt_and_wait(&mut client, "px", &session_id, "compacting turn");
  let settle_at = Instant::now();
  let settle_duration = settle_at.duration_since(settle_started);

  assert!(
    mock
      .review_replied_at
      .lock()
      .expect("review lock")
      .is_none(),
    "the settle waited out the mocked-slow review"
  );
  assert!(
    settle_duration < Duration::from_millis(REVIEW_DELAY_MS),
    "the settle took {settle_duration:?} — it must not wait for the review"
  );

  let review_started = mock.wait_for_review(&trace_path);
  prompt_and_wait(
    &mut client,
    "pn",
    &session_id,
    "next turn while the review runs",
  );
  let last_turn_request = mock
    .turn_bodies
    .lock()
    .expect("turn lock")
    .last()
    .cloned()
    .unwrap_or(Value::Null);
  let request_text = serde_json::to_string(&last_turn_request).unwrap_or_default();
  assert!(
    request_text.contains(CHECKPOINT_SUMMARY),
    "the compacted context did not carry the summary: {}",
    request_text.chars().take(2_000).collect::<String>()
  );
  for dropped in 0..FATTENING_TURNS.saturating_sub(1) {
    assert!(
      !request_text.contains(&format!("fatten-{dropped}-")),
      "the compacted-away fattening reply {dropped} still rode the turn request"
    );
  }

  let deadline = Instant::now() + Duration::from_secs(20);
  while Instant::now() < deadline {
    if mock
      .review_replied_at
      .lock()
      .expect("review lock")
      .is_some()
    {
      break;
    }
    std::thread::sleep(Duration::from_millis(100));
  }
  let review_replied_at = mock
    .review_replied_at
    .lock()
    .expect("review lock")
    .expect("the mocked-slow review reply never landed");
  assert!(
    settle_at < review_replied_at,
    "the settle resolved before the review's reply ({settle_at:?} < {review_replied_at:?})"
  );

  let delta = client
    .events
    .iter()
    .rfind(|(event, _)| event["type"] == "compaction_summary_delta")
    .expect("the last summary delta before persistence");
  let end = client
    .events
    .iter()
    .find(|(event, _)| event["type"] == "compaction_end" && event["reason"] == "threshold")
    .expect("the threshold completion broadcast");
  assert_eq!(end.0["result"]["summary"], CHECKPOINT_SUMMARY);
  let completion = end
    .1
    .checked_duration_since(delta.1)
    .expect("delta before end");
  assert!(
    completion < Duration::from_millis(COMPLETION_BOUND_MS),
    "the completion event took {completion:?} from the final delta (bound {COMPLETION_BOUND_MS}ms)"
  );
  assert!(
    review_started > end.1,
    "the review began before the completion event"
  );

  client.drain_events(500);
  assert!(
    !client.events.iter().any(|(event, _)| {
      event["type"] == "message_end" && event["message"]["customType"] == "refinement_outcome"
    }),
    "a declined review surfaced rows"
  );
  assert!(
    has_durable_compaction(&session_dir),
    "the compaction entry persisted"
  );
}

#[test]
#[ignore = "seeds ~12MB; asserts the interrupted-compaction contract"]
fn interrupted_threshold_compaction_settles_consistent() {
  let dir = tempfile::tempdir().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  let mock = StallMock::start();
  write_fixture(&agent_dir, &session_dir, &mock.url());
  mock
    .summarizer_delay_ms
    .store(SUMMARIZER_DELAY_MS, Ordering::SeqCst);
  let trace_path = dir.path().join("compaction-trace.jsonl");
  let socket = dir.path().join("daemon.sock");
  let _supervisor = spawn_supervisor(&socket, &agent_dir, &trace_path);
  let mut client = TimedClient::connect(&socket);
  let session_id = create_and_attach(&mut client, &session_dir);
  seed_mega_session(&mut client, &session_id, &mock);

  client.send_command(
    "px",
    &json!({"type": "prompt_and_wait", "activeSessionId": session_id, "message": "compacting turn"}),
  );

  let deadline = Instant::now() + Duration::from_secs(30);
  loop {
    if client
      .events
      .iter()
      .any(|(event, _)| event["type"] == "compaction_start")
    {
      break;
    }
    assert!(
      Instant::now() < deadline,
      "the threshold compaction_start never broadcast"
    );
    let line = client.read_line_until(deadline);
    if line.get("type").and_then(Value::as_str) == Some("session_event") {
      client.events.push((line["event"].clone(), Instant::now()));
    }
  }
  let mut second = TimedClient::connect(&socket);
  second.send_command(
    "a2",
    &json!({ "type": "attach", "activeSessionId": session_id }),
  );
  let attached = second.read_response("a2");
  assert_eq!(attached["success"], true, "second attach: {attached}");
  second.send_command(
    "ab1",
    &json!({ "type": "abort_compaction", "activeSessionId": session_id }),
  );
  let aborted = second.read_response("ab1");
  assert_eq!(aborted["success"], true, "abort failed: {aborted}");
  let abort_ack = Instant::now();

  let crossed = client.read_response("px");
  let settled_at = Instant::now();
  assert_eq!(
    (&crossed["success"], &crossed["error"]),
    (&json!(false), &json!("Compaction was aborted")),
    "the interrupted prompt fails: {crossed}"
  );
  assert!(
    settled_at - abort_ack < Duration::from_millis(SUMMARIZER_DELAY_MS),
    "the interrupted compaction took {:?} to settle after the abort ack",
    settled_at - abort_ack
  );
  client.drain_events(500);

  assert!(
    client.events.iter().any(|(event, _)| {
      event["type"] == "compaction_end"
        && event["reason"] == "threshold"
        && event["aborted"] == json!(true)
    }),
    "the aborted compaction_end never broadcast; events: {:?}",
    client
      .events
      .iter()
      .map(|(event, _)| event["type"].clone())
      .collect::<Vec<_>>()
  );
  assert!(
    client.events.iter().any(|(event, _)| {
      event["type"] == "message_start"
        && event["message"]["customType"] == "compaction_outcome"
        && event["message"]["details"]["outcome"] == "cancelled"
    }),
    "the cancelled outcome row never broadcast"
  );

  assert!(
    !has_durable_compaction(&session_dir),
    "an aborted compaction committed an entry"
  );

  mock.summarizer_delay_ms.store(0, Ordering::SeqCst);
  prompt_and_wait(
    &mut client,
    "pn",
    &session_id,
    "next turn after the interrupt",
  );
  let last_turn_request = mock
    .turn_bodies
    .lock()
    .expect("turn lock")
    .last()
    .cloned()
    .unwrap_or(Value::Null);
  let request_text = serde_json::to_string(&last_turn_request).unwrap_or_default();
  let un_compacted =
    (0..FATTENING_TURNS).all(|kept| request_text.contains(&format!("fatten-{kept}-")));
  let legitimately_compacted = request_text.contains(CHECKPOINT_SUMMARY);
  assert!(
    un_compacted || legitimately_compacted,
    "the post-interrupt context neither kept the seeded bulk nor carried a \
         legitimate compaction summary: {}",
    request_text.chars().take(2_000).collect::<String>()
  );
}

#[test]
#[ignore = "seeds ~12MB; asserts the deferred-refinement contract"]
fn approving_review_while_a_turn_streams_defers_its_refinement() {
  let dir = tempfile::tempdir().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  let mock = StallMock::start();
  write_fixture(&agent_dir, &session_dir, &mock.url());
  let trace_path = dir.path().join("compaction-trace.jsonl");
  let socket = dir.path().join("daemon.sock");
  let _supervisor = spawn_supervisor(&socket, &agent_dir, &trace_path);
  let mut client = TimedClient::connect(&socket);
  let session_id = create_and_attach(&mut client, &session_dir);
  seed_mega_session(&mut client, &session_id, &mock);

  mock.review_delay_ms.store(3_000, Ordering::SeqCst);
  mock.approve_review.store(true, Ordering::SeqCst);
  prompt_and_wait(&mut client, "px", &session_id, "compacting turn");
  mock.wait_for_review(&trace_path);
  mock.turn_delay_ms.store(7_000, Ordering::SeqCst);

  client.send_command(
    "pn",
    &json!({
        "type": "prompt_and_wait",
        "activeSessionId": session_id,
        "message": "next turn over the in-flight review",
    }),
  );

  let deadline = Instant::now() + Duration::from_secs(20);
  while Instant::now() < deadline
    && mock
      .review_replied_at
      .lock()
      .expect("review lock")
      .is_none()
  {
    std::thread::sleep(Duration::from_millis(100));
  }
  let approved_at = mock
    .review_replied_at
    .lock()
    .expect("review lock")
    .expect("the approval never landed");
  let turns = mock.turn_requests.lock().expect("turn lock");
  assert_eq!(turns.len(), FATTENING_TURNS + 4);
  assert!(turns.last().expect("next turn") < &approved_at);
  drop(turns);

  client.drain_events(300);
  assert!(
    !client.events.iter().any(|(event, _)| {
      event["type"] == "message_end" && event["message"]["customType"] == "refinement_outcome"
    }),
    "the deferred refinement surfaced rows while the turn streamed"
  );

  let settled = client.read_response("pn");
  assert_eq!(
    settled["success"], true,
    "the streaming turn failed: {settled}"
  );
  let turn_settled_at = Instant::now();

  let mut outcome_at = None;
  let deadline = Instant::now() + Duration::from_secs(20);
  while Instant::now() < deadline {
    client.drain_events(300);
    outcome_at = client
      .events
      .iter()
      .find(|(event, _)| {
        event["type"] == "message_end" && event["message"]["customType"] == "refinement_outcome"
      })
      .map(|(_, at)| *at);
    if outcome_at.is_some() {
      break;
    }
  }
  let outcome_at = outcome_at.unwrap_or_else(|| {
    panic!(
      "the retained review never ran its refinement: {}",
      deferral_diagnostics(&mock, &trace_path)
    )
  });
  assert!(
    outcome_at >= turn_settled_at,
    "the refinement ran before the streaming turn settled ({outcome_at:?} < {turn_settled_at:?})"
  );

  let requests = mock.requests.lock().expect("mock lock");
  let review_count = requests
    .iter()
    .filter(|body| is_review_request(body))
    .count();
  assert_eq!(
    review_count, 1,
    "the retained review re-ran a review model call"
  );
  let plan_count = requests
    .iter()
    .filter(|body| is_refine_plan_request(body))
    .count();
  assert_eq!(
    plan_count, 1,
    "the retained review never ran its refinement plan call"
  );

  assert!(
    has_durable_compaction(&session_dir),
    "the compaction entry persisted"
  );
}
