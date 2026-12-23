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
use headless::options;
use supervisor_wire::write_json;

use mock_supervisor::MockSupervisor;

mod empty_session;
use empty_session::attach_data;

mod plan;

use eukhe_tui::interactive::HeadlessStep;
use serde_json::{json, Value};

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
          write_json(&mut writer, &attach_data(id, "plugins session"));
        }
        "get_mcp_connections" => {
          write_json(&mut writer, &roster_data(id));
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

fn roster_data(id: &str) -> Value {
  json!({
      "type": "response",
      "id": id,
      "command": "get_mcp_connections",
      "success": true,
      "data": {
          "services": [
              {
                  "serviceId": "github",
                  "label": "GitHub",
                  "connectionStatus": "not_connected",
                  "connectable": true,
                  "connectionIds": [],
              },
              {
                  "serviceId": "linear",
                  "label": "Linear",
                  "connectionStatus": "not_connected",
                  "connectable": true,
                  "connectionIds": [],
              },
          ],
          "connections": [],
      },
  })
}

use plan::run_plan;

#[test]
fn plugins_opens_the_catalog_view() {
  let steps = vec![
    HeadlessStep::Submit("/plugins".to_string()),
    HeadlessStep::WaitMs(300),
  ];
  let frames = run_plan(steps);
  assert!(!frames.is_empty(), "frames were captured");
  let all = frames.join("\n");
  assert!(
    all.contains("Search MCP connections"),
    "the catalog view's search field rendered:\n{all}"
  );
  assert!(
    all.contains("GitHub") && all.contains("Linear"),
    "both service cards rendered:\n{all}"
  );
}

#[test]
fn plugins_argument_prefills_the_search() {
  let steps = vec![
    HeadlessStep::Submit("/plugins lin".to_string()),
    HeadlessStep::WaitMs(300),
  ];
  let frames = run_plan(steps);
  assert!(!frames.is_empty(), "frames were captured");
  let filtered = frames
    .iter()
    .rev()
    .find(|frame| frame.contains("Linear"))
    .expect("the matching service row rendered");
  assert!(
    filtered.contains(" > lin"),
    "the catalog search is prefilled with the query:\n{filtered}"
  );
  assert!(
    filtered.contains("Linear"),
    "the matching row stayed after the prefilled search:\n{filtered}"
  );
  assert!(
    !filtered.contains("GitHub"),
    "the non-matching row is filtered out:\n{filtered}"
  );
}
