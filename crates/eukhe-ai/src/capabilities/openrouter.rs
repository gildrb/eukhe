use super::http::{required_auth, send, unexpected, v1_root, Body, Call};
use super::{AccountUsage, GeneratedImage};
use crate::types::{Model, ProviderRequestOptions};
use crate::utils::diagnostics::Thrown;
use eukhe_types::pi_ai::{AssistantImages, JsonValue, UserContentBlock};

const LABEL: &str = "OpenRouter";

/// The image blocks of an image-generation result.
pub(crate) fn images_of(output: &AssistantImages) -> Vec<GeneratedImage> {
  output
    .output
    .iter()
    .filter_map(|block| match block {
      UserContentBlock::Image(image) => Some(GeneratedImage::Base64 {
        data: image.data.clone(),
        mime_type: Some(image.mime_type.clone()),
      }),
      UserContentBlock::Text(_) => None,
    })
    .collect()
}

/// The credit usage of the request's API key.
pub(crate) async fn usage(
  model: &Model,
  options: &ProviderRequestOptions,
) -> Result<AccountUsage, Thrown> {
  let defaults = required_auth(model, options)?;
  let body = send(
    model,
    options,
    Call {
      label: LABEL,
      url: format!("{}/key", v1_root(&model.base_url)),
      defaults,
      body: Body::Get,
    },
  )
  .await?;
  let Some(data) = body.get("data").and_then(JsonValue::as_object) else {
    return Err(::core::convert::Into::into(unexpected(LABEL, "key")));
  };
  Ok(AccountUsage::Credits {
    label: data
      .get("label")
      .and_then(JsonValue::as_str)
      .map(str::to_owned),
    used: data
      .get("usage")
      .and_then(JsonValue::as_f64)
      .ok_or_else(|| unexpected(LABEL, "key usage"))?,
    limit: data.get("limit").and_then(JsonValue::as_f64),
    remaining: data.get("limit_remaining").and_then(JsonValue::as_f64),
    free_tier: data
      .get("is_free_tier")
      .and_then(JsonValue::as_bool)
      .unwrap_or_default(),
  })
}

#[cfg(test)]
#[path = "openrouter_tests.rs"]
mod tests;
