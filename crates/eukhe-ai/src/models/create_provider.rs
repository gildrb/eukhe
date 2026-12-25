use std::sync::{Arc, Mutex, PoisonError};

use eukhe_types::pi_ai::IndexMap;
use eukhe_types::pi_ai::{AnyModel, Model, ProviderHeaders};
use futures::future::BoxFuture;

use super::provider::{
  FilterAllModelsFn, FilterModelsFn, ModelsPersistence, ModelsPublication, Provider,
  RefreshModelsContext,
};
use crate::api::lazy::lazy_stream;
use crate::api::{ProviderClassifier, ProviderImages, ProviderStreams};
use crate::auth::ProviderAuth;
use crate::models_store::ModelsStoreEntry;
use crate::utils::diagnostics::Thrown;
use crate::utils::model_operations::{classifier_error_result, image_error_result};
use crate::utils::models_error::{ModelsError, ModelsErrorCode};

pub type FetchModelsFn = Arc<
  dyn Fn(RefreshModelsContext) -> BoxFuture<'static, Result<Vec<AnyModel>, Thrown>> + Send + Sync,
>;

#[derive(Debug, Clone)]
pub enum ProviderApi {
  Single(ProviderStreams),
  ByApi(IndexMap<String, ProviderStreams>),
}

impl ProviderApi {
  fn has_streams(&self) -> bool {
    match self {
      Self::Single(_) => true,
      Self::ByApi(by_api) => !by_api.is_empty(),
    }
  }

  fn streams(&self) -> Vec<ProviderStreams> {
    match self {
      Self::Single(streams) => vec![streams.clone()],
      Self::ByApi(by_api) => by_api.values().cloned().collect(),
    }
  }
}

#[derive(Clone, Default)]
pub struct CreateProviderOptions {
  pub id: String,
  pub name: Option<String>,
  pub base_url: Option<String>,
  pub headers: Option<ProviderHeaders>,
  pub auth: ProviderAuth,
  pub models: Arc<[AnyModel]>,
  pub fetch_models: Option<FetchModelsFn>,
  pub filter_models: Option<FilterModelsFn>,
  pub filter_all_models: Option<FilterAllModelsFn>,
  pub api: Option<ProviderApi>,
  pub images: Option<IndexMap<String, ProviderImages>>,
  pub classifiers: Option<IndexMap<String, ProviderClassifier>>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("Provider {id}: at least one of \"api\", \"images\", or \"classifiers\" is required.")]
pub struct CreateProviderError {
  pub id: String,
}

fn models_error(code: ModelsErrorCode, message: String) -> Thrown {
  Arc::new(ModelsError::new(code, message))
}

/// # Errors
pub fn create_provider(input: CreateProviderOptions) -> Result<Provider, CreateProviderError> {
  let has_streams = input.api.as_ref().is_some_and(ProviderApi::has_streams);
  let has_images = input
    .images
    .as_ref()
    .is_some_and(|images| !images.is_empty());
  let has_classifiers = input
    .classifiers
    .as_ref()
    .is_some_and(|classifiers| !classifiers.is_empty());
  if !has_streams && !has_images && !has_classifiers {
    return Err(CreateProviderError { id: input.id });
  }
  Ok(build_provider(input))
}

struct Catalog {
  baseline: Arc<[AnyModel]>,
  current: Mutex<Arc<[AnyModel]>>,
}

impl Catalog {
  fn current(&self) -> Arc<[AnyModel]> {
    Arc::clone(&self.current.lock().unwrap_or_else(PoisonError::into_inner))
  }

  fn set_dynamic(&self, dynamic: Vec<AnyModel>) {
    let merged: Arc<[AnyModel]> = if dynamic.is_empty() {
      Arc::clone(&self.baseline)
    } else {
      let mut merged = self.baseline.to_vec();
      for model in dynamic {
        let index = merged
          .iter()
          .position(|entry| entry.model_type() == model.model_type() && entry.id() == model.id());
        if let Some(index) = index {
          merged[index] = model;
        } else {
          merged.push(model);
        }
      }
      merged.into()
    };
    *self.current.lock().unwrap_or_else(PoisonError::into_inner) = merged;
  }
}

fn api_for(api: Option<&ProviderApi>, model: &Model) -> Option<ProviderStreams> {
  match api? {
    ProviderApi::Single(streams) => Some(streams.clone()),
    ProviderApi::ByApi(by_api) => by_api.get(model.api.as_str()).cloned(),
  }
}

fn missing_api_stream(
  provider_id: &str,
  model: &Model,
) -> crate::utils::event_stream::AssistantMessageEventStream {
  let error = models_error(
    ModelsErrorCode::Stream,
    format!(
      "Provider {provider_id} has no API implementation for \"{}\"",
      model.api
    ),
  );
  lazy_stream(model, async move { Err(error) })
}

fn dynamic_publication(
  catalog: &Arc<Catalog>,
  persist: ModelsPersistence,
  models: Vec<AnyModel>,
) -> ModelsPublication {
  let catalog = Arc::clone(catalog);
  ModelsPublication {
    persist,
    update: Some(Box::new(move || catalog.set_dynamic(models))),
  }
}

fn refresh_with_fetch(
  provider_id: String,
  catalog: Arc<Catalog>,
  fetch_models: FetchModelsFn,
) -> super::provider::RefreshModelsFn {
  Arc::new(move |context: RefreshModelsContext| {
    let provider_id = provider_id.clone();
    let catalog = Arc::clone(&catalog);
    let fetch_models = Arc::clone(&fetch_models);
    Box::pin(async move {
      if let Some(stored) = &context.stored {
        let restored: Vec<AnyModel> = stored
          .models
          .iter()
          .filter(|model| model.provider() == provider_id)
          .cloned()
          .collect();
        let publication = dynamic_publication(&catalog, ModelsPersistence::Keep, restored);
        let published = context.publish(publication).await?;
        if !published {
          return Ok(());
        }
      }
      if !context.allow_network || context.signal.aborted() {
        return Ok(());
      }
      let fetched = fetch_models(context.clone()).await?;
      if context.signal.aborted() {
        return Ok(());
      }
      let entry = ModelsStoreEntry {
        models: fetched.clone(),
        checked_at: Some(super::date_now()),
        ..ModelsStoreEntry::default()
      };
      let publication = dynamic_publication(&catalog, ModelsPersistence::Write(entry), fetched);
      context.publish(publication).await?;
      Ok(())
    })
  })
}

#[allow(clippy::too_many_lines)] // One provider object literal, as in TS.
pub(crate) fn build_provider(input: CreateProviderOptions) -> Provider {
  let CreateProviderOptions {
    id,
    name,
    base_url,
    headers,
    auth,
    models,
    fetch_models,
    filter_models,
    filter_all_models,
    api,
    images,
    classifiers,
  } = input;
  let api = api.map(Arc::new);
  let streams: Vec<ProviderStreams> = api.as_deref().map_or_else(Vec::new, ProviderApi::streams);
  let catalog = Arc::new(Catalog {
    current: Mutex::new(Arc::clone(&models)),
    baseline: models,
  });

  let models_catalog = Arc::clone(&catalog);
  let stream_api = api.clone();
  let stream_id = id.clone();
  let simple_api = api.clone();
  let simple_id = id.clone();

  let mut provider = Provider {
    id: id.clone(),
    name: name.unwrap_or_else(|| id.clone()),
    base_url,
    headers,
    dedups_requests: false,
    auth,
    get_models: Arc::new(move || Ok(models_catalog.current())),
    refresh_models: fetch_models
      .map(|fetch| refresh_with_fetch(id.clone(), Arc::clone(&catalog), fetch)),
    filter_models,
    filter_all_models,
    stream: Arc::new(move |model, context, options| {
      api_for(stream_api.as_deref(), model).map_or_else(
        || missing_api_stream(&stream_id, model),
        |streams| (streams.stream)(model, context, options),
      )
    }),
    stream_simple: Arc::new(move |model, context, options| {
      api_for(simple_api.as_deref(), model).map_or_else(
        || missing_api_stream(&simple_id, model),
        |streams| (streams.stream_simple)(model, context, options),
      )
    }),
    fetch_deferred: None,
    cancel_deferred: None,
    generate_images: None,
    classify: None,
  };

  if streams.iter().any(|entry| entry.fetch_deferred.is_some()) {
    let api = api.clone();
    let provider_id = id.clone();
    provider.fetch_deferred = Some(Arc::new(move |model, handle, options| {
      let implementation =
        api_for(api.as_deref(), model).and_then(|streams| streams.fetch_deferred);
      let (provider_id, request_model, handle) =
        (provider_id.clone(), model.clone(), handle.clone());
      lazy_stream(model, async move {
        let Some(fetch) = implementation else {
          return Err(::core::convert::Into::into({
            models_error(
              ModelsErrorCode::Provider,
              format!(
                "Provider {provider_id} does not support deferred responses for \"{}\"",
                request_model.api
              ),
            )
          }));
        };
        Ok(fetch(&request_model, &handle, options))
      })
    }));
  }
  if streams.iter().any(|entry| entry.cancel_deferred.is_some()) {
    let api = api;
    let provider_id = id.clone();
    provider.cancel_deferred = Some(Arc::new(move |model, handle, options| {
      let implementation =
        api_for(api.as_deref(), model).and_then(|streams| streams.cancel_deferred);
      let Some(cancel) = implementation else {
        let error = models_error(
          ModelsErrorCode::Provider,
          format!(
            "Provider {provider_id} cannot cancel deferred responses for \"{}\"",
            model.api
          ),
        );
        return Box::pin(async move { Err(error) });
      };
      cancel(model, handle, options)
    }));
  }
  if let Some(images) = images.filter(|images| !images.is_empty()) {
    let provider_id = id.clone();
    provider.generate_images = Some(Arc::new(move |model, context, options| {
      if let Some(implementation) = images.get(&model.api) {
        (implementation.generate_images)(model, context, options)
      } else {
        let error = models_error(
          ModelsErrorCode::Provider,
          format!(
            "Provider {provider_id} has no image generation implementation for \"{}\"",
            model.api
          ),
        );
        let result = image_error_result(model, &error, false);
        Box::pin(async move { result })
      }
    }));
  }
  if let Some(classifiers) = classifiers.filter(|classifiers| !classifiers.is_empty()) {
    let provider_id = id;
    provider.classify = Some(Arc::new(move |model, context, options| {
      if let Some(implementation) = classifiers.get(&model.api) {
        (implementation.classify)(model, context, options)
      } else {
        let error = models_error(
          ModelsErrorCode::Provider,
          format!(
            "Provider {provider_id} has no classifier implementation for \"{}\"",
            model.api
          ),
        );
        let result = classifier_error_result(model, &error, false);
        Box::pin(async move { result })
      }
    }));
  }

  provider
}
