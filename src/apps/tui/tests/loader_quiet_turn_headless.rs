mod commands;
mod supervisor_wire;
use std::os::unix::net::UnixListener;
use supervisor_wire::write_json;

mod empty_session;
mod headless;
use empty_session::snapshot::Snapshot;

use eukhe_tui::interactive::{run_interactive, HeadlessPlan, HeadlessStep, UiMode};
use headless::options;
use serde_json::{json, Value};

struct MockSupervisor {
  listener: UnixListener,
}

impl MockSupervisor {
  fn bind(socket: &std::path::Path) -> Self {
    MockSupervisor {
      listener: UnixListener::bind(socket).expect("bind mock socket"),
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
          write_json(&mut writer, &attach_data(id));
          let mut event_writer = writer.try_clone().expect("clone event socket");
          std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(QUIET_TURN_MS));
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

fn attach_data(id: &str) -> Value {
  let now_ms = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .expect("clock after the epoch")
    .as_millis();
  empty_session::attach_data(
    id,
    Snapshot {
      streaming: true,
      messages: &[json!({
          "role": "user",
          "content": [{ "type": "text", "text": "run the sweep" }],
          "timestamp": now_ms,
      })],
      ..Snapshot::from("quiet turn session")
    },
  )
}

const QUIET_TURN_MS: u64 = 3500;

#[test]
fn a_quiet_turn_keeps_the_loader_animating() {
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
    steps: vec![HeadlessStep::WaitMs(3000)],
    width: 100,
    height: 40,
  };
  let outcome = runtime
    .block_on(run_interactive(options(socket), UiMode::Headless(plan)))
    .expect("interactive run");
  handle.join().expect("mock supervisor finished");

  let loader_lines: Vec<&str> = outcome
    .frames
    .iter()
    .filter_map(|frame| frame.lines().find(|line| line.contains("Waiting")))
    .collect();
  let elapsed: Vec<u64> = loader_lines
    .iter()
    .filter_map(|line| {
      line
        .split("Waiting - ")
        .nth(1)?
        .trim()
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
    })
    .collect();
  let transcript = loader_lines.join("\n");
  let quiet_frames = elapsed.iter().filter(|secs| **secs < 3).count();
  assert!(
    quiet_frames >= 10,
    "the spinner repaints through the quiet turn ({quiet_frames} frames under 3s):\n{transcript}"
  );
  assert!(
    elapsed.contains(&1) && elapsed.contains(&2),
    "the elapsed counter paints every whole second:\n{transcript}"
  );
}
