use eukhe_core::providers::auth::AuthCredential;
use eukhe_platform::LocalTime;

use super::*;

/// An agent dir holding three fake API-key accounts of `openai`.
fn three_openai_keys() -> tempfile::TempDir {
  let dir = tempfile::tempdir().expect("temp dir");
  let mut auth = AuthStorage::create(dir.path());
  for key in ["sk-fake-111111", "sk-fake-222222", "sk-fake-333333"] {
    auth
      .add_account(
        "openai",
        AuthCredential::ApiKey {
          key: key.to_owned(),
        },
        "",
      )
      .expect("the fake account is stored");
  }
  dir
}

fn identities(agent_dir: &Path) -> Vec<String> {
  AuthStorage::create(agent_dir)
    .get_all()
    .accounts("openai")
    .into_iter()
    .map(|account| account.identity)
    .collect()
}

/// A place removes that account only; the others keep their order. No
/// account named among several, and a name no account has, list them.
#[test]
fn logout_with_a_place_removes_only_that_account() {
  let dir = three_openai_keys();
  let unnamed = logout(dir.path(), "openai", None);
  let removed = logout(dir.path(), "openai", Some("2"));
  let missing = logout(dir.path(), "openai", Some("9"));
  assert_eq!(
    (unnamed, removed, missing, identities(dir.path())),
    (
      ProviderAuthOutcome::Error(
        "openai has 3 accounts: 1. key ...111111, 2. key ...222222, \
                     3. key ...333333. Name one by its number or identity."
          .to_owned()
      ),
      ProviderAuthOutcome::Status("Removed key ...222222 from openai (2 left).".to_owned()),
      ProviderAuthOutcome::Error(
        "openai has no account 9. Its accounts: 1. key ...111111, \
                     2. key ...333333."
          .to_owned()
      ),
      vec!["key ...111111".to_owned(), "key ...333333".to_owned()],
    )
  );
}

/// Sat 2026-07-25 17:20:00 UTC.
const NOW: u64 = 1_785_000_000_000;
const HOUR: u64 = 3_600_000;

/// The test zone: UTC, every instant read as 18:20.
const AT: LocalTime = LocalTime {
  year: 2026,
  month: 7,
  day: 25,
  hour: 18,
  minute: 20,
  second: 0,
  millisecond: 0,
  offset_seconds: 0,
};

/// The rows carry each label and a limit only while it lasts; the JSON
/// keeps the stored reset.
#[test]
fn the_listing_shows_a_lasting_limit() {
  let key = |key: &str, limited_until_ms: Option<u64>| Account {
    identity: format!("key ...{key}"),
    limited_until_ms,
    credential: serde_json::Map::new(),
  };
  let stored = vec![(
    "openai".to_owned(),
    vec![
      key("111111", Some(NOW - HOUR)),
      key("222222", Some(NOW + HOUR)),
    ],
  )];
  assert_eq!(
    (listing(&stored, NOW, &|_| Some(AT)), listing_json(&stored)),
    (
      vec![ProviderAccounts {
        provider: "openai".to_owned(),
        accounts: vec![
          AccountRow {
            identity: "key ...111111".to_owned(),
            label: "key ...111111".to_owned(),
            limited_until: None,
          },
          AccountRow {
            identity: "key ...222222".to_owned(),
            label: "key ...222222".to_owned(),
            limited_until: Some("18:20".to_owned()),
          },
        ],
      }],
      json!({ "providers": [ { "provider": "openai", "accounts": [
                    { "place": 1, "identity": "key ...111111", "limitedUntilMs": NOW - HOUR },
                    { "place": 2, "identity": "key ...222222", "limitedUntilMs": NOW + HOUR },
                ] } ] }),
    )
  );
}
