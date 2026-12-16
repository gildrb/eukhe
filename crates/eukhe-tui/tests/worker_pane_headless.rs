//! Headless e2e for the worker pane (docs/interface.md, "Worker pane"):
//! main's roster row lists a running worker, the client watch-attaches it
//! on the same connection and shows its stream beside main's chat (the
//! forwarded context row with the user's words, the streamed text, the
//! running tool); Shift+Alt+W opens the full view and Esc returns; Esc Esc
//! pauses the worker (`pause_workers`), the pane and the pinned block say
//! `paused`; Alt+W hides the pane.
#![cfg(unix)]
// - the futures are bounded by the surface's lifetime; boxing them would
//   add an allocation to the steady-state loop.
#![allow(clippy::large_futures)]

mod commands;
mod supervisor_wire;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use supervisor_wire::write_json;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
mod headless;

use eukhe_tui::interactive::{
    run_interactive, HeadlessPlan, HeadlessStep, InteractiveOptions, SessionSelection, UiMode,
};
use serde_json::{json, Value};

fn worker_row(state: &str) -> Value {
    json!({ "activeSessionId": "w1", "sessionId": "w-sess", "name": "worker", "state": state })
}

/// Main's row (listing its worker in `state`), then the worker's own row.
fn roster(state: &str) -> Value {
    json!([
        {
            "agentId": "s1",
            "status": "idle",
            "summary": {
                "sessionId": "sess-1",
                "activeSessionId": "s1",
                "sessionName": "lead",
                "runtimeKind": "top-level",
                "workers": [worker_row(state)],
            },
        },
        {
            "agentId": "w1",
            "status": if state == "running" { "running" } else { "idle" },
            "summary": {
                "sessionId": "w-sess",
                "activeSessionId": "w1",
                "sessionName": "worker",
                "runtimeKind": "subagent",
                "rlmChildId": "sub-w1",
                "rlmDepth": 1,
                "parentActiveSessionId": "s1",
                "parentSessionId": "sess-1",
                "isStreaming": state == "running",
                "isPaused": state == "paused",
            },
        },
    ])
}

fn attach_data(id: &str, session: &str, messages: &Value) -> Value {
    json!({
        "protocol": { "name": "eukhe.daemon", "version": 7 },
        "activeSessionId": id,
        "snapshot": {
            "activeSessionId": id,
            "summary": { "id": id, "cwd": "/tmp" },
            "state": {
                "activeSessionId": id,
                "cwd": "/tmp",
                "sessionId": session,
                "model": "faux-1",
                "isStreaming": id == "w1",
                "isCompacting": false,
                "sessionActions": { "queuedCount": 0, "steering": [], "followUps": [] },
            },
            "messages": messages,
            "lastEventSequence": 2,
            "lastEventCursor": null,
        },
        "client": { "id": "mock", "capabilities": [] },
        "lastEventSequence": 2,
        "lastEventCursor": null,
    })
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
        "stopReason": "toolUse",
        "timestamp": 3,
    })
}

/// The worker's live stream after the watch attach: a replayed frame the
/// snapshot holds, the forwarded context row, the streamed text, the
/// running tool.
fn stream_worker(writer: &mut UnixStream) {
    let event = |sequence: u64, payload: Value| json!({ "type": "session_event", "activeSessionId": "w1", "event": payload, "meta": { "sequence": sequence } });
    let frames = [
        event(
            2,
            json!({ "type": "message_start", "message": { "role": "user", "content": "replayed prompt", "timestamp": 1 } }),
        ),
        event(
            3,
            json!({
                "type": "message_start",
                "message": {
                    "role": "custom",
                    "customType": "agent_message",
                    "content": "[context from user via main]\n\nuse the v2 api",
                    "display": true,
                    "details": {
                        "deliveryKind": "context",
                        "userMessages": ["use the v2 api"],
                        "note": "asked mid-run",
                        "from": { "sessionName": "lead" },
                    },
                    "timestamp": 2,
                },
            }),
        ),
        event(
            4,
            json!({
                "type": "message_start",
                "message": assistant(&json!([{ "type": "text", "text": "Folding in the context" }])),
                "assistantMessageEvent": { "type": "start" },
            }),
        ),
        event(
            5,
            json!({
                "type": "message_end",
                "message": assistant(&json!([
                    { "type": "text", "text": "Folding in the context" },
                    { "type": "toolCall", "id": "t1", "name": "read", "arguments": { "path": "src/api.rs" } },
                ])),
            }),
        ),
        event(
            6,
            json!({ "type": "tool_execution_start", "toolCallId": "t1", "toolName": "read", "args": { "path": "src/api.rs" } }),
        ),
    ];
    for frame in &frames {
        write_json(writer, frame);
    }
}

/// Serve one connection; answers what the client asked, in order, as
/// `type` or `type:activeSessionId:clientKind`.
fn serve(listener: &UnixListener) -> Vec<String> {
    let (stream, _) = listener.accept().expect("accept");
    let mut writer = stream.try_clone().expect("clone mock socket");
    write_json(&mut writer, &supervisor_wire::hello(json!([])));
    let mut asked = Vec::new();
    for request in commands::read(stream) {
        let (id, command_type, command) = request.parts();
        let target = command["activeSessionId"].as_str().unwrap_or_default();
        let data = match (command_type, target) {
            ("attach", "w1") => {
                asked.push(format!(
                    "attach:w1:{}",
                    command["clientKind"].as_str().unwrap_or("interactive")
                ));
                attach_data(
                    "w1",
                    "w-sess",
                    &json!([{ "role": "user", "content": "replayed prompt", "timestamp": 1 }]),
                )
            }
            ("attach", "s2") => attach_data(
                "s2",
                "sess-2",
                &json!([{ "role": "user", "content": "new session hello", "timestamp": 1 }]),
            ),
            ("attach", _) => attach_data(
                "s1",
                "sess-1",
                &json!([{ "role": "user", "content": "hello main", "timestamp": 1 }]),
            ),
            ("create", _) => json!({ "activeSessionId": "s2" }),
            ("roster_subscribe", _) => json!({ "roster": roster("running") }),
            ("pause_workers", _) => {
                asked.push(format!("pause_workers:{target}"));
                json!({ "workers": [worker_row("paused")] })
            }
            _ => json!({}),
        };
        write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": command_type,
                "success": true,
                "data": data,
            }),
        );
        match (command_type, target) {
            ("attach", "w1") => stream_worker(&mut writer),
            ("pause_workers", _) => write_json(
                &mut writer,
                &json!({ "type": "roster_update", "changed": roster("paused"), "removed": [] }),
            ),
            _ => {}
        }
    }
    asked
}

fn options(socket: PathBuf) -> InteractiveOptions {
    InteractiveOptions {
        session: SessionSelection::Attach("s1".to_string()),
        screen_mode: eukhe_tui::screen_mode::ScreenMode::Fullscreen,
        ..headless::options(socket)
    }
}

fn key(code: KeyCode, modifiers: KeyModifiers) -> HeadlessStep {
    HeadlessStep::Key(KeyEvent::new(code, modifiers))
}

fn wait(needle: &str) -> HeadlessStep {
    HeadlessStep::WaitRender {
        needle: needle.to_string(),
        timeout_ms: 10_000,
    }
}

/// Run one headless plan against a mock supervisor and assert every render
/// condition held. Shared by the tests so timeout checking has one owner.
fn run_headless(dir: &tempfile::TempDir, plan: HeadlessPlan) -> (Vec<String>, Vec<String>) {
    let socket = dir.path().join("tui.sock");
    let listener = UnixListener::bind(&socket).expect("bind mock socket");
    let handle = std::thread::spawn(move || serve(&listener));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let frames = runtime
        .block_on(run_interactive(options(socket), UiMode::Headless(plan)))
        .expect("interactive run")
        .frames;
    let asked = handle.join().expect("mock supervisor finished");
    assert!(
        frames
            .iter()
            .all(|frame| !frame.contains("timed out waiting")),
        "every render condition held:\n{}",
        frames.join("\n---frame---\n")
    );
    (frames, asked)
}

#[test]
fn the_worker_pane_shows_the_stream_and_esc_esc_pauses_the_worker() {
    std::env::remove_var("TMUX");
    let dir = tempfile::TempDir::new().expect("temp dir");
    let plan = HeadlessPlan {
        steps: vec![
            wait("hello main"),
            // The pane splits to the right of main's chat (160 columns).
            wait("| worker - running"),
            wait("Context from you"),
            wait("use the v2 api"),
            wait("[note from main] asked mid-run"),
            wait("Folding in the context"),
            wait("read  src/api.rs"),
            // The full view, and Esc back to the split.
            key(KeyCode::Char('W'), KeyModifiers::SHIFT | KeyModifiers::ALT),
            wait("Esc: back"),
            key(KeyCode::Esc, KeyModifiers::NONE),
            HeadlessStep::WaitGone {
                needle: "Esc: back".to_string(),
                timeout_ms: 10_000,
            },
            // Esc Esc while the worker runs: pause.
            key(KeyCode::Esc, KeyModifiers::NONE),
            key(KeyCode::Esc, KeyModifiers::NONE),
            wait("| worker - paused"),
            wait("1 paused"),
            // Alt+W hides the pane.
            key(KeyCode::Char('w'), KeyModifiers::ALT),
            HeadlessStep::WaitGone {
                needle: "| worker - paused".to_string(),
                timeout_ms: 10_000,
            },
        ],
        width: 160,
        height: 40,
    };
    let (frames, asked) = run_headless(&dir, plan);
    assert_eq!(
        asked,
        vec![
            "attach:w1:watch".to_string(),
            "pause_workers:s1".to_string()
        ]
    );
    let shown = frames
        .iter()
        .find(|frame| frame.contains("Folding in the context"))
        .expect("a frame with the worker's text");
    assert_eq!(
        shown.matches("replayed prompt").count(),
        1,
        "the replayed frame the snapshot holds shows once:\n{shown}"
    );
}

/// `/tty` keeps the chat visible, routes keys only while focused, expands to
/// the full transcript and back, and F12 force-kills the child's process
/// group and removes the pane.
#[test]
fn the_tty_pane_keeps_chat_visible_routes_keys_and_f12_kills() {
    std::env::remove_var("TMUX");
    std::env::set_var("EUKHE_PTY_HELPER", env!("CARGO_BIN_EXE_eukhe-tui-replay"));
    let dir = tempfile::TempDir::new().expect("temp dir");
    let pid_path = dir.path().join("tty-child.pid");
    let command = format!(
        "/tty echo $$ > '{}'; printf 'tty-ready\\n'; while read line; do printf 'got:%s\\n' \"$line\"; done",
        pid_path.display()
    );
    let plan = HeadlessPlan {
        steps: vec![
            wait("hello main"),
            HeadlessStep::Submit(command),
            wait("tty-ready"),
            wait("hello main"),
            HeadlessStep::Type("ping".to_string()),
            key(KeyCode::Enter, KeyModifiers::NONE),
            wait("got:ping"),
            key(KeyCode::Char('t'), KeyModifiers::ALT),
            HeadlessStep::Type("chat-draft".to_string()),
            wait("chat-draft"),
            key(KeyCode::Char('t'), KeyModifiers::ALT),
            HeadlessStep::Type("pong".to_string()),
            key(KeyCode::Enter, KeyModifiers::NONE),
            wait("got:pong"),
            key(KeyCode::Char('T'), KeyModifiers::SHIFT | KeyModifiers::ALT),
            HeadlessStep::WaitGone {
                needle: "hello main".to_string(),
                timeout_ms: 10_000,
            },
            wait("got:pong"),
            key(KeyCode::Char('T'), KeyModifiers::SHIFT | KeyModifiers::ALT),
            wait("hello main"),
            key(KeyCode::F(12), KeyModifiers::NONE),
            HeadlessStep::WaitGone {
                needle: "got:pong".to_string(),
                timeout_ms: 10_000,
            },
            wait("hello main"),
        ],
        width: 160,
        height: 40,
    };
    let _ = run_headless(&dir, plan);
    let pid = std::fs::read_to_string(&pid_path)
        .expect("pid file")
        .trim()
        .parse::<i32>()
        .expect("pid");
    assert!(
        matches!(
            nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None),
            Err(nix::errno::Errno::ESRCH)
        ),
        "child {pid} survived F12"
    );
}

/// `/tty close` and `/tty kill` both drop the pane and reap its process group.
#[test]
fn tty_close_and_kill_reap_the_child() {
    std::env::remove_var("TMUX");
    std::env::set_var("EUKHE_PTY_HELPER", env!("CARGO_BIN_EXE_eukhe-tui-replay"));
    let dir = tempfile::TempDir::new().expect("temp dir");
    let first_pid = dir.path().join("first.pid");
    let second_pid = dir.path().join("second.pid");
    let command = |pid: &std::path::Path, ready: &str| {
        format!(
            "/tty echo $$ > '{}'; printf 'ready-%s\\n' {ready}; while read line; do printf 'got:%s\\n' \"$line\"; done",
            pid.display()
        )
    };
    let plan = HeadlessPlan {
        steps: vec![
            wait("hello main"),
            HeadlessStep::Submit(command(&first_pid, "one")),
            wait("ready-one"),
            key(KeyCode::Char('t'), KeyModifiers::ALT),
            HeadlessStep::Submit("/tty close".to_string()),
            wait("closed terminal pane"),
            HeadlessStep::Submit(command(&second_pid, "two")),
            wait("ready-two"),
            key(KeyCode::Char('t'), KeyModifiers::ALT),
            HeadlessStep::Submit("/tty kill".to_string()),
            wait("closed terminal pane"),
        ],
        width: 160,
        height: 40,
    };
    let _ = run_headless(&dir, plan);
    for pid_path in [&first_pid, &second_pid] {
        let pid = std::fs::read_to_string(pid_path)
            .expect("pid file")
            .trim()
            .parse::<i32>()
            .expect("pid");
        assert!(
            matches!(
                nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None),
                Err(nix::errno::Errno::ESRCH)
            ),
            "child {pid} survived {:?}",
            pid_path.file_name()
        );
    }
}

/// A session rebind (`/new`) drops the previous session's TTY pane and
/// reaps its child.
#[test]
fn rebind_clears_the_tty_pane_and_reaps_the_child() {
    std::env::remove_var("TMUX");
    std::env::set_var("EUKHE_PTY_HELPER", env!("CARGO_BIN_EXE_eukhe-tui-replay"));
    let dir = tempfile::TempDir::new().expect("temp dir");
    let pid_path = dir.path().join("rebind.pid");
    let command = format!(
        "/tty echo $$ > '{}'; printf 'ready-%s\\n' rebind; while read line; do printf 'got:%s\\n' \"$line\"; done",
        pid_path.display()
    );
    let plan = HeadlessPlan {
        steps: vec![
            wait("hello main"),
            HeadlessStep::Submit(command),
            wait("ready-rebind"),
            key(KeyCode::Char('t'), KeyModifiers::ALT),
            HeadlessStep::Submit("/new".to_string()),
            wait("new session hello"),
            HeadlessStep::WaitGone {
                needle: "ready-rebind".to_string(),
                timeout_ms: 10_000,
            },
        ],
        width: 160,
        height: 40,
    };
    let _ = run_headless(&dir, plan);
    let pid = std::fs::read_to_string(&pid_path)
        .expect("pid file")
        .trim()
        .parse::<i32>()
        .expect("pid");
    assert!(
        matches!(
            nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None),
            Err(nix::errno::Errno::ESRCH)
        ),
        "child {pid} survived session rebind"
    );
}
