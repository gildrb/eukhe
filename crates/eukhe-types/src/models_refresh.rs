use serde::{Deserialize, Serialize};

/// One refresh: when it ran (UTC ISO 8601) and each provider's outcome,
/// in provider order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelsRefreshReport {
  pub refreshed_at: String,
  pub providers: Vec<ProviderRefresh>,
}

/// One provider's outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderRefresh {
  pub provider: String,
  #[serde(flatten)]
  pub outcome: RefreshOutcome,
}

/// What a provider's refresh came to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum RefreshOutcome {
  /// The listing answered: the models it added (the built-in catalog
  /// lacks them) and how many listed models the catalog has.
  Refreshed {
    added: Vec<AddedModel>,
    known: usize,
  },
  /// Nothing was asked.
  Skipped { reason: SkipReason },
  /// The listing request failed.
  Failed { error: String },
}

/// A model a listing added.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddedModel {
  pub id: String,
  pub name: String,
}

/// Why a provider was not asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
  /// The provider has no model-listing endpoint.
  NoListingEndpoint,
  /// A named provider has no credentials.
  NotSignedIn,
  /// No model of the catalog names a named provider.
  NotInCatalog,
}

#[cfg(test)]
#[path = "models_refresh_tests.rs"]
mod tests;
