use eukhe_types::pi_ai::{JsonValue, TranscriptContext};
use serde_json::json;

use super::http::{items, optional_auth, send, unexpected, Body, Call};
use super::{TokenCount, Tokens};
use crate::api::llama_cpp_classify::llama_server_root;
use crate::api::openai_completions::compat::get_compat;
use crate::api::openai_completions::convert::{
  convert_messages, convert_tools, request_strict_plan, ConvertCompletionsMessagesOptions,
};
use crate::types::{Model, ProviderRequestOptions};
use crate::utils::diagnostics::Thrown;
use crate::utils::transcript::resolve_transcript_tools;

const LABEL: &str = "llama.cpp";

/// `POST <root><path>` with `body`; the bearer header only when a
/// non-empty key is configured (keyless servers are common).
async fn post(
  model: &Model,
  options: &ProviderRequestOptions,
  path: &str,
  body: JsonValue,
) -> Result<JsonValue, Thrown> {
  send(
    model,
    options,
    Call {
      label: LABEL,
      defaults: optional_auth(options),
      url: format!("{}{path}", llama_server_root(&model.base_url)),
      body: Body::Post(body),
    },
  )
  .await
}

/// The token ids of a `/tokenize` response: plain ids, or `{id, piece}`
/// objects when pieces were requested.
fn token_ids(body: &JsonValue) -> Result<Vec<u64>, Thrown> {
  items(LABEL, "tokenization", body.get("tokens"), |token| {
    token.get("id").unwrap_or(token).as_u64()
  })
}

/// The transcript's input tokens: the chat template rendered by the server
/// (`/apply-template`), tokenized as a chat completion would be.
#[tracing::instrument(skip_all, fields(model = %model.id))]
pub(crate) async fn count_tokens(
  model: &Model,
  context: &TranscriptContext,
  options: &ProviderRequestOptions,
) -> Result<TokenCount, Thrown> {
  let compat = get_compat(model);
  let messages = convert_messages(
    model,
    context,
    &compat,
    &ConvertCompletionsMessagesOptions::default(),
  )?;
  let mut template = json!({ "model": model.id, "messages": messages });
  let transcript_tools = resolve_transcript_tools(
    context.messages(),
    compat.supports_mid_convo_system_messages == Some(true)
      && compat.supports_mid_convo_tool_additions == Some(true),
  );
  if !transcript_tools.request_tools.is_empty() {
    let strict_plan = request_strict_plan(context.messages(), &transcript_tools, &compat)?;
    template["tools"] = JsonValue::Array(convert_tools(
      &transcript_tools.request_tools,
      &compat,
      &strict_plan,
    )?);
  }
  let rendered = post(model, options, "/apply-template", template).await?;
  let Some(prompt) = rendered.get("prompt").and_then(JsonValue::as_str) else {
    return Err(::core::convert::Into::into(unexpected(LABEL, "template")));
  };
  let tokenized = post(
    model,
    options,
    "/tokenize",
    json!({
        "model": model.id,
        "content": prompt,
        "add_special": true,
        "parse_special": true,
    }),
  )
  .await?;
  Ok(TokenCount {
    input_tokens: token_ids(&tokenized)?.len() as u64,
  })
}

/// The token ids of `text`, without special tokens.
#[tracing::instrument(skip_all, fields(model = %model.id))]
pub(crate) async fn tokenize(
  model: &Model,
  text: &str,
  options: &ProviderRequestOptions,
) -> Result<Tokens, Thrown> {
  let body = post(
    model,
    options,
    "/tokenize",
    json!({
        "model": model.id,
        "content": text,
        "add_special": false,
        "parse_special": false,
    }),
  )
  .await?;
  Ok(Tokens {
    ids: token_ids(&body)?,
  })
}

#[cfg(test)]
#[path = "llama_cpp_tests.rs"]
mod tests;
