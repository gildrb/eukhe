use serde_json::{Map, Value};

use super::cvar::registry;

const RETIRED: &[&str] = &[
  "shell",
  "retry.provider.waitForUsage.enabled",
  "retry.provider.waitForUsage.baseDelayMs",
  "retry.provider.waitForUsage.maxDelayMs",
  "retry.provider.waitForUsage.maxAttempts",
  "retry.provider.waitForUsage.maxWaitMs",
  "autonomous",
  "telemetry",
  "agentTraces",
  "bundledSkills",
  "terminal.fullscreenMouse",
  "compaction.thresholdPercent",
  "emojiShortcodes",
  "harnessRefinements",
  "pythonCellTimeoutMs",
  "updateChannel",
  "webSearchProvider",
];

pub(crate) fn retired_ids() -> &'static [&'static str] {
  RETIRED
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Migrated {
  pub(crate) document: Map<String, Value>,
  pub(crate) retired: Vec<&'static str>,
}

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

fn legacy_shapes(document: &mut Map<String, Value>) {
  if let Some(queue_mode) = document.remove("queueMode") {
    document.entry("steeringMode").or_insert(queue_mode);
  }
  if !document.contains_key("transport") {
    if let Some(Value::Bool(websockets)) = document.remove("websockets") {
      let transport = if websockets { "web-socket" } else { "sse" };
      document.insert("transport".into(), Value::String(transport.into()));
    }
  }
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
      document.insert("skills".into(), skills);
    }
  }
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

fn lookup_mut<'a>(document: &'a mut Map<String, Value>, path: &[&str]) -> Option<&'a mut Value> {
  let (last, parents) = path.split_last()?;
  let mut at = document;
  for key in parents {
    at = at.get_mut(*key)?.as_object_mut()?;
  }
  at.get_mut(*last)
}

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
