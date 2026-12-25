use eukhe_types::pi_ai::{JsonObject, JsonValue, TranscriptContext};
use serde_json::json;

use super::http::{
  count, items, optional_auth, required_auth, send, token_count, unexpected, v1_root, vector, Body,
  Call,
};
use super::{
  Compaction, EmbedRequest, Embeddings, GeneratedImage, GeneratedImages, ImageRequest, ListedModel,
  TokenCount, WebSearchRequest, WebSearchResult,
};
use crate::api::constrained_sampling::create_grammar_tool_input_properties;
use crate::api::openai_responses::get_compat;
use crate::api::openai_responses_shared::tags::{AnnotationType, ItemType, PartType};
use crate::api::openai_responses_shared::{
  convert_responses_messages, convert_responses_tools, ConvertResponsesMessagesOptions,
  ConvertResponsesToolsOptions,
};
use crate::types::{Model, ProviderRequestOptions};
use crate::utils::diagnostics::Thrown;
use crate::utils::transcript::{get_declared_tools, resolve_transcript_tools};
use crate::utils::wire_type::wire_type;

const LABEL: &str = "OpenAI";

/// The Responses-API `model`, `input`, and (with `include_tools`) `tools`
/// of `context`, built by the streaming converter.
fn responses_params(
  model: &Model,
  context: &TranscriptContext,
  include_tools: IncludeTools,
) -> Result<JsonObject, Thrown> {
  let compat = get_compat(model);
  let grammar = create_grammar_tool_input_properties(
    Some(&get_declared_tools(context.messages())),
    compat.supports_openai_grammar_tools,
  )?;
  let tool_options = ConvertResponsesToolsOptions {
    strict: None,
    supports_strict_mode: Some(compat.supports_strict_mode),
    supports_openai_grammar_tools: Some(compat.supports_openai_grammar_tools),
    tool_search_result: None,
    strict_cap: crate::quirks::Quirks::of(model).strict_cap(),
  };
  let input = convert_responses_messages(
    model,
    context,
    &ConvertResponsesMessagesOptions {
      include_system_prompt: None,
      grammar_tool_input_properties: Some(grammar),
      supports_mid_convo_system_messages: Some(compat.supports_mid_convo_system_messages),
      supports_additional_tools: Some(compat.supports_additional_tools),
      supports_tool_search: Some(compat.supports_tool_search),
      tool_options: Some(tool_options),
      explicit_cache_breakpoints: false,
    },
  )?;
  let mut params = JsonObject::new();
  params.insert("model".to_owned(), json!(model.id));
  params.insert("input".to_owned(), JsonValue::Array(input));
  if let IncludeTools::Yes = include_tools {
    let transcript_tools = resolve_transcript_tools(
      context.messages(),
      compat.supports_additional_tools || compat.supports_tool_search,
    );
    if !transcript_tools.request_tools.is_empty() {
      params.insert(
        "tools".to_owned(),
        JsonValue::Array(convert_responses_tools(
          &transcript_tools.request_tools,
          &tool_options,
        )?),
      );
    }
  }
  Ok(params)
}

/// Whether [`responses_params`] declares the transcript's tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IncludeTools {
  Yes,
  No,
}

/// The input-token count of `context` (`POST /v1/responses/input_tokens`).
#[tracing::instrument(skip_all, fields(model = %model.id))]
pub(crate) async fn count_tokens(
  model: &Model,
  context: &TranscriptContext,
  options: &ProviderRequestOptions,
) -> Result<TokenCount, Thrown> {
  let defaults = required_auth(model, options)?;
  let params = responses_params(model, context, IncludeTools::Yes)?;
  let body = send(
    model,
    options,
    Call {
      label: LABEL,
      url: format!("{}/responses/input_tokens", v1_root(&model.base_url)),
      defaults,
      body: Body::Post(JsonValue::Object(params)),
    },
  )
  .await?;
  token_count(LABEL, body.get("input_tokens"))
}

/// The provider's models (`GET /v1/models`).
#[tracing::instrument(skip_all, fields(model = %model.id))]
pub(crate) async fn list_models(
  model: &Model,
  options: &ProviderRequestOptions,
) -> Result<Vec<ListedModel>, Thrown> {
  let body = send(
    model,
    options,
    Call {
      label: LABEL,
      url: format!("{}/models", v1_root(&model.base_url)),
      defaults: optional_auth(options),
      body: Body::Get,
    },
  )
  .await?;
  items(LABEL, "model list", body.get("data"), |item| {
    let id = item.get("id").and_then(JsonValue::as_str)?;
    let name = ["name", "display_name"]
      .into_iter()
      .find_map(|field| item.get(field).and_then(JsonValue::as_str));
    let context_window = ["context_length", "max_context_length", "context_window"]
      .into_iter()
      .find_map(|field| count(item.get(field)));
    let max_output_tokens = count(
      item
        .get("top_provider")
        .and_then(|provider| provider.get("max_completion_tokens")),
    );
    Some(ListedModel {
      id: id.to_owned(),
      name: name.map(str::to_owned),
      context_window,
      max_output_tokens,
      ..ListedModel::default()
    })
  })
}

/// Embeddings of `request.inputs` (`POST /v1/embeddings`).
#[tracing::instrument(skip_all, fields(model = %request.model))]
pub(crate) async fn embed(
  model: &Model,
  request: &EmbedRequest,
  options: &ProviderRequestOptions,
) -> Result<Embeddings, Thrown> {
  let body = send(
    model,
    options,
    Call {
      label: LABEL,
      url: format!("{}/embeddings", v1_root(&model.base_url)),
      defaults: optional_auth(options),
      body: Body::Post(json!({ "model": request.model, "input": request.inputs })),
    },
  )
  .await?;
  let mut indexed = items(LABEL, "embedding", body.get("data"), |item| {
    let index = count(item.get("index"))?;
    Some((index, vector(item.get("embedding"))?))
  })?;
  indexed.sort_by_key(|(index, _)| *index);
  Ok(Embeddings {
    model: body
      .get("model")
      .and_then(JsonValue::as_str)
      .unwrap_or(&request.model)
      .to_owned(),
    vectors: indexed.into_iter().map(|(_, vector)| vector).collect(),
    input_tokens: count(
      body
        .get("usage")
        .and_then(|usage| usage.get("prompt_tokens")),
    ),
  })
}

/// Images for `request.prompt` (`POST /v1/images/generations`).
#[tracing::instrument(skip_all, fields(model = %request.model))]
pub(crate) async fn generate_image(
  model: &Model,
  request: &ImageRequest,
  options: &ProviderRequestOptions,
) -> Result<GeneratedImages, Thrown> {
  let defaults = required_auth(model, options)?;
  let body = send(
    model,
    options,
    Call {
      label: LABEL,
      url: format!("{}/images/generations", v1_root(&model.base_url)),
      defaults,
      body: Body::Post(json!({
          "model": request.model,
          "prompt": request.prompt,
          "n": request.count,
      })),
    },
  )
  .await?;
  let mime_type = body
    .get("output_format")
    .and_then(JsonValue::as_str)
    .filter(|format| matches!(*format, "png" | "jpeg" | "webp"))
    .map(|format| format!("image/{format}"));
  let images = items(LABEL, "image generation", body.get("data"), |item| {
    if let Some(data) = item.get("b64_json").and_then(JsonValue::as_str) {
      return Some(GeneratedImage::Base64 {
        data: data.to_owned(),
        mime_type: mime_type.clone(),
      });
    }
    item
      .get("url")
      .and_then(JsonValue::as_str)
      .map(|url| GeneratedImage::Url {
        url: url.to_owned(),
      })
  })?;
  Ok(GeneratedImages { images })
}

/// An answer to `request.query` from the `web_search` tool
/// (`POST /v1/responses`).
#[tracing::instrument(skip_all, fields(model = %model.id))]
pub(crate) async fn web_search(
  model: &Model,
  request: &WebSearchRequest,
  options: &ProviderRequestOptions,
) -> Result<WebSearchResult, Thrown> {
  let defaults = required_auth(model, options)?;
  let mut params = JsonObject::new();
  params.insert("model".to_owned(), json!(model.id));
  params.insert("input".to_owned(), json!(request.query));
  params.insert("tools".to_owned(), json!([{ "type": "web_search" }]));
  if let Some(max_searches) = request.max_searches {
    params.insert("max_tool_calls".to_owned(), json!(max_searches));
  }
  let body = send(
    model,
    options,
    Call {
      label: LABEL,
      url: format!("{}/responses", v1_root(&model.base_url)),
      defaults,
      body: Body::Post(JsonValue::Object(params)),
    },
  )
  .await?;
  let Some(output) = body.get("output").and_then(JsonValue::as_array) else {
    return Err(::core::convert::Into::into(unexpected(LABEL, "web search")));
  };
  let mut result = WebSearchResult::new(String::new());
  let texts = output
    .iter()
    .filter(|item| wire_type(item) == Some(ItemType::Message))
    .filter_map(|item| item.get("content").and_then(JsonValue::as_array))
    .flatten()
    .filter(|part| wire_type(part) == Some(PartType::OutputText));
  for part in texts {
    result.add_text(part);
    let citations = part
      .get("annotations")
      .and_then(JsonValue::as_array)
      .into_iter()
      .flatten()
      .filter(|note| wire_type(note) == Some(AnnotationType::UrlCitation));
    for citation in citations {
      result.add_source(citation, "url");
    }
  }
  Ok(result)
}

/// The provider's compacted replacement of `context`
/// (`POST /v1/responses/compact`).
#[tracing::instrument(skip_all, fields(model = %model.id))]
pub(crate) async fn compact(
  model: &Model,
  context: &TranscriptContext,
  options: &ProviderRequestOptions,
) -> Result<Compaction, Thrown> {
  let defaults = required_auth(model, options)?;
  let params = responses_params(model, context, IncludeTools::No)?;
  let body = send(
    model,
    options,
    Call {
      label: LABEL,
      url: format!("{}/responses/compact", v1_root(&model.base_url)),
      defaults,
      body: Body::Post(JsonValue::Object(params)),
    },
  )
  .await?;
  let items = body
    .get("output")
    .and_then(JsonValue::as_array)
    .ok_or_else(|| unexpected(LABEL, "compaction"))?
    .clone();
  Ok(Compaction { items })
}

#[cfg(test)]
#[path = "openai_tests.rs"]
mod tests;
