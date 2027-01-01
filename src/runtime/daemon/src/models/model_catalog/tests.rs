use eukhe_types::ai::AccountOffer;
use serde_json::json;

/// Regression (audit M1): the catalog reply dropped the models.json
/// errors. Now it names each bad `providers.<id>` entry.
#[test]
fn the_catalog_reply_names_a_bad_models_json_entry() {
  let dir = tempfile::tempdir().unwrap();
  std::fs::write(
    dir.path().join("models.json"),
    r#"{ "providers": { "custom": { "models": [{ "id": "x" }] } } }"#,
  )
  .unwrap();
  let registry = eukhe_core::providers::models::ModelRegistry::create(
    eukhe_core::providers::auth::AuthStorage::create(dir.path()),
    dir.path().join("models.json"),
  );
  let served = super::catalog_payload(&registry, Vec::new(), |_, _| AccountOffer::NotRefreshed);
  assert_eq!(
    served["modelsJsonErrors"],
    json!(["models.json providers.custom: \"baseUrl\" is required when defining custom models."])
  );
}

/// A model its provider's list left out at the last refresh reads
/// `notOffered`; a listed one `offered`; a provider never refreshed
/// sends no `account` (what an older daemon sends).
#[test]
fn the_catalog_reply_carries_the_account_offer_of_the_last_refresh() {
  let dir = tempfile::tempdir().unwrap();
  std::fs::write(
    dir.path().join("models-refresh.json"),
    json!({
        "refreshedAt": "2026-11-16T01:39:12.547Z",
        "providers": {},
        "offered": { "openai-codex": ["gpt-6-luna"] },
    })
    .to_string(),
  )
  .unwrap();
  let served = super::catalog_snapshot(dir.path());
  let account = |provider: &str, id: &str| {
    served["models"]
      .as_array()
      .into_iter()
      .flatten()
      .find(|model| model["provider"] == json!(provider) && model["id"] == json!(id))
      .map(|model| model.get("account").cloned())
  };
  assert_eq!(
    [
      account("openai-codex", "gpt-6-luna"),
      account("openai-codex", "gpt-6-sol"),
      account("anthropic", "claude-haiku-5-5"),
    ],
    [
      Some(Some(json!("offered"))),
      Some(Some(json!("notOffered"))),
      Some(None),
    ]
  );
}

#[test]
fn the_catalog_reply_carries_catalog_metrics() {
  let dir = tempfile::tempdir().unwrap();
  let served = super::catalog_snapshot(dir.path());
  let haiku = served["models"]
    .as_array()
    .into_iter()
    .flatten()
    .find(|model| {
      model["provider"] == json!("anthropic") && model["id"] == json!("claude-haiku-5-5")
    })
    .expect("anthropic haiku in the catalog");
  assert_eq!(haiku["int"], json!(36.5));
  assert_eq!(haiku["tps"], json!(254.2));
}

#[test]
fn catalog_snapshot_invalidates_when_catalog_files_change() {
  let dir = tempfile::tempdir().unwrap();
  let refresh = dir.path().join("models-refresh.json");
  std::fs::write(
    &refresh,
    json!({
        "refreshedAt": "2026-11-16T01:39:12.547Z",
        "providers": {},
        "offered": { "openai-codex": ["gpt-6-luna"] },
    })
    .to_string(),
  )
  .unwrap();
  let first = super::catalog_snapshot(dir.path());
  let account = |catalog: &serde_json::Value, id: &str| {
    catalog["models"]
      .as_array()
      .into_iter()
      .flatten()
      .find(|model| model["provider"] == json!("openai-codex") && model["id"] == json!(id))
      .and_then(|model| model.get("account"))
      .cloned()
  };
  assert_eq!(account(&first, "gpt-6-luna"), Some(json!("offered")));
  std::fs::write(
    &refresh,
    json!({
        "refreshedAt": "2026-11-16T01:39:13.547Z",
        "providers": {},
        "offered": { "openai-codex": ["gpt-6-sol"] },
    })
    .to_string(),
  )
  .unwrap();
  let second = super::catalog_snapshot(dir.path());
  assert_eq!(account(&second, "gpt-6-luna"), Some(json!("notOffered")));
  assert_eq!(account(&second, "gpt-6-sol"), Some(json!("offered")));
  std::fs::write(
    dir.path().join("models.json"),
    r#"{ "providers": { "custom": { "models": [{ "id": "x" }] } } }"#,
  )
  .unwrap();
  let third = super::catalog_snapshot(dir.path());
  assert_eq!(
    third["modelsJsonErrors"],
    json!(["models.json providers.custom: \"baseUrl\" is required when defining custom models."])
  );
}

#[test]
fn the_catalog_reply_keeps_its_field_names_and_order() {
  let dir = tempfile::tempdir().unwrap();
  let served = super::catalog_snapshot(dir.path());
  let top: Vec<&str> = served
    .as_object()
    .unwrap()
    .keys()
    .map(String::as_str)
    .collect();
  assert_eq!(top, ["models", "configuredProviders", "modelsJsonErrors"]);
  let haiku = served["models"]
    .as_array()
    .into_iter()
    .flatten()
    .find(|model| {
      model["provider"] == json!("anthropic") && model["id"] == json!("claude-haiku-5-5")
    })
    .unwrap();
  let keys: Vec<&str> = haiku
    .as_object()
    .unwrap()
    .keys()
    .map(String::as_str)
    .collect();
  assert_eq!(&keys[keys.len() - 2..], ["thinkingLevels", "serviceTiers"]);
}
