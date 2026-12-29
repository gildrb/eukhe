use eukhe_ai::auth::oauth::oauth_identity;
use eukhe_ai::auth::OAuthCredential;
use serde_json::{Map, Value};

#[derive(serde::Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum CredentialKind {
  Oauth,
  ApiKey,
  #[serde(other)]
  Other,
}

fn credential_kind(credential: &Map<String, Value>) -> Option<CredentialKind> {
  credential
    .get("type")
    .and_then(|kind| <CredentialKind as serde::Deserialize>::deserialize(kind).ok())
}

const ACCOUNTS: &str = "accounts";
const IDENTITY: &str = "identity";
const LIMITED_UNTIL: &str = "limitedUntil";
const MCP_PREFIX: &str = "mcp:";

#[derive(Debug, Clone, PartialEq)]
pub struct Account {
  pub identity: String,
  pub limited_until_ms: Option<u64>,
  pub credential: Map<String, Value>,
}

impl Account {
  #[must_use]
  pub fn new(provider: &str, credential: Map<String, Value>) -> Self {
    Self {
      identity: identity_of(provider, &credential),
      limited_until_ms: None,
      credential,
    }
  }

  #[must_use]
  pub fn label(&self, place: usize) -> String {
    if self.identity.is_empty() {
      format!("account {place}")
    } else {
      self.identity.clone()
    }
  }

  fn entry(&self) -> Value {
    let mut entry = self.credential.clone();
    if !self.identity.is_empty() {
      entry.insert(IDENTITY.to_owned(), Value::String(self.identity.clone()));
    }
    if let Some(until) = self.limited_until_ms {
      entry.insert(LIMITED_UNTIL.to_owned(), Value::from(until));
    }
    Value::Object(entry)
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountSelector {
  Place(usize),
  Identity(String),
}

impl AccountSelector {
  #[must_use]
  pub fn parse(text: &str) -> Self {
    if let Ok(place) = text.trim().parse::<usize>() {
      Self::Place(place)
    } else {
      Self::Identity(text.trim().to_owned())
    }
  }

  #[must_use]
  pub fn index(&self, accounts: &[Account]) -> Option<usize> {
    match self {
      Self::Place(place) => place.checked_sub(1).filter(|at| *at < accounts.len()),
      Self::Identity(identity) => accounts
        .iter()
        .position(|account| account.identity == *identity),
    }
  }
}

#[must_use]
pub fn identity_of(provider: &str, credential: &Map<String, Value>) -> String {
  match credential_kind(credential) {
    Some(CredentialKind::Oauth) => <OAuthCredential as serde::Deserialize>::deserialize(credential)
      .map_or_default(|credential| oauth_identity(provider, &credential)),
    Some(CredentialKind::ApiKey) => credential
      .get("key")
      .and_then(Value::as_str)
      .map_or_default(key_identity),
    Some(CredentialKind::Other) | None => String::new(),
  }
}

fn key_identity(key: &str) -> String {
  let chars: Vec<char> = key.chars().collect();
  if chars.len() <= 11 {
    "key".to_owned()
  } else {
    format!(
      "key ...{}",
      chars[chars.len() - 6..].iter().collect::<String>()
    )
  }
}

#[must_use]
pub fn accounts_of(provider: &str, entry: &Value) -> Vec<Account> {
  let Some(object) = entry.as_object() else {
    return Vec::new();
  };
  match object.get(ACCOUNTS) {
    Some(Value::Array(accounts)) => accounts
      .iter()
      .filter_map(Value::as_object)
      .map(|account| {
        let mut credential = account.clone();
        let identity = credential.remove(IDENTITY);
        let limited = credential.remove(LIMITED_UNTIL);
        Account {
          identity: identity
            .and_then(|identity| {
              if let Value::String(identity) = identity {
                Some(identity)
              } else {
                None
              }
            })
            .unwrap_or_else(|| identity_of(provider, &credential)),
          limited_until_ms: limited.as_ref().and_then(Value::as_u64),
          credential,
        }
      })
      .collect(),
    None if object.contains_key("type") => vec![Account::new(provider, object.clone())],
    Some(_) | None => Vec::new(),
  }
}

#[must_use]
pub fn entry_of(accounts: &[Account]) -> Value {
  let mut entry = Map::new();
  entry.insert(
    ACCOUNTS.to_owned(),
    Value::Array(accounts.iter().map(Account::entry).collect()),
  );
  Value::Object(entry)
}

#[must_use]
pub fn with_account(mut accounts: Vec<Account>, account: Account) -> Vec<Account> {
  if let Some(at) = accounts
    .iter()
    .position(|known| known.identity == account.identity)
  {
    accounts[at] = account;
  } else {
    accounts.push(account);
  }
  accounts
}

#[must_use]
pub fn with_credential(
  mut accounts: Vec<Account>,
  identity: &str,
  credential: Map<String, Value>,
) -> Vec<Account> {
  if let Some(account) = accounts
    .iter_mut()
    .find(|account| account.identity == identity)
  {
    account.credential = credential;
  }
  accounts
}

#[must_use]
pub fn with_limit(mut accounts: Vec<Account>, identity: &str, until_ms: u64) -> Vec<Account> {
  if let Some(account) = accounts
    .iter_mut()
    .find(|account| account.identity == identity)
  {
    account.limited_until_ms = Some(until_ms);
  }
  accounts
}

#[must_use]
pub fn migrated_entries(document: &Map<String, Value>) -> Vec<(String, Value)> {
  document
    .iter()
    .filter(|(provider, _)| !provider.starts_with(MCP_PREFIX))
    .filter_map(|(provider, entry)| {
      let object = entry.as_object()?;
      match credential_kind(object) {
        Some(CredentialKind::ApiKey | CredentialKind::Oauth) if !object.contains_key(ACCOUNTS) => {
          Some((provider.clone(), entry_of(&accounts_of(provider, entry))))
        }
        Some(CredentialKind::ApiKey | CredentialKind::Oauth | CredentialKind::Other) | None => None,
      }
    })
    .collect()
}

#[must_use]
pub fn keeps_accounts(provider: &str) -> bool {
  !provider.starts_with(MCP_PREFIX)
}

#[cfg(test)]
#[path = "accounts_tests.rs"]
mod tests;
