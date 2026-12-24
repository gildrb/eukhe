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
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

#[path = "support/daemon.rs"]
mod daemon;
#[path = "support/process.rs"]
mod process;
use daemon::supervisor_command;
use process::Daemon;

// The durable session storage reader the CLI e2e suites share.
#[path = "../../eukhe-cli/tests/support/durable_store.rs"]
mod durable_store;

/// The text of a stored custom row's content (a string or text blocks).
fn row_text(content: &Value) -> String {
  match content {
    Value::String(text) => text.clone(),
    Value::Array(blocks) => blocks
      .iter()
      .filter_map(|block| block["text"].as_str())
      .collect(),
    _ => String::new(),
  }
}

/// The session's durable main transcript (the only storage in the dir).
fn transcript(session_dir: &Path) -> durable_store::Transcript {
  let dirs = durable_store::session_dirs(session_dir);
  assert_eq!(dirs.len(), 1, "one session storage: {dirs:?}");
  durable_store::read_transcript(&dirs[0])
}

/// An OpenAI-compatible SSE mock whose summarizer response can be held in
/// flight (`hold_summarizer`): while set, any request carrying the
/// summarization prompt sleeps before its response, so the client-side
/// abort lands mid-compaction (the dropped request kills the connection;
/// the mock thread exits on its failed write). The per-request usage list
/// makes the second turn's usage cross the compaction threshold (127910
/// tokens against a 500-token headroom).
struct CompactionMock {
  requests: Arc<Mutex<Vec<Value>>>,
  hold_summarizer: Arc<AtomicBool>,
  port: u16,
}

impl CompactionMock {
  fn start() -> CompactionMock {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let hold_summarizer = Arc::new(AtomicBool::new(false));
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock");
    let port = listener.local_addr().expect("mock addr").port();
    let requests_for_thread = Arc::clone(&requests);
    let hold_for_thread = Arc::clone(&hold_summarizer);
    std::thread::spawn(move || {
      for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let requests = Arc::clone(&requests_for_thread);
        let hold = Arc::clone(&hold_for_thread);
        std::thread::spawn(move || {
          let _ = serve(stream, &requests, &hold);
        });
      }
    });
    CompactionMock {
      requests,
      hold_summarizer,
      port,
    }
  }

  fn url(&self) -> String {
    format!("http://127.0.0.1:{}/v1", self.port)
  }

  fn request_count(&self) -> usize {
    self.requests.lock().expect("mock lock").len()
  }
}

#[path = "support/completion.rs"]
mod completion;
use completion::{chunk, small_usage};
#[path = "support/threshold.rs"]
mod threshold;
use threshold::{crossing_usage, is_summarizer_request};

fn serve(
  mut stream: TcpStream,
  requests: &Arc<Mutex<Vec<Value>>>,
  hold_summarizer: &Arc<AtomicBool>,
) -> std::io::Result<()> {
  let mut reader = BufReader::new(stream.try_clone()?);
  let mut head = String::new();
  loop {
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
      return Ok(());
    }
    head.push_str(&line);
    if line == "\r\n" {
      break;
    }
  }
  if !head.starts_with("POST ") {
    return stream
      .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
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
  let body: Value = serde_json::from_slice(&body_bytes).unwrap_or(Value::Null);
  let index = requests.lock().expect("mock lock").len();
  requests.lock().expect("mock lock").push(body.clone());
  if is_summarizer_request(&body) && hold_summarizer.load(Ordering::SeqCst) {
    std::thread::sleep(Duration::from_secs(30));
  }
  let usage = if index == 1 {
    crossing_usage()
  } else {
    small_usage()
  };
  let mut payload = String::new();
  for data in [
    chunk(
      &json!({"role": "assistant", "content": "parity reply"}),
      None,
      &small_usage(),
    ),
    chunk(&json!({}), Some("stop"), &usage),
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
    write!(payload, "data: {data}\n\n").expect("write to String");
  }
  payload.push_str("data: [DONE]\n\n");
  stream.write_all(
    format!(
      "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{payload}"
    )
    .as_bytes(),
  )
}

fn spawn_supervisor(socket: &Path, agent_dir: &Path) -> Daemon {
  std::fs::create_dir_all(agent_dir).expect("agent dir");
  Daemon::spawn_bound(
    supervisor_command(socket, agent_dir)
      .env_remove("EUKHE_CODING_AGENT_DIR")
      .env(
        eukhe_daemon::worker::WORKER_SUPERVISOR_LOST_EXIT_MS_ENV,
        "15000",
      )
      .env("EUKHE_DAEMON_WORKER_CONNECT_TIMEOUT_MS", "90000"),
    socket,
    Duration::from_mins(1),
  )
}

#[path = "support/event_client.rs"]
mod event_client;
type Client = event_client::Client<90, 180>;

/// Abort the in-flight threshold compaction over the daemon wire: the
/// durable `cancelled` outcome row, its broadcast pair before the aborted
/// `compaction_end` event, no committed compaction entry, and the session
/// keeps working.
#[test]
fn abort_compaction_mid_threshold_run_records_the_cancelled_outcome() {
  let dir = tempfile::tempdir().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  let mock = CompactionMock::start();
  std::fs::write(
    agent_dir.join("models.json"),
    json!({
        "providers": {
            "local-inference": {
                "api": "openai-completions",
                "baseUrl": mock.url(),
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
    json!({ "compaction": {"enabled": true, "reserveTokens": 500, "keepRecentTokens": 10} })
      .to_string(),
  )
  .expect("write settings.json");
  let socket = dir.path().join("daemon.sock");
  let _supervisor = spawn_supervisor(&socket, &agent_dir);
  let mut client = Client::connect(&socket);

  client.wire.send_command(
    "c1",
    &json!({
        "type": "create",
        "config": {
            "cwd": dir.path().to_string_lossy(),
            "sessionDir": session_dir.to_string_lossy(),
            "provider": "local-inference",
            "model": "mock-1",
            // A chat-memory root starts every turn fresh and never
            // threshold-compacts; a depth-1 session keeps its context.
            "rlmDepth": 1,
        },
    }),
  );
  let created = client.request("c1");
  assert_eq!(created["success"], true, "create failed: {created}");
  let session_id = created["data"]["id"]
    .as_str()
    .or_else(|| created["data"]["sessionId"].as_str())
    .or_else(|| created["data"]["activeSessionId"].as_str())
    .expect("session id")
    .to_string();

  client.wire.send_command(
    "a1",
    &json!({ "type": "attach", "activeSessionId": session_id }),
  );
  let attached = client.request("a1");
  assert_eq!(attached["success"], true, "attach failed: {attached}");

  // Seed turn (small usage): the compaction threshold stays silent.
  client.wire.send_command(
    "p1",
    &json!({"type": "prompt_and_wait", "activeSessionId": session_id, "message": "seed turn"}),
  );
  let seeded = client.request("p1");
  assert_eq!(seeded["success"], true, "seed prompt failed: {seeded}");

  // The crossing turn reports 127910 tokens (over the 500-token
  // headroom).
  client.wire.send_command(
    "p2",
    &json!({"type": "prompt_and_wait", "activeSessionId": session_id, "message": "crossing turn"}),
  );
  let crossed = client.request("p2");
  assert_eq!(
    crossed["success"], true,
    "crossing prompt failed: {crossed}"
  );

  mock.hold_summarizer.store(true, Ordering::SeqCst);
  client.wire.send_command(
        "p3",
        &json!({"type": "prompt_and_wait", "activeSessionId": session_id, "message": "compacting turn"}),
    );
  let summarizer_index = 2; // turn 1, turn 2, then turn 3's compaction summarizer
  let deadline = Instant::now() + Duration::from_mins(1);
  while Instant::now() < deadline && mock.request_count() <= summarizer_index {
    std::thread::sleep(Duration::from_millis(50));
  }
  assert!(
    mock.request_count() > summarizer_index,
    "the compaction summarizer request never arrived"
  );
  assert!(is_summarizer_request(
    &mock.requests.lock().expect("mock lock")[summarizer_index]
  ));

  let mut second = Client::connect(&socket);
  second.wire.send_command(
    "a2",
    &json!({ "type": "attach", "activeSessionId": session_id }),
  );
  let attached2 = second.request("a2");
  assert_eq!(attached2["success"], true, "second attach: {attached2}");
  second.wire.send_command(
    "ab1",
    &json!({ "type": "abort_compaction", "activeSessionId": session_id }),
  );
  let aborted = second.request("ab1");
  assert_eq!(aborted["success"], true, "abort failed: {aborted}");
  assert_eq!(aborted["command"], "abort_compaction");

  let compacting = client.request("p3");
  assert_eq!(
    (&compacting["success"], &compacting["error"]),
    (&json!(false), &json!("Compaction was aborted")),
    "the compacting prompt fails: {compacting}"
  );
  assert!(
    mock.requests.lock().expect("mock lock")[summarizer_index..]
      .iter()
      .all(is_summarizer_request),
    "the aborted compaction's run sent no turn request"
  );
  client.wait_for_event(
    Duration::from_mins(1),
    "the aborted threshold compaction_end",
    |event| {
      event["type"] == "compaction_end"
        && event["reason"] == "threshold"
        && event["aborted"] == true
    },
  );

  // The start event went out before the summarizer ran (the loader).
  assert!(
    client
      .events
      .iter()
      .any(|event| { event["type"] == "compaction_start" && event["reason"] == "threshold" }),
    "the threshold compaction_start broadcast"
  );

  // The durable cancelled row's broadcast pair, then the aborted
  // `compaction_end` (TS `_endCompactionUnsuccessfully` order).
  let row_start = client
    .events
    .iter()
    .position(|event| {
      event["type"] == "message_start"
        && event["message"]["customType"] == "compaction_outcome"
        && event["message"]["details"]["outcome"] == "cancelled"
    })
    .unwrap_or_else(|| {
      panic!(
        "the cancelled row's message_start broadcast; events: {:#?}",
        client.events
      )
    });
  let row_end = client
    .events
    .iter()
    .position(|event| {
      event["type"] == "message_end"
        && event["message"]["customType"] == "compaction_outcome"
        && event["message"]["details"]["outcome"] == "cancelled"
    })
    .expect("the cancelled row's message_end broadcast");
  assert!(row_end > row_start, "the row's pair stays in order");
  let row = client.events[row_start]["message"].clone();
  assert_eq!(row["role"], "custom");
  assert_eq!(row["content"], "Compaction cancelled");
  assert_eq!(
    row["details"],
    json!({"reason": "threshold", "outcome": "cancelled"})
  );
  assert_eq!(row["display"], true);
  let compaction_end_index = client
    .events
    .iter()
    .position(|event| {
      event["type"] == "compaction_end"
        && event["reason"] == "threshold"
        && event["aborted"] == true
    })
    .expect("the aborted compaction_end broadcast");
  assert!(
    compaction_end_index > row_end,
    "the end event follows the disclosure pair: {:#?}",
    client
      .events
      .iter()
      .map(|event| format!(
        "{} {} {}",
        event["type"], event["message"]["customType"], event["aborted"]
      ))
      .collect::<Vec<_>>()
  );
  let end_event = client.events[compaction_end_index].clone();
  // Aborts carry no error message or severity (TS: the row owns the
  // disclosure; the event carries `aborted: true`).
  assert!(end_event.get("errorMessage").is_none(), "{end_event}");
  assert!(end_event.get("errorSeverity").is_none(), "{end_event}");
  assert_eq!(end_event["willRetry"], false);

  // The durable session carries exactly the cancelled row and no
  // compaction entry (an aborted run never commits).
  let stored = transcript(&session_dir);
  assert!(
    stored.of_kind("pi.compaction").is_empty(),
    "the aborted compaction never commits an entry"
  );
  let durable_rows = stored.custom_rows("compaction_outcome");
  assert_eq!(durable_rows.len(), 1, "exactly one durable outcome row");
  let durable = durable_rows[0];
  assert_eq!(row_text(&durable["content"]), "Compaction cancelled");
  assert_eq!(
    durable["details"],
    json!({"reason": "threshold", "outcome": "cancelled"})
  );

  // The next turn runs (its own blocking compaction now completes), and
  // the disclosure row never reaches the provider request.
  mock.hold_summarizer.store(false, Ordering::SeqCst);
  let before_next = mock.request_count();
  client.wire.send_command(
    "p4",
    &json!({"type": "prompt_and_wait", "activeSessionId": session_id, "message": "next turn"}),
  );
  let next = client.request("p4");
  assert_eq!(next["success"], true, "next prompt failed: {next}");
  client.drain_for(Duration::from_millis(500));
  let requests = mock.requests.lock().expect("mock lock").clone();
  let next_turn_request = requests[before_next..]
    .iter()
    .find(|body| !is_summarizer_request(body))
    .expect("the next turn reached the provider")
    .clone();
  let serialized = serde_json::to_string(&next_turn_request).expect("serialize request");
  assert!(
    !serialized.contains("compaction_outcome") && !serialized.contains("Compaction cancelled"),
    "the disclosure never reaches the provider request"
  );
}

/// Find the resident worker's pid from the persisted descriptors (the
/// supervisor's own durable state under `daemon-workers/<socket hash>/`).
fn worker_pid(agent_dir: &Path) -> u32 {
  let workers_dir = agent_dir.join("daemon-workers");
  let deadline = Instant::now() + Duration::from_mins(1);
  while Instant::now() < deadline {
    for hash_dir in std::fs::read_dir(&workers_dir)
      .into_iter()
      .flatten()
      .flatten()
    {
      for file in std::fs::read_dir(hash_dir.path())
        .into_iter()
        .flatten()
        .flatten()
      {
        let path = file.path();
        if path.extension().is_none_or(|extension| extension != "json") {
          continue;
        }
        let Ok(content) = std::fs::read_to_string(&path) else {
          continue;
        };
        let Ok(descriptor) = serde_json::from_str::<Value>(&content) else {
          continue;
        };
        if let Some(pid) = descriptor.get("pid").and_then(Value::as_u64) {
          if pid > 0 {
            return pid as u32;
          }
        }
      }
    }
    std::thread::sleep(Duration::from_millis(50));
  }
  panic!(
    "no worker descriptor with a pid under {}",
    workers_dir.display()
  );
}

/// The supervisor's terminal-compaction journal for this socket, if written.
fn supervision_journal(agent_dir: &Path) -> Option<PathBuf> {
  let workers_dir = agent_dir.join("daemon-workers");
  for hash_dir in std::fs::read_dir(&workers_dir)
    .into_iter()
    .flatten()
    .flatten()
  {
    let path = hash_dir.path().join("compaction-supervision.jsonl");
    if path.exists() {
      return Some(path);
    }
  }
  None
}

fn signal(pid: u32, signal: &str) {
  let status = Command::new("kill")
    .arg(signal)
    .arg(pid.to_string())
    .status()
    .expect("send signal");
  assert!(status.success(), "kill {signal} {pid} failed");
}

/// The wedged-worker abort (the abort supervision): a worker frozen
/// mid-compaction cannot answer its own abort command. The supervisor
/// acknowledges the abort immediately (never the worker's 30s route
/// timeout), declares the run terminal after the grace window — the
/// synthetic aborted `compaction_end` clears every attached loader and the
/// terminal record lands in the supervisor's own journal — and the
/// replacement worker's create replay discloses the cancelled outcome in
/// the rebuilt durable transcript.
#[test]
fn wedged_worker_abort_acks_immediately_and_declares_terminal() {
  let dir = tempfile::tempdir().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  let mock = CompactionMock::start();
  std::fs::write(
    agent_dir.join("models.json"),
    json!({
        "providers": {
            "local-inference": {
                "api": "openai-completions",
                "baseUrl": mock.url(),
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
    json!({ "compaction": {"enabled": true, "reserveTokens": 500, "keepRecentTokens": 10} })
      .to_string(),
  )
  .expect("write settings.json");
  let socket = dir.path().join("daemon.sock");
  let _supervisor = spawn_supervisor(&socket, &agent_dir);
  let mut client = Client::connect(&socket);

  client.wire.send_command(
    "c1",
    &json!({
        "type": "create",
        "config": {
            "cwd": dir.path().to_string_lossy(),
            "sessionDir": session_dir.to_string_lossy(),
            "provider": "local-inference",
            "model": "mock-1",
            // A chat-memory root starts every turn fresh and never
            // threshold-compacts; a depth-1 session keeps its context.
            "rlmDepth": 1,
        },
    }),
  );
  let created = client.request("c1");
  assert_eq!(created["success"], true, "create failed: {created}");
  let session_id = created["data"]["id"]
    .as_str()
    .or_else(|| created["data"]["sessionId"].as_str())
    .or_else(|| created["data"]["activeSessionId"].as_str())
    .expect("session id")
    .to_string();
  client.wire.send_command(
    "a1",
    &json!({ "type": "attach", "activeSessionId": session_id }),
  );
  let attached = client.request("a1");
  assert_eq!(attached["success"], true, "attach failed: {attached}");

  client.wire.send_command(
    "p1",
    &json!({"type": "prompt_and_wait", "activeSessionId": session_id, "message": "seed turn"}),
  );
  let seeded = client.request("p1");
  assert_eq!(seeded["success"], true, "seed prompt failed: {seeded}");
  client.wire.send_command(
    "p2",
    &json!({"type": "prompt_and_wait", "activeSessionId": session_id, "message": "crossing turn"}),
  );
  let crossed = client.request("p2");
  assert_eq!(
    crossed["success"], true,
    "crossing prompt failed: {crossed}"
  );
  mock.hold_summarizer.store(true, Ordering::SeqCst);
  client.wire.send_command(
        "p3",
        &json!({"type": "prompt_and_wait", "activeSessionId": session_id, "message": "compacting turn"}),
    );
  let summarizer_index = 2;
  let deadline = Instant::now() + Duration::from_mins(1);
  while Instant::now() < deadline && mock.request_count() <= summarizer_index {
    std::thread::sleep(Duration::from_millis(50));
  }
  assert!(
    mock.request_count() > summarizer_index,
    "the compaction summarizer request never arrived"
  );

  client.wait_for_event(
    Duration::from_mins(1),
    "the compaction_start broadcast",
    |event| event["type"] == "compaction_start",
  );

  let mut second = Client::connect(&socket);
  second.wire.send_command(
    "a2",
    &json!({ "type": "attach", "activeSessionId": session_id }),
  );
  let attached2 = second.request("a2");
  assert_eq!(attached2["success"], true, "second attach: {attached2}");
  let pid = worker_pid(&agent_dir);
  signal(pid, "-STOP");
  let deadline = Instant::now() + Duration::from_secs(30);
  while !String::from_utf8_lossy(
    &Command::new("ps")
      .args(["-o", "stat=", "-p", &pid.to_string()])
      .output()
      .expect("ps")
      .stdout,
  )
  .trim_start()
  .starts_with('T')
  {
    assert!(
      Instant::now() < deadline,
      "the worker never stopped after SIGSTOP"
    );
    std::thread::sleep(Duration::from_millis(5));
  }

  let sent_at = Instant::now();
  second.wire.send_command(
    "ab1",
    &json!({ "type": "abort_compaction", "activeSessionId": session_id }),
  );
  let aborted = second.request("ab1");
  let ack_elapsed = sent_at.elapsed();
  assert_eq!(aborted["success"], true, "abort failed: {aborted}");
  assert!(
    ack_elapsed < Duration::from_secs(25),
    "the acknowledgment waited on the wedged worker: {ack_elapsed:?}"
  );

  let deadline = Instant::now() + Duration::from_mins(1);
  let end_event = loop {
    second.drain_for(Duration::from_millis(200));
    if let Some(event) = second.events.iter().find(|event| {
      event["type"] == "compaction_end"
        && event["aborted"] == true
        && event["reason"] == "threshold"
    }) {
      break event.clone();
    }
    assert!(
      Instant::now() < deadline,
      "the synthetic compaction_end never landed; events: {:#?}",
      second.events
    );
  };
  assert!(end_event.get("errorMessage").is_none(), "{end_event}");
  assert!(end_event.get("errorSeverity").is_none(), "{end_event}");
  assert_eq!(end_event["willRetry"], false);

  // The terminal record persisted in the supervisor's own journal,
  // unconsumed (the replacement's create replay owns the consumption).
  let journal_path = supervision_journal(&agent_dir).expect("the supervision journal exists");
  let journal = std::fs::read_to_string(&journal_path).expect("read journal");
  let record: Value = serde_json::from_str(journal.lines().last().expect("a journal record"))
    .expect("parse journal record");
  assert_eq!(record["type"], "terminal_compaction");
  assert_eq!(record["activeSessionId"], session_id.as_str());
  assert_eq!(record["reason"], "threshold");

  signal(pid, "-KILL");
  let deadline = Instant::now() + Duration::from_secs(90);
  // Readiness: the storage's raw log carries the row; then read it
  // through the durable reader.
  while !durable_store::session_dirs(&session_dir).iter().any(|dir| {
    std::fs::read_to_string(dir.join("main.jsonl"))
      .is_ok_and(|content| content.contains("\"compaction_outcome\""))
  }) {
    assert!(
      Instant::now() < deadline,
      "the replacement never replayed the cancelled outcome row"
    );
    std::thread::sleep(Duration::from_millis(100));
  }
  let stored = transcript(&session_dir);
  let rows = stored.custom_rows("compaction_outcome");
  assert_eq!(rows.len(), 1, "exactly one durable outcome row: {rows:?}");
  assert_eq!(row_text(&rows[0]["content"]), "Compaction cancelled");
  assert_eq!(
    rows[0]["details"],
    json!({"reason": "threshold", "outcome": "cancelled"})
  );
  assert!(
    stored.of_kind("pi.compaction").is_empty(),
    "the aborted compaction never commits an entry"
  );

  // The replay consumed the record: the journal drops it, so a later
  // relaunch never replays it again.
  let deadline = Instant::now() + Duration::from_mins(1);
  loop {
    let journal = std::fs::read_to_string(&journal_path).expect("read journal");
    let consumed = !journal
      .lines()
      .filter_map(|line| serde_json::from_str::<Value>(line).ok())
      .any(|record| record["activeSessionId"] == session_id.as_str());
    if consumed {
      break;
    }
    assert!(
      Instant::now() < deadline,
      "the journal record was never consumed by the replay"
    );
    std::thread::sleep(Duration::from_millis(100));
  }
}
