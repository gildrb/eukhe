#![allow(
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]
#![allow(clippy::too_many_lines)]
#![allow(clippy::struct_excessive_bools, clippy::fn_params_excessive_bools)]
#![allow(clippy::large_futures)]
#![allow(clippy::unnecessary_wraps)]

mod commands;
mod headless;
mod supervisor_wire;
use headless::options;
use supervisor_wire::write_json;

use std::os::unix::net::UnixListener;

use crossterm::event::KeyCode;
mod empty_session;
use empty_session::snapshot::Snapshot;

use eukhe_tui::interactive::{run_interactive, HeadlessPlan, HeadlessStep, UiMode};
use serde_json::{json, Value};

struct MockSupervisor {
  listener: UnixListener,
  prompt_age_ms: u64,
}

impl MockSupervisor {
  fn bind(socket: &std::path::Path, prompt_age_ms: u64) -> Self {
    MockSupervisor {
      listener: UnixListener::bind(socket).expect("bind mock socket"),
      prompt_age_ms,
    }
  }

  fn serve(self) {
    self
      .listener
      .set_nonblocking(true)
      .expect("nonblocking mock listener");
    let idle_window = std::time::Duration::from_millis(1500);
    let idle_until = std::time::Instant::now() + idle_window;
    let (stream, _) = loop {
      match self.listener.accept() {
        Ok(accepted) => break accepted,
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
          if std::time::Instant::now() >= idle_until {
            return;
          }
          std::thread::sleep(std::time::Duration::from_millis(10));
        }
        Err(_) => return,
      }
    };
    // macOS accept(2) hands the connection the listener's O_NONBLOCK
    // (Linux does not); the serve below reads blocking.
    stream
      .set_nonblocking(false)
      .expect("blocking mock connection");
    let mut writer = stream.try_clone().expect("clone mock socket");

    write_json(&mut writer, &supervisor_wire::hello(json!([])));

    for request in commands::read(stream) {
      let (id, command_type, _) = request.parts();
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
          write_json(&mut writer, &attach_data(id, self.prompt_age_ms));
          let mut event_writer = writer.try_clone().expect("clone event socket");
          std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(2500));
            write_json(
              &mut event_writer,
              &json!({
                  "type": "session_event",
                  "activeSessionId": "s1",
                  "event": { "type": "turn_end" },
              }),
            );
          });
        }
        _ => {
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": command_type,
                "success": true,
                "data": {},
            }),
          );
        }
      }
    }
  }
}

fn attach_data(id: &str, prompt_age_ms: u64) -> Value {
  let now_ms = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or_default(|since| since.as_millis() as u64);
  empty_session::attach_data(
    id,
    Snapshot {
      streaming: true,
      messages: &[json!({
          "role": "user",
          "content": [{ "type": "text", "text": "run the sweep" }],
          "timestamp": now_ms.saturating_sub(prompt_age_ms),
      })],
      ..Snapshot::from("loader anchor session")
    },
  )
}

fn loader_elapsed_secs(prompt_age_ms: u64) -> u64 {
  // The ambient TMUX variable adds a startup notice to the
  // transcript; scrub it so the run is the same inside tmux and out.
  std::env::remove_var("TMUX");
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("tui.sock");
  let supervisor = MockSupervisor::bind(&socket, prompt_age_ms);
  let handle = std::thread::spawn(move || supervisor.serve());

  let runtime = tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .expect("tokio runtime");
  let plan = HeadlessPlan {
    steps: vec![
      HeadlessStep::WaitMs(700),
      HeadlessStep::Key(crossterm::event::KeyEvent::new(
        KeyCode::Char(' '),
        crossterm::event::KeyModifiers::NONE,
      )),
      HeadlessStep::WaitMs(500),
    ],
    width: 100,
    height: 40,
  };
  let outcome = runtime
    .block_on(run_interactive(options(socket), UiMode::Headless(plan)))
    .expect("interactive run");
  handle.join().expect("mock supervisor finished");
  let all = outcome.frames.join("\n");
  let loader_line = all
    .lines()
    .rev()
    .find(|line| line.contains("Waiting"))
    .unwrap_or_else(|| {
      panic!(
        "the loader renders ({} frames): {all}",
        outcome.frames.len()
      )
    });
  let elapsed = loader_line
    .split("Waiting - ")
    .nth(1)
    .and_then(|tail| tail.trim().split(|c: char| !c.is_ascii_digit()).next())
    .and_then(|secs| secs.parse::<u64>().ok())
    .unwrap_or_else(|| panic!("the loader carries an elapsed readout: {loader_line}"));
  elapsed
}

#[test]
fn the_loader_anchor_survives_the_agents_view_round_trip() {
  // The turn's prompt landed 25s ago. First attach (the turn running):
  // the loader already counts ~25s.
  let first = loader_elapsed_secs(25_000);
  assert!(
    first >= 20,
    "the loader counts since the prompt on the first attach: {first}s"
  );
  let returned = loader_elapsed_secs(25_000);
  assert!(
    returned >= 20,
    "the round trip keeps the prompt's anchor (the timer continues, not ~0s): {returned}s"
  );
  // A NEWER human prompt re-anchors: the clock follows the newest
  // prompt, not the old one.
  let reanchored = loader_elapsed_secs(3_000);
  assert!(
    reanchored <= 15,
    "a newer prompt re-anchors the timer onto itself: {reanchored}s"
  );
}
