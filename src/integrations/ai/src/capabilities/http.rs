use eukhe_types::pi_ai::{IndexMap, JsonValue, ProviderHeaders};

use super::TokenCount;
use crate::api::classifier_shared::{error, fetch_json};
use crate::types::{Model, ProviderRequestOptions};
use crate::utils::diagnostics::Thrown;
use crate::utils::headers::provider_headers_to_record;
use crate::utils::js::json_stringify;
use crate::utils::provider_retry::{retry_provider_request, ProviderRetryOptions};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Body {
  Get,
  Post(JsonValue),
}

#[derive(Debug, Clone)]
pub(crate) struct Call<'a> {
  pub(crate) label: &'a str,
  pub(crate) url: String,
  pub(crate) defaults: ProviderHeaders,
  pub(crate) body: Body,
}

pub(crate) fn trimmed(base_url: &str) -> &str {
  base_url.trim_end_matches('/')
}

pub(crate) fn v1_root(base_url: &str) -> String {
  format!("{}/v1", unversioned_root(base_url))
}

pub(crate) fn unversioned_root(base_url: &str) -> &str {
  let base = trimmed(base_url);
  base.strip_suffix("/v1").unwrap_or(base)
}

fn configured_key(options: &ProviderRequestOptions) -> Option<&str> {
  options.api_key.as_deref().filter(|key| !key.is_empty())
}

pub(crate) fn api_key<'a>(
  model: &Model,
  options: &'a ProviderRequestOptions,
) -> Result<&'a str, Thrown> {
  configured_key(options).ok_or_else(|| error(crate::api::no_api_key_message(&model.provider)))
}

fn bearer(key: &str) -> ProviderHeaders {
  header_source([("authorization", format!("Bearer {key}"))])
}

pub(super) fn optional_auth(options: &ProviderRequestOptions) -> ProviderHeaders {
  configured_key(options).map_or_default(bearer)
}

pub(super) fn required_auth(
  model: &Model,
  options: &ProviderRequestOptions,
) -> Result<ProviderHeaders, Thrown> {
  api_key(model, options).map(bearer)
}

pub(crate) fn header_source<const N: usize>(pairs: [(&str, String); N]) -> ProviderHeaders {
  pairs
    .into_iter()
    .map(|(name, value)| (name.to_owned(), Some(value)))
    .collect()
}

#[tracing::instrument(skip_all, fields(label = call.label, url = %call.url))]
pub(crate) async fn send(
  model: &Model,
  options: &ProviderRequestOptions,
  call: Call<'_>,
) -> Result<JsonValue, Thrown> {
  let Call {
    label,
    url,
    mut defaults,
    body,
  } = call;
  let (method, text) = match body {
    Body::Get => (reqwest::Method::GET, None),
    Body::Post(payload) => {
      let payload = options.apply_payload(model, payload).await?;
      defaults
        .entry("content-type".to_owned())
        .or_insert_with(|| Some("application/json".to_owned()));
      (reqwest::Method::POST, Some(json_stringify(&payload)))
    }
  };
  defaults
    .entry("accept".to_owned())
    .or_insert_with(|| Some("application/json".to_owned()));
  let model_headers: Option<ProviderHeaders> = model.headers.as_ref().map(|headers| {
    headers
      .iter()
      .map(|(name, value)| (name.clone(), Some(value.clone())))
      .collect()
  });
  let headers: IndexMap<String, String> = provider_headers_to_record(&[
    Some(&defaults),
    model_headers.as_ref(),
    options.headers.as_ref(),
  ])
  .unwrap_or_default();
  let retry = ProviderRetryOptions::of(options, Some(2));
  let response = retry_provider_request(
    || {
      fetch_json(
        options.fetch.as_ref(),
        method.clone(),
        &url,
        &headers,
        text.clone(),
        label,
        options.signal.as_ref(),
        options.timeout_ms,
      )
    },
    &retry,
  )
  .await?;
  options
    .notify_response(model, response.status, &response.headers)
    .await?;
  Ok(response.body)
}

pub(crate) fn unexpected(label: &str, what: &str) -> Thrown {
  error(format!("{label} returned an unexpected {what}"))
}

pub(crate) fn count(value: Option<&JsonValue>) -> Option<u64> {
  value.and_then(JsonValue::as_u64)
}

pub(super) fn token_count(label: &str, value: Option<&JsonValue>) -> Result<TokenCount, Thrown> {
  count(value)
    .map(|input_tokens| TokenCount { input_tokens })
    .ok_or_else(|| unexpected(label, "token count"))
}

pub(super) fn items<T>(
  label: &str,
  what: &str,
  value: Option<&JsonValue>,
  project: impl FnMut(&JsonValue) -> Option<T>,
) -> Result<Vec<T>, Thrown> {
  value
    .and_then(JsonValue::as_array)
    .and_then(|items| items.iter().map(project).collect())
    .ok_or_else(|| unexpected(label, what))
}

pub(super) fn vector(value: Option<&JsonValue>) -> Option<Vec<f64>> {
  value
    .and_then(JsonValue::as_array)
    .and_then(|values| values.iter().map(JsonValue::as_f64).collect())
}
