use std::path::Path;

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_types::daemon::DaemonServerCapability;

use eukhe_core::durable::rlm::factory::FactoryActivityRequest;
use eukhe_core::durable::rlm::kernel_factory_activity;
use serde_json::Value;

use crate::worker::{CommandResult, Worker};
use anyhow::bail;

pub(crate) fn factory_lane_enabled(agent_dir: &Path) -> bool {
  eukhe_core::settings::SettingsManager::create(
    std::env::current_dir().unwrap_or_default(),
    agent_dir,
  )
  .get_factory_enabled()
}

pub(crate) fn advertised_server_capabilities(agent_dir: &Path) -> Vec<DaemonServerCapability> {
  let mut capabilities = crate::protocol::default_server_capabilities();
  if !factory_lane_enabled(agent_dir) {
    capabilities.retain(|capability| *capability != DaemonServerCapability::FactoryActivity);
  }
  capabilities
}

impl Worker {
  pub(crate) async fn handle_factory_activity(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let action = payload
      .get("action")
      .and_then(Value::as_str)
      .unwrap_or_default();

    if action.is_empty() {
      bail!("action is required");
    }
    let request = FactoryActivityRequest::parse(
      action,
      payload.get("runId").and_then(Value::as_str),
      payload.get("specId").and_then(Value::as_str),
      payload.get("timeoutMs").and_then(Value::as_u64),
    )
    .map_err(|error| anyhow::anyhow!("{error:#}"))?;
    let main = hosted.main()?;
    let result =
      kernel_factory_activity(hosted.deps(), &main, request, &BACKGROUND_CONTEXT).await?;
    Ok(Some(result))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_factory_lane_stays_unadvertised_until_enabled() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let agent_dir = dir.path().join("agent");
    std::fs::create_dir_all(&agent_dir).expect("agent dir");

    let disabled = advertised_server_capabilities(&agent_dir);
    assert!(
      !disabled.contains(&DaemonServerCapability::FactoryActivity),
      "the default factory gate stays off: {disabled:?}"
    );

    let settings = serde_json::json!({ "factory": { "enabled": true } });
    std::fs::write(
      agent_dir.join("settings.json"),
      serde_json::to_string(&settings).expect("serialize"),
    )
    .expect("write settings");
    let enabled = advertised_server_capabilities(&agent_dir);
    assert!(
      enabled.contains(&DaemonServerCapability::FactoryActivity),
      "the enabled factory advertises its lane: {enabled:?}"
    );

    let off = serde_json::json!({ "factory": { "enabled": false } });
    std::fs::write(
      agent_dir.join("settings.json"),
      serde_json::to_string(&off).expect("serialize"),
    )
    .expect("write settings");
    let disabled_again = advertised_server_capabilities(&agent_dir);
    assert!(
      !disabled_again.contains(&DaemonServerCapability::FactoryActivity),
      "the disabled factory lane leaves the advertisement: {disabled_again:?}"
    );
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn factory_activity_validates_and_never_boots_a_kernel() {
    let (_dir, worker) =
      crate::durable_test_support::created_worker("factory-session", serde_json::json!(["ack"]))
        .await;
    let session = serde_json::json!({ "activeSessionId": "factory-session" });
    let missing = worker.dispatch("factory_activity", &session).await;
    assert_eq!(missing.error.as_deref(), Some("action is required"));
    let unknown = worker
      .dispatch(
        "factory_activity",
        &serde_json::json!({ "activeSessionId": "factory-session", "action": "nope" }),
      )
      .await;
    assert_eq!(
      unknown.error.as_deref(),
      Some("unknown factory activity action")
    );
    let graph = worker
      .dispatch(
        "factory_activity",
        &serde_json::json!({ "activeSessionId": "factory-session", "action": "graph" }),
      )
      .await;
    assert_eq!(graph.error.as_deref(), Some("Kernel is not running"));
  }
}
