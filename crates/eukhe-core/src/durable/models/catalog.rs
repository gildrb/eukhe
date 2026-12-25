use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_ai::auth::{env_api_key_auth, ProviderAuth};
use eukhe_ai::models::{chat_models, GetModelsFn, Provider};
use eukhe_types::pi_ai::{AnyModel, Model};

use super::compose::layered_streams;

pub(super) fn with_catalog_models(
  providers: Vec<Provider>,
  catalog: &[eukhe_types::ai::Model],
) -> Vec<Provider> {
  let mut joining: Vec<(String, Vec<Model>)> = Vec::new();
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
    if let Some((_, models)) = joining
      .iter_mut()
      .find(|(id, _)| *id == model.provider.as_str())
    {
      models.push(model);
    } else {
      joining.push((model.provider.as_str().to_owned(), vec![model]));
    }
  }
  let mut layered: Vec<Provider> = providers
    .into_iter()
    .map(|provider| {
      if let Some(index) = joining.iter().position(|(id, _)| *id == provider.id) {
        with_models(provider, joining.swap_remove(index).1)
      } else {
        provider
      }
    })
    .collect();
  layered.extend(
    joining
      .into_iter()
      .map(|(id, models)| catalog_provider(id, models)),
  );
  layered
}

fn session_model(model: &eukhe_types::ai::Model) -> Result<Model, serde_json::Error> {
  serde_json::to_value(model).and_then(serde_json::from_value)
}

type Joined = Option<(Arc<[AnyModel]>, Arc<[AnyModel]>)>;

fn with_models(base: Provider, models: Vec<Model>) -> Provider {
  let base = Arc::new(base);
  let joined: Mutex<Joined> = Mutex::new(None);
  let own = Arc::clone(&base);
  let get_models: GetModelsFn = Arc::new(move || {
    let current = (own.get_models)()?;
    let mut cache = joined.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((seen, list)) = cache.as_ref() {
      if Arc::ptr_eq(seen, &current) {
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
    *cache = Some((current, Arc::clone(&list)));
    Ok(list)
  });
  let (stream, stream_simple) = layered_streams(Some(Arc::clone(&base)));
  Provider {
    get_models,
    stream,
    stream_simple,
    ..Provider::clone(&base)
  }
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
