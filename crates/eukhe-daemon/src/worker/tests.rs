//! In-process worker battery on the durable host: a faux-scripted session
//! driven through `dispatch`, observed on the worker's event pump.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eukhe_chord::context::BACKGROUND_CONTEXT;
use serde_json::{json, Value};
use tokio::sync::broadcast;

use super::{lock_core, ConnectionSink, OutboundFrame, Worker, WorkerConfig};
use crate::durable_test_support::{loop_sends, wait_busy};
use crate::journal::{WorkerRecoveryJournal, WorkerRecoveryRecord};

const DEADLINE: Duration = Duration::from_secs(20);

fn worker(dir: &Path, journal: &str, script: Value) -> Arc<Worker> {
    std::fs::create_dir_all(dir.join("agent")).expect("agent dir");
    std::fs::create_dir_all(dir.join("work")).expect("cwd");
    let config = WorkerConfig {
        socket_path: dir.join("worker.sock"),
        supervisor_socket_path: std::path::PathBuf::new(),
        token: "token".to_owned(),
        worker_instance_id: String::new(),
        active_session_id: "worker-test".to_owned(),
        agent_dir: dir.join("agent"),
        recovery_journal_path: dir.join(journal),
        script: Some(script),
    };
    let worker = Worker::new(config, None);
    // `serve` opens the journal; the in-process worker opens it here.
    *worker.recovery.lock().unwrap() =
        Some(WorkerRecoveryJournal::open(&dir.join(journal)).expect("journal"));
    Arc::new(worker)
}

async fn create(worker: &Worker, payload: Value) {
    let created = worker.dispatch("create", &payload).await;
    assert!(created.success, "create failed: {created:?}");
}

/// A created worker on an in-memory session.
async fn created(dir: &Path, script: Value) -> Arc<Worker> {
    let worker = worker(dir, "recovery.jsonl", script);
    let cwd = dir.join("work");
    create(&worker, json!({ "noSession": true, "cwd": cwd })).await;
    worker
}

/// The session event of one outbound frame.
fn session_event(frame: &OutboundFrame) -> Option<Value> {
    if frame.outbound_type != crate::worker::OutboundType::SessionEvent {
        return None;
    }
    let mut payload: Value = serde_json::from_slice(&frame.payload).ok()?;
    Some(payload.get_mut("event")?.take())
}

/// Every session event already on `events`.
pub(super) fn drain(events: &mut broadcast::Receiver<Arc<OutboundFrame>>) -> Vec<Value> {
    (0..events.len())
        .filter_map(|_| session_event(&events.try_recv().expect("queued worker frame")))
        .collect()
}

/// Receive session events until one matches `stop` (returned last).
async fn until(
    events: &mut broadcast::Receiver<Arc<OutboundFrame>>,
    stop: impl Fn(&Value) -> bool,
) -> Vec<Value> {
    let mut out = Vec::new();
    loop {
        let frame = tokio::time::timeout(DEADLINE, events.recv())
            .await
            .expect("the awaited event never came")
            .expect("event pump");
        if let Some(event) = session_event(&frame) {
            let done = stop(&event);
            out.push(event);
            if done {
                return out;
            }
        }
    }
}

fn kind(event: &Value) -> &str {
    event["type"].as_str().unwrap_or_default()
}

fn role(event: &Value) -> &str {
    event["message"]["role"].as_str().unwrap_or_default()
}

/// The text of a wire message (string content or text parts).
fn text(message: &Value) -> String {
    match &message["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect(),
        _ => String::new(),
    }
}

async fn messages(worker: &Worker) -> Vec<Value> {
    let response = worker.dispatch("get_messages", &json!({})).await;
    assert!(response.success, "get_messages: {response:?}");
    response.data.expect("messages")["messages"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn texts_of(messages: &[Value], wanted: &str) -> Vec<String> {
    messages
        .iter()
        .filter(|message| message["role"] == wanted)
        .map(text)
        .collect()
}

/// Poll the transcript until it satisfies `done`.
async fn wait_messages(worker: &Worker, done: impl Fn(&[Value]) -> bool) -> Vec<Value> {
    let deadline = Instant::now() + DEADLINE;

    loop {
        let messages = messages(worker).await;
        if done(&messages) {
            return messages;
        }
        assert!(
            Instant::now() < deadline,
            "transcript never settled: {messages:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// `replace_acp_mcp_servers`: the reply rides the dispatch surface's
/// plain-reply shape (success carries no data; the guards fail in order —
/// the missing owner first, then the store's own refusal).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn replace_acp_mcp_servers_answers_through_the_plain_reply_shape() {
    let dir = tempfile::tempdir().expect("tempdir");
    let worker = created(dir.path(), json!({ "responses": [] })).await;

    let missing_owner = worker
        .dispatch("replace_acp_mcp_servers", &json!({ "servers": [] }))
        .await;
    assert!(!missing_owner.success, "{missing_owner:?}");
    assert_eq!(missing_owner.command, "replace_acp_mcp_servers");
    assert_eq!(
        missing_owner.error.as_deref(),
        Some("ACP MCP owner id is required")
    );

    let replaced = worker
        .dispatch(
            "replace_acp_mcp_servers",
            &json!({ "ownerId": "o1", "servers": [] }),
        )
        .await;
    assert!(replaced.success, "{replaced:?}");
    assert_eq!(replaced.command, "replace_acp_mcp_servers");
    assert!(
        replaced.data.is_none(),
        "the plain reply carries no data: {replaced:?}"
    );
}

/// Poll until the worker's script served `count` model requests: the
/// provider takes the script's next response the moment a request starts.
async fn wait_requests(worker: &Worker, count: u64) {
    let deadline = Instant::now() + DEADLINE;
    loop {
        let served = worker
            .scripted_models
            .get()
            .expect("a scripted worker")
            .requests();
        if served >= count {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the script served {served} of {count} model requests"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn latest_record(dir: &Path, journal: &str) -> WorkerRecoveryRecord {
    let mut records = WorkerRecoveryJournal::read_latest(&dir.join(journal)).expect("journal");
    assert_eq!(records.len(), 1, "one session in the journal: {records:?}");
    records.remove(0)
}

/// Poll the journal until its latest record is `operation`: the event
/// bridge journals a run's start and end on its own task.
async fn wait_record(dir: &Path, journal: &str, operation: &str) -> WorkerRecoveryRecord {
    let deadline = Instant::now() + DEADLINE;
    loop {
        let record = latest_record(dir, journal);
        if record.operation == operation {
            return record;
        }
        assert!(
            Instant::now() < deadline,
            "the journal never recorded {operation}: {record:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A prompt streams the TS frame order: the run opens before its user
/// message, the assistant streams, and `agent_end` carries the run's
/// messages.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_prompt_streams_session_events_and_answers() {
    const ANSWER: &str = "the answer arrives in several streamed pieces";
    let dir = tempfile::tempdir().expect("tempdir");
    // Streamed: an instant answer commits before any partial publishes.
    let worker = created(
        dir.path(),
        json!({ "tokensPerSecond": 20, "responses": [ANSWER] }),
    )
    .await;
    let mut events = worker.events.subscribe();
    let response = worker
        .dispatch("prompt_and_wait", &json!({ "message": "hello" }))
        .await;
    assert!(response.success, "prompt: {response:?}");
    // `prompt_and_wait` answers once the run settled and its frames are out.
    let events = drain(&mut events);
    let position = |name: &str, pred: &dyn Fn(&Value) -> bool| {
        events.iter().position(pred).unwrap_or_else(|| {
            let kinds: Vec<String> = events
                .iter()
                .map(|event| {
                    event["type"].as_str().unwrap_or_default().to_owned()
                        + "/"
                        + event["message"]["role"].as_str().unwrap_or_default()
                })
                .collect();
            panic!("missing {name} in {kinds:?}")
        })
    };
    let agent_start_at = position("agent_start", &|event| kind(event) == "agent_start");
    let turn_start_at = position("turn_start", &|event| kind(event) == "turn_start");
    let user_start_at = position("user_start", &|event| {
        kind(event) == "message_start" && role(event) == "user"
    });
    let user_end_at = position("user_end", &|event| {
        kind(event) == "message_end" && role(event) == "user"
    });
    let assistant_start_at = position("assistant_start", &|event| {
        kind(event) == "message_start" && role(event) == "assistant"
    });
    let update_at = position("update", &|event| kind(event) == "message_update");
    let assistant_end_at = position("assistant_end", &|event| {
        kind(event) == "message_end" && role(event) == "assistant"
    });
    let agent_end_at = position("agent_end", &|event| kind(event) == "agent_end");
    assert!(
        agent_start_at < turn_start_at
            && turn_start_at < user_start_at
            && user_start_at < user_end_at
            && user_end_at < assistant_start_at
            && assistant_start_at < update_at
            && update_at < assistant_end_at
            && assistant_end_at < agent_end_at,
        "frame order: {events:?}"
    );
    let run_messages = events[agent_end_at]["messages"]
        .as_array()
        .expect("messages");
    assert_eq!(
        run_messages
            .iter()
            .map(|m| m["role"].clone())
            .collect::<Vec<_>>(),
        [json!("user"), json!("assistant")]
    );
    assert_eq!(text(&events[assistant_end_at]["message"]), ANSWER);
    let transcript = messages(&worker).await;
    assert_eq!(texts_of(&transcript, "user"), ["hello"]);
    assert_eq!(texts_of(&transcript, "assistant"), [ANSWER]);
}

/// An attach while the assistant streams shows the in-flight partial.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn attach_mid_stream_shows_the_partial() {
    let full = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon";
    let dir = tempfile::tempdir().expect("tempdir");
    let worker = created(
        dir.path(),
        json!({ "tokensPerSecond": 10, "responses": [full] }),
    )
    .await;
    let mut events = worker.events.subscribe();
    let response = worker
        .dispatch("prompt", &json!({ "message": "stream" }))
        .await;
    assert!(response.success, "prompt: {response:?}");
    until(&mut events, |event| kind(event) == "message_update").await;
    let attached = worker
        .dispatch("attach", &json!({ "clientId": "watcher" }))
        .await;
    assert!(attached.success, "attach: {attached:?}");
    let snapshot = attached.data.expect("attach result")["snapshot"]["messages"].clone();
    let last = snapshot
        .as_array()
        .and_then(|messages| messages.last())
        .expect("attach messages");
    assert_eq!(last["role"], "assistant", "the partial: {snapshot}");
    let partial = text(last);
    assert!(
        !partial.is_empty() && partial.len() < full.len() && full.starts_with(&partial),
        "a strict prefix of the answer: {partial:?}"
    );
    until(&mut events, |event| kind(event) == "agent_end").await;
    wait_busy(&worker, false).await;
}

/// A run the engine stops at its tool round cap ends on a tool round, and
/// no transcript message says why: the attach snapshot's state names the
/// cap, until a later run answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn attach_names_the_tool_round_cap_the_last_run_stopped_at() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(dir.path().join("agent")).expect("agent dir");
    std::fs::write(
        dir.path().join("agent/settings.json"),
        r#"{"maxToolRounds":1}"#,
    )
    .expect("settings");
    let worker = created(
        dir.path(),
        json!({ "responses": [
            { "content": [{ "type": "toolCall", "name": "missing_tool", "arguments": {}, "id": "call-1" }] },
            "done",
        ] }),
    )
    .await;
    let run_limit_error = |worker: Arc<Worker>| async move {
        let attached = worker
            .dispatch("attach", &json!({ "clientId": "watcher" }))
            .await;
        assert!(attached.success, "attach: {attached:?}");
        attached.data.expect("attach result")["snapshot"]["state"]["runLimitError"].clone()
    };
    for (prompt, expected) in [
        (
            "go",
            json!("The run stopped at its tool round cap: 1 rounds (maxToolRounds)"),
        ),
        ("again", Value::Null),
    ] {
        let mut events = worker.events.subscribe();
        let response = worker
            .dispatch("prompt", &json!({ "message": prompt }))
            .await;
        assert!(response.success, "prompt: {response:?}");
        until(&mut events, |event| kind(event) == "agent_end").await;
        wait_busy(&worker, false).await;
        assert_eq!(run_limit_error(Arc::clone(&worker)).await, expected);
    }
}

/// The attach result serializes in TS `createAttachResult` key order; a
/// non-slim client reads the transcript twice (top level and snapshot), a
/// slim client once, both equal to `get_messages`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn attach_results_carry_the_transcript_in_ts_key_order() {
    let dir = tempfile::tempdir().expect("tempdir");
    let worker = created(dir.path(), json!({ "responses": ["first answer"] })).await;
    let response = worker
        .dispatch("prompt_and_wait", &json!({ "message": "hello" }))
        .await;
    assert!(response.success, "prompt: {response:?}");
    let transcript = Value::Array(messages(&worker).await);
    let keys = |data: &Value| -> Vec<String> {
        data.as_object()
            .expect("an object")
            .keys()
            .cloned()
            .collect()
    };
    let full = worker
        .dispatch("attach", &json!({ "clientId": "full" }))
        .await
        .data
        .expect("attach result");
    assert_eq!(
        keys(&full),
        [
            "protocol",
            "activeSessionId",
            "state",
            "messages",
            "snapshot",
            "replay",
            "lastEventSequence",
            "lastEventCursor",
            "client"
        ]
    );
    assert_eq!(
        keys(&full["snapshot"]),
        [
            "activeSessionId",
            "summary",
            "state",
            "messages",
            "lastEventSequence",
            "lastEventCursor",
            "children"
        ]
    );
    assert_eq!(full["messages"], transcript);
    assert_eq!(full["snapshot"]["messages"], transcript);
    assert_eq!(full["state"], full["snapshot"]["summary"]);
    let slim = worker
        .dispatch(
            "attach",
            &json!({ "clientId": "slim", "capabilities": ["attach_snapshot", "slim_attach"] }),
        )
        .await
        .data
        .expect("attach result");
    assert!(slim.get("messages").is_none() && slim.get("state").is_none());
    assert_eq!(slim["snapshot"]["messages"], transcript);
}

/// Steering joins the run at the post-tools boundary, ahead of an earlier
/// follow-up, which waits for the final boundary.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn steer_lands_before_an_earlier_follow_up() {
    let dir = tempfile::tempdir().expect("tempdir");
    let worker = created(
        dir.path(),
        json!({ "responses": [
            {
                "content": [{ "type": "toolCall", "name": "missing_tool", "arguments": {}, "id": "call-1" }],
                "delayMs": 500,
            },
            "second",
            "third",
        ] }),
    )
    .await;
    let response = worker.dispatch("prompt", &json!({ "message": "go" })).await;
    assert!(response.success, "prompt: {response:?}");
    wait_busy(&worker, true).await;
    let queued = worker
        .dispatch("follow_up", &json!({ "message": "F" }))
        .await;
    assert!(queued.success, "follow_up: {queued:?}");
    let queued = worker.dispatch("steer", &json!({ "message": "S" })).await;
    assert!(queued.success, "steer: {queued:?}");
    let transcript = wait_messages(&worker, |messages| {
        texts_of(messages, "assistant").contains(&"third".to_owned())
    })
    .await;
    let order: Vec<String> = transcript
        .iter()
        .filter(|message| message["role"] != "toolResult")
        .map(|message| match message["role"].as_str() {
            Some("custom") => format!(
                "custom:{}",
                message["customType"].as_str().unwrap_or_default()
            ),
            role => format!("{}:{}", role.unwrap_or_default(), text(message)),
        })
        .collect();
    assert_eq!(
        order,
        [
            "user:go",
            "assistant:",
            "user:S",
            "assistant:second",
            "user:F",
            "assistant:third"
        ]
    );
}

/// `abort` ends the run and suspends the queued input; `resume_queue`
/// sends it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn abort_suspends_the_queue_and_resume_sends_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let worker = created(
        dir.path(),
        json!({ "responses": [{ "text": "never", "delayMs": 30_000 }, "resumed"] }),
    )
    .await;
    let response = worker.dispatch("prompt", &json!({ "message": "go" })).await;
    assert!(response.success, "prompt: {response:?}");
    // The abort must land on the held `never` request: one landing before
    // the generation asked the model would leave `never` queued for the
    // resume.
    wait_requests(&worker, 1).await;
    let queued = worker
        .dispatch("follow_up", &json!({ "message": "later" }))
        .await;
    assert!(queued.success, "follow_up: {queued:?}");
    let aborted = worker.dispatch("abort", &json!({})).await;
    assert!(aborted.success, "abort: {aborted:?}");
    wait_busy(&worker, false).await;
    let suspended: Vec<String> = worker
        .core
        .lock()
        .unwrap()
        .suspended
        .iter()
        .map(|input| input.text.clone())
        .collect();
    assert_eq!(suspended, ["later"]);
    assert!(!texts_of(&messages(&worker).await, "assistant").contains(&"never".to_owned()));

    let resumed = worker.dispatch("resume_queue", &json!({})).await;
    assert!(resumed.success, "resume_queue: {resumed:?}");
    let transcript = wait_messages(&worker, |messages| {
        texts_of(messages, "assistant").contains(&"resumed".to_owned())
    })
    .await;
    assert_eq!(texts_of(&transcript, "user"), ["go", "later"]);
    assert_eq!(worker.core.lock().unwrap().suspended.len(), 0);
}

/// `abort`'s suspended inputs are durable (`eukhe.daemon.suspended`): a
/// fresh worker over the same storage still shows them in its queue
/// strip, and `resume_queue` there sends them (the document persists
/// the queue).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn suspended_inputs_survive_a_worker_restart() {
    let dir = tempfile::tempdir().expect("tempdir");
    let sessions = dir.path().join("sessions");
    let cwd = dir.path().join("work");
    let first = worker(
        dir.path(),
        "first.recovery.jsonl",
        json!({ "responses": [{ "text": "never", "delayMs": 30_000 }, "resumed"] }),
    );
    create(&first, json!({ "cwd": cwd, "sessionDir": sessions })).await;
    let storage = first
        .session
        .get()
        .and_then(|hosted| hosted.storage_dir().map(Path::to_path_buf))
        .expect("a stored session");
    let response = first.dispatch("prompt", &json!({ "message": "go" })).await;
    assert!(response.success, "prompt: {response:?}");
    wait_busy(&first, true).await;
    let queued = first
        .dispatch("follow_up", &json!({ "message": "later" }))
        .await;
    assert!(queued.success, "follow_up: {queued:?}");
    let aborted = first.dispatch("abort", &json!({})).await;
    assert!(aborted.success, "abort: {aborted:?}");
    wait_busy(&first, false).await;
    crash(&first).await;
    drop(first);

    let second = worker(
        dir.path(),
        "second.recovery.jsonl",
        json!({ "responses": ["resumed"] }),
    );
    create(
        &second,
        json!({ "cwd": dir.path().join("work"), "sessionPath": storage }),
    )
    .await;
    // The restarted worker's queue strip shows the suspended input: the
    // durable document seeded the cache.
    let snapshot = {
        let core = lock_core(&second.core);
        super::summary::session_snapshot(&core)
    };
    let texts = |items: &[eukhe_types::daemon::QueuedItem]| {
        items
            .iter()
            .map(|item| item.text.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        texts(&snapshot.follow_ups),
        ["later"],
        "the strip: {snapshot:?}"
    );
    assert_eq!(snapshot.queued_count, 1);

    let resumed = second.dispatch("resume_queue", &json!({})).await;
    assert!(resumed.success, "resume_queue: {resumed:?}");
    let transcript = wait_messages(&second, |messages| {
        texts_of(messages, "assistant").contains(&"resumed".to_owned())
    })
    .await;
    assert_eq!(texts_of(&transcript, "user"), ["go", "later"]);
}

/// An input-pause lease holds admissions: a prompt while paused never
/// reaches the model, `prompt_and_wait` answers the pause error, and the
/// release delivers the held input (the admission gate).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_input_pause_lease_holds_admissions_until_released() {
    let dir = tempfile::tempdir().expect("tempdir");
    let worker = created(dir.path(), json!({ "responses": ["after the release"] })).await;
    let acquired = worker
        .dispatch(
            "acquire_session_input_pause",
            &json!({
                "activeSessionId": "worker-test",
                "leaseKey": "[\"conn\",\"owner\",\"lease\"]",
                "clientId": "conn",
            }),
        )
        .await;
    assert!(acquired.success, "{acquired:?}");

    // A waiting prompt answers the pause error; the input stays held.
    let waiting = worker
        .dispatch("prompt_and_wait", &json!({ "message": "held" }))
        .await;
    assert!(!waiting.success, "{waiting:?}");
    assert_eq!(waiting.error.as_deref(), Some("Session input is paused"));
    let snapshot = {
        let core = lock_core(&worker.core);
        super::summary::session_snapshot(&core)
    };
    assert_eq!(
        snapshot.follow_ups,
        [eukhe_types::daemon::QueuedItem {
            text: "held".to_owned(),
            origin: eukhe_types::input_origin::InputOrigin::User,
        }],
        "the held strip: {snapshot:?}"
    );
    assert!(
        messages(&worker).await.is_empty(),
        "nothing reached the model"
    );

    // The release delivers the held input.
    let pause_id = acquired.data.expect("pauseId data")["pauseId"]
        .as_str()
        .expect("a pause id")
        .to_string();
    let released = worker
        .dispatch(
            "release_session_input_pause",
            &json!({
                "activeSessionId": "worker-test",
                "pauseId": pause_id,
                "clientId": "conn",
            }),
        )
        .await;
    assert!(released.success, "{released:?}");
    let transcript = wait_messages(&worker, |messages| {
        texts_of(messages, "assistant").contains(&"after the release".to_owned())
    })
    .await;
    assert_eq!(texts_of(&transcript, "user"), ["held"]);
    let snapshot = {
        let core = lock_core(&worker.core);
        super::summary::session_snapshot(&core)
    };
    assert!(
        snapshot.follow_ups.is_empty(),
        "the drained strip: {snapshot:?}"
    );
}

/// A worker that dies mid-run (after a tool round, while the follow-up
/// generation is in flight) is replaced by a fresh worker whose `create`
/// reopens the storage: the run resumes to completion, and the journal's
/// busy verdict goes `create` (busy) -> `run_ended` (idle).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_crashed_run_resumes_on_the_next_create() {
    let dir = tempfile::tempdir().expect("tempdir");
    let sessions = dir.path().join("sessions");
    let cwd = dir.path().join("work");
    let first = worker(
        dir.path(),
        "first.recovery.jsonl",
        json!({ "responses": [
            { "content": [{ "type": "toolCall", "name": "missing_tool", "arguments": {}, "id": "call-1" }] },
            { "text": "lost", "delayMs": 60_000 },
        ] }),
    );
    create(&first, json!({ "cwd": cwd, "sessionDir": sessions })).await;
    let storage = first
        .session
        .get()
        .and_then(|hosted| hosted.storage_dir().map(Path::to_path_buf))
        .expect("a stored session");
    let response = first.dispatch("prompt", &json!({ "message": "go" })).await;
    assert!(response.success, "prompt: {response:?}");
    wait_messages(&first, |messages| {
        messages
            .iter()
            .any(|message| message["role"] == "toolResult")
    })
    .await;
    assert!(first.core.lock().unwrap().is_busy());
    crash(&first).await;
    drop(first);

    // The resumed run's request holds at the provider until the create
    // record is read: the run is provably live then, however fast or slow
    // the box, and dropping the held connection lets it finish.
    let gate = dir.path().join("hold.sock");
    let gate_listener = tokio::net::UnixListener::bind(&gate).expect("bind the hold gate");
    let second = worker(
        dir.path(),
        "second.recovery.jsonl",
        json!({ "responses": [{ "text": "done", "holdUntilReleased": gate }] }),
    );
    create(&second, json!({ "cwd": cwd, "sessionPath": storage })).await;
    let (held, _) = tokio::time::timeout(DEADLINE, gate_listener.accept())
        .await
        .expect("the resumed run's request reaches the gate")
        .expect("accept the held request");
    let created = latest_record(dir.path(), "second.recovery.jsonl");
    assert!(created.busy, "the resumed run is live work: {created:?}");
    assert_eq!(created.operation, "create");
    drop(held);
    let transcript = wait_messages(&second, |messages| {
        texts_of(messages, "assistant").contains(&"done".to_owned())
    })
    .await;
    assert_eq!(texts_of(&transcript, "user"), ["go"]);
    wait_busy(&second, false).await;
    // Busy reads the durable Harness, which settles first; the bridge
    // journals the run's end when its event stream delivers `agent_end`.
    let ended = wait_record(dir.path(), "second.recovery.jsonl", "run_ended").await;
    assert!(!ended.busy, "the run settled: {ended:?}");
}

/// A Storage failure mid-run (the session's files turn unwritable, so the
/// next commit fails and the Harness fails its Session) does not leave the
/// session busy: busy derives from the durable Harness, not from the event
/// mirror (which never hears a run end). The worker retires with a typed
/// failure in its journal, and a revived worker reopens the storage,
/// resumes the run, and drains the steer queued before the failure.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_harness_retires_the_worker_and_the_revival_drains_the_steer() {
    let dir = tempfile::tempdir().expect("tempdir");
    let sessions = dir.path().join("sessions");
    let cwd = dir.path().join("work");
    let first = worker(
        dir.path(),
        "first.recovery.jsonl",
        json!({ "responses": [
            { "content": [{ "type": "toolCall", "name": "missing_tool", "arguments": {}, "id": "call-1" }] },
            { "text": "lost", "delayMs": 60_000 },
        ] }),
    );
    create(&first, json!({ "cwd": cwd, "sessionDir": sessions })).await;
    let storage = first
        .session
        .get()
        .and_then(|hosted| hosted.storage_dir().map(Path::to_path_buf))
        .expect("a stored session");
    let response = first.dispatch("prompt", &json!({ "message": "go" })).await;
    assert!(response.success, "prompt: {response:?}");
    wait_messages(&first, |messages| {
        messages
            .iter()
            .any(|message| message["role"] == "toolResult")
    })
    .await;
    let queued = first.dispatch("steer", &json!({ "message": "S" })).await;
    assert!(queued.success, "steer: {queued:?}");
    assert!(first.core.lock().unwrap().is_busy());

    // The disk refuses writes: the next commit fails the Harness.
    set_writable(&storage, false);
    let refused = first
        .dispatch("follow_up", &json!({ "message": "refused" }))
        .await;
    assert!(!refused.success, "the failing commit answers: {refused:?}");
    wait_busy(&first, false).await;
    set_writable(&storage, true);
    let failure = tokio::time::timeout(DEADLINE, first.try_retire_failed_harness())
        .await
        .expect("the worker retires its failed session")
        .expect("failure evidence persisted");
    assert!(
        matches!(
            &failure,
            crate::journal::WorkerFailure::HarnessFailed { .. }
        ),
        "{failure:?}"
    );
    let failed = latest_record(dir.path(), "first.recovery.jsonl");
    assert!(
        failed.busy,
        "the interrupted session is revival work: {failed:?}"
    );
    assert_eq!(failed.failure, Some(failure));
    assert!(first.session.get().is_none(), "the failed session closed");
    drop(first);

    let second = worker(
        dir.path(),
        "second.recovery.jsonl",
        json!({ "responses": ["done"], "repeatLastResponse": true }),
    );
    create(&second, json!({ "cwd": cwd, "sessionPath": storage })).await;
    // The steer joins the resumed run at its next boundary and is answered.
    let transcript = wait_messages(&second, |messages| {
        messages
            .iter()
            .position(|message| message["role"] == "user" && text(message) == "S")
            .is_some_and(|steer| {
                messages[steer..]
                    .iter()
                    .any(|message| message["role"] == "assistant")
            })
    })
    .await;
    assert_eq!(texts_of(&transcript, "user"), ["go", "S"]);
    wait_busy(&second, false).await;
}

/// Make `dir`'s tree unwritable (or writable again).
fn set_writable(dir: &Path, writable: bool) {
    use std::os::unix::fs::PermissionsExt;
    let (dir_mode, file_mode) = if writable {
        (0o755, 0o644)
    } else {
        (0o555, 0o444)
    };
    for entry in std::fs::read_dir(dir).expect("storage dir") {
        let path = entry.expect("storage entry").path();
        if path.is_dir() {
            set_writable(&path, writable);
        } else {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(file_mode))
                .expect("file mode");
        }
    }
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(dir_mode)).expect("dir mode");
}

/// The test-only crash: the hosted session goes away with its run in
/// flight (no abort, no settle), leaving the storage to the next open.
async fn crash(worker: &Worker) {
    let hosted = worker.session.take().expect("a hosted session");
    hosted.close(&BACKGROUND_CONTEXT).await.expect("close");
}

/// The journal record an orphan exit leaves for `worker`'s session.
fn orphan_exit_record(
    worker: &Worker,
    busy: bool,
    operation: &str,
    recorded_at: String,
) -> WorkerRecoveryRecord {
    let core = worker.core.lock().unwrap();
    WorkerRecoveryRecord {
        active_session_id: core.active_session_id.clone(),
        session_id: core.session_id.clone(),
        session_file: core.session_file(),
        busy,
        operation: operation.to_owned(),
        recorded_at,
        failure: None,
    }
}

/// An orphan exit with a run in flight hands the run over: the journal
/// keeps busy revival evidence, the run is not aborted, and the session
/// is not closed (the next supervisor resumes it from storage).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_orphan_exit_with_ongoing_work_hands_the_run_over() {
    let dir = tempfile::tempdir().expect("tempdir");
    let worker = created(
        dir.path(),
        json!({ "responses": [{ "text": "never", "delayMs": 30_000 }] }),
    )
    .await;
    let response = worker.dispatch("prompt", &json!({ "message": "go" })).await;
    assert!(response.success, "prompt: {response:?}");
    wait_busy(&worker, true).await;
    // No `serve` runs here: the stored permit stands in for the accept
    // loop's listener-closed confirmation.
    worker.listener_closed.notify_one();

    let exit = crate::supervisor_lost::try_leave_orphaned(&worker)
        .await
        .expect("orphan exit");

    assert_eq!(exit, crate::work_gate::OrphanExit::Handover);
    let record = latest_record(dir.path(), "recovery.jsonl");
    let expected = orphan_exit_record(&worker, true, "orphaned", record.recorded_at.clone());
    assert_eq!(record, expected);
    assert!(
        worker.core.lock().unwrap().is_busy(),
        "the run was not aborted"
    );
    assert!(worker.session.get().is_some(), "the session was not closed");
}

/// An orphan exit without work closes the session and records it idle.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_idle_orphan_exit_closes_the_session() {
    let dir = tempfile::tempdir().expect("tempdir");
    let worker = created(dir.path(), json!({ "responses": [] })).await;
    worker.listener_closed.notify_one();

    let exit = crate::supervisor_lost::try_leave_orphaned(&worker)
        .await
        .expect("orphan exit");

    assert_eq!(exit, crate::work_gate::OrphanExit::Close);
    let record = latest_record(dir.path(), "recovery.jsonl");
    let expected = orphan_exit_record(&worker, false, "shutdown", record.recorded_at.clone());
    assert_eq!(record, expected);
    assert!(worker.session.get().is_none(), "the session closed");
}

/// Regression (`laws/worker_lifecycle.bend` F1): the orphan exit read only
/// the core's work (a run, a compaction, a view inbox input), so a worker
/// whose only work was background work (here a user bash; a kernel job,
/// an unsettled child or workflow run likewise) closed its session and
/// recorded it idle, and no boot resumed it. It now hands the work over.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_orphan_exit_with_background_work_hands_it_over() {
    let dir = tempfile::tempdir().expect("tempdir");
    let worker = created(dir.path(), json!({ "responses": [] })).await;
    let _bash = worker.user_bash.begin_awaited();
    worker.listener_closed.notify_one();

    let exit = crate::supervisor_lost::try_leave_orphaned(&worker)
        .await
        .expect("orphan exit");

    assert_eq!(exit, crate::work_gate::OrphanExit::Handover);
    let record = latest_record(dir.path(), "recovery.jsonl");
    let expected = orphan_exit_record(&worker, true, "orphaned", record.recorded_at.clone());
    assert_eq!(record, expected);
    assert!(worker.session.get().is_some(), "the session was not closed");
}

/// Regression (`laws/worker_lifecycle.bend` F2, user decision Q3): the busy
/// refresh only re-stamped a record that was already busy, so work that
/// started after the run's end record (an auto-compaction, a queued input,
/// a background job) was never recorded busy and a double crash lost it.
/// A refresh tick now records the session busy whatever its latest record
/// said.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refresh_tick_records_an_idle_session_with_work_busy() {
    let dir = tempfile::tempdir().expect("tempdir");
    let worker = created(dir.path(), json!({ "responses": [] })).await;
    worker
        .record_recovery(false, "run_ended")
        .expect("idle record");
    assert!(!latest_record(dir.path(), "recovery.jsonl").busy);

    crate::worker::refresh_busy_tick(&worker.recovery, &worker.core).expect("busy refresh");

    let record = latest_record(dir.path(), "recovery.jsonl");
    let expected = orphan_exit_record(&worker, true, "refresh", record.recorded_at.clone());
    assert_eq!(record, expected);
}

/// A kill answers only once its `session_closed` announcement is on every
/// connection's socket: the supervisor stops the worker process on the
/// answer, so a client connection whose fan-out was still behind the frame
/// lost it (the TUI saw its dropped link, never the stop). A registered
/// connection that has not flushed the frame holds the answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_kill_answers_once_its_closed_notice_reached_every_connection() {
    let dir = tempfile::tempdir().expect("tempdir");
    let worker = created(dir.path(), json!({ "responses": [] })).await;
    let mut events = worker.events.subscribe();
    // An attached client whose fan-out has not caught up: its sink flushes
    // only when this test says so.
    let writer: Box<dyn eukhe_types::platform::transport::AsyncWriteHalf> =
        Box::new(tokio::io::sink());
    let client = Arc::new(ConnectionSink::new(
        Arc::new(tokio::sync::Mutex::new(writer)),
        worker.events.current_seq() + 1,
    ));
    worker.events.register(&client);

    let payload = json!({});
    let kill = worker.dispatch("kill", &payload);
    tokio::pin!(kill);
    // The kill runs until it broadcasts the announcement; answering in the
    // same step (before the client flushed it) fails.
    let closed = loop {
        tokio::select! {
            biased;
            frame = events.recv() => {
                let frame = frame.expect("event pump");
                let payload: Value = serde_json::from_slice(&frame.payload).expect("frame JSON");
                if payload["type"] == "session_closed" {
                    break frame.seq;
                }
            }
            answer = &mut kill => {
                panic!("the kill answered before its session_closed was broadcast and flushed: {answer:?}")
            }
        }
    };
    assert!(
        futures::poll!(&mut kill).is_pending(),
        "the kill answered while a connection had not flushed its session_closed"
    );
    client.mark_flushed(closed);
    let answer = kill.await;
    assert!(answer.success, "kill: {answer:?}");
}

/// A client that stopped reading (a suspended TUI whose socket buffer is
/// full) never flushes the kill's `session_closed`: the kill still answers
/// within its notice budget, with its recovery record written, instead of
/// stalling every kill behind that one client.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_kill_answers_past_a_client_that_stopped_reading() {
    let dir = tempfile::tempdir().expect("tempdir");
    let worker = created(dir.path(), json!({ "responses": [] })).await;
    // Its fan-out is stuck in a write: the flush mark never advances.
    let writer: Box<dyn eukhe_types::platform::transport::AsyncWriteHalf> =
        Box::new(tokio::io::sink());
    let stalled = Arc::new(ConnectionSink::new(
        Arc::new(tokio::sync::Mutex::new(writer)),
        worker.events.current_seq() + 1,
    ));
    worker.events.register(&stalled);

    let payload = json!({});
    let answer = tokio::time::timeout(Duration::from_secs(10), worker.dispatch("kill", &payload))
        .await
        .expect("the kill answered despite the client that stopped reading");
    assert!(answer.success, "kill: {answer:?}");
    let record = latest_record(dir.path(), "recovery.jsonl");
    assert_eq!(
        record.operation, "killed",
        "the kill's recovery record: {record:?}"
    );
    drop(stalled);
}

/// An uncorrected entry of the main conversation's ledger, as the note
/// stamps it (no run began in a fresh session: run 0).
fn unknown_effect(id: &str) -> eukhe_types::effects::UnknownEffect {
    eukhe_types::effects::UnknownEffect {
        id: id.to_owned(),
        kind: eukhe_types::effects::EffectKind::Tool,
        what: format!("bash: deploy ({id})"),
        at: 1_700_000_000_000.0,
        cause: Some(eukhe_types::effects::UnknownCause::NotRepeatSafe),
        settled_run: Some(0),
        resolution: None,
    }
}

/// Note `effect` on the main conversation's ledger, as a restart does.
async fn note(worker: &Worker, effect: &eukhe_types::effects::UnknownEffect) {
    let hosted = worker.ready_session().expect("a hosted session");
    let conversation_id = hosted.main().expect("main").id();
    let effect = effect.clone();
    hosted
        .harness()
        .commit(
            move |tx| async move {
                eukhe_durable::harness::effects::note_unknown(&tx, conversation_id, &effect).await
            },
            &BACKGROUND_CONTEXT,
        )
        .await
        .expect("the effect is noted");
}

/// The `get_unknown_effects` ledger.
async fn listed(worker: &Worker) -> Vec<eukhe_types::effects::UnknownEffect> {
    let response = worker.dispatch("get_unknown_effects", &json!({})).await;
    assert!(response.success, "get_unknown_effects: {response:?}");
    let reply: eukhe_types::effects::UnknownEffectsReply =
        serde_json::from_value(response.data.expect("data")).expect("the ledger reply");
    reply.effects
}

/// A session nothing was ever interrupted in lists an empty ledger.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_fresh_session_lists_no_unknown_effects() {
    let dir = tempfile::tempdir().expect("tempdir");
    let worker = created(dir.path(), json!({ "responses": [] })).await;
    assert_eq!(listed(&worker).await, Vec::new());
}

/// A noted effect lists, and the attached clients hear the whole ledger
/// as `unknown_effects_update`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_noted_unknown_effect_lists_and_is_announced() {
    let dir = tempfile::tempdir().expect("tempdir");
    let worker = created(dir.path(), json!({ "responses": [] })).await;
    let mut events = worker.events.subscribe();
    let effect = unknown_effect("tool:call-1");
    note(&worker, &effect).await;
    let announced = until(&mut events, |event| kind(event) == "unknown_effects_update").await;
    let update: Vec<eukhe_types::effects::UnknownEffect> =
        serde_json::from_value(announced.last().expect("the update")["effects"].clone())
            .expect("the announced ledger");
    assert_eq!(update, std::slice::from_ref(&effect));
    assert_eq!(listed(&worker).await, [effect]);
}

/// Resolving an open effect answers it resolved, the ledger keeps it
/// resolved, and a second resolve finds no open effect of that id.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn resolving_an_open_effect_settles_it_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let worker = created(dir.path(), json!({ "responses": [] })).await;
    let effect = unknown_effect("tool:call-1");
    note(&worker, &effect).await;
    let payload = json!({ "effectId": "tool:call-1", "resolution": "notRun" });
    let response = worker.dispatch("resolve_unknown_effect", &payload).await;
    assert!(response.success, "resolve_unknown_effect: {response:?}");
    let resolved = eukhe_types::effects::UnknownEffect {
        resolution: Some(eukhe_types::effects::EffectResolution::NotRun),
        ..effect
    };
    let reply: eukhe_types::effects::ResolvedEffectReply =
        serde_json::from_value(response.data.expect("data")).expect("the resolved reply");
    assert_eq!(
        reply,
        eukhe_types::effects::ResolvedEffectReply {
            effect: resolved.clone()
        }
    );
    assert_eq!(listed(&worker).await, std::slice::from_ref(&resolved));
    let again = worker.dispatch("resolve_unknown_effect", &payload).await;
    assert!(!again.success, "a settled effect resolved twice: {again:?}");
    assert_eq!(
        again.error.as_deref(),
        Some("No open unknown effect: tool:call-1")
    );
    assert_eq!(listed(&worker).await, [resolved]);
}

/// An id the ledger never held, or a resolution that is neither `ran` nor
/// `notRun`, fails with a clear error and changes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn resolving_an_unknown_id_fails_clearly() {
    let dir = tempfile::tempdir().expect("tempdir");
    let worker = created(dir.path(), json!({ "responses": [] })).await;
    let effect = unknown_effect("tool:call-1");
    note(&worker, &effect).await;
    let response = worker
        .dispatch(
            "resolve_unknown_effect",
            &json!({ "effectId": "tool:ghost", "resolution": "ran" }),
        )
        .await;
    assert!(!response.success, "{response:?}");
    assert_eq!(
        response.error.as_deref(),
        Some("No open unknown effect: tool:ghost")
    );
    let response = worker
        .dispatch(
            "resolve_unknown_effect",
            &json!({ "effectId": "tool:call-1", "resolution": "maybe" }),
        )
        .await;
    assert!(!response.success, "{response:?}");
    assert_eq!(
        response.error.as_deref(),
        Some("resolve_unknown_effect requires resolution \"ran\" or \"notRun\"")
    );
    assert_eq!(listed(&worker).await, [effect]);
}

/// The shown conversation's loop status and the loop's sends.
async fn loop_of(
    worker: &Worker,
) -> (
    eukhe_types::loop_mode::LoopStatus,
    Vec<(String, Option<u64>)>,
) {
    let hosted = worker.session.get().expect("a hosted session");
    let main = hosted.main().expect("main conversation");
    let status = eukhe_core::durable::loop_mode::loop_status(
        hosted.harness(),
        main.id(),
        &BACKGROUND_CONTEXT,
    )
    .await
    .expect("the loop status");
    (status, loop_sends(&main).await)
}

/// A `compact` that cuts a loop's turn holds the loop across the
/// compaction: the loop is not paused, and the cut turn is sent again as
/// the same iteration. The user's `abort` of that turn pauses it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn compact_sends_a_cut_loop_turn_again_and_abort_pauses_the_loop() {
    use eukhe_types::loop_mode::LoopPhase;
    let dir = tempfile::tempdir().expect("tempdir");
    let worker = created(
        dir.path(),
        json!({ "responses": [
            { "text": "cut", "delayMs": 600_000 },
            { "text": "resent", "delayMs": 600_000 },
        ] }),
    )
    .await;
    let looped = worker
        .dispatch("prompt", &json!({ "message": "/loop 3 go" }))
        .await;
    assert!(looped.success, "/loop: {looped:?}");
    wait_requests(&worker, 1).await;
    wait_busy(&worker, true).await;
    // Nothing before the cut turn to summarize: the compaction skips, and
    // the held loop takes its turn up again all the same.
    let compacted = worker.dispatch("compact", &json!({})).await;
    assert_eq!(
        compacted.error.as_deref(),
        Some(crate::compaction::durable::TOO_SHORT_TO_COMPACT),
        "{compacted:?}"
    );
    wait_requests(&worker, 2).await;
    let resent = vec![("go".to_owned(), Some(1)), ("go".to_owned(), Some(1))];
    let (status, sends) = loop_of(&worker).await;
    assert_eq!(
        (status.state.phase, status.state.iteration),
        (LoopPhase::Turn, 1)
    );
    assert_eq!(sends, resent);

    let aborted = worker.dispatch("abort", &json!({})).await;
    assert!(aborted.success, "abort: {aborted:?}");
    let deadline = Instant::now() + DEADLINE;
    let (status, sends) = loop {
        let (status, sends) = loop_of(&worker).await;
        if status.state.phase == LoopPhase::Paused {
            break (status, sends);
        }
        assert!(
            Instant::now() < deadline,
            "the abort never paused the loop: {status:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(status.state.iteration, 1);
    assert_eq!(sends, resent);
}

/// A worker without a script serves the agent dir's own collection, whose
/// provider runtime wraps every request with image routing: an image
/// prompt on a text-only session model whose `modelRoles.all` names the
/// same text-only model fails the run at dispatch, and `prompt_and_wait`
/// answers the refusal inside its budget -- never silence (the ACP
/// client hung forever on the silent drop).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_routing_refused_image_prompt_answers_prompt_and_wait() {
    let dir = tempfile::tempdir().expect("tempdir");
    let agent = dir.path().join("agent");
    std::fs::create_dir_all(&agent).expect("agent dir");
    std::fs::create_dir_all(dir.path().join("work")).expect("cwd");
    // A real-api provider on a dead loopback address: the refusal fires
    // at image routing, before any request leaves for the provider.
    std::fs::write(
        agent.join("models.json"),
        json!({
            "providers": {
                "mock": {
                    "api": "anthropic-messages",
                    "baseUrl": "http://127.0.0.1:1",
                    "apiKey": "sk-mock",
                    "models": [
                        {
                            "id": "text-only",
                            "name": "Text Only",
                            "input": ["text"],
                            "contextWindow": 128_000,
                            "maxTokens": 4_096,
                        }
                    ],
                }
            }
        })
        .to_string(),
    )
    .expect("models.json");
    std::fs::write(
        agent.join("settings.json"),
        json!({
            "defaultProvider": "mock",
            "defaultModel": "text-only",
            "modelRoles": { "all": "mock/text-only" },
        })
        .to_string(),
    )
    .expect("settings.json");
    let config = WorkerConfig {
        socket_path: dir.path().join("worker.sock"),
        supervisor_socket_path: std::path::PathBuf::new(),
        token: "token".to_owned(),
        worker_instance_id: String::new(),
        active_session_id: "worker-test".to_owned(),
        agent_dir: agent,
        recovery_journal_path: dir.path().join("recovery.jsonl"),
        script: None,
    };
    let worker = Worker::new(config, None);
    *worker.recovery.lock().unwrap() =
        Some(WorkerRecoveryJournal::open(&dir.path().join("recovery.jsonl")).expect("journal"));
    create(
        &worker,
        json!({ "noSession": true, "cwd": dir.path().join("work") }),
    )
    .await;
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
    let waited = tokio::time::timeout(
        DEADLINE,
        worker.dispatch(
            "prompt_and_wait",
            &json!({
                "message": "look at this",
                "images": [{ "type": "image", "data": png, "mimeType": "image/png" }],
            }),
        ),
    )
    .await;
    let response = waited.expect("prompt_and_wait answers inside its budget -- never silence");
    assert!(!response.success, "the refusal is the answer: {response:?}");
    let error = response.error.as_deref().unwrap_or_default();
    assert!(
        error.contains("could not be resolved to an available, image-capable"),
        "the routing refusal is the answer: {response:?}"
    );
}
