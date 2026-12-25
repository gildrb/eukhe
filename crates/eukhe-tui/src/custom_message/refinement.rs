use super::render::{spacer, text_rows};
use super::{EditField, LabelPart, RefinementEditRow, RefinementOutcomeRow};
use crate::chat::{ChatEntry, Detail, StatusKind};
use crate::theme::{ColorMode, Theme, ThemeBg, ThemeColor};
use crate::width::{str_width, truncate_line, wrap_text};
use crate::{Line, Span};
use serde::Deserialize;
use serde_json::Value;

/// One refinement's message scope (`details.scope`).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Scope {
  Local,
  Global,
}

impl Scope {
  fn as_str(self) -> &'static str {
    match self {
      Self::Local => "local",
      Self::Global => "global",
    }
  }
}

/// One edit's action (`edits[].action`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum EditAction {
  Create,
  Update,
  Delete,
}

impl EditAction {
  /// Infinitive, result verb, and edit heading.
  fn verbs(self) -> (&'static str, &'static str, &'static str) {
    match self {
      Self::Create => ("create", "created", "Created"),
      Self::Update => ("update", "updated", "Updated"),
      Self::Delete => ("delete", "deleted", "Deleted"),
    }
  }
}

/// The required envelope of a refinement outcome's details.
#[derive(Deserialize)]
struct OutcomeHead<'a> {
  #[serde(borrow)]
  summary: &'a str,
  scope: Scope,
}

/// The required fields of one edit.
#[derive(Deserialize)]
struct EditHead<'a> {
  action: EditAction,
  #[serde(borrow)]
  kind: &'a str,
  #[serde(borrow)]
  id: &'a str,
  applied: bool,
}

/// One decoded edit: its typed head over the raw entry, whose
/// `before`/`after`/field values stay opaque display data.
struct Edit<'a> {
  action: EditAction,
  kind: &'a str,
  id: &'a str,
  applied: bool,
  raw: &'a Value,
}

impl<'a> Edit<'a> {
  fn parse(raw: &'a Value) -> Option<Self> {
    let head = EditHead::deserialize(raw).ok()?;
    Some(Self {
      action: head.action,
      kind: head.kind,
      id: head.id,
      applied: head.applied,
      raw,
    })
  }
}

/// TS `isRefinementOutcomeMessage` (summary + scope + applied-edit list)
/// with the full outcome shape; malformed payloads render the notice.
pub(super) fn refinement_outcome_entry(
  content: &eukhe_types::ai::UserContent,
  details: &Value,
) -> ChatEntry {
  let head = OutcomeHead::deserialize(details).ok();
  let edits = details
    .get("edits")
    .and_then(Value::as_array)
    .and_then(|edits| {
      edits
        .iter()
        .map(Edit::parse)
        .collect::<Option<Vec<Edit<'_>>>>()
    });
  let (Some(head), Some(edits), eukhe_types::ai::UserContent::Text(_)) = (head, edits, content)
  else {
    return ChatEntry::Status {
      text: "[Malformed refinement outcome message]".to_string(),
      kind: StatusKind::Error,
    };
  };
  let rollback_of = details.get("rollbackOf").and_then(Value::as_str);
  let outcome = refinement_outcome_line(&edits, rollback_of);
  let scope = head.scope.as_str();
  let meta = format!(
    "{outcome} - Refinement {} - {scope}{}",
    details
      .get("refinementId")
      .and_then(Value::as_str)
      .unwrap_or(""),
    rollback_of.map_or_default(|id| format!(" - rollback of {id}"))
  );
  let header = if outcome.starts_with("Harness refined -") {
    "Harness refined".to_string()
  } else {
    outcome
  };
  ChatEntry::RefinementOutcome(Box::new(RefinementOutcomeRow {
    header,
    summary: head.summary.to_string(),
    meta,
    edits: edits
      .iter()
      .map(|edit| refinement_edit_row(edit, scope))
      .collect(),
  }))
}

/// TS `refinementHeader`: the outcome line over the applied edit list.
fn refinement_outcome_line(edits: &[Edit<'_>], rollback_of: Option<&str>) -> String {
  let (unchanged, operation, partial) = if rollback_of.is_some() {
    ("Harness rollback", "Harness rollback", "rolled back")
  } else {
    ("Harness", "Harness refinement", "refined")
  };
  let [first, ..] = edits else {
    return format!("{unchanged} unchanged - no edits applied");
  };
  let edit_count = edits.len();
  let count = edits.iter().filter(|edit| edit.applied).count();
  if count == 0 {
    return format!("{operation} failed - 0/{edit_count} edits applied");
  }
  if count < edit_count {
    return format!("Harness partially {partial} - {count}/{edit_count} edits applied");
  }
  if rollback_of.is_some() {
    return format!(
      "Harness rollback completed - {} applied",
      crate::memory_block::plural(count as u64, "edit", "edits")
    );
  }
  if !edits.iter().all(|edit| edit.kind == first.kind) {
    return format!("Harness refined - {count} edits applied");
  }
  // TS: `memory` pluralizes to `memories`, every other kind just
  // appends `s`; mixed actions collapse to `changed`.
  let action = if edits.iter().all(|edit| edit.action == first.action) {
    let (_, past, _) = first.action.verbs();
    past
  } else {
    "changed"
  };
  match (first.kind, count) {
    (kind, 1) => format!("Harness refined - 1 {kind} {action}"),
    ("memory", _) => format!("Harness refined - {count} memories {action}"),
    (kind, _) => format!("Harness refined - {count} {kind}s {action}"),
  }
}

/// TS `editLabel`/`editFieldRows` for one edit; `editScope(edit, fallback)`
/// takes the edit's own scope, else the message scope.
fn refinement_edit_row(edit: &Edit<'_>, fallback_scope: &str) -> RefinementEditRow {
  let raw = edit.raw;
  let scope = ["after", "before"]
    .into_iter()
    .find_map(|key| raw.get(key)?.get("scope")?.as_str())
    .unwrap_or(fallback_scope);
  let kind = edit.kind;
  let id = edit.id;
  let (action, _, verb) = edit.action.verbs();
  let label = if edit.applied {
    vec![
      LabelPart {
        text: verb.to_string(),
        color: Some(ThemeColor::Success),
      },
      LabelPart {
        text: format!(" {scope} {kind} `{id}`"),
        color: None,
      },
    ]
  } else {
    let error = raw
      .get("error")
      .and_then(Value::as_str)
      .map_or_default(|error| format!(": {error}"));
    vec![LabelPart {
      text: format!("Failed to {action} {scope} {kind} `{id}`{error}"),
      color: Some(ThemeColor::Error),
    }]
  };
  RefinementEditRow {
    label,
    reason: raw
      .get("reason")
      .and_then(Value::as_str)
      .map(str::to_string),
    fields: edit_field_rows(edit),
  }
}

/// The editable harness fields shown per edit, in display order (TS
/// `EDIT_FIELDS`), with their display labels.
const EDIT_FIELDS: [(&str, &str); 6] = [
  ("title", "Title"),
  ("content", "Description"),
  ("path", "Path"),
  ("reference", "Reference"),
  ("arguments", "Arguments"),
  ("metadata", "Metadata"),
];

/// TS `fieldValueLines`: strings split on newlines, objects one JSON row,
/// everything else (and empty values) no rows.
fn field_value_lines(value: Option<&Value>) -> Vec<String> {
  match value {
    Some(Value::String(text)) if !text.is_empty() => text.split('\n').map(str::to_string).collect(),
    Some(value @ Value::Object(map)) if !map.is_empty() => {
      vec![serde_json::to_string(value).unwrap_or_default()]
    }
    Some(_) | None => Vec::new(),
  }
}

/// One entry's field rows (TS `entryFieldRows`).
fn entry_field_rows<'a>(
  entry: &'a Value,
  prefix: &'static str,
) -> impl Iterator<Item = EditField> + 'a {
  EDIT_FIELDS.iter().filter_map(move |(key, label)| {
    let value = field_value_lines(entry.get(*key));
    (!value.is_empty()).then(|| EditField {
      label: format!("{prefix}{label}"),
      value,
      change: None,
    })
  })
}

/// The edit fields for one edit (TS `editFieldRows`): failed edits show
/// before/proposed, updates show -/+ changes for changed fields, create and
/// delete show their value as added/removed rows.
fn edit_field_rows(edit: &Edit<'_>) -> Vec<EditField> {
  let raw = edit.raw;
  let before = raw.get("before").filter(|v| v.is_object());
  let after = raw.get("after").filter(|v| v.is_object());
  if !edit.applied {
    let proposed = after.unwrap_or(raw);
    if let Some(before) = before {
      return entry_field_rows(before, "Before ")
        .chain(entry_field_rows(proposed, "Proposed "))
        .collect();
    }
    return entry_field_rows(proposed, "").collect();
  }

  let (before, after) = if before.is_some() && after.is_some() {
    (before, after)
  } else {
    let entry = after.or(before).unwrap_or(raw);
    match edit.action {
      EditAction::Update => return entry_field_rows(entry, "").collect(),
      EditAction::Delete => (Some(entry), None),
      EditAction::Create => (None, Some(entry)),
    }
  };
  EDIT_FIELDS
    .iter()
    .filter_map(|(key, label)| {
      let removed = field_value_lines(before.and_then(|entry| entry.get(*key)));
      let added = field_value_lines(after.and_then(|entry| entry.get(*key)));
      if removed.is_empty() && added.is_empty() {
        return None;
      }
      let (value, change) = if removed == added {
        (added, None)
      } else {
        (Vec::new(), Some((removed, added)))
      };
      Some(EditField {
        label: (*label).to_string(),
        value,
        change,
      })
    })
    .collect()
}

mod layout;
pub(crate) use layout::render_refinement_outcome;

/// One line-diff op over the field's removed/added values.
enum DiffOp<'a> {
  Context(&'a str),
  Removed(&'a str),
  Added(&'a str),
}

/// Longest-common-subsequence line diff (the full-context form of the TS
/// `diff` package's `diffLines`): equal runs stay in order, removals come
/// before the additions that replace them.
fn line_diff<'a>(removed: &'a [String], added: &'a [String]) -> Vec<DiffOp<'a>> {
  let mut table = vec![vec![0usize; added.len() + 1]; removed.len() + 1];
  for (i, r) in removed.iter().enumerate().rev() {
    for (j, a) in added.iter().enumerate().rev() {
      table[i][j] = if r == a {
        table[i + 1][j + 1] + 1
      } else {
        table[i + 1][j].max(table[i][j + 1])
      };
    }
  }
  let mut ops = Vec::new();
  let (mut i, mut j) = (0usize, 0usize);
  while i < removed.len() && j < added.len() {
    if removed[i] == added[j] {
      ops.push(DiffOp::Context(&removed[i]));
      i += 1;
      j += 1;
    } else if table[i + 1][j] >= table[i][j + 1] {
      ops.push(DiffOp::Removed(&removed[i]));
      i += 1;
    } else {
      ops.push(DiffOp::Added(&added[j]));
      j += 1;
    }
  }
  ops.extend(removed[i..].iter().map(|line| DiffOp::Removed(line)));
  ops.extend(added[j..].iter().map(|line| DiffOp::Added(line)));
  ops
}

#[cfg(test)]
#[path = "refinement_tests.rs"]
mod tests;
