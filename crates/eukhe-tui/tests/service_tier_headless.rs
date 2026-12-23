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
use empty_session::snapshot::Snapshot;

mod plan;

use eukhe_tui::interactive::{HeadlessStep, InteractiveOptions};
use serde_json::{json, Value};

fn openrouter_model_value() -> Value {
  json!({
      "id": "openai/gpt-5.5",
      "name": "OpenAI: GPT-5.5",
      "api": "openai-completions",
      "provider": "openrouter",
      "baseUrl": "https://openrouter.ai/api/v1",
      "reasoning": true,
      "input": ["text"],
      "cost": { "input": 5, "output": 30, "cacheRead": 0.5, "cacheWrite": 0 },
      "contextWindow": 272_000,
      "maxTokens": 128_000,
      "thinkingLevels": ["off", "minimal", "low", "medium", "high"],
      "serviceTiers": ["default", "flex", "priority"]
  })
}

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
          write_json(&mut writer, &attach_data(id));
        }
        "set_service_tier" => {
          // The daemon arm answers success with no data; the
          // follow-up get_state read reports the applied tier.
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": "set_service_tier",
                "success": true,
                "data": {},
            }),
          );
        }
        "get_model_catalog" => {
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": "get_model_catalog",
                "success": true,
                "data": {
                    "models": [openrouter_model_value()],
                    "configuredProviders": ["openrouter"],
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
                    "serviceTier": "flex",
                    "availableServiceTiers": ["default", "flex", "priority"],
                    "steeringMode": "one-at-a-time",
                    "model": { "id": "openai/gpt-5.5", "provider": "openrouter" },
                    "isStreaming": false,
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

fn attach_data(id: &str) -> Value {
  empty_session::attach_data(
    id,
    Snapshot {
      model: json!({ "id": "openai/gpt-5.5", "provider": "openrouter" }),
      ..Snapshot::from("tier session")
    },
  )
}

fn openrouter_catalog() -> Vec<eukhe_types::ai::CatalogModel> {
  serde_json::from_value(openrouter_model_value())
    .map(|model| vec![model])
    .expect("catalog model")
}

fn options(socket: PathBuf) -> InteractiveOptions {
  InteractiveOptions {
    model_catalog: openrouter_catalog(),
    ..headless::options(socket)
  }
}

use plan::run_plan;

#[test]
fn tier_command_shows_applies_and_rejects() {
  // The leading settle (the sibling harnesses' pattern): the attach
  // must land its model + provider before the first submit reads them.
  let steps = vec![
    HeadlessStep::WaitMs(400),
    HeadlessStep::Submit("/tier".to_string()),
    HeadlessStep::WaitMs(200),
    HeadlessStep::Submit("/tier scale".to_string()),
    HeadlessStep::WaitMs(200),
    HeadlessStep::Submit("/tier flex".to_string()),
    HeadlessStep::WaitMs(300),
  ];
  let frames = run_plan(steps);
  assert!(!frames.is_empty(), "frames were captured");
  let all = frames.join("\n");
  // No argument: the current tier with the model's available tiers.
  assert!(
    all.contains("Service tier: default (available: default, flex, priority)"),
    "the show note rendered:\n{all}"
  );
  assert!(
    all.contains("Service tier 'scale' is not available for the current model"),
    "the unsupported error rendered:\n{all}"
  );
  assert!(
    all.contains("Available: default, flex,"),
    "the error lists the available tiers:\n{all}"
  );
  // `flex` applies through the daemon switch; the state refresh reports
  // the applied tier and the status line's model badge shows it.
  assert!(
    all.contains("Service tier: flex"),
    "the applied-tier note rendered:\n{all}"
  );
  assert!(
    frames
      .iter()
      .any(|frame| frame.contains("[M] openai/gpt-5.5 flex")),
    "the model badge rendered the applied tier:\n{all}"
  );
}
