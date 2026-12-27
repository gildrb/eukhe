use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_ai::auth::{env_api_key_auth, ProviderAuth};
use eukhe_ai::models::{chat_models, GetModelsFn, Models, Provider};
use eukhe_types::pi_ai::{AnyModel, IndexMap, Model};

use super::compose::layered_streams;

pub(super) fn grouped(catalog: &[eukhe_types::ai::Model]) -> IndexMap<String, Vec<Model>> {
  let mut joining = IndexMap::<String, Vec<Model>>::new();
  for entry in catalog {
    let model = match session_model(entry) {
      Ok(model) => model,
      Err(error) => {
        tracing::warn!(
          "catalog model {}/{} has no session form: {error}",
          entry.provider,
          entry.id
        );
        continue;
      }
    };
    if let Some(models) = joining.get_mut(&entry.provider) {
      models.push(model);
    } else {
      joining.insert(entry.provider.clone(), vec![model]);
    }
  }
  joining
}

pub(super) fn with_catalog_models(
  mut providers: Vec<Provider>,
  catalog: &[eukhe_types::ai::Model],
) -> Vec<Provider> {
  let mut joining = grouped(catalog);
  for provider in &mut providers {
    if let Some(models) = joining.swap_remove(&provider.id) {
      let base = Arc::new(provider.clone());
      let entries: Arc<[Model]> = models.into();
      provider.get_models =
        joined_getter(Arc::clone(&base.get_models), move || Arc::clone(&entries));
      (provider.stream, provider.stream_simple) = layered_streams(Some(base));
    }
  }
  providers.extend(
    joining
      .into_iter()
      .map(|(id, models)| catalog_provider(id, models)),
  );
  providers
}

pub(super) fn with_overlay(
  models: &Models,
  mut provider: Provider,
  initial: Vec<Model>,
) -> Provider {
  let overlay = models.register_catalog_overlay(&provider.id, initial);
  provider.get_models = joined_getter(provider.get_models, overlay);
  provider
}

pub(super) fn empty_provider(id: String) -> Provider {
  catalog_provider(id, Vec::new())
}

fn session_model(model: &eukhe_types::ai::Model) -> Result<Model, serde_json::Error> {
  serde_json::to_value(model).and_then(serde_json::from_value)
}

type Joined = Option<(Arc<[AnyModel]>, Arc<[Model]>, Arc<[AnyModel]>)>;

fn joined_getter(
  base: GetModelsFn,
  entries: impl Fn() -> Arc<[Model]> + Send + Sync + 'static,
) -> GetModelsFn {
  let joined: Mutex<Joined> = Mutex::new(None);
  Arc::new(move || {
    let current = base()?;
    let models = entries();
    let mut cache = joined.lock().unwrap_or_else(PoisonError::into_inner);
    if models.is_empty() {
      *cache = None;
      return Ok(current);
    }
    if let Some((seen, snapshot, list)) = cache.as_ref() {
      if Arc::ptr_eq(seen, &current) && Arc::ptr_eq(snapshot, &models) {
        return Ok(Arc::clone(list));
      }
    }
    let list: Arc<[AnyModel]> = {
      let ids: HashSet<&str> = chat_models(&current)
        .map(|model| model.id.as_ref())
        .collect();
      current
        .iter()
        .cloned()
        .chain(
          models
            .iter()
            .filter(|model| !ids.contains(model.id.as_ref()))
            .cloned()
            .map(AnyModel::Chat),
        )
        .collect()
    };
    *cache = Some((current, models, Arc::clone(&list)));
    Ok(list)
  })
}

fn catalog_provider(id: String, models: Vec<Model>) -> Provider {
  let models: Arc<[AnyModel]> = models.into_iter().map(AnyModel::Chat).collect();
  let get_models: GetModelsFn = Arc::new(move || Ok(Arc::clone(&models)));
  let (stream, stream_simple) = layered_streams(None);
  Provider {
    name: id.clone(),
    auth: ProviderAuth {
      api_key: Some(env_api_key_auth(&format!("{id} API key"), &[])),
      oauth: None,
    },
    id,
    base_url: None,
    headers: None,
    dedups_requests: false,
    get_models,
    refresh_models: None,
    filter_models: None,
    filter_all_models: None,
    stream,
    stream_simple,
    fetch_deferred: None,
    cancel_deferred: None,
    generate_images: None,
    classify: None,
  }
}

#[cfg(test)]
#[path = "catalog_tests.rs"]
mod tests;
