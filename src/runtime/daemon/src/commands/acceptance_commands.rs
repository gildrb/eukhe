use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_types::acceptance::{owner_checks, AcceptanceState, CheckSpec};
use serde::Deserialize;
use serde_json::Value;

use crate::worker::{CommandResult, Worker};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AcceptanceRequest {
  #[serde(default)]
  checks: Vec<CheckSpec>,
  #[serde(default)]
  max_returns: Option<u64>,
  #[serde(default)]
  intent: Option<bool>,
}

impl AcceptanceRequest {
  /// # Errors
  pub(crate) fn parse(payload: &Value) -> Result<Self, serde_json::Error> {
    Self::deserialize(payload)
  }

  pub(crate) fn specs(self) -> (Vec<CheckSpec>, Option<u64>) {
    (
      owner_checks(self.checks, self.intent.unwrap_or(true)),
      self.max_returns,
    )
  }
}

fn state_data(state: &AcceptanceState) -> Value {
  serde_json::to_value(state).unwrap_or(Value::Null)
}

impl Worker {
  pub(crate) async fn handle_set_acceptance(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let request = AcceptanceRequest::parse(payload)
      .map_err(|error| anyhow::anyhow!("Invalid acceptance checks: {error}"))?;
    let (specs, max_returns) = request.specs();
    let session = hosted.session()?;
    let state = session
      .set_acceptance(&session.main(), specs, max_returns, &BACKGROUND_CONTEXT)
      .await?;
    hosted.events_delivered().await;
    Ok(Some(state_data(&state)))
  }

  pub(crate) async fn handle_get_acceptance(&self) -> CommandResult {
    let session = self.ready_session()?.session()?;
    let state = session
      .acceptance_state(&session.main(), &BACKGROUND_CONTEXT)
      .await?;
    Ok(Some(state_data(&state)))
  }
}

#[cfg(test)]
mod tests;
