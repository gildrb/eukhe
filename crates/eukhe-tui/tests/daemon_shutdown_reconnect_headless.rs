//! Announced shutdown must reattach by durable id, whether the turn is still
//! streaming or ends in the same batch as the closing notice.
mod commands;
mod empty_session;
mod headless;
mod supervisor_wire;

use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::time::Duration;
use supervisor_wire::write_json;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use eukhe_tui::interactive::{run_interactive, HeadlessPlan, HeadlessStep, UiMode};
use serde_json::{json, Value};

const BANNER_WAIT_MS: u64 = 10_000;

#[derive(Clone, Copy)]
enum Shutdown {
    Streaming,
    AfterTurn,
}

fn bind(socket: &Path) -> UnixListener {
    let listener = UnixListener::bind(socket).expect("bind mock supervisor");
    listener
        .set_nonblocking(true)
        .expect("nonblocking mock listener");
    listener
}

fn accept(listener: &UnixListener, what: &str, window: Duration) -> UnixStream {
    let deadline = std::time::Instant::now() + window;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                // macOS accept(2) hands the connection the listener's
                // O_NONBLOCK (Linux does not); the serves read blocking.
                stream
                    .set_nonblocking(false)
                    .expect("blocking mock connection");
                return stream;
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(
                    std::time::Instant::now() < deadline,
                    "{what}: the accept window expired"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("{what}: accept failed: {error}"),
        }
    }
}

fn serve_first(listener: &UnixListener, window: Duration, shutdown: Shutdown) {
    let stream = accept(listener, "first daemon", window);
    let mut writer = stream.try_clone().expect("clone socket");
    write_json(&mut writer, &supervisor_wire::hello(json!([])));
    for request in commands::read(stream) {
        let (id, command_type, command) = request.parts();
        match command_type {
            "create" => {
                write_json(
                    &mut writer,
                    &json!({
                        "type": "response",
                        "id": id,
                        "command": "create",
                        "success": true,
                        "data": {
                            "activeSessionId": "s1",
                            "id": "s1",
                            "sessionId": "sess-1",
                            "sessionFile": "/tmp/sess-1.jsonl",
                        },
                    }),
                );
            }
            "attach" => {
                write_json(
                    &mut writer,
                    &empty_session::attach_data(id, "restart session"),
                );
            }
            "prompt" => {
                write_json(&mut writer, &success_response(id, "prompt"));
                let question = command
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                write_session_event(&mut writer, &json!({ "type": "turn_start" }));
                write_session_event(
                    &mut writer,
                    &json!({
                        "type": "message_start",
                        "message": { "role": "user", "content": question, "timestamp": 1 },
                    }),
                );
                write_session_event(
                    &mut writer,
                    &json!({
                        "type": "message_start",
                        "message": assistant_message(""),
                        "assistantMessageEvent": { "type": "start" },
                    }),
                );
                write_session_event(
                    &mut writer,
                    &json!({
                        "type": "message_update",
                        "message": assistant_message("the streamed answer"),
                        "assistantMessageEvent": {
                            "type": "text_delta",
                            "delta": "the streamed answer",
                        },
                    }),
                );
                if matches!(shutdown, Shutdown::AfterTurn) {
                    // The post-turn refresh must not stall on the closed connection.
                    write_session_event(
                        &mut writer,
                        &json!({
                            "type": "message_end",
                            "message": assistant_message("the streamed answer"),
                        }),
                    );
                    write_session_event(&mut writer, &json!({ "type": "turn_end" }));
                }
                write_json(
                    &mut writer,
                    &json!({ "type": "daemon_closing", "reason": "shutdown" }),
                );
                break;
            }
            _ => write_json(&mut writer, &success_response(id, command_type)),
        }
    }
}

fn serve_successor(listener: &UnixListener, window: Duration) -> Vec<Value> {
    let stream = accept(listener, "successor daemon", window);
    let mut writer = stream.try_clone().expect("clone socket");
    let mut hello = supervisor_wire::hello(json!([]));
    hello["appVersion"] = json!(eukhe_build_info::VERSION);
    write_json(&mut writer, &hello);
    let mut requests = Vec::new();
    for request in commands::read(stream) {
        let (id, kind, command) = request.parts();
        if kind == "attach" {
            requests.push(command.clone());
            write_json(
                &mut writer,
                &empty_session::attach_data(id, "restart session"),
            );
        } else {
            write_json(&mut writer, &success_response(id, kind));
        }
    }
    requests
}

fn success_response(id: &str, command: &str) -> Value {
    json!({
        "type": "response",
        "id": id,
        "command": command,
        "success": true,
        "data": {},
    })
}

/// A streamed assistant message whose one text block is `text`.
fn assistant_message(text: &str) -> Value {
    json!({
        "role": "assistant",
        "content": [{ "type": "text", "text": text }],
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

/// One streamed session event, routed like the daemon's event pump routes
/// it (the `session_event` envelope keyed by the active session).
fn write_session_event(writer: &mut UnixStream, event: &Value) {
    write_json(
        writer,
        &json!({
            "type": "session_event",
            "activeSessionId": "s1",
            "event": event,
        }),
    );
}

#[test]
fn an_announced_shutdown_reconnects_when_the_daemon_comes_back() {
    check_recovery(Shutdown::Streaming, Duration::from_secs(10));
}

#[test]
fn a_turn_settling_with_the_shutdown_does_not_stall_the_recovery() {
    // Shorter than the ten-second request timeout: a stalled refresh fails.
    check_recovery(Shutdown::AfterTurn, Duration::from_secs(5));
}

fn check_recovery(shutdown: Shutdown, window: Duration) {
    // The ambient TMUX variable adds a startup notice to the transcript;
    // scrub it so the run is the same inside tmux and out.
    std::env::remove_var("TMUX");
    let dir = tempfile::TempDir::new().expect("temp dir");
    let socket = dir.path().join("tui.sock");
    let first = bind(&socket);
    let successor_socket = socket.clone();
    let handle = std::thread::spawn(move || {
        serve_first(&first, window, shutdown);
        drop(first);
        std::fs::remove_file(&successor_socket).expect("free socket path");
        serve_successor(&bind(&successor_socket), window)
    });

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let plan = HeadlessPlan {
        steps: vec![
            HeadlessStep::Type("hello".to_string()),
            HeadlessStep::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            HeadlessStep::WaitRender {
                needle: "Daemon restarted (v".to_string(),
                timeout_ms: BANNER_WAIT_MS,
            },
            HeadlessStep::WaitMs(200),
        ],
        width: 100,
        height: 40,
    };
    let options = headless::options(socket);
    let outcome = runtime.block_on(run_interactive(options, UiMode::Headless(plan)));
    // Background tasks can hold a connection past run_interactive's return.
    drop(runtime);
    let requests = handle.join().expect("mock supervisor restart");
    let outcome = outcome.expect("the recovered run returns normally");
    let all = outcome.frames.join("\n");

    // TS #2458's waiting row: the announced closing armed the bounded
    // shutdown recovery (not the hiccup loop).
    assert!(
        all.contains("the Eukhe daemon shut down; waiting for it to come back"),
        "the shutdown recovery armed at the notice:\n{all}"
    );
    // The recovered window reports the restart version-honestly.
    let equal_banner = format!(
        "Daemon restarted (v{}) - reconnected",
        eukhe_build_info::VERSION
    );
    assert!(
        all.contains(&equal_banner),
        "the version-honest banner for the equal-version successor:\n{all}"
    );
    // The hiccup loop never fired: the announced closing owns the
    // recovery.
    assert!(
        !all.contains("reconnecting"),
        "the announced closing must not fall back to the hiccup loop:\n{all}"
    );
    assert!(
        !all.contains("reconnected to the daemon"),
        "the hiccup loop's recovery row must not appear:\n{all}"
    );
    // The successor saw the reattach: the same session, by DURABLE id
    // (the active id can change across a restart, TS #2458).
    let attached_by_durable_id = requests
        .iter()
        .any(|request| request.get("activeSessionId").and_then(Value::as_str) == Some("sess-1"));
    assert!(
        attached_by_durable_id,
        "the reattach reached the successor by durable id: {requests:?}"
    );
    // The saved-transcript close never fired: the pane recovered.
    assert!(
        !all.contains("The Eukhe daemon shut down while this window was attached"),
        "the expiry row must not appear when the daemon came back:\n{all}"
    );
}
