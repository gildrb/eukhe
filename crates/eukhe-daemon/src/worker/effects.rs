//! The exactly-once effects surface: `get_unknown_effects` reads the main
//! conversation's ledger of steps a restart could not tell the outcome of
//! and treated as not run (the `eukhe.effects` document,
//! `eukhe_durable::harness::effects`), and `resolve_unknown_effect`
//! records a client's optional correction of one in a session commit;
//! `get_ran_effects` reads its ledger of irreversible effects that ran.
//! Nothing waits for one. Attached clients follow the ledger through
//! `unknown_effects_update` and `ran_effects_update` (the event bridge's
//! effects watch) and the attach snapshot's `unknownEffects` and
//! `ranEffects`.
//!
//! A subagent session's irreversible effects go up to its root's ledger:
//! the child hands each to its parent ([`relay_up`], `relay_ran_effect`
//! over the supervisor link, naming itself as the subagent), and a parent
//! records it when it is the root, else hands it on
//! (`Worker::handle_relay_ran_effect`).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::durable::ran_effects::record_on;
use eukhe_durable::harness::effects::{read_ran_effects, read_unknown_effects, resolve_unknown};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_types::daemon::DaemonCommand;
use eukhe_types::effects::{
    EffectResolution, RanEffect, RanEffectDraft, RanEffectsReply, ResolvedEffectReply,
    UnknownEffectsReply,
};
use serde::Deserialize as _;
use serde_json::Value;

use super::{lock_core, CommandResult, SessionCore, Worker};
use crate::supervisor_link::SupervisorLink;

/// The session `core` is a child of, if any (its persisted id, else its
/// live id).
fn parent_of(core: &SessionCore) -> Option<String> {
    core.parent_session_id
        .clone()
        .or_else(|| core.parent_active_session_id.clone())
}

/// Hand `draft`, an irreversible effect this subagent session (or one
/// below it) ran, to the parent session; answers the effect as the root
/// recorded it. A draft that names no subagent yet names this session.
///
/// # Errors
///
/// The session has no parent, or the relay failed or was refused.
pub(crate) async fn relay_up(
    core: &Mutex<SessionCore>,
    link: &SupervisorLink,
    active_session_id: &str,
    draft: RanEffectDraft,
) -> SessionResult<RanEffect> {
    let (parent, agent) = {
        let core = lock_core(core);
        let agent = core
            .session_name
            .clone()
            .or_else(|| core.rlm_child_id.clone())
            .unwrap_or_else(|| active_session_id.to_owned());
        (parent_of(&core), agent)
    };
    let parent =
        parent.ok_or_else(|| SessionError::error("a root session has no parent to relay to"))?;
    let command = DaemonCommand::RelayRanEffect {
        id: None,
        active_session_id: parent,
        effect: RanEffectDraft {
            agent: draft.agent.or(Some(agent)),
            ..draft
        },
        rest: serde_json::Map::default(),
    };
    let command = serde_json::to_value(&command).map_err(SessionError::other)?;
    let data = link
        .request_success(
            command,
            Duration::from_millis(crate::supervisor::WORKER_REQUEST_TIMEOUT_MS),
        )
        .await
        .map_err(|error| {
            SessionError::error(format!(
                "the parent session did not record the effect: {error:#}"
            ))
        })?;
    RanEffect::deserialize(data).map_err(SessionError::other)
}

/// The relay of the child session `core` hosts, for its
/// `SessionConfig::ran_effect_relay`.
pub(crate) fn relay(
    core: Arc<Mutex<SessionCore>>,
    link: Arc<SupervisorLink>,
    active_session_id: String,
) -> eukhe_core::durable::ran_effects::RanEffectRelay {
    Arc::new(move |draft| {
        let (core, link, active) = (
            Arc::clone(&core),
            Arc::clone(&link),
            active_session_id.clone(),
        );
        Box::pin(async move { relay_up(&core, &link, &active, draft).await })
    })
}

impl Worker {
    /// `get_unknown_effects`: the ledger, oldest first, corrected or not.
    #[tracing::instrument(skip(self))]
    pub(crate) async fn handle_get_unknown_effects(&self) -> CommandResult {
        let hosted = self.ready_session()?;
        let effects =
            read_unknown_effects(hosted.harness(), hosted.main()?.id(), &BACKGROUND_CONTEXT)
                .await?;
        Ok(Some(
            serde_json::to_value(UnknownEffectsReply { effects }).unwrap_or(Value::Null),
        ))
    }

    /// `get_ran_effects`: the session's ledger of irreversible effects
    /// that ran, by id (a root session's: its subagents' too).
    #[tracing::instrument(skip(self))]
    pub(crate) async fn handle_get_ran_effects(&self) -> CommandResult {
        let hosted = self.ready_session()?;
        let effects =
            read_ran_effects(hosted.harness(), hosted.main()?.id(), &BACKGROUND_CONTEXT).await?;
        Ok(Some(
            serde_json::to_value(RanEffectsReply { effects }).unwrap_or(Value::Null),
        ))
    }

    /// `relay_ran_effect`: an irreversible effect a subagent below this
    /// session ran. The root records it in its ledger; any other session
    /// hands it on to its parent. The data is the effect as recorded.
    #[tracing::instrument(skip(self, payload))]
    pub(crate) async fn handle_relay_ran_effect(&self, payload: &Value) -> CommandResult {
        let hosted = self.ready_session()?;
        let draft = payload
            .get("effect")
            .and_then(|effect| RanEffectDraft::deserialize(effect).ok())
            .ok_or_else(|| anyhow::Error::msg("Invalid irreversible effect relay"))?;
        let child = parent_of(&lock_core(&self.core)).is_some();
        let effect = if child {
            relay_up(
                &self.core,
                &self.supervisor_link,
                &self.config.active_session_id,
                draft,
            )
            .await
        } else {
            record_on(
                hosted.harness(),
                hosted.main()?.id(),
                draft,
                &BACKGROUND_CONTEXT,
            )
            .await
        }?;
        Ok(Some(serde_json::to_value(effect).unwrap_or(Value::Null)))
    }

    /// `resolve_unknown_effect`: settle the open effect `effectId` as
    /// `resolution` (`ran` or `notRun`) and answer it as resolved. An id
    /// the ledger holds no open effect of (never noted, or settled
    /// already) changes nothing and fails.
    #[tracing::instrument(skip(self, payload))]
    pub(crate) async fn handle_resolve_unknown_effect(&self, payload: &Value) -> CommandResult {
        let hosted = self.ready_session()?;
        let effect_id = payload
            .get("effectId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| anyhow::Error::msg("resolve_unknown_effect requires an effectId"))?;
        let resolution = payload
            .get("resolution")
            .and_then(|resolution| EffectResolution::deserialize(resolution).ok())
            .ok_or_else(|| {
                anyhow::Error::msg(
                    "resolve_unknown_effect requires resolution \"ran\" or \"notRun\"",
                )
            })?;
        let id = effect_id.to_owned();
        let conversation_id = hosted.main()?.id();
        let effect =
            hosted
                .harness()
                .commit(
                    move |tx| async move {
                        resolve_unknown(&tx, conversation_id, &id, resolution).await
                    },
                    &BACKGROUND_CONTEXT,
                )
                .await?
                .ok_or_else(|| anyhow::anyhow!("No open unknown effect: {effect_id}"))?;
        Ok(Some(
            serde_json::to_value(ResolvedEffectReply { effect }).unwrap_or(Value::Null),
        ))
    }
}
