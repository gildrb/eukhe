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

use eukhe_tui::interactive::{
  run_interactive, HeadlessPlan, HeadlessStep, InteractiveOptions, UiMode,
};
use eukhe_types::ai::CatalogModel;
use serde_json::{json, Value};

fn duplicate_id_model(provider: &str, name: &str) -> CatalogModel {
  serde_json::from_value(json!({
      "id": "z-ai/glm-5.3", "name": name, "api": "openai-completions", "provider": provider,
      "baseUrl": "https://example.invalid/v1", "reasoning": false,
      "input": ["text"],
      "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
      "contextWindow": 128_000, "maxTokens": 4096,
      "thinkingLevels": ["off"], "serviceTiers": ["default"],
  }))
  .expect("mock model deserializes")
}

fn duplicate_id_catalog() -> Vec<CatalogModel> {
  vec![
    duplicate_id_model("openrouter", "GLM 5.3 Open"),
    duplicate_id_model("local-inference", "GLM 5.3 Local"),
  ]
}

struct MockSupervisor {
  listener: UnixListener,
  catalog: Vec<CatalogModel>,
}

impl MockSupervisor {
  fn bind(socket: &std::path::Path, catalog: Vec<CatalogModel>) -> Self {
    MockSupervisor {
      listener: UnixListener::bind(socket).expect("bind mock socket"),
      catalog,
    }
  }

  fn serve(self, stalled: bool) -> (usize, usize) {
    let mut catalogs = 0;
    let mut states = 0;
    let (stream, _) = self.listener.accept().expect("accept");
    let write_stream = stream.try_clone().expect("clone mock socket");
    let mut writer = write_stream;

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
          write_json(&mut writer, &Self::attach_data(id));
        }
        "get_model_catalog" if stalled => catalogs += 1,
        "get_connection_state" if stalled => states += 1,
        "get_model_catalog" => {
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": "get_model_catalog",
                "success": true,
                "data": {
                    "models": self.catalog,
                    "configuredProviders": ["local-inference", "openrouter"],
                },
            }),
          );
        }
        "get_state" | "get_connection_state" => {
          write_json(&mut writer, &Self::state_data(id, command_type));
        }
        "prompt" => {
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": "prompt",
                "success": true,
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
    (catalogs, states)
  }

  fn attach_data(id: &str) -> Value {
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
                    "sessionName": "provider session",
                    "model": { "id": "z-ai/glm-5.3", "provider": "local-inference" },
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

  fn state_data(id: &str, command: &str) -> Value {
    json!({
        "type": "response",
        "id": id,
        "command": command,
        "success": true,
        "data": {
            "model": { "id": "z-ai/glm-5.3", "provider": "local-inference" },
            "isStreaming": false,
            "isCompacting": false,
            "sessionActions": { "queuedCount": 0, "steering": [], "followUps": [] },
        },
    })
  }
}

fn options(socket: PathBuf, catalog: Vec<CatalogModel>) -> InteractiveOptions {
  let mut configured_providers = std::collections::HashSet::new();
  configured_providers.insert("local-inference".to_string());
  configured_providers.insert("openrouter".to_string());
  InteractiveOptions {
    model_catalog: catalog,
    model_configured_providers: configured_providers,
    ..headless::options(socket)
  }
}

fn run_plan(steps: Vec<HeadlessStep>, catalog: Vec<CatalogModel>, stalled: bool) -> Vec<String> {
  std::env::remove_var("TMUX");
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("tui.sock");
  let supervisor = MockSupervisor::bind(&socket, duplicate_id_catalog());
  let handle = std::thread::spawn(move || supervisor.serve(stalled));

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
    .block_on(async {
      let run = run_interactive(options(socket, catalog), UiMode::Headless(plan));
      if stalled {
        tokio::time::timeout(std::time::Duration::from_secs(1), run)
          .await
          .expect("picker open and typing must not wait for provider replies")
      } else {
        run.await
      }
    })
    .expect("interactive run");
  drop(runtime);
  let requests = handle.join().expect("mock supervisor finished");
  if stalled {
    assert_eq!(requests, (1, 1));
  }
  outcome.frames
}

#[test]
fn the_picker_marks_the_sessions_own_provider_current() {
  let frames = run_plan(
    vec![
      HeadlessStep::Submit("/model".to_string()),
      HeadlessStep::WaitRender {
        needle: "GLM 5.3 Local".to_string(),
        timeout_ms: 30_000,
      },
    ],
    duplicate_id_catalog(),
    false,
  );
  let last = frames.last().expect("a frame with the picker open");
  let rows: Vec<&str> = last.split('\n').collect();
  let local_row = rows
    .iter()
    .find(|row| row.contains("GLM 5.3 Local"))
    .expect("the local-inference row renders");
  assert!(
    local_row.contains("current") && local_row.contains("local-inference"),
    "the session's own provider's row is the current model: {local_row}"
  );
  assert!(
    local_row.starts_with('>'),
    "the selection band lands on the session's own provider's row: {local_row}"
  );
  let open_row = rows
    .iter()
    .find(|row| row.contains("GLM 5.3 Open"))
    .expect("the openrouter row renders");
  assert!(
    !open_row.contains("current"),
    "another provider's same-id row is NOT the current model: {open_row}"
  );
  assert!(
    !open_row.starts_with('>'),
    "another provider's same-id row is NOT selected: {open_row}"
  );
}

#[test]
fn cold_picker_paints_and_accepts_input_while_catalog_and_state_are_stalled() {
  let frames = run_plan(
    vec![
      HeadlessStep::Submit("/model".into()),
      HeadlessStep::WaitRender {
        needle: "Loading models...".into(),
        timeout_ms: 900,
      },
      HeadlessStep::Type("zebra".into()),
      HeadlessStep::WaitRender {
        needle: "zebra".into(),
        timeout_ms: 900,
      },
    ],
    Vec::new(),
    true,
  );
  let mut loading = frames
    .iter()
    .filter(|frame| frame.contains("Loading models..."));
  assert!(loading.any(|frame| frame.contains("Search models")));
  assert!(loading.any(|frame| frame.contains("zebra")));
}

#[test]
fn cached_picker_filters_duplicate_ids_while_catalog_and_state_are_stalled() {
  let mut catalog = duplicate_id_catalog();
  let template = duplicate_id_model("alternative", "Alternate model");
  catalog.extend((0..2_000).map(|id| {
    let mut entry = template.clone();
    entry.model.id = format!("alternate/{id}").into();
    entry
  }));
  let frames = run_plan(
    vec![
      HeadlessStep::Submit("/model".into()),
      HeadlessStep::WaitRender {
        needle: "GLM 5.3 Local".into(),
        timeout_ms: 900,
      },
      HeadlessStep::Type("openrouter".into()),
      HeadlessStep::WaitGone {
        needle: "GLM 5.3 Local".into(),
        timeout_ms: 900,
      },
    ],
    catalog,
    true,
  );
  let filtered = frames.last().expect("filtered picker");
  assert!(!filtered.contains("GLM 5.3 Local"));
  assert!(filtered
    .lines()
    .any(|line| line.starts_with('>') && line.contains("GLM 5.3 Open")));
}
