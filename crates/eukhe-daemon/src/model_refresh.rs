use std::time::SystemTime;

use eukhe_core::models::refresh::{local_clock, refresh_models, report_lines, ProviderSelection};
use serde_json::{json, Value};

use crate::model_catalog::catalog_snapshot;
use crate::worker::{CommandResult, Worker};

#[cfg(test)]
const COMMAND: &str = "refresh_models";

/// The providers a `refresh_models` payload names: every signed-in one
/// when it names none.
fn selection(payload: &Value) -> ProviderSelection {
  let named: Vec<String> = payload
    .get("providers")
    .and_then(Value::as_array)
    .into_iter()
    .flatten()
    .filter_map(Value::as_str)
    .map(str::to_owned)
    .collect();
  if named.is_empty() {
    ProviderSelection::SignedIn
  } else {
    ProviderSelection::Named(named)
  }
}

impl Worker {
  /// `refresh_models`: refresh, join the new models into the session,
  /// answer the report and the catalog.
  #[tracing::instrument(skip_all)]
  pub(crate) async fn handle_refresh_models(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let agent_dir = self.config.agent_dir.clone();
    // A fresh collection: the credentials as they are now.
    let loaded = eukhe_core::durable::create_models(&agent_dir);
    eukhe_core::durable::budget::wrap_models_with_budget(
      &loaded.models,
      &eukhe_core::durable::budget::BudgetGate::daemon(&agent_dir),
    );
    let refreshed = refresh_models(
      &agent_dir,
      &loaded.models,
      &selection(payload),
      SystemTime::now(),
    )
    .await?;
    eukhe_core::durable::join_refreshed_models(&hosted.deps().models, &refreshed.models);
    let lines = report_lines(
      &refreshed.report,
      &local_clock(&refreshed.report.refreshed_at),
    );
    let mut data = catalog_snapshot(&agent_dir);
    if let Value::Object(object) = &mut data {
      object.insert("report".to_owned(), json!(refreshed.report));
      object.insert("lines".to_owned(), json!(lines));
    }
    Ok(Some(data))
  }
}

#[cfg(test)]
#[path = "model_refresh_tests.rs"]
mod tests;
