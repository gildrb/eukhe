mod answer;
mod commands;
mod gateway;
mod link;
mod report;
mod sessions;
mod setup;
mod signal;
mod style;

use std::path::PathBuf;
use std::sync::Arc;

use eukhe_client::restart::{SharedRestarter, Target};
use eukhe_client::saved_sessions::DaemonLauncher;
use eukhe_tui::client_settings::{ClientSettings, ModelRoleSource};
use eukhe_types::model_roles::ModelRole;
pub use setup::{link_device, linked_accounts, restart_service, service_installed};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayConfig {
  pub socket_path: PathBuf,
  pub session_dir: PathBuf,
  pub new_session_cwd: PathBuf,
  pub signal: SignalConfig,
  pub root_heartbeat: Option<String>,
  pub create_config: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignalModel {
  pub provider: String,
  pub model_id: String,
}

impl std::fmt::Display for SignalModel {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(formatter, "{}/{}", self.provider, self.model_id)
  }
}

/// # Errors
pub fn signal_model(settings: &dyn ClientSettings) -> anyhow::Result<Option<SignalModel>> {
  let Some(role) = settings.model_role(ModelRole::Gateway, "") else {
    return Ok(None);
  };
  let Some(selector) = role.selector else {
    return Ok(None);
  };
  match selector.split_once('/') {
    Some((provider, model_id)) if !provider.is_empty() && !model_id.is_empty() => {
      Ok(Some(SignalModel {
        provider: provider.to_owned(),
        model_id: model_id.to_owned(),
      }))
    }
    Some(_) | None => {
      let setting = match role.source {
        ModelRoleSource::AllRoles => "modelRoles.all",
        ModelRoleSource::Global | ModelRoleSource::Project | ModelRoleSource::Unset => {
          "gateway.signal.model"
        }
      };
      anyhow::bail!(
                "{setting} is {selector:?}; set it to provider/model-id (see eukhe model list) or remove it"
            )
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignalConfig {
  pub cli_path: PathBuf,
  pub account: String,
  pub allow: Vec<String>,
}

#[derive(Clone)]
pub enum RestartSupport {
  Available(SharedRestarter),
  Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GatewayExit {
  Stopped,
  Restart(Target),
}

/// # Errors
#[tracing::instrument(skip_all, fields(account = %config.signal.account))]
pub async fn run(
  config: GatewayConfig,
  launcher: impl DaemonLauncher,
  settings: Arc<dyn ClientSettings>,
  restart: RestartSupport,
) -> anyhow::Result<GatewayExit> {
  gateway::Gateway::start(config, launcher, settings, restart)
    .await?
    .serve()
    .await
}
