use std::path::Path;

use eukhe_ai::auth::AuthOperationOptions;
use eukhe_ai::models::clamp_thinking_level;
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::providers::models::roles::{all_roles_reach, own_decl};
use eukhe_core::providers::models::SetModelSelectionError;
use eukhe_core::resources::settings::{Persisted, SettingsError, SettingsManager, SettingsScope};
use eukhe_core::session::{carried_thinking_level, default_thinking_level, HostDeps};
use eukhe_durable::harness::types::{AgentChange, FieldChange, ModelRef};
use eukhe_durable::session::SessionResult;
use eukhe_types::pi_ai::{Model, ModelThinkingLevel};
use serde_json::Value;

use crate::protocol::{CommandFailure, DaemonErrorInfo};
use crate::worker::{lock_core, CommandResult, HostedSession, Worker};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ModelSave {
  Chat,
  Gateway,
  Nothing,
}

impl ModelSave {
  fn of(payload: &Value) -> Option<Self> {
    match payload.get("save").map(Value::as_str) {
      None | Some(Some("chat")) => Some(ModelSave::Chat),
      Some(Some("gateway")) => Some(ModelSave::Gateway),
      Some(Some("none")) => Some(ModelSave::Nothing),
      Some(_) => None,
    }
  }
}

pub(crate) const THINKING_LEVELS: &[&str] =
  &["off", "minimal", "low", "medium", "high", "xhigh", "max"];

impl From<SetModelSelectionError> for CommandFailure {
  fn from(refusal: SetModelSelectionError) -> Self {
    Self {
      message: refusal.to_string(),
      error_info: refusal.unauthenticated_provider().map(|provider| {
        DaemonErrorInfo::ModelProviderUnauthenticated {
          provider: provider.to_owned(),
        }
      }),
    }
  }
}

impl Worker {
  pub(crate) async fn handle_set_model(&self, payload: &Value) -> Result<Value, CommandFailure> {
    let hosted = self.ready_session()?;
    let _replacement_gate = self.replacement_gate.lock().await;
    let Some(provider) = payload.get("provider").and_then(Value::as_str) else {
      return Err(CommandFailure::plain("set_model requires a provider"));
    };
    let Some(model_id) = payload.get("modelId").and_then(Value::as_str) else {
      return Err(CommandFailure::plain("set_model requires a modelId"));
    };
    let Some(save) = ModelSave::of(payload) else {
      return Err(CommandFailure::plain(
        "set_model save must be chat, gateway or none",
      ));
    };
    let model = resolve_available_model(&hosted, provider, model_id).await?;
    self.apply_model(&hosted, &model, None, save).await?;
    if payload.get("allRoles").and_then(Value::as_bool) == Some(true) {
      let deps = hosted.deps();
      let cleared: Vec<_> = all_roles_reach().into_iter().filter_map(own_decl).collect();
      let saved = SettingsManager::create(&deps.cwd, &deps.agent_dir)
        .save_all_roles_model(&format!("{}/{}", model.provider, model.id), &cleared)
        .map(|()| Persisted::Applies);
      report_saved(deps, "the all-roles model", saved);
    }
    self.clamp_service_tier_for_model();
    self.push_roster_delta();
    Ok(serde_json::to_value(&model).unwrap_or(Value::Null))
  }

  pub(crate) async fn handle_set_thinking_level(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let Some(level) = payload.get("level").and_then(Value::as_str) else {
      anyhow::bail!("Invalid thinking level: expected a string");
    };
    let Some(requested) = ModelThinkingLevel::parse(level) else {
      anyhow::bail!(
        "Invalid thinking level \"{level}\". Valid values: {}",
        THINKING_LEVELS.join(", ")
      );
    };
    self.set_thinking_level(&hosted, requested).await
  }

  pub(crate) async fn set_thinking_level(
    &self,
    hosted: &HostedSession,
    requested: ModelThinkingLevel,
  ) -> CommandResult {
    if apply_thinking_level(hosted, requested).await? {
      self.push_roster_delta();
    }
    Ok(None)
  }
}

async fn resolve_available_model(
  hosted: &HostedSession,
  provider: &str,
  model_id: &str,
) -> Result<Model, CommandFailure> {
  let models = &hosted.deps().models;
  if models.get_model(provider, model_id).is_none() {
    let refreshed = eukhe_core::providers::models::refresh::overlay_catalog_models(
      &hosted.deps().agent_dir,
      eukhe_core::providers::models::ModelRegistry::built_in_catalog_models(),
    );
    eukhe_core::session::join_refreshed_models(models, &refreshed);
  }
  let available = models
    .get_available(Some(provider), AuthOperationOptions::default())
    .await
    .map_err(|error| CommandFailure::plain(error.to_string()))?;
  if let Some(model) = available
    .into_iter()
    .find(|model| model.id.as_ref() == model_id)
  {
    return Ok(model);
  }
  let not_found = || {
    CommandFailure::from(SetModelSelectionError::NotFound {
      provider: provider.to_string(),
      model_id: model_id.to_string(),
    })
  };
  if models.get_model(provider, model_id).is_none() {
    return Err(not_found());
  }
  let auth = models
    .check_auth(provider, AuthOperationOptions::default())
    .await
    .map_err(|error| CommandFailure::plain(error.to_string()))?;
  match auth {
    None => Err(CommandFailure::from(
      SetModelSelectionError::ProviderUnauthenticated {
        provider: provider.to_string(),
      },
    )),
    Some(_) => Err(not_found()),
  }
}

impl Worker {
  pub(crate) async fn apply_model(
    &self,
    hosted: &HostedSession,
    model: &Model,
    thinking: Option<ModelThinkingLevel>,
    save: ModelSave,
  ) -> anyhow::Result<ModelThinkingLevel> {
    let cwd = lock_core(&self.core).cwd.clone();
    let allowlist = crate::model_allowlist::load(Path::new(&cwd), &self.config.agent_dir);
    crate::model_allowlist::assert_allowed(
      &allowlist,
      &format!("{}/{}", model.provider, model.id),
    )?;
    let main = hosted.main()?;
    let cx = &BACKGROUND_CONTEXT;
    let deps = hosted.deps();
    let current = if let Some(level) = thinking {
      level
    } else {
      let agent = main.agent(cx).await?;
      let current = agent
        .model
        .as_ref()
        .and_then(|current| deps.models.get_model(&current.provider, &current.model_id));
      carried_thinking_level(current.as_ref(), agent.thinking_level, || {
        default_thinking_level(&SettingsManager::create(&deps.cwd, &deps.agent_dir))
      })
    };
    let level = clamp_thinking_level(model, current);
    main
      .configure(
        AgentChange {
          model: FieldChange::Set(ModelRef {
            provider: model.provider.as_str().to_owned(),
            model_id: model.id.as_ref().to_owned(),
          }),
          thinking_level: FieldChange::Set(level),
          ..AgentChange::default()
        },
        cx,
      )
      .await?;
    if let Some(runtime) = hosted.deps().provider_runtime.get() {
      runtime.reset_model_failover();
    }
    // The tier re-clamp and the roster push read the mirror.
    hosted.events_delivered().await;
    let mut settings = SettingsManager::create(&deps.cwd, &deps.agent_dir);
    match save {
      ModelSave::Chat => report_saved(
        deps,
        "the default model",
        settings.set_default_model_and_provider(model.provider.as_str(), &model.id),
      ),
      ModelSave::Gateway => report_saved(
        deps,
        "the gateway model",
        settings.set_gateway_model(&format!("{}/{}", model.provider, model.id)),
      ),
      ModelSave::Nothing => {}
    }
    Ok(level)
  }
}

pub(crate) async fn apply_thinking_level(
  hosted: &HostedSession,
  requested: ModelThinkingLevel,
) -> SessionResult<bool> {
  let main = hosted.main()?;
  let cx = &BACKGROUND_CONTEXT;
  let agent = main.agent(cx).await?;
  let deps = hosted.deps();
  let model = agent
    .model
    .as_ref()
    .and_then(|model| deps.models.get_model(&model.provider, &model.model_id));
  let effective = model
    .as_ref()
    .map_or(requested, |model| clamp_thinking_level(model, requested));
  if effective == agent.thinking_level {
    return Ok(false);
  }
  main
    .configure(
      AgentChange {
        thinking_level: FieldChange::Set(effective),
        ..AgentChange::default()
      },
      cx,
    )
    .await?;
  hosted.events_delivered().await;
  if model.as_ref().is_some_and(|model| model.reasoning) || effective != ModelThinkingLevel::Off {
    let saved =
      SettingsManager::create(&deps.cwd, &deps.agent_dir).set_default_thinking_level(effective);
    report_saved(deps, "the default thinking level", saved);
  }
  Ok(true)
}

fn report_saved(deps: &HostDeps, what: &str, saved: anyhow::Result<Persisted>) {
  let message = match saved {
    Ok(Persisted::Applies) => return,
    Ok(shadowed @ Persisted::Shadowed(_)) => shadowed.to_string(),
    Err(error) => format!("{what} is not saved as the default: {error:#}"),
  };
  deps.settings.report([SettingsError {
    scope: SettingsScope::Global,
    message,
  }]);
}

#[cfg(test)]
mod tests;
