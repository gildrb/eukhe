use super::*;

#[test]
fn credential_wire_shapes() {
  let api_key: AuthCredential =
    serde_json::from_value(serde_json::json!({ "type": "api_key", "key": "sk" })).unwrap();
  assert!(matches!(api_key, AuthCredential::ApiKey { .. }));
  let oauth: AuthCredential = serde_json::from_value(
    serde_json::json!({ "type": "oauth", "access": "a", "refresh": "r", "expires": 123 }),
  )
  .unwrap();
  assert!(matches!(oauth, AuthCredential::Oauth { .. }));
  // The codex subscription login stores its `accountId` (the TS
  // auth.json shape) and the field round-trips.
  let codex: AuthCredential = serde_json::from_value(serde_json::json!({
      "type": "oauth", "access": "a", "refresh": "r", "expires": 123,
      "accountId": "acct-1"
  }))
  .unwrap();
  assert!(matches!(
      &codex,
      AuthCredential::Oauth { account_id: Some(account_id), .. } if account_id == "acct-1"
  ));
  let emitted = serde_json::to_value(&codex).unwrap();
  assert_eq!(emitted["accountId"], "acct-1");
}

/// An `api_key` credential with a field this build does not read (an
/// earlier release's team selection) still loads; the field is dropped.
#[test]
fn an_api_key_with_an_unread_field_loads() {
  let stored: AuthCredential = serde_json::from_value(serde_json::json!({
      "type": "api_key", "key": "sk",
      "team": { "teamId": "t-1", "name": "Team" }
  }))
  .unwrap();
  assert_eq!(
    stored,
    AuthCredential::ApiKey {
      key: "sk".to_string()
    }
  );
}
