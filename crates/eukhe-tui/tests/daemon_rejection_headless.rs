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
use supervisor_wire::{assistant_message, write_json, write_session_event};

use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::{Arc, Mutex};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
mod empty_session;
use eukhe_tui::interactive::{
  run_interactive, HeadlessPlan, HeadlessStep, InteractiveOptions, SessionSelection, UiMode,
};
use serde_json::{json, Value};

const SUSPENDED_ADMISSION: &str =
  "Cannot admit a session action while queued session input is suspended.";

const HOLD_TURN_OPEN_MS: u64 = 700;

struct MockSupervisor {
  listener: UnixListener,
  prompt_requests: Arc<Mutex<Vec<Value>>>,
  reject_prompt_index: Option<usize>,
  hold_turn_ms: u64,
  close_on_prompt: bool,
  reject_create: Option<String>,
}

struct SharedAnswers {
  prompt_requests: Arc<Mutex<Vec<Value>>>,
  reject_prompt_index: Option<usize>,
  hold_turn_ms: u64,
  close_on_prompt: bool,
  reject_create: Option<String>,
}

impl MockSupervisor {
  fn bind(socket: &std::path::Path) -> Self {
    MockSupervisor {
      listener: UnixListener::bind(socket).expect("bind mock socket"),
      prompt_requests: Arc::new(Mutex::new(Vec::new())),
      reject_prompt_index: None,
      hold_turn_ms: 0,
      close_on_prompt: false,
      reject_create: None,
    }
  }

  fn serve(self) {
    self
      .listener
      .set_nonblocking(true)
      .expect("nonblocking mock listener");
    let idle_window = std::time::Duration::from_millis(1500);
    let idle_until = std::time::Instant::now() + idle_window;
    let shared = std::sync::Arc::new(SharedAnswers {
      prompt_requests: self.prompt_requests,
      reject_prompt_index: self.reject_prompt_index,
      hold_turn_ms: self.hold_turn_ms,
      close_on_prompt: self.close_on_prompt,
      reject_create: self.reject_create,
    });
    let mut connections = Vec::new();
    loop {
      match self.listener.accept() {
        Ok((stream, _)) => {
          // macOS accept(2) hands the connection the listener's
          // O_NONBLOCK (Linux does not); the serve reads blocking.
          stream
            .set_nonblocking(false)
            .expect("blocking mock connection");
          let shared = std::sync::Arc::clone(&shared);
          connections.push(std::thread::spawn(move || {
            shared.serve_connection(stream);
          }));
        }
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
          if std::time::Instant::now() >= idle_until {
            break;
          }
          std::thread::sleep(std::time::Duration::from_millis(10));
        }
        Err(_) => break,
      }
    }
    for connection in connections {
      let _ = connection.join();
    }
  }
}

impl SharedAnswers {
  fn serve_connection(self: std::sync::Arc<Self>, stream: UnixStream) {
    let mut writer = stream.try_clone().expect("clone mock socket");

    write_json(&mut writer, &supervisor_wire::hello(json!([])));

    for request in commands::read(stream) {
      let (id, command_type, command) = request.parts();
      match command_type {
        "create" => {
          if let Some(message) = &self.reject_create {
            write_json(
              &mut writer,
              &json!({
                  "type": "response",
                  "id": id,
                  "command": "create",
                  "success": false,
                  "error": message,
              }),
            );
            continue;
          }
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
        }
        "prompt" => {
          let index = {
            let mut requests = self.prompt_requests.lock().unwrap();
            requests.push(command.clone());
            requests.len() - 1
          };
          if self.close_on_prompt {
            break;
          }
          if Some(index) == self.reject_prompt_index {
            write_json(
              &mut writer,
              &json!({
                  "type": "response",
                  "id": id,
                  "command": "prompt",
                  "success": false,
                  "error": SUSPENDED_ADMISSION,
              }),
            );
            continue;
          }
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": "prompt",
                "success": true,
            }),
          );
          // One model turn held open: the client streams the
          // message until the delayed `turn_end` settles it.
          let question = command
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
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
          if self.hold_turn_ms == 0 {
            write_session_event(
              &mut writer,
              &json!({
                  "type": "message_end",
                  "message": assistant_message("the streamed answer"),
              }),
            );
            write_session_event(&mut writer, &json!({ "type": "turn_end" }));
          } else {
            let mut delayed = writer.try_clone().expect("clone delayed writer");
            let delay = self.hold_turn_ms;
            std::thread::spawn(move || {
              std::thread::sleep(std::time::Duration::from_millis(delay));
              write_session_event(
                &mut delayed,
                &json!({
                    "type": "message_end",
                    "message": assistant_message("the streamed answer"),
                }),
              );
              write_session_event(&mut delayed, &json!({ "type": "turn_end" }));
            });
          }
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
  empty_session::attach_data(id, "rejection session")
}

fn alt_enter() -> KeyEvent {
  KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT)
}

fn enter() -> KeyEvent {
  KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)
}

#[derive(Debug)]
struct RunOutcome {
  frames: Vec<String>,
  prompt_requests: Vec<Value>,
  return_to_agents_view: bool,
  agents_view_notice: Option<String>,
}

fn run_plan_with(
  steps: Vec<HeadlessStep>,
  configure: impl FnOnce(&mut MockSupervisor),
) -> anyhow::Result<RunOutcome> {
  run_plan_with_selection(steps, SessionSelection::New, configure)
}

fn run_plan_with_selection(
  steps: Vec<HeadlessStep>,
  selection: SessionSelection,
  configure: impl FnOnce(&mut MockSupervisor),
) -> anyhow::Result<RunOutcome> {
  run_plan(steps, selection, configure)
}

fn run_plan(
  steps: Vec<HeadlessStep>,
  selection: SessionSelection,
  configure: impl FnOnce(&mut MockSupervisor),
) -> anyhow::Result<RunOutcome> {
  // The ambient TMUX variable adds a startup notice to the transcript;
  // scrub it so the run is the same inside tmux and out.
  std::env::remove_var("TMUX");
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("tui.sock");
  let mut supervisor = MockSupervisor::bind(&socket);
  configure(&mut supervisor);
  let prompt_requests = Arc::clone(&supervisor.prompt_requests);
  let handle = std::thread::spawn(move || supervisor.serve());

  let runtime = tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .expect("tokio runtime");
  let plan = HeadlessPlan {
    steps,
    width: 100,
    height: 40,
  };
  let options = InteractiveOptions {
    session: selection,
    ..headless::options(socket)
  };
  let outcome = runtime.block_on(run_interactive(options, UiMode::Headless(plan)))?;
  let _ = handle.join();
  Ok(RunOutcome {
    frames: outcome.frames,
    prompt_requests: Arc::try_unwrap(prompt_requests).map_or_else(
      |locked| locked.lock().unwrap().clone(),
      |locked| locked.into_inner().unwrap(),
    ),
    return_to_agents_view: outcome.return_to_agents_view,
    agents_view_notice: outcome.agents_view_notice,
  })
}

#[test]
fn empty_follow_up_is_a_silent_noop_and_the_client_stays_alive() {
  let steps = vec![
    HeadlessStep::Key(alt_enter()),
    HeadlessStep::Type("after the no-op".to_string()),
    HeadlessStep::Key(enter()),
    HeadlessStep::WaitMs(300),
  ];
  let run = run_plan_with(steps, |_| {}).expect("interactive run");
  let all = run.frames.join("\n");
  assert!(
    !all.contains("Prompt cannot be empty"),
    "the empty follow-up never reached the daemon:\n{all}"
  );
  assert!(
    !all.contains("Error: "),
    "the silent no-op renders no error row:\n{all}"
  );
  // The no-op consumed nothing: the next submit is dispatch 0 and its
  // turn streams normally (the client provably kept running).
  assert_eq!(run.prompt_requests.len(), 1, "one prompt dispatched");
  assert_eq!(
    run.prompt_requests[0]
      .get("message")
      .and_then(Value::as_str),
    Some("after the no-op")
  );
  assert!(
    all.contains("the streamed answer"),
    "the post-no-op turn rendered:\n{all}"
  );
}

#[test]
fn rejected_mid_turn_submission_renders_the_error_row_and_keeps_running() {
  let steps = vec![
    HeadlessStep::Type("first turn".to_string()),
    HeadlessStep::Key(enter()),
    HeadlessStep::WaitMs(200),
    HeadlessStep::Type("steer me".to_string()),
    HeadlessStep::Key(alt_enter()),
    HeadlessStep::WaitMs(400),
  ];
  let run = run_plan_with(steps, |supervisor| {
    supervisor.hold_turn_ms = HOLD_TURN_OPEN_MS;
    supervisor.reject_prompt_index = Some(1);
  })
  .expect("interactive run stays mounted through the refusal");
  let all = run.frames.join("\n");
  assert_eq!(run.prompt_requests.len(), 2, "both prompts dispatched");
  let flat = all.split_whitespace().collect::<Vec<_>>().join(" ");
  assert!(
    flat.contains(&format!(
      "Error: the daemon rejected the prompt request: {SUSPENDED_ADMISSION}"
    )),
    "the refusal renders as the error row:\n{all}"
  );
  // The refused draft returns to the editor (TS restores the input).
  assert!(
    all.contains("steer me"),
    "the refused draft returned to the editor:\n{all}"
  );
  // The open turn kept streaming while the refusal surfaced.
  assert!(
    all.contains("the streamed answer"),
    "the held turn still rendered:\n{all}"
  );
}

#[test]
fn dead_connection_on_prompt_keeps_the_run_mounted_and_arms_the_reconnect() {
  let steps = vec![
    HeadlessStep::Type("hello".to_string()),
    HeadlessStep::Key(enter()),
    HeadlessStep::WaitMs(300),
  ];
  let run = run_plan_with(steps, |supervisor| {
    supervisor.close_on_prompt = true;
  })
  .expect("a dead connection keeps the run mounted");
  let all = run.frames.join(
    "
",
  );
  // The TS `showError` row with the transport failure.
  assert!(
    all.contains("Error: the daemon connection closed"),
    "the dead connection surfaces as the error row:\n{all}"
  );
  // The reconnect driver owns the recovery (the reader-death watch
  // armed it); the note rides the chat.
  assert!(
    all.contains("the daemon connection closed") && all.contains("reconnecting"),
    "the reconnect driver is armed for the loss:\n{all}"
  );
  // The draft returns to the editor (TS restores the input).
  assert!(
    all.contains("hello"),
    "the dead-connection draft returned to the editor:\n{all}"
  );
}

#[test]
fn slash_fallthrough_follow_up_keeps_the_follow_up_lane() {
  let steps = vec![
    HeadlessStep::Type("first turn".to_string()),
    HeadlessStep::Key(enter()),
    HeadlessStep::WaitMs(200),
    HeadlessStep::Type("/qqzz-not-a-command".to_string()),
    HeadlessStep::Key(alt_enter()),
    HeadlessStep::WaitMs(400),
  ];
  let run = run_plan_with(steps, |supervisor| {
    supervisor.hold_turn_ms = HOLD_TURN_OPEN_MS;
  })
  .expect("interactive run");
  assert_eq!(run.prompt_requests.len(), 2, "both prompts dispatched");
  let lane = |index: usize| {
    run.prompt_requests[index]
      .get("streamingBehavior")
      .and_then(Value::as_str)
      .map(str::to_string)
  };
  // Enter stays the steer lane; the alt+enter slash fallthrough rides
  // the follow-up lane to the daemon.
  assert_eq!(lane(0).as_deref(), Some("steer"));
  assert_eq!(
    lane(1).as_deref(),
    Some("followUp"),
    "the slash fallthrough keeps the submit's follow-up lane: {lane1:?}",
    lane1 = lane(1)
  );
  assert_eq!(
    run.prompt_requests[1]
      .get("message")
      .and_then(Value::as_str),
    Some("/qqzz-not-a-command")
  );
}

#[test]
fn refused_saved_session_create_falls_back_to_the_agents_view() {
  let run = run_plan_with(vec![HeadlessStep::WaitMs(100)], |supervisor| {
    supervisor.reject_create = Some(
      "session worker create failed: Session is already active in 245ddb974b6d: /tmp/sess-1.jsonl"
        .to_string(),
    );
  })
  .expect("the refused create hands off instead of exiting");
  assert!(
    run.return_to_agents_view,
    "the refused create falls back to the agents view, not exit"
  );
  let notice = run.agents_view_notice.as_deref().unwrap_or_default();
  assert!(
        notice.contains(
            "the daemon rejected the create request: session worker create failed: Session is already active"
        ),
        "the agents-view notice carries the refusal: {notice}"
    );
  assert!(
    run.prompt_requests.is_empty(),
    "no prompt ever dispatched (the session never opened)"
  );
}

#[test]
fn refused_saved_session_create_names_the_holder_and_next_steps() {
  let run = run_plan_with_selection(
        vec![HeadlessStep::WaitMs(100)],
        SessionSelection::Resume(std::path::PathBuf::from("/tmp/sess-1.jsonl")),
        |supervisor| {
            supervisor.reject_create = Some(
                "session worker create failed: Session is already active in 245ddb974b6d: /tmp/sess-1.jsonl"
                    .to_string(),
            );
        },
    )
    .expect("the refused create hands off instead of exiting");
  assert!(
    run.return_to_agents_view,
    "the refused create falls back to the agents view, not exit"
  );
  let notice = run.agents_view_notice.as_deref().unwrap_or_default();
  assert!(
    notice
      .matches("the daemon rejected the create request:")
      .count()
      == 1,
    "the typed rejection frames the notice exactly once: {notice}"
  );
  assert!(
    notice.contains("Session is already active in 245ddb974b6d: /tmp/sess-1.jsonl"),
    "the notice keeps the daemon's refusal line verbatim: {notice}"
  );
  assert!(
    notice.contains("Holder: session 245ddb974b6d (no worker on this daemon serves it"),
    "the notice names the unreachable holder: {notice}"
  );
  assert!(
    notice.contains("Restarting this daemon reaps same-socket leftovers"),
    "the notice suggests the daemon-restart next step: {notice}"
  );
  assert!(
    notice.contains("The file unlocks when that process exits"),
    "the notice names the holder's exit as the other way around: {notice}"
  );
  assert!(
    !notice.contains("retry shortly"),
    "the false retry promise is gone from the ghost-holder arm: {notice}"
  );
  assert!(
    !notice.contains('\n'),
    "the notice rides ONE status line: {notice:?}"
  );
}
