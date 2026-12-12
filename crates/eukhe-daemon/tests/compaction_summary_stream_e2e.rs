//! End-to-end verifier for the live `compaction_summary_delta` broadcast
//! (the operator's "stream the compacted summary" feature): a forced
//! threshold auto-compaction at the daemon worker must forward the
//! summarizer's streamed text chunks to the attached clients as
//! `compaction_summary_delta` session events, in generation order, strictly
//! between the owning `compaction_start` and the settling `compaction_end`
//! — and the frames stay ephemeral: the durable session file never records
//! them, and the settled end's result carries the same text the deltas
//! streamed (the streamed block resolves into the final summary entry).
// Pedantic-gate dispositions (fleet-uniform ruling; see this lane's PR for
// the full rationale).
// Stack-resident futures by design on the daemon's hot paths; boxing the
// call sites for a lint tick is a perf regression with zero correctness gain.
#![allow(clippy::large_futures)]
// 64-bit-only targets; the narrowing casts sit at OS boundaries
// (pid/fd/time/size) where the values are bounded by the kernel - the
// dead-guard expect()s would add panic paths where silent wrap was
// deliberate.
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
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

#[path = "support/supervisor.rs"]
mod supervisor;
use supervisor::spawn_supervisor;

// The durable session storage reader the CLI e2e suites share.
#[path = "../../eukhe-cli/tests/support/durable_store.rs"]
mod durable_store;

/// The scripted summary the mock's summarizer streams, chunk by chunk.
const SUMMARY_CHUNKS: [&str; 4] = [
    "The session covered the fleet work: ",
    "one compaction summary, ",
    "streamed live to the attached clients ",
    "as it generated.",
];
const FULL_SUMMARY: &str = "The session covered the fleet work: one compaction summary, streamed live to the attached clients as it generated.";

/// An OpenAI-compatible SSE mock: turn requests answer with the fixed
/// reply; the compaction summarizer request streams the scripted summary
/// in multiple content chunks (the live delta source). The per-request
/// usage list makes the second turn's usage cross the compaction
/// threshold (`127_910` tokens against a 500-token headroom).
struct CompactionMock {
    requests: Arc<Mutex<Vec<Value>>>,
    port: u16,
}

impl CompactionMock {
    fn start() -> CompactionMock {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock");
        let port = listener.local_addr().expect("mock addr").port();
        let requests_for_thread = Arc::clone(&requests);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let requests = Arc::clone(&requests_for_thread);
                std::thread::spawn(move || {
                    let _ = serve(stream, &requests);
                });
            }
        });
        CompactionMock { requests, port }
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }
}

#[path = "support/completion.rs"]
mod completion;
use completion::{chunk, small_usage};
#[path = "support/threshold.rs"]
mod threshold;
use threshold::{crossing_usage, is_summarizer_request};

fn serve(mut stream: TcpStream, requests: &Arc<Mutex<Vec<Value>>>) -> std::io::Result<()> {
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
    // Only the completion calls (POST) are the daemon's: anything else on
    // the port (a localhost port scanner's `GET /v1/models`) is answered
    // 404 and never recorded.
    if !head.starts_with("POST ") {
        return stream.write_all(
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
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
    let mut payload = String::new();
    if is_summarizer_request(&body) {
        // The summarizer request streams the scripted summary one content
        // chunk at a time: the daemon forwards each as one
        // `compaction_summary_delta` in generation order.
        for piece in SUMMARY_CHUNKS {
            let _ = write!(
                payload,
                "data: {}\n\n",
                chunk(
                    &json!({"role": "assistant", "content": piece}),
                    None,
                    &Value::Null
                )
            );
        }
        let _ = write!(
            payload,
            "data: {}\n\n",
            chunk(&json!({}), Some("stop"), &small_usage())
        );
        payload.push_str("data: [DONE]\n\n");
    } else {
        // Turn 2 (the crossing turn) reports the over-threshold usage;
        // every other request reports the small usage so the session
        // does not re-cross.
        let usage = if index == 1 {
            crossing_usage()
        } else {
            small_usage()
        };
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
            let _ = write!(payload, "data: {data}\n\n");
        }
        payload.push_str("data: [DONE]\n\n");
    }
    stream.write_all(
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{payload}"
        )
        .as_bytes(),
    )
}

#[path = "support/event_client.rs"]
mod event_client;
type Client = event_client::Client<30, 60>;

/// A threshold auto-compaction at the worker streams its summarizer
/// deltas to the attached clients: the `compaction_summary_delta` frames
/// arrive in generation order between the owning `compaction_start` and
/// the settling `compaction_end`, concatenate to the summary the settled
/// end carries, and never persist to the session file (the streamed block
/// is ephemeral; the durable row is the end's entry).
#[test]
fn threshold_compaction_streams_summary_deltas_to_attached_clients() {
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
    // A tiny reserve: pi-durable's blocking threshold sits at `127_500` on
    // the 128k window, so the `127_910` crossing fires before the next
    // request. A tiny keep-recent budget keeps the seeded turns
    // summarizable.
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

    // The crossing turn reports `127_910` tokens (over the 500-token
    // headroom). Its user message is big on purpose (harmless for the
    // cut).
    client.wire.send_command(
        "p2",
        &json!({"type": "prompt_and_wait", "activeSessionId": session_id, "message": format!("crossing turn {}", "x".repeat(4_000))}),
    );
    let crossed = client.request("p2");
    assert_eq!(
        crossed["success"], true,
        "crossing prompt failed: {crossed}"
    );
    // pi-durable checks the threshold before each request, not at the
    // settled crossing turn: the next prompt's preparation fires the
    // blocking compaction, and the mock streams the summarizer summary
    // chunk by chunk (pi-durable makes no separate turn-prefix call).
    client.wire.send_command(
        "p3",
        &json!({"type": "prompt_and_wait", "activeSessionId": session_id, "message": "compacting turn"}),
    );
    let compacting = client.request("p3");
    assert_eq!(
        compacting["success"], true,
        "compacting prompt failed: {compacting}"
    );
    let summarizer_index = 2; // turn 1, turn 2, then turn 3's compaction summarizer
    assert!(
        mock.requests
            .lock()
            .expect("mock lock")
            .get(summarizer_index)
            .is_some_and(is_summarizer_request),
        "the compaction summarizer request never arrived"
    );
    client.drain_for(Duration::from_millis(500));

    // The run's event family: the loader's start, the streamed deltas in
    // generation order, and the settling end whose result resolves the
    // streamed block.
    let start_index = client
        .events
        .iter()
        .position(|event| event["type"] == "compaction_start" && event["reason"] == "threshold")
        .expect("the threshold compaction_start broadcast");
    let end_index = client
        .events
        .iter()
        .position(|event| event["type"] == "compaction_end" && event["reason"] == "threshold")
        .unwrap_or_else(|| {
            panic!(
                "the threshold compaction_end broadcast; events: {:#?}",
                client.events
            )
        });
    let delta_indexes: Vec<usize> = client
        .events
        .iter()
        .enumerate()
        .filter_map(|(index, event)| (event["type"] == "compaction_summary_delta").then_some(index))
        .collect();
    assert!(
        !delta_indexes.is_empty(),
        "the compaction streamed at least one summary delta: {:#?}",
        client.events
    );
    assert!(
        delta_indexes.iter().all(|index| *index > start_index && *index < end_index),
        "every delta lives between the start and the settling end: {delta_indexes:?} in {start_index}..{end_index}"
    );
    // The deltas arrive in generation order and concatenate to the full
    // scripted summary (the live block the expanded TUI renders).
    let deltas: Vec<&str> = delta_indexes
        .iter()
        .map(|index| client.events[*index]["delta"].as_str().expect("delta text"))
        .collect();
    assert_eq!(deltas, SUMMARY_CHUNKS.to_vec(), "generation order holds");
    let streamed = deltas.concat();
    assert_eq!(streamed, FULL_SUMMARY);
    // The settled end carries the same text: the streamed block resolves
    // into the final summary entry (the end's result is the summary's
    // only durable source).
    let end_event = client.events[end_index].clone();
    assert_eq!(
        end_event["result"]["summary"]
            .as_str()
            .expect("result summary"),
        FULL_SUMMARY
    );

    // The delta frames are ephemeral: the durable session carries the
    // compaction entry but never a delta frame.
    let dirs = durable_store::session_dirs(&session_dir);
    assert_eq!(dirs.len(), 1, "one session storage: {dirs:?}");
    let stored = durable_store::read_transcript(&dirs[0]);
    let compactions = stored.of_kind("pi.compaction");
    assert_eq!(compactions.len(), 1, "the durable compaction entry");
    let persisted = serde_json::to_string(&stored.entries).expect("serialize entries");
    assert!(
        !persisted.contains("compaction_summary_delta"),
        "the streamed deltas never persist: {persisted}"
    );
    assert!(
        serde_json::to_string(compactions[0])
            .expect("serialize compaction")
            .contains(FULL_SUMMARY),
        "the durable compaction entry carries the summary"
    );
}
