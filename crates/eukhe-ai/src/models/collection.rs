//! The [`Models`] collection: provider registry, model listing, and auth.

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
    AuthOperationOptions, AuthResolutionOverrides, AuthResult, AuthType, Credential,
    CredentialStore, InMemoryCredentialStore, LoginOptions, OAuthCredential,
    ProviderAuthInteraction,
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

/// Options of [`create_models`]: TS `CreateModelsOptions`.
#[derive(Clone, Default)]
pub struct CreateModelsOptions {
    pub credentials: Option<Arc<dyn CredentialStore>>,
    pub models_store: Option<Arc<dyn ModelsStore>>,
    pub auth_context: Option<Arc<dyn AuthContext>>,
}

/// Per-provider refresh bookkeeping.
#[derive(Default)]
pub(super) struct RefreshState {
    pub(super) generations: HashMap<String, u64>,
    pub(super) controllers: IndexMap<String, AbortController>,
}

/// Wraps a provider row as a collection registers it
/// ([`Models::layer_new_providers`]).
pub type ProviderLayer = Arc<dyn Fn(Provider) -> Provider + Send + Sync>;

pub(super) struct ModelsInner {
    pub(super) providers: Mutex<IndexMap<String, Arc<Provider>>>,
    pub(super) credentials: Arc<dyn CredentialStore>,
    pub(super) models_store: Arc<dyn ModelsStore>,
    pub(super) auth_context: Arc<dyn AuthContext>,
    pub(super) refresh: Mutex<RefreshState>,
    /// Per-provider publication serialization: the TS publication chains.
    pub(super) publication_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// The layer every newly registered provider id goes through.
    pub(super) new_provider_layer: Mutex<Option<ProviderLayer>>,
}

/// Runtime collection of providers plus auth application and request
/// convenience. Providers own request behavior; `Models` resolves auth and
/// delegates each request to the provider that owns the model. TS `Models`
/// and `MutableModels` in one handle; clones share the collection.
///
/// Read accessors come in three flavors: the unqualified ones (`get_models`,
/// `get_model`, `get_available`) return chat models, the `*_of_type`
/// accessors return one model type, and `get_all_models` /
/// `get_all_available` return every type.
#[derive(Clone)]
pub struct Models {
    pub(super) inner: Arc<ModelsInner>,
}

/// Creates an empty collection.
#[must_use]
pub fn create_models(options: CreateModelsOptions) -> Models {
    Models {
        inner: Arc::new(ModelsInner {
            providers: Mutex::new(IndexMap::new()),
            credentials: options
                .credentials
                .unwrap_or_else(|| Arc::new(InMemoryCredentialStore::new())),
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

/// One provider with its stored credential and configured auth.
struct AuthenticatedProvider {
    provider: Arc<Provider>,
    credential: Option<Credential>,
}

impl Models {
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

    /// Upsert/replace by `provider.id`. Provider ids are unique. A provider
    /// under an id the collection does not hold yet first goes through the
    /// layer of [`Models::layer_new_providers`]; replacing a held id (a
    /// wrapper re-wrapping its own rows) does not.
    pub fn set_provider(&self, provider: Provider) {
        self.supersede_provider_refresh(&provider.id);
        let layer = lock(&self.inner.new_provider_layer).clone();
        let mut providers = self.providers_lock();
        let provider = match layer {
            Some(layer) if !providers.contains_key(&provider.id) => layer(provider),
            Some(_) | None => provider,
        };
        providers.insert(provider.id.clone(), Arc::new(provider));
    }

    /// Wrap every provider registered from now on under a new id with
    /// `layer` (the rows already held are the caller's to wrap): a
    /// collection whose rows all pass a gate keeps that true for providers
    /// that join it later. A second layer replaces the first.
    pub fn layer_new_providers(&self, layer: ProviderLayer) {
        *lock(&self.inner.new_provider_layer) = Some(layer);
    }

    pub fn delete_provider(&self, id: &str) {
        self.supersede_provider_refresh(id);
        self.providers_lock().shift_remove(id);
    }

    pub fn clear_providers(&self) {
        let mut ids: Vec<String> = self.providers_lock().keys().cloned().collect();
        for id in self.refresh_lock().controllers.keys() {
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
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

    /// Sync read of last-known chat models from one provider or all
    /// providers. Best-effort: a provider whose `get_models` fails yields no
    /// models.
    #[must_use]
    pub fn get_models(&self, provider: Option<&str>) -> Vec<Model> {
        self.provider_models(provider)
            .iter()
            .flat_map(|models| chat_models(models).cloned())
            .collect()
    }

    /// The providers a call covers: the named one, or all of them.
    fn selected_providers(&self, provider: Option<&str>) -> Vec<Arc<Provider>> {
        match provider {
            Some(provider) => self.get_provider(provider).into_iter().collect(),
            None => self.get_providers(),
        }
    }

    /// The model lists of one provider or all providers (best-effort).
    fn provider_models(&self, provider: Option<&str>) -> Vec<Arc<[AnyModel]>> {
        self.selected_providers(provider)
            .iter()
            .filter_map(|entry| (entry.get_models)().ok())
            .collect()
    }

    /// Sync read of last-known models of every type from one provider or all
    /// providers. Best-effort like [`Models::get_models`].
    #[must_use]
    pub fn get_all_models(&self, provider: Option<&str>) -> Vec<AnyModel> {
        self.provider_models(provider)
            .iter()
            .flat_map(|models| models.iter().cloned())
            .collect()
    }

    /// Sync read of last-known models of one type.
    #[must_use]
    pub fn get_models_of_type(
        &self,
        model_type: ModelType,
        provider: Option<&str>,
    ) -> Vec<AnyModel> {
        self.provider_models(provider)
            .iter()
            .flat_map(|models| models.iter())
            .filter(|model| is_model_type(model, model_type))
            .cloned()
            .collect()
    }

    /// Sync runtime chat model lookup against last-known lists.
    #[must_use]
    pub fn get_model(&self, provider: &str, id: &str) -> Option<Model> {
        let models = (self.get_provider(provider)?.get_models)().ok()?;
        let mut chat = chat_models(&models);
        chat.find(|model| model.id.as_ref() == id).cloned()
    }

    /// Sync runtime lookup of a model of one type against last-known lists.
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
        self.inner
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
                // A refresh that has started survives cancellation or a
                // superseding model refresh, so a rotated refresh token is always
                // persisted. A newer refresh then sees the fresh credential.
                return refresh_stored_oauth_credential(
                    self.inner.credentials.as_ref(),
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
            &self.inner.credentials,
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

    /// Check whether a provider has complete auth configuration without
    /// refreshing OAuth. `None` for unknown or unconfigured providers.
    ///
    /// # Errors
    ///
    /// `ModelsError` "auth" on credential-store or check failure; the abort
    /// reason when the signal aborts.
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
                this.check_provider_auth(&provider, credential.as_ref(), &check_signal)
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
        let this = self.clone();
        let provider_id = provider_id.map(str::to_owned);
        let available_signal = signal.clone();
        race_with_abort_signal(
            async move {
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

    /// Chat models whose providers have complete auth configuration, after
    /// each provider's credential-specific filter.
    ///
    /// # Errors
    ///
    /// Auth-check failures, a provider's `get_models` failure, or the abort
    /// reason when the signal aborts.
    pub async fn get_available(
        &self,
        provider_id: Option<&str>,
        options: AuthOperationOptions,
    ) -> Result<Vec<Model>, Thrown> {
        self.available_models(
            provider_id,
            options,
            |available, provider, credential, models| {
                let chat = chat_models(models).cloned();
                match &provider.filter_models {
                    Some(filter) => available.extend(filter(chat.collect(), credential)),
                    None => available.extend(chat),
                }
            },
        )
        .await
    }

    /// Models of one type whose providers have complete auth configuration.
    ///
    /// # Errors
    ///
    /// Like [`Models::get_all_available`].
    pub async fn get_available_of_type(
        &self,
        model_type: ModelType,
        provider_id: Option<&str>,
        options: AuthOperationOptions,
    ) -> Result<Vec<AnyModel>, Thrown> {
        Ok(self
            .get_all_available(provider_id, options)
            .await?
            .into_iter()
            .filter(|model| is_model_type(model, model_type))
            .collect())
    }

    /// Models of every type whose providers have complete auth
    /// configuration.
    ///
    /// # Errors
    ///
    /// Auth-check failures, a provider's model-listing failure, or the abort
    /// reason when the signal aborts.
    pub async fn get_all_available(
        &self,
        provider_id: Option<&str>,
        options: AuthOperationOptions,
    ) -> Result<Vec<AnyModel>, Thrown> {
        self.available_models(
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
                                !is_model_type(model, ModelType::Chat)
                                    || available_chat_ids.contains(model.id())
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

    /// Resolve provider-scoped auth by provider id, with a source label for
    /// status UI. `None` when the provider is unknown or unconfigured.
    ///
    /// # Errors
    ///
    /// `ModelsError` "oauth" when a token refresh fails (the stored credential
    /// is preserved for retry), "auth" when api-key resolution or the
    /// credential store fails; the abort reason when the signal aborts.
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
            &self.inner.credentials,
            &self.inner.auth_context,
            AuthResolutionOverrides {
                signal: Some(signal),
                ..overrides
            },
        )
        .await
    }

    /// Provider auth for `model`'s provider plus the model's static headers
    /// (model headers override auth headers case-insensitively).
    ///
    /// # Errors
    ///
    /// Like [`Models::get_auth`].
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

    /// Run a provider-owned login flow and persist its returned credential.
    ///
    /// # Errors
    ///
    /// `ModelsError` "provider" for an unknown provider, "auth" when the
    /// provider has no login for `auth_type` or the credential store fails;
    /// the login flow's failure; the abort reason when the signal aborts
    /// before the credential write starts.
    pub async fn login(
        &self,
        provider_id: &str,
        auth_type: AuthType,
        interaction: Arc<dyn AuthInteraction>,
        options: Option<LoginOptions>,
    ) -> Result<Credential, Thrown> {
        let signal = operation_signal(interaction.signal());
        signal.throw_if_aborted()?;
        let provider = self.get_provider(provider_id).ok_or_else(|| {
            models_error(
                ModelsErrorCode::Provider,
                format!("Unknown provider: {provider_id}"),
            )
        })?;
        let unsupported = move |name: &str| {
            models_error(
                ModelsErrorCode::Auth,
                format!("{name} does not support {} login", auth_type.as_str()),
            )
        };
        let interaction = ProviderAuthInteraction::new(interaction, signal.clone());
        let credential = match (auth_type, &provider.auth.oauth, &provider.auth.api_key) {
            (AuthType::OAuth, Some(oauth), _) => {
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
            }
            (AuthType::ApiKey, _, Some(api_key)) => {
                let api_key = Arc::clone(api_key);
                race_with_abort_signal(
                    async move {
                        let login = api_key
                            .login(interaction)
                            .ok_or_else(|| unsupported(&provider.name))?;
                        login.await.map(Credential::ApiKey)
                    },
                    &signal,
                )
                .await?
            }
            (AuthType::OAuth, None, _) | (AuthType::ApiKey, _, None) => {
                return Err(unsupported(&provider.name));
            }
        };

        let (started_tx, started_rx) = tokio::sync::oneshot::channel::<()>();
        let credentials = Arc::clone(&self.inner.credentials);
        let stored = credential.clone();
        let mutation_provider_id = provider_id.to_owned();
        let mutation_signal = signal.clone();
        let mut mutation = tokio::spawn(async move {
            credentials
                .modify(
                    &mutation_provider_id,
                    Box::new(move |_current| {
                        Box::pin(async move {
                            // Receiver gone means the login stopped waiting.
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
        // Only a queued write can lose to cancellation. Once started (or the
        // callback dropped), the store task owns the result.
        let result = tokio::select! {
            biased;
            _ = started_rx => mutation.await,
            result = &mut mutation => result,
            reason = signal.cancelled() => return Err(reason),
        };
        match result {
            Ok(result) => result.map(|_| credential).map_err(wrap),
            Err(error) => std::panic::resume_unwind(error.into_panic()),
        }
    }

    /// Remove the stored credential for a provider.
    ///
    /// # Errors
    ///
    /// `ModelsError` "auth" when the store fails; the abort reason when the
    /// signal aborts.
    pub async fn logout(
        &self,
        provider_id: &str,
        options: AuthOperationOptions,
    ) -> Result<(), Thrown> {
        let signal = operation_signal(options.signal);
        signal.throw_if_aborted()?;
        self.inner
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
