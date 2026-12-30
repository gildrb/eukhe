use std::sync::Arc;

use super::*;
use crate::resources::settings::cvar::table;
use crate::resources::settings::{
  InMemorySettingsStorage, SettingsManager, SettingsScope, SettingsStorage,
};
use serde_json::json;

fn object(value: Value) -> Map<String, Value> {
  match value {
    Value::Object(object) => object,
    Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => {
      panic!("not an object")
    }
  }
}

#[test]
fn migration_rewrites_legacy_shapes() {
  let migrated = migrate(&object(json!({
      "queueMode": "all",
      "websockets": true,
      "skills": { "enableSkillCommands": false, "customDirectories": ["/x"] },
      "retry": { "maxDelayMs": 5 }
  })));
  assert_eq!(
    migrated,
    Migrated {
      document: object(json!({
          "steeringMode": "all",
          "transport": "web-socket",
          "enableSkillCommands": false,
          "skills": ["/x"],
          "retry": { "provider": { "maxRetryDelayMs": 5 } }
      })),
      retired: Vec::new(),
    }
  );
}

/// Regression: `"autoRefine": true` (a hand-written or older file)
/// was a settings error on every session; it is the `enabled` flag.
#[test]
fn a_section_written_as_its_flag_is_its_enabled_setting() {
  let migrated = migrate(&object(json!({
      "theme": "dark",
      "autoRefine": true,
      "compaction": false,
      "retry": { "enabled": true }
  })));
  assert_eq!(
    migrated.document,
    object(json!({
        "theme": "dark",
        "autoRefine": { "enabled": true },
        "compaction": { "enabled": false },
        "retry": { "enabled": true }
    }))
  );
}

#[test]
fn retired_settings_are_dropped_and_named() {
  let migrated = migrate(&object(json!({
      "telemetry": { "enabled": true, "noticeShown": true },
      "retry": { "provider": { "waitForUsage": { "enabled": true, "maxParks": 3 } } },
      "updateChannel": "nightly",
      "theme": "dark"
  })));
  assert_eq!(
    migrated,
    Migrated {
      document: object(json!({
          "retry": { "provider": { "waitForUsage": { "maxParks": 3 } } },
          "theme": "dark"
      })),
      retired: vec![
        "retry.provider.waitForUsage.enabled",
        "telemetry",
        "updateChannel"
      ],
    }
  );
}

/// Regression: the reported settings error, end to end through the
/// load: a flag section applies its flag and names nothing.
#[test]
fn a_flag_section_loads_without_a_settings_error() {
  let storage = Arc::new(InMemorySettingsStorage::default());
  storage
    .with_lock(SettingsScope::Global, &mut |_| {
      Some(r#"{ "autoRefine": false }"#.to_string())
    })
    .expect("the in-memory storage never fails");
  let manager = SettingsManager::from_storage(storage);
  assert_eq!(
    (
      manager.errors().to_vec(),
      manager.cvars().bool(&table::AUTO_REFINE_ENABLED)
    ),
    (Vec::new(), false)
  );
}

fn pretty(value: &Value) -> String {
  serde_json::to_string_pretty(value).expect("JSON serializes")
}

#[test]
fn only_eukhes_own_text_is_rewritten() {
  let own = pretty(&json!({ "theme": "dark", "autoRefine": true, "telemetry": {} }));
  let edited = "{\n  \"theme\": \"dark\",\n\n  \"autoRefine\": true\n}\n";
  let current = pretty(&json!({ "theme": "dark", "autoRefine": { "enabled": true } }));
  assert_eq!(
    (rewrite(&own), rewrite(edited), rewrite(&current)),
    (Some((current.clone(), vec!["telemetry"])), None, None)
  );
}

/// A load saves the migration of eukhe's own file, and never writes a
/// file that is a link (a Home Manager or Nix store file): it applies
/// the migration in memory, with no settings error.
#[cfg(unix)]
#[test]
fn a_load_saves_the_migration_of_its_own_file_and_never_writes_a_link() {
  let dir = tempfile::tempdir().expect("tempdir");
  let own_dir = dir.path().join("own");
  let linked_dir = dir.path().join("linked");
  let store = dir.path().join("store.json");
  let legacy = pretty(&json!({ "autoRefine": false }));
  for created in [&own_dir, &linked_dir] {
    std::fs::create_dir_all(created).expect("agent dir");
  }
  std::fs::write(own_dir.join("settings.json"), &legacy).expect("own settings");
  std::fs::write(&store, &legacy).expect("linked settings");
  std::os::unix::fs::symlink(&store, linked_dir.join("settings.json")).expect("link");
  let own = SettingsManager::create(dir.path(), &own_dir);
  let linked = SettingsManager::create(dir.path(), &linked_dir);
  let read = |path: &std::path::Path| std::fs::read_to_string(path).expect("settings text");
  assert_eq!(
    (
      own.errors().to_vec(),
      linked.errors().to_vec(),
      linked.cvars().bool(&table::AUTO_REFINE_ENABLED),
      read(&own_dir.join("settings.json")),
      read(&store),
    ),
    (
      Vec::new(),
      Vec::new(),
      false,
      pretty(&json!({ "autoRefine": { "enabled": false } })),
      legacy,
    )
  );
}
