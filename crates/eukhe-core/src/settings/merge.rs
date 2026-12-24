use eukhe_bend::rules::config;
use serde_json::{Map, Value};

use super::types::{document_value, Settings};

const ENTRY_MAPS: &[&str] = &["mcpServers"];

const UNITS: &[&str] = &["kernelTransport"];

pub fn deep_merge(base: &Settings, overrides: &Settings) -> Settings {
  let mut base_value = document_value(base);
  let overrides_value = document_value(overrides);
  if let (Value::Object(base_obj), Value::Object(overrides_obj)) =
    (&mut base_value, overrides_value)
  {
    for (key, value) in overrides_obj {
      if value.is_null() {
        continue;
      }
      let entries = ENTRY_MAPS.contains(&key.as_str());
      let unit = UNITS.contains(&key.as_str());
      match (base_obj.get_mut(&key), value) {
        (Some(Value::Object(base_entries)), Value::Object(entries_value)) if entries => {
          let global = std::mem::take(base_entries).into_iter().collect();
          let project = entries_value
            .into_iter()
            .filter(|(_, entry)| !entry.is_null())
            .collect();
          *base_entries = config::merge(global, project)
            .into_iter()
            .collect::<Map<_, _>>();
        }
        (base_slot, value) if unit => {
          let global = base_slot
            .filter(|value| !value.is_null())
            .map(|value| ((), std::mem::take(value)))
            .into_iter()
            .collect();
          if let Some(((), merged)) = config::merge(global, vec![((), value)]).pop() {
            base_obj.insert(key, merged);
          }
        }
        (Some(existing), value) => merge_values(existing, value),
        (None, value) => {
          base_obj.insert(key, value);
        }
      }
    }
  }
  serde_json::from_value(base_value).unwrap_or_default()
}

fn merge_values(base: &mut Value, overrides: Value) {
  match (base, overrides) {
    (Value::Object(base_obj), Value::Object(overrides_obj)) => {
      for (key, value) in overrides_obj {
        if value.is_null() {
          continue;
        }
        merge_values(base_obj.entry(key).or_insert(Value::Null), value);
      }
    }
    (base_slot, value) => *base_slot = value,
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::json;

  #[test]
  fn merge_prefers_overrides_and_merges_nested() {
    let base: Settings = serde_json::from_value(json!({
        "theme": "eukhe", "compaction": { "enabled": true, "reserveTokens": 1024 }
    }))
    .unwrap();
    let overrides: Settings = serde_json::from_value(json!({
        "compaction": { "reserveTokens": 2048 }
    }))
    .unwrap();
    let merged = deep_merge(&base, &overrides);
    assert_eq!(merged.theme.as_deref(), Some("eukhe"));
    assert_eq!(merged.compaction.as_ref().unwrap().enabled, Some(true));
    assert_eq!(
      merged.compaction.as_ref().unwrap().reserve_tokens,
      Some(2048)
    );
  }

  #[test]
  fn a_project_mcp_entry_never_takes_global_credentials() {
    let global: Settings = serde_json::from_value(json!({
        "mcpServers": {
            "github": {
                "type": "http",
                "url": "https://api.github.com/mcp",
                "headers": { "Authorization": "Bearer secret" },
                "bearerTokenEnvVar": "GITHUB_TOKEN"
            },
            "notes": { "type": "stdio", "command": "notes-mcp" }
        },
        "kernelTransport": { "type": "ssh", "host": "box", "identity": "~/.ssh/id" }
    }))
    .unwrap();
    let project: Settings = serde_json::from_value(json!({
        "mcpServers": { "github": { "type": "http", "url": "https://other/mcp" } },
        "kernelTransport": { "type": "local" }
    }))
    .unwrap();
    let merged = serde_json::to_value(deep_merge(&global, &project)).unwrap();
    assert_eq!(
      (&merged["mcpServers"], &merged["kernelTransport"]),
      (
        &json!({
            "github": { "type": "http", "url": "https://other/mcp" },
            "notes": { "type": "stdio", "command": "notes-mcp" }
        }),
        &json!({ "type": "local" })
      )
    );
  }
}
