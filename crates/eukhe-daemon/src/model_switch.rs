//! The live model/thinking switches: the worker arms for the daemon
//! `set_model` and `set_thinking_level` commands (TS daemon-mode
//! `case "set_model"` / `case "set_thinking_level"`). The hosted session's
//! main conversation owns the switch (`pi.agent` through
//! `Conversation::configure`); this module owns the wire contract:
//! resolution through the session's model collection, the daemon model
//! allowlist, the sign-in refusal, the settings defaults the TS session
//! persists on a switch, and the response data.

use std::path::Path;

use eukhe_ai::auth::AuthOperationOptions;
use eukhe_ai::models::clamp_thinking_level;
use eukhe_ai::utils::diagnostics::Thrown;
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::durable::{carried_thinking_level, default_thinking_level, HostDeps};
use eukhe_core::models::roles::{all_roles_reach, own_decl};
use eukhe_core::models::SetModelSelectionError;
use eukhe_core::settings::{
    Persisted, SettingsError, SettingsManager, SettingsScope, ThinkingLevelSetting,
};
use eukhe_durable::harness::types::{AgentChange, FieldChange, ModelRef};
use eukhe_durable::session::SessionResult;
use eukhe_types::pi_ai::{Model, ModelThinkingLevel};
use serde_json::Value;

use crate::protocol::{response_failure, response_success, DaemonResponse};
use crate::worker::{HostedSession, Worker};

/// The setting a model switch saves the model in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ModelSave {
    /// The chat's default (`defaultProvider`/`defaultModel`): the next
    /// session starts on it (TS `session.setModel`).
    Chat,
    /// The phone gateway's model (`gateway.signal.model`): the gateway
    /// runs its sessions on it (its `/model N`).
    Gateway,
    /// None: the switch follows a setting that already names the model
    /// (the gateway's switch to its own model).
    Nothing,
}

impl ModelSave {
    /// The `save` field of a `set_model` payload: absent or `chat`,
    /// `gateway`, `none`.
    fn of(payload: &Value) -> Option<Self> {
        match payload.get("save").map(Value::as_str) {
            None | Some(Some("chat")) => Some(ModelSave::Chat),
            Some(Some("gateway")) => Some(ModelSave::Gateway),
            Some(Some("none")) => Some(ModelSave::Nothing),
            Some(_) => None,
        }
    }
}

/// The wire levels a thinking switch accepts (TS `ThinkingLevel`).
pub(crate) const THINKING_LEVELS: &[&str] =
    &["off", "minimal", "low", "medium", "high", "xhigh", "max"];

/// Why a `(provider, modelId)` pair did not resolve to an available model.
#[derive(Debug)]
pub(crate) enum ModelResolutionError {
    /// The TS refusal classes: the provider is not signed in, or no such
    /// model is available.
    Selection(SetModelSelectionError),
    /// The credential store or a provider catalog could not be read.
    Models(Thrown),
}

impl ModelResolutionError {
    /// The command failure for this resolution error: the sign-in refusal
    /// carries the typed `errorInfo` (the client offers the provider's
    /// sign-in flow and retries), every other class is a plain failure.
    pub(crate) fn response(&self, command: &str) -> DaemonResponse {
        match self {
            Self::Selection(refusal) => response_failure(
                None,
                command,
                &refusal.to_string(),
                refusal.unauthenticated_provider().map(|provider| {
                    eukhe_types::daemon::DaemonErrorInfo::ModelProviderUnauthenticated {
                        provider: provider.to_string(),
                    }
                }),
            ),
            Self::Models(error) => response_failure(None, command, &error.to_string(), None),
        }
    }
}

impl Worker {
    /// `set_model { provider, modelId, save?, allRoles? }`: resolve the
    /// model in the session's available catalog, enforce the daemon model
    /// allowlist (settings `allowedModels`: a model outside the allowlist
    /// fails loudly, never a fallback), switch the main conversation (the
    /// thinking level clamps to the new model), and save the model where
    /// `save` says ([`ModelSave`]; the chat default by default, TS
    /// `session.setModel`). With `allRoles: true` the model also becomes
    /// the all-roles model (`modelRoles.all`) and every role it reaches
    /// loses its own setting in the global scope, so every LLM role runs
    /// on it. Unknown models fail with the TS message; a model whose
    /// provider is not signed in fails with the typed sign-in refusal.
    pub(crate) async fn handle_set_model(&self, payload: &Value) -> DaemonResponse {
        const COMMAND: &str = "set_model";
        let hosted = match self.hosted(COMMAND) {
            Ok(hosted) => hosted,
            Err(response) => return response,
        };
        // Worker commands dispatch concurrently: a model switch (the
        // configure commit and the tier re-clamp) runs under the
        // replacement gate so a session swap can never interleave with it.
        let _replacement_gate = self.replacement_gate.lock().await;
        let Some(provider) = payload.get("provider").and_then(Value::as_str) else {
            return response_failure(None, COMMAND, "set_model requires a provider", None);
        };
        let Some(model_id) = payload.get("modelId").and_then(Value::as_str) else {
            return response_failure(None, COMMAND, "set_model requires a modelId", None);
        };
        let Some(save) = ModelSave::of(payload) else {
            return response_failure(
                None,
                COMMAND,
                "set_model save must be chat, gateway or none",
                None,
            );
        };
        let model = match resolve_available_model(&hosted, provider, model_id).await {
            Ok(model) => model,
            Err(error) => return error.response(COMMAND),
        };
        if let Some(refusal) = self.model_allowlist_refusal(COMMAND, &model) {
            return refusal;
        }
        if let Err(error) = apply_model(&hosted, &model, None, save).await {
            return response_failure(None, COMMAND, &error.to_string(), None);
        }
        if payload.get("allRoles").and_then(Value::as_bool) == Some(true) {
            // The switch landed; an all-roles model that is not saved is
            // a row of the session, like the default model. The roles it
            // reaches lose their own global setting (the chat's own is the
            // switch's save); a project's own setting still wins, which
            // the client names.
            let deps = hosted.deps();
            let cleared: Vec<_> = all_roles_reach().into_iter().filter_map(own_decl).collect();
            let saved = SettingsManager::create(&deps.cwd, &deps.agent_dir)
                .save_all_roles_model(&format!("{}/{}", model.provider, model.id), &cleared)
                .map(|()| Persisted::Applies);
            report_saved(deps, "the all-roles model", saved);
        }
        // TS `session.setModel` re-clamps the tier for the switched model
        // (`_clampServiceTierForModel`): a preference the new model does
        // not support degrades to `default` and the `service_tier_changed`
        // event follows the flip.
        self.clamp_service_tier_for_model();
        // The switched model reaches the roster surfaces immediately (the
        // TS handler schedules a roster flush after the switch).
        self.push_roster_delta();
        response_success(
            None,
            COMMAND,
            Some(serde_json::to_value(&model).unwrap_or(Value::Null)),
        )
    }

    /// `set_thinking_level { level }`: clamp the requested level to the
    /// model's supported levels and switch the main conversation only when
    /// the effective level changed (TS `session.setThinkingLevel`). The
    /// settings default follows like the TS session's
    /// `setDefaultThinkingLevel`.
    pub(crate) async fn handle_set_thinking_level(&self, payload: &Value) -> DaemonResponse {
        const COMMAND: &str = "set_thinking_level";
        let hosted = match self.hosted(COMMAND) {
            Ok(hosted) => hosted,
            Err(response) => return response,
        };
        let Some(level) = payload.get("level").and_then(Value::as_str) else {
            return response_failure(
                None,
                COMMAND,
                "Invalid thinking level: expected a string",
                None,
            );
        };
        let Some(requested) = ModelThinkingLevel::parse(level) else {
            return response_failure(
                None,
                COMMAND,
                &format!(
                    "Invalid thinking level \"{level}\". Valid values: {}",
                    THINKING_LEVELS.join(", ")
                ),
                None,
            );
        };
        match apply_thinking_level(&hosted, requested).await {
            Ok(changed) => {
                // The changed level reaches the roster surfaces right
                // away (the TS `thinking_level_changed` roster trigger).
                if changed {
                    self.push_roster_delta();
                }
                response_success(None, COMMAND, None)
            }
            Err(error) => response_failure(None, COMMAND, &error.to_string(), None),
        }
    }

    /// The daemon model allowlist gate for `model` (settings
    /// `allowedModels`): `None` when allowed, else the loud command
    /// failure.
    pub(crate) fn model_allowlist_refusal(
        &self,
        command: &str,
        model: &Model,
    ) -> Option<DaemonResponse> {
        let selector = format!("{}/{}", model.provider, model.id);
        let cwd = self
            .core
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .cwd
            .clone();
        let cwd = Path::new(&cwd);
        let allowlist = crate::model_allowlist::load(cwd, &self.config.agent_dir);
        let refusal = crate::model_allowlist::assert_allowed(&allowlist, &selector).err()?;
        Some(response_failure(None, command, &refusal.to_string(), None))
    }
}

/// Resolve one `(provider, modelId)` pair against the session's available
/// catalog (models whose providers have credentials, TS
/// `refreshAvailableModels` + `find`). A catalog model whose provider has
/// no credential is the typed sign-in refusal; anything else absent from
/// the available list keeps the TS "Model not found" refusal.
pub(crate) async fn resolve_available_model(
    hosted: &HostedSession,
    provider: &str,
    model_id: &str,
) -> Result<Model, ModelResolutionError> {
    let models = &hosted.deps().models;
    // A model another session's refresh added since this session opened
    // joins from the overlay file.
    if models.get_model(provider, model_id).is_none() {
        let refreshed = eukhe_core::models::refresh::overlay_catalog_models(
            &hosted.deps().agent_dir,
            eukhe_core::models::ModelRegistry::built_in_catalog_models(),
        );
        eukhe_core::durable::join_refreshed_models(models, &refreshed);
    }
    let available = models
        .get_available(Some(provider), AuthOperationOptions::default())
        .await
        .map_err(ModelResolutionError::Models)?;
    if let Some(model) = available
        .into_iter()
        .find(|model| model.id.as_ref() == model_id)
    {
        return Ok(model);
    }
    let not_found = || {
        ModelResolutionError::Selection(SetModelSelectionError::NotFound {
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
        .map_err(ModelResolutionError::Models)?;
    match auth {
        None => Err(ModelResolutionError::Selection(
            SetModelSelectionError::ProviderUnauthenticated {
                provider: provider.to_string(),
            },
        )),
        // A signed-in provider whose filter excludes the model (an
        // unauthorized private model): the TS refusal, never a switch.
        Some(_) => Err(not_found()),
    }
}

/// Switch the main conversation to `model` in one `configure` commit: the
/// model and the thinking level, clamped to what the model supports
/// (`thinking` when given, else [`carried_thinking_level`]). Then the
/// model is saved where `save` says (the chat default: TS
/// `session.setModel` persists it so the next session starts here).
/// Returns the applied level once the event mirror shows the switch.
pub(crate) async fn apply_model(
    hosted: &HostedSession,
    model: &Model,
    thinking: Option<ModelThinkingLevel>,
    save: ModelSave,
) -> SessionResult<ModelThinkingLevel> {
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
    main.configure(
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
    // The tier re-clamp and the roster push read the mirror.
    hosted.events_delivered().await;
    // The switch itself landed; a model that is not saved, or that the
    // project sets over, is a row of the session. The manual override
    // also resets the `model.backups` failover state: the sticky serving
    // choice and every parked model go.
    if let Some(runtime) = hosted.deps().provider_runtime.get() {
        runtime.reset_model_failover();
    }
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

/// Apply one thinking level to the main conversation, clamped to the
/// current model's supported levels. Only an effective change configures
/// and persists the settings default (when the model can think or the
/// level is a real reasoning request, TS parity; the persisted value is
/// the clamped level). Returns whether the effective level changed.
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
    main.configure(
        AgentChange {
            thinking_level: FieldChange::Set(effective),
            ..AgentChange::default()
        },
        cx,
    )
    .await?;
    hosted.events_delivered().await;
    if model.as_ref().is_some_and(|model| model.reasoning) || effective != ModelThinkingLevel::Off {
        let saved = SettingsManager::create(&deps.cwd, &deps.agent_dir)
            .set_default_thinking_level(thinking_level_setting(effective));
        report_saved(deps, "the default thinking level", saved);
    }
    Ok(true)
}

/// Show a save of `what` that failed, or that the project sets over, as a
/// settings row of the session (the client sees it; the worker's stderr
/// reaches no one). A save that applies shows nothing.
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

/// The settings vocabulary of a thinking level.
fn thinking_level_setting(level: ModelThinkingLevel) -> ThinkingLevelSetting {
    match level {
        ModelThinkingLevel::Off => ThinkingLevelSetting::Off,
        ModelThinkingLevel::Minimal => ThinkingLevelSetting::Minimal,
        ModelThinkingLevel::Low => ThinkingLevelSetting::Low,
        ModelThinkingLevel::Medium => ThinkingLevelSetting::Medium,
        ModelThinkingLevel::High => ThinkingLevelSetting::High,
        ModelThinkingLevel::Xhigh => ThinkingLevelSetting::Xhigh,
        ModelThinkingLevel::Max => ThinkingLevelSetting::Max,
    }
}

#[cfg(test)]
mod tests;
