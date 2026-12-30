use std::path::Path;
use std::sync::Arc;

use eukhe_core::providers::models::roles::{role_model, role_table};
use eukhe_types::model_roles::ModelRole;
use serde_json::{json, Value};

use super::*;
use crate::worker::{Worker, WorkerConfig};

fn worker_config(dir: &Path, script: Option<Value>) -> WorkerConfig {
  WorkerConfig {
    socket_path: dir.join("worker.sock"),
    supervisor_socket_path: std::path::PathBuf::new(),
    token: "token".to_string(),
    worker_instance_id: String::new(),
    active_session_id: "switch-session".to_string(),
    agent_dir: dir.join("agent"),
    recovery_journal_path: dir.join("recovery.jsonl"),
    script,
  }
}

async fn created_worker(dir: &Path, script: Option<Value>) -> Arc<Worker> {
  std::fs::create_dir_all(dir.join("agent")).expect("agent dir");
  let worker = Arc::new(Worker::new(worker_config(dir, script), None));
  let created = worker
    .dispatch("create", &json!({ "noSession": true, "cwd": dir }))
    .await;
  assert!(created.success, "create failed: {created:?}");
  worker
}

fn faux_script(reasoning: bool) -> Value {
  json!({ "modelId": "faux-1", "reasoning": reasoning, "responses": ["ack"] })
}

fn models_fixture(dir: &Path) {
  std::fs::create_dir_all(dir.join("agent")).expect("agent dir");
  std::fs::write(
    dir.join("agent").join("models.json"),
    json!({
        "providers": {
            "local-inference": {
                "api": "openai-completions",
                "baseUrl": "http://127.0.0.1:9/v1",
                "apiKey": "sk-test",
                "models": [
                    { "id": "mock-1", "name": "Mock 1", "api": "openai-completions",
                      "baseUrl": "http://127.0.0.1:9/v1", "contextWindow": 128_000,
                      "maxTokens": 4096 }
                ]
            }
        }
    })
    .to_string(),
  )
  .expect("write models.json");
}

const USER_SETTINGS: &str =
  include_str!("../../../../../engine/tests/fixtures/user_home/settings.json");
const USER_CONFIG: &str = include_str!("../../../../../engine/tests/fixtures/user_home/config.cfg");

fn write_user_files(dir: &Path) {
  std::fs::create_dir_all(dir.join("agent")).expect("agent dir");
  std::fs::write(dir.join("agent").join("settings.json"), USER_SETTINGS).expect("settings");
  std::fs::write(dir.join("agent").join("config.cfg"), USER_CONFIG).expect("config.cfg");
}

fn write_settings(dir: &Path, settings: &Value) {
  std::fs::write(
    dir.join("agent").join("settings.json"),
    settings.to_string(),
  )
  .expect("write settings.json");
}

async fn connection_state(worker: &Worker) -> Value {
  let response = worker.dispatch("get_connection_state", &json!({})).await;
  assert!(response.success, "connection state: {response:?}");
  response.data.expect("connection state data")
}

#[tokio::test]
async fn set_model_refuses_models_outside_the_allowlist() {
  let dir = tempfile::tempdir().expect("tempdir");
  let worker = created_worker(dir.path(), Some(faux_script(false))).await;
  let provider = connection_state(&worker).await["model"]["provider"]
    .as_str()
    .expect("the scripted model's provider")
    .to_string();
  let set_model = json!({ "provider": provider, "modelId": "faux-1" });

  write_settings(dir.path(), &json!({ "allowedModels": ["anthropic/*"] }));
  let response = worker.dispatch("set_model", &set_model).await;
  assert!(!response.success);
  assert_eq!(response.command, "set_model");
  assert_eq!(
        response.error,
        Some(format!(
            "Model \"{provider}/faux-1\" is blocked by the daemon model allowlist (settings \"allowedModels\"); the daemon never falls back to a different model. Allow it in the settings or pick an allowed model."
        ))
    );

  write_settings(
    dir.path(),
    &json!({ "allowedModels": [format!("{provider}/*")] }),
  );
  let response = worker.dispatch("set_model", &set_model).await;
  assert!(response.success, "allowed switch: {response:?}");
  assert_eq!(response.data.expect("model")["id"], "faux-1");

  std::fs::remove_file(dir.path().join("agent").join("settings.json")).expect("remove");
  let response = worker.dispatch("set_model", &set_model).await;
  assert!(response.success, "unrestricted switch: {response:?}");
  let settings = SettingsManager::create(dir.path(), dir.path().join("agent"));
  assert_eq!(
    role_model(settings.cvars(), ModelRole::Chat).selector,
    Some(format!("{provider}/faux-1"))
  );
  assert_eq!(connection_state(&worker).await["model"]["id"], "faux-1");
}

#[tokio::test]
async fn set_model_with_all_roles_runs_every_llm_role_on_it() {
  let dir = tempfile::tempdir().expect("tempdir");
  write_user_files(dir.path());
  let worker = created_worker(dir.path(), Some(faux_script(false))).await;
  let provider = connection_state(&worker).await["model"]["provider"]
    .as_str()
    .expect("the scripted model's provider")
    .to_string();
  let response = worker
    .dispatch(
      "set_model",
      &json!({ "provider": provider, "modelId": "faux-1", "allRoles": true }),
    )
    .await;
  assert!(response.success, "all-roles switch: {response:?}");
  let settings = SettingsManager::create(dir.path(), dir.path().join("agent"));
  let selector = format!("{provider}/faux-1");
  let table: Vec<(ModelRole, Option<String>)> = role_table(settings.cvars())
    .into_iter()
    .map(|row| (row.role, row.selector))
    .collect();
  let expected: Vec<(ModelRole, Option<String>)> = ModelRole::ALL
    .into_iter()
    .map(|role| match role {
      ModelRole::Speech | ModelRole::Dictation => (role, None),
      _ => (role, Some(selector.clone())),
    })
    .collect();
  assert_eq!(
    (
      table,
      std::fs::read_to_string(dir.path().join("agent").join("config.cfg")).expect("config.cfg"),
    ),
    (
      expected,
      format!(
        "set memory.thinking low\n\
                 set defaultThinkingLevel xhigh\n\
                 set modelRoles.all {selector}\n\
                 set defaultProvider {provider}\n\
                 set defaultModel faux-1\n"
      ),
    )
  );
}

#[tokio::test]
async fn set_model_saves_where_the_switch_says() {
  let dir = tempfile::tempdir().expect("tempdir");
  write_user_files(dir.path());
  let worker = created_worker(dir.path(), Some(faux_script(false))).await;
  let provider = connection_state(&worker).await["model"]["provider"]
    .as_str()
    .expect("the scripted model's provider")
    .to_string();
  let response = worker
    .dispatch(
      "set_model",
      &json!({ "provider": provider, "modelId": "faux-1", "save": "none" }),
    )
    .await;
  assert!(response.success, "unsaved switch: {response:?}");
  let untouched = (
    std::fs::read_to_string(dir.path().join("agent").join("settings.json")).expect("settings"),
    std::fs::read_to_string(dir.path().join("agent").join("config.cfg")).expect("config.cfg"),
  );
  let response = worker
    .dispatch(
      "set_model",
      &json!({ "provider": provider, "modelId": "faux-1", "save": "gateway" }),
    )
    .await;
  assert!(response.success, "gateway switch: {response:?}");
  let settings = SettingsManager::create(dir.path(), dir.path().join("agent"));
  let bad = worker
    .dispatch(
      "set_model",
      &json!({ "provider": provider, "modelId": "faux-1", "save": "phone" }),
    )
    .await;
  assert_eq!(
    (
      untouched,
      role_model(settings.cvars(), ModelRole::Gateway).selector,
      role_model(settings.cvars(), ModelRole::Chat).selector,
      bad.error,
    ),
    (
      (USER_SETTINGS.to_owned(), USER_CONFIG.to_owned()),
      Some(format!("{provider}/faux-1")),
      Some("anthropic/claude-fable-5".to_owned()),
      Some("set_model save must be chat, gateway or none".to_owned()),
    )
  );
}

#[tokio::test]
async fn set_model_refuses_an_unsigned_in_provider_with_the_typed_sign_in_error() {
  let dir = tempfile::tempdir().expect("tempdir");
  models_fixture(dir.path());
  let worker = created_worker(dir.path(), None).await;
  let model_id = worker
    .session
    .get()
    .expect("hosted session")
    .deps()
    .models
    .get_models(Some("anthropic"))
    .first()
    .map(|model| model.id.clone())
    .expect("the built-in catalog lists anthropic models");

  let response = worker
    .dispatch(
      "set_model",
      &json!({ "provider": "anthropic", "modelId": model_id }),
    )
    .await;
  assert!(!response.success, "the unsigned provider refuses");
  assert_eq!(
        response.error.as_deref(),
        Some(
            "Provider \"anthropic\" is not signed in. Sign in to the provider (the TUI's /login command), then set the model again."
        )
    );
  assert_eq!(
    response.error_info,
    Some(
      eukhe_types::daemon::DaemonErrorInfo::ModelProviderUnauthenticated {
        provider: "anthropic".to_string(),
      }
    )
  );

  let response = worker
    .dispatch(
      "set_model",
      &json!({ "provider": "anthropic", "modelId": "no-such-model" }),
    )
    .await;
  assert!(!response.success);
  assert_eq!(
    response.error.as_deref(),
    Some("Model not found: anthropic/no-such-model")
  );
  assert_eq!(response.error_info, None);

  let response = worker
    .dispatch(
      "set_model",
      &json!({ "provider": "local-inference", "modelId": "mock-1" }),
    )
    .await;
  assert!(response.success, "signed-in switch: {response:?}");
  assert_eq!(response.data.expect("model")["id"], "mock-1");

  let response = worker
    .dispatch("set_model", &json!({ "modelId": "mock-1" }))
    .await;
  assert_eq!(
    response.error.as_deref(),
    Some("set_model requires a provider")
  );
}

#[tokio::test]
async fn set_thinking_level_switches_clamps_and_persists() {
  let dir = tempfile::tempdir().expect("tempdir");
  let worker = created_worker(dir.path(), Some(faux_script(true))).await;
  let response = worker
    .dispatch("set_thinking_level", &json!({ "level": "high" }))
    .await;
  assert!(response.success, "set high: {response:?}");
  assert_eq!(connection_state(&worker).await["thinkingLevel"], "high");
  let settings = SettingsManager::create(dir.path(), dir.path().join("agent"));
  assert!(matches!(
    settings.get_default_thinking_level(),
    Some(ModelThinkingLevel::High)
  ));

  let response = worker
    .dispatch("set_thinking_level", &json!({ "level": "sideways" }))
    .await;
  assert!(!response.success);
  assert_eq!(
        response.error.as_deref(),
        Some("Invalid thinking level \"sideways\". Valid values: off, minimal, low, medium, high, xhigh, max")
    );

  let plain_dir = tempfile::tempdir().expect("tempdir");
  let plain = created_worker(plain_dir.path(), Some(faux_script(false))).await;
  let response = plain
    .dispatch("set_thinking_level", &json!({ "level": "high" }))
    .await;
  assert!(response.success, "clamped set: {response:?}");
  assert_eq!(connection_state(&plain).await["thinkingLevel"], "off");
}

#[tokio::test]
async fn set_thinking_level_with_the_users_files_saves_the_default() {
  let dir = tempfile::tempdir().expect("tempdir");
  write_user_files(dir.path());
  let worker = created_worker(dir.path(), Some(faux_script(true))).await;
  let response = worker
    .dispatch("set_thinking_level", &json!({ "level": "low" }))
    .await;
  assert!(response.success, "set low: {response:?}");
  let mut settings = SettingsManager::create(dir.path(), dir.path().join("agent"));
  assert_eq!(
    (
      settings.get_default_thinking_level(),
      settings
        .set_default_thinking_level(ModelThinkingLevel::Max)
        .expect("save"),
    ),
    (Some(ModelThinkingLevel::Low), Persisted::Applies)
  );
}

#[test]
fn thinking_levels_wire_names_match_the_enum() {
  for level in THINKING_LEVELS {
    assert!(
      ModelThinkingLevel::parse(level).is_some(),
      "{level} must parse"
    );
  }
  assert!(ModelThinkingLevel::parse("sideways").is_none());
}
