use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_ai::auth::{
  ApiKeyCredential, ApiKeyType, AuthOperationOptions, AuthType, Credential, CredentialInfo,
  CredentialStore, ModifyFn, OAuthCredential,
};
use eukhe_ai::utils::abort::{operation_signal, race_with_abort_signal};
use eukhe_ai::utils::diagnostics::{ErrorObject, Thrown};
use eukhe_bend::rules::config;
use eukhe_chord::context::AbortSignal;
use eukhe_types::pi_ai::ProviderEnv;
use futures::future::BoxFuture;
use serde::Deserialize;
use serde_json::{Map, Value};

use super::accounts::{read_credential, AccountBook};
use crate::auth::accounts::{
  accounts_of, entry_of, keeps_accounts, with_account, with_credential, Account,
};
use crate::auth::resolve_config_value::resolve_config_value;
use crate::auth::{
  edit_storage_data, parse_storage_data, AuthStorageBackend, FileAuthStorageBackend,
};

pub(super) fn thrown(message: String) -> Thrown {
  ErrorObject::new(message).thrown()
}

/// The abort check every store operation makes: an absent signal never
/// aborts; an aborted one throws its reason.
fn check_abort(signal: Option<&AbortSignal>) -> Result<(), Thrown> {
  signal.map_or(Ok(()), AbortSignal::throw_if_aborted)
}

/// Why the `auth.json` document could not be read or updated.
#[derive(Debug, thiserror::Error)]
pub(super) enum AuthDocumentError {
  /// The document could not be read (the whole cause chain renders).
  #[error("Failed to read {0:#}")]
  Read(#[source] anyhow::Error),
  /// The document is not a JSON object document.
  #[error("Failed to parse the document: {0:#}")]
  Parse(#[source] anyhow::Error),
  /// The locked read-modify-write failed.
  #[error("{0:#}")]
  Update(#[source] anyhow::Error),
  /// The lock ran without running the update.
  #[error("the locked update did not run")]
  UpdateNotRun,
}

/// Why the `auth.json` credential store failed. pi-ai's store contract
/// throws a JS-shaped error: the [`Thrown`] conversion renders this text
/// once, as the error object's message.
#[derive(Debug, thiserror::Error)]
pub(super) enum AuthJsonError {
  #[error("auth.json: {0}")]
  Document(#[from] AuthDocumentError),
  /// A stored entry does not have the credential shape.
  #[error("Invalid auth.json credential for provider \"{provider}\"")]
  InvalidCredential { provider: String },
  /// A stored entry's field does not decode.
  #[error("Invalid auth.json credential for provider \"{provider}\": {source}")]
  InvalidCredentialField {
    provider: String,
    #[source]
    source: serde_json::Error,
  },
  /// A credential did not serialize into its entry.
  #[error("{0}")]
  Serialize(#[source] serde_json::Error),
  /// The blocking file task was cancelled.
  #[error("file access task stopped: {0}")]
  TaskStopped(#[source] tokio::task::JoinError),
}

impl From<AuthJsonError> for Thrown {
  fn from(error: AuthJsonError) -> Self {
    thrown(error.to_string())
  }
}

/// Runs eukhe's synchronous file protocol (and `!command` key resolution)
/// off the async workers.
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

/// The parsed JSON object document behind `backend` (`{}` when empty).
fn read_document(
  backend: &FileAuthStorageBackend,
) -> Result<Map<String, Value>, AuthDocumentError> {
  let content = backend.read().map_err(AuthDocumentError::Read)?;
  parse_storage_data(content.as_deref())
    .map(|data| data.0)
    .map_err(AuthDocumentError::Parse)
}

/// Locked read-modify-write of the document. `update` sees the parsed
/// document (an empty one when the file is missing or does not parse) and
/// returns the edit of one entry it makes, if any; the compiled core
/// decides what to write ([`edit_storage_data`]).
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

/// pi-ai [`CredentialStore`] over eukhe's `auth.json`, for one session: a
/// provider's credential is the account the session sticks to
/// ([`AccountBook`]), else its first. Writes are serialized per provider
/// in-process; the file protocol serializes them across processes.
pub(super) struct AuthJsonCredentialStore {
  book: Arc<AccountBook>,
  chains: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl AuthJsonCredentialStore {
  pub(super) fn new(book: Arc<AccountBook>) -> Self {
    Self {
      book,
      chains: Mutex::new(HashMap::new()),
    }
  }

  fn chain(&self, provider_id: &str) -> Arc<tokio::sync::Mutex<()>> {
    Arc::clone(
      self
        .chains
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(provider_id.to_owned())
        .or_default(),
    )
  }

  async fn document(&self) -> Result<Map<String, Value>, Thrown> {
    let backend = Arc::clone(self.book.backend());
    blocking(move || Ok(read_document(&backend)?)).await
  }
}

/// The credential this session reads for `provider_id` from its entry
/// (the pinned account's, else the first account's; an MCP server's own),
/// with the account's identity.
fn session_credential(
  book: &AccountBook,
  provider_id: &str,
  entry: Option<&Value>,
) -> Option<(String, Value)> {
  read_credential(book, provider_id, entry?)
    .map(|(identity, credential)| (identity, Value::Object(credential)))
}

/// The provider's entry with the credential of the account `identity`
/// replaced by `next` (the entry itself for an MCP server; a new account
/// when the provider has none).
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

/// An auth.json entry as a pi-ai credential (format mapping only). `None`
/// for eukhe-only credential types.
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

/// The credential type an auth.json entry stores; `None` for eukhe-only
/// types (`mcp_static_token`, ...) and entries without one.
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

/// eukhe's read-time resolution of a stored credential: the
/// configured-value resolution of the key.
fn resolve_stored_credential(credential: Credential) -> Credential {
  let Credential::ApiKey(mut credential) = credential else {
    return credential;
  };
  credential.key = credential.key.as_deref().and_then(resolve_config_value);
  Credential::ApiKey(credential)
}

/// A pi-ai credential as its auth.json entry.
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
  fn read<'a>(
    &'a self,
    provider_id: &'a str,
    options: AuthOperationOptions,
  ) -> BoxFuture<'a, Result<Option<Credential>, Thrown>> {
    Box::pin(async move {
      check_abort(options.signal.as_ref())?;
      let document = self.document().await?;
      check_abort(options.signal.as_ref())?;
      let Some((_, entry)) = session_credential(&self.book, provider_id, document.get(provider_id))
      else {
        return Ok(None);
      };
      let Some(credential) = stored_credential(provider_id, &entry)? else {
        return Ok(None);
      };
      // A `!command` key runs a process: off the async workers.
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
            let (_, entry) = session_credential(&self.book, provider_id, Some(entry))?;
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
    let book = Arc::clone(&self.book);
    let id = provider_id.to_owned();
    let task_signal = signal.clone();
    let task = async move {
      let _turn = chain.lock_owned().await;
      task_signal.throw_if_aborted()?;
      let lock_backend = Arc::clone(book.backend());
      let _refresh = blocking(move || {
        lock_backend
          .refresh_lock()
          .map_err(|error| AuthJsonError::Document(AuthDocumentError::Update(error)))
      })
      .await?;
      task_signal.throw_if_aborted()?;
      let read_backend = Arc::clone(book.backend());
      let document = blocking(move || Ok(read_document(&read_backend)?)).await?;
      // The account this session reads: a refresh rewrites only it.
      let previous = session_credential(&book, &id, document.get(&id));
      let current = previous
        .as_ref()
        .map(|(_, entry)| stored_credential(&id, entry))
        .transpose()?
        .flatten();
      // `f` (an OAuth refresh: a network round trip) runs outside the
      // document lock, like eukhe's load-then-lock refresh.
      let Some(next) = f(current.clone()).await? else {
        return Ok(current);
      };
      task_signal.throw_if_aborted()?;
      let entry = credential_entry(&next)?;
      // An entry that stays as stored (a failed refresh that keeps
      // the stored login) is not written back.
      if previous
        .as_ref()
        .is_some_and(|(_, stored)| *stored == entry)
      {
        return Ok(Some(next));
      }
      let write_id = id.clone();
      let write_book = Arc::clone(&book);
      let concurrent = blocking(move || {
        Ok(update_document(write_book.backend(), |document| {
          let now = session_credential(&write_book, &write_id, document.get(&write_id));
          let identity = previous
            .as_ref()
            .map_or_default(|(identity, _)| identity.clone());
          let unchanged =
            now.as_ref().map(|(_, entry)| entry) == previous.as_ref().map(|(_, entry)| entry);
          if !unchanged {
            // Another writer changed the account while `f` ran
            // (a peer's refresh): its newer credential stands.
            return (None, Some(now.map(|(_, entry)| entry)));
          }
          let written = entry_with(&write_id, document.get(&write_id), &identity, entry.clone());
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
    let book = Arc::clone(&self.book);
    let id = provider_id.to_owned();
    let task_signal = signal.clone();
    let task = async move {
      let _turn = chain.lock_owned().await;
      task_signal.throw_if_aborted()?;
      blocking(move || {
        Ok(update_document(book.backend(), |document| {
          // The session's account goes; the entry goes with its
          // last account.
          let Some(entry) = document.get(&id) else {
            return (None, ());
          };
          let Some((identity, _)) = session_credential(&book, &id, Some(entry)) else {
            return (Some(config::Edit::Delete(id.clone())), ());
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
