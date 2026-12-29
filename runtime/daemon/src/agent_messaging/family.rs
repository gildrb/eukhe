use serde_json::json;

use super::{row_is_parent, row_str, AgentFamilyRelationship, FamilyIdentity, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FamilyRow {
  pub index: usize,
  pub relationship: AgentFamilyRelationship,
  pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Family {
  pub members: Vec<FamilyRow>,
  pub own_index: Option<usize>,
}

pub(crate) fn row_active_id(row: &Value) -> Option<&str> {
  row_str(row, "activeSessionId")
}

pub(crate) fn row_target(row: &Value) -> Option<String> {
  row_active_id(row)
    .or_else(|| row_str(row, "sessionId"))
    .or_else(|| row_str(row, "id"))
    .map(str::to_string)
}

fn row_identity(row: &Value) -> FamilyIdentity {
  FamilyIdentity::from_summary(Some(row), row_active_id(row).unwrap_or_default())
}

fn is_own_row(row: &Value, identity: &FamilyIdentity) -> bool {
  row_active_id(row) == Some(identity.active_session_id.as_str())
    || identity
      .session_id
      .as_deref()
      .is_some_and(|id| row_str(row, "sessionId") == Some(id))
}

fn own_view(row: Option<&Value>, identity: &FamilyIdentity) -> Value {
  let mut view = row
    .filter(|row| row.is_object())
    .cloned()
    .unwrap_or_else(|| json!({}));
  view["activeSessionId"] = json!(identity.active_session_id);
  view["rlmDepth"] = json!(identity.rlm_depth);
  for (key, value) in [
    ("sessionId", &identity.session_id),
    ("sessionFile", &identity.session_file),
    ("sessionName", &identity.session_name),
  ] {
    if let Some(value) = value {
      view[key] = json!(value);
    }
  }
  view
}

pub(crate) fn family_of(
  rows: &[Value],
  identity: &FamilyIdentity,
  forced_child: impl Fn(&Value) -> bool,
) -> Family {
  let own_index = rows.iter().position(|row| is_own_row(row, identity));
  let own = own_view(own_index.map(|index| &rows[index]), identity);
  let row_at = |index: usize| {
    if Some(index) == own_index {
      &own
    } else {
      &rows[index]
    }
  };
  let parent_of: Vec<Option<usize>> = (0..rows.len())
    .map(|index| {
      if Some(index) == own_index {
        return find_parent(rows.len(), row_at, identity, index);
      }
      find_parent(rows.len(), row_at, &row_identity(&rows[index]), index)
    })
    .collect();
  let own_parent = if let Some(index) = own_index {
    parent_of[index]
  } else {
    find_parent(rows.len(), row_at, identity, usize::MAX)
  };
  // A row whose parent edge names the caller is a child even when the
  // caller's own row is missing from the roster.
  let is_child_of_caller = |index: usize| {
    if let Some(own_index) = own_index {
      parent_of[index] == Some(own_index)
    } else {
      row_points_at(&rows[index], &own)
    }
  };
  let mut members = Vec::new();
  for (index, row) in rows.iter().enumerate() {
    if Some(index) == own_index {
      continue;
    }
    let child = forced_child(row) || is_child_of_caller(index);
    let relationship = if child {
      AgentFamilyRelationship::Child
    } else if own_parent == Some(index) {
      AgentFamilyRelationship::Parent
    } else {
      continue;
    };
    let path = match parent_of[index] {
      Some(parent) => parent_path(row_at(parent), row),
      None if child => parent_path(&own, row),
      None => None,
    };
    members.push(FamilyRow {
      index,
      relationship,
      path,
    });
  }
  Family { members, own_index }
}

fn parent_path(parent: &Value, row: &Value) -> Option<String> {
  Some(format!(
    "{}/{}",
    row_str(parent, "sessionName")?,
    row_str(row, "sessionName")?
  ))
}

fn find_parent<'a>(
  len: usize,
  row_at: impl Fn(usize) -> &'a Value,
  identity: &FamilyIdentity,
  skip: usize,
) -> Option<usize> {
  if identity.is_top_level() {
    return None;
  }
  (0..len).find(|index| *index != skip && row_is_parent(row_at(*index), identity))
}

fn row_points_at(row: &Value, own: &Value) -> bool {
  let row_identity = row_identity(row);
  !row_identity.is_top_level() && row_is_parent(own, &row_identity)
}
