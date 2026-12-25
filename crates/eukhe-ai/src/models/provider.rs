use std::fmt;
use std::sync::Arc;

use eukhe_chord::context::AbortSignal;
use eukhe_types::pi_ai::{AnyModel, Model, ProviderHeaders};
use futures::future::BoxFuture;

use crate::api::{
  CancelDeferredFn, ClassifyFn, FetchDeferredFn, GenerateImagesFn, StreamFn, StreamSimpleFn,
};
use crate::auth::{Credential, ProviderAuth};
use crate::models_store::ModelsStoreEntry;
use crate::utils::diagnostics::Thrown;

pub type GetModelsFn = Arc<dyn Fn() -> Result<Arc<[AnyModel]>, Thrown> + Send + Sync>;

pub fn chat_models(models: &[AnyModel]) -> impl Iterator<Item = &Model> {
  models.iter().filter_map(|model| match model {
    AnyModel::Chat(model) => Some(model),
    AnyModel::Image(_) | AnyModel::Classifier(_) => None,
  })
}

pub type RefreshModelsFn =
  Arc<dyn Fn(RefreshModelsContext) -> BoxFuture<'static, Result<(), Thrown>> + Send + Sync>;

pub type FilterModelsFn = Arc<dyn Fn(Vec<Model>, Option<&Credential>) -> Vec<Model> + Send + Sync>;

pub type FilterAllModelsFn =
  Arc<dyn Fn(Vec<AnyModel>, Option<&Credential>) -> Vec<AnyModel> + Send + Sync>;

#[derive(Clone)]
pub struct Provider {
  pub id: String,
  pub name: String,
  pub base_url: Option<String>,
  pub headers: Option<ProviderHeaders>,
  pub dedups_requests: bool,
  pub auth: ProviderAuth,
  pub get_models: GetModelsFn,
  pub refresh_models: Option<RefreshModelsFn>,
  pub filter_models: Option<FilterModelsFn>,
  pub filter_all_models: Option<FilterAllModelsFn>,
  pub stream: StreamFn,
  pub stream_simple: StreamSimpleFn,
  pub fetch_deferred: Option<FetchDeferredFn>,
  pub cancel_deferred: Option<CancelDeferredFn>,
  pub generate_images: Option<GenerateImagesFn>,
  pub classify: Option<ClassifyFn>,
}

impl fmt::Debug for Provider {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("Provider")
      .field("id", &self.id)
      .field("name", &self.name)
      .field("base_url", &self.base_url)
      .field("headers", &self.headers)
      .field("dedups_requests", &self.dedups_requests)
      .field("auth", &self.auth)
      .field("refresh_models", &self.refresh_models.is_some())
      .field("fetch_deferred", &self.fetch_deferred.is_some())
      .field("cancel_deferred", &self.cancel_deferred.is_some())
      .field("generate_images", &self.generate_images.is_some())
      .field("classify", &self.classify.is_some())
      .finish_non_exhaustive()
  }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub enum ModelsPersistence {
  #[default]
  Keep,
  Delete,
  Write(ModelsStoreEntry),
}

#[derive(Default)]
pub struct ModelsPublication {
  pub persist: ModelsPersistence,
  pub update: Option<Box<dyn FnOnce() + Send>>,
}

impl fmt::Debug for ModelsPublication {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("ModelsPublication")
      .field("persist", &self.persist)
      .field("update", &self.update.is_some())
      .finish()
  }
}

pub type PublishFn =
  Arc<dyn Fn(ModelsPublication) -> BoxFuture<'static, Result<bool, Thrown>> + Send + Sync>;

#[derive(Clone)]
pub struct RefreshModelsContext {
  pub credential: Option<Credential>,
  pub stored: Option<ModelsStoreEntry>,
  pub publisher: PublishFn,
  pub allow_network: bool,
  pub force: Option<bool>,
  pub signal: AbortSignal,
}

impl RefreshModelsContext {
  /// # Errors
  pub async fn publish(&self, publication: ModelsPublication) -> Result<bool, Thrown> {
    (self.publisher)(publication).await
  }
}

impl fmt::Debug for RefreshModelsContext {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("RefreshModelsContext")
      .field("credential", &self.credential)
      .field("stored", &self.stored)
      .field("allow_network", &self.allow_network)
      .field("force", &self.force)
      .field("signal", &self.signal)
      .finish_non_exhaustive()
  }
}
