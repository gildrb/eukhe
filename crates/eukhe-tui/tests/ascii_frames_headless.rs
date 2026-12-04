//! Headless e2e for the ASCII-only CLI: a chat turn with thinking,
//! markdown, a successful tool run, and a failing tool run renders every
//! captured frame (history rows plus the live area, at every detail
//! level) as ASCII when the daemon's content is ASCII. Everything eukhe
//! draws itself (chrome, cards, borders, spinners, hints, the dock) comes
//! from the ASCII glyph table. The fullscreen run renders the same turn
//! as screen-sized frames and scrolls its transcript window.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use eukhe_tui::interactive::{
    run_interactive, HeadlessPlan, HeadlessStep, InteractiveOptions, ModelSelection,
    SessionSelection, UiMode,
};
use eukhe_tui::screen_mode::ScreenMode;
use serde_json::{json, Value};

/// The assistant's final markdown: every block kind the transcript
/// renderer draws chrome for.
const ANSWER: &str = "## Result\n\n\
    The listing worked; the read failed.\n\n\
    - first item\n- second item\n  1. nested\n\n\
    > a quoted line\n\n\
    ```rust\nfn main() {}\n```\n\n\
    | Task | State |\n| --- | --- |\n| list | done |\n| read | failed |\n\n\
    ---\n\n\
    See the [docs](https://example.com/docs).";

struct MockSupervisor {
    listener: UnixListener,
}

impl MockSupervisor {
    fn bind(socket: &std::path::Path) -> Self {
        MockSupervisor {
            listener: UnixListener::bind(socket).expect("bind mock socket"),
        }
    }

    /// Serve one client connection until it closes (bounded accept, so
    /// the plan teardown join always finishes).
    fn serve(self) {
        self.listener
            .set_nonblocking(true)
            .expect("nonblocking mock listener");
        let idle_until = Instant::now() + Duration::from_secs(10);
        let (stream, _) = loop {
            match self.listener.accept() {
                Ok(accepted) => break accepted,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    if Instant::now() >= idle_until {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => return,
            }
        };
        stream
            .set_nonblocking(false)
            .expect("blocking mock connection");
        let mut writer = stream.try_clone().expect("clone mock socket");
        let mut reader = BufReader::new(stream);
        write_json(
            &mut writer,
            &json!({
                "type": "daemon_hello",
                "protocol": { "name": "eukhe.daemon", "version": 7 },
                "serverCapabilities": [],
                "clientId": "mock",
            }),
        );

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
            let command = envelope.get("command").cloned().unwrap_or(Value::Null);
            let command_type = command
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            match command_type.as_str() {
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
                "attach" => write_json(&mut writer, &response(id, "attach", &attach_data())),
                "prompt" => {
                    write_json(&mut writer, &response(id, "prompt", &json!({})));
                    stream_turn(&mut writer);
                }
                _ => write_json(&mut writer, &response(id, &command_type, &json!({}))),
            }
        }
    }
}

fn response(id: &str, command: &str, data: &Value) -> Value {
    json!({
        "type": "response",
        "id": id,
        "command": command,
        "success": true,
        "data": data,
    })
}

fn write_json(writer: &mut UnixStream, value: &Value) {
    let mut line = serde_json::to_string(value).expect("serialize mock frame");
    line.push('\n');
    writer.write_all(line.as_bytes()).expect("write mock frame");
    writer.flush().expect("flush mock frame");
}

/// An idle, empty session (the new-chat splash renders).
fn attach_data() -> Value {
    json!({
        "protocol": { "name": "eukhe.daemon", "version": 7 },
        "activeSessionId": "s1",
        "snapshot": {
            "activeSessionId": "s1",
            "summary": { "id": "s1", "cwd": "/tmp" },
            "state": {
                "activeSessionId": "s1",
                "cwd": "/tmp",
                "sessionId": "sess-1",
                "sessionName": "ascii session",
                "model": null,
                "isStreaming": false,
                "isCompacting": false,
                "sessionActions": { "queuedCount": 0, "steering": [], "followUps": [] },
            },
            "messages": [],
            "lastEventSequence": 0,
            "lastEventCursor": null,
        },
        "client": { "id": "mock", "capabilities": [] },
        "lastEventSequence": 0,
        "lastEventCursor": null,
    })
}

fn tool_calls() -> Value {
    json!([
        { "type": "toolCall", "id": "tc-ls", "name": "bash", "arguments": { "script": "ls -la" } },
        { "type": "toolCall", "id": "tc-read", "name": "read", "arguments": { "path": "/tmp/missing.txt" } },
    ])
}

/// A streamed assistant message carrying `content`.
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
        "timestamp": 1,
    })
}

/// One scripted turn: thinking, streamed text with two tool calls, a
/// streamed successful bash run, a failing read, and the final answer.
// One flat scripted event sequence: splitting it would scatter the
// turn's order across helpers.
#[allow(clippy::too_many_lines)]
fn stream_turn(writer: &mut UnixStream) {
    let event = |payload: Value| json!({ "type": "session_event", "activeSessionId": "s1", "event": payload });
    let mut first = vec![
        json!({ "type": "thinking", "thinking": "Plan: list the directory, then read the file." }),
        json!({ "type": "text", "text": "Checking the directory." }),
    ];
    first.extend(tool_calls().as_array().expect("tool calls").iter().cloned());
    let first = Value::Array(first);
    write_json(writer, &event(json!({ "type": "agent_start" })));
    write_json(writer, &event(json!({ "type": "turn_start" })));
    write_json(
        writer,
        &event(json!({
            "type": "message_start",
            "message": { "role": "user", "content": "list and read", "timestamp": 1 },
        })),
    );
    write_json(
        writer,
        &event(json!({
            "type": "message_start",
            "message": assistant(&json!([{ "type": "text", "text": "" }])),
            "assistantMessageEvent": { "type": "start" },
        })),
    );
    write_json(
        writer,
        &event(json!({
            "type": "message_update",
            "message": assistant(&first),
            "assistantMessageEvent": { "type": "text_delta", "delta": "Checking the directory." },
        })),
    );
    write_json(
        writer,
        &event(json!({
            "type": "message_end",
            "message": assistant(&first),
        })),
    );
    write_json(
        writer,
        &event(json!({
            "type": "tool_execution_start",
            "toolCallId": "tc-ls",
            "toolName": "bash",
            "args": { "script": "ls -la" },
        })),
    );
    write_json(
        writer,
        &event(json!({
            "type": "tool_execution_update",
            "toolCallId": "tc-ls",
            "toolName": "bash",
            "args": { "script": "ls -la" },
            "partialResult": { "content": [{ "type": "text", "text": "total 8\n" }] },
        })),
    );
    write_json(
        writer,
        &event(json!({
            "type": "tool_execution_end",
            "toolCallId": "tc-ls",
            "toolName": "bash",
            "result": {
                "content": [{
                    "type": "text",
                    "text": "total 8\ndrwxr-xr-x 2 user user 4096 Jan 1 00:00 .\n-rw-r--r-- 1 user user  12 Jan 1 00:00 notes.txt\nlisting output done",
                }],
            },
            "isError": false,
        })),
    );
    write_json(
        writer,
        &event(json!({
            "type": "tool_execution_start",
            "toolCallId": "tc-read",
            "toolName": "read",
            "args": { "path": "/tmp/missing.txt" },
        })),
    );
    write_json(
        writer,
        &event(json!({
            "type": "tool_execution_end",
            "toolCallId": "tc-read",
            "toolName": "read",
            "result": {
                "content": [{ "type": "text", "text": "ENOENT: no such file or directory, open '/tmp/missing.txt'" }],
            },
            "isError": true,
        })),
    );
    let answer = json!([{ "type": "text", "text": ANSWER }]);
    write_json(
        writer,
        &event(json!({
            "type": "message_start",
            "message": assistant(&json!([{ "type": "text", "text": "" }])),
            "assistantMessageEvent": { "type": "start" },
        })),
    );
    write_json(
        writer,
        &event(json!({
            "type": "message_end",
            "message": assistant(&answer),
        })),
    );
    write_json(writer, &event(json!({ "type": "turn_end" })));
    write_json(
        writer,
        &event(json!({ "type": "agent_end", "messages": [] })),
    );
}

fn options(socket: PathBuf, screen_mode: ScreenMode) -> InteractiveOptions {
    InteractiveOptions {
        budget: None,
        models: None,
        socket_path: socket,
        cwd: PathBuf::from("/tmp"),
        session_dir: None,
        script_path: None,
        model_selection: ModelSelection::default(),
        model_catalog: Vec::new(),
        model_configured_providers: std::collections::HashSet::default(),
        model_recent_models: Vec::new(),
        default_thinking_level: None,
        no_session: false,
        session: SessionSelection::New,
        initial_message: None,
        show_images: true,
        screen_mode,
        layout: eukhe_tui::studio::Layout::Terminal,
        theme: "forge".to_string(),
        code_block_indent: "  ".to_string(),
        tree_filter_mode: String::new(),
        branch_summary_skip_prompt: false,
        version: "0.0.0".to_string(),
        client_auth: None,
        provider_auth: None,
        keybindings: eukhe_tui::keybindings::KeybindingsManager::new(),
        session_rlm_depth: None,
        prompt_stash: std::sync::Arc::default(),
        session_has_children: false,
        restore_dock_focus: false,
        client_settings: None,
        dictation: None,
        daemon_launcher: None,
        restart: None,
    }
}

fn ctrl_o() -> HeadlessStep {
    HeadlessStep::Key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL))
}

/// The turn: the slash popup, the tool turn, then every detail level.
fn turn_steps() -> Vec<HeadlessStep> {
    vec![
        HeadlessStep::WaitMs(200),
        // The slash menu's popup draws its own chrome.
        HeadlessStep::Type("/".to_string()),
        HeadlessStep::SettleIdle,
        HeadlessStep::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
        HeadlessStep::Submit("list and read".to_string()),
        HeadlessStep::WaitIdle { timeout_ms: 10_000 },
        HeadlessStep::WaitRender {
            needle: "See the docs".to_string(),
            timeout_ms: 10_000,
        },
        // Walk every detail level: the expanded cards draw the tool
        // output and the thinking block.
        ctrl_o(),
        HeadlessStep::WaitMs(100),
        ctrl_o(),
        HeadlessStep::WaitMs(100),
        ctrl_o(),
        HeadlessStep::WaitMs(100),
    ]
}

/// Run `steps` against the mock supervisor's tool turn; the captured
/// frames.
fn run_turn(screen_mode: ScreenMode, steps: Vec<HeadlessStep>, height: u16) -> Vec<String> {
    // The ambient TMUX variable adds a startup notice to the
    // transcript; scrub it so the run is the same inside tmux and out.
    std::env::remove_var("TMUX");
    let dir = tempfile::TempDir::new().expect("temp dir");
    let socket = dir.path().join("tui.sock");
    let supervisor = MockSupervisor::bind(&socket);
    let handle = std::thread::spawn(move || supervisor.serve());
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let plan = HeadlessPlan {
        steps,
        width: 100,
        height,
    };
    let outcome = runtime
        .block_on(run_interactive(
            options(socket, screen_mode),
            UiMode::Headless(plan),
        ))
        .expect("interactive run");
    drop(runtime);
    handle.join().expect("mock supervisor finished");
    outcome.frames
}

/// The turn's content rendered, and every frame byte is ASCII.
fn assert_ascii_turn(frames: &[String]) {
    let all = frames.join("\n---frame---\n");
    for needle in [
        "list and read",
        "ok bash  ls -la - 4 lines",
        "ENOENT",
        "See the docs",
    ] {
        assert!(all.contains(needle), "the turn rendered {needle:?}:\n{all}");
    }
    let offenders: Vec<String> = frames
        .iter()
        .enumerate()
        .flat_map(|(index, frame)| {
            frame
                .lines()
                .filter(|line| !line.is_ascii())
                .map(move |line| format!("frame {index}: {line:?}"))
        })
        .collect();
    assert!(
        offenders.is_empty(),
        "every frame byte is ASCII; non-ASCII rows:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn a_tool_turn_renders_only_ascii_frames() {
    assert_ascii_turn(&run_turn(ScreenMode::Inline, turn_steps(), 40));
}

#[test]
fn a_fullscreen_tool_turn_fills_the_screen_and_scrolls() {
    // The dense transcript (one-row tool cards, no block spacers) must
    // still overflow the screen for the scroll checks.
    const HEIGHT: u16 = 18;
    const MORE_BELOW: &str = "more below - Ctrl+End to follow";
    let key = |code, modifiers| HeadlessStep::Key(KeyEvent::new(code, modifiers));
    let mut steps = turn_steps();
    steps.extend([
        key(KeyCode::PageUp, KeyModifiers::NONE),
        HeadlessStep::WaitRender {
            needle: MORE_BELOW.to_string(),
            timeout_ms: 10_000,
        },
        key(KeyCode::Home, KeyModifiers::CONTROL),
        HeadlessStep::WaitMs(100),
    ]);
    // Page through the whole transcript: every row passes the window.
    for _ in 0..8 {
        steps.push(key(KeyCode::PageDown, KeyModifiers::NONE));
        steps.push(HeadlessStep::WaitMs(50));
    }
    steps.extend([
        key(KeyCode::End, KeyModifiers::CONTROL),
        HeadlessStep::WaitGone {
            needle: MORE_BELOW.to_string(),
            timeout_ms: 10_000,
        },
    ]);
    let frames = run_turn(ScreenMode::Fullscreen, steps, HEIGHT);
    assert_ascii_turn(&frames);
    for (index, frame) in frames.iter().enumerate() {
        assert_eq!(
            frame.split('\n').count(),
            usize::from(HEIGHT),
            "frame {index} fills the screen:\n{frame}"
        );
    }
    let scrolled: Vec<&String> = frames
        .iter()
        .filter(|frame| frame.contains(MORE_BELOW))
        .collect();
    assert!(
        scrolled.len() >= 2,
        "PageUp and Ctrl+Home each showed a scrolled window"
    );
    assert!(
        scrolled.iter().all(|frame| !frame.contains("See the docs")),
        "the scrolled windows sit above the answer's last row"
    );
    let last = frames.last().expect("frames");
    assert!(
        last.contains("See the docs") && !last.contains(MORE_BELOW),
        "Ctrl+End follows the bottom again:\n{last}"
    );
}
