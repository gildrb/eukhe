use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use eukhe_chord::context::{AbortController, AbortSignal};
use eukhe_types::pi_ai::IndexMap;
use eukhe_types::pi_ai::{AnyModel, Model, ModelType};
use futures::future::try_join_all;

use super::provider::{chat_models, Provider};
use super::{merge_headers, model_headers_as_provider_headers, CatalogModel};
use crate::auth::{
  default_provider_auth_context, refresh_stored_oauth_credential, resolve_provider_auth,
  ApiKeyCredential, ApiKeyResolveInput, AuthCheck, AuthContext, AuthInteraction,
  AuthOperationOptions, AuthResolutionOverrides, AuthResult, AuthType, Credential, CredentialStore,
  InMemoryCredentialStore, LoginOptions, OAuthCredential, ProviderAuthInteraction,
};
use crate::models_store::{InMemoryModelsStore, ModelsStore};
use crate::utils::abort::{operation_signal, race_with_abort_signal};
use crate::utils::diagnostics::Thrown;
use crate::utils::model_operations::is_model_type;
use crate::utils::models_error::{ModelsError, ModelsErrorCode};

pub(super) fn models_error(code: ModelsErrorCode, message: String) -> Thrown {
  Arc::new(ModelsError::new(code, message))
}

pub(super) fn models_error_with_cause(
  code: ModelsErrorCode,
  message: String,
  cause: Thrown,
) -> Thrown {
  Arc::new(ModelsError::with_cause(code, message, cause))
}

#[derive(Clone, Default)]
pub struct CreateModelsOptions {
  pub credentials: Option<Arc<dyn CredentialStore>>,
  pub models_store: Option<Arc<dyn ModelsStore>>,
  pub auth_context: Option<Arc<dyn AuthContext>>,
}

#[derive(Default)]
pub(super) struct RefreshState {
  pub(super) generations: HashMap<String, u64>,
  pub(super) controllers: IndexMap<String, AbortController>,
}

pub type ProviderLayer = Arc<dyn Fn(Provider) -> Provider + Send + Sync>;

type CatalogSlot = Arc<Mutex<Arc<[Model]>>>;

pub(super) struct ModelsInner {
  pub(super) providers: Mutex<IndexMap<String, Arc<Provider>>>,
  catalog_overlays: Mutex<HashMap<String, CatalogSlot>>,
  pub(super) models_store: Arc<dyn ModelsStore>,
  pub(super) auth_context: Arc<dyn AuthContext>,
  pub(super) refresh: Mutex<RefreshState>,
  pub(super) publication_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
  pub(super) new_provider_layer: Mutex<Option<ProviderLayer>>,
}

#[derive(Clone)]
pub struct Models {
  pub(super) inner: Arc<ModelsInner>,
  pub(super) credentials: Arc<dyn CredentialStore>,
}

#[must_use]
pub fn create_models(options: CreateModelsOptions) -> Models {
  Models {
    credentials: options
      .credentials
      .unwrap_or_else(|| Arc::new(InMemoryCredentialStore::new())),
    inner: Arc::new(ModelsInner {
      providers: Mutex::new(IndexMap::new()),
      catalog_overlays: Mutex::new(HashMap::new()),
      models_store: options
        .models_store
        .unwrap_or_else(|| Arc::new(InMemoryModelsStore::new())),
      auth_context: options
        .auth_context
        .unwrap_or_else(default_provider_auth_context),
      refresh: Mutex::new(RefreshState::default()),
      publication_locks: Mutex::new(HashMap::new()),
      new_provider_layer: Mutex::new(None),
    }),
  }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
  mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct AuthenticatedProvider {
  provider: Arc<Provider>,
  credential: Option<Credential>,
}

impl Models {
  #[must_use]
  pub fn with_credentials(&self, credentials: Arc<dyn CredentialStore>) -> Self {
    Self {
      inner: Arc::clone(&self.inner),
      credentials,
    }
  }

  pub fn register_catalog_overlay(
    &self,
    provider: &str,
    initial: Vec<Model>,
  ) -> impl Fn() -> Arc<[Model]> + Send + Sync + 'static {
    let slot: CatalogSlot = Arc::new(Mutex::new(initial.into()));
    lock(&self.inner.catalog_overlays).insert(provider.to_owned(), Arc::clone(&slot));
    move || Arc::clone(&lock(&slot))
  }

  pub fn replace_catalog_overlay(&self, snapshot: &mut IndexMap<String, Vec<Model>>) {
    for (id, slot) in lock(&self.inner.catalog_overlays).iter() {
      let mut current = lock(slot);
      if let Some(models) = snapshot.shift_remove(id) {
        *current = models.into();
      } else if !current.is_empty() {
        *current = Arc::default();
      }
    }
  }

  pub(super) fn providers_lock(&self) -> MutexGuard<'_, IndexMap<String, Arc<Provider>>> {
    lock(&self.inner.providers)
  }

  pub(super) fn refresh_lock(&self) -> MutexGuard<'_, RefreshState> {
    lock(&self.inner.refresh)
  }

  pub(super) fn publication_locks(
    &self,
  ) -> MutexGuard<'_, HashMap<String, Arc<tokio::sync::Mutex<()>>>> {
    lock(&self.inner.publication_locks)
  }

  pub fn set_provider(&self, provider: Provider) {
    self.supersede_provider_refresh(&provider.id);
    let layer = lock(&self.inner.new_provider_layer).clone();
    let mut providers = self.providers_lock();
    let provider = if let Some(layer) = layer.filter(|_| !providers.contains_key(&provider.id)) {
      layer(provider)
    } else {
      provider
    };
    providers.insert(provider.id.clone(), Arc::new(provider));
  }

  pub fn layer_new_providers(&self, layer: ProviderLayer) {
    *lock(&self.inner.new_provider_layer) = Some(layer);
  }

  pub fn delete_provider(&self, id: &str) {
    self.supersede_provider_refresh(id);
    self.providers_lock().shift_remove(id);
  }

  pub fn clear_providers(&self) {
    let mut ids: Vec<String> = self.providers_lock().keys().cloned().collect();
    let unlisted: Vec<String> = self
      .refresh_lock()
      .controllers
      .keys()
      .filter(|id| !ids.contains(id))
      .cloned()
      .collect();
    ids.extend(unlisted);
    for id in &ids {
      self.supersede_provider_refresh(id);
    }
    self.providers_lock().clear();
  }

  #[must_use]
  pub fn get_providers(&self) -> Vec<Arc<Provider>> {
    self.providers_lock().values().cloned().collect()
  }

  #[must_use]
  pub fn get_provider(&self, id: &str) -> Option<Arc<Provider>> {
    self.providers_lock().get(id).cloned()
  }

  #[must_use]
  pub fn get_models(&self, provider: Option<&str>) -> Vec<Model> {
    self
      .provider_models(provider)
      .iter()
      .flat_map(|models| chat_models(models).cloned())
      .collect()
  }

  fn selected_providers(&self, provider: Option<&str>) -> Vec<Arc<Provider>> {
    if let Some(provider) = provider {
      self.get_provider(provider).into_iter().collect()
    } else {
      self.get_providers()
    }
  }

  #[must_use]
  pub fn provider_models(&self, provider: Option<&str>) -> Vec<Arc<[AnyModel]>> {
    self
      .selected_providers(provider)
      .iter()
      .filter_map(|entry| (entry.get_models)().ok())
      .collect()
  }

  #[must_use]
  pub fn get_all_models(&self, provider: Option<&str>) -> Vec<AnyModel> {
    self
      .provider_models(provider)
      .iter()
      .flat_map(|models| models.iter().cloned())
      .collect()
  }

  #[must_use]
  pub fn get_models_of_type(&self, model_type: ModelType, provider: Option<&str>) -> Vec<AnyModel> {
    self
      .provider_models(provider)
      .iter()
      .flat_map(|models| models.iter())
      .filter(|model| is_model_type(model, model_type))
      .cloned()
      .collect()
  }

  #[must_use]
  pub fn get_model(&self, provider: &str, id: &str) -> Option<Model> {
    let models = (self.get_provider(provider)?.get_models)().ok()?;
    let mut chat = chat_models(&models);
    chat.find(|model| model.id.as_ref() == id).cloned()
  }

  #[must_use]
  pub fn get_model_of_type(
    &self,
    model_type: ModelType,
    provider: &str,
    id: &str,
  ) -> Option<AnyModel> {
    let models = (self.get_provider(provider)?.get_models)().ok()?;
    models
      .iter()
      .find(|model| is_model_type(model, model_type) && model.id() == id)
      .cloned()
  }

  pub(super) fn supersede_provider_refresh(&self, provider_id: &str) -> u64 {
    let (generation, previous) = {
      let mut state = self.refresh_lock();
      let generation = state.generations.get(provider_id).copied().unwrap_or(0) + 1;
      state.generations.insert(provider_id.to_owned(), generation);
      (generation, state.controllers.shift_remove(provider_id))
    };
    if let Some(previous) = previous {
      previous.abort(None);
    }
    generation
  }

  pub(super) async fn read_credential(
    &self,
    provider_id: &str,
    signal: &AbortSignal,
  ) -> Result<Option<Credential>, Thrown> {
    self
      .credentials
      .read(
        provider_id,
        AuthOperationOptions::with_signal(signal.clone()),
      )
      .await
      .map_err(|error| {
        models_error_with_cause(
          ModelsErrorCode::Auth,
          format!("Credential store read failed for {provider_id}"),
          error,
        )
      })
  }

  pub(super) async fn resolve_refresh_credential(
    &self,
    provider: &Provider,
    stored: Option<Credential>,
    signal: &AbortSignal,
  ) -> Result<Option<Credential>, Thrown> {
    let credential = match stored {
      Some(Credential::OAuth(token)) => {
        let Some(oauth) = &provider.auth.oauth else {
          return Ok(None);
        };
        if super::date_now() < token.expires {
          return Ok(Some(Credential::OAuth(token)));
        }
        if signal.aborted() {
          return Ok(None);
        }
        return refresh_stored_oauth_credential(
          self.credentials.as_ref(),
          &provider.id,
          oauth,
          |current: &OAuthCredential| super::date_now() >= current.expires,
          signal,
        )
        .await
        .map(|credential| credential.map(Credential::OAuth));
      }
      Some(Credential::ApiKey(key)) => Some(key),
      None => None,
    };

    let Some(api_key) = &provider.auth.api_key else {
      return Ok(None);
    };
    let result = api_key
      .resolve(ApiKeyResolveInput {
        ctx: Arc::clone(&self.inner.auth_context),
        credential,
        signal: signal.clone(),
      })
      .await?;
    Ok(result.map(|result| {
      Credential::ApiKey(ApiKeyCredential {
        key: result.auth.api_key,
        env: result.env,
        ..ApiKeyCredential::default()
      })
    }))
  }

  async fn check_provider_auth(
    &self,
    provider: &Provider,
    credential: Option<&Credential>,
    signal: &AbortSignal,
  ) -> Result<Option<AuthCheck>, Thrown> {
    let api_key_credential = match credential {
      Some(Credential::OAuth(_)) => {
        return Ok(provider.auth.oauth.as_ref().map(|_| AuthCheck {
          source: Some("OAuth".to_owned()),
          kind: AuthType::OAuth,
        }));
      }
      Some(Credential::ApiKey(key)) => Some(key),
      None => None,
    };
    let Some(api_key) = &provider.auth.api_key else {
      return Ok(None);
    };
    let input = ApiKeyResolveInput {
      ctx: Arc::clone(&self.inner.auth_context),
      credential: api_key_credential.cloned(),
      signal: signal.clone(),
    };
    if let Some(check) = api_key.check(input) {
      return check.await.map_err(|error| {
        models_error_with_cause(
          ModelsErrorCode::Auth,
          format!("API key auth check failed for provider {}", provider.id),
          error,
        )
      });
    }
    let resolution = resolve_provider_auth(
      &provider.id,
      &provider.auth,
      &self.credentials,
      &self.inner.auth_context,
      AuthResolutionOverrides {
        signal: Some(signal.clone()),
        ..AuthResolutionOverrides::default()
      },
    )
    .await?;
    Ok(resolution.map(|resolution| AuthCheck {
      source: resolution.source,
      kind: AuthType::ApiKey,
    }))
  }

  /// # Errors
  pub async fn check_auth(
    &self,
    provider_id: &str,
    options: AuthOperationOptions,
  ) -> Result<Option<AuthCheck>, Thrown> {
    let signal = operation_signal(options.signal);
    let this = self.clone();
    let provider_id = provider_id.to_owned();
    let check_signal = signal.clone();
    race_with_abort_signal(
      async move {
        check_signal.throw_if_aborted()?;
        let Some(provider) = this.get_provider(&provider_id) else {
          return Ok(None);
        };
        let credential = this.read_credential(&provider_id, &check_signal).await?;
        this
          .check_provider_auth(&provider, credential.as_ref(), &check_signal)
          .await
      },
      &signal,
    )
    .await
  }

  async fn get_authenticated_providers(
    &self,
    provider_id: Option<&str>,
    signal: &AbortSignal,
  ) -> Result<impl Iterator<Item = AuthenticatedProvider>, Thrown> {
    signal.throw_if_aborted()?;
    let providers = self.selected_providers(provider_id);
    let checks = try_join_all(providers.into_iter().map(|provider| async move {
      let credential = self.read_credential(&provider.id, signal).await?;
      let auth = self
        .check_provider_auth(&provider, credential.as_ref(), signal)
        .await?;
      Ok::<_, Thrown>(auth.map(|_| AuthenticatedProvider {
        provider,
        credential,
      }))
    }))
    .await?;
    Ok(checks.into_iter().flatten())
  }

  async fn available_models<T: Send + 'static>(
    &self,
    provider_id: Option<&str>,
    options: AuthOperationOptions,
    extend: impl Fn(&mut Vec<T>, &Provider, Option<&Credential>, &[AnyModel]) + Send + 'static,
  ) -> Result<Vec<T>, Thrown> {
    let signal = operation_signal(options.signal);
    let mut this = self.clone();
    let provider_id = provider_id.map(str::to_owned);
    let available_signal = signal.clone();
    race_with_abort_signal(
      async move {
        if provider_id.is_none() {
          if let Some(credentials) = this.credentials.for_discovery() {
            this.credentials = credentials;
          }
        }
        let providers = this
          .get_authenticated_providers(provider_id.as_deref(), &available_signal)
          .await?;
        let mut available = Vec::new();
        for AuthenticatedProvider {
          provider,
          credential,
        } in providers
        {
          let models = (provider.get_models)()?;
          extend(&mut available, &provider, credential.as_ref(), &models);
        }
        Ok(available)
      },
      &signal,
    )
    .await
  }

  /// # Errors
  pub async fn get_available(
    &self,
    provider_id: Option<&str>,
    options: AuthOperationOptions,
  ) -> Result<Vec<Model>, Thrown> {
    self
      .available_models(
        provider_id,
        options,
        |available, provider, credential, models| {
          let chat = chat_models(models).cloned();
          if let Some(filter) = &provider.filter_models {
            available.extend(filter(chat.collect(), credential));
          } else {
            available.extend(chat);
          }
        },
      )
      .await
  }

  /// # Errors
  pub async fn get_available_of_type(
    &self,
    model_type: ModelType,
    provider_id: Option<&str>,
    options: AuthOperationOptions,
  ) -> Result<Vec<AnyModel>, Thrown> {
    Ok(
      self
        .get_all_available(provider_id, options)
        .await?
        .into_iter()
        .filter(|model| is_model_type(model, model_type))
        .collect(),
    )
  }

  /// # Errors
  pub async fn get_all_available(
    &self,
    provider_id: Option<&str>,
    options: AuthOperationOptions,
  ) -> Result<Vec<AnyModel>, Thrown> {
    self
      .available_models(
        provider_id,
        options,
        |available, provider, credential, models| {
          if let Some(filter_all) = &provider.filter_all_models {
            available.extend(filter_all(models.to_vec(), credential));
          } else if let Some(filter) = &provider.filter_models {
            let available_chat_ids: HashSet<Arc<str>> =
              filter(chat_models(models).cloned().collect(), credential)
                .into_iter()
                .map(|model| model.id)
                .collect();
            available.extend(
              models
                .iter()
                .filter(|model| {
                  !is_model_type(model, ModelType::Chat) || available_chat_ids.contains(model.id())
                })
                .cloned(),
            );
          } else {
            available.extend(models.iter().cloned());
          }
        },
      )
      .await
  }

  /// # Errors
  pub async fn get_auth(
    &self,
    provider_id: &str,
    overrides: AuthResolutionOverrides,
  ) -> Result<Option<AuthResult>, Thrown> {
    let signal = operation_signal(overrides.signal.clone());
    let Some(provider) = self.get_provider(provider_id) else {
      return Ok(None);
    };
    resolve_provider_auth(
      &provider.id,
      &provider.auth,
      &self.credentials,
      &self.inner.auth_context,
      AuthResolutionOverrides {
        signal: Some(signal),
        ..overrides
      },
    )
    .await
  }

  /// # Errors
  pub async fn get_auth_for_model<M: CatalogModel>(
    &self,
    model: &M,
    overrides: AuthResolutionOverrides,
  ) -> Result<Option<AuthResult>, Thrown> {
    let mut result = self.get_auth(model.provider_id(), overrides).await?;
    if let (Some(auth), Some(model_headers)) = (&mut result, model.model_headers()) {
      auth.auth.headers = merge_headers(
        auth.auth.headers.as_ref(),
        Some(&model_headers_as_provider_headers(model_headers)),
      );
    }
    Ok(result)
  }

  /// # Errors
  pub async fn login(
    &self,
    provider_id: &str,
    auth_type: AuthType,
    interaction: Arc<dyn AuthInteraction>,
    options: Option<LoginOptions>,
  ) -> Result<Credential, Thrown> {
    let signal = operation_signal(interaction.signal());
    signal.throw_if_aborted()?;
    let Some(provider) = self.get_provider(provider_id) else {
      return Err(::core::convert::Into::into({
        models_error(
          ModelsErrorCode::Provider,
          format!("Unknown provider: {provider_id}"),
        )
      }));
    };
    let unsupported = move |name: &str| {
      models_error(
        ModelsErrorCode::Auth,
        format!("{name} does not support {} login", auth_type.as_str()),
      )
    };
    let interaction = ProviderAuthInteraction::new(interaction, signal.clone());
    let credential = if auth_type == AuthType::OAuth {
      let Some(oauth) = &provider.auth.oauth else {
        return Err(unsupported(&provider.name));
      };
      let oauth = Arc::clone(oauth);
      race_with_abort_signal(
        async move {
          oauth
            .login(interaction, options)
            .await
            .map(Credential::OAuth)
        },
        &signal,
      )
      .await?
    } else if let Some(api_key) = &provider.auth.api_key {
      let api_key = Arc::clone(api_key);
      race_with_abort_signal(
        async move {
          let Some(login) = api_key.login(interaction) else {
            return Err(::core::convert::Into::into(unsupported(&provider.name)));
          };
          login.await.map(Credential::ApiKey)
        },
        &signal,
      )
      .await?
    } else {
      return Err(unsupported(&provider.name));
    };

    let (started_tx, started_rx) = tokio::sync::oneshot::channel::<()>();
    let credentials = Arc::clone(&self.credentials);
    let stored = credential.clone();
    let mutation_provider_id = provider_id.to_owned();
    let mutation_signal = signal.clone();
    let mut mutation = tokio::spawn(async move {
      credentials
        .modify(
          &mutation_provider_id,
          Box::new(move |_current| {
            Box::pin(async move {
              let _ = started_tx.send(());
              Ok(Some(stored))
            })
          }),
          AuthOperationOptions::with_signal(mutation_signal),
        )
        .await
    });

    let wrap = |error: Thrown| -> Thrown {
      signal.reason().unwrap_or_else(|| {
        models_error_with_cause(
          ModelsErrorCode::Auth,
          format!("Credential store modify failed for {provider_id}"),
          error,
        )
      })
    };
    let result = tokio::select! {
        biased;
        _ = started_rx => mutation.await,
        result = &mut mutation => result,
        reason = signal.cancelled() => return Err(reason),
    };
    result.map_or_else(
      |error| std::panic::resume_unwind(error.into_panic()),
      |result| result.map(|_| credential).map_err(wrap),
    )
  }

  /// # Errors
  pub async fn logout(
    &self,
    provider_id: &str,
    options: AuthOperationOptions,
  ) -> Result<(), Thrown> {
    let signal = operation_signal(options.signal);
    signal.throw_if_aborted()?;
    self
      .credentials
      .delete(
        provider_id,
        AuthOperationOptions::with_signal(signal.clone()),
      )
      .await
      .map_err(|error| {
        signal.reason().unwrap_or_else(|| {
          models_error_with_cause(
            ModelsErrorCode::Auth,
            format!("Credential store delete failed for {provider_id}"),
            error,
          )
        })
      })
  }
}
