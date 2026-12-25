use eukhe_bend::rules::config;
use serde_json::{Map, Value};

use super::types::{document_value, Settings};

/// Settings that map names to entries: an entry is one unit, so an
/// override entry replaces the base entry of its name whole and never
/// takes keys (a URL, a credential) from it; the compiled core merges them
/// (`config::merge`, `laws/config.bend` `project_entry_never_merges`,
/// `global_entry_kept`).
const ENTRY_MAPS: &[&str] = &["mcpServers"];

/// Settings that are one unit (where the kernel runs and how it reaches
/// it): an override replaces the base value whole, as the merge of a map
/// with one entry.
const UNITS: &[&str] = &["kernelTransport"];

/// Deep merge: overrides win; nested objects merge recursively; arrays and
/// scalars replace (`deepMergeSettings`); the entries of [`ENTRY_MAPS`]
/// and the values of [`UNITS`] go through the core's merge.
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

/// Both callers skip null overrides, so only two objects recurse.
fn merge_values(base: &mut Value, overrides: Value) {
  match (base, overrides) {
    (Value::Object(base_obj), Value::Object(overrides_obj)) => {
      for (key, value) in overrides_obj {
        // `null` means the key is unset (TS documents omit undefined
        // keys); it must never override a real value.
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
#[path = "merge_tests.rs"]
mod tests;
