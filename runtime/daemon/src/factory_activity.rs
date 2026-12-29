use std::path::Path;

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_types::daemon::DaemonServerCapability;

use eukhe_core::execution::rlm::factory::FactoryActivityRequest;
use eukhe_core::execution::rlm::kernel_factory_activity;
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
#[path = "factory_activity_tests.rs"]
mod tests;
