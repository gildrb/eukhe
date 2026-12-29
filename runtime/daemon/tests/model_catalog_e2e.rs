use std::path::Path;
use std::time::Duration;

use serde_json::{json, Value};

#[path = "support/command_client.rs"]
mod command_client;
#[path = "support/daemon.rs"]
mod daemon;
#[path = "support/process.rs"]
mod process;
use daemon::supervisor_command;
use process::Daemon;

static DAEMON_E2E: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn spawn_supervisor(socket: &Path, agent_dir: &Path, package_dir: &Path) -> Daemon {
  std::fs::create_dir_all(agent_dir).expect("agent dir");
  std::fs::create_dir_all(package_dir).expect("package dir");
  Daemon::spawn_bound(
    supervisor_command(socket, agent_dir)
      .env_remove("ANTHROPIC_API_KEY")
      .env_remove("EUKHE_CODING_AGENT_DIR")
      .env("EUKHE_PACKAGE_DIR", package_dir),
    socket,
    Duration::from_secs(10),
  )
}

type Client = command_client::Client<60, 120>;

fn write_models_json(agent_dir: &Path, base_url: &str) {
  std::fs::create_dir_all(agent_dir).expect("agent dir");
  let models = json!({
      "providers": {
          "local-inference": {
              "api": "openai-completions",
              "baseUrl": base_url,
              "apiKey": "sk-catalog-e2e",
              "models": [
                  {
                      "id": "mock-1",
                      "name": "Mock 1",
                      "api": "openai-completions",
                      "baseUrl": base_url,
                      "contextWindow": 128_000,
                      "maxTokens": 4096,
                  }
              ]
          }
      }
  });
  std::fs::write(
    agent_dir.join("models.json"),
    serde_json::to_string_pretty(&models).expect("serialize models.json"),
  )
  .expect("write models.json");
}

fn served_catalog(client: &mut Client, dir: &Path, agent_dir: &Path) -> Value {
  let session_dir = agent_dir.join("sessions");
  let created = client.exchange(
    "create-1",
    &json!({
        "type": "create",
        "config": {
            "cwd": dir.to_string_lossy(),
            "sessionDir": session_dir.to_string_lossy(),
            "noSession": true,
            "name": "catalog",
        },
    }),
  );
  assert!(created["success"].as_bool().unwrap_or(false), "{created}");
  let session_id = created["data"]["id"]
    .as_str()
    .or_else(|| created["data"]["sessionId"].as_str())
    .expect("session id")
    .to_string();
  let response = client.exchange(
    "catalog-1",
    &json!({ "type": "get_model_catalog", "activeSessionId": session_id }),
  );
  assert!(response["success"].as_bool().unwrap_or(false), "{response}");
  response["data"].clone()
}

fn catalog_fields(model: &Value) -> Value {
  let fields = [
    "provider",
    "id",
    "name",
    "api",
    "baseUrl",
    "reasoning",
    "input",
    "cost",
    "contextWindow",
    "maxTokens",
  ];
  fields
    .iter()
    .map(|field| ((*field).to_string(), model[*field].clone()))
    .collect::<serde_json::Map<String, Value>>()
    .into()
}

#[test]
fn a_bundle_without_a_compiled_model_still_lists_it() {
  let _serial = DAEMON_E2E
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner);
  let temp = tempfile::TempDir::new().expect("temp dir");
  let dir = temp.path();
  let agent_dir = dir.join("agent");
  let package_dir = dir.join("package");
  let socket = dir.join("daemon.sock");
  std::fs::create_dir_all(&package_dir).expect("package dir");
  std::fs::write(
    package_dir.join("models.bundled.json"),
    include_str!("../../../integrations/models/tests/fixtures/catalog.v1.json"),
  )
  .expect("write the bundled catalog");
  std::fs::create_dir_all(&agent_dir).expect("agent dir");
  std::fs::write(
    agent_dir.join("auth.json"),
    json!({ "anthropic": { "type": "api_key", "key": "sk-ant-catalog-e2e" } }).to_string(),
  )
  .expect("write auth.json");
  let supervisor = spawn_supervisor(&socket, &agent_dir, &package_dir);
  let mut client = Client::connect_checked(&socket);
  let data = served_catalog(&mut client, dir, &agent_dir);
  let haiku = data["models"]
    .as_array()
    .expect("models array")
    .iter()
    .find(|model| model["provider"] == "anthropic" && model["id"] == "claude-haiku-5-5")
    .map(catalog_fields);
  let mut compiled = serde_json::to_value(
    eukhe_ai::providers::anthropic_models::ANTHROPIC_MODELS
      .get("claude-haiku-5-5")
      .expect("the compiled Claude Haiku 5.5"),
  )
  .expect("serialize the compiled model");
  compiled["cost"]
    .as_object_mut()
    .expect("the compiled cost")
    .remove("tiers");
  assert_eq!(haiku, Some(catalog_fields(&compiled)));
  assert_eq!(data["configuredProviders"], json!(["anthropic"]));
  drop(client);
  drop(supervisor);
}

#[test]
fn daemon_serves_the_local_catalog() {
  let _serial = DAEMON_E2E
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner);
  let temp = tempfile::TempDir::new().expect("temp dir");
  let dir = temp.path();
  let agent_dir = dir.join("agent");
  let socket = dir.join("daemon.sock");
  write_models_json(&agent_dir, "http://127.0.0.1:9/v1");
  let supervisor = spawn_supervisor(&socket, &agent_dir, &dir.join("package"));
  let mut client = Client::connect_checked(&socket);
  let data = served_catalog(&mut client, dir, &agent_dir);
  let models = data["models"].as_array().expect("models array");
  assert!(
    models.len() > 100,
    "the built-in catalog must serve (got {} models)",
    models.len()
  );
  assert!(models
    .iter()
    .any(|model| model["id"] == "mock-1" && model["provider"] == "local-inference"));
  for model in models {
    let entry: eukhe_types::ai::CatalogModel =
      serde_json::from_value(model.clone()).expect("a catalog model");
    assert_eq!(
      (entry.thinking_levels, entry.service_tiers),
      (
        eukhe_ai::models::registry_thinking_levels(&entry.model),
        eukhe_ai::quirks::service_tiers((&entry.model).into()),
      ),
      "{}/{}",
      entry.model.provider,
      entry.model.id
    );
  }
  let mock = models
    .iter()
    .find(|model| model["id"] == "mock-1" && model["provider"] == "local-inference")
    .expect("the models.json model");
  assert_eq!(mock["thinkingLevels"], json!(["off"]));
  let providers: Vec<&str> = data["configuredProviders"]
    .as_array()
    .expect("configuredProviders array")
    .iter()
    .filter_map(Value::as_str)
    .collect();
  assert_eq!(providers, vec!["local-inference"]);
  drop(client);
  drop(supervisor);
}
