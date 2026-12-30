use std::collections::HashSet;

use eukhe_types::acceptance::{AcceptanceCheck, AcceptanceState};
use eukhe_types::daemon::{DaemonCommand, SessionSummary};
use eukhe_types::effects::{RanEffect, UnknownEffect};
use serde_json::{json, Map, Value};

use super::extensions::{effect_ledgers, reply, ExtensionError};
use super::{jsonrpc, DaemonLink};
use crate::acp::wire_events::check_text;

pub(super) const METHOD: &str = "_eukhe/run_report";

pub(super) struct EffectsBefore {
  ran: HashSet<String>,
  unknown: HashSet<String>,
}

pub(super) async fn effects_before(link: &DaemonLink, session: &str) -> Option<EffectsBefore> {
  let (ran, unknown) = effect_ledgers(link, session).await.ok()?;
  Some(EffectsBefore {
    ran: ran.effects.into_iter().map(|effect| effect.id).collect(),
    unknown: unknown
      .effects
      .into_iter()
      .map(|effect| effect.id)
      .collect(),
  })
}

pub(super) struct Turn<'a> {
  pub(super) acp_session_id: &'a str,
  pub(super) daemon_session_id: &'a str,
  pub(super) turn_id: u64,
  pub(super) reply: &'a Value,
  pub(super) answer: Option<String>,
  pub(super) before: Option<EffectsBefore>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
  Acceptance,
  Effects,
  Left,
}

impl Part {
  fn name(self) -> &'static str {
    match self {
      Part::Acceptance => "acceptance",
      Part::Effects => "effects",
      Part::Left => "left",
    }
  }
}

pub(super) async fn report(link: &DaemonLink, turn: Turn<'_>) -> Value {
  let acceptance = reply::<AcceptanceState>(
    link,
    DaemonCommand::GetAcceptance {
      id: None,
      active_session_id: turn.daemon_session_id.to_string(),
      rest: Map::default(),
    },
  )
  .await
  .ok();
  let effects = match (
    turn.before.as_ref(),
    effect_ledgers(link, turn.daemon_session_id).await,
  ) {
    (Some(before), Ok((ran, unknown))) => Some(new_effects(before, ran.effects, unknown.effects)),
    (None, _) | (_, Err(_)) => None,
  };
  let state = reply::<SessionSummary>(
    link,
    DaemonCommand::GetState {
      id: None,
      active_session_id: turn.daemon_session_id.to_string(),
      rest: Map::default(),
    },
  )
  .await;
  notification(&turn, acceptance.as_ref(), effects, state)
}

fn notification(
  turn: &Turn<'_>,
  acceptance: Option<&AcceptanceState>,
  effects: Option<(Vec<RanEffect>, Vec<UnknownEffect>)>,
  state: Result<SessionSummary, ExtensionError>,
) -> Value {
  let mut unreadable = Vec::new();
  if acceptance.is_none() {
    unreadable.push(Part::Acceptance);
  }
  if effects.is_none() {
    unreadable.push(Part::Effects);
  }
  let left = if let Ok(SessionSummary {
    left,
    left_error: None,
    ..
  }) = state
  {
    left.unwrap_or_default()
  } else {
    unreadable.push(Part::Left);
    Vec::new()
  };
  let (stop_reason, error) = turn_end(turn.reply);
  let (ran, unknown) = effects.unwrap_or_default();
  let mut params = json!({
      "sessionId": turn.acp_session_id,
      "promptTurnId": turn.turn_id,
      "stopReason": stop_reason,
      "answer": turn.answer,
      "label": acceptance.map(|state| state.label.as_str()),
      "certified": acceptance.is_some_and(|state| state.label.passed()),
      "checks": acceptance.map_or_default(|state| state.checks.iter().map(|check| check_row(check, state)).collect::<Vec<_>>()),
      "ran": ran,
      "unknown": unknown,
      "left": left,
  });
  if let Some(state) = acceptance {
    add_evidence(&mut params, state);
  }
  if let Some(error) = error {
    params["error"] = json!(error);
  }
  if !unreadable.is_empty() {
    params["unreadable"] = json!(unreadable
      .iter()
      .map(|part| part.name())
      .collect::<Vec<_>>());
  }
  jsonrpc::notification(METHOD, &params)
}

fn add_evidence(params: &mut Value, state: &AcceptanceState) {
  params["state"] = json!(state.state);
  params["revision"] = json!(state.revision);
  params["attacks"] = Value::Array(
    state
      .attacks
      .iter()
      .filter(|mark| mark.at == state.state)
      .map(|mark| json!(mark))
      .collect(),
  );
}

fn turn_end(reply: &Value) -> (Value, Option<String>) {
  match (reply.get("result"), reply.get("error")) {
    (Some(result), _) => (
      result.get("stopReason").cloned().unwrap_or(Value::Null),
      None,
    ),
    (None, Some(error)) => (
      Value::Null,
      Some(
        error["data"]["details"]
          .as_str()
          .or_else(|| error["message"].as_str())
          .unwrap_or("the turn failed")
          .to_string(),
      ),
    ),
    (None, None) => (Value::Null, None),
  }
}

fn new_effects(
  before: &EffectsBefore,
  ran: Vec<RanEffect>,
  unknown: Vec<UnknownEffect>,
) -> (Vec<RanEffect>, Vec<UnknownEffect>) {
  (
    ran
      .into_iter()
      .filter(|effect| !before.ran.contains(&effect.id))
      .collect(),
    unknown
      .into_iter()
      .filter(|effect| !before.unknown.contains(&effect.id))
      .collect(),
  )
}

fn check_row(check: &AcceptanceCheck, state: &AcceptanceState) -> Value {
  let kind = serde_json::to_value(&check.spec)
    .ok()
    .and_then(|spec| spec.get("kind").cloned())
    .unwrap_or(Value::Null);
  let result = check.result_at(state.state);
  json!({
      "kind": kind,
      "text": check_text(&check.spec),
      "verdict": result.map(|result| result.verdict.as_str()),
      "summary": result.map(|result| result.summary.as_str()),
  })
}

#[cfg(test)]
#[path = "run_report_tests.rs"]
mod tests;
