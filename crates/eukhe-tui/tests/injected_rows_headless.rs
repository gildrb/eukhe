//! Headless e2e for the engine continuations: a Director reminder the
//! daemon carries as a hidden custom message shows as one dim
//! `[reminder]` row between the user's prompt and the turn's first step,
//! while the turn streams and after a re-attach rebuilds the transcript
//! from the snapshot. Every frame byte is ASCII.
#![cfg(unix)]

mod supervisor_wire;
use std::io::{BufRead, BufReader};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use supervisor_wire::write_json;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
mod headless;
#[path = "empty_session/snapshot.rs"]
mod snapshot;
use snapshot::Snapshot;

use eukhe_tui::interactive::{
    run_interactive, HeadlessPlan, HeadlessStep, InteractiveOptions, UiMode,
};
use eukhe_tui::screen_mode::ScreenMode;
use serde_json::{json, Value};

const PROMPT: &str = "fix the greeting in hello.rs";
const REMINDER_ROW: &str = "   [reminder] Run the tests before you answer.";
const ANSWER: &str = "Fixed the greeting in src/hello.rs.";

/// The transcript the daemon holds after the turn: the prompt, the
/// Director's hidden reminder, a read, and the answer.
fn transcript() -> Vec<Value> {
    vec![
        json!({ "role": "user", "content": PROMPT, "timestamp": 1 }),
        reminder(),
        assistant(&json!([
            { "type": "thinking", "thinking": "Read the file first." },
            { "type": "text", "text": "Reading the file." },
            { "type": "toolCall", "id": "tc-read", "name": "read", "arguments": { "path": "src/hello.rs" } },
        ])),
        json!({
            "role": "toolResult",
            "toolCallId": "tc-read",
            "toolName": "read",
            "content": [{ "type": "text", "text": "fn greet() {}" }],
            "isError": false,
            "timestamp": 3,
        }),
        assistant(&json!([{ "type": "text", "text": ANSWER }])),
    ]
}

/// The Director's continuation as the daemon's wire carries it.
fn reminder() -> Value {
    json!({
        "role": "custom",
        "customType": "director_continuation",
        "content": "<system-reminder>Run the tests before you answer.</system-reminder>",
        "display": false,
        "details": { "origin": { "kind": "director" } },
        "timestamp": 2,
    })
}

const RULE_HEADER_1: &str =
    "   [rule] no-rubber-stamp - interrupted - where: text - trigger: rubber stamp";
const RULE_HEADER_2: &str =
    "   [rule] evidence - warning - where: tool:write on src/hello.rs - trigger: probably";
const RULE_BODY_1: &str = "Name the invariant replacing the branch.";
const RULE_BODY_2: &str = "Cite the line that proves the claim.";

/// The transcript after a rule violation: the prompt, a hidden digest
/// that must stay hidden, the hidden `ttsr-injection` feedback, and the
/// answer.
fn rule_transcript() -> Vec<Value> {
    vec![
        json!({ "role": "user", "content": PROMPT, "timestamp": 1 }),
        json!({
            "role": "custom",
            "customType": "harness_digest",
            "content": "secret digest",
            "display": false,
            "timestamp": 2,
        }),
        json!({
            "role": "custom",
            "customType": "ttsr-injection",
            "content": concat!(
                "<system-interrupt reason=\"rule_violation\" rule=\"no-rubber-stamp\" ",
                "trigger=\"rubber stamp\" where=\"text\">\n",
                "Output interrupted: violated a user-defined rule. Retry the response.\n\n",
                "Name the invariant replacing the branch.\n",
                "</system-interrupt>\n\n",
                "<system-reminder reason=\"rule_violation\" rule=\"evidence\" ",
                "trigger=\"probably\" where=\"tool:write on src/hello.rs\">\n",
                "A rule judge flagged the preceding output.\n\n",
                "Cite the line that proves the claim.\n",
                "</system-reminder>"
            ),
            "display": false,
            "details": {
                "rules": ["no-rubber-stamp", "evidence"],
                "previous": [],
            },
            "timestamp": 3,
        }),
        assistant(&json!([{ "type": "text", "text": ANSWER }])),
    ]
}

fn assistant(content: &Value) -> Value {
    json!({
        "role": "assistant",
        "content": content,
        "api": "scripted",
        "provider": "scripted",
        "model": "faux-1",
        "usage": {
            "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 0,
            "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 },
        },
        "stopReason": "stop",
        "timestamp": 4,
    })
}

/// Serve one client: `attach` answers with `attach_messages` as the
/// snapshot's transcript, `prompt` streams `live_messages` live.
fn serve(listener: &UnixListener, attach_messages: &[Value], live_messages: &[Value]) {
    listener
        .set_nonblocking(true)
        .expect("nonblocking listener");
    let idle_until = Instant::now() + Duration::from_secs(10);
    let stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= idle_until {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => return,
        }
    };
    stream.set_nonblocking(false).expect("blocking connection");
    let mut writer = stream.try_clone().expect("clone mock socket");
    let mut reader = BufReader::new(stream);
    write_json(&mut writer, &supervisor_wire::hello(json!([])));
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let Ok(envelope) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        let id = envelope.get("id").and_then(Value::as_str).unwrap_or("");
        let command = envelope
            .get("command")
            .and_then(|command| command.get("type"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        match command.as_str() {
            "create" => write_json(
                &mut writer,
                &response(
                    id,
                    "create",
                    &json!({
                        "activeSessionId": "s1",
                        "id": "s1",
                        "sessionId": "sess-1",
                        "sessionFile": "/tmp/sess-1.jsonl",
                    }),
                ),
            ),
            "attach" => write_json(
                &mut writer,
                &response(id, "attach", &attach_data(attach_messages)),
            ),
            "prompt" => {
                write_json(&mut writer, &response(id, "prompt", &json!({})));
                let streamed = if live_messages.is_empty() {
                    transcript()
                } else {
                    live_messages.to_vec()
                };
                stream_turn(&mut writer, &streamed);
            }
            _ => write_json(&mut writer, &response(id, &command, &json!({}))),
        }
    }
}

fn response(id: &str, command: &str, data: &Value) -> Value {
    json!({ "type": "response", "id": id, "command": command, "success": true, "data": data })
}

fn attach_data(messages: &[Value]) -> Value {
    Snapshot {
        messages,
        ..Snapshot::from("injected session")
    }
    .data()
}

/// The turn as live events: every message of `messages` starts and
/// ends, the read runs between them.
fn stream_turn(writer: &mut UnixStream, messages: &[Value]) {
    let event = |payload: Value| json!({ "type": "session_event", "activeSessionId": "s1", "event": payload });
    write_json(writer, &event(json!({ "type": "agent_start" })));
    write_json(writer, &event(json!({ "type": "turn_start" })));
    for message in messages {
        if message["role"] == "toolResult" {
            write_json(
                writer,
                &event(json!({
                    "type": "tool_execution_start",
                    "toolCallId": "tc-read",
                    "toolName": "read",
                    "args": { "path": "src/hello.rs" },
                })),
            );
            write_json(
                writer,
                &event(json!({
                    "type": "tool_execution_end",
                    "toolCallId": "tc-read",
                    "toolName": "read",
                    "result": { "content": message["content"] },
                    "isError": false,
                })),
            );
            continue;
        }
        write_json(
            writer,
            &event(json!({ "type": "message_start", "message": message })),
        );
        write_json(
            writer,
            &event(json!({ "type": "message_end", "message": message })),
        );
    }
    write_json(writer, &event(json!({ "type": "turn_end" })));
    write_json(
        writer,
        &event(json!({ "type": "agent_end", "messages": [] })),
    );
}

fn options(socket: PathBuf) -> InteractiveOptions {
    InteractiveOptions {
        screen_mode: ScreenMode::Fullscreen,
        ..headless::options(socket)
    }
}

fn ctrl_o() -> HeadlessStep {
    HeadlessStep::Key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL))
}

/// Run `steps` against a mock daemon whose snapshot holds
/// `attach_messages` and whose prompt streams `live_messages` (the
/// default transcript when empty); the captured frames.
fn run(
    attach_messages: Vec<Value>,
    live_messages: Vec<Value>,
    steps: Vec<HeadlessStep>,
) -> Vec<String> {
    std::env::remove_var("TMUX");
    let dir = tempfile::TempDir::new().expect("temp dir");
    let socket = dir.path().join("tui.sock");
    let listener = UnixListener::bind(&socket).expect("bind mock socket");
    let handle = std::thread::spawn(move || serve(&listener, &attach_messages, &live_messages));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let plan = HeadlessPlan {
        steps,
        width: 100,
        height: 40,
    };
    let outcome = runtime
        .block_on(run_interactive(options(socket), UiMode::Headless(plan)))
        .expect("interactive run");
    drop(runtime);
    handle.join().expect("mock supervisor finished");
    outcome.frames
}

/// The steps after the turn shows: the answer settles, then each detail
/// level renders once.
fn detail_steps() -> Vec<HeadlessStep> {
    vec![
        HeadlessStep::WaitRender {
            needle: ANSWER.to_string(),
            timeout_ms: 10_000,
        },
        HeadlessStep::WaitMs(100),
        ctrl_o(),
        HeadlessStep::WaitMs(100),
        ctrl_o(),
        HeadlessStep::WaitMs(100),
    ]
}

/// The reminder row sits alone between the prompt and the first step,
/// one blank row on each side, in every frame that shows the answer.
fn assert_reminder_row(frames: &[String]) {
    let shown: Vec<&String> = frames
        .iter()
        .filter(|frame| frame.contains(ANSWER))
        .collect();
    assert!(shown.len() >= 3, "every detail level rendered: {frames:#?}");
    for frame in shown {
        let rows: Vec<&str> = frame.lines().map(str::trim_end).collect();
        let at = rows
            .iter()
            .position(|row| *row == REMINDER_ROW)
            .unwrap_or_else(|| panic!("the reminder row shows:\n{frame}"));
        assert!(
            rows[at - 2].contains(PROMPT) && rows[at - 1].is_empty() && rows[at + 1].is_empty(),
            "a blank row on each side, the prompt above:\n{frame}"
        );
        assert!(
            rows.get(at + 2).is_some_and(|row| !row.is_empty()),
            "the first step follows:\n{frame}"
        );
        assert_eq!(frame.matches("[reminder]").count(), 1, "{frame}");
        assert!(!frame.contains("system-reminder"), "{frame}");
    }
    for (index, frame) in frames.iter().enumerate() {
        assert!(frame.is_ascii(), "frame {index} is ASCII:\n{frame}");
    }
}

#[test]
fn a_director_reminder_shows_live() {
    let mut steps = vec![
        HeadlessStep::WaitMs(200),
        HeadlessStep::Submit(PROMPT.to_string()),
        HeadlessStep::WaitIdle { timeout_ms: 10_000 },
    ];
    steps.extend(detail_steps());
    assert_reminder_row(&run(Vec::new(), Vec::new(), steps));
}

#[test]
fn a_director_reminder_shows_after_reattach() {
    assert_reminder_row(&run(transcript(), Vec::new(), detail_steps()));
}

/// Both matched rules show as attributed rows in every frame, hidden
/// bookkeeping stays hidden, and the feedback bodies appear only at
/// `all`.
fn assert_rule_rows(frames: &[String]) {
    let shown: Vec<&String> = frames
        .iter()
        .filter(|frame| frame.contains(ANSWER))
        .collect();
    assert!(shown.len() >= 3, "every detail level rendered: {frames:#?}");
    for frame in &shown {
        assert_eq!(frame.matches(RULE_HEADER_1).count(), 1, "{frame}");
        assert_eq!(frame.matches(RULE_HEADER_2).count(), 1, "{frame}");
        assert!(!frame.contains("secret digest"), "{frame}");
        assert!(!frame.contains("harness_digest"), "{frame}");
        assert!(!frame.contains("system-interrupt"), "{frame}");
        assert!(!frame.contains("system-reminder"), "{frame}");
    }
    let (last, earlier) = shown.split_last().expect("shown frames");
    for frame in earlier {
        assert!(!frame.contains(RULE_BODY_1), "{frame}");
        assert!(!frame.contains(RULE_BODY_2), "{frame}");
    }
    for body in [RULE_BODY_1, RULE_BODY_2] {
        assert!(
            last.lines().any(|row| row.trim_end().contains(body)),
            "body at all:\n{last}"
        );
        assert!(
            last.lines()
                .filter(|row| row.contains(body))
                .all(|row| row.starts_with("   | ")),
            "body behind the quote bar:\n{last}"
        );
    }
    for (index, frame) in frames.iter().enumerate() {
        assert!(frame.is_ascii(), "frame {index} is ASCII:\n{frame}");
    }
}

#[test]
fn rule_injection_shows_live() {
    let mut steps = vec![
        HeadlessStep::WaitMs(200),
        HeadlessStep::Submit(PROMPT.to_string()),
        HeadlessStep::WaitIdle { timeout_ms: 10_000 },
    ];
    steps.extend(detail_steps());
    assert_rule_rows(&run(Vec::new(), rule_transcript(), steps));
}

#[test]
fn rule_injection_shows_after_reattach() {
    assert_rule_rows(&run(rule_transcript(), Vec::new(), detail_steps()));
}
