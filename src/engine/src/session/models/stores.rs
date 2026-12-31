use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use eukhe_ai::auth::{
  ApiKeyCredential, ApiKeyType, AuthOperationOptions, AuthType, Credential, CredentialInfo,
  CredentialStore, ModifyFn, OAuthCredential,
};
use eukhe_ai::utils::abort::{operation_signal, race_with_abort_signal};
use eukhe_ai::utils::diagnostics::{ErrorObject, Thrown};
use eukhe_bend::rules::config;
use eukhe_chord::context::AbortSignal;
use eukhe_types::pi_ai::{KnownProvider, Model, ProviderEnv};
use futures::future::BoxFuture;
use serde::Deserialize;
use serde_json::{Map, Value};

use super::accounts::{read_credential, AccountBook};
use crate::providers::auth::accounts::{
  accounts_of, entry_of, keeps_accounts, with_account, with_credential, Account,
};
use crate::providers::auth::resolve_config_value::resolve_config_value;
use crate::providers::auth::{
  edit_storage_data, parse_storage_data, AuthStorageBackend, FileAuthStorageBackend,
};

pub(super) fn thrown(message: String) -> Thrown {
  ErrorObject::new(message).thrown()
}

fn check_abort(signal: Option<&AbortSignal>) -> Result<(), Thrown> {
  signal.map_or(Ok(()), AbortSignal::throw_if_aborted)
}

#[derive(Debug, thiserror::Error)]
pub(super) enum AuthDocumentError {
  #[error("Failed to read {0:#}")]
  Read(#[source] anyhow::Error),
  #[error("Failed to parse the document: {0:#}")]
  Parse(#[source] anyhow::Error),
  #[error("{0:#}")]
  Update(#[source] anyhow::Error),
  #[error("the locked update did not run")]
  UpdateNotRun,
}

#[derive(Debug, thiserror::Error)]
pub(super) enum AuthJsonError {
  #[error("auth.json: {0}")]
  Document(#[from] AuthDocumentError),
  #[error("Invalid auth.json credential for provider \"{provider}\"")]
  InvalidCredential { provider: String },
  #[error("Invalid auth.json credential for provider \"{provider}\": {source}")]
  InvalidCredentialField {
    provider: String,
    #[source]
    source: serde_json::Error,
  },
  #[error("{0}")]
  Serialize(#[source] serde_json::Error),
  #[error("file access task stopped: {0}")]
  TaskStopped(#[source] tokio::task::JoinError),
}

impl From<AuthJsonError> for Thrown {
  fn from(error: AuthJsonError) -> Self {
    thrown(error.to_string())
  }
}

pub(super) async fn blocking<T, F>(task: F) -> Result<T, Thrown>
where
  T: Send + 'static,
  F: FnOnce() -> Result<T, AuthJsonError> + Send + 'static,
{
  match tokio::task::spawn_blocking(task).await {
    Ok(result) => result.map_err(Thrown::from),
    Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
    Err(error) => Err(AuthJsonError::TaskStopped(error).into()),
  }
}

fn read_document(
  backend: &FileAuthStorageBackend,
) -> Result<Map<String, Value>, AuthDocumentError> {
  let content = backend.read().map_err(AuthDocumentError::Read)?;
  parse_storage_data(content.as_deref())
    .map(|data| data.0)
    .map_err(AuthDocumentError::Parse)
}

fn update_document<T>(
  backend: &FileAuthStorageBackend,
  mut update: impl FnMut(&Map<String, Value>) -> (Option<config::Edit<String, Value>>, T),
) -> Result<T, AuthDocumentError> {
  let mut outcome = None;
  backend
    .with_lock(&mut |current| {
      let data = edit_storage_data(current.as_deref(), |data| {
        let (edit, value) = update(&data.0);
        outcome = Some(value);
        edit
      })?;
      let content = data
        .map(|data| serde_json::to_string_pretty(&data.0))
        .transpose()?;
      Ok(((), content))
    })
    .map_err(AuthDocumentError::Update)?;
  outcome.ok_or(AuthDocumentError::UpdateNotRun)
}

enum Binding {
  Account(Arc<str>),
  Model {
    model: Arc<str>,
    identity: OnceLock<Option<Arc<str>>>,
  },
}

type Discovery = tokio::sync::OnceCell<Result<Map<String, Value>, Thrown>>;

#[derive(Clone)]
pub(super) struct AuthJsonCredentialStore {
  shared: Arc<Shared>,
  binding: Option<Arc<Binding>>,
  discovery: Option<Arc<Discovery>>,
}

struct Shared {
  book: Arc<AccountBook>,
  chains: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl AuthJsonCredentialStore {
  pub(super) fn new(book: Arc<AccountBook>) -> Self {
    Self {
      shared: Arc::new(Shared {
        book,
        chains: Mutex::new(HashMap::new()),
      }),
      binding: None,
      discovery: None,
    }
  }

  pub(super) fn for_account(book: Arc<AccountBook>, identity: Arc<str>) -> Self {
    Self {
      binding: Some(Arc::new(Binding::Account(identity))),
      ..Self::new(book)
    }
  }

  fn chain(&self, provider_id: &str) -> Arc<tokio::sync::Mutex<()>> {
    Arc::clone(
      self
        .shared
        .chains
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(provider_id.to_owned())
        .or_default(),
    )
  }

  async fn document(&self) -> Result<Map<String, Value>, Thrown> {
    let backend = Arc::clone(self.shared.book.backend());
    blocking(move || Ok(read_document(&backend)?)).await
  }

  fn credential(&self, provider: &str, entry: Option<&Value>) -> Option<(String, Value)> {
    let book = &self.shared.book;
    let Some(binding) = self.binding.as_deref() else {
      return read_credential(book, provider, entry?)
        .map(|(identity, credential)| (identity, Value::Object(credential)));
    };
    let accounts = entry.map_or_default(|entry| accounts_of(provider, entry));
    let identity = match binding {
      Binding::Account(identity) => identity,
      Binding::Model { model, identity } => {
        if provider != KnownProvider::OpenAICodex.as_str() {
          return None;
        }
        identity
          .get_or_init(|| {
            book
              .for_model(provider, model, &accounts)
              .map(|account| Arc::from(account.identity.as_str()))
          })
          .as_ref()?
      }
    };
    accounts
      .into_iter()
      .find(|account| account.identity == identity.as_ref())
      .map(|account| (account.identity, Value::Object(account.credential)))
  }
}

fn entry_with(provider_id: &str, entry: Option<&Value>, identity: &str, next: Value) -> Value {
  let object = match next {
    Value::Object(object) if keeps_accounts(provider_id) => object,
    other => return other,
  };
  let accounts = entry.map_or_default(|entry| accounts_of(provider_id, entry));
  if accounts.iter().any(|account| account.identity == identity) {
    entry_of(&with_credential(accounts, identity, object))
  } else {
    entry_of(&with_account(accounts, Account::new(provider_id, object)))
  }
}

fn invalid_credential(provider_id: &str) -> AuthJsonError {
  AuthJsonError::InvalidCredential {
    provider: provider_id.to_owned(),
  }
}

fn stored_credential(
  provider_id: &str,
  value: &Value,
) -> Result<Option<Credential>, AuthJsonError> {
  let Some(object) = value.as_object() else {
    return Err(invalid_credential(provider_id));
  };
  match stored_type(value) {
    Some(StoredType::ApiKey) => {
      let key = object
        .get("key")
        .map(|value| -> Result<_, AuthJsonError> {
          let Some(key) = value.as_str() else {
            return Err(invalid_credential(provider_id));
          };
          Ok(key.to_owned())
        })
        .transpose()?;
      let env: Option<ProviderEnv> = object
        .get("env")
        .map(|value| -> Result<_, AuthJsonError> {
          let Some(entries) = value.as_object() else {
            return Err(invalid_credential(provider_id));
          };
          entries
            .iter()
            .map(|(name, value)| {
              value
                .as_str()
                .map(|value| (name.clone(), value.to_owned()))
                .ok_or_else(|| invalid_credential(provider_id))
            })
            .collect::<Result<ProviderEnv, _>>()
        })
        .transpose()?;
      Ok(Some(Credential::ApiKey(ApiKeyCredential {
        kind: ApiKeyType::ApiKey,
        key,
        env,
      })))
    }
    Some(StoredType::OAuth) => OAuthCredential::deserialize(value)
      .map(|credential| Some(Credential::OAuth(credential)))
      .map_err(|source| AuthJsonError::InvalidCredentialField {
        provider: provider_id.to_owned(),
        source,
      }),
    None => Ok(None),
  }
}

#[derive(Clone, Copy)]
enum StoredType {
  ApiKey,
  OAuth,
}

const STORED_TYPES: [(&str, StoredType); 2] = [
  ("api_key", StoredType::ApiKey),
  ("oauth", StoredType::OAuth),
];

fn stored_type(entry: &Value) -> Option<StoredType> {
  let kind = entry.get("type").and_then(Value::as_str)?;
  STORED_TYPES
    .iter()
    .find(|(name, _)| *name == kind)
    .map(|(_, stored)| *stored)
}

fn resolve_stored_credential(credential: Credential) -> Credential {
  let Credential::ApiKey(mut credential) = credential else {
    return credential;
  };
  credential.key = credential.key.as_deref().and_then(resolve_config_value);
  Credential::ApiKey(credential)
}

fn credential_entry(credential: &Credential) -> Result<Value, AuthJsonError> {
  match credential {
    Credential::OAuth(credential) => {
      serde_json::to_value(credential).map_err(AuthJsonError::Serialize)
    }
    Credential::ApiKey(credential) => {
      let mut entry = Map::new();
      entry.insert("type".to_owned(), Value::String("api_key".to_owned()));
      if let Some(key) = &credential.key {
        entry.insert("key".to_owned(), Value::String(key.clone()));
      }
      if let Some(env) = credential.env.as_ref().filter(|env| !env.is_empty()) {
        entry.insert(
          "env".to_owned(),
          serde_json::to_value(env).map_err(AuthJsonError::Serialize)?,
        );
      }
      Ok(Value::Object(entry))
    }
  }
}

impl CredentialStore for AuthJsonCredentialStore {
  fn for_discovery(&self) -> Option<Arc<dyn CredentialStore>> {
    Some(Arc::new(Self {
      discovery: Some(Arc::new(Discovery::new())),
      ..self.clone()
    }))
  }

  fn for_request(&self, model: &Model) -> Option<Arc<dyn CredentialStore>> {
    if self.binding.is_some() || model.provider.as_str() != KnownProvider::OpenAICodex.as_str() {
      return None;
    }
    Some(Arc::new(Self {
      shared: Arc::clone(&self.shared),
      binding: Some(Arc::new(Binding::Model {
        model: Arc::clone(&model.id),
        identity: OnceLock::new(),
      })),
      discovery: None,
    }))
  }

  fn account(&self) -> Option<Arc<str>> {
    match self.binding.as_deref()? {
      Binding::Account(identity) => Some(Arc::clone(identity)),
      Binding::Model { identity, .. } => identity.get()?.clone(),
    }
  }

  fn read<'a>(
    &'a self,
    provider_id: &'a str,
    options: AuthOperationOptions,
  ) -> BoxFuture<'a, Result<Option<Credential>, Thrown>> {
    Box::pin(async move {
      check_abort(options.signal.as_ref())?;
      let fresh;
      let document = if let Some(snapshot) = &self.discovery {
        snapshot
          .get_or_init(|| self.document())
          .await
          .as_ref()
          .map_err(Arc::clone)?
      } else {
        fresh = self.document().await?;
        &fresh
      };
      check_abort(options.signal.as_ref())?;
      let Some((_, entry)) = self.credential(provider_id, document.get(provider_id)) else {
        return Ok(None);
      };
      let Some(credential) = stored_credential(provider_id, &entry)? else {
        return Ok(None);
      };
      blocking(move || Ok(Some(resolve_stored_credential(credential)))).await
    })
  }

  fn list(
    &self,
    options: AuthOperationOptions,
  ) -> BoxFuture<'_, Result<Vec<CredentialInfo>, Thrown>> {
    Box::pin(async move {
      check_abort(options.signal.as_ref())?;
      let document = self.document().await?;
      check_abort(options.signal.as_ref())?;
      Ok(
        document
          .iter()
          .filter_map(|(provider_id, entry)| {
            let (_, entry) = self.credential(provider_id, Some(entry))?;
            let kind = [AuthType::ApiKey, AuthType::OAuth][stored_type(&entry)? as usize];
            Some(CredentialInfo {
              provider_id: provider_id.clone(),
              kind,
            })
          })
          .collect(),
      )
    })
  }

  fn modify<'a>(
    &'a self,
    provider_id: &'a str,
    f: ModifyFn,
    options: AuthOperationOptions,
  ) -> BoxFuture<'a, Result<Option<Credential>, Thrown>> {
    let signal = operation_signal(options.signal);
    let chain = self.chain(provider_id);
    let store = self.clone();
    let id = provider_id.to_owned();
    let task_signal = signal.clone();
    let task = async move {
      let _turn = chain.lock_owned().await;
      task_signal.throw_if_aborted()?;
      let lock_backend = Arc::clone(store.shared.book.backend());
      let _refresh = blocking(move || {
        lock_backend
          .refresh_lock()
          .map_err(|error| AuthJsonError::Document(AuthDocumentError::Update(error)))
      })
      .await?;
      task_signal.throw_if_aborted()?;
      let document = store.document().await?;
      let previous = store.credential(&id, document.get(&id));
      if store.binding.is_some() && previous.is_none() {
        return Ok(None);
      }
      let current = previous
        .as_ref()
        .map(|(_, entry)| stored_credential(&id, entry))
        .transpose()?
        .flatten();
      let Some(next) = f(current.clone()).await? else {
        return Ok(current);
      };
      task_signal.throw_if_aborted()?;
      let entry = credential_entry(&next)?;
      if previous
        .as_ref()
        .is_some_and(|(_, stored)| *stored == entry)
      {
        return Ok(Some(next));
      }
      let write_id = id.clone();
      let concurrent = blocking(move || {
        Ok(update_document(store.shared.book.backend(), |document| {
          let now = store.credential(&write_id, document.get(&write_id));
          let unchanged =
            now.as_ref().map(|(_, entry)| entry) == previous.as_ref().map(|(_, entry)| entry);
          if !unchanged {
            return (None, Some(now.map(|(_, entry)| entry)));
          }
          let identity = previous
            .as_ref()
            .map_or_default(|(identity, _)| identity.as_str());
          let written = entry_with(&write_id, document.get(&write_id), identity, entry.clone());
          (Some(config::Edit::Set(write_id.clone(), written)), None)
        })?)
      })
      .await?;
      concurrent.map_or(Ok(Some(next)), |entry| {
        entry.map_or(Ok(None), |entry| {
          stored_credential(&id, &entry).map_err(Thrown::from)
        })
      })
    };
    Box::pin(async move { race_with_abort_signal(task, &signal).await })
  }

  fn delete<'a>(
    &'a self,
    provider_id: &'a str,
    options: AuthOperationOptions,
  ) -> BoxFuture<'a, Result<(), Thrown>> {
    let signal = operation_signal(options.signal);
    let chain = self.chain(provider_id);
    let store = self.clone();
    let id = provider_id.to_owned();
    let task_signal = signal.clone();
    let task = async move {
      let _turn = chain.lock_owned().await;
      task_signal.throw_if_aborted()?;
      blocking(move || {
        Ok(update_document(store.shared.book.backend(), |document| {
          let Some(entry) = document.get(&id) else {
            return (None, ());
          };
          let Some((identity, _)) = store.credential(&id, Some(entry)) else {
            let edit = store
              .binding
              .is_none()
              .then(|| config::Edit::Delete(id.clone()));
            return (edit, ());
          };
          let rest: Vec<Account> = accounts_of(&id, entry)
            .into_iter()
            .filter(|account| account.identity != identity)
            .collect();
          let edit = if keeps_accounts(&id) && !rest.is_empty() {
            config::Edit::Set(id.clone(), entry_of(&rest))
          } else {
            config::Edit::Delete(id.clone())
          };
          (Some(edit), ())
        })?)
      })
      .await
    };
    Box::pin(async move { race_with_abort_signal(task, &signal).await })
  }
}

#[cfg(test)]
#[path = "stores_tests.rs"]
mod tests;
