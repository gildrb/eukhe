use eukhe_types::pi_ai::{JsonValue, Modality};

use super::http::{api_key, send, trimmed, unexpected, Body, Call};
use super::ListedModel;
use crate::api::openai_codex_responses::backend_headers;
use crate::types::{Model, ProviderRequestOptions};
use crate::utils::diagnostics::Thrown;

const LABEL: &str = "ChatGPT";

pub(crate) const CLIENT_VERSION: &str = "0.177.3";

fn models_url(base_url: &str) -> String {
  let base = trimmed(base_url);
  let root = base.strip_suffix("/codex").unwrap_or(base);
  format!("{root}/codex/models?client_version={CLIENT_VERSION}")
}

fn text(value: Option<&JsonValue>) -> Option<&str> {
  value
    .and_then(JsonValue::as_str)
    .map(str::trim)
    .filter(|text| !text.is_empty())
}

fn reasons(item: &JsonValue) -> bool {
  let effort = |value: Option<&JsonValue>| {
    text(value).is_some_and(|level| !level.eq_ignore_ascii_case("none"))
  };
  effort(item.get("default_reasoning_level"))
    || item
      .get("supported_reasoning_levels")
      .and_then(JsonValue::as_array)
      .is_some_and(|levels| levels.iter().any(|level| effort(level.get("effort"))))
}

fn modalities(item: &JsonValue) -> Option<Vec<Modality>> {
  let named = item.get("input_modalities")?.as_array()?;
  let has = |wanted: &str| {
    named
      .iter()
      .any(|value| text(Some(value)).is_some_and(|name| name.eq_ignore_ascii_case(wanted)))
  };
  let input: Vec<Modality> = [Modality::Text, Modality::Image]
    .into_iter()
    .filter(|modality| has(modality.as_str()))
    .collect();
  (!input.is_empty()).then_some(input)
}

fn listed(item: &JsonValue) -> Option<ListedModel> {
  let id = text(item.get("slug")).or_else(|| text(item.get("id")))?;
  if matches!(text(item.get("visibility")), Some("hide" | "hidden")) {
    return None;
  }
  Some(ListedModel {
    id: id.to_owned(),
    name: text(item.get("display_name")).map(str::to_owned),
    context_window: item
      .get("context_window")
      .and_then(JsonValue::as_u64)
      .filter(|tokens| *tokens > 0),
    max_output_tokens: None,
    reasoning: Some(reasons(item)),
    input: modalities(item),
    chat: Some(true),
  })
}

#[tracing::instrument(skip_all, fields(model = %model.id))]
pub(crate) async fn list_models(
  model: &Model,
  options: &ProviderRequestOptions,
) -> Result<Vec<ListedModel>, Thrown> {
  let token = api_key(model, options)?;
  let body = send(
    model,
    options,
    Call {
      label: LABEL,
      url: models_url(&model.base_url),
      defaults: backend_headers(token)?
        .iter()
        .filter_map(|(name, value)| Some((name.to_string(), Some(value.to_str().ok()?.to_owned()))))
        .collect(),
      body: Body::Get,
    },
  )
  .await?;
  let Some(entries) = ["models", "data"]
    .into_iter()
    .find_map(|field| body.get(field).and_then(JsonValue::as_array))
  else {
    return Err(::core::convert::Into::into(unexpected(LABEL, "model list")));
  };
  Ok(entries.iter().filter_map(listed).collect())
}

#[cfg(test)]
#[path = "chatgpt_tests.rs"]
mod tests;
