use std::sync::Arc;

use serde_json::{Map, Value};
use tokio::sync::Mutex;

use super::config_options::{
  config_options_value, model_value, publish_config_options, session_config_options, PickerModel,
  SessionConfigOption,
};
use super::daemon::error::DaemonLinkError;
use super::daemon::{DaemonAcpState, DaemonLink};
use super::jsonrpc;
use super::producer::{self, UpdateProducer};
use super::types;
use eukhe_types::daemon::DaemonCommand;

/// The hosted session's picker state: the published options, the
/// discovered models, and the serialized queue every config operation
/// runs through (TS `enqueueConfig`/`configTask`).
pub(crate) struct HostedConfig {
  pub(crate) queue: tokio::sync::Mutex<()>,
  pub(crate) published: tokio::sync::Mutex<Vec<SessionConfigOption>>,
  pub(crate) models: tokio::sync::Mutex<Vec<eukhe_types::ai::Model>>,
}

/// `session/set_config_option`: apply one picker selection through the
/// worker's wire commands and answer the refreshed options (TS #2455).
/// Config work is serialized through the session's queue, so selections
/// and the event-driven refreshes observe one another in arrival order.
pub(super) async fn handle_set_config_option(
  id: Value,
  params: Value,
  link: &Arc<DaemonLink>,
  state: &Arc<Mutex<DaemonAcpState>>,
  tx: producer::FrameSink,
) {
  let params = types::SetConfigOptionParams::parse(&params);
  // The session resolves before the queue (TS reads `session?.id`).
  let resolved = {
    let guard = state.lock().await;
    guard.hosted(&params.session_id).map(|hosted| {
      (
        hosted.daemon_active_session_id.clone(),
        Arc::clone(&hosted.config),
        Arc::clone(&hosted.producer),
      )
    })
  };
  let Some((daemon_session_id, config, producer)) = resolved else {
    let _ = tx.send(jsonrpc::session_not_found(&id, &params.session_id));
    return;
  };
  // One config operation at a time (TS `enqueueConfig`).
  let _guard = config.queue.lock().await;
  let live = {
    let guard = state.lock().await;
    guard.session_close_done.is_none() && guard.hosted(&params.session_id).is_some()
  };
  let outcome = async {
    if !live {
      return Err(WireConfigError::SessionClosed);
    }
    apply_wire_config(
      link,
      &daemon_session_id,
      &config,
      &params.config_id,
      params.value.as_str(),
    )
    .await?;
    refresh_wire_config(link, &daemon_session_id, &config, &producer).await
  }
  .await;
  let response = (outcome).map_or_else(
    |error| error.response(&id),
    |options| jsonrpc::response(&id, &config_options_value(&options)),
  );
  let _ = tx.send(response);
}

/// One failed wire config operation: the TS handler's `RequestError`
/// shapes. Display is the `reason` (invalid params) or `details`
/// (internal error) payload.
#[derive(Debug, thiserror::Error)]
pub(super) enum WireConfigError {
  #[error("ACP session is closed or closing")]
  SessionClosed,
  #[error("Model discovery is unavailable; try again later")]
  DiscoveryUnavailable {
    #[source]
    source: ModelDiscoveryError,
  },
  #[error("Unavailable model: {value}")]
  UnavailableModel { value: String },
  #[error("Unsupported reasoning effort: {value}")]
  UnsupportedEffort { value: String },
  #[error("Invalid configuration option: {config_id}")]
  InvalidOption { config_id: String },
  #[error(transparent)]
  Link(#[from] DaemonLinkError),
  /// The worker refused `set_model`: its error text, verbatim.
  #[error("{}", message.as_deref().unwrap_or("the model switch failed"))]
  ModelSwitchRefused { message: Option<String> },
  /// The worker refused `set_thinking_level`: its error text, verbatim.
  #[error("{}", message.as_deref().unwrap_or("the thinking level switch failed"))]
  ThinkingSwitchRefused { message: Option<String> },
  #[error("the worker's live state could not be read; try again")]
  StateUnreadable,
  #[error("the worker's state did not answer the supported levels; try again")]
  LevelsMissing,
  #[error("the worker's state did not answer the supported levels; try again")]
  LevelsMalformed {
    #[source]
    source: serde_json::Error,
  },
  #[error("the post-apply refresh failed: the worker's live state could not be read")]
  RefreshStateUnreadable,
}

impl WireConfigError {
  /// The JSON-RPC error frame (the TS `invalidParams` data shape).
  fn response(self, id: &Value) -> Value {
    match self {
      WireConfigError::SessionClosed
      | WireConfigError::DiscoveryUnavailable { .. }
      | WireConfigError::UnavailableModel { .. }
      | WireConfigError::UnsupportedEffort { .. }
      | WireConfigError::InvalidOption { .. } => jsonrpc::invalid_params(id, &self.to_string()),
      WireConfigError::Link(_)
      | WireConfigError::ModelSwitchRefused { .. }
      | WireConfigError::ThinkingSwitchRefused { .. }
      | WireConfigError::StateUnreadable
      | WireConfigError::LevelsMissing
      | WireConfigError::LevelsMalformed { .. }
      | WireConfigError::RefreshStateUnreadable => super::internal_error(id, &self.to_string()),
    }
  }
}

/// A failed `get_available_models` (TS `getAvailableModels` rejects).
#[derive(Debug, thiserror::Error)]
pub(super) enum ModelDiscoveryError {
  #[error(transparent)]
  Link(#[from] DaemonLinkError),
  /// The worker refused discovery: its error text, verbatim.
  #[error("{}", message.as_deref().unwrap_or("model discovery failed"))]
  Refused { message: Option<String> },
}

/// Apply one selection (TS `session/set_config_option`'s handler body):
/// validate against the worker's live state, apply through the worker's
/// `set_model` / `set_thinking_level` commands.
async fn apply_wire_config(
  link: &Arc<DaemonLink>,
  daemon_session_id: &str,
  config: &Arc<HostedConfig>,
  config_id: &str,
  value: Option<&str>,
) -> Result<(), WireConfigError> {
  match (config_id, value) {
    ("model", Some(value)) => {
      let state = fetch_connection_state(link, daemon_session_id).await;
      let current = state
        .as_ref()
        .and_then(|state| PickerModel::from_connection_state(&state["model"]));
      if current
        .as_ref()
        .map(|model| model_value(&model.provider, &model.id))
        .as_deref()
        == Some(value)
      {
        return Ok(());
      }
      let models = fetch_available_models(link, daemon_session_id)
        .await
        .map_err(|source| WireConfigError::DiscoveryUnavailable { source })?;
      let Some(model) = models
        .iter()
        .find(|model| model_value(&model.provider, &model.id) == value)
      else {
        return Err(::core::convert::Into::into(
          WireConfigError::UnavailableModel {
            value: value.to_string(),
          },
        ));
      };
      let response = link
        .request(DaemonCommand::SetModel {
          id: None,
          active_session_id: daemon_session_id.to_string(),
          provider: model.provider.clone(),
          model_id: model.id.to_string(),
          rest: Map::default(),
        })
        .await?;
      if !response.success {
        return Err(WireConfigError::ModelSwitchRefused {
          message: response.error,
        });
      }
      *config.models.lock().await = models;
      Ok(())
    }
    ("thought_level", Some(value)) => {
      let Some(state) = fetch_connection_state(link, daemon_session_id).await else {
        return Err(WireConfigError::StateUnreadable);
      };
      let levels: Vec<String> = {
        let Some(levels) = state.get("availableThinkingLevels") else {
          return Err(WireConfigError::LevelsMissing);
        };
        serde_json::from_value(levels.clone())
          .map_err(|source| WireConfigError::LevelsMalformed { source })?
      };
      let supported =
        levels.iter().any(|level| level != "off") && levels.iter().any(|level| level == value);
      if !supported {
        return Err(WireConfigError::UnsupportedEffort {
          value: value.to_string(),
        });
      }
      let response = link
        .request(DaemonCommand::SetThinkingLevel {
          id: None,
          active_session_id: daemon_session_id.to_string(),
          level: value.to_string(),
          rest: Map::default(),
        })
        .await?;
      if !response.success {
        return Err(WireConfigError::ThinkingSwitchRefused {
          message: response.error,
        });
      }
      Ok(())
    }
    _ => Err(WireConfigError::InvalidOption {
      config_id: config_id.to_string(),
    }),
  }
}

/// Fetch the worker's live connection state (TS `getState`): the model
/// metadata, the effective thinking level, and the supported levels.
pub(super) async fn fetch_connection_state(
  link: &Arc<DaemonLink>,
  active_session_id: &str,
) -> Option<Value> {
  let response = link
    .request(DaemonCommand::GetConnectionState {
      id: None,
      active_session_id: active_session_id.to_string(),
      rest: Map::default(),
    })
    .await
    .ok()?;
  if !response.success {
    return None;
  }
  response.data
}

/// Fetch the worker's available models (TS `getAvailableModels`).
pub(super) async fn fetch_available_models(
  link: &Arc<DaemonLink>,
  active_session_id: &str,
) -> Result<Vec<eukhe_types::ai::Model>, ModelDiscoveryError> {
  let response = link
    .request(DaemonCommand::GetAvailableModels {
      id: None,
      active_session_id: active_session_id.to_string(),
      rest: Map::default(),
    })
    .await?;
  if !response.success {
    return Err(ModelDiscoveryError::Refused {
      message: response.error,
    });
  }
  let models = response
    .data
    .and_then(|data| data.get("models").cloned())
    .unwrap_or(Value::Null);
  Ok(serde_json::from_value(models).unwrap_or_default())
}

/// Build the pickers from one connection state (the shared computation's
/// wire-side input adapter).
pub(super) fn picker_options_from_state(
  state: Option<&Value>,
  models: &[eukhe_types::ai::Model],
) -> Vec<SessionConfigOption> {
  let Some(state) = state else {
    return Vec::new();
  };
  let model = PickerModel::from_connection_state(&state["model"]);
  let thinking_level = state
    .get("thinkingLevel")
    .and_then(Value::as_str)
    .unwrap_or("off")
    .to_string();
  let levels: Vec<String> = state
    .get("availableThinkingLevels")
    .cloned()
    .and_then(|value| serde_json::from_value(value).ok())
    .unwrap_or_default();
  session_config_options(model, &thinking_level, &levels, models)
}

/// Recompute the options from the worker's live state and publish the
/// change (TS `refreshConfig`). A failed state fetch rejects (TS's
/// refresh rethrows `getState`'s failure): the published set stays
/// untouched — never clobbered with an empty list — and the caller
/// decides whether the error answers the request or is dropped like the
/// TS trigger site's `.catch(() => undefined)`.
pub(super) async fn refresh_wire_config(
  link: &Arc<DaemonLink>,
  daemon_session_id: &str,
  config: &Arc<HostedConfig>,
  producer: &Arc<UpdateProducer>,
) -> Result<Vec<SessionConfigOption>, WireConfigError> {
  let Some(state) = fetch_connection_state(link, daemon_session_id).await else {
    return Err(WireConfigError::RefreshStateUnreadable);
  };
  let options = picker_options_from_state(Some(&state), &config.models.lock().await);
  publish_config_options(producer, &config.published, options.clone()).await;
  Ok(options)
}
