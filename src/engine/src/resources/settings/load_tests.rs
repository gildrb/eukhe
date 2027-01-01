use super::*;
use crate::resources::settings::types::{CompactionSettings, QueueModeSetting};
use serde_json::json;

fn load(value: &Value) -> Loaded {
  load_document(value.as_object().expect("an object"))
}

#[test]
fn wrong_typed_fields_are_dropped_and_named() {
  let loaded = load(&json!({
      "defaultProvider": 42,
      "steeringMode": "all",
      "recentModels": "not-an-array",
      "unknownKey": { "kept": true }
  }));
  assert_eq!(loaded.settings.default_provider, None);
  assert_eq!(loaded.settings.steering_mode, Some(QueueModeSetting::All));
  assert_eq!(loaded.settings.recent_models, None);
  assert_eq!(
    loaded.settings.extra.get("unknownKey"),
    Some(&json!({ "kept": true }))
  );
  assert_eq!(
    loaded.rejected,
    vec![
      CvarError::BadValue {
        id: "defaultProvider".into(),
        value: "42".into(),
        expected: "a text".into()
      },
      CvarError::BadValue {
        id: "recentModels".into(),
        value: "not-an-array".into(),
        expected: "a list".into()
      },
      CvarError::Undeclared {
        id: "unknownKey".into()
      },
    ]
  );
}

#[test]
fn clean_document_loads_with_no_diagnostic() {
  let loaded = load(&json!({ "theme": "eukhe", "rlmMaxDepth": 4 }));
  assert_eq!(loaded.settings.theme.as_deref(), Some("eukhe"));
  assert_eq!(loaded.settings.rlm_max_depth, Some(4));
  assert_eq!(loaded.rejected, Vec::new());
}

/// Regression (audit H3): one bad leaf dropped its whole object
/// (`compaction`) in silence. Now only the leaf goes, and it is named.
#[test]
fn a_bad_leaf_drops_only_itself_and_is_named() {
  let loaded = load(&json!({
      "compaction": { "enabled": false, "reserveTokens": "16k" }
  }));
  let compaction = serde_json::to_value(loaded.settings.compaction).unwrap();
  let expected = serde_json::to_value(Some(CompactionSettings {
    enabled: Some(false),
    ..CompactionSettings::default()
  }))
  .unwrap();
  assert_eq!(compaction, expected);
  assert_eq!(
    loaded.rejected,
    vec![CvarError::BadValue {
      id: "compaction.reserveTokens".into(),
      value: "16k".into(),
      expected: "a whole number".into()
    }]
  );
}

/// Regression (audit H3): a value the typed setting holds but its cvar
/// does not admit was skipped in silence.
#[test]
fn a_value_its_cvar_refuses_is_named() {
  let loaded = load(&json!({ "chatDetail": "evrything" }));
  assert_eq!(
    (loaded.settings.chat_detail, loaded.rejected),
    (
      None,
      vec![CvarError::BadValue {
        id: "chatDetail".into(),
        value: "evrything".into(),
        expected: crate::resources::settings::cvar::table::CHAT_DETAIL
          .ty
          .name(),
      }]
    )
  );
}

/// A nested key no setting declares is named; the rest applies.
#[test]
fn an_undeclared_nested_key_is_named() {
  let loaded = load(&json!({ "compaction": { "enabled": true, "bogus": 1 } }));
  assert_eq!(
    loaded.rejected,
    vec![CvarError::Undeclared {
      id: "compaction.bogus".into()
    }]
  );
  assert_eq!(
    loaded.settings.compaction.and_then(|c| c.enabled),
    Some(true)
  );
}

/// Regression (audit H3): a map setting with one bad entry was kept
/// without it, so the provider of that entry had no limit. A cvar's
/// value is one leaf: the map is dropped whole and named, and the
/// admission limits read it as written (failing closed).
#[test]
fn a_map_setting_with_a_bad_entry_is_one_bad_leaf() {
  let loaded = load(&json!({ "providerMaxInFlight": { "a": 1, "b": "4" } }));
  assert_eq!(loaded.settings.provider_max_in_flight, None);
  assert_eq!(
    loaded.rejected,
    vec![CvarError::BadValue {
      id: "providerMaxInFlight".into(),
      value: "{\"a\":1,\"b\":\"4\"}".into(),
      expected: SETTINGS_TYPE.into()
    }]
  );
}

/// The keys that the hand list missed (`toolBlockingBudgetMs` and the
/// others) are known: a wrong-typed value is dropped, not kept in
/// `extra`.
#[test]
fn known_fields_come_from_the_settings_type() {
  let loaded = load(&json!({ "toolBlockingBudgetMs": "soon", "mcpCatalogSources": 3 }));
  assert_eq!(loaded.settings.extra, Map::new());
  assert_eq!(
    loaded.rejected,
    vec![
      CvarError::BadValue {
        id: "toolBlockingBudgetMs".into(),
        value: "soon".into(),
        expected: "a whole number".into()
      },
      CvarError::BadValue {
        id: "mcpCatalogSources".into(),
        value: "3".into(),
        expected: "a list".into()
      },
    ]
  );
}

#[test]
fn a_failed_combined_parse_reports_the_bad_field_and_keeps_its_neighbors() {
  let document = json!({"theme": "dark", "terminal": 5, "quietStartup": true});
  let mut rejected = Vec::new();
  let settings = parse(document.as_object().unwrap(), &mut rejected);
  assert_eq!(settings.theme.as_deref(), Some("dark"));
  assert_eq!(settings.quiet_startup, Some(true));
  assert!(matches!(rejected.as_slice(), [CvarError::BadValue { id, .. }] if id == "terminal"));
}
