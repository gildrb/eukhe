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
mod mock_supervisor;
mod supervisor_wire;
use supervisor_wire::write_json;

use mock_supervisor::MockSupervisor;
use std::path::PathBuf;

mod empty_session;
mod settled;
use empty_session::snapshot::Snapshot;

use eukhe_tui::interactive::{
  run_interactive, HeadlessPlan, HeadlessStep, InteractiveOptions, SessionSelection, UiMode,
};
use serde_json::{json, Value};

const DOCK_DATA_DELAY_MS: u64 = 300;

impl MockSupervisor {
  fn serve(self, with_content: bool) {
    let (stream, mut writer) = self.accept(&["kernel_bash_activity"]);

    for request in commands::read(stream) {
      let (id, command_type, _) = request.parts();
      match command_type {
        "attach" => {
          write_json(&mut writer, &attach_data(id, with_content));
        }
        "heartbeats_list" => {
          std::thread::sleep(std::time::Duration::from_millis(DOCK_DATA_DELAY_MS));
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": "heartbeats_list",
                "success": true,
                "data": {
                    "heartbeats": [
                        {
                            "job": {
                                "id": "hb-1",
                                "status": "active",
                                "source": "heartbeat",
                                "activeSessionId": "s1",
                                "sessionId": "sess-1",
                                "schedule": {"kind": "interval", "expression": "every 30m"},
                            },
                            "sessionName": "layout probe",
                        },
                    ],
                },
            }),
          );
        }
        "list_kernel_bash" => {
          std::thread::sleep(std::time::Duration::from_millis(DOCK_DATA_DELAY_MS));
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": "list_kernel_bash",
                "success": true,
                "data": {
                    "activities": [
                        {
                            "id": "run-1",
                            "command": "echo settled",
                            "status": "finished",
                            "exitCode": 0,
                        },
                    ],
                },
            }),
          );
        }
        "get_session_stats" => {
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": "get_session_stats",
                "success": true,
                "data": {
                    "contextUsage": { "tokens": 1200, "contextWindow": 200_000 },
                    "cost": 0.01,
                },
            }),
          );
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

fn attach_data(id: &str, with_content: bool) -> Value {
  let messages: &[Value] = if with_content {
    &settled::messages()
  } else {
    &[]
  };
  empty_session::attach_data(
    id,
    Snapshot {
      model: json!("faux-1"),
      messages,
      ..Snapshot::from("layout probe")
    },
  )
}

fn options(socket: PathBuf) -> InteractiveOptions {
  InteractiveOptions {
    session: SessionSelection::Attach("s1".to_string()),
    ..headless::options(socket)
  }
}

enum OpeningTranscript {
  Empty,
  Content,
}

fn run_open(transcript: &OpeningTranscript) -> Vec<String> {
  let with_content = matches!(transcript, OpeningTranscript::Content);
  std::env::remove_var("TMUX");
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("tui.sock");
  let supervisor = MockSupervisor::bind(&socket);
  let handle = std::thread::spawn(move || supervisor.serve(with_content));

  let runtime = tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .expect("tokio runtime");
  let plan = HeadlessPlan {
    steps: vec![
      HeadlessStep::WaitMs(100),
      HeadlessStep::WaitMs(100),
      HeadlessStep::WaitMs(100),
    ],
    width: 100,
    height: 30,
  };
  let outcome = runtime
    .block_on(run_interactive(options(socket), UiMode::Headless(plan)))
    .expect("interactive run");
  handle.join().expect("mock supervisor finished");
  outcome.frames
}

#[test]
fn the_activity_segments_are_in_every_frame_from_the_first() {
  let frames = run_open(&OpeningTranscript::Empty);
  assert!(!frames.is_empty(), "frames were captured");
  let offenders: Vec<usize> = frames
    .iter()
    .enumerate()
    .filter(|(_, frame)| !frame.contains(" - 1 heartbeat"))
    .map(|(index, _)| index)
    .collect();
  assert!(
    offenders.is_empty(),
    "every frame from the first carries the heartbeat segment (frames \
         {offenders:?} lack it) -- the dock data must fold with the attach, \
         never land as a late repaint:\n{}",
    frames.join("\n---frame---\n")
  );
}

#[test]
fn a_direct_open_into_content_never_renders_the_splash() {
  let frames = run_open(&OpeningTranscript::Content);
  assert!(!frames.is_empty(), "frames were captured");
  let first = &frames[0];
  assert!(
    first.contains("settled answer"),
    "the first frame is the content frame:\n{first}"
  );
  assert!(
    first.contains("layout probe"),
    "the session title rides the first content frame:\n{first}"
  );
  assert!(
    frames.iter().all(|frame| !frame.contains("eukhe")),
    "the brand splash never renders for a direct open into content:\n{}",
    frames.join("\n---frame---\n")
  );
}

#[test]
fn an_empty_open_keeps_the_brand_splash() {
  let frames = run_open(&OpeningTranscript::Empty);
  assert!(!frames.is_empty(), "frames were captured");
  assert!(
    frames.iter().any(|frame| frame.contains("eukhe")),
    "the empty chat renders its header splash:\n{}",
    frames.join("\n---frame---\n")
  );
}
