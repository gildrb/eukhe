use eukhe_types::pi_ai::JsonValue;
use serde_json::json;

use super::http::{items, required_auth, send, v1_root, Body, Call};
use super::Tokens;
use crate::types::{Model, ProviderRequestOptions};
use crate::utils::diagnostics::Thrown;

const LABEL: &str = "xAI";

/// The token ids of `text` in `model`'s vocabulary.
pub(crate) async fn tokenize(
  model: &Model,
  text: &str,
  options: &ProviderRequestOptions,
) -> Result<Tokens, Thrown> {
  let defaults = required_auth(model, options)?;
  let body = send(
    model,
    options,
    Call {
      label: LABEL,
      url: format!("{}/tokenize-text", v1_root(&model.base_url)),
      defaults,
      body: Body::Post(json!({ "text": text, "model": model.id })),
    },
  )
  .await?;
  let ids = items(LABEL, "tokenization", body.get("token_ids"), |token| {
    token.get("token_id").and_then(JsonValue::as_u64)
  })?;
  Ok(Tokens { ids })
}

#[cfg(test)]
#[path = "xai_tests.rs"]
mod tests;
