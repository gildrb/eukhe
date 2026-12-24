use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

use eukhe_bend::rules::config;

use super::accounts::{
  entry_of, keeps_accounts, migrated_entries, with_account, Account, AccountSelector,
};
use super::refresh_error::{OAuthRefreshError, RefreshFailed};
use super::resolve_config_value::{resolve_config_value, resolve_config_value_uncached};
use super::storage::{edit_storage_data, parse_storage_data, AuthStorageBackend};
use super::types::{AuthCredential, AuthSource, AuthSourceToken, AuthStatus, AuthStorageData};

#[cfg(test)]
mod tests;

mod lookup;

fn fingerprint(source: AuthSource, material: &str) -> String {
  use sha2::{Digest, Sha256};
  let mut hasher = Sha256::new();
  hasher.update(format!("{source:?}"));
  hasher.update([0]);
  hasher.update(material.as_bytes());
  format!("{source:?}:{}", hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
  bytes.iter().fold(String::new(), |mut output, b| {
    let _ = write!(output, "{b:02x}");
    output
  })
}

fn now_epoch_ms() -> i64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(i64::MAX, |d| d.as_millis() as i64)
}

#[derive(Clone)]
struct AuthSourceCandidate {
  source: AuthSource,
  configured: bool,
  label: Option<String>,
  identity_fingerprint: String,
  value_fingerprint: Option<String>,
  resolve_value_fingerprint: Option<ValueFingerprintResolver>,
}

impl AuthSourceCandidate {
  fn resolved_value_fingerprint(&self) -> Option<String> {
    self
      .value_fingerprint
      .clone()
      .or_else(|| self.resolve_value_fingerprint.as_ref().and_then(|f| f()))
  }
}

#[derive(Debug, Default, Clone)]
pub struct AuthApiKeyResult {
  pub api_key: Option<String>,
  pub source_token: Option<AuthSourceToken>,
  pub credential_type: Option<&'static str>,
  pub refresh_error: Option<RefreshFailed>,
}

pub trait OAuthIntegration: Send + Sync {
  fn api_key_for(&self, _provider_id: &str, credential: &AuthCredential) -> Option<String> {
    match credential {
      AuthCredential::Oauth { access, .. } => Some(access.clone()),
      AuthCredential::ApiKey { .. } | AuthCredential::McpStaticToken { .. } => None,
    }
  }
  /// # Errors
  fn refresh(
    &self,
    provider_id: &str,
    credentials: &AuthStorageData,
  ) -> Result<AuthCredential, OAuthRefreshError>;
}

#[derive(Default)]
pub struct NoOAuth;

impl OAuthIntegration for NoOAuth {
  fn refresh(
    &self,
    provider: &str,
    _credentials: &AuthStorageData,
  ) -> Result<AuthCredential, OAuthRefreshError> {
    Err(OAuthRefreshError::NoIntegration {
      provider: provider.to_string(),
    })
  }
}

pub(crate) trait EnvCredentialSource: Send + Sync {
  fn key_names(&self, provider: &str) -> Option<Vec<String>>;
  fn api_key(&self, provider: &str) -> Option<String>;
  fn ambient_identity_material(&self, provider: &str) -> String;
}

struct ProcessEnvCredentials;

struct NoEnvCredentials;

impl EnvCredentialSource for NoEnvCredentials {
  fn key_names(&self, _provider: &str) -> Option<Vec<String>> {
    None
  }

  fn api_key(&self, _provider: &str) -> Option<String> {
    None
  }

  fn ambient_identity_material(&self, provider: &str) -> String {
    provider.to_string()
  }
}

fn env_str(name: &str) -> String {
  std::env::var(name).unwrap_or_default()
}

fn env_value(name: &str) -> Option<String> {
  let value = env_str(name);
  (!value.is_empty()).then_some(value)
}

const BEDROCK_CONTAINER_CREDENTIALS: [(&str, &str); 3] = [
  ("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI", "ecs-relative"),
  ("AWS_CONTAINER_CREDENTIALS_FULL_URI", "ecs-full"),
  ("AWS_WEB_IDENTITY_TOKEN_FILE", "web-identity"),
];

fn bedrock_identity() -> String {
  [
    env_value("AWS_PROFILE").map(|profile| format!("amazon-bedrock:profile:{profile}")),
    env_value("AWS_ACCESS_KEY_ID").map(|id| {
      format!(
        "amazon-bedrock:access-key:{id}:{}:{}",
        env_str("AWS_SECRET_ACCESS_KEY"),
        env_str("AWS_SESSION_TOKEN")
      )
    }),
    env_value("AWS_BEARER_TOKEN_BEDROCK").map(|token| format!("amazon-bedrock:bearer:{token}")),
    BEDROCK_CONTAINER_CREDENTIALS
      .into_iter()
      .find_map(|(name, kind)| {
        env_value(name).map(|value| format!("amazon-bedrock:{kind}:{value}"))
      }),
  ]
  .into_iter()
  .flatten()
  .next()
  .unwrap_or_else(|| "amazon-bedrock".to_owned())
}

impl EnvCredentialSource for ProcessEnvCredentials {
  fn key_names(&self, provider: &str) -> Option<Vec<String>> {
    eukhe_ai::env_api_keys::find_env_keys(provider, None)
  }

  fn api_key(&self, provider: &str) -> Option<String> {
    eukhe_ai::env_api_keys::get_env_api_key(provider, None)
  }

  fn ambient_identity_material(&self, provider: &str) -> String {
    match provider {
      "amazon-bedrock" => bedrock_identity(),
      "google-vertex" => format!(
        "google-vertex:{}:{}:{}",
        env_value("GOOGLE_CLOUD_PROJECT").unwrap_or_else(|| env_str("GCLOUD_PROJECT")),
        env_str("GOOGLE_CLOUD_LOCATION"),
        env_value("GOOGLE_APPLICATION_CREDENTIALS")
          .unwrap_or_else(|| "application-default".to_owned()),
      ),
      other => other.to_string(),
    }
  }
}

pub type FallbackResolver = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

type ValueFingerprintResolver = Arc<dyn Fn() -> Option<String> + Send + Sync>;

#[derive(Debug, Clone, thiserror::Error)]
#[error("{0:#}")]
pub struct AuthLoadError(#[source] Arc<anyhow::Error>);

#[derive(Debug, thiserror::Error)]
#[error("Failed to write {location}: {cause}")]
pub struct AuthWriteError {
  pub location: String,
  #[source]
  pub cause: AuthWriteCause,
}

#[derive(Debug, thiserror::Error)]
pub enum AuthWriteCause {
  #[error("{0}")]
  Serialize(#[source] serde_json::Error),
  #[error("the document failed to load: {0}")]
  Unloaded(#[source] AuthLoadError),
  #[error("{0:#}")]
  Write(#[source] anyhow::Error),
}

#[derive(Debug, thiserror::Error)]
pub enum AuthStorageError {
  #[error(transparent)]
  Load(AuthLoadError),
}

pub struct AuthStorage {
  storage: Arc<dyn AuthStorageBackend>,
  oauth: Arc<dyn OAuthIntegration>,
  env_credentials: Arc<dyn EnvCredentialSource>,
  data: AuthStorageData,
  runtime_overrides: HashMap<String, String>,
  stale_auth_sources: HashMap<String, Vec<AuthSourceToken>>,
  fallback_resolver: Option<FallbackResolver>,
  load_error: Option<AuthLoadError>,
  errors: Vec<AuthStorageError>,
  candidate_memos: std::sync::Mutex<HashMap<String, (String, AuthSourceCandidate)>>,
}

impl AuthStorage {
  pub fn from_storage(
    storage: Arc<dyn AuthStorageBackend>,
    oauth: Arc<dyn OAuthIntegration>,
  ) -> Self {
    let mut auth = Self {
      storage,
      oauth,
      env_credentials: Arc::new(ProcessEnvCredentials),
      data: AuthStorageData::default(),
      runtime_overrides: HashMap::new(),
      stale_auth_sources: HashMap::new(),
      fallback_resolver: None,
      load_error: None,
      errors: Vec::new(),
      candidate_memos: std::sync::Mutex::new(HashMap::new()),
    };
    auth.reload();
    auth
  }

  pub fn create(agent_dir: impl AsRef<std::path::Path>) -> Self {
    Self::create_with_oauth(
      agent_dir,
      Arc::new(super::provider_oauth::ProviderOAuth::new()),
    )
  }

  pub fn create_with_oauth(
    agent_dir: impl AsRef<std::path::Path>,
    oauth: Arc<dyn OAuthIntegration>,
  ) -> Self {
    let backend: Arc<dyn AuthStorageBackend> =
      Arc::new(super::storage::FileAuthStorageBackend::new(
        agent_dir.as_ref().join(super::storage::AUTH_FILE_NAME),
      ));
    Self::from_storage(backend, oauth)
  }

  pub fn in_memory(data: &AuthStorageData, oauth: Arc<dyn OAuthIntegration>) -> Self {
    Self::in_memory_with_env_source(data, oauth, Arc::new(ProcessEnvCredentials))
  }

  pub fn in_memory_without_env(data: &AuthStorageData, oauth: Arc<dyn OAuthIntegration>) -> Self {
    Self::in_memory_with_env_source(data, oauth, Arc::new(NoEnvCredentials))
  }

  #[cfg(test)]
  pub(crate) fn in_memory_with_env(
    data: &AuthStorageData,
    oauth: Arc<dyn OAuthIntegration>,
    env_credentials: Arc<dyn EnvCredentialSource>,
  ) -> Self {
    Self::in_memory_with_env_source(data, oauth, env_credentials)
  }

  fn in_memory_with_env_source(
    data: &AuthStorageData,
    oauth: Arc<dyn OAuthIntegration>,
    env_credentials: Arc<dyn EnvCredentialSource>,
  ) -> Self {
    let backend: Arc<dyn AuthStorageBackend> =
      Arc::new(crate::auth::storage::InMemoryAuthStorageBackend::default());
    let content = serde_json::to_string_pretty(&data.0).unwrap_or_default();
    backend
      .with_lock(&mut |current| {
        let _ = current;
        Ok(((), Some(content.clone())))
      })
      .ok();
    let mut auth = Self {
      storage: backend,
      oauth,
      env_credentials,
      data: AuthStorageData::default(),
      runtime_overrides: HashMap::new(),
      stale_auth_sources: HashMap::new(),
      fallback_resolver: None,
      load_error: None,
      errors: Vec::new(),
      candidate_memos: std::sync::Mutex::new(HashMap::new()),
    };
    auth.reload();
    auth
  }

  pub fn load_error(&self) -> Option<&AuthLoadError> {
    self.load_error.as_ref()
  }

  pub fn drain_errors(&mut self) -> Vec<AuthStorageError> {
    std::mem::take(&mut self.errors)
  }

  pub fn reload(&mut self) {
    let result = self.storage.read();
    match result.and_then(|content| parse_storage_data(content.as_deref())) {
      Ok(data) => {
        self.data = if migrated_entries(&data.0).is_empty() {
          data
        } else {
          self.migrate().unwrap_or(data)
        };
        self.load_error = None;
      }
      Err(error) => {
        let error = AuthLoadError(Arc::new(error));
        self.load_error = Some(error.clone());
        self.errors.push(AuthStorageError::Load(error));
      }
    }
  }

  fn migrate(&self) -> Option<AuthStorageData> {
    let mut written = None;
    self
      .storage
      .with_lock(&mut |current| {
        let mut content = current;
        let document = parse_storage_data(content.as_deref())?;
        for (provider, entry) in migrated_entries(&document.0) {
          let edited = edit_storage_data(content.as_deref(), |_| {
            Some(config::Edit::Set(provider.clone(), entry.clone()))
          })?;
          content = edited
            .map(|edited| serde_json::to_string_pretty(&edited.0))
            .transpose()?
            .or(content);
        }
        written = Some(parse_storage_data(content.as_deref())?);
        Ok(((), content))
      })
      .ok()?;
    written
  }

  pub fn set_runtime_api_key(&mut self, provider: &str, api_key: String) {
    self.clear_stale_auth_source(provider, AuthSource::Runtime);
    self.runtime_overrides.insert(provider.to_string(), api_key);
  }

  pub fn remove_runtime_api_key(&mut self, provider: &str) {
    self.clear_stale_auth_source(provider, AuthSource::Runtime);
    self.runtime_overrides.remove(provider);
  }

  pub fn set_fallback_resolver(&mut self, resolver: FallbackResolver) {
    self.fallback_resolver = Some(resolver);
  }

  fn stored_value_material(&self, credential: &AuthCredential) -> Option<String> {
    match credential {
      AuthCredential::ApiKey { key, .. } => {
        if key.starts_with('!') {
          let resolved = resolve_config_value_uncached(key)?;
          Some(format!("api_key:command:{key}\0{resolved}"))
        } else {
          Some(format!(
            "api_key:{key}\0{}",
            resolve_config_value(key).unwrap_or_default()
          ))
        }
      }
      AuthCredential::Oauth {
        access,
        refresh,
        expires,
        ..
      } => {
        let api_key = self
          .oauth
          .api_key_for("", credential)
          .unwrap_or_else(|| access.clone());
        Some(format!(
          "oauth:{api_key}\0{}\0{expires}",
          refresh.clone().unwrap_or_default()
        ))
      }
      AuthCredential::McpStaticToken { bearer, .. } => Some(format!("mcp_static_token:{bearer}")),
    }
  }

  const AUTH_SOURCE_LAZY_VALUE_KEY: &'static str = "value-lazy";

  fn reuse_auth_source_candidate(
    &self,
    source: AuthSource,
    provider: &str,
    key: String,
    build: impl FnOnce() -> AuthSourceCandidate,
  ) -> AuthSourceCandidate {
    let memo_slot = format!("{source:?}:{provider}");
    let mut memos = self
      .candidate_memos
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, candidate)) = memos
      .get(&memo_slot)
      .filter(|(memo_key, _)| *memo_key == key)
    {
      return candidate.clone();
    }
    let candidate = build();
    memos.insert(memo_slot, (key, candidate.clone()));
    candidate
  }

  fn runtime_candidate(&self, provider: &str) -> Option<AuthSourceCandidate> {
    let key = self.runtime_overrides.get(provider)?.clone();
    Some(
      self.reuse_auth_source_candidate(AuthSource::Runtime, provider, key.clone(), move || {
        AuthSourceCandidate {
          source: AuthSource::Runtime,
          configured: true,
          label: None,
          identity_fingerprint: fingerprint(AuthSource::Runtime, "identity:runtime-override"),
          value_fingerprint: Some(fingerprint(
            AuthSource::Runtime,
            &format!("value:runtime-override\0{key}"),
          )),
          resolve_value_fingerprint: None,
        }
      }),
    )
  }

  fn stored_candidate(&self, provider: &str) -> Option<AuthSourceCandidate> {
    let credential = self.data.credential(provider)?;
    let value_material = self.stored_value_material(&credential);
    let key = format!(
      "identity:auth.json\0{}",
      value_material
        .as_deref()
        .unwrap_or(Self::AUTH_SOURCE_LAZY_VALUE_KEY),
    );
    Some(
      self.reuse_auth_source_candidate(AuthSource::Stored, provider, key, || AuthSourceCandidate {
        source: AuthSource::Stored,
        configured: true,
        label: None,
        identity_fingerprint: fingerprint(AuthSource::Stored, "identity:auth.json"),
        value_fingerprint: value_material
          .map(|material| fingerprint(AuthSource::Stored, &format!("value:auth.json\0{material}"))),
        resolve_value_fingerprint: None,
      }),
    )
  }

  fn environment_candidate(&self, provider: &str) -> Option<AuthSourceCandidate> {
    let env_keys = self.env_credentials.key_names(provider);
    let api_key = self.env_credentials.api_key(provider)?;
    let label = env_keys
      .as_ref()
      .and_then(|keys| keys.first().cloned())
      .unwrap_or_else(|| "ambient credentials".to_string());
    let identity_material = env_keys
      .and_then(|keys| keys.into_iter().next())
      .unwrap_or_else(|| self.env_credentials.ambient_identity_material(provider));
    let key = format!("{identity_material}\0{api_key}");
    Some(
      self.reuse_auth_source_candidate(AuthSource::Environment, provider, key, || {
        AuthSourceCandidate {
          source: AuthSource::Environment,
          configured: false,
          label: Some(label),
          identity_fingerprint: fingerprint(
            AuthSource::Environment,
            &format!("identity:{identity_material}"),
          ),
          value_fingerprint: Some(fingerprint(
            AuthSource::Environment,
            &format!("value:{identity_material}\0{api_key}"),
          )),
          resolve_value_fingerprint: None,
        }
      }),
    )
  }

  fn fallback_candidate(&self, provider: &str) -> Option<AuthSourceCandidate> {
    let resolver = self.fallback_resolver.as_ref()?;
    let api_key = resolver(provider)?;
    Some(
      self.reuse_auth_source_candidate(AuthSource::Fallback, provider, api_key.clone(), || {
        AuthSourceCandidate {
          source: AuthSource::Fallback,
          configured: false,
          label: Some("custom provider config".to_string()),
          identity_fingerprint: fingerprint(AuthSource::Fallback, &format!("identity:{provider}")),
          value_fingerprint: Some(fingerprint(
            AuthSource::Fallback,
            &format!("value:{provider}\0{api_key}"),
          )),
          resolve_value_fingerprint: None,
        }
      }),
    )
  }

  fn auth_source_candidates(&self, provider: &str) -> Vec<AuthSourceCandidate> {
    [
      self.runtime_candidate(provider),
      self.stored_candidate(provider),
      self.environment_candidate(provider),
      self.fallback_candidate(provider),
    ]
    .into_iter()
    .flatten()
    .collect()
  }

  fn matching_stale(
    &self,
    provider: &str,
    candidate: &AuthSourceCandidate,
  ) -> Vec<&AuthSourceToken> {
    self
      .stale_auth_sources
      .get(provider)
      .map_or_default(|stale| {
        stale
          .iter()
          .filter(|token| {
            token.source == candidate.source
              && token.identity_fingerprint == candidate.identity_fingerprint
          })
          .collect()
      })
  }

  fn is_stale(&self, provider: &str, candidate: &AuthSourceCandidate) -> bool {
    let matching = self.matching_stale(provider, candidate);
    if matching.is_empty() {
      return false;
    }
    candidate.resolved_value_fingerprint().is_some_and(|value| {
      matching
        .iter()
        .any(|token| token.value_fingerprint == value)
    })
  }

  fn available_candidate(&self, provider: &str) -> Option<AuthSourceCandidate> {
    self
      .auth_source_candidates(provider)
      .into_iter()
      .find(|candidate| !self.is_stale(provider, candidate))
  }

  fn token_for(provider: &str, candidate: &AuthSourceCandidate) -> Option<AuthSourceToken> {
    Some(AuthSourceToken {
      provider: provider.to_string(),
      source: candidate.source,
      identity_fingerprint: candidate.identity_fingerprint.clone(),
      value_fingerprint: candidate.resolved_value_fingerprint()?,
    })
  }

  pub fn list(&self) -> Vec<String> {
    self.data.keys()
  }

  pub fn has(&self, provider: &str) -> bool {
    self.data.get(provider).is_some()
  }

  pub fn has_auth(&self, provider: &str) -> bool {
    self.available_candidate(provider).is_some()
  }

  pub fn get_auth_status(&self, provider: &str) -> AuthStatus {
    let candidates = self.auth_source_candidates(provider);
    let mut has_stale = false;
    for candidate in &candidates {
      if self.is_stale(provider, candidate) {
        has_stale = true;
        continue;
      }
      return AuthStatus {
        configured: candidate.configured,
        source: Some(candidate.source),
        label: candidate.label.clone(),
      };
    }
    if has_stale {
      AuthStatus {
        configured: false,
        source: Some(AuthSource::Stale),
        label: Some("expired".to_string()),
      }
    } else {
      AuthStatus::default()
    }
  }

  pub fn get_all(&self) -> AuthStorageData {
    self.data.clone()
  }

  pub fn mark_auth_stale(&mut self, provider: &str) -> bool {
    let Some(candidate) = self.available_candidate(provider) else {
      return false;
    };
    let Some(token) = Self::token_for(provider, &candidate) else {
      return false;
    };
    self.mark_auth_source_stale(token)
  }

  pub fn mark_auth_source_stale(&mut self, token: AuthSourceToken) -> bool {
    if token.provider.is_empty() {
      return false;
    }
    let stale = self
      .stale_auth_sources
      .entry(token.provider.clone())
      .or_default();
    if !stale.contains(&token) {
      stale.push(token);
    }
    true
  }

  pub fn clear_auth_stale(&mut self, provider: &str) {
    self.stale_auth_sources.remove(provider);
  }

  fn clear_stale_auth_source(&mut self, provider: &str, source: AuthSource) {
    if let Some(stale) = self.stale_auth_sources.get_mut(provider) {
      stale.retain(|token| token.source != source);
      if stale.is_empty() {
        self.stale_auth_sources.remove(provider);
      }
    }
  }

  /// # Errors
  pub fn set(&mut self, provider: &str, credential: AuthCredential) -> Result<(), AuthWriteError> {
    let object = self.credential_object(credential)?;
    let entry = if keeps_accounts(provider) {
      entry_of(&[Account::new(provider, object)])
    } else {
      serde_json::Value::Object(object)
    };
    self.persist_entry(provider, |_| Some(entry.clone()))
  }

  /// # Errors
  pub fn add_account(
    &mut self,
    provider: &str,
    credential: AuthCredential,
    identity: &str,
  ) -> Result<String, AuthWriteError> {
    let mut account = Account::new(provider, self.credential_object(credential)?);
    if !identity.is_empty() {
      identity.clone_into(&mut account.identity);
    }
    self.persist_entry(provider, |data| {
      Some(entry_of(&with_account(
        data.accounts(provider),
        account.clone(),
      )))
    })?;
    let place = self
      .data
      .accounts(provider)
      .iter()
      .position(|known| known.identity == account.identity)
      .map_or(1, |at| at + 1);
    Ok(account.label(place))
  }

  /// # Errors
  pub fn remove_account(
    &mut self,
    provider: &str,
    selector: &AccountSelector,
  ) -> Result<Option<String>, AuthWriteError> {
    let accounts = self.data.accounts(provider);
    let Some(at) = selector.index(&accounts) else {
      return Ok(None);
    };
    let removed = accounts[at].clone();
    self.persist_entry(provider, |data| {
      let rest: Vec<Account> = data
        .accounts(provider)
        .into_iter()
        .filter(|account| account.identity != removed.identity)
        .collect();
      (!rest.is_empty()).then(|| entry_of(&rest))
    })?;
    Ok(Some(removed.label(at + 1)))
  }

  /// # Errors
  pub fn remove(&mut self, provider: &str) -> Result<(), AuthWriteError> {
    self.persist_entry(provider, |_| None)
  }

  /// # Errors
  pub fn logout(&mut self, provider: &str) -> Result<(), AuthWriteError> {
    self.remove(provider)
  }

  fn credential_object(
    &self,
    credential: AuthCredential,
  ) -> Result<serde_json::Map<String, serde_json::Value>, AuthWriteError> {
    match serde_json::to_value(credential) {
      Ok(serde_json::Value::Object(object)) => Ok(object),
      Ok(other) => Err(AuthWriteError {
        location: self.storage.location(),
        cause: AuthWriteCause::Serialize(<serde_json::Error as serde::de::Error>::custom(format!(
          "a credential serialized as {other}"
        ))),
      }),
      Err(error) => Err(AuthWriteError {
        location: self.storage.location(),
        cause: AuthWriteCause::Serialize(error),
      }),
    }
  }

  fn persist_entry(
    &mut self,
    provider: &str,
    next: impl Fn(&AuthStorageData) -> Option<serde_json::Value>,
  ) -> Result<(), AuthWriteError> {
    if let Some(load_error) = &self.load_error {
      if config::rmw(
        config::Read::<String, serde_json::Value>::Broken,
        config::Edit::Delete(provider.to_string()),
      )
      .is_none()
      {
        return Err(AuthWriteError {
          location: self.storage.location(),
          cause: AuthWriteCause::Unloaded(load_error.clone()),
        });
      }
    }
    self
      .storage
      .with_lock(&mut |current| {
        let data = edit_storage_data(current.as_deref(), |data| {
          Some(match next(data) {
            Some(entry) => config::Edit::Set(provider.to_string(), entry),
            None => config::Edit::Delete(provider.to_string()),
          })
        })?;
        let content = data
          .map(|data| serde_json::to_string_pretty(&data.0))
          .transpose()?;
        Ok(((), content))
      })
      .map_err(|error| AuthWriteError {
        location: self.storage.location(),
        cause: AuthWriteCause::Write(error),
      })?;
    self.reload();
    Ok(())
  }
}
