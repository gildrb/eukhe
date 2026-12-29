use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelsRefreshReport {
  pub refreshed_at: String,
  pub providers: Vec<ProviderRefresh>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderRefresh {
  pub provider: String,
  #[serde(flatten)]
  pub outcome: RefreshOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum RefreshOutcome {
  Refreshed {
    added: Vec<AddedModel>,
    known: usize,
  },
  Skipped {
    reason: SkipReason,
  },
  Failed {
    error: String,
  },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddedModel {
  pub id: String,
  pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
  NoListingEndpoint,
  NotSignedIn,
  NotInCatalog,
}

#[cfg(test)]
#[path = "models_refresh_tests.rs"]
mod tests;
