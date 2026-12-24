use std::sync::Arc;

use eukhe_types::pi_ai::{IndexMap, ProviderHeaders};
use futures::future::BoxFuture;

use super::stencil_models::STENCIL_MODELS;
use super::{builtin_baseline, chat_models};
use crate::api::builtin::{anthropic_messages_api, openai_completions_api, openai_responses_api};
use crate::auth::{
  ApiKeyAuth, ApiKeyCredential, ApiKeyResolveInput, AuthResult, ModelAuth, ProviderAuth,
  ProviderAuthInteraction,
};
use crate::models::{build_provider, CreateProviderOptions, Provider, ProviderApi};
use crate::utils::diagnostics::Thrown;

/// The API key variables read in order when no stored credential exists.
const API_KEY_ENV_VARS: [&str; 2] = ["OMP_API_KEY", "STENCIL_API_KEY"];

struct StencilApiKeyAuth;

fn bearer_headers(key: &str) -> ProviderHeaders {
  [("Authorization".to_owned(), Some(format!("Bearer {key}")))]
    .into_iter()
    .collect()
}

/// The auth result with its key also sent as `Authorization: Bearer`, the
/// header the Stencil Cloud gateway accepts on every wire API.
fn with_bearer(mut result: AuthResult) -> AuthResult {
  if let Some(headers) = result.auth.api_key.as_deref().map(bearer_headers) {
    result.auth.headers = Some(headers);
  }
  result
}

impl ApiKeyAuth for StencilApiKeyAuth {
  #[allow(clippy::unnecessary_literal_bound)]
  fn name(&self) -> &str {
    "Stencil API key"
  }

  fn login(
    &self,
    interaction: ProviderAuthInteraction,
  ) -> Option<BoxFuture<'_, Result<ApiKeyCredential, Thrown>>> {
    Some(Box::pin(async move {
      interaction
        .prompt_api_key("Enter Stencil API key".to_owned())
        .await
    }))
  }

  fn resolve(
    &self,
    input: ApiKeyResolveInput,
  ) -> BoxFuture<'_, Result<Option<AuthResult>, Thrown>> {
    Box::pin(async move {
      let ApiKeyResolveInput {
        ctx,
        credential,
        signal,
      } = input;
      signal.throw_if_aborted()?;
      if let Some(result) = credential.as_ref().and_then(ApiKeyCredential::stored_auth) {
        return Ok(Some(with_bearer(result)));
      }
      for env_var in API_KEY_ENV_VARS {
        let value = ctx.env(env_var).await;
        signal.throw_if_aborted()?;
        if let Some(value) = value.filter(|value| !value.is_empty()) {
          return Ok(Some(with_bearer(AuthResult {
            auth: ModelAuth {
              api_key: Some(value),
              ..ModelAuth::default()
            },
            env: None,
            source: Some(env_var.to_owned()),
          })));
        }
      }
      Ok(None)
    })
  }
}

#[must_use]
pub fn stencil_provider() -> Provider {
  build_provider(CreateProviderOptions {
    id: "stencil".to_owned(),
    name: Some("Stencil".to_owned()),
    base_url: Some("https://cloud.stencil.so/v1".to_owned()),
    auth: ProviderAuth {
      api_key: Some(Arc::new(StencilApiKeyAuth)),
      oauth: None,
    },
    models: builtin_baseline("stencil", || chat_models(&STENCIL_MODELS)),
    api: Some(ProviderApi::ByApi(IndexMap::from([
      ("anthropic-messages".to_owned(), anthropic_messages_api()),
      ("openai-completions".to_owned(), openai_completions_api()),
      ("openai-responses".to_owned(), openai_responses_api()),
    ]))),
    ..CreateProviderOptions::default()
  })
}
