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

mod headless;
mod supervisor_wire;
use headless::options;
use supervisor_wire::write_json;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
mod commands;
use std::os::unix::net::UnixListener;

use eukhe_tui::interactive::{run_interactive, HeadlessPlan, HeadlessStep, UiMode};
use serde_json::{json, Value};

struct MockSession {
  model: Value,
  levels: Vec<String>,
  level: String,
  fail_state_after_switch: bool,
}

fn reasoning_session() -> MockSession {
  MockSession {
    model: json!({ "id": "glm-5.3", "name": "GLM 5.3", "provider": "zai", "reasoning": true }),
    levels: vec![
      "off".to_string(),
      "minimal".to_string(),
      "low".to_string(),
      "medium".to_string(),
      "high".to_string(),
    ],
    level: "medium".to_string(),
    fail_state_after_switch: false,
  }
}

fn plain_session() -> MockSession {
  MockSession {
    model: json!({
        "id": "gpt-4o-mini",
        "name": "GPT 4o mini",
        "provider": "openai",
        "reasoning": false
    }),
    levels: vec!["off".to_string()],
    level: "off".to_string(),
    fail_state_after_switch: false,
  }
}

fn local_session() -> MockSession {
  MockSession {
    model: json!({ "id": "qwen3.8", "name": "Qwen 3.8", "provider": "local", "reasoning": true }),
    levels: vec![
      "off".to_string(),
      "low".to_string(),
      "medium".to_string(),
      "xhigh".to_string(),
    ],
    level: "low".to_string(),
    fail_state_after_switch: false,
  }
}

impl MockSession {
  fn bind(self, socket: &std::path::Path) -> MockSupervisor {
    MockSupervisor {
      listener: UnixListener::bind(socket).expect("bind mock socket"),
      session: self,
    }
  }
}

struct MockSupervisor {
  listener: UnixListener,
  session: MockSession,
}

impl MockSupervisor {
  fn serve(mut self, hold_connection_state: bool) -> Vec<Value> {
    let mut cycles = Vec::new();
    let mut state_reads_fail = false;
    let (stream, _) = self.listener.accept().expect("accept");
    let write_stream = stream.try_clone().expect("clone mock socket");
    let mut writer = write_stream;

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
          write_json(&mut writer, &self.attach_data(id));
        }
        "get_connection_state" if hold_connection_state => {}
        "get_state" | "get_connection_state" => {
          if state_reads_fail {
            write_json(
              &mut writer,
              &json!({
                  "type": "response",
                  "id": id,
                  "command": command_type,
                  "success": false,
                  "error": "the state read failed",
              }),
            );
          } else {
            write_json(&mut writer, &self.state_data(id, command_type));
          }
        }
        "set_thinking_level" => {
          if let Some(level) = command.get("level").and_then(Value::as_str) {
            self.session.level = level.to_string();
          }
          state_reads_fail = self.session.fail_state_after_switch;
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": "set_thinking_level",
                "success": true,
                "data": null,
            }),
          );
        }
        "cycle_thinking_level" => {
          let direction = command.get("direction").cloned().unwrap_or(Value::Null);
          let levels = &self.session.levels;
          let data = if levels.len() < 2 {
            Value::Null
          } else {
            let count = levels.len();
            let at = levels
              .iter()
              .position(|level| *level == self.session.level)
              .expect("the live level is on the ladder");
            let next = if direction.as_str() == Some("backward") {
              (at + count - 1) % count
            } else {
              (at + 1) % count
            };
            self.session.level = levels[next].clone();
            json!({ "level": self.session.level })
          };
          cycles.push(direction);
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": "cycle_thinking_level",
                "success": true,
                "data": data,
            }),
          );
        }
        "detach" => {
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": "detach",
                "success": true,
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
    cycles
  }

  fn attach_data(&self, id: &str) -> Value {
    json!({
        "type": "response",
        "id": id,
        "command": "attach",
        "success": true,
        "data": {
            "protocol": { "name": "eukhe.daemon", "version": 7 },
            "activeSessionId": "s1",
            "snapshot": {
                "activeSessionId": "s1",
                "summary": { "id": "s1", "cwd": "/tmp" },
                "state": {
                    "activeSessionId": "s1",
                    "cwd": "/tmp",
                    "sessionId": "sess-1",
                    "sessionName": "effort session",
                    "model": self.session.model,
                    "thinkingLevel": self.session.level,
                    "availableThinkingLevels": self.session.levels,
                    "serviceTier": "auto",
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
        },
    })
  }

  fn state_data(&self, id: &str, command: &str) -> Value {
    json!({
        "type": "response",
        "id": id,
        "command": command,
        "success": true,
        "data": {
            "model": self.session.model,
            "thinkingLevel": self.session.level,
            "availableThinkingLevels": self.session.levels,
            "isStreaming": false,
            "isCompacting": false,
            "sessionActions": { "queuedCount": 0, "steering": [], "followUps": [] },
        },
    })
  }
}

fn run_plan(session: MockSession, steps: Vec<HeadlessStep>) -> (Vec<String>, Vec<Value>) {
  run_with_state(session, steps, false)
}

fn run_with_state(
  session: MockSession,
  steps: Vec<HeadlessStep>,
  hold_connection_state: bool,
) -> (Vec<String>, Vec<Value>) {
  std::env::remove_var("TMUX");
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("tui.sock");
  let supervisor = session.bind(&socket);
  let handle = std::thread::spawn(move || supervisor.serve(hold_connection_state));

  let runtime = tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .expect("tokio runtime");
  let plan = HeadlessPlan {
    steps,
    width: 100,
    height: 30,
  };
  let outcome = runtime
    .block_on(run_interactive(options(socket), UiMode::Headless(plan)))
    .expect("interactive run");
  let cycles = handle.join().expect("mock supervisor finished");
  (outcome.frames, cycles)
}

#[test]
fn effort_command_moves_the_tray_model_label() {
  let steps = vec![
    HeadlessStep::Submit("/effort high".to_string()),
    HeadlessStep::WaitRender {
      needle: HIGH.to_string(),
      timeout_ms: 10_000,
    },
    HeadlessStep::WaitMs(200),
  ];
  let (frames, _) = run_plan(reasoning_session(), steps);
  assert!(
    frames.iter().any(|frame| frame.contains(MEDIUM)),
    "the attach state seeds the level suffix:\n{}",
    frames.join("\n---\n")
  );
  let switched = frames
    .iter()
    .rev()
    .find(|frame| frame.contains("Thinking level: high"))
    .expect("the switch's status note rendered");
  assert!(
    switched.contains(HIGH),
    "the tray label follows the switch:\n{switched}"
  );
  assert!(
    !switched.contains(MEDIUM),
    "the pre-switch label is gone:\n{switched}"
  );
}

#[test]
fn effort_switch_with_failed_state_read_never_keeps_the_stale_suffix() {
  let mut session = reasoning_session();
  session.fail_state_after_switch = true;
  let steps = vec![
    HeadlessStep::Submit("/effort high".to_string()),
    HeadlessStep::WaitRender {
      needle: "Thinking level: high".to_string(),
      timeout_ms: 10_000,
    },
    HeadlessStep::WaitMs(200),
  ];
  let (frames, _) = run_plan(session, steps);
  let switched = frames
    .iter()
    .rev()
    .find(|frame| frame.contains("Thinking level: high"))
    .expect("the switch's status note rendered");
  assert!(
    switched.contains(HIGH),
    "the failed read falls back to the requested level:\n{switched}"
  );
  assert!(
    !switched.contains(MEDIUM),
    "the pre-switch suffix never survives a switch:\n{switched}"
  );
}

#[test]
fn tray_label_stays_bare_without_reasoning() {
  let steps = vec![HeadlessStep::WaitRender {
    needle: "[M] gpt-4o-mini".to_string(),
    timeout_ms: 10_000,
  }];
  let (frames, _) = run_plan(plain_session(), steps);
  let all = frames.join("\n---\n");
  assert!(
    frames.iter().any(|frame| frame.contains("[M] gpt-4o-mini")),
    "the bare model id renders on the status line:\n{all}"
  );
  assert!(
    !all.contains("[M] gpt-4o-mini - ["),
    "a model without reasoning never carries a thinking label:\n{all}"
  );
}

const MEDIUM: &str = "[M] glm-5.3 auto - [med]";
const HIGH: &str = "[M] glm-5.3 auto - [high]";

const LOCAL_OFF: &str = "[M] qwen3.8 auto - [ ] off";
const LOCAL_LOW: &str = "[M] qwen3.8 auto - [low]";
const LOCAL_MEDIUM: &str = "[M] qwen3.8 auto - [med]";
const LOCAL_XHIGH: &str = "[M] qwen3.8 auto - [xhi]";

fn shift_tab() -> HeadlessStep {
  HeadlessStep::Key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT))
}

fn shift_alt_tab() -> HeadlessStep {
  HeadlessStep::Key(KeyEvent::new(
    KeyCode::BackTab,
    KeyModifiers::SHIFT | KeyModifiers::ALT,
  ))
}

fn wait_render(needle: &str) -> HeadlessStep {
  HeadlessStep::WaitRender {
    needle: needle.to_string(),
    timeout_ms: 10_000,
  }
}

fn local_label_sequence(frames: &[String]) -> Vec<&'static str> {
  let mut sequence: Vec<&'static str> = Vec::new();
  for frame in frames {
    let label = [LOCAL_OFF, LOCAL_LOW, LOCAL_MEDIUM, LOCAL_XHIGH]
      .into_iter()
      .find(|label| frame.contains(label));
    if let Some(label) = label {
      if sequence.last() != Some(&label) {
        sequence.push(label);
      }
    }
  }
  sequence
}

fn assert_note_with_label(frames: &[String], note: &str, label: &str) {
  let frame = frames
    .iter()
    .find(|frame| frame.contains(note))
    .unwrap_or_else(|| panic!("no frame shows {note:?}:\n{}", frames.join("\n---\n")));
  assert!(
    frame.contains(label),
    "{note:?} without {label:?}:\n{frame}"
  );
}

#[test]
fn shift_tab_cycles_the_offered_ladder_forward() {
  let steps = vec![
    wait_render(LOCAL_LOW),
    shift_tab(),
    wait_render(LOCAL_MEDIUM),
    shift_tab(),
    wait_render(LOCAL_XHIGH),
    shift_tab(),
    wait_render(LOCAL_OFF),
    shift_tab(),
    wait_render(LOCAL_LOW),
    HeadlessStep::WaitMs(200),
  ];
  let (frames, cycles) = run_plan(local_session(), steps);
  assert_eq!(cycles, vec![json!("forward"); 4]);
  assert_eq!(
    local_label_sequence(&frames),
    vec![LOCAL_LOW, LOCAL_MEDIUM, LOCAL_XHIGH, LOCAL_OFF, LOCAL_LOW]
  );
  assert_note_with_label(&frames, "Thinking level: medium", LOCAL_MEDIUM);
  assert_note_with_label(&frames, "Thinking level: xhigh", LOCAL_XHIGH);
  assert_note_with_label(&frames, "Thinking level: off", LOCAL_OFF);
  assert_note_with_label(&frames, "Thinking level: low", LOCAL_LOW);
}

#[test]
fn shift_alt_tab_cycles_the_offered_ladder_backward() {
  let steps = vec![
    wait_render(LOCAL_LOW),
    shift_alt_tab(),
    wait_render(LOCAL_OFF),
    shift_alt_tab(),
    wait_render(LOCAL_XHIGH),
    HeadlessStep::WaitMs(200),
  ];
  let (frames, cycles) = run_plan(local_session(), steps);
  assert_eq!(cycles, vec![json!("backward"); 2]);
  assert_eq!(
    local_label_sequence(&frames),
    vec![LOCAL_LOW, LOCAL_OFF, LOCAL_XHIGH]
  );
  assert_note_with_label(&frames, "Thinking level: off", LOCAL_OFF);
  assert_note_with_label(&frames, "Thinking level: xhigh", LOCAL_XHIGH);
}

#[test]
fn effort_picker_lists_the_offered_levels_with_the_effective_one_marked() {
  let steps = vec![
    wait_render(LOCAL_LOW),
    HeadlessStep::Submit("/effort".to_string()),
    wait_render("Thinking Level"),
    HeadlessStep::WaitMs(100),
  ];
  let (frames, cycles) = run_plan(local_session(), steps);
  assert_eq!(cycles, Vec::<Value>::new());
  let picker = frames
    .iter()
    .rev()
    .find(|frame| frame.contains("Thinking Level"))
    .expect("the picker rendered");
  let rows: Vec<(bool, String)> = picker
    .lines()
    .filter_map(|row| {
      let (checked, at) = match (row.find("[x] "), row.find("[ ] ")) {
        (Some(at), _) => (true, at),
        (None, Some(at)) => (false, at),
        (None, None) => return None,
      };
      let level = row[at + 4..].split_whitespace().next()?;
      Some((checked, level.to_string()))
    })
    .collect();
  assert_eq!(
    rows,
    vec![
      (false, "off".to_string()),
      (true, "low".to_string()),
      (false, "medium".to_string()),
      (false, "xhigh".to_string()),
    ],
    "{picker}"
  );
}

#[test]
fn shift_tab_on_an_off_only_ladder_changes_nothing() {
  let steps = vec![
    wait_render("[M] gpt-4o-mini"),
    shift_tab(),
    wait_render("Current model offers no other thinking level"),
    HeadlessStep::WaitMs(200),
  ];
  let (frames, cycles) = run_plan(plain_session(), steps);
  assert_eq!(cycles, vec![json!("forward")]);
  let all = frames.join("\n---\n");
  assert!(!all.contains("Thinking level:"), "{all}");
  let noted = frames
    .iter()
    .find(|frame| frame.contains("Current model offers no other thinking level"))
    .expect("the note rendered");
  assert!(noted.contains("[M] gpt-4o-mini auto - [T] /tmp"), "{noted}");
}

#[test]
fn an_unset_level_never_shows_as_off() {
  let mut session = local_session();
  session.level = "default".to_string();
  let steps = vec![
    wait_render("[M] qwen3.8 auto - [T] /tmp"),
    HeadlessStep::Submit("/effort".to_string()),
    wait_render("Thinking Level"),
    HeadlessStep::WaitMs(100),
  ];
  let (frames, cycles) = run_plan(session, steps);
  assert_eq!(cycles, Vec::<Value>::new());
  let all = frames.join("\n---\n");
  assert!(!all.contains(LOCAL_OFF), "{all}");
  let picker = frames
    .iter()
    .rev()
    .find(|frame| frame.contains("Thinking Level"))
    .expect("the picker rendered");
  assert!(!picker.contains("[x] "), "{picker}");
  for level in ["off", "low", "medium", "xhigh"] {
    assert!(picker.contains(&format!("[ ] {level}")), "{picker}");
  }
}

#[test]
fn settings_menu_keeps_shift_tab_for_its_tabs() {
  let steps = vec![
    wait_render(LOCAL_LOW),
    HeadlessStep::Submit("/settings".to_string()),
    wait_render("General"),
    HeadlessStep::Key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)),
    wait_render("Transport"),
    shift_tab(),
    wait_render("Auto-compact"),
    HeadlessStep::WaitMs(200),
  ];
  let (frames, cycles) = run_plan(local_session(), steps);
  assert_eq!(cycles, Vec::<Value>::new());
  let last = frames.last().expect("the run captured frames");
  assert!(last.contains("Auto-compact"), "{last}");
  assert!(!last.contains("Transport"), "{last}");
  assert!(!frames.join("\n").contains("Thinking level:"));
}

#[test]
fn effort_search_and_escape_do_not_wait_for_daemon_state() {
  let start = std::time::Instant::now();
  let steps = vec![
    wait_render(LOCAL_LOW),
    HeadlessStep::Submit("/effort".into()),
    HeadlessStep::WaitRender {
      needle: "Thinking Level".into(),
      timeout_ms: 999,
    },
    HeadlessStep::Type("xhigh".into()),
    HeadlessStep::WaitRender {
      needle: "xhigh".into(),
      timeout_ms: 999,
    },
    HeadlessStep::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
    HeadlessStep::WaitGone {
      needle: "Thinking Level".into(),
      timeout_ms: 999,
    },
  ];
  let (frames, cycles) = run_with_state(local_session(), steps, true);
  let elapsed = start.elapsed();
  assert_eq!(cycles, Vec::<Value>::new());
  assert!(frames
    .iter()
    .any(|frame| frame.contains("Thinking Level") && frame.contains("xhigh")));
  assert!(elapsed < std::time::Duration::from_secs(1), "{elapsed:?}");
  eprintln!("effort: startup through search and cancel with stalled state {elapsed:?}");
}
