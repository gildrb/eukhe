//! The load of one settings document: each leaf applies or is named by a
//! diagnostic, as the compiled core decides (`laws/config.bend`
//! `leaf_applied_or_reported`, `leaf_not_both`).
//!
//! A leaf is a value that is not an object, or the whole value of a cvar.
//! The load keeps a leaf when the typed `Settings` holds it and its cvar
//! (if it has one) admits it. It drops and names:
//!
//! - a top-level key that `Settings` does not declare ([`CvarError::Undeclared`];
//!   the key stays in `extra`, so a write never removes it);
//! - a nested key that the typed setting does not hold (`Undeclared`);
//! - a value that the typed setting or its cvar does not admit
//!   ([`CvarError::BadValue`]).
//!
//! The known top-level keys come from the `Settings` type itself (the keys
//! of its serialized default), not from a hand list.

use std::sync::LazyLock;

use eukhe_bend::rules::config::{leaves, Outcome};
use serde::Deserialize as _;
use serde_json::{Map, Value};

use super::cvar::{registry, value_text, CvarError, CvarType, Registry};
use super::types::Settings;

/// One loaded settings document: what applies and what was dropped.
#[derive(Debug, Clone)]
pub(crate) struct Loaded {
    pub(crate) settings: Settings,
    pub(crate) rejected: Vec<CvarError>,
}

/// The text a diagnostic shows for a value the typed setting cannot hold
/// when no cvar names the type.
const SETTINGS_TYPE: &str = "the type of this setting";

/// Load `document` (a migrated settings object) leaf by leaf.
pub(crate) fn load_document(document: &Map<String, Value>) -> Loaded {
    let registry = registry();
    let known = |key: &str| KNOWN_FIELDS.get(key).is_some();
    let mut rejected = Vec::new();
    let mut kept = Map::new();
    for (key, value) in document {
        if value.is_null() {
            continue;
        }
        if !known(key) {
            rejected.push(CvarError::Undeclared { id: key.clone() });
            kept.insert(key.clone(), value.clone());
            continue;
        }
        if let Some(value) = keep_typed(registry, &mut vec![key], value, &mut rejected) {
            kept.insert(key.clone(), value);
        }
    }
    let mut settings = parse(&kept);
    let mut round = serde_json::to_value(&settings).unwrap_or(Value::Null);
    let mut refused = Vec::new();
    for decl in registry.decls() {
        if let Some(value) = decl
            .in_document(&round)
            .filter(|value| !decl.ty.admits(value))
        {
            rejected.push(CvarError::BadValue {
                id: decl.id.to_string(),
                value: value_text(value),
                expected: decl.ty.name(),
            });
            refused.push(decl.id.split('.').collect::<Vec<_>>());
        }
    }
    if !refused.is_empty() {
        for path in &refused {
            remove(&mut round, path);
        }
        let empty = Map::new();
        settings = parse(round.as_object().unwrap_or(&empty));
        round = serde_json::to_value(&settings).unwrap_or(Value::Null);
    }
    // The leaves: each dropped value with its diagnostic, then each
    // declared top-level key the load kept. The core says which apply
    // and which are named; a kept key it does not apply leaves.
    let mut good = Vec::new();
    for (key, value) in &kept {
        if known(key) {
            undeclared_leaves(registry, key, value, &round, &refused, &mut rejected);
            if round.get(key).is_some_and(|value| !value.is_null()) {
                good.push(key);
            }
        }
    }
    let outcomes: Vec<(u64, Outcome)> = rejected
        .iter()
        .map(|error| match error {
            CvarError::Undeclared { .. } => Outcome::Undeclared,
            CvarError::BadValue { .. }
            | CvarError::Parse(_)
            | CvarError::Expand(_)
            | CvarError::Global { .. }
            | CvarError::NotBool { .. }
            | CvarError::Action { .. }
            | CvarError::Document { .. } => Outcome::BadType,
        })
        .chain(good.iter().map(|_| Outcome::Good))
        .zip(0u64..)
        .map(|(outcome, place)| (place, outcome))
        .collect();
    let (applied, reported) = leaves(&outcomes);
    let dropped: Vec<&str> = good
        .iter()
        .zip(rejected.len() as u64..)
        .filter(|(_, place)| !applied.contains(place))
        .map(|(key, _)| key.as_str())
        .collect();
    if !dropped.is_empty() {
        for key in dropped {
            remove(&mut round, &[key]);
        }
        let empty = Map::new();
        settings = parse(round.as_object().unwrap_or(&empty));
    }
    let rejected = reported
        .into_iter()
        .filter_map(|place| {
            usize::try_from(place)
                .ok()
                .and_then(|place| rejected.get(place))
        })
        .cloned()
        .collect();
    Loaded { settings, rejected }
}

/// The top-level keys `Settings` declares: its default serializes every
/// field (`None` as `null`) except the flattened `extra`.
static KNOWN_FIELDS: LazyLock<Value> =
    LazyLock::new(|| serde_json::to_value(Settings::default()).unwrap_or_default());

/// `Settings` from an object whose every field parses on its own.
fn parse(object: &Map<String, Value>) -> Settings {
    match Settings::deserialize(object) {
        Ok(settings) => settings,
        // Each field parsed alone (`typed_part`), so the whole parses; a
        // failure here is a serde invariant break, not user input.
        Err(error) => panic!("settings fields that parse alone do not parse together: {error}"),
    }
}

/// The object holding one setting, with one key per path component.
pub(super) fn single_setting<'a>(
    mut path: impl DoubleEndedIterator<Item = &'a str>,
    value: &Value,
) -> Map<String, Value> {
    let first = path.next().expect("a setting path has a top-level key");
    let nested = path.rev().fold(value.clone(), |value, key| {
        Value::Object(Map::from_iter([(key.to_owned(), value)]))
    });
    Map::from_iter([(first.to_owned(), nested)])
}

/// `Settings` holds `value` at `path` on its own: the document
/// `{path: value}` parses and serializes back with a value at `path`.
fn holds(path: &[&str], value: &Value) -> bool {
    let document = single_setting(path.iter().copied(), value);
    serde_json::from_value::<Settings>(Value::Object(document))
        .ok()
        .and_then(|settings| serde_json::to_value(settings).ok())
        .is_some_and(|round| lookup(&round, path).is_some_and(|found| !found.is_null()))
}

/// The part of `value` at `path` that the typed setting holds:
/// the whole value when it parses, else (for an object that is not a
/// cvar's value) each child that parses alone, else nothing. Each dropped
/// value is named.
fn keep_typed<'a>(
    registry: &Registry,
    path: &mut Vec<&'a str>,
    value: &'a Value,
    rejected: &mut Vec<CvarError>,
) -> Option<Value> {
    if holds(path, value) {
        return Some(value.clone());
    }
    // The whole value of a cvar is one leaf: a map setting (such as
    // `providerMaxInFlight`) with one bad entry is dropped whole, never
    // kept without that entry.
    let id = path.join(".");
    let decl = registry.find(&id);
    match value {
        Value::Object(children) if !children.is_empty() && decl.is_none() => {
            let mut kept = Map::new();
            for (child, child_value) in children {
                if child_value.is_null() {
                    continue;
                }
                path.push(child);
                if let Some(part) = keep_typed(registry, path, child_value, rejected) {
                    kept.insert(child.clone(), part);
                }
                path.pop();
            }
            let empty = kept.is_empty();
            let kept = Value::Object(kept);
            (!empty && holds(path, &kept)).then_some(kept)
        }
        Value::Object(_)
        | Value::Null
        | Value::Bool(_)
        | Value::Number(_)
        | Value::String(_)
        | Value::Array(_) => {
            // A Json cvar admits any value; the typed setting names the
            // type then.
            let expected = decl
                .filter(|decl| !matches!(decl.ty, CvarType::Json))
                .map_or_else(|| SETTINGS_TYPE.to_string(), |decl| decl.ty.name());
            rejected.push(CvarError::BadValue {
                id,
                value: value_text(value),
                expected,
            });
            None
        }
    }
}

/// Name every leaf of `value` (at top-level `key`) that the typed round
/// trip `round` does not hold: a nested key the setting does not declare.
/// A cvar's whole value is one leaf; a path the cvar check refused is
/// named already.
fn undeclared_leaves(
    registry: &Registry,
    key: &str,
    value: &Value,
    round: &Value,
    refused: &[Vec<&str>],
    rejected: &mut Vec<CvarError>,
) {
    let mut stack = vec![(vec![key], value)];
    while let Some((path, value)) = stack.pop() {
        let id = path.join(".");
        if refused.contains(&path) {
            continue;
        }
        if lookup(round, &path).is_none_or(Value::is_null) {
            if !rejected.iter().any(|error| names(error, &id)) {
                rejected.push(CvarError::Undeclared { id });
            }
            continue;
        }
        if registry.find(&id).is_some() {
            continue;
        }
        if let Value::Object(children) = value {
            for (child, child_value) in children {
                if !child_value.is_null() {
                    let mut next = path.clone();
                    next.push(child);
                    stack.push((next, child_value));
                }
            }
        }
    }
}

/// `error` names `id` or a key above it.
fn names(error: &CvarError, id: &str) -> bool {
    match error {
        CvarError::Undeclared { id: named } | CvarError::BadValue { id: named, .. } => id
            .strip_prefix(named.as_str())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.')),
        CvarError::Parse(_)
        | CvarError::Expand(_)
        | CvarError::Global { .. }
        | CvarError::NotBool { .. }
        | CvarError::Action { .. }
        | CvarError::Document { .. } => false,
    }
}

/// The value at `path` in `value`.
fn lookup<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(value, |node, key| node.get(key))
}

/// Remove the value at `path` from `value`.
fn remove(value: &mut Value, path: &[&str]) {
    let Some((last, parents)) = path.split_last() else {
        return;
    };
    let parent = parents
        .iter()
        .try_fold(value, |node, key| node.get_mut(*key));
    if let Some(Value::Object(object)) = parent {
        object.remove(*last);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::types::{CompactionSettings, QueueModeSetting};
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
                    expected: crate::settings::cvar::table::CHAT_DETAIL.ty.name(),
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
}
