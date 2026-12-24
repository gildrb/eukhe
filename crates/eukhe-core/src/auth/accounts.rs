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
    match text.trim().parse::<usize>() {
      Ok(place) => Self::Place(place),
      Err(_) => Self::Identity(text.trim().to_owned()),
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
  match chars.len() {
    0..=11 => "key".to_owned(),
    n => format!("key ...{}", chars[n - 6..].iter().collect::<String>()),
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
          identity: match identity {
            Some(Value::String(identity)) => identity,
            Some(_) | None => identity_of(provider, &credential),
          },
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
  match accounts
    .iter()
    .position(|known| known.identity == account.identity)
  {
    Some(at) => accounts[at] = account,
    None => accounts.push(account),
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
mod tests {
  use serde_json::json;

  use super::*;

  fn object(value: Value) -> Map<String, Value> {
    let Value::Object(object) = value else {
      panic!("the test value is not an object");
    };
    object
  }

  #[test]
  fn a_single_credential_entry_is_one_account() {
    let document = object(json!({
        "openai": { "type": "api_key", "key": "sk-openai-123456" },
        "mcp:linear": { "type": "mcp_static_token", "bearer": "b" },
        "zai": { "accounts": [ { "type": "api_key", "key": "k", "identity": "key" } ] },
    }));
    assert_eq!(
      migrated_entries(&document),
      vec![(
        "openai".to_owned(),
        json!({ "accounts": [
                    { "type": "api_key", "key": "sk-openai-123456", "identity": "key ...123456" }
                ] })
      )]
    );
    assert_eq!(
      accounts_of("openai", &document["openai"]),
      vec![Account {
        identity: "key ...123456".to_owned(),
        limited_until_ms: None,
        credential: object(json!({ "type": "api_key", "key": "sk-openai-123456" })),
      }]
    );
  }

  #[test]
  fn a_login_adds_or_replaces_by_identity() {
    let key = |key: &str| object(json!({ "type": "api_key", "key": key }));
    let first = Account::new("p", key("sk-aaaa-111111"));
    let second = Account::new("p", key("sk-bbbb-222222"));
    let accounts = with_account(vec![first], second);
    let again = with_account(accounts.clone(), Account::new("p", key("sk-cccc-111111")));
    let limited = with_limit(again.clone(), "key ...222222", 99);
    let refreshed = with_credential(limited.clone(), "key ...111111", key("sk-dddd-111111"));
    assert_eq!(
      [
        accounts.len(),
        again.len(),
        usize::from(again[0].credential == key("sk-cccc-111111")),
        usize::from(limited[1].limited_until_ms == Some(99)),
        usize::from(refreshed[0].credential == key("sk-dddd-111111")),
      ],
      [2, 2, 1, 1, 1]
    );
    assert_eq!(
      accounts_of("p", &entry_of(&limited)),
      limited,
      "the entry round-trips"
    );
  }

  #[test]
  fn a_selector_names_one_account() {
    let accounts = vec![
      Account::new(
        "p",
        object(json!({ "type": "api_key", "key": "sk-aaaa-111111" })),
      ),
      Account::new(
        "p",
        object(json!({ "type": "api_key", "key": "sk-bbbb-222222" })),
      ),
    ];
    assert_eq!(
      [
        AccountSelector::parse("2").index(&accounts),
        AccountSelector::parse("0").index(&accounts),
        AccountSelector::parse("3").index(&accounts),
        AccountSelector::parse("key ...111111").index(&accounts),
        AccountSelector::parse("nobody").index(&accounts),
      ],
      [Some(1), None, None, Some(0), None]
    );
  }
}
