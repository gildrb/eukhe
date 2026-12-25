use std::path::Path;

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_types::daemon::DaemonServerCapability;

use eukhe_core::durable::rlm::factory::FactoryActivityRequest;
use eukhe_core::durable::rlm::kernel_factory_activity;
use serde_json::Value;

use crate::worker::{CommandResult, Worker};
use anyhow::bail;

/// The `factory_activity` capability's advertisement gate: the factory is
/// opt-in (`factory.enabled` in the shared settings file, default off),
/// so a disabled factory never surfaces its lane — no capability, no
/// dock group, no page. Both hello surfaces (the supervisor's and the
/// worker's) advertise the lane only while the setting reads enabled.
pub(crate) fn factory_lane_enabled(agent_dir: &Path) -> bool {
  eukhe_core::settings::SettingsManager::create(
    std::env::current_dir().unwrap_or_default(),
    agent_dir,
  )
  .get_factory_enabled()
}

/// The capabilities a hello advertises: the default set, minus the
/// `factory_activity` lane while the factory stays disabled (the opt-in
/// gate; the settings read is fresh per connection, so a `/factory on`
/// toggle surfaces on the next client start).
pub(crate) fn advertised_server_capabilities(agent_dir: &Path) -> Vec<DaemonServerCapability> {
  let mut capabilities = crate::protocol::default_server_capabilities();
  if !factory_lane_enabled(agent_dir) {
    capabilities.retain(|capability| *capability != DaemonServerCapability::FactoryActivity);
  }
  capabilities
}

impl Worker {
  /// `factory_activity`: one factory action over the main conversation's
  /// kernel (never booting one: "Kernel is not running" otherwise). A
  /// `run` is model-preflighted first (the allowlist pin, request auth).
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
