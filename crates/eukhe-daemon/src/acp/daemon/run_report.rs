use std::collections::HashSet;

use eukhe_types::acceptance::{AcceptanceCheck, AcceptanceState};
use eukhe_types::daemon::DaemonCommand;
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
  let mut unreadable: Vec<Part> = Vec::new();
  let acceptance = reply::<AcceptanceState>(
    link,
    DaemonCommand::GetAcceptance {
      id: None,
      active_session_id: turn.daemon_session_id.to_string(),
      rest: Map::default(),
    },
  )
  .await
  .inspect_err(|_| unreadable.push(Part::Acceptance))
  .ok();
  let effects = match (
    turn.before.as_ref(),
    effect_ledgers(link, turn.daemon_session_id).await,
  ) {
    (Some(before), Ok((ran, unknown))) => Some(new_effects(before, ran.effects, unknown.effects)),
    (None, _) | (_, Err(_)) => {
      unreadable.push(Part::Effects);
      None
    }
  };
  let left = work_left(link, turn.daemon_session_id)
    .await
    .inspect_err(|_| unreadable.push(Part::Left))
    .ok();
  let (stop_reason, error) = turn_end(turn.reply);
  let (ran, unknown) = effects.unwrap_or_default();
  let mut params = json!({
      "sessionId": turn.acp_session_id,
      "promptTurnId": turn.turn_id,
      "stopReason": stop_reason,
      "answer": turn.answer,
      "label": acceptance.as_ref().map(|state| state.label.as_str()),
      "certified": acceptance.as_ref().is_some_and(|state| state.label.passed()),
      "checks": acceptance.as_ref().map_or_default(|state| state.checks.iter().map(check_row).collect::<Vec<_>>()),
      "ran": ran,
      "unknown": unknown,
      "left": left.flatten().unwrap_or_default(),
  });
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

fn check_row(check: &AcceptanceCheck) -> Value {
  let kind = serde_json::to_value(&check.spec)
    .ok()
    .and_then(|spec| spec.get("kind").cloned())
    .unwrap_or(Value::Null);
  json!({
      "kind": kind,
      "text": check_text(&check.spec),
      "verdict": check.result.as_ref().map(|result| result.verdict.as_str()),
      "summary": check.result.as_ref().map(|result| result.summary.clone()),
  })
}

async fn work_left(
  link: &DaemonLink,
  session: &str,
) -> Result<Option<Vec<String>>, ExtensionError> {
  let state = reply::<Value>(
    link,
    DaemonCommand::GetState {
      id: None,
      active_session_id: session.to_string(),
      rest: Map::default(),
    },
  )
  .await?;
  serde_json::from_value(state.get("left").cloned().unwrap_or(Value::Null))
    .map_err(ExtensionError::Decode)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_turn_end_reads_the_reply() {
    assert_eq!(
      [
        turn_end(&json!({ "id": 1, "result": { "stopReason": "cancelled" } })),
        turn_end(
          &json!({ "id": 1, "error": { "code": -32603, "message": "Internal error",
                    "data": { "details": "eukhe turn failed: no_model" } } })
        ),
      ],
      [
        (json!("cancelled"), None),
        (Value::Null, Some("eukhe turn failed: no_model".to_string())),
      ]
    );
  }
}
