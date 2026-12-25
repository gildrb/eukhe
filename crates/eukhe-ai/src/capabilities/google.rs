use eukhe_types::pi_ai::{JsonObject, JsonValue, TranscriptContext};
use serde_json::json;

use super::http::{
  api_key, count, header_source, items, send, token_count, trimmed, unexpected, vector, Body, Call,
};
use super::{EmbedRequest, Embeddings, ListedModel, TokenCount, WebSearchRequest, WebSearchResult};
use crate::api::constrained_sampling::{StrictPlan, StrictSupport};
use crate::api::google_shared::{convert_messages, convert_tools, ToolSchemaField};
use crate::quirks::Quirks;
use crate::types::{Model, ProviderRequestOptions};
use crate::utils::diagnostics::Thrown;
use crate::utils::sanitize_unicode::sanitize_surrogates;
use crate::utils::text::get_system_message_text;
use crate::utils::transcript::{get_current_tools, get_initial_system_message};

const LABEL: &str = "Google";
const API_KEY_HEADER: &str = "x-goog-api-key";
const MODEL_PREFIX: &str = "models/";

/// The input tokens of `context` (messages, system prompt, and tools) on
/// `model`.
#[tracing::instrument(skip_all, fields(model = %model.id))]
pub(crate) async fn count_tokens(
  model: &Model,
  context: &TranscriptContext,
  options: &ProviderRequestOptions,
) -> Result<TokenCount, Thrown> {
  let key = api_key(model, options)?;
  let mut request = JsonObject::new();
  request.insert("model".into(), format!("{MODEL_PREFIX}{}", model.id).into());
  request.insert("contents".into(), convert_messages(model, context).into());
  let system =
    get_initial_system_message(context.messages()).map_or_default(get_system_message_text);
  if !system.is_empty() {
    request.insert(
      "systemInstruction".into(),
      json!({ "parts": [{ "text": sanitize_surrogates(&system) }] }),
    );
  }
  let tools = get_current_tools(context.messages());
  let quirks = Quirks::of(model);
  let strict_plan = StrictPlan::new(
    &tools,
    StrictSupport {
      supported: quirks.google_validated_tools().unwrap_or(false),
      cap: quirks.strict_cap(),
    },
    None,
  )?;
  if let Some(declarations) =
    convert_tools(&tools, ToolSchemaField::ParametersJsonSchema, &strict_plan)?
  {
    request.insert("tools".into(), declarations.into());
  }
  let body = send(
    model,
    options,
    Call {
      label: LABEL,
      url: format!(
        "{}/models/{}:countTokens",
        trimmed(&model.base_url),
        model.id
      ),
      defaults: header_source([(API_KEY_HEADER, key.to_owned())]),
      body: Body::Post(json!({ "generateContentRequest": request })),
    },
  )
  .await?;
  token_count(LABEL, body.get("totalTokens"))
}

/// Every model the key can use, across all pages.
#[tracing::instrument(skip_all, fields(model = %model.id))]
pub(crate) async fn list_models(
  model: &Model,
  options: &ProviderRequestOptions,
) -> Result<Vec<ListedModel>, Thrown> {
  let key = api_key(model, options)?;
  let mut listed = Vec::new();
  let first_page = || format!("{}/models?pageSize=1000", trimmed(&model.base_url));
  let mut url = first_page();
  loop {
    let body = send(
      model,
      options,
      Call {
        label: LABEL,
        url,
        defaults: header_source([(API_KEY_HEADER, key.to_owned())]),
        body: Body::Get,
      },
    )
    .await?;
    let models = body
      .get("models")
      .map_or(Ok(&[][..]), |models| {
        models.as_array().map(Vec::as_slice).ok_or(())
      })
      .map_err(|()| unexpected(LABEL, "model list"))?;
    for item in models {
      let Some(name) = item.get("name").and_then(JsonValue::as_str) else {
        return Err(::core::convert::Into::into(unexpected(LABEL, "model list")));
      };
      listed.push(ListedModel {
        id: name.strip_prefix(MODEL_PREFIX).unwrap_or(name).to_owned(),
        name: item
          .get("displayName")
          .and_then(JsonValue::as_str)
          .map(str::to_owned),
        context_window: count(item.get("inputTokenLimit")),
        max_output_tokens: count(item.get("outputTokenLimit")),
        chat: item
          .get("supportedGenerationMethods")
          .and_then(JsonValue::as_array)
          .map(|methods| {
            methods
              .iter()
              .any(|method| method.as_str() == Some("generateContent"))
          }),
        ..ListedModel::default()
      });
    }
    let Some(token) = body
      .get("nextPageToken")
      .and_then(JsonValue::as_str)
      .filter(|token| !token.is_empty())
    else {
      return Ok(listed);
    };
    url = first_page();
    url.push_str("&pageToken=");
    url.extend(url::form_urlencoded::byte_serialize(token.as_bytes()));
  }
}

/// One embedding per input of `request`, in input order. Gemini reports no
/// token usage for embeddings.
#[tracing::instrument(skip_all, fields(model = %request.model))]
pub(crate) async fn embed(
  model: &Model,
  request: &EmbedRequest,
  options: &ProviderRequestOptions,
) -> Result<Embeddings, Thrown> {
  let key = api_key(model, options)?;
  let embedding_model = format!("{MODEL_PREFIX}{}", request.model);
  let requests: Vec<JsonValue> = request
    .inputs
    .iter()
    .map(|text| json!({ "model": embedding_model, "content": { "parts": [{ "text": text }] } }))
    .collect();
  let body = send(
    model,
    options,
    Call {
      label: LABEL,
      url: format!(
        "{}/models/{}:batchEmbedContents",
        trimmed(&model.base_url),
        request.model
      ),
      defaults: header_source([(API_KEY_HEADER, key.to_owned())]),
      body: Body::Post(json!({ "requests": requests })),
    },
  )
  .await?;
  let vectors = items(
    LABEL,
    "embedding response",
    body.get("embeddings"),
    |embedding| vector(embedding.get("values")),
  )?;
  Ok(Embeddings {
    model: request.model.clone(),
    vectors,
    input_tokens: None,
  })
}

/// A Google Search grounded answer to `request.query` from `model`.
/// `request.max_searches` is ignored: the Gemini `google_search` tool has
/// no search-count field.
#[tracing::instrument(skip_all, fields(model = %model.id))]
pub(crate) async fn web_search(
  model: &Model,
  request: &WebSearchRequest,
  options: &ProviderRequestOptions,
) -> Result<WebSearchResult, Thrown> {
  let key = api_key(model, options)?;
  let body = send(
    model,
    options,
    Call {
      label: LABEL,
      url: format!(
        "{}/models/{}:generateContent",
        trimmed(&model.base_url),
        model.id
      ),
      defaults: header_source([(API_KEY_HEADER, key.to_owned())]),
      body: Body::Post(json!({
          "contents": [{ "role": "user", "parts": [{ "text": request.query }] }],
          "tools": [{ "google_search": {} }],
      })),
    },
  )
  .await?;
  let Some(candidate) = body
    .get("candidates")
    .and_then(|candidates| candidates.get(0))
  else {
    return Err(::core::convert::Into::into(unexpected(
      LABEL,
      "search response",
    )));
  };
  let answer: String = candidate
    .pointer("/content/parts")
    .and_then(JsonValue::as_array)
    .map_or_default(|parts| {
      parts
        .iter()
        .filter(|part| part.get("thought") != Some(&JsonValue::Bool(true)))
        .filter_map(|part| part.get("text").and_then(JsonValue::as_str))
        .collect()
    });
  let mut result = WebSearchResult::new(answer);
  let chunks = candidate
    .pointer("/groundingMetadata/groundingChunks")
    .and_then(JsonValue::as_array)
    .map_or(&[][..], Vec::as_slice);
  for web in chunks.iter().filter_map(|chunk| chunk.get("web")) {
    result.add_source(web, "uri");
  }
  Ok(result)
}

#[cfg(test)]
#[path = "google_tests.rs"]
mod tests;
