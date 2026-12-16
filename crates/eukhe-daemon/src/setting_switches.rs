//! The model/setting switches (protocol breadth wave b3): the worker arms
//! for the daemon commands that flip live session settings — `cycle_model`,
//! `set_scoped_models`, `cycle_thinking_level`, `set_service_tier`,
//! `set_transport`, `set_steering_mode`, `set_follow_up_mode`,
//! `set_auto_compaction`, `set_auto_retry`, `abort_retry` (TS daemon-mode
//! cases) — and the cvar commands (`cvar`, `cvar_save`). The wire contracts are TS-verbatim. Model and thinking switches
//! configure the main conversation (`model_switch`); every other switch is
//! a set of a Local cvar in this session's own layer (the same path as
//! `cvar`, committed with the main conversation), never a settings.json
//! write: another session over the same agent dir keeps its values. The
//! Harness and the connection state read the session's settings
//! (`EukheSettings`).

use std::sync::Arc;

use eukhe_ai::auth::AuthOperationOptions;
use eukhe_ai::models::cycle_thinking_level;
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::durable::cvar_agent::{
    run_cvar_line, save_agent_cfg, set_cvar, CvarLineError, CvarLineScope,
};
use eukhe_core::durable::EukheSession;
use eukhe_core::settings::cvar::{table, CvarError, Decl};
use eukhe_durable::harness::types::{Agent, ConversationAbortOptions, ModelRef};
use eukhe_types::ai::{ServiceTier, Transport};
use eukhe_types::cvar::ExpandError;
use eukhe_types::daemon::{CvarFailureData, CvarFailureKind, CycleDirection, SessionEvent};
use eukhe_types::pi_ai::{Model, ModelThinkingLevel};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::model_switch::{ModelSave, THINKING_LEVELS};
use crate::protocol::{response_failure, response_success, DaemonResponse};
use crate::worker::durable_host::suspended::WithdrawnInput;
use crate::worker::{lock_core, CommandResult, HostedSession, Worker};

/// The queue-mode wire vocabulary (TS `AgentConnectionQueueMode`).
const QUEUE_MODES: &[&str] = &["all", "one-at-a-time"];

fn effective_service_tier(
    core: &crate::worker::SessionCore,
    session: &crate::worker::SessionSlot,
    tier: ServiceTier,
) -> ServiceTier {
    if tier == ServiceTier::Default
        || crate::worker::shown_model(core, session)
            .as_ref()
            .is_some_and(|model| eukhe_ai::quirks::supports_service_tier(model.into(), tier))
    {
        tier
    } else {
        ServiceTier::Default
    }
}

/// Whether `model` is the catalog entry with this provider and model id.
fn same_model(model: &Model, provider: &str, id: &str) -> bool {
    model.provider.as_str() == provider && model.id.as_ref() == id
}

/// A scope entry keeps its original wire fields for connection snapshots.
fn scoped_identity(entry: &Value) -> Option<(&str, &str)> {
    let model = entry.get("model")?;
    Some((model.get("provider")?.as_str()?, model.get("id")?.as_str()?))
}

fn cycle_direction(payload: &Value) -> CycleDirection {
    if payload.get("direction").and_then(Value::as_str) == Some("backward") {
        CycleDirection::Backward
    } else {
        CycleDirection::Forward
    }
}

/// Start at the first match, or at slot zero when the model left the catalog.
fn neighbor<T>(
    items: &[T],
    direction: CycleDirection,
    current: Option<&ModelRef>,
    is_current: impl Fn(&T, &ModelRef) -> bool,
) -> Option<usize> {
    let len = items.len();
    if len < 2 {
        return None;
    }
    let index = current
        .and_then(|id| items.iter().position(|item| is_current(item, id)))
        .unwrap_or(0);
    Some(match direction {
        CycleDirection::Backward => (index + len - 1) % len,
        CycleDirection::Forward => (index + 1) % len,
    })
}

/// Keep catalog indices, not model copies. Only the chosen model survives the switch.
fn cycle_target(
    scoped: &[Value],
    mut available: Vec<Model>,
    current: Option<&ModelRef>,
    direction: CycleDirection,
) -> Option<(Model, Option<ModelThinkingLevel>)> {
    let selected = |model: &Model, id: &ModelRef| same_model(model, &id.provider, &id.model_id);
    if scoped.is_empty() {
        let index = neighbor(&available, direction, current, selected)?;
        return Some((available.swap_remove(index), None));
    }
    let candidates: Vec<_> = scoped
        .iter()
        .filter_map(|entry| {
            let (provider, id) = scoped_identity(entry)?;
            let index = available
                .iter()
                .position(|model| same_model(model, provider, id))?;
            Some((index, entry))
        })
        .collect();
    let next = neighbor(&candidates, direction, current, |(index, _), id| {
        selected(&available[*index], id)
    })?;
    let (index, entry) = candidates[next];
    let level = entry
        .get("thinkingLevel")
        .and_then(Value::as_str)
        .and_then(ModelThinkingLevel::parse);
    Some((available.swap_remove(index), level))
}

/// A rejected cvar command can carry structured data as well as a message.
pub(crate) type CvarReply = Result<Option<Value>, SwitchError>;

#[derive(Debug, thiserror::Error)]
pub(crate) enum SwitchError {
    #[error("{0}")]
    Message(String),
    #[error(transparent)]
    Cvar(CvarLineError),
}

pub(crate) fn transport(payload: &Value) -> Result<&'static str, &'static str> {
    payload
        .get("transport")
        .and_then(|value| Transport::deserialize(value).ok())
        .map(|transport| match transport {
            Transport::Auto => "auto",
            Transport::Sse => "sse",
            Transport::Websocket | Transport::WebsocketCached => "web-socket",
        })
        .ok_or("a transport")
}

pub(crate) fn queue_mode(payload: &Value) -> Result<&str, &'static str> {
    payload
        .get("mode")
        .and_then(Value::as_str)
        .filter(|mode| QUEUE_MODES.contains(mode))
        .ok_or("mode \"all\" or \"one-at-a-time\"")
}

pub(crate) fn enabled(payload: &Value) -> Option<&'static str> {
    payload
        .get("enabled")
        .and_then(Value::as_bool)
        .map(|enabled| if enabled { "true" } else { "false" })
}

/// The main conversation's agent.
async fn main_agent(hosted: &HostedSession) -> eukhe_durable::session::SessionResult<Agent> {
    hosted.main()?.agent(&BACKGROUND_CONTEXT).await
}

impl Worker {
    /// `cycle_model { direction? }` (TS `session.cycleModel`): cycle within
    /// the scoped model list when one is set (each entry clamped to the
    /// available catalog), else within the available catalog. Fewer than
    /// two candidates answer success with `null` data, like TS.
    pub(crate) async fn handle_cycle_model(&self, payload: &Value) -> CommandResult {
        let hosted = self.ready_session()?;
        // Same serialization as `set_model`: the cycle's switch and tier
        // re-clamp run under the replacement gate.
        let _replacement_gate = self.replacement_gate.lock().await;
        let scoped = Arc::clone(&lock_core(&self.core).scoped_models);
        let current = main_agent(&hosted).await?.model;
        let available = hosted
            .deps()
            .models
            .get_available(None, AuthOperationOptions::default())
            .await
            .map_err(anyhow::Error::msg)?;
        let Some((next_model, scoped_thinking)) = cycle_target(
            &scoped,
            available,
            current.as_ref(),
            cycle_direction(payload),
        ) else {
            return Ok(Some(Value::Null));
        };
        let thinking_level = self
            .apply_model(&hosted, &next_model, scoped_thinking, ModelSave::Chat)
            .await?;
        // The clamp runs BEFORE the roster flush so the published snapshot
        // carries the clamped tier with the switched-to model.
        self.clamp_service_tier_for_model();
        self.push_roster_delta();
        let service_tier = lock_core(&self.core)
            .active_service_tier
            .unwrap_or(ServiceTier::Auto);
        Ok(Some(json!({
            "model": next_model,
            "thinkingLevel": thinking_level.as_str(),
            "serviceTier": service_tier.as_str(),
            "isScoped": !scoped.is_empty(),
        })))
    }

    /// Re-clamp the active service tier for the shown model (TS
    /// `_clampServiceTierForModel` on a model switch, #2144's
    /// `clampServiceTier`): a preference the model does not support
    /// degrades to `default`; the `service_tier_changed` event fires only
    /// when the ACTIVE tier moves. The stored preference keeps the
    /// requested tier, so switching back to (or resuming on) a capable
    /// model re-applies it.
    pub(crate) fn clamp_service_tier_for_model(&self) {
        let (changed, clamped) = {
            let mut core = lock_core(&self.core);
            let clamped = core
                .service_tier
                .map(|tier| effective_service_tier(&core, &self.session, tier));
            let previous_active = core.active_service_tier;
            core.active_service_tier = clamped;
            (clamped != previous_active, clamped)
        };
        if changed {
            self.emit_worker_event(SessionEvent::ServiceTierChanged {
                service_tier: clamped.unwrap_or(ServiceTier::Auto),
            });
        }
    }

    /// The replacement sessions (`new_session` / `switch_session` /
    /// `import_jsonl` / `fork`) re-seed the service tier like a create: the
    /// session's default preference, then the active tier re-clamps against
    /// the restored model (the clamp's event contract).
    pub(crate) fn reseed_service_tier_for_replacement(&self) {
        let Some(hosted) = self.session.get() else {
            return;
        };
        let default_tier = hosted.deps().settings.manager().get_default_service_tier();
        lock_core(&self.core).service_tier = Some(default_tier);
        self.clamp_service_tier_for_model();
    }

    /// `set_scoped_models { scopedModels }` (TS
    /// `session.setScopedModels`): store the scoped model list the cycler
    /// and the connection state surface.
    pub(crate) fn handle_set_scoped_models(&self, payload: &Value) -> CommandResult {
        self.ready_session()?;
        let Some(scoped) = payload.get("scopedModels").and_then(Value::as_array) else {
            anyhow::bail!("set_scoped_models requires a scopedModels array");
        };
        for entry in scoped {
            if scoped_identity(entry).is_none() {
                anyhow::bail!("set_scoped_models requires scopedModels entries with a model");
            }
            if let Some(level) = entry.get("thinkingLevel") {
                if level.as_str().and_then(ModelThinkingLevel::parse).is_none() {
                    anyhow::bail!(
                        "Invalid thinking level: expected one of {}",
                        THINKING_LEVELS.join(", ")
                    );
                }
            }
        }
        let snapshot = Arc::from(scoped.as_slice());
        lock_core(&self.core).scoped_models = snapshot;
        Ok(None)
    }

    /// `cycle_thinking_level { direction? }` (TS
    /// `session.cycleThinkingLevel`): one step through the levels the
    /// model offers, forward unless `direction` is `backward`, wrapping at
    /// the ends (`cycle_thinking_level`). A ladder
    /// of fewer than two levels (no model, no reasoning, an `off`-only
    /// map) answers success with `null` data: nothing changes. Else the
    /// step applies through the `set_thinking_level` flow.
    pub(crate) async fn handle_cycle_thinking_level(&self, payload: &Value) -> DaemonResponse {
        const COMMAND: &str = "cycle_thinking_level";
        let hosted = match self.hosted(COMMAND) {
            Ok(hosted) => hosted,
            Err(response) => return response,
        };
        let direction = cycle_direction(payload);
        let agent = match main_agent(&hosted).await {
            Ok(agent) => agent,
            Err(error) => {
                return response_failure(None, COMMAND, &error.to_string(), None);
            }
        };
        let Some(next) = agent
            .model
            .as_ref()
            .and_then(|model| {
                hosted
                    .deps()
                    .models
                    .get_model(&model.provider, &model.model_id)
            })
            .and_then(|model| cycle_thinking_level(&model, agent.thinking_level, direction))
        else {
            return response_success(None, COMMAND, Some(Value::Null));
        };
        let applied = self
            .handle_set_thinking_level(&json!({ "level": next.as_str() }))
            .await;
        if !applied.success {
            return applied;
        }
        response_success(None, COMMAND, Some(json!({ "level": next.as_str() })))
    }

    /// `set_service_tier { serviceTier }` (TS `session.setServiceTier`,
    /// #2144 semantics): the preference keeps the REQUESTED tier (only the
    /// active state clamps), so switching to a capable model re-applies it;
    /// the settings default (which the durable stream reads) persists only
    /// when the model supports the tier; and the `service_tier_changed`
    /// event follows an effective change. An unchanged request answers
    /// success without side effects.
    pub(crate) async fn handle_set_service_tier(&self, payload: &Value) -> DaemonResponse {
        const COMMAND: &str = "set_service_tier";
        if let Err(response) = self.hosted(COMMAND) {
            return response;
        }
        // The tier mutation runs under the replacement gate so a session
        // swap's re-seed never interleaves with it.
        let _replacement_gate = self.replacement_gate.lock().await;
        let Some(tier) = payload
            .get("serviceTier")
            .cloned()
            .filter(|value| !value.is_null())
            .and_then(|value| serde_json::from_value::<ServiceTier>(value).ok())
        else {
            return response_failure(
                None,
                COMMAND,
                "set_service_tier requires a serviceTier",
                None,
            );
        };
        let (preference_changed, effective_changed, supported, effective) = {
            let mut core = lock_core(&self.core);
            let effective = effective_service_tier(&core, &self.session, tier);
            let preference_changed = core.service_tier != Some(tier);
            let supported = effective == tier;
            let effective_changed = core.active_service_tier != Some(effective);
            core.service_tier = Some(tier);
            core.active_service_tier = Some(effective);
            (preference_changed, effective_changed, supported, effective)
        };
        if preference_changed && supported {
            // TS persists the default only when the model supports the
            // tier (#2144: `supportsServiceTier(this.model, serviceTier)`);
            // here the default is this session's own set.
            let saved = self
                .write_cvar(
                    &table::DEFAULT_SERVICE_TIER,
                    tier.as_str(),
                    CvarLineScope::Session,
                )
                .await;
            if let Err(error) = saved {
                // The session already switched; the default is best-effort
                // like TS.
                eprintln!("eukhe-daemon worker: setting the default service tier failed: {error}");
            }
        }
        if effective_changed {
            self.emit_worker_event(SessionEvent::ServiceTierChanged {
                service_tier: effective,
            });
        }
        response_success(None, COMMAND, None)
    }

    /// Readiness errors take precedence over a malformed field. The commit
    /// rechecks readiness after the unlock.
    #[tracing::instrument(skip(self, decl, value), fields(id = decl.id))]
    pub(crate) async fn handle_switch(
        &self,
        command: &str,
        decl: &Decl,
        value: Result<&str, &'static str>,
    ) -> CvarReply {
        self.ready_session()
            .map_err(|error| SwitchError::Message(error.to_string()))?;
        let value = value
            .map_err(|required| SwitchError::Message(format!("{command} requires {required}")))?;
        self.write_cvar(decl, value, CvarLineScope::Session)
            .await
            .map(|()| None)
    }

    /// `cvar { line, global }`: run a cvar command list for this session
    /// (its own sets and aliases), or with `global` write its `set` /
    /// `toggle` commands to the global config.cfg. Answers the replicated
    /// values; a rejected command applies nothing and fails with its typed
    /// `data` ([`CvarFailureData`]).
    #[tracing::instrument(skip(self, payload))]
    pub(crate) async fn handle_cvar(&self, payload: &Value) -> CvarReply {
        let Some(line) = payload.get("line").and_then(Value::as_str) else {
            return Err(SwitchError::Message("cvar requires a line".to_owned()));
        };
        let scope = if payload.get("global").and_then(Value::as_bool) == Some(true) {
            CvarLineScope::Global
        } else {
            CvarLineScope::Session
        };
        let session = self.cvar_session()?;
        run_cvar_line(&session, line, scope, &BACKGROUND_CONTEXT)
            .await
            .map(|values| Some(json!({ "values": values, "errors": [] })))
            .map_err(SwitchError::Cvar)
    }

    /// `cvar_save`: write this session's own sets of persisting cvars to
    /// its `agents/<agent>.cfg`.
    #[tracing::instrument(skip(self))]
    pub(crate) async fn handle_cvar_save(&self) -> CvarReply {
        let session = self.cvar_session()?;
        save_agent_cfg(&session)
            .await
            .map(|()| None)
            .map_err(SwitchError::Cvar)
    }

    fn cvar_session(&self) -> Result<Arc<EukheSession>, SwitchError> {
        self.ready_session()
            .and_then(|hosted| hosted.session().map_err(Into::into))
            .map_err(|error| SwitchError::Message(error.to_string()))
    }

    #[tracing::instrument(skip(self, decl, value), fields(id = decl.id))]
    pub(crate) async fn write_cvar(
        &self,
        decl: &Decl,
        value: &str,
        scope: CvarLineScope,
    ) -> Result<(), SwitchError> {
        let session = self.cvar_session()?;
        set_cvar(&session, decl, value, scope, &BACKGROUND_CONTEXT)
            .await
            .map_err(SwitchError::Cvar)
    }

    /// `abort_retry` (TS `session.abortRetry`): stop an in-flight provider
    /// retry. A retry is part of the main conversation's run, so stopping
    /// it aborts the run; the queued inputs the abort withdraws stay
    /// suspended (shown, resubmitted by `resume_queue`), like `abort`.
    /// Without a retry in progress the command is a success no-op.
    pub(crate) async fn handle_abort_retry(&self) -> CommandResult {
        let hosted = self.ready_session()?;
        let withdrawn = {
            let core = lock_core(&self.core);
            core.view
                .as_ref()
                .filter(|view| view.translator.mirror().retry.is_some())
                .map(|view| view.inbox.clone())
        };
        let Some(withdrawn) = withdrawn else {
            return Ok(None);
        };
        hosted
            .main()?
            .abort(ConversationAbortOptions::default(), &BACKGROUND_CONTEXT)
            .await?;
        crate::worker::mutate_withdrawn(&hosted, &self.core, &self.events, move |mut state| {
            state
                .suspended
                .extend(withdrawn.iter().map(WithdrawnInput::from));
            (state, ())
        })
        .await?;
        self.emit_action_update();
        hosted.events_delivered().await;
        Ok(None)
    }
}

/// The failure response of `command` for a cvar line that did not apply:
/// the message is the error's text; a rejected command also carries its
/// typed `data` (`{ kind, id?, message }`: the wire line drops `error`
/// when `data` is present).
pub(crate) fn cvar_failure(command: &str, error: SwitchError) -> DaemonResponse {
    let message = error.to_string();
    let mut response = response_failure(None, command, &message, None);
    let data = match error {
        SwitchError::Cvar(CvarLineError::Cvar(error)) => {
            let (kind, id) = match error {
                CvarError::Parse(_) => (CvarFailureKind::Parse, None),
                CvarError::Expand(ExpandError::Cycle { alias }) => {
                    (CvarFailureKind::Cycle, Some(alias))
                }
                CvarError::Expand(ExpandError::Unknown { alias }) => {
                    (CvarFailureKind::UnknownAlias, Some(alias))
                }
                CvarError::Undeclared { id } => (CvarFailureKind::Undeclared, Some(id)),
                CvarError::BadValue { id, .. } => (CvarFailureKind::BadValue, Some(id)),
                CvarError::Global { id } => (CvarFailureKind::Global, Some(id)),
                CvarError::NotBool { id } => (CvarFailureKind::NotBool, Some(id)),
                CvarError::Action { id } => (CvarFailureKind::Action, Some(id)),
                CvarError::Document { id } => (CvarFailureKind::Document, Some(id)),
            };
            Some(CvarFailureData { kind, id, message })
        }
        SwitchError::Message(_)
        | SwitchError::Cvar(
            CvarLineError::NotGlobal { .. } | CvarLineError::Unnamed | CvarLineError::Io(_),
        ) => None,
    };
    response.data = data.and_then(|data| serde_json::to_value(data).ok());
    response
}

#[cfg(test)]
mod tests;
