#![allow(clippy::too_many_lines)]

mod commands;
mod headless;
mod mock_supervisor;
mod supervisor_wire;
use supervisor_wire::write_json;

use mock_supervisor::MockSupervisor;
use std::path::PathBuf;

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

mod plan;

use eukhe_tui::interactive::{HeadlessStep, InteractiveOptions};
use serde_json::json;

impl MockSupervisor {
  fn serve(self) {
    let (stream, mut writer) = self.accept(&[]);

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
          write_json(
            &mut writer,
            &json!({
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
                            "sessionName": "esc ladder",
                            "model": null,
                            "isStreaming": false,
                            "isCompacting": false,
                            "sessionActions": {
                                "queuedCount": 0,
                                "steering": [],
                                "followUps": [],
                            },
                        },
                        "messages": [],
                        "lastEventSequence": 0,
                        "lastEventCursor": null,
                    },
                    "client": { "id": "mock", "capabilities": [] },
                    "lastEventSequence": 0,
                    "lastEventCursor": null,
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
                "data": { "commands": [] },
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
        "get_session_tree" => {
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": "get_session_tree",
                "success": true,
                "data": {
                    "flatNodes": [
                        {
                            "entry": {
                                "type": "message",
                                "id": "n0",
                                "parentId": null,
                                "timestamp": "2024-01-01T00:00:00.000Z",
                                "message": {
                                    "role": "user",
                                    "content": "first",
                                    "timestamp": 0,
                                },
                            },
                        },
                        {
                            "entry": {
                                "type": "message",
                                "id": "n1",
                                "parentId": "n0",
                                "timestamp": "2024-01-01T00:00:01.000Z",
                                "message": {
                                    "role": "assistant",
                                    "content": [{ "type": "text", "text": "second" }],
                                    "api": "scripted",
                                    "provider": "scripted",
                                    "model": "faux-1",
                                    "usage": {
                                        "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 0,
                                        "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 },
                                    },
                                    "stopReason": "stop",
                                    "timestamp": 1,
                                },
                            },
                        },
                    ],
                    "leafId": "n1",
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

struct StubSettings;

impl eukhe_tui::client_settings::ClientSettings for StubSettings {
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
    "auto".to_string()
  }
  fn set_default_service_tier(&self, _tier: &str) -> Result<()> {
    Ok(())
  }
  fn chat_detail(&self) -> String {
    "collapsed".to_string()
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

fn options(socket: PathBuf) -> InteractiveOptions {
  InteractiveOptions {
    client_settings: Some(std::sync::Arc::new(StubSettings)),
    ..headless::options(socket)
  }
}

fn esc() -> HeadlessStep {
  HeadlessStep::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
}

use plan::run_plan;

const TREE_PANE: &str = "Session Tree";

#[test]
fn repeated_escape_converges_to_the_inert_empty_state() {
  let mut steps = vec![HeadlessStep::WaitMs(300)];
  for _ in 0..60 {
    steps.push(esc());
  }
  steps.push(HeadlessStep::WaitMs(200));
  let frames = run_plan(steps);

  let tree_frames = frames
    .iter()
    .filter(|frame| frame.contains(TREE_PANE))
    .count();
  assert_eq!(
        tree_frames, 1,
        "the double-Esc gesture opens the tree selector exactly once; a cycling ladder reopens it every second press"
    );

  let last = frames.last().expect("the run captured frames");
  assert!(
    !last.contains(TREE_PANE),
    "the final frame is the inert empty editor, not the reopened selector: {last}"
  );
  assert!(
    last.contains('>') && !last.contains("No entries in session"),
    "the final frame shows the empty prompt, not a tree or note row: {last}"
  );
}

#[test]
fn a_non_escape_key_re_arms_the_double_escape_gesture() {
  let mut steps = vec![HeadlessStep::WaitMs(300)];
  for _ in 0..60 {
    steps.push(esc());
  }
  steps.push(HeadlessStep::Key(KeyEvent::new(
    KeyCode::Right,
    KeyModifiers::NONE,
  )));
  steps.push(esc());
  steps.push(esc());
  // The dismissal press: the fresh chain's selector closes the same way.
  steps.push(esc());
  steps.push(HeadlessStep::WaitMs(200));
  let frames = run_plan(steps);

  let tree_frames = frames
    .iter()
    .filter(|frame| frame.contains(TREE_PANE))
    .count();
  assert_eq!(
    tree_frames, 2,
    "the gesture fires once per input chain: the first chain's open plus the re-armed second"
  );

  let last = frames.last().expect("the run captured frames");
  assert!(
    !last.contains(TREE_PANE),
    "the second chain's selector also dismisses back to the empty editor: {last}"
  );
}
