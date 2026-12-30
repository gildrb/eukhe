use std::sync::Arc;

use super::{
  config, edit_storage_data, now_epoch_ms, parse_storage_data, resolve_config_value,
  resolve_config_value_uncached, AuthApiKeyResult, AuthCredential, AuthStorage, AuthStorageBackend,
  AuthStorageData, OAuthIntegration,
};
use crate::providers::auth::flight::{fresh, Read, RefreshIo, Stored};
use crate::providers::auth::refresh_error::{AuthFileError, RefreshError, RefreshFailed};

impl AuthStorage {
  pub fn get_api_key_with_source_token(
    &mut self,
    provider_id: &str,
    include_fallback: bool,
  ) -> AuthApiKeyResult {
    if let Some(candidate) = self.runtime_candidate(provider_id) {
      if !self.is_stale(provider_id, &candidate) {
        if let Some(api_key) = self.runtime_overrides.get(provider_id).cloned() {
          return AuthApiKeyResult {
            api_key: Some(api_key),
            source_token: Self::token_for(provider_id, &candidate),
            credential_type: Some("api_key"),
            refresh_error: None,
          };
        }
      }
    }

    let env_key = self.env_credentials.api_key(provider_id);
    let env_candidate = self.environment_candidate(provider_id);

    if let Some(credential) = self.data.credential(provider_id) {
      if let Some(candidate) = self.stored_candidate(provider_id) {
        if !self.is_stale(provider_id, &candidate) {
          match &credential {
            AuthCredential::ApiKey { key, .. } => {
              let has_stale_record = !self.matching_stale(provider_id, &candidate).is_empty();
              let api_key = if key.starts_with('!') && has_stale_record {
                resolve_config_value_uncached(key)
              } else {
                resolve_config_value(key)
              };
              return AuthApiKeyResult {
                api_key,
                source_token: Self::token_for(provider_id, &candidate),
                credential_type: Some("api_key"),
                refresh_error: None,
              };
            }
            AuthCredential::Oauth { .. } => {
              if fresh(&credential, now_epoch_ms()) {
                return AuthApiKeyResult {
                  api_key: self.oauth.api_key_for(provider_id, &credential),
                  source_token: Self::token_for(provider_id, &candidate),
                  credential_type: Some("oauth"),
                  refresh_error: None,
                };
              }
              let error = match self.refresh_oauth(provider_id) {
                Ok(refreshed) => {
                  let candidate = self.stored_candidate(provider_id);
                  return AuthApiKeyResult {
                    api_key: self.oauth.api_key_for(provider_id, &refreshed),
                    source_token: candidate.and_then(|c| Self::token_for(provider_id, &c)),
                    credential_type: Some("oauth"),
                    refresh_error: None,
                  };
                }
                Err(cause) => RefreshFailed {
                  provider: provider_id.to_string(),
                  cause,
                },
              };
              self.reload();
              let peer = self
                .data
                .credential(provider_id)
                .filter(|credential| fresh(credential, now_epoch_ms()));
              if let Some(fresh) = peer {
                let candidate = self.stored_candidate(provider_id);
                return AuthApiKeyResult {
                  api_key: self.oauth.api_key_for(provider_id, &fresh),
                  source_token: candidate.and_then(|c| Self::token_for(provider_id, &c)),
                  credential_type: Some("oauth"),
                  refresh_error: None,
                };
              }
              return AuthApiKeyResult {
                refresh_error: Some(error),
                ..AuthApiKeyResult::default()
              };
            }
            AuthCredential::McpStaticToken { bearer, .. } => {
              return AuthApiKeyResult {
                api_key: Some(bearer.clone()),
                source_token: Self::token_for(provider_id, &candidate),
                credential_type: Some("mcp_static_token"),
                refresh_error: None,
              };
            }
          }
        }
      }
    }

    if let (Some(api_key), Some(candidate)) = (env_key, env_candidate) {
      if !self.is_stale(provider_id, &candidate) {
        return AuthApiKeyResult {
          api_key: Some(api_key),
          source_token: Self::token_for(provider_id, &candidate),
          credential_type: None,
          refresh_error: None,
        };
      }
    }

    if include_fallback {
      if let Some(candidate) = self.fallback_candidate(provider_id) {
        if !self.is_stale(provider_id, &candidate) {
          let api_key = self
            .fallback_resolver
            .as_ref()
            .and_then(|resolver| resolver(provider_id));
          return AuthApiKeyResult {
            api_key,
            source_token: Self::token_for(provider_id, &candidate),
            credential_type: None,
            refresh_error: None,
          };
        }
      }
    }

    AuthApiKeyResult::default()
  }

  pub fn get_api_key(&mut self, provider_id: &str) -> Option<String> {
    self
      .get_api_key_with_source_token(provider_id, true)
      .api_key
  }

  fn refresh_oauth(&mut self, provider_id: &str) -> Result<AuthCredential, RefreshError> {
    let outcome = self.storage.flights().refresh(
      provider_id,
      &mut DocumentRefresh {
        storage: self.storage.as_ref(),
        oauth: self.oauth.as_ref(),
        provider: provider_id,
        loaded: AuthStorageData::default(),
      },
    );
    if outcome.is_ok() {
      self.reload();
    }
    outcome
  }
}

fn refreshed_entry(
  provider: &str,
  loaded: &AuthStorageData,
  data: &AuthStorageData,
  credential: serde_json::Value,
) -> Option<serde_json::Value> {
  if !crate::providers::auth::accounts::keeps_accounts(provider) {
    return (data.get(provider)? == loaded.get(provider)?).then_some(credential);
  }
  let original = loaded.accounts(provider).into_iter().next()?;
  let mut accounts = data.accounts(provider);
  let target = accounts.first_mut()?;
  if target.identity != original.identity || target.credential != original.credential {
    return None;
  }
  let serde_json::Value::Object(object) = credential else {
    return None;
  };
  target.credential = object;
  Some(crate::providers::auth::accounts::entry_of(&accounts))
}

fn read_of(
  provider: &str,
  content: Result<Option<String>, AuthFileError>,
) -> (Read, AuthStorageData) {
  let at = now_epoch_ms();
  let parsed = content.and_then(|content| {
    parse_storage_data(content.as_deref()).map_err(|error| AuthFileError::Parse(Arc::new(error)))
  });
  match parsed {
    Ok(data) => {
      let found = data
        .credential(provider)
        .map_or(Stored::Missing, Stored::Credential);
      (Read { found, at }, data)
    }
    Err(cause) => (
      Read {
        found: Stored::Unreadable(cause),
        at,
      },
      AuthStorageData::default(),
    ),
  }
}

struct DocumentRefresh<'a> {
  storage: &'a dyn AuthStorageBackend,
  oauth: &'a dyn OAuthIntegration,
  provider: &'a str,
  loaded: AuthStorageData,
}

impl RefreshIo for DocumentRefresh<'_> {
  fn load(&mut self) -> Read {
    let content = self
      .storage
      .read()
      .map_err(|error| AuthFileError::Read(Arc::new(error)));
    let (read, data) = read_of(self.provider, content);
    self.loaded = data;
    read
  }

  fn check(&mut self) -> Read {
    let content = self
      .storage
      .read()
      .map_err(|error| AuthFileError::Read(Arc::new(error)));
    read_of(self.provider, content).0
  }

  fn fetch(&mut self) -> Result<AuthCredential, RefreshError> {
    self
      .oauth
      .refresh(self.provider, &self.loaded)
      .map_err(|error| RefreshError::Fetch(Arc::new(error)))
  }

  fn store(
    &mut self,
    credential: AuthCredential,
    stands: &dyn Fn(&Read) -> bool,
  ) -> Result<AuthCredential, RefreshError> {
    let provider = self.provider;
    let entry = serde_json::to_value(&credential)
      .map_err(|error| RefreshError::Save(Arc::new(error.into())))?;
    let mut entry = Some(entry);
    let mut stored = Ok(credential);
    self
      .storage
      .with_lock(&mut |current| {
        let data = edit_storage_data(current.as_deref(), |data| {
          let peer = Read {
            found: data
              .credential(provider)
              .map_or(Stored::Missing, Stored::Credential),
            at: now_epoch_ms(),
          };
          if stands(&peer) {
            if let Stored::Credential(peer) = peer.found {
              stored = Ok(peer);
              return None;
            }
          }
          let Some(value) = refreshed_entry(provider, &self.loaded, data, entry.take()?) else {
            stored = Err(RefreshError::NotStored {
              provider: provider.to_owned(),
            });
            return None;
          };
          Some(config::Edit::Set(provider.to_owned(), value))
        })?;
        let content = data
          .map(|data| serde_json::to_string_pretty(&data.0))
          .transpose()?;
        Ok(((), content))
      })
      .map_err(|error| RefreshError::Save(Arc::new(error)))?;
    stored
  }
}
