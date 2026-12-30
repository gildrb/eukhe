use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use eukhe_ai::capabilities::{Capability, ListedModel, Support};
use eukhe_ai::models::{Models, ModelsCapabilityOptions};
use eukhe_models::overlay::{
  overlay_models, provider_listing, with_provider_listing, ProviderListing, RefreshOverlay,
};
use eukhe_types::ai::Model;
use eukhe_types::models_refresh::{
  AddedModel, ModelsRefreshReport, ProviderRefresh, RefreshOutcome, SkipReason,
};
use futures::FutureExt;

use crate::providers::auth::{AuthStorage, AUTH_FILE_NAME, OPENAI_CODEX_PROVIDER_ID};
use crate::providers::models::ModelRegistry;
use crate::resources::settings::storage::{atomic_write_with, AtomicWriteOptions};
use crate::session::AccountBook;

pub(crate) mod routes;

pub const OVERLAY_FILE_NAME: &str = "models-refresh.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderSelection {
  SignedIn,
  Named(Vec<String>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Refreshed {
  pub report: ModelsRefreshReport,
  pub models: Vec<Model>,
}

fn overlay_path(agent_dir: &Path) -> PathBuf {
  agent_dir.join(OVERLAY_FILE_NAME)
}

#[must_use]
pub fn load_overlay(agent_dir: &Path) -> RefreshOverlay {
  let path = overlay_path(agent_dir);
  let text = match std::fs::read_to_string(&path) {
    Ok(text) => text,
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
      return RefreshOverlay::default();
    }
    Err(error) => {
      tracing::warn!("{} does not read: {error}", path.display());
      return RefreshOverlay::default();
    }
  };
  serde_json::from_str(&text).unwrap_or_else(|error| {
    tracing::warn!("{} does not parse: {error}", path.display());
    RefreshOverlay::default()
  })
}

#[must_use]
pub fn overlay_catalog_models(agent_dir: &Path, pinned: &[Model]) -> Vec<Model> {
  overlay_models(pinned, &load_overlay(agent_dir))
}

fn save_overlay(agent_dir: &Path, overlay: &RefreshOverlay) -> anyhow::Result<()> {
  let mut text = serde_json::to_string_pretty(overlay)?;
  text.push('\n');
  atomic_write_with(
    &overlay_path(agent_dir),
    &text,
    AtomicWriteOptions { fsync: true },
  )
}

fn providers<'a>(models: impl Iterator<Item = &'a Model>) -> BTreeSet<&'a str> {
  models.map(|model| model.provider.as_str()).collect()
}

fn selected_providers(
  registry: &ModelRegistry,
  selection: &ProviderSelection,
) -> Vec<(String, Option<SkipReason>)> {
  let signed_in = providers(registry.get_available().into_iter());
  match selection {
    ProviderSelection::SignedIn => signed_in
      .into_iter()
      .map(|provider| (provider.to_owned(), None))
      .collect(),
    ProviderSelection::Named(names) => {
      let known = providers(registry.get_all());
      let mut seen = BTreeSet::new();
      names
        .iter()
        .filter(|name| seen.insert(name.as_str()))
        .map(|name| {
          let skip = if signed_in.contains(name.as_str()) {
            None
          } else if known.contains(name.as_str()) {
            Some(SkipReason::NotSignedIn)
          } else {
            Some(SkipReason::NotInCatalog)
          };
          (name.clone(), skip)
        })
        .collect()
    }
  }
}

#[derive(Debug, PartialEq, Eq)]
pub enum LiveListing {
  Listed {
    models: Vec<ListedModel>,
    warning: Option<String>,
  },
  Failed(String),
}

fn merge_listings(listings: Vec<(String, Vec<ListedModel>)>, failures: &[String]) -> LiveListing {
  if listings.is_empty() {
    return LiveListing::Failed(failures.join("; "));
  }
  let mut seen = HashSet::new();
  let models = listings
    .into_iter()
    .flat_map(|(_, models)| models)
    .filter(|model| seen.insert(model.id.clone()))
    .collect();
  let warning =
    (!failures.is_empty()).then(|| format!("partial model list: {}", failures.join("; ")));
  LiveListing::Listed { models, warning }
}

pub async fn live_listing(
  agent_dir: &Path,
  models: &Models,
  model: &eukhe_types::pi_ai::Model,
) -> LiveListing {
  let provider = model.provider.as_str();
  if provider == OPENAI_CODEX_PROVIDER_ID {
    let book = AccountBook::new(agent_dir.join(AUTH_FILE_NAME));
    let accounts = book.accounts(provider);
    if accounts.len() > 1 {
      let book = Arc::new(book);
      let replies = futures::future::join_all(accounts.into_iter().map(|account| {
        let identity = account.identity;
        let bound = book.bind(models, Arc::from(identity.as_str()));
        async move {
          let reply = bound
            .list_models(model, ModelsCapabilityOptions::default())
            .await;
          (identity, reply)
        }
      }))
      .boxed()
      .await;
      let mut listings = Vec::new();
      let mut failures = Vec::new();
      for (index, (identity, reply)) in replies.into_iter().enumerate() {
        match reply {
          Ok(listed) => listings.push((identity, listed)),
          Err(error) => failures.push(format!("account {}: {error}", index + 1)),
        }
      }
      if !listings.is_empty() {
        routes::ModelRoutes::new(agent_dir).listed(provider, &listings);
      }
      return merge_listings(listings, &failures);
    }
  }
  match models
    .list_models(model, ModelsCapabilityOptions::default())
    .await
  {
    Ok(models) => LiveListing::Listed {
      models,
      warning: None,
    },
    Err(error) => LiveListing::Failed(error.to_string()),
  }
}

async fn ask_provider(
  agent_dir: &Path,
  models: &Models,
  provider: &str,
  skip: Option<SkipReason>,
) -> Result<LiveListing, SkipReason> {
  if let Some(reason) = skip {
    return Err(reason);
  }
  let Some(model) = models.get_models(Some(provider)).into_iter().find(|model| {
    matches!(
      models.capabilities(model).support(Capability::ListModels),
      Support::Native { .. }
    )
  }) else {
    return Err(SkipReason::NoListingEndpoint);
  };
  Ok(live_listing(agent_dir, models, &model).await)
}

fn failed(error: &str) -> RefreshOutcome {
  RefreshOutcome::Failed {
    error: error.split_whitespace().collect::<Vec<_>>().join(" "),
  }
}

fn partial_refresh(
  overlay: &mut RefreshOverlay,
  provider: &str,
  listing: Option<ProviderListing>,
  refreshed_at: &str,
) {
  overlay.offered.remove(provider);
  refreshed_at.clone_into(&mut overlay.refreshed_at);
  let Some(ProviderListing {
    mut added, offered, ..
  }) = listing
  else {
    return;
  };
  if !added.is_empty() {
    let previous = overlay.providers.entry(provider.to_owned()).or_default();
    added.extend(
      previous
        .drain(..)
        .filter(|model| !offered.contains(model.id.as_ref())),
    );
    *previous = added;
  }
}

fn listing_outcome(listing: Option<&ProviderListing>) -> RefreshOutcome {
  RefreshOutcome::Refreshed {
    added: listing
      .iter()
      .flat_map(|listing| &listing.added)
      .map(|model| AddedModel {
        id: model.id.to_string(),
        name: model.name.to_string(),
      })
      .collect(),
    known: listing.map_or(0, |listing| listing.known),
  }
}

fn iso(instant: SystemTime) -> String {
  let millis = instant.duration_since(UNIX_EPOCH).map_or(0, |duration| {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
  });
  crate::storage::history::manager::format_iso(millis)
}

/// # Errors
pub async fn refresh_models(
  agent_dir: &Path,
  models: &Models,
  selection: &ProviderSelection,
  now: SystemTime,
) -> anyhow::Result<Refreshed> {
  let registry = ModelRegistry::create(
    AuthStorage::create(agent_dir),
    agent_dir.join("models.json"),
  );
  let pinned = ModelRegistry::built_in_catalog_models();
  let providers = selected_providers(&registry, selection);
  let asked = futures::future::join_all(
    providers
      .iter()
      .map(|(provider, skip)| ask_provider(agent_dir, models, provider, *skip)),
  )
  .await;
  let refreshed_at = iso(now);
  let mut overlay = load_overlay(agent_dir);
  let mut answered = false;
  let mut rows = Vec::with_capacity(providers.len());
  for ((provider, _), reply) in providers.into_iter().zip(asked) {
    let outcome = match reply {
      Ok(LiveListing::Listed { models, warning }) => {
        let listing = provider_listing(pinned, &provider, &models);
        answered = true;
        if let Some(error) = warning {
          partial_refresh(&mut overlay, &provider, listing, &refreshed_at);
          failed(&error)
        } else {
          let summary = listing_outcome(listing.as_ref());
          overlay = with_provider_listing(overlay, &provider, listing, &refreshed_at);
          summary
        }
      }
      Err(reason) => RefreshOutcome::Skipped { reason },
      Ok(LiveListing::Failed(error)) => failed(&error),
    };
    rows.push(ProviderRefresh { provider, outcome });
  }
  if answered {
    save_overlay(agent_dir, &overlay)?;
  }
  Ok(Refreshed {
    report: ModelsRefreshReport {
      refreshed_at,
      providers: rows,
    },
    models: overlay_models(pinned, &overlay),
  })
}

#[must_use]
pub fn local_clock(iso: &str) -> String {
  eukhe_platform::local_time::parse_utc_iso(iso)
    .and_then(|instant| eukhe_platform::local_time::local_time(instant).ok())
    .map_or_else(
      || iso.to_owned(),
      |local| format!("{:02}:{:02}", local.hour, local.minute),
    )
}

#[must_use]
pub fn report_lines(report: &ModelsRefreshReport, clock: &str) -> Vec<String> {
  if report.providers.is_empty() {
    return vec!["No signed-in provider has a model-listing endpoint.".to_owned()];
  }
  let mut lines = vec![format!("Model lists refreshed at {clock}")];
  for row in &report.providers {
    let provider = &row.provider;
    match &row.outcome {
      RefreshOutcome::Refreshed { added, known } => {
        lines.push(format!(
          "{provider}: {} new, {known} already known",
          added.len()
        ));
        lines.extend(
          added
            .iter()
            .map(|model| format!("  {provider}/{}  {}", model.id, model.name)),
        );
      }
      RefreshOutcome::Skipped { reason } => {
        let reason = match reason {
          SkipReason::NoListingEndpoint => "no model-listing endpoint",
          SkipReason::NotSignedIn => "not signed in",
          SkipReason::NotInCatalog => "unknown provider",
        };
        lines.push(format!("{provider}: skipped: {reason}"));
      }
      RefreshOutcome::Failed { error } => lines.push(format!("{provider}: failed: {error}")),
    }
  }
  lines
}

#[cfg(test)]
#[path = "refresh_tests.rs"]
mod tests;
