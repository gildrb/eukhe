use std::fmt;

use eukhe_bend::rules::aws_text;
use eukhe_types::pi_ai::{Model, ProviderEnv};

use super::BedrockOptions;
use crate::env_api_keys::{
  AWS_ACCESS_KEY_ID_ENV, AWS_BEARER_TOKEN_BEDROCK_ENV, AWS_SECRET_ACCESS_KEY_ENV,
  AWS_SESSION_TOKEN_ENV,
};
use crate::utils::node_http_proxy::{resolve_http_proxy_url_for_target, ProxyError};
use crate::utils::provider_env::get_provider_env_value;

#[derive(Clone, PartialEq, Eq)]
pub struct AwsCredentials {
  pub access_key_id: String,
  pub secret_access_key: String,
  pub session_token: Option<String>,
}

impl fmt::Debug for AwsCredentials {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("AwsCredentials")
      .field("access_key_id", &self.access_key_id)
      .field("secret_access_key", &"<redacted>")
      .field(
        "session_token",
        &self.session_token.as_ref().map(|_| "<redacted>"),
      )
      .finish()
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BedrockRequestHandler {
  Default,
  Http1,
  Proxy(url::Url),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BedrockClientConfig {
  pub profile: Option<String>,
  pub endpoint: Option<String>,
  pub region: Option<String>,
  pub credentials: Option<AwsCredentials>,
  pub token: Option<String>,
  pub auth_scheme_preference: Option<Vec<String>>,
  pub request_handler: BedrockRequestHandler,
}

fn non_empty(value: Option<&str>) -> Option<String> {
  value.filter(|value| !value.is_empty()).map(str::to_owned)
}

pub(crate) fn get_configured_bedrock_region(options: &BedrockOptions) -> Option<String> {
  let env = options.stream.request.env.as_ref();
  non_empty(options.region.as_deref())
    .or_else(|| get_provider_env_value("AWS_REGION", env))
    .or_else(|| get_provider_env_value("AWS_DEFAULT_REGION", env))
}

fn get_configured_bedrock_credentials(env: Option<&ProviderEnv>) -> Option<AwsCredentials> {
  let access_key_id = get_provider_env_value(AWS_ACCESS_KEY_ID_ENV, env)?;
  let secret_access_key = get_provider_env_value(AWS_SECRET_ACCESS_KEY_ENV, env)?;
  Some(AwsCredentials {
    access_key_id,
    secret_access_key,
    session_token: get_provider_env_value(AWS_SESSION_TOKEN_ENV, env),
  })
}

pub(crate) fn get_standard_bedrock_endpoint_region(base_url: &str) -> Option<String> {
  let url = url::Url::parse(base_url).ok()?;
  let hostname = url.host_str()?.to_lowercase();
  aws_text::endpoint_region(&hostname)
}

fn should_use_explicit_bedrock_endpoint(
  endpoint_region: Option<&str>,
  configured_region: Option<&str>,
  has_ambient_configured_profile: bool,
) -> bool {
  if endpoint_region.is_none() {
    return true;
  }
  configured_region.is_none() && !has_ambient_configured_profile
}

/// # Errors
pub(crate) fn resolve_client_config(
  model: &Model,
  options: &BedrockOptions,
) -> Result<BedrockClientConfig, ProxyError> {
  let env = options.stream.request.env.as_ref();
  let options_profile = non_empty(options.profile.as_deref()).or_else(|| {
    non_empty(
      env
        .and_then(|env| env.get("AWS_PROFILE"))
        .map(String::as_str),
    )
  });
  let profile = options_profile
    .clone()
    .or_else(|| get_provider_env_value("AWS_PROFILE", env));
  let configured_region = get_configured_bedrock_region(options);
  let has_ambient_configured_profile = get_provider_env_value("AWS_PROFILE", None).is_some();
  let endpoint_region = get_standard_bedrock_endpoint_region(&model.base_url);
  let use_explicit_endpoint = should_use_explicit_bedrock_endpoint(
    endpoint_region.as_deref(),
    configured_region.as_deref(),
    has_ambient_configured_profile,
  );

  let endpoint = use_explicit_endpoint.then(|| model.base_url.clone());

  let skip_auth = get_provider_env_value("AWS_BEDROCK_SKIP_AUTH", env).as_deref() == Some("1");
  let bearer_token = non_empty(options.bearer_token.as_deref())
    .or_else(|| non_empty(options.stream.request.api_key.as_deref()))
    .or_else(|| get_provider_env_value(AWS_BEARER_TOKEN_BEDROCK_ENV, env));
  let use_bearer_token = bearer_token.is_some() && !skip_auth;

  let region = if let Some(region) = aws_text::arn_region(&model.id) {
    Some(region)
  } else if configured_region.is_some() {
    configured_region
  } else if endpoint_region.is_some() && use_explicit_endpoint {
    endpoint_region
  } else if has_ambient_configured_profile {
    None
  } else {
    Some("us-east-1".to_owned())
  };

  let credentials = if skip_auth {
    Some(AwsCredentials {
      access_key_id: "dummy-access-key".to_owned(),
      secret_access_key: "dummy-secret-key".to_owned(),
      session_token: None,
    })
  } else if options_profile.is_none() {
    get_configured_bedrock_credentials(env)
  } else {
    None
  };

  let request_handler = match resolve_http_proxy_url_for_target(&model.base_url, env)? {
    Some(proxy) => BedrockRequestHandler::Proxy(proxy),
    None if get_provider_env_value("AWS_BEDROCK_FORCE_HTTP1", env).as_deref() == Some("1") => {
      BedrockRequestHandler::Http1
    }
    None => BedrockRequestHandler::Default,
  };

  let (token, auth_scheme_preference) = if use_bearer_token {
    (bearer_token, Some(vec!["httpBearerAuth".to_owned()]))
  } else {
    (None, None)
  };

  Ok(BedrockClientConfig {
    profile,
    endpoint,
    region,
    credentials,
    token,
    auth_scheme_preference,
    request_handler,
  })
}

#[cfg(test)]
mod tests {
  use super::{get_standard_bedrock_endpoint_region, should_use_explicit_bedrock_endpoint};

  #[test]
  fn empty_base_url_uses_the_explicit_endpoint() {
    let endpoint_region = get_standard_bedrock_endpoint_region("");
    assert_eq!(endpoint_region, None);
    assert!(should_use_explicit_bedrock_endpoint(
      endpoint_region.as_deref(),
      None,
      false,
    ));
  }
}
