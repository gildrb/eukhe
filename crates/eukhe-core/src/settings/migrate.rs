use serde_json::{Map, Value};

use super::cvar::registry;

/// Settings earlier releases (or the releases eukhe descends from) wrote
/// that no longer have a meaning: the migration drops each, whatever its
/// value. A top-level id drops the whole section.
const RETIRED: &[&str] = &[
  // Removed after 0.10.78: `shell.autoEffects` (every step runs unasked;
  // a write to an own path is refused whatever any setting says).
  "shell",
  // Removed in 0.10.42: the bounded usage wait (a quota failure parks
  // instead: `retry.provider.waitForUsage.pauseUntilReset`).
  "retry.provider.waitForUsage.enabled",
  "retry.provider.waitForUsage.baseDelayMs",
  "retry.provider.waitForUsage.maxDelayMs",
  "retry.provider.waitForUsage.maxAttempts",
  "retry.provider.waitForUsage.maxWaitMs",
  // Removed after 0.10.68: the autonomous run's own limits (its limits
  // are the session's budget: `/budget`, the `--budget-*` flags).
  "autonomous",
  // Removed by 0.10.13.
  "telemetry",
  "agentTraces",
  "bundledSkills",
  "terminal.fullscreenMouse",
  // Never in eukhe: settings of the releases it descends from.
  "compaction.thresholdPercent",
  "emojiShortcodes",
  "harnessRefinements",
  "pythonCellTimeoutMs",
  "updateChannel",
  "webSearchProvider",
];

/// The ids of the retired settings.
pub(crate) fn retired_ids() -> &'static [&'static str] {
  RETIRED
}

/// A migrated settings document.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Migrated {
  /// The document in the current schema.
  pub(crate) document: Map<String, Value>,
  /// The retired settings it held (their dotted ids, in [`RETIRED`]
  /// order), dropped from `document`.
  pub(crate) retired: Vec<&'static str>,
}

/// `document` in the current schema.
pub(crate) fn migrate(document: &Map<String, Value>) -> Migrated {
  let mut document = document.clone();
  legacy_shapes(&mut document);
  flag_sections(&mut document);
  let retired = RETIRED
    .iter()
    .copied()
    .filter(|id| remove(&mut document, id))
    .collect();
  Migrated { document, retired }
}

/// The shapes of the first releases (queueMode, websockets, skills
/// object, retry.maxDelayMs). A `markdown` that is not an object stays:
/// the load names it.
fn legacy_shapes(document: &mut Map<String, Value>) {
  // queueMode -> steeringMode
  if let Some(queue_mode) = document.remove("queueMode") {
    document.entry("steeringMode").or_insert(queue_mode);
  }
  // websockets bool -> transport
  if !document.contains_key("transport") {
    if let Some(Value::Bool(websockets)) = document.remove("websockets") {
      let transport = if websockets { "web-socket" } else { "sse" };
      document.insert("transport".into(), Value::String(transport.into()));
    }
  }
  // skills object -> enableSkillCommands + customDirectories
  if let Some(skills) = document.remove("skills") {
    if let Value::Object(mut skills_obj) = skills {
      if let Some(flag) = skills_obj.remove("enableSkillCommands") {
        document.entry("enableSkillCommands").or_insert(flag);
      }
      match skills_obj.remove("customDirectories") {
        Some(Value::Array(dirs)) if !dirs.is_empty() => {
          document.insert("skills".into(), Value::Array(dirs));
        }
        _ => {}
      }
    } else {
      // Already a directory list: put it back untouched.
      document.insert("skills".into(), skills);
    }
  }
  // retry.maxDelayMs -> retry.provider.maxRetryDelayMs
  if let Some(Value::Object(retry)) = document.get_mut("retry") {
    let max_delay = retry.remove("maxDelayMs");
    if let Some(Value::Number(delay)) = max_delay {
      let provider = retry
        .entry("provider")
        .or_insert_with(|| Value::Object(Map::new()));
      if let Some(provider_obj) = provider.as_object_mut() {
        provider_obj
          .entry("maxRetryDelayMs")
          .or_insert(Value::Number(delay));
      }
    }
  }
}

/// A section with an `enabled` setting written as the flag alone
/// (`"autoRefine": true`) is that flag: `{"enabled": true}`, in place.
fn flag_sections(document: &mut Map<String, Value>) {
  for section in registry()
    .decls()
    .iter()
    .filter_map(|decl| decl.id.strip_suffix(".enabled"))
  {
    let path: Vec<&str> = section.split('.').collect();
    if let Some(slot) = lookup_mut(document, &path).filter(|slot| slot.is_boolean()) {
      let enabled = Value::Bool(slot.as_bool() == Some(true));
      *slot = Value::Object([("enabled".to_string(), enabled)].into_iter().collect());
    }
  }
}

/// The value at `path` of `document`.
fn lookup_mut<'a>(document: &'a mut Map<String, Value>, path: &[&str]) -> Option<&'a mut Value> {
  let (last, parents) = path.split_last()?;
  let mut at = document;
  for key in parents {
    at = at.get_mut(*key)?.as_object_mut()?;
  }
  at.get_mut(*last)
}

/// Drop the value at the dotted `id` of `document`; `true` when one was
/// there.
fn remove(document: &mut Map<String, Value>, id: &str) -> bool {
  let path: Vec<&str> = id.split('.').collect();
  let Some((last, parents)) = path.split_last() else {
    return false;
  };
  let parent = if parents.is_empty() {
    Some(document)
  } else {
    lookup_mut(document, parents).and_then(Value::as_object_mut)
  };
  parent.is_some_and(|parent| parent.shift_remove(*last).is_some())
}

/// The text to save for the settings file `text` holds, and the retired
/// settings it drops: its migration, when the file is eukhe's own (`text`
/// is exactly the text eukhe writes for its document) and the migration
/// changes it. `None` for a file a person edited (any other text: the
/// migration applies on each read), and for a file with nothing to
/// migrate.
pub(crate) fn rewrite(text: &str) -> Option<(String, Vec<&'static str>)> {
  let document = match serde_json::from_str::<Value>(text).ok()? {
    Value::Object(document) => document,
    Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => {
      return None
    }
  };
  let own = serde_json::to_string_pretty(&document).ok()? == text;
  let migrated = migrate(&document);
  (own && migrated.document != document)
    .then(|| serde_json::to_string_pretty(&migrated.document).ok())
    .flatten()
    .map(|text| (text, migrated.retired))
}

#[cfg(test)]
#[path = "migrate_tests.rs"]
mod tests;
