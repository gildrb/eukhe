use serde_json::json;

use super::*;

fn book_with(document: &Value) -> (tempfile::TempDir, AccountBook) {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("auth.json");
  std::fs::write(&path, document.to_string()).unwrap();
  (dir, AccountBook::new(path))
}

fn two_keys() -> Value {
  json!({ "p": { "accounts": [
            { "type": "api_key", "key": "sk-aaaa-111111", "identity": "key ...111111" },
            { "type": "api_key", "key": "sk-bbbb-222222", "identity": "key ...222222" },
        ] } })
}

fn step(book: &AccountBook, failure: AccountFailure, now: u64, cap: u64, waits: u64) -> String {
  let step = book.step("p", &mut AccountRoute::default(), failure, now, cap, waits);
  match step {
    Some(AccountStep::Go {
      identity,
      delay_ms: 0,
      ..
    }) => format!("use {identity}"),
    Some(AccountStep::Go {
      identity, delay_ms, ..
    }) => {
      format!("hold {identity} {}", now + delay_ms)
    }
    Some(AccountStep::Quota { until_ms }) => format!("quota {until_ms}"),
    Some(AccountStep::Login) => "login".to_owned(),
    None => "none".to_owned(),
  }
}

#[test]
fn refresh_keeps_only_an_unambiguous_exact_login_identity() {
  let credential =
    OAuthCredential::new("rotated", "opaque", 42.0).with_extra("accountId", json!("org"));
  let login = |identity: &str, refresh: &str| {
    json!({
      "type": "oauth", "access": "opaque", "refresh": refresh, "expires": 42,
      "accountId": "org", "identity": identity
    })
  };
  let (_dir, book) = book_with(&json!({
    "openai-codex": { "accounts": [
      login("other@example.org [org]", "different"),
      login("owner@example.org [org]", "rotated")
    ] },
    "ambiguous": { "accounts": [
      login("first", "rotated"), login("second", "rotated")
    ] }
  }));
  book.pin("openai-codex", "other@example.org [org]");
  assert_eq!(
    book.oauth_identity("openai-codex", &credential),
    "owner@example.org [org]"
  );
  assert_eq!(book.oauth_identity("ambiguous", &credential), "[org]");
  assert_eq!(book.oauth_identity("missing", &credential), "[org]");
}

/// A session sticks to the account it first picked; a limit on it
/// moves the session's request to its sibling, and the limit is stored
/// for every session.
#[test]
fn a_session_keeps_its_account_until_it_fails() {
  let (dir, book) = book_with(&two_keys());
  book.stick("p", &book.accounts("p"), 10);
  let first = book.pinned("p");
  book.pin("p", "key ...222222");
  book.stick("p", &book.accounts("p"), 10);
  let kept = book.pinned("p");
  let step = step(&book, AccountFailure::Limit { until_ms: 500 }, 10, 25, 1);
  let stored: Value =
    serde_json::from_str(&std::fs::read_to_string(dir.path().join("auth.json")).unwrap()).unwrap();
  assert_eq!(
    (
      first,
      kept,
      step,
      stored["p"]["accounts"][1]["limitedUntil"].clone()
    ),
    (
      Some("key ...111111".to_owned()),
      Some("key ...222222".to_owned()),
      "use key ...111111".to_owned(),
      json!(500)
    )
  );
}

/// Every account limited: a reset within the wait holds for it; past
/// the wait the request goes to the model fallback with the earliest
/// reset (and the session sticks to that account); dead logins leave
/// none; one account switches nothing.
#[test]
fn every_account_failing_waits_or_hands_on() {
  let (_dir, book) = book_with(&two_keys());
  book.pin("p", "key ...111111");
  let first = step(&book, AccountFailure::Limit { until_ms: 30 }, 10, 25, 1);
  book.pin("p", "key ...222222");
  let held = step(&book, AccountFailure::Limit { until_ms: 40 }, 10, 25, 1);
  let handed = step(&book, AccountFailure::Limit { until_ms: 40 }, 10, 5, 1);
  let stuck = book.pinned("p");
  let (_dir2, dead) = book_with(&two_keys());
  dead.pin("p", "key ...111111");
  let one_dead = step(&dead, AccountFailure::Login, 10, 25, 1);
  dead.pin("p", "key ...222222");
  let both_dead = step(&dead, AccountFailure::Login, 10, 25, 1);
  let (_dir3, single) = book_with(&json!({ "p": { "type": "api_key", "key": "k" } }));
  let alone = step(&single, AccountFailure::Login, 10, 25, 1);
  assert_eq!(
    ([first, held, handed, one_dead, both_dead, alone], stuck),
    (
      [
        "use key ...222222",
        "hold key ...111111 30",
        "quota 30",
        "use key ...222222",
        "login",
        "none"
      ]
      .map(str::to_owned),
      Some("key ...111111".to_owned())
    )
  );
}

#[test]
fn expired_resets_exhaust_each_login_before_handing_off() {
  let (_dir, book) = book_with(&two_keys());
  let mut route = AccountRoute::default();
  let expired = AccountFailure::Limit { until_ms: 10 };
  let first = book.step("p", &mut route, expired, 10, 0, 0);
  let Some(AccountStep::Go { identity, .. }) = first else {
    panic!("the other login must get its own attempt");
  };
  assert_eq!(identity.as_ref(), "key ...222222");
  route.account = RequestAccount::Stored(identity);
  assert!(matches!(
    book.step("p", &mut route, expired, 11, 0, 0),
    Some(AccountStep::Quota { .. })
  ));
}
