use std::fmt;
use std::sync::Arc;

use eukhe_chord::context::AbortSignal;
use eukhe_types::pi_ai::{Model, ProviderEnv, ProviderHeaders};
use futures::future::BoxFuture;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::utils::diagnostics::Thrown;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelAuth {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub api_key: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub headers: Option<ProviderHeaders>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub base_url: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApiKeyType {
  #[default]
  #[serde(rename = "api_key")]
  ApiKey,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum OAuthType {
  #[default]
  #[serde(rename = "oauth")]
  OAuth,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiKeyCredential {
  #[serde(rename = "type")]
  pub kind: ApiKeyType,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub key: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub env: Option<ProviderEnv>,
}

impl ApiKeyCredential {
  #[must_use]
  pub fn with_key(key: impl Into<String>) -> Self {
    Self {
      kind: ApiKeyType::ApiKey,
      key: Some(key.into()),
      env: None,
    }
  }
}

pub type OAuthExtra = serde_json::Map<String, serde_json::Value>;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OAuthCredentials {
  pub refresh: String,
  pub access: String,
  #[serde(with = "js_number")]
  pub expires: f64,
  #[serde(flatten)]
  pub extra: OAuthExtra,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OAuthCredential {
  #[serde(rename = "type")]
  pub kind: OAuthType,
  pub refresh: String,
  pub access: String,
  #[serde(with = "js_number")]
  pub expires: f64,
  #[serde(flatten)]
  pub extra: OAuthExtra,
}

impl OAuthCredential {
  #[must_use]
  pub fn new(refresh: impl Into<String>, access: impl Into<String>, expires: f64) -> Self {
    Self {
      kind: OAuthType::OAuth,
      refresh: refresh.into(),
      access: access.into(),
      expires,
      extra: OAuthExtra::new(),
    }
  }

  #[must_use]
  pub fn with_extra(mut self, key: &str, value: serde_json::Value) -> Self {
    self.extra.insert(key.to_owned(), value);
    self
  }

  #[must_use]
  pub fn extra_str(&self, key: &str) -> Option<&str> {
    self.extra.get(key).and_then(serde_json::Value::as_str)
  }
}

impl From<OAuthCredentials> for OAuthCredential {
  fn from(value: OAuthCredentials) -> Self {
    Self {
      kind: OAuthType::OAuth,
      refresh: value.refresh,
      access: value.access,
      expires: value.expires,
      extra: value.extra,
    }
  }
}

impl From<OAuthCredential> for OAuthCredentials {
  fn from(value: OAuthCredential) -> Self {
    Self {
      refresh: value.refresh,
      access: value.access,
      expires: value.expires,
      extra: value.extra,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Credential {
  ApiKey(ApiKeyCredential),
  OAuth(OAuthCredential),
}

impl Credential {
  #[must_use]
  pub fn auth_type(&self) -> AuthType {
    match self {
      Self::ApiKey(_) => AuthType::ApiKey,
      Self::OAuth(_) => AuthType::OAuth,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AuthType {
  #[serde(rename = "api_key")]
  ApiKey,
  #[serde(rename = "oauth")]
  OAuth,
}

impl AuthType {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    const NAMES: [&str; 2] = ["api_key", "oauth"];
    NAMES[self as usize]
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CredentialInfo {
  pub provider_id: String,
  #[serde(rename = "type")]
  pub kind: AuthType,
}

#[derive(Debug, Clone, Default)]
pub struct AuthOperationOptions {
  pub signal: Option<AbortSignal>,
}

impl AuthOperationOptions {
  #[must_use]
  pub fn with_signal(signal: AbortSignal) -> Self {
    Self {
      signal: Some(signal),
    }
  }
}

pub type ModifyFn = Box<
  dyn FnOnce(Option<Credential>) -> BoxFuture<'static, Result<Option<Credential>, Thrown>> + Send,
>;

pub trait CredentialStore: Send + Sync {
  fn for_discovery(&self) -> Option<Arc<dyn CredentialStore>> {
    None
  }

  fn for_request(&self, _model: &Model) -> Option<Arc<dyn CredentialStore>> {
    None
  }

  fn account(&self) -> Option<Arc<str>> {
    None
  }

  fn read<'a>(
    &'a self,
    provider_id: &'a str,
    options: AuthOperationOptions,
  ) -> BoxFuture<'a, Result<Option<Credential>, Thrown>>;

  fn list(
    &self,
    options: AuthOperationOptions,
  ) -> BoxFuture<'_, Result<Vec<CredentialInfo>, Thrown>>;

  fn modify<'a>(
    &'a self,
    provider_id: &'a str,
    f: ModifyFn,
    options: AuthOperationOptions,
  ) -> BoxFuture<'a, Result<Option<Credential>, Thrown>>;

  fn delete<'a>(
    &'a self,
    provider_id: &'a str,
    options: AuthOperationOptions,
  ) -> BoxFuture<'a, Result<(), Thrown>>;
}

pub trait AuthContext: Send + Sync {
  fn env<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Option<String>>;
  fn file_exists<'a>(&'a self, path: &'a str) -> BoxFuture<'a, bool>;
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthResult {
  pub auth: ModelAuth,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub env: Option<ProviderEnv>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthCheck {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub source: Option<String>,
  #[serde(rename = "type")]
  pub kind: AuthType,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthSelectOption {
  pub id: String,
  pub label: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub description: Option<String>,
}

impl AuthSelectOption {
  #[must_use]
  pub fn new(id: &str, label: &str) -> Self {
    Self {
      id: id.to_owned(),
      label: label.to_owned(),
      description: None,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AuthPromptKind {
  Text {
    message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    placeholder: Option<String>,
  },
  Secret {
    message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    placeholder: Option<String>,
  },
  Select {
    message: String,
    options: Vec<AuthSelectOption>,
  },
  ManualCode {
    message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    placeholder: Option<String>,
  },
}

#[derive(Debug, Clone)]
pub struct AuthPrompt {
  pub signal: Option<AbortSignal>,
  pub kind: AuthPromptKind,
}

impl AuthPrompt {
  #[must_use]
  pub fn new(kind: AuthPromptKind) -> Self {
    Self { signal: None, kind }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthInfoLink {
  pub url: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
  tag = "type",
  rename_all = "snake_case",
  rename_all_fields = "camelCase"
)]
pub enum AuthEvent {
  Info {
    message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    links: Option<Vec<AuthInfoLink>>,
  },
  AuthUrl {
    url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    instructions: Option<String>,
  },
  DeviceCode {
    user_code: String,
    verification_uri: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    interval_seconds: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expires_in_seconds: Option<f64>,
  },
  Progress {
    message: String,
  },
}

pub trait AuthInteraction: Send + Sync {
  fn signal(&self) -> Option<AbortSignal>;
  fn prompt(&self, prompt: AuthPrompt) -> BoxFuture<'_, Result<String, Thrown>>;
  fn notify(&self, event: AuthEvent);
}

#[derive(Clone)]
pub struct ProviderAuthInteraction {
  pub signal: AbortSignal,
  pub interaction: Arc<dyn AuthInteraction>,
}

impl ProviderAuthInteraction {
  #[must_use]
  pub fn new(interaction: Arc<dyn AuthInteraction>, signal: AbortSignal) -> Self {
    Self {
      signal,
      interaction,
    }
  }

  /// # Errors
  pub async fn prompt(&self, prompt: AuthPrompt) -> Result<String, Thrown> {
    self.interaction.prompt(prompt).await
  }

  pub fn notify(&self, event: AuthEvent) {
    self.interaction.notify(event);
  }
}

impl fmt::Debug for ProviderAuthInteraction {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("ProviderAuthInteraction")
      .field("signal", &self.signal)
      .finish_non_exhaustive()
  }
}

#[derive(Clone)]
pub struct ApiKeyResolveInput {
  pub ctx: Arc<dyn AuthContext>,
  pub credential: Option<ApiKeyCredential>,
  pub signal: AbortSignal,
}

pub trait ApiKeyAuth: Send + Sync {
  fn name(&self) -> &str;

  fn login(
    &self,
    interaction: ProviderAuthInteraction,
  ) -> Option<BoxFuture<'_, Result<ApiKeyCredential, Thrown>>> {
    let _ = interaction;
    None
  }

  fn check(
    &self,
    input: ApiKeyResolveInput,
  ) -> Option<BoxFuture<'_, Result<Option<AuthCheck>, Thrown>>> {
    let _ = input;
    None
  }

  fn resolve(&self, input: ApiKeyResolveInput)
    -> BoxFuture<'_, Result<Option<AuthResult>, Thrown>>;
}

pub type GetDeviceId = Arc<dyn Fn() -> String + Send + Sync>;

#[derive(Clone, Default)]
pub struct LoginOptions {
  pub get_device_id: Option<GetDeviceId>,
  pub agent_name: Option<String>,
}

impl fmt::Debug for LoginOptions {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("LoginOptions")
      .field("get_device_id", &self.get_device_id.is_some())
      .field("agent_name", &self.agent_name)
      .finish()
  }
}

pub trait OAuthAuth: Send + Sync {
  fn name(&self) -> &str;

  fn is_subscription(&self) -> Option<bool> {
    None
  }

  fn login_label(&self) -> Option<&str> {
    None
  }

  fn login(
    &self,
    interaction: ProviderAuthInteraction,
    options: Option<LoginOptions>,
  ) -> BoxFuture<'_, Result<OAuthCredential, Thrown>>;

  fn refresh(
    &self,
    credential: OAuthCredential,
    signal: AbortSignal,
  ) -> BoxFuture<'_, Result<OAuthCredential, Thrown>>;

  fn to_auth<'a>(
    &'a self,
    credential: &'a OAuthCredential,
  ) -> BoxFuture<'a, Result<ModelAuth, Thrown>> {
    Box::pin(async move { Ok(crate::auth::oauth::api_key_auth(&credential.access)) })
  }
}

#[derive(Clone, Default)]
pub struct ProviderAuth {
  pub api_key: Option<Arc<dyn ApiKeyAuth>>,
  pub oauth: Option<Arc<dyn OAuthAuth>>,
}

impl fmt::Debug for ProviderAuth {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("ProviderAuth")
      .field(
        "api_key",
        &self.api_key.as_ref().map(|auth| auth.name().to_owned()),
      )
      .field(
        "oauth",
        &self.oauth.as_ref().map(|auth| auth.name().to_owned()),
      )
      .finish()
  }
}

mod js_number {
  use super::{Deserialize, Deserializer, Serializer};

  const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

  // serde's `with` passes the field by reference.
  #[allow(clippy::trivially_copy_pass_by_ref)] // signature fixed by serde `with`
  pub(super) fn serialize<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    if value.fract() == 0.0 && value.abs() <= MAX_SAFE_INTEGER {
      // Exact: integral and within the safe-integer range.
      #[allow(clippy::cast_possible_truncation)] // checked integral and in range above
      serializer.serialize_i64(*value as i64)
    } else {
      serializer.serialize_f64(*value)
    }
  }

  pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    f64::deserialize(deserializer)
  }
}
