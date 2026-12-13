//! eukhe `models.json` composed over the built-in pi-ai providers: the TS
//! `composeModelProvider` shape over `crate::models::custom` — the parse,
//! the model composition, and the configured auth the registry runs too.

use std::path::Path;
use std::sync::Arc;

use eukhe_ai::api::builtin::load_stream_api;
use eukhe_ai::api::lazy::lazy_stream;
use eukhe_ai::api::{ProviderStreams, StreamFn, StreamSimpleFn};
use eukhe_ai::auth::{
    ApiKeyAuth, ApiKeyCredential, ApiKeyResolveInput, AuthResult, LoginOptions, ModelAuth,
    OAuthAuth, OAuthCredential, ProviderAuth, ProviderAuthInteraction,
};
use eukhe_ai::models::{chat_models, GetModelsFn, Provider};
use eukhe_ai::utils::diagnostics::Thrown;
use eukhe_chord::context::AbortSignal;
use eukhe_types::pi_ai::{AnyModel, Model, ProviderHeaders};
use futures::future::BoxFuture;

use super::stores::{blocking, thrown};
use super::ProviderStream;
use crate::models::custom::{
    ModelBuildError, ModelsConfig, ModelsJsonError, ModelsJsonLoad, ProviderConfig, ProviderError,
    RequestDedupConfig,
};

/// The built-in providers with `models_json` composed over them, plus the
/// custom providers it defines, and the models.json diagnostics. A missing
/// file leaves the built-ins as is. A provider entry that does not load
/// or compose is dropped (a built-in provider stays as it is), and a
/// diagnostic names it. Every provider's models then follow eukhe's
/// thinking capability rule ([`with_map_addressed_reasoning`]).
pub(super) fn compose_providers(
    builtins: Vec<Provider>,
    models_json: &Path,
) -> (Vec<Provider>, Vec<String>) {
    let (providers, diagnostics) = compose_layers(builtins, models_json);
    (
        providers
            .into_iter()
            .map(with_map_addressed_reasoning)
            .collect(),
        diagnostics,
    )
}

/// eukhe's thinking capability rule (#2858, `eukhe_ai::models::registry_thinking_levels`):
/// a model whose thinking-level map addresses a level (maps it to a wire
/// value) can think even when its coarse `reasoning` flag is false (the
/// catalog ships `gpt-5.3-chat-latest` as `reasoning: false` with an
/// addressable `xhigh`). pi-ai reads only the flag, so the provider's models
/// carry the flag set: the supported levels, the clamp, and the request
/// reasoning controls then follow the map.
fn with_map_addressed_reasoning(mut provider: Provider) -> Provider {
    fn needs_flag(model: &Model) -> bool {
        !model.reasoning
            && model
                .thinking_level_map
                .as_ref()
                .is_some_and(|map| map.values().any(Option::is_some))
    }
    let get_models = Arc::clone(&provider.get_models);
    provider.get_models = Arc::new(move || {
        get_models().map(|mut models| {
            // Share the list untouched unless some chat model needs the flag.
            if chat_models(&models).any(needs_flag) {
                for entry in Arc::make_mut(&mut models) {
                    if let AnyModel::Chat(model) = entry {
                        model.reasoning |= needs_flag(model);
                    }
                }
            }
            models
        })
    });
    provider
}

/// [`compose_providers`] before the capability rule. The diagnostics leave
/// rendered: they are the session's user-facing text.
fn compose_layers(builtins: Vec<Provider>, models_json: &Path) -> (Vec<Provider>, Vec<String>) {
    let has_models = |provider: &Provider| (provider.get_models)().is_ok_and(|m| !m.is_empty());
    let ModelsJsonLoad {
        config,
        mut diagnostics,
    } = ModelsConfig::load(models_json, &|id| {
        builtins
            .iter()
            .any(|provider| provider.id == id && has_models(provider))
    });
    let mut configs = config.providers;
    let mut providers = Vec::with_capacity(builtins.len() + configs.len());
    let mut compose = |id: &str, base, config| match compose_provider(id, base, config) {
        Ok(provider) => Some(provider),
        Err(source) => {
            diagnostics.push(ModelsJsonError::Provider {
                id: id.to_owned(),
                source,
            });
            None
        }
    };
    for base in builtins {
        let layered = configs
            .remove(&base.id)
            .and_then(|config| compose(&base.id, Some(base.clone()), config));
        providers.push(layered.unwrap_or(base));
    }
    // Overrides for a provider that does not exist change nothing.
    for (id, provider_config) in configs {
        if provider_config
            .models
            .as_ref()
            .is_some_and(|m| !m.is_empty())
        {
            providers.extend(compose(&id, None, provider_config));
        }
    }
    let diagnostics = diagnostics.iter().map(ToString::to_string).collect();
    (providers, diagnostics)
}

/// A built-in chat model under the provider's `models.json` rewrites.
fn rewrite(config: &ProviderConfig, model: &Model) -> Result<Model, ModelBuildError> {
    if config.rewrites(&model.id) {
        config.rewrite_built_in(model)
    } else {
        Ok(model.clone())
    }
}

/// The live base catalog, empty for a provider defined only in models.json.
fn base_catalog(base: Option<&Provider>) -> Result<Arc<[AnyModel]>, Thrown> {
    match base {
        Some(provider) => (provider.get_models)(),
        None => Ok(Arc::default()),
    }
}

/// The models of a composed provider: the built-in chat models rewritten,
/// then the custom models upserted by id, then the built-in non-chat models.
/// Recomputed per call so a dynamic base stays live.
fn composed_models(
    base: Option<Arc<Provider>>,
    config: Arc<ProviderConfig>,
    custom: Arc<[Model]>,
) -> GetModelsFn {
    Arc::new(move || {
        let base_models = base_catalog(base.as_deref())?;
        let mut chat = chat_models(&base_models)
            .map(|model| rewrite(&config, model).map_err(|error| thrown(error.to_string())))
            .collect::<Result<Vec<_>, _>>()?;
        for model in custom.iter() {
            match chat.iter().position(|entry| entry.id == model.id) {
                Some(index) => chat[index] = model.clone(),
                None => chat.push(model.clone()),
            }
        }
        let others = base_models
            .iter()
            .filter(|model| !matches!(model, AnyModel::Chat(_)))
            .cloned();
        Ok(chat.into_iter().map(AnyModel::Chat).chain(others).collect())
    })
}

/// One provider with its `models.json` layer.
fn compose_provider(
    id: &str,
    base: Option<Provider>,
    config: ProviderConfig,
) -> Result<Provider, ProviderError> {
    let base = base.map(Arc::new);
    let config = Arc::new(config);
    let base_models = base_catalog(base.as_deref()).map_err(ProviderError::BaseModels)?;
    let defaults = chat_models(&base_models)
        .next()
        .map(|model| (model.api.as_str(), model.base_url.as_str()));
    let custom: Arc<[Model]> = Arc::from(config.custom_models(id, defaults)?);
    // Fail at load, not per request, on overrides that break a model.
    for model in chat_models(&base_models) {
        rewrite(&config, model)?;
    }

    let get_models = composed_models(base.clone(), Arc::clone(&config), custom);
    let api_key: Arc<dyn ApiKeyAuth> = Arc::new(ConfiguredApiKeyAuth {
        provider_id: id.to_owned(),
        inherited: base.as_ref().and_then(|base| base.auth.api_key.clone()),
        config: Arc::clone(&config),
    });
    let adds_headers = config.headers.as_ref().is_some_and(|h| !h.is_empty())
        || config.auth_header.unwrap_or(false);
    let oauth =
        base.as_ref()
            .and_then(|base| base.auth.oauth.clone())
            .map(|oauth| -> Arc<dyn OAuthAuth> {
                if !adds_headers {
                    return oauth;
                }
                Arc::new(ConfiguredOAuth {
                    provider_id: id.to_owned(),
                    inner: oauth,
                    config: Arc::clone(&config),
                })
            });

    let (stream, stream_simple) = layered_streams(base.clone());
    Ok(Provider {
        id: id.to_owned(),
        name: config
            .name
            .clone()
            .or_else(|| base.as_ref().map(|base| base.name.clone()))
            .unwrap_or_else(|| id.to_owned()),
        base_url: config
            .base_url
            .clone()
            .or_else(|| base.as_ref().and_then(|base| base.base_url.clone())),
        headers: base.as_ref().and_then(|base| base.headers.clone()),
        dedups_requests: config.request_dedup == Some(RequestDedupConfig::Lasting)
            || base.as_ref().is_some_and(|base| base.dedups_requests),
        auth: ProviderAuth {
            api_key: Some(api_key),
            oauth,
        },
        get_models,
        refresh_models: base.as_ref().and_then(|base| base.refresh_models.clone()),
        filter_models: base.as_ref().and_then(|base| base.filter_models.clone()),
        filter_all_models: base
            .as_ref()
            .and_then(|base| base.filter_all_models.clone()),
        stream,
        stream_simple,
        fetch_deferred: base.as_ref().and_then(|base| base.fetch_deferred.clone()),
        cancel_deferred: base.as_ref().and_then(|base| base.cancel_deferred.clone()),
        generate_images: base.as_ref().and_then(|base| base.generate_images.clone()),
        classify: base.as_ref().and_then(|base| base.classify.clone()),
    })
}

/// The streams of a provider layered over `base`: a model whose api the
/// base implements streams through the base, any other through its api's
/// built-in implementation.
pub(super) fn layered_streams(base: Option<Arc<Provider>>) -> (StreamFn, StreamSimpleFn) {
    (
        layered_stream(base.clone(), |provider| &provider.stream, |api| &api.stream),
        layered_stream(
            base,
            |provider| &provider.stream_simple,
            |api| &api.stream_simple,
        ),
    )
}

fn layered_stream<Options: Send + 'static>(
    base: Option<Arc<Provider>>,
    provider_stream: fn(&Provider) -> &ProviderStream<Options>,
    api_stream: fn(&ProviderStreams) -> &ProviderStream<Options>,
) -> ProviderStream<Options> {
    Arc::new(move |model, context, options| {
        if let Some(base) = base.as_ref().filter(|base| base_serves(base, model)) {
            return provider_stream(base)(model, context, options);
        }
        let api_model = model.clone();
        let context = context.clone();
        lazy_stream(model, async move {
            let api = load_stream_api(api_model.api.as_str())?;
            Ok(api_stream(&api)(&api_model, &context, options))
        })
    })
}

/// Whether the built-in provider implements `model`'s api (TS
/// `supportsBaseApi`).
fn base_serves(base: &Provider, model: &Model) -> bool {
    (base.get_models)().is_ok_and(|models| chat_models(&models).any(|entry| entry.api == model.api))
}

/// Merges the provider's configured headers (and the `authHeader` bearer)
/// into resolved request auth.
fn with_configured_headers(
    provider_id: &str,
    mut auth: ModelAuth,
    config: &ProviderConfig,
) -> Result<ModelAuth, Thrown> {
    let bearer = config
        .bearer_header(provider_id, auth.api_key.as_deref())
        .map_err(|error| thrown(error.to_string()))?;
    let configured = config
        .headers
        .iter()
        .flatten()
        .map(|(k, v)| (k.clone(), v.clone()));
    for (name, value) in configured.chain(bearer) {
        auth.headers
            .get_or_insert_with(ProviderHeaders::new)
            .insert(name, Some(value));
    }
    Ok(auth)
}

/// Api-key auth of a provider with a `models.json` layer, in eukhe's order:
/// the stored credential and the provider's environment key (the built-in
/// auth), then the configured `apiKey`. Configured headers alone make the
/// provider usable (eukhe `has_configured_auth`); `authHeader` needs a key.
struct ConfiguredApiKeyAuth {
    provider_id: String,
    inherited: Option<Arc<dyn ApiKeyAuth>>,
    config: Arc<ProviderConfig>,
}

impl ApiKeyAuth for ConfiguredApiKeyAuth {
    // The trait returns a borrowed name; the fallback is a literal.
    #[allow(clippy::unnecessary_literal_bound)]
    fn name(&self) -> &str {
        match &self.inherited {
            Some(inherited) => inherited.name(),
            None => "API key",
        }
    }

    fn login(
        &self,
        interaction: ProviderAuthInteraction,
    ) -> Option<BoxFuture<'_, Result<ApiKeyCredential, Thrown>>> {
        self.inherited.as_ref()?.login(interaction)
    }

    fn resolve(
        &self,
        input: ApiKeyResolveInput,
    ) -> BoxFuture<'_, Result<Option<AuthResult>, Thrown>> {
        Box::pin(async move {
            let stored = input.credential.clone();
            let mut result = match &self.inherited {
                Some(inherited) => inherited.resolve(input).await?,
                None => stored.and_then(|credential| {
                    let key = credential.key?;
                    Some(AuthResult {
                        auth: ModelAuth {
                            api_key: Some(key),
                            ..ModelAuth::default()
                        },
                        env: credential.env,
                        source: Some("stored credential".to_owned()),
                    })
                }),
            };
            if result.is_none() && self.config.api_key.is_some() {
                let config = Arc::clone(&self.config);
                let key = blocking(move || Ok(config.configured_api_key())).await?;
                result = key.map(|key| AuthResult {
                    auth: ModelAuth {
                        api_key: Some(key),
                        ..ModelAuth::default()
                    },
                    env: None,
                    source: Some("configured API key".to_owned()),
                });
            }
            if result.is_none() && self.config.authenticates_with_headers() {
                result = Some(AuthResult {
                    source: Some("configured headers".to_owned()),
                    ..AuthResult::default()
                });
            }
            let Some(mut result) = result else {
                return Ok(None);
            };
            result.auth = with_configured_headers(&self.provider_id, result.auth, &self.config)?;
            Ok(Some(result))
        })
    }
}

/// OAuth of a built-in provider whose `models.json` entry adds request
/// headers or `authHeader`.
struct ConfiguredOAuth {
    provider_id: String,
    inner: Arc<dyn OAuthAuth>,
    config: Arc<ProviderConfig>,
}

impl OAuthAuth for ConfiguredOAuth {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn is_subscription(&self) -> Option<bool> {
        self.inner.is_subscription()
    }

    fn login_label(&self) -> Option<&str> {
        self.inner.login_label()
    }

    fn login(
        &self,
        interaction: ProviderAuthInteraction,
        options: Option<LoginOptions>,
    ) -> BoxFuture<'_, Result<OAuthCredential, Thrown>> {
        self.inner.login(interaction, options)
    }

    fn refresh(
        &self,
        credential: OAuthCredential,
        signal: AbortSignal,
    ) -> BoxFuture<'_, Result<OAuthCredential, Thrown>> {
        self.inner.refresh(credential, signal)
    }

    fn to_auth<'a>(
        &'a self,
        credential: &'a OAuthCredential,
    ) -> BoxFuture<'a, Result<ModelAuth, Thrown>> {
        Box::pin(async move {
            let auth = self.inner.to_auth(credential).await?;
            with_configured_headers(&self.provider_id, auth, &self.config)
        })
    }
}
