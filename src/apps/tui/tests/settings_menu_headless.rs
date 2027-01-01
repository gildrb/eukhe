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
use std::sync::{Arc, Mutex};

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
mod empty_session;
use empty_session::attach_data;

use eukhe_tui::interactive::{
  run_interactive, HeadlessPlan, HeadlessStep, InteractiveOptions, UiMode,
};
use serde_json::json;

const RULE: &str = "-";

impl MockSupervisor {
  fn serve(self, stall: Option<&str>) -> bool {
    let mut pending = false;
    let (stream, mut writer) = self.accept(&[]);

    for request in commands::read(stream) {
      let (id, command_type, _) = request.parts();
      if stall == Some(command_type) {
        pending = true;
        continue;
      }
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
        "get_commands" => {
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": "get_commands",
                "success": true,
                "data": { "commands": [] }
            }),
          );
        }
        "attach" => {
          write_json(&mut writer, &attach_data(id, "settings session"));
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
        "get_connection_state" => {
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": "get_connection_state",
                "success": true,
                "data": {
                    "activeSessionId": "s1",
                    "sessionId": "sess-1",
                    "sessionName": "settings session",
                    "autoCompactionEnabled": true,
                    "steeringMode": "all",
                    "followUpMode": "one-at-a-time",
                    "thinkingLevel": "low",
                    "availableThinkingLevels": ["low", "high"],
                    "isStreaming": false,
                },
            }),
          );
        }
        "detach" => {
          write_json(
            &mut writer,
            &json!({
                "type": "response", "id": id, "command": "detach", "success": true,
            }),
          );
        }
        _ => {
          write_json(
            &mut writer,
            &json!({
                "type": "response", "id": id, "command": command_type, "success": true, "data": {},
            }),
          );
        }
      }
    }
    pending
  }
}

struct RecordingSettings {
  writes: Mutex<Vec<String>>,
}

impl Default for RecordingSettings {
  fn default() -> Self {
    Self {
      writes: Mutex::new(Vec::new()),
    }
  }
}

impl RecordingSettings {
  fn record(&self, entry: &str) -> Result<()> {
    self
      .writes
      .lock()
      .expect("writes lock")
      .push(entry.to_string());
    Ok(())
  }

  fn log(&self) -> Vec<String> {
    self.writes.lock().expect("writes lock").clone()
  }
}

impl eukhe_tui::client_settings::ClientSettings for RecordingSettings {
  fn theme(&self) -> Option<String> {
    None
  }
  fn set_theme(&self, theme: &str) -> Result<()> {
    self.record(&format!("theme={theme}"))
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
  fn set_autocomplete_max_visible(&self, _max_visible: u64) -> Result<()> {
    Ok(())
  }
  fn quiet_startup(&self) -> bool {
    false
  }
  fn set_quiet_startup(&self, quiet: bool) -> Result<()> {
    self.record(&format!("quiet-startup={quiet}"))
  }
  fn idle_eviction_minutes(&self) -> String {
    "90".to_string()
  }
  fn set_idle_eviction_minutes(&self, value: &str) -> Result<()> {
    self.record(&format!("idle-eviction-minutes={value}"))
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
    false
  }
  fn set_factory_enabled(&self, _enabled: bool) -> Result<()> {
    Ok(())
  }
  fn warnings_anthropic_extra_usage(&self) -> bool {
    true
  }
  fn set_warnings_anthropic_extra_usage(&self, _enabled: bool) -> Result<()> {
    Ok(())
  }
}

fn options(socket: PathBuf, settings: Arc<RecordingSettings>) -> InteractiveOptions {
  InteractiveOptions {
    client_settings: Some(settings),
    ..headless::options(socket)
  }
}

fn run_plan(steps: Vec<HeadlessStep>) -> (Vec<String>, Arc<RecordingSettings>) {
  run_with_stall(steps, None)
}

fn run_with_stall(
  steps: Vec<HeadlessStep>,
  stall: Option<&'static str>,
) -> (Vec<String>, Arc<RecordingSettings>) {
  std::env::remove_var("TMUX");
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("tui.sock");
  let supervisor = MockSupervisor::bind(&socket);
  let handle = std::thread::spawn(move || supervisor.serve(stall));

  let settings = Arc::new(RecordingSettings::default());
  let runtime = tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .expect("tokio runtime");
  let plan = HeadlessPlan {
    steps,
    width: 100,
    height: 30,
  };
  let started = std::time::Instant::now();
  let outcome = runtime
    .block_on(run_interactive(
      options(socket, settings.clone()),
      UiMode::Headless(plan),
    ))
    .expect("interactive run");
  let elapsed = started.elapsed();
  let pending = handle.join().expect("mock supervisor finished");
  if let Some(command) = stall {
    assert!(pending, "{command} was not requested");
    assert!(
      elapsed < std::time::Duration::from_secs(1),
      "{command}: {elapsed:?}"
    );
  }
  (outcome.frames, settings)
}

fn key(code: KeyCode) -> KeyEvent {
  KeyEvent::new(code, KeyModifiers::NONE)
}

fn frame_rows(frame: &str) -> Vec<String> {
  frame
    .split('\n')
    .map(|row| row.trim_end().to_string())
    .collect()
}

fn frame_with(frames: &[String], needle: &str) -> Vec<String> {
  frames
    .iter()
    .rev()
    .find(|frame| frame.contains(needle))
    .map_or_else(
      || panic!("no frame contains {needle:?}"),
      |frame| frame_rows(frame),
    )
}

fn open_settings() -> Vec<HeadlessStep> {
  vec![
    HeadlessStep::WaitMs(300),
    HeadlessStep::Submit("/settings".to_string()),
    HeadlessStep::WaitRender {
      needle: "General".to_string(),
      timeout_ms: 5000,
    },
  ]
}

fn rendered(needle: &str) -> HeadlessStep {
  HeadlessStep::WaitRender {
    needle: needle.to_string(),
    timeout_ms: 750,
  }
}

#[test]
fn cold_open_navigation_search_and_close_paint_before_connection_state_replies() {
  let (frames, _) = run_with_stall(
    vec![
      HeadlessStep::FrameGate,
      HeadlessStep::Submit("/settings".to_string()),
      rendered("> Auto-compact"),
      HeadlessStep::Key(key(KeyCode::Tab)),
      rendered("> Thinking level"),
      HeadlessStep::Type("tran".to_string()),
      rendered("> Transport"),
      HeadlessStep::Key(key(KeyCode::Esc)),
      HeadlessStep::WaitGone {
        needle: "Type to search".to_string(),
        timeout_ms: 750,
      },
    ],
    Some("get_connection_state"),
  );
  let mut frames = frames.iter();
  for needle in ["> Auto-compact", "> Thinking level", "> Transport"] {
    assert!(frames.any(|frame| frame.contains(needle)), "{needle}");
  }
  assert!(frames.any(|frame| !frame.contains("Type to search")));
}

#[test]
fn a_stalled_save_does_not_hold_the_changed_row_or_next_selection() {
  let (frames, _) = run_with_stall(
    vec![
      HeadlessStep::FrameGate,
      HeadlessStep::Submit("/settings".to_string()),
      rendered("> Auto-compact"),
      HeadlessStep::WaitGone {
        needle: "Loading...".to_string(),
        timeout_ms: 750,
      },
      HeadlessStep::Key(key(KeyCode::Right)),
      HeadlessStep::Key(key(KeyCode::Down)),
      rendered("> Steering mode"),
    ],
    Some("set_auto_compaction"),
  );
  let rows = frame_with(&frames, "> Steering mode");
  assert!(rows
    .iter()
    .any(|row| row.contains("Auto-compact") && row.ends_with("false")));
}

#[test]
fn the_settings_page_renders_the_spacing_and_the_new_keys() {
  let (frames, _) = run_plan(open_settings());
  let rows = frame_with(&frames, "Type to search");
  let strip_index = rows
    .iter()
    .position(|row| row.starts_with("  1 General"))
    .expect("the tab strip renders");
  assert_eq!(
    rows[strip_index], "  1 General    2 Models    3 Display    4 Terminal    5 Editor    6 Agents",
    "the tabs sit four spaces apart (the spacing pass)"
  );
  assert_eq!(rows[strip_index - 1], "", "the blank above the strip");
  assert_eq!(
    rows[strip_index - 2],
    RULE.repeat(100),
    "the search field's bottom rule rides above the blank"
  );
  assert_eq!(rows[strip_index + 1], "", "the blank below the strip");
  assert!(
    rows[strip_index + 2].starts_with("> Auto-compact"),
    "the settings list begins below the blank"
  );
  let hint_index = rows
    .iter()
    .position(|row| row.starts_with("  Type to search"))
    .expect("the hint row renders");
  assert_eq!(
    rows[hint_index - 1],
    RULE.repeat(100),
    "the separator rule rides below the description, above the hint"
  );
  assert!(
    rows[hint_index - 2].starts_with("  Automatically compact"),
    "the description rides above the rule with its padding"
  );
  assert!(
    rows[hint_index]
      .starts_with("  Type to search - Tab/1-6 tabs - left/right/Enter/Space change - Esc close"),
    "the hint names the Tab/number tab keys and the arrow value keys: {:?}",
    rows[hint_index]
  );
}

#[test]
fn the_arrows_cycle_values_and_the_writes_persist() {
  let mut steps = open_settings();
  for _ in 0..3 {
    steps.push(HeadlessStep::Key(key(KeyCode::Down)));
  }
  steps.push(HeadlessStep::WaitMs(100));
  steps.push(HeadlessStep::Key(key(KeyCode::Right)));
  steps.push(HeadlessStep::WaitMs(100));
  steps.push(HeadlessStep::Key(key(KeyCode::Left)));
  steps.push(HeadlessStep::WaitMs(100));
  steps.push(HeadlessStep::Key(key(KeyCode::Enter)));
  steps.push(HeadlessStep::WaitMs(100));
  steps.push(HeadlessStep::Key(key(KeyCode::Char('6'))));
  steps.push(HeadlessStep::WaitMs(100));
  steps.push(HeadlessStep::Key(key(KeyCode::Down)));
  steps.push(HeadlessStep::Key(key(KeyCode::Down)));
  steps.push(HeadlessStep::Key(key(KeyCode::Right)));
  steps.push(HeadlessStep::WaitMs(100));
  steps.push(HeadlessStep::Key(key(KeyCode::Left)));
  steps.push(HeadlessStep::WaitMs(150));
  let (frames, settings) = run_plan(steps);
  let rows = frame_with(&frames, "Quiet startup");
  let row = rows
    .iter()
    .find(|row| row.contains("Quiet startup"))
    .expect("the quiet-startup row renders");
  assert!(row.contains("true"), "the cycled value shows: {row}");
  assert_eq!(
    settings.log(),
    vec![
      "quiet-startup=true",
      "quiet-startup=false",
      "quiet-startup=true",
      "idle-eviction-minutes=180",
      "idle-eviction-minutes=90",
    ],
    "every arrow cycle persisted through the settings seam"
  );
}

#[test]
fn tab_and_the_number_keys_move_the_tabs_not_the_arrows() {
  let mut steps = open_settings();
  steps.push(HeadlessStep::Key(key(KeyCode::Right)));
  steps.push(HeadlessStep::WaitMs(100));
  steps.push(HeadlessStep::Key(key(KeyCode::Tab)));
  steps.push(HeadlessStep::WaitMs(100));
  steps.push(HeadlessStep::Key(key(KeyCode::Char('1'))));
  steps.push(HeadlessStep::WaitMs(100));
  steps.push(HeadlessStep::Key(key(KeyCode::Char('3'))));
  steps.push(HeadlessStep::WaitMs(150));
  let (frames, _) = run_plan(steps);
  let after_right = frame_with(&frames, "Auto-compact");
  assert!(after_right.iter().any(|row| row.contains("Steering mode")));
  assert!(!after_right.iter().any(|row| row.contains("Transport")));
  let after_tab = frame_with(&frames, "Transport");
  assert!(after_tab.iter().any(|row| row.contains("Thinking level")));
  assert!(frame_with(&frames, "Warnings")
    .iter()
    .any(|row| row.contains("Quiet startup")));
  let display = frame_with(&frames, "Mermaid diagrams");
  assert!(display.iter().any(|row| row.contains("Theme")));
}

#[test]
fn opening_into_a_setting_keeps_the_top_rule_and_the_padding() {
  let mut steps = open_settings();
  steps.push(HeadlessStep::Key(key(KeyCode::Char('2'))));
  steps.push(HeadlessStep::WaitMs(100));
  steps.push(HeadlessStep::Key(key(KeyCode::Enter)));
  steps.push(HeadlessStep::WaitRender {
    needle: "Thinking Level".to_string(),
    timeout_ms: 5000,
  });
  steps.push(HeadlessStep::WaitMs(150));
  let (frames, _) = run_plan(steps);
  let rows = frame_with(&frames, "Thinking Level");
  let title_index = rows
    .iter()
    .position(|row| row == "  Thinking Level")
    .expect("the submenu title renders with its padding");
  assert_eq!(
    rows[title_index - 1],
    RULE.repeat(100),
    "the menu's top rule stays over the submenu"
  );
  let description = rows
    .iter()
    .find(|row| row.starts_with("  Select reasoning depth"))
    .expect("the padded description renders");
  assert!(description.contains("Select reasoning depth for thinking-capable models"));
  assert!(rows.iter().any(|row| row.contains("> low")));
  assert!(rows.iter().any(|row| row.contains("high")));
  assert!(rows
    .iter()
    .any(|row| row.starts_with("  Enter select - Esc back")));
}

#[test]
fn a_no_match_query_backspaces_away_and_space_still_cycles() {
  let mut steps = open_settings();
  for c in ['z', 'q', 'x'] {
    steps.push(HeadlessStep::Key(key(KeyCode::Char(c))));
  }
  steps.push(HeadlessStep::WaitRender {
    needle: "No matching settings".to_string(),
    timeout_ms: 5000,
  });
  for _ in 0..3 {
    steps.push(HeadlessStep::Key(key(KeyCode::Backspace)));
  }
  steps.push(HeadlessStep::WaitRender {
    needle: "Auto-compact".to_string(),
    timeout_ms: 5000,
  });
  steps.push(HeadlessStep::Key(key(KeyCode::Char(' '))));
  steps.push(HeadlessStep::WaitMs(300));
  let (frames, _) = run_plan(steps);
  let rows = frame_rows(frames.last().expect("the run captured frames"));
  let row = rows
    .iter()
    .find(|row| row.contains("Auto-compact"))
    .expect("the settings rows return once the query is backspaced away");
  assert!(
    row.contains("false"),
    "Space still cycles the selected row: {row}"
  );
}
