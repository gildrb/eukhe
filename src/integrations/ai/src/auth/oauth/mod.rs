mod anthropic;
mod callback_server;
mod device_code;
pub(crate) mod github_copilot;
pub(crate) mod http;
mod identity;
mod kimi_coding;
mod load;
mod meta;
mod openai_chatgpt;
mod openai_codex;
mod openrouter;
mod pkce;
mod radius;
#[cfg(test)]
mod test_support;
mod xai;

use std::sync::Arc;

pub use anthropic::anthropic_oauth;
pub use callback_server::{
  start_oauth_callback_server, wait_for_callback_or_manual_input, CallbackOrManual, CompleteFn,
  OAuthCallbackServer, OAuthCallbackServerOptions,
};
pub use device_code::{
  abortable_sleep, poll_oauth_device_code_flow, OAuthDeviceCodePollOptions,
  OAuthDeviceCodePollResult,
};
pub use github_copilot::{get_github_copilot_base_url, github_copilot_oauth};
pub use identity::{oauth_identity, EMAIL_EXTRA, ORGANIZATION_EXTRA};
pub use kimi_coding::kimi_coding_oauth;
pub use load::{
  load_anthropic_oauth, load_github_copilot_oauth, load_kimi_coding_oauth, load_meta_oauth,
  load_openai_chatgpt_oauth, load_openai_codex_oauth, load_openrouter_oauth, load_radius_oauth,
  load_xai_oauth,
};
pub use meta::meta_oauth;
pub use openai_chatgpt::openai_chatgpt_oauth;
pub use openai_codex::openai_codex_oauth;
pub use openrouter::open_router_oauth;
pub use pkce::{generate_pkce, Pkce};
pub use radius::{create_radius_oauth, RadiusOAuthOptions};
pub use xai::xai_oauth;

use crate::auth::types::ModelAuth;
use crate::utils::diagnostics::Thrown;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct AuthorizationInput {
  pub(crate) code: Option<String>,
  pub(crate) state: Option<String>,
}

pub(crate) fn parse_authorization_input(input: &str) -> AuthorizationInput {
  let value = input.trim();
  if value.is_empty() {
    return AuthorizationInput::default();
  }

  if let Ok(url) = url::Url::parse(value) {
    return AuthorizationInput {
      code: callback_server_query(&url, "code"),
      state: callback_server_query(&url, "state"),
    };
  }

  if value.contains('#') {
    let mut parts = value.split('#');
    return AuthorizationInput {
      code: parts.next().map(str::to_owned),
      state: parts.next().map(str::to_owned),
    };
  }

  if value.contains("code=") {
    let params = query_pairs(value);
    return AuthorizationInput {
      code: first_param(&params, "code"),
      state: first_param(&params, "state"),
    };
  }

  AuthorizationInput {
    code: Some(value.to_owned()),
    state: None,
  }
}

pub(crate) fn state_mismatch(state: Option<&str>, expected: &str) -> bool {
  state.is_some_and(|state| !state.is_empty() && state != expected)
}

pub(crate) fn colon_suffix(detail: &str) -> String {
  if detail.is_empty() {
    String::new()
  } else {
    format!(": {detail}")
  }
}

fn callback_server_query(url: &url::Url, name: &str) -> Option<String> {
  callback_server::query_param(url, name)
}

pub(crate) fn query_pairs(value: &str) -> Vec<(String, String)> {
  let value = value.strip_prefix('?').unwrap_or(value);
  url::form_urlencoded::parse(value.as_bytes())
    .into_owned()
    .collect()
}

pub(crate) fn first_param(params: &[(String, String)], name: &str) -> Option<String> {
  params
    .iter()
    .find(|(key, _)| key == name)
    .map(|(_, value)| value.clone())
}

pub(crate) fn api_key_auth(access: &str) -> ModelAuth {
  ModelAuth {
    api_key: Some(access.to_owned()),
    ..ModelAuth::default()
  }
}

pub(crate) fn error_name(error: &Thrown) -> String {
  crate::utils::diagnostics::error_name(error.as_ref())
}

pub(crate) fn shared<T: crate::auth::types::OAuthAuth + 'static>(
  auth: T,
) -> Arc<dyn crate::auth::types::OAuthAuth> {
  Arc::new(auth)
}

pub(crate) fn truthy_str<'a>(json: &'a serde_json::Value, field: &str) -> Option<&'a str> {
  json
    .get(field)
    .and_then(serde_json::Value::as_str)
    .filter(|value| !value.is_empty())
}

pub(crate) fn string_field<'a>(json: &'a serde_json::Value, field: &str) -> Option<&'a str> {
  json.get(field).and_then(serde_json::Value::as_str)
}

pub(crate) fn positive_number(json: &serde_json::Value, field: &str) -> Option<f64> {
  json
    .get(field)
    .and_then(serde_json::Value::as_f64)
    .filter(|value| value.is_finite() && *value > 0.0)
}

pub(crate) fn js_number_from_string(value: &str) -> f64 {
  let trimmed = value.trim();
  if trimmed.is_empty() {
    return 0.0;
  }
  trimmed.parse::<f64>().unwrap_or(f64::NAN)
}

pub(crate) fn jwt_payload(token: &str) -> Option<&str> {
  let (_, rest) = token.split_once('.')?;
  let (payload, signature) = rest.split_once('.')?;
  (!signature.contains('.')).then_some(payload)
}

pub(crate) fn decode_jwt_payload(token: &str) -> Option<serde_json::Value> {
  decode_claims(jwt_payload(token)?.as_bytes(), false)
}

pub(crate) fn decode_claims(
  encoded: &[u8],
  allow_trailing_bits: bool,
) -> Option<serde_json::Value> {
  use base64::alphabet::{STANDARD, URL_SAFE};
  use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
  use base64::Engine as _;

  let alphabet = if encoded.iter().any(|byte| matches!(byte, b'-' | b'_')) {
    &URL_SAFE
  } else {
    &STANDARD
  };
  let config = GeneralPurposeConfig::new()
    .with_decode_padding_mode(DecodePaddingMode::Indifferent)
    .with_decode_allow_trailing_bits(allow_trailing_bits);
  let bytes = GeneralPurpose::new(alphabet, config).decode(encoded).ok()?;
  serde_json::from_slice(&bytes).ok()
}

pub(crate) fn trusted_http_url(value: Option<&serde_json::Value>) -> Option<String> {
  let value = value?.as_str().filter(|value| !value.is_empty())?;
  let url = url::Url::parse(value).ok()?;
  matches!(url.scheme(), "https" | "http").then(|| url.to_string())
}
