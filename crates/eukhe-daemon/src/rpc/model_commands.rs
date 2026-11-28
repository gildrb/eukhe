//! The RPC command surface, part three: the model, thinking-level, and
//! queue-mode switches (TS `session.setModel`/`cycleModel`/
//! `refreshAvailableModels`/`setThinkingLevel`/`cycleThinkingLevel`/
//! `setSteeringMode`/`setFollowUpMode`) over the main conversation's
//! `pi.agent` (`Conversation::configure`) and the settings defaults.

use std::sync::Arc;

use eukhe_ai::auth::AuthOperationOptions;
use eukhe_ai::models::clamp_thinking_level;
use eukhe_chord::context::Context;
use eukhe_core::durable::{carried_thinking_level, default_thinking_level, EukheSession};
use eukhe_core::settings::cvar::table;
use eukhe_core::settings::ThinkingLevelSetting;
use eukhe_durable::harness::types::{AgentChange, FieldChange, ModelRef};
use eukhe_types::daemon::CycleDirection;
use eukhe_types::pi_ai::{Model, ModelThinkingLevel};
use serde_json::{json, Value};

use super::commands::{set_session_cvar, settings_for, RpcState};
use super::error::RpcCommandError;
use super::protocol::ResponseData;
use super::reads::{agent_model, main_agent, rpc_context};

/// The models whose providers have credentials (TS `getAvailable`).
async fn available_models(session: &EukheSession) -> Result<Vec<Model>, RpcCommandError> {
    session
        .deps()
        .models
        .get_available(None, AuthOperationOptions::default())
        .await
        .map_err(RpcCommandError::Models)
}

/// `set_model` (TS `session.setModel`): resolve through the available
/// catalog, switch the main conversation's model (clamping the thinking
/// level), and persist the settings default.
pub(crate) async fn set_model(
    state: &Arc<RpcState>,
    payload: &Value,
) -> Result<ResponseData, RpcCommandError> {
    let _ops = state.model_ops.lock().await;
    let provider = payload
        .get("provider")
        .and_then(Value::as_str)
        .ok_or_else(|| RpcCommandError::missing("set_model", "a provider"))?;
    let model_id = payload
        .get("modelId")
        .and_then(Value::as_str)
        .ok_or_else(|| RpcCommandError::missing("set_model", "a modelId"))?;
    let handle = state.session.handle().await;
    let session = &handle.session;
    let model = available_models(session)
        .await?
        .into_iter()
        .find(|candidate| {
            candidate.provider.as_str() == provider && candidate.id.as_ref() == model_id
        })
        .ok_or_else(|| RpcCommandError::ModelNotFound {
            provider: provider.to_string(),
            model_id: model_id.to_string(),
        })?;
    apply_model_selection(session, &model, &rpc_context()).await?;
    Ok(ResponseData::Present(serde_json::to_value(&model)?))
}

/// Apply one model selection (the shared `set_model`/`cycle_model`
/// tail): the model and the level [`carried_thinking_level`] carries,
/// clamped to the new model, in one `configure` commit, then the settings
/// default.
async fn apply_model_selection(
    session: &EukheSession,
    model: &Model,
    cx: &Context,
) -> Result<(), RpcCommandError> {
    let agent = main_agent(session, cx).await?;
    let current = agent.model.as_ref().and_then(|current| {
        session
            .deps()
            .models
            .get_model(&current.provider, &current.model_id)
    });
    let carried = carried_thinking_level(current.as_ref(), agent.thinking_level, || {
        default_thinking_level(&settings_for(session))
    });
    let level = clamp_thinking_level(model, carried);
    session
        .main()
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
    // The manual override resets the `model.backups` failover state (the
    // sticky serving choice and every parked model go).
    if let Some(runtime) = session.deps().provider_runtime.get() {
        runtime.reset_model_failover();
    }
    settings_for(session)
        .set_default_model_and_provider(model.provider.as_str(), &model.id)
        .and_then(eukhe_core::settings::Persisted::applied)
        .map_err(|source| RpcCommandError::Settings { source })
}

/// `cycle_model` (TS `session.cycleModel`, forward only on this wire):
/// cycle within the available catalog; fewer than two candidates answer
/// `null` like TS.
pub(crate) async fn cycle_model(state: &Arc<RpcState>) -> Result<ResponseData, RpcCommandError> {
    let _ops = state.model_ops.lock().await;
    let handle = state.session.handle().await;
    let session = &handle.session;
    let cx = rpc_context();
    let available = available_models(session).await?;
    if available.len() <= 1 {
        return Ok(ResponseData::Present(Value::Null));
    }
    let current = main_agent(session, &cx).await?.model;
    // When the current model is absent from the catalog (an auth filter
    // removed it), the cycle lands on the FIRST available model (TS
    // `cycleModel` steps from the current when present, and from the
    // head otherwise).
    let index = current
        .and_then(|current| {
            available.iter().position(|model| {
                model.provider.as_str() == current.provider && model.id.as_ref() == current.model_id
            })
        })
        .map_or(0, |index| (index + 1) % available.len());
    let next = available[index].clone();
    apply_model_selection(session, &next, &cx).await?;
    let level = main_agent(session, &cx).await?.thinking_level;
    Ok(ResponseData::Present(json!({
        "model": next,
        "thinkingLevel": level.as_str(),
        "isScoped": false,
    })))
}

/// `get_available_models` (TS `refreshAvailableModels`): the available
/// catalog (the session's model collection refreshes its catalogs in the
/// background from open).
pub(crate) async fn get_available_models(
    state: &Arc<RpcState>,
) -> Result<ResponseData, RpcCommandError> {
    let session = state.session.session().await;
    let models = available_models(&session).await?;
    Ok(ResponseData::Present(json!({ "models": models })))
}

/// `set_thinking_level` (TS `session.setThinkingLevel`): clamp to what
/// the model supports, switch on a change, and persist the default.
pub(crate) async fn set_thinking_level(
    state: &Arc<RpcState>,
    payload: &Value,
) -> Result<ResponseData, RpcCommandError> {
    let _ops = state.model_ops.lock().await;
    let level = payload
        .get("level")
        .and_then(Value::as_str)
        .ok_or(RpcCommandError::ThinkingLevelNotString)?;
    let Some(parsed) = ModelThinkingLevel::parse(level) else {
        return Err(RpcCommandError::UnknownThinkingLevel {
            level: level.to_string(),
        });
    };
    apply_thinking_level(state, parsed).await?;
    Ok(ResponseData::Absent)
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

/// Apply one thinking level (the shared `set`/`cycle` tail): an effective
/// change configures the main conversation, persists the settings
/// default (when the model can think or the level is a real reasoning
/// request, TS parity), and publishes `thinking_level_changed`.
async fn apply_thinking_level(
    state: &Arc<RpcState>,
    level: ModelThinkingLevel,
) -> Result<(), RpcCommandError> {
    let handle = state.session.handle().await;
    let session = &handle.session;
    let cx = rpc_context();
    let agent = main_agent(session, &cx).await?;
    let model = agent_model(session, &agent);
    let clamped = model
        .as_ref()
        .map_or(level, |model| clamp_thinking_level(model, level));
    if clamped == agent.thinking_level {
        return Ok(());
    }
    session
        .main()
        .configure(
            AgentChange {
                thinking_level: FieldChange::Set(clamped),
                ..AgentChange::default()
            },
            &cx,
        )
        .await?;
    if model.as_ref().is_some_and(|model| model.reasoning) || clamped != ModelThinkingLevel::Off {
        settings_for(session)
            .set_default_thinking_level(thinking_level_setting(clamped))
            .and_then(eukhe_core::settings::Persisted::applied)
            .map_err(|source| RpcCommandError::Settings { source })?;
    }
    state.session.outputs().write(json!({
        "type": "thinking_level_changed",
        "level": clamped.as_str(),
    }));
    Ok(())
}

/// `cycle_thinking_level` (TS `session.cycleThinkingLevel`): one forward
/// step through the levels the model offers (`cycle_thinking_level`); a
/// ladder of fewer than two levels answers `null`.
pub(crate) async fn cycle_thinking_level(
    state: &Arc<RpcState>,
) -> Result<ResponseData, RpcCommandError> {
    let _ops = state.model_ops.lock().await;
    let next = {
        let session = state.session.session().await;
        let agent = main_agent(&session, &rpc_context()).await?;
        agent_model(&session, &agent).and_then(|model| {
            eukhe_ai::models::cycle_thinking_level(
                &model,
                agent.thinking_level,
                CycleDirection::Forward,
            )
        })
    };
    let Some(next) = next else {
        return Ok(ResponseData::Present(Value::Null));
    };
    apply_thinking_level(state, next).await?;
    Ok(ResponseData::Present(json!({ "level": next.as_str() })))
}

/// `set_steering_mode` / `set_follow_up_mode` (TS
/// `session.setSteeringMode`/`setFollowUpMode`): the session's own queue
/// mode, which its inbox placement reads.
pub(crate) async fn set_queue_mode(
    state: &Arc<RpcState>,
    payload: &Value,
    name: &str,
) -> Result<ResponseData, RpcCommandError> {
    let mode = payload
        .get("mode")
        .and_then(Value::as_str)
        .ok_or_else(|| RpcCommandError::missing(name, "a mode"))?;
    if !matches!(mode, "all" | "one-at-a-time") {
        return Err(RpcCommandError::UnknownQueueMode {
            mode: mode.to_string(),
        });
    }
    let decl = if name == "set_steering_mode" {
        &table::STEERING_MODE
    } else {
        &table::FOLLOW_UP_MODE
    };
    set_session_cvar(state, decl, mode).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rpc::error::THINKING_LEVELS;

    #[test]
    fn thinking_level_settings_share_the_wire_names() {
        for name in THINKING_LEVELS {
            let level = ModelThinkingLevel::parse(name).unwrap();
            assert_eq!(
                serde_json::to_value(thinking_level_setting(level)).unwrap(),
                json!(name)
            );
        }
    }
}
