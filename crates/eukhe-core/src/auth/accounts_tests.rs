use serde_json::json;

use super::*;

fn object(value: Value) -> Map<String, Value> {
  let Value::Object(object) = value else {
    panic!("the test value is not an object");
  };
  object
}

/// An entry written before accounts reads as one account and migrates
/// to a one-account list; an MCP entry and an account list stay.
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

/// A login as a known account replaces it in place; a new one comes
/// last; a limit and a refresh touch only their account.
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

/// A place counts from 1; an identity names its account.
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
