use std::collections::HashSet;

use eukhe_types::pi_ai::{
  AnyModel, AssistantImages, Context, ImagesContext, ImagesStopReason, Model, ModelType,
  TextContent, UserContentBlock,
};

use super::collection::Models;
use super::requests::{ModelsRequestOptions, RequestOptions};
use crate::api::classifier_shared::error;
use crate::capabilities::{
  anthropic, capabilities_of, chatgpt, deepseek, google, llama_cpp, openai, openrouter, xai,
  AccountUsage, Capabilities, Capability, CapabilityError, CapabilityOptions, Compaction, Dialect,
  EmbedRequest, Embeddings, GeneratedImages, ImageRequest, ListedModel, Support, TokenCount,
  Tokens, Unsupported, WebSearchRequest, WebSearchResult,
};
use crate::types::{ImagesOptions, ProviderRequestOptions};
use crate::utils::transcript::normalize_context;

pub type ModelsCapabilityOptions = ModelsRequestOptions<CapabilityOptions>;

impl RequestOptions<Model> for CapabilityOptions {
  fn request(&self) -> &ProviderRequestOptions<Model> {
    &self.request
  }
  fn request_mut(&mut self) -> &mut ProviderRequestOptions<Model> {
    &mut self.request
  }
}

fn unsupported(capability: Capability, model: &Model) -> CapabilityError {
  CapabilityError::Unsupported(Unsupported {
    capability,
    provider: model.provider.as_str().to_owned(),
  })
}

fn served_dialect(model: &Model, capability: Capability) -> Result<Dialect, CapabilityError> {
  let Support::Native { dialect, .. } = capabilities_of(model).support(capability) else {
    return Err(unsupported(capability, model));
  };
  Ok(dialect)
}

impl Models {
  #[must_use]
  pub fn capabilities(&self, model: &Model) -> Capabilities {
    capabilities_of(model)
  }

  #[must_use]
  pub fn provider_capabilities(&self, provider: &str) -> Vec<Capabilities> {
    let mut seen: HashSet<(String, String)> = HashSet::new();
    self
      .get_models(Some(provider))
      .into_iter()
      .filter(|model| seen.insert((model.api.as_str().to_owned(), model.base_url.clone())))
      .map(|model| capabilities_of(&model))
      .collect()
  }

  async fn capability_request(
    &self,
    model: &Model,
    capability: Capability,
    options: ModelsCapabilityOptions,
  ) -> Result<(Dialect, Model, ProviderRequestOptions), CapabilityError> {
    let dialect = served_dialect(model, capability)?;
    let (request_model, request_options) = self.apply_auth(model, options).await?;
    Ok((dialect, request_model, request_options.request))
  }

  /// # Errors
  #[tracing::instrument(skip_all, fields(provider = %model.provider, model = %model.id))]
  pub async fn count_tokens(
    &self,
    model: &Model,
    context: Context,
    options: ModelsCapabilityOptions,
  ) -> Result<TokenCount, CapabilityError> {
    let capability = Capability::CountTokens;
    let (dialect, model, options) = self.capability_request(model, capability, options).await?;
    let context = normalize_context(context);
    match dialect {
      Dialect::Anthropic => anthropic::count_tokens(&model, &context, &options).await,
      Dialect::OpenAi => openai::count_tokens(&model, &context, &options).await,
      Dialect::Google => google::count_tokens(&model, &context, &options).await,
      Dialect::LlamaCpp => llama_cpp::count_tokens(&model, &context, &options).await,
      Dialect::Xai | Dialect::OpenRouter | Dialect::DeepSeek | Dialect::ChatGpt => {
        return Err(unsupported(capability, &model));
      }
    }
    .map_err(CapabilityError::from)
  }

  /// # Errors
  #[tracing::instrument(skip_all, fields(provider = %model.provider))]
  pub async fn list_models(
    &self,
    model: &Model,
    options: ModelsCapabilityOptions,
  ) -> Result<Vec<ListedModel>, CapabilityError> {
    let capability = Capability::ListModels;
    let (dialect, model, options) = self.capability_request(model, capability, options).await?;
    match dialect {
      Dialect::Anthropic => anthropic::list_models(&model, &options).await,
      Dialect::OpenAi => openai::list_models(&model, &options).await,
      Dialect::Google => google::list_models(&model, &options).await,
      Dialect::ChatGpt => chatgpt::list_models(&model, &options).await,
      Dialect::LlamaCpp | Dialect::Xai | Dialect::OpenRouter | Dialect::DeepSeek => {
        return Err(unsupported(capability, &model));
      }
    }
    .map_err(CapabilityError::from)
  }

  /// # Errors
  #[tracing::instrument(skip_all, fields(provider = %model.provider, embedding_model = %request.model))]
  pub async fn embed(
    &self,
    model: &Model,
    request: &EmbedRequest,
    options: ModelsCapabilityOptions,
  ) -> Result<Embeddings, CapabilityError> {
    let capability = Capability::Embed;
    let (dialect, model, options) = self.capability_request(model, capability, options).await?;
    match dialect {
      Dialect::OpenAi => openai::embed(&model, request, &options).await,
      Dialect::Google => google::embed(&model, request, &options).await,
      Dialect::Anthropic
      | Dialect::LlamaCpp
      | Dialect::Xai
      | Dialect::OpenRouter
      | Dialect::DeepSeek
      | Dialect::ChatGpt => {
        return Err(unsupported(capability, &model));
      }
    }
    .map_err(CapabilityError::from)
  }

  /// # Errors
  #[tracing::instrument(skip_all, fields(provider = %model.provider, image_model = %request.model))]
  pub async fn generate_image(
    &self,
    model: &Model,
    request: &ImageRequest,
    options: ModelsCapabilityOptions,
  ) -> Result<GeneratedImages, CapabilityError> {
    let capability = Capability::GenerateImage;
    let dialect = served_dialect(model, capability)?;
    match dialect {
      Dialect::OpenAi => {
        let (model, options) = self.apply_auth(model, options).await?;
        openai::generate_image(&model, request, &options.request)
          .await
          .map_err(CapabilityError::from)
      }
      Dialect::OpenRouter => self.generate_catalog_image(model, request, options).await,
      Dialect::Anthropic
      | Dialect::Google
      | Dialect::LlamaCpp
      | Dialect::Xai
      | Dialect::DeepSeek
      | Dialect::ChatGpt => Err(unsupported(capability, model)),
    }
  }

  async fn generate_catalog_image(
    &self,
    model: &Model,
    request: &ImageRequest,
    options: ModelsCapabilityOptions,
  ) -> Result<GeneratedImages, CapabilityError> {
    let Some(AnyModel::Image(image_model)) =
      self.get_model_of_type(ModelType::Image, model.provider.as_str(), &request.model)
    else {
      return Err(CapabilityError::Request(error(format!(
        "Unknown image model of provider {}: {}",
        model.provider, request.model
      ))));
    };
    let ModelsRequestOptions {
      options: CapabilityOptions {
        request: chat_request,
      },
      transform_headers,
    } = options;
    let images_options = ModelsRequestOptions {
      options: ImagesOptions {
        request: ProviderRequestOptions {
          signal: chat_request.signal,
          telemetry_context: chat_request.telemetry_context,
          api_key: chat_request.api_key,
          fetch: chat_request.fetch,
          env: chat_request.env,
          on_payload: None,
          on_response: None,
          headers: chat_request.headers,
          timeout_ms: chat_request.timeout_ms,
          max_retries: chat_request.max_retries,
          max_retry_delay_ms: chat_request.max_retry_delay_ms,
          stream_idle_timeout_ms: chat_request.stream_idle_timeout_ms,
          stream_clock: chat_request.stream_clock,
          stream_repeat_limit: chat_request.stream_repeat_limit,
        },
        metadata: None,
      },
      transform_headers,
    };
    let context = ImagesContext {
      input: vec![UserContentBlock::Text(TextContent::new(
        request.prompt.clone(),
      ))],
    };
    let mut images = GeneratedImages { images: Vec::new() };
    for _ in 0..request.count.max(1) {
      let output: AssistantImages = self
        .generate_images(&image_model, &context, images_options.clone())
        .await;
      match output.stop_reason {
        ImagesStopReason::Stop => images.images.extend(openrouter::images_of(&output)),
        ImagesStopReason::Error | ImagesStopReason::Aborted => {
          return Err(CapabilityError::Request(error(
            output
              .error_message
              .unwrap_or_else(|| "image generation failed".to_owned()),
          )));
        }
      }
    }
    Ok(images)
  }

  /// # Errors
  #[tracing::instrument(skip_all, fields(provider = %model.provider, model = %model.id))]
  pub async fn tokenize(
    &self,
    model: &Model,
    text: &str,
    options: ModelsCapabilityOptions,
  ) -> Result<Tokens, CapabilityError> {
    let capability = Capability::Tokenize;
    let (dialect, model, options) = self.capability_request(model, capability, options).await?;
    match dialect {
      Dialect::LlamaCpp => llama_cpp::tokenize(&model, text, &options).await,
      Dialect::Xai => xai::tokenize(&model, text, &options).await,
      Dialect::Anthropic
      | Dialect::OpenAi
      | Dialect::Google
      | Dialect::OpenRouter
      | Dialect::DeepSeek
      | Dialect::ChatGpt => {
        return Err(unsupported(capability, &model));
      }
    }
    .map_err(CapabilityError::from)
  }

  /// # Errors
  #[tracing::instrument(skip_all, fields(provider = %model.provider))]
  pub async fn usage(
    &self,
    model: &Model,
    options: ModelsCapabilityOptions,
  ) -> Result<AccountUsage, CapabilityError> {
    let capability = Capability::Usage;
    let (dialect, model, options) = self.capability_request(model, capability, options).await?;
    match dialect {
      Dialect::OpenRouter => openrouter::usage(&model, &options).await,
      Dialect::DeepSeek => deepseek::usage(&model, &options).await,
      Dialect::Anthropic
      | Dialect::OpenAi
      | Dialect::Google
      | Dialect::LlamaCpp
      | Dialect::Xai
      | Dialect::ChatGpt => {
        return Err(unsupported(capability, &model));
      }
    }
    .map_err(CapabilityError::from)
  }

  /// # Errors
  #[tracing::instrument(skip_all, fields(provider = %model.provider, model = %model.id))]
  pub async fn web_search(
    &self,
    model: &Model,
    request: &WebSearchRequest,
    options: ModelsCapabilityOptions,
  ) -> Result<WebSearchResult, CapabilityError> {
    let capability = Capability::WebSearch;
    let (dialect, model, options) = self.capability_request(model, capability, options).await?;
    match dialect {
      Dialect::Anthropic => anthropic::web_search(&model, request, &options).await,
      Dialect::OpenAi => openai::web_search(&model, request, &options).await,
      Dialect::Google => google::web_search(&model, request, &options).await,
      Dialect::LlamaCpp
      | Dialect::Xai
      | Dialect::OpenRouter
      | Dialect::DeepSeek
      | Dialect::ChatGpt => {
        return Err(unsupported(capability, &model));
      }
    }
    .map_err(CapabilityError::from)
  }

  /// # Errors
  #[tracing::instrument(skip_all, fields(provider = %model.provider, model = %model.id))]
  pub async fn compact(
    &self,
    model: &Model,
    context: Context,
    options: ModelsCapabilityOptions,
  ) -> Result<Compaction, CapabilityError> {
    let capability = Capability::Compact;
    let (dialect, model, options) = self.capability_request(model, capability, options).await?;
    let context = normalize_context(context);
    let Dialect::OpenAi = dialect else {
      return Err(unsupported(capability, &model));
    };
    openai::compact(&model, &context, &options)
      .await
      .map_err(CapabilityError::from)
  }
}

#[cfg(test)]
#[path = "capabilities_tests.rs"]
mod tests;
