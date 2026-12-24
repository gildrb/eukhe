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
use supervisor_wire::write_json;

use std::os::unix::net::UnixListener;
use std::path::PathBuf;

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
mod empty_session;
use empty_session::attach_data;

use eukhe_tui::interactive::{
  run_interactive, HeadlessPlan, HeadlessStep, InteractiveOptions, UiMode,
};
use serde_json::{json, Value};

struct MockSupervisor {
  listener: UnixListener,
  server_capabilities: Vec<String>,
  factory_graph: Option<Value>,
  factory_graph_error: Option<String>,
}

impl MockSupervisor {
  fn bind_with(
    socket: &std::path::Path,
    server_capabilities: Vec<String>,
    factory_graph: Option<Value>,
    factory_graph_error: Option<String>,
  ) -> Self {
    MockSupervisor {
      listener: UnixListener::bind(socket).expect("bind mock socket"),
      server_capabilities,
      factory_graph,
      factory_graph_error,
    }
  }

  fn serve(self) {
    let MockSupervisor {
      listener,
      server_capabilities,
      factory_graph,
      factory_graph_error,
    } = self;
    let (stream, _) = listener.accept().expect("accept");
    let write_stream = stream.try_clone().expect("clone mock socket");
    let mut writer = write_stream;

    let hello = supervisor_wire::hello(json!(server_capabilities));
    write_json(&mut writer, &hello);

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
          write_json(&mut writer, &attach_data(id, "factory session"));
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
        "factory_activity" => {
          if command.get("action").and_then(Value::as_str) == Some("graph") {
            if let Some(error) = factory_graph_error.as_ref() {
              write_json(
                &mut writer,
                &json!({
                    "type": "response",
                    "id": id,
                    "command": "factory_activity",
                    "success": false,
                    "error": error,
                }),
              );
              continue;
            }
          }
          let data = match (
            factory_graph.as_ref(),
            command.get("action").and_then(Value::as_str),
          ) {
            (Some(runs), Some("graph")) => runs.clone(),
            _ => json!({}),
          };
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": "factory_activity",
                "success": true,
                "data": data,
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

#[derive(Default)]
struct RecordingSettings {
  factory_enabled: std::sync::Mutex<bool>,
}

impl eukhe_tui::client_settings::ClientSettings for RecordingSettings {
  fn theme(&self) -> Option<String> {
    None
  }
  fn set_theme(&self, _theme: &str) -> Result<()> {
    Ok(())
  }
  fn theme_sources(&self) -> eukhe_theme::ThemeSources {
    eukhe_theme::ThemeSources::default()
  }
  fn log_theme_warning(&self, _message: &str) {}
  fn log_render_error(&self, _message: &str) {}
  fn show_images(&self) -> bool {
    true
  }
  fn set_show_images(&self, _enabled: bool) -> Result<()> {
    Ok(())
  }
  fn clear_on_shrink(&self) -> bool {
    false
  }
  fn set_clear_on_shrink(&self, _enabled: bool) -> Result<()> {
    Ok(())
  }
  fn show_terminal_progress(&self) -> bool {
    false
  }
  fn set_show_terminal_progress(&self, _enabled: bool) -> Result<()> {
    Ok(())
  }
  fn fullscreen(&self) -> bool {
    false
  }
  fn set_fullscreen(&self, _enabled: bool) -> Result<()> {
    Ok(())
  }
  fn image_auto_resize(&self) -> bool {
    true
  }
  fn set_image_auto_resize(&self, _enabled: bool) -> Result<()> {
    Ok(())
  }
  fn block_images(&self) -> bool {
    false
  }
  fn set_block_images(&self, _blocked: bool) -> Result<()> {
    Ok(())
  }
  fn image_model(&self) -> Option<String> {
    None
  }
  fn enable_skill_commands(&self) -> bool {
    true
  }
  fn set_enable_skill_commands(&self, _enabled: bool) -> Result<()> {
    Ok(())
  }
  fn enable_builtin_skills(&self) -> bool {
    true
  }
  fn set_enable_builtin_skills(&self, _enabled: bool) -> Result<()> {
    Ok(())
  }
  fn show_hardware_cursor(&self) -> bool {
    false
  }
  fn set_show_hardware_cursor(&self, _enabled: bool) -> Result<()> {
    Ok(())
  }
  fn stream_pace(&self) -> eukhe_tui::pace::PaceRate {
    eukhe_tui::pace::PaceRate::DEFAULT
  }
  fn editor_padding_x(&self) -> u64 {
    0
  }
  fn set_editor_padding_x(&self, _padding: u64) -> Result<()> {
    Ok(())
  }
  fn autocomplete_max_visible(&self) -> u64 {
    5
  }
  fn set_autocomplete_max_visible(&self, _max: u64) -> Result<()> {
    Ok(())
  }
  fn quiet_startup(&self) -> bool {
    false
  }
  fn set_quiet_startup(&self, _quiet: bool) -> Result<()> {
    Ok(())
  }
  fn idle_eviction_minutes(&self) -> String {
    "90".to_string()
  }
  fn set_idle_eviction_minutes(&self, _value: &str) -> Result<()> {
    Ok(())
  }
  fn mermaid_rendering_mode(&self) -> String {
    "streaming".to_string()
  }
  fn set_mermaid_rendering_mode(&self, _mode: &str) -> Result<()> {
    Ok(())
  }
  fn workflow_size(&self) -> String {
    "medium".to_string()
  }
  fn set_workflow_size(&self, _size: &str) -> Result<()> {
    Ok(())
  }
  fn tree_filter_mode(&self) -> String {
    "user-only".to_string()
  }
  fn set_tree_filter_mode(&self, _mode: &str) -> Result<()> {
    Ok(())
  }
  fn default_service_tier(&self) -> String {
    "default".to_string()
  }
  fn set_default_service_tier(&self, _tier: &str) -> Result<()> {
    Ok(())
  }
  fn chat_detail(&self) -> String {
    "details".to_string()
  }
  fn set_chat_detail(&self, _detail: &str) -> Result<()> {
    Ok(())
  }
  fn factory_enabled(&self) -> bool {
    *self.factory_enabled.lock().expect("factory gate lock")
  }
  fn set_factory_enabled(&self, enabled: bool) -> Result<()> {
    *self.factory_enabled.lock().expect("factory gate lock") = enabled;
    Ok(())
  }
  fn warnings_anthropic_extra_usage(&self) -> bool {
    true
  }
  fn set_warnings_anthropic_extra_usage(&self, _enabled: bool) -> Result<()> {
    Ok(())
  }
}

fn options(socket: PathBuf) -> InteractiveOptions {
  InteractiveOptions {
    client_settings: Some(std::sync::Arc::new(RecordingSettings::default())),
    ..headless::options(socket)
  }
}

fn run_plan(steps: Vec<HeadlessStep>) -> Vec<String> {
  run_plan_config(Vec::new(), None, steps)
}

fn run_plan_config(
  server_capabilities: Vec<String>,
  factory_graph: Option<Value>,
  steps: Vec<HeadlessStep>,
) -> Vec<String> {
  run_plan_config_with_graph_error(server_capabilities, factory_graph, None, steps)
}

fn run_plan_config_with_graph_error(
  server_capabilities: Vec<String>,
  factory_graph: Option<Value>,
  factory_graph_error: Option<String>,
  steps: Vec<HeadlessStep>,
) -> Vec<String> {
  std::env::remove_var("TMUX");
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("tui.sock");
  let supervisor = MockSupervisor::bind_with(
    &socket,
    server_capabilities,
    factory_graph,
    factory_graph_error,
  );
  let handle = std::thread::spawn(move || supervisor.serve());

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
  handle.join().expect("mock supervisor finished");
  outcome.frames
}

fn flat_text(frames: &[String]) -> String {
  frames
    .join("\n")
    .split_whitespace()
    .collect::<Vec<_>>()
    .join(" ")
}

#[test]
fn factory_status_reports_the_disabled_default_without_a_factory_group() {
  let steps = vec![
    HeadlessStep::Submit("/factory status".to_string()),
    HeadlessStep::WaitMs(200),
    HeadlessStep::Submit("/factory".to_string()),
    HeadlessStep::WaitMs(200),
  ];
  let frames = run_plan(steps);
  assert!(!frames.is_empty(), "frames were captured");
  let all = flat_text(&frames);
  assert!(
        all.contains(
            "The factory is disabled (off by default). Run /factory on to enable it (takes effect on the next client start)."
        ),
        "the disabled status note rendered:\n{all}"
    );
  assert!(
    !frames.join("\n").contains("0 factory"),
    "no factory group renders while the lane is unadvertised:\n{all}"
  );
}

#[test]
fn factory_on_and_off_round_trip_the_gate_through_the_seam() {
  let steps = vec![
    HeadlessStep::Submit("/factory on".to_string()),
    HeadlessStep::WaitMs(200),
    HeadlessStep::Submit("/factory status".to_string()),
    HeadlessStep::WaitMs(200),
    HeadlessStep::Submit("/factory off".to_string()),
    HeadlessStep::WaitMs(200),
    HeadlessStep::Submit("/factory status".to_string()),
    HeadlessStep::WaitMs(200),
    HeadlessStep::Submit("/factory maybe".to_string()),
    HeadlessStep::WaitMs(200),
  ];
  let frames = run_plan(steps);
  let all = flat_text(&frames);
  assert!(
        all.contains(
            "The factory is enabled. Restart the client to surface the factory group (the factory page and the agent-side factory API follow the same gate)."
        ),
        "the enabled note rendered:\n{all}"
    );
  assert!(
    all.contains("The factory is enabled. Run /factory off to disable it."),
    "the enabled status read back:\n{all}"
  );
  assert!(
    all.contains(
      "The factory is disabled. The factory group and page disappear on the next client start."
    ),
    "the off note rendered:\n{all}"
  );
  assert!(
        all.contains(
            "The factory is disabled (off by default). Run /factory on to enable it (takes effect on the next client start)."
        ),
        "the disabled status read back:\n{all}"
    );
  assert!(
    all.contains("Usage: /factory [on|off|status]"),
    "the usage error rendered:\n{all}"
  );
}

fn factory_run_row(id: &str, state: &str, running_children: u64) -> Value {
  json!({
      "runId": id,
      "specId": "sw",
      "state": state,
      "elapsedMs": 100,
      "machine": { "states": [], "transitions": [] },
      "nodes": [],
      "usage": { "running": running_children },
  })
}

#[test]
fn factory_off_refuses_while_runs_are_live() {
  let graph = json!({
      "runs": [
          factory_run_row("terminal", "done", 0),
          factory_run_row("resident", "done", 2),
          factory_run_row("live", "running", 1),
      ]
  });
  let steps = vec![
    HeadlessStep::Submit("/factory on".to_string()),
    HeadlessStep::WaitMs(200),
    HeadlessStep::Submit("/factory off".to_string()),
    HeadlessStep::WaitMs(400),
    HeadlessStep::Submit("/factory status".to_string()),
    HeadlessStep::WaitMs(200),
  ];
  let frames = run_plan_config(vec!["factory_activity".to_string()], Some(graph), steps);
  let all = flat_text(&frames);
  assert!(
    all.contains("Cannot disable the factory while 2 runs are still live")
      && all.contains(
        "stop them first (the factory page's stop action or rlm.factory.stop), then /factory off."
      ),
    "the refusal names the live count:\n{all}"
  );
  assert!(
    all.contains("The factory is enabled. Run /factory off to disable it."),
    "the gate stayed enabled after the refused off:\n{all}"
  );
  assert!(
    !all.contains(
      "The factory is disabled. The factory group and page disappear on the next client start."
    ),
    "the off note never rendered:\n{all}"
  );
}

#[test]
fn factory_off_proceeds_once_no_runs_are_live() {
  let graph = json!({
      "runs": [factory_run_row("terminal", "done", 0)]
  });
  let steps = vec![
    HeadlessStep::Submit("/factory on".to_string()),
    HeadlessStep::WaitMs(200),
    HeadlessStep::Submit("/factory off".to_string()),
    HeadlessStep::WaitMs(400),
    HeadlessStep::Submit("/factory status".to_string()),
    HeadlessStep::WaitMs(200),
  ];
  let frames = run_plan_config(vec!["factory_activity".to_string()], Some(graph), steps);
  let all = flat_text(&frames);
  assert!(
    all.contains(
      "The factory is disabled. The factory group and page disappear on the next client start."
    ),
    "the off proceeded with only terminal runs:\n{all}"
  );
  assert!(
        all.contains("The factory is disabled (off by default). Run /factory on to enable it (takes effect on the next client start)."),
        "the disabled status read back:\n{all}"
    );
}

#[test]
fn factory_off_refuses_on_a_client_whose_hello_predates_the_gate() {
  let graph = json!({
      "runs": [factory_run_row("live", "running", 1)]
  });
  let steps = vec![
    HeadlessStep::Submit("/factory on".to_string()),
    HeadlessStep::WaitMs(200),
    HeadlessStep::Submit("/factory off".to_string()),
    HeadlessStep::WaitMs(400),
  ];
  // The hello advertises nothing; the daemon still answers the lane.
  let frames = run_plan_config(Vec::new(), Some(graph), steps);
  let all = flat_text(&frames);
  assert!(
    all.contains("Cannot disable the factory while 1 run is still live")
      && all.contains(
        "stop it first (the factory page's stop action or rlm.factory.stop), then /factory off."
      ),
    "the unadvertised-lane guard still refused:\n{all}"
  );
}

#[test]
fn factory_off_proceeds_when_the_lane_cannot_report() {
  let steps = vec![
    HeadlessStep::Submit("/factory on".to_string()),
    HeadlessStep::WaitMs(200),
    HeadlessStep::Submit("/factory off".to_string()),
    HeadlessStep::WaitMs(400),
  ];
  // The mock answers every factory action with empty data: no runs list.
  let frames = run_plan_config(Vec::new(), None, steps);
  let all = flat_text(&frames);
  assert!(
    all.contains(
      "The factory is disabled. The factory group and page disappear on the next client start."
    ),
    "the unreadable count never blocked off:\n{all}"
  );
  assert!(
    !all.contains("Cannot disable the factory"),
    "no refusal without a readable count:\n{all}"
  );
}

#[test]
fn factory_off_refuses_when_the_advertised_lane_cannot_count() {
  let steps = vec![
    HeadlessStep::Submit("/factory on".to_string()),
    HeadlessStep::WaitMs(200),
    HeadlessStep::Submit("/factory off".to_string()),
    HeadlessStep::WaitMs(400),
    HeadlessStep::Submit("/factory status".to_string()),
    HeadlessStep::WaitMs(200),
  ];
  // The lane is advertised; the mock answers every factory action with
  // empty data (a malformed reply the guard reads as an unreadable count).
  let frames = run_plan_config(vec!["factory_activity".to_string()], None, steps);
  let all = flat_text(&frames);
  assert!(
    all.contains(
      "Cannot disable the factory: the live-run count could not be read from the factory lane"
    ),
    "the unreadable count refused the off:\n{all}"
  );
  assert!(
    all.contains("The factory is enabled. Run /factory off to disable it."),
    "the gate stayed enabled after the refused off:\n{all}"
  );
}

#[test]
fn factory_off_proceeds_when_the_kernel_is_not_running() {
  let steps = vec![
    HeadlessStep::Submit("/factory on".to_string()),
    HeadlessStep::WaitMs(200),
    HeadlessStep::Submit("/factory off".to_string()),
    HeadlessStep::WaitMs(400),
    HeadlessStep::Submit("/factory status".to_string()),
    HeadlessStep::WaitMs(200),
  ];
  // The lane is advertised; the mock answers the graph read with the
  // worker arm's exact kernel-not-running refusal.
  let frames = run_plan_config_with_graph_error(
    vec!["factory_activity".to_string()],
    None,
    Some("Kernel is not running".to_string()),
    steps,
  );
  let all = flat_text(&frames);
  assert!(
    all.contains(
      "The factory is disabled. The factory group and page disappear on the next client start."
    ),
    "the no-kernel count never blocked off:\n{all}"
  );
  assert!(
        all.contains("The factory is disabled (off by default). Run /factory on to enable it (takes effect on the next client start)."),
        "the disabled status read back:\n{all}"
    );
  assert!(
    !all.contains("Cannot disable the factory"),
    "no refusal without a kernel to host live runs:\n{all}"
  );
}

fn factory_page_run(id: &str, name: &str) -> Value {
  json!({
      "runId": id,
      "specId": "sw",
      "name": name,
      "state": "running",
      "elapsedMs": 100,
      "machine": { "states": [], "transitions": [] },
      "nodes": [],
      "usage": { "running": 0 },
  })
}

fn alt_a() -> KeyEvent {
  KeyEvent::new(KeyCode::Char('a'), KeyModifiers::ALT)
}

fn dock_right() -> KeyEvent {
  KeyEvent::new(KeyCode::Right, KeyModifiers::NONE)
}

fn down() -> KeyEvent {
  KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)
}

fn enter() -> KeyEvent {
  KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)
}

fn escape() -> KeyEvent {
  KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)
}

#[test]
fn factory_page_picker_keys_paint_the_moved_selection_on_the_key() {
  // Oldest first on the wire; the page reads newest-first, so
  // second-run is the opening selection and first-run is one Down away.
  let graph = json!({
      "runs": [
          factory_page_run("run-old", "first-run"),
          factory_page_run("run-new", "second-run"),
      ]
  });
  let steps = vec![
    // Focus the dock and step to the factory group (subagents ->
    // heartbeats -> shells -> factory); Enter opens the page.
    HeadlessStep::Key(alt_a()),
    HeadlessStep::Key(dock_right()),
    HeadlessStep::Key(dock_right()),
    HeadlessStep::Key(dock_right()),
    HeadlessStep::Key(enter()),
    // The page opens on the feed's live head: the newest run.
    HeadlessStep::WaitRender {
      needle: "factory: second-run".to_string(),
      timeout_ms: 5_000,
    },
    HeadlessStep::Key(down()),
    HeadlessStep::Key(escape()),
    HeadlessStep::WaitMs(200),
  ];
  let frames = run_plan_config(vec!["factory_activity".to_string()], Some(graph), steps);
  let all = flat_text(&frames);
  assert!(
    all.contains("factory: second-run"),
    "the page mounted on the newest run:\n{all}"
  );
  assert!(
    all.contains("> factory: first-run"),
    "the arrow's own repaint painted the moved selection before the page closed:\n{all}"
  );
}
