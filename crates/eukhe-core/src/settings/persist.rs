use std::fmt;

use eukhe_bend::rules::config;
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub enum Persisted {
  Applies,
  Shadowed(Vec<Shadow>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shadow {
  pub id: String,
  pub file: String,
}

impl Persisted {
  /// # Errors
  pub fn applied(self) -> anyhow::Result<()> {
    match self {
      Persisted::Applies => Ok(()),
      shadowed @ Persisted::Shadowed(_) => Err(anyhow::anyhow!("{shadowed}")),
    }
  }
}

impl fmt::Display for Shadow {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(
      f,
      "`{}` is saved, but {} sets it for this project, so that value applies here",
      self.id, self.file
    )
  }
}

impl fmt::Display for Persisted {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Persisted::Applies => write!(f, "saved"),
      Persisted::Shadowed(shadows) => write!(
        f,
        "{}",
        shadows
          .iter()
          .map(Shadow::to_string)
          .collect::<Vec<_>>()
          .join("; ")
      ),
    }
  }
}

#[derive(Debug)]
pub(crate) enum DocRead {
  Missing,
  Parsed(Map<String, Value>),
  Broken(BrokenDocument),
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum BrokenDocument {
  #[error("the document is not a JSON object")]
  NotAnObject,
  #[error("{0}")]
  Json(#[source] serde_json::Error),
  #[error("{0:#}")]
  Unreadable(#[source] anyhow::Error),
  #[error("the settings file does not parse: {0}")]
  Unparsed(#[source] Box<BrokenDocument>),
  #[error("`{at}` is not an object, so `{path}` cannot be written")]
  ParentNotObject { at: String, path: String },
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum SettingsEditError {
  #[error("an empty key path")]
  EmptyPath,
  #[error(transparent)]
  Broken(BrokenDocument),
  #[error("the document was refused")]
  Refused,
}

pub(crate) fn read_document(content: Option<&str>) -> DocRead {
  let Some(content) = content else {
    return DocRead::Missing;
  };
  match serde_json::from_str::<Value>(content) {
    Ok(Value::Object(document)) => DocRead::Parsed(document),
    Ok(Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_)) => {
      DocRead::Broken(BrokenDocument::NotAnObject)
    }
    Err(error) => DocRead::Broken(BrokenDocument::Json(error)),
  }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum KeyEdit {
  Set(Value),
  Remove,
}

fn child_read(document: &Map<String, Value>, at: &[&str], path: &[&str]) -> DocRead {
  match at.last().and_then(|key| document.get(*key)) {
    None | Some(Value::Null) => DocRead::Missing,
    Some(Value::Object(child)) => DocRead::Parsed(child.clone()),
    Some(Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_)) => {
      DocRead::Broken(BrokenDocument::ParentNotObject {
        at: at.join("."),
        path: path.join("."),
      })
    }
  }
}

/// # Errors
pub(crate) fn edit_read(
  read: DocRead,
  path: &[&str],
  edit: &KeyEdit,
) -> Result<(Map<String, Value>, Option<Value>), SettingsEditError> {
  edit_level(read, path, 1, edit)
}

/// # Errors
pub(crate) fn edit_document(
  read: DocRead,
  edits: Vec<(Vec<&str>, KeyEdit)>,
) -> Result<Option<Map<String, Value>>, SettingsEditError> {
  let mut read = read;
  let mut changed = false;
  for (path, edit) in edits {
    let (document, replaced) = edit_read(read, &path, &edit)?;
    changed |= matches!(edit, KeyEdit::Set(_)) || replaced.is_some();
    read = DocRead::Parsed(document);
  }
  Ok(match read {
    DocRead::Parsed(document) if changed => Some(document),
    DocRead::Missing | DocRead::Parsed(_) | DocRead::Broken(_) => None,
  })
}

fn edit_level(
  read: DocRead,
  path: &[&str],
  depth: usize,
  edit: &KeyEdit,
) -> Result<(Map<String, Value>, Option<Value>), SettingsEditError> {
  let Some(key) = depth.checked_sub(1).and_then(|at| path.get(at)) else {
    return Err(SettingsEditError::EmptyPath);
  };
  let (document, missing, refused) = match read {
    DocRead::Missing => (Map::new(), true, None),
    DocRead::Parsed(document) => (document, false, None),
    DocRead::Broken(reason) => (Map::new(), false, Some(reason)),
  };
  let (level_edit, replaced) = if depth == path.len() {
    (edit.clone(), document.get(*key).cloned())
  } else {
    let below = child_read(&document, &path[..depth], path);
    if refused.is_none() && matches!(edit, KeyEdit::Remove) && matches!(below, DocRead::Missing) {
      return Ok((document, None));
    }
    let (child, replaced) = edit_level(below, path, depth + 1, edit)?;
    (KeyEdit::Set(Value::Object(child)), replaced)
  };
  let read = match (missing, &refused) {
    (_, Some(_)) => config::Read::Broken,
    (true, None) => config::Read::Missing,
    (false, None) => config::Read::Parsed(document.into_iter().collect()),
  };
  let edit = match level_edit {
    KeyEdit::Set(value) => config::Edit::Set((*key).to_string(), value),
    KeyEdit::Remove => config::Edit::Delete((*key).to_string()),
  };
  match config::rmw(read, edit) {
    Some(written) => Ok((written.into_iter().collect(), replaced)),
    None => Err(refused.map_or(SettingsEditError::Refused, SettingsEditError::Broken)),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::json;

  fn object(value: Value) -> Map<String, Value> {
    match value {
      Value::Object(object) => object,
      Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => {
        panic!("not an object")
      }
    }
  }

  fn shown(read: DocRead) -> Result<Option<Map<String, Value>>, String> {
    match read {
      DocRead::Missing => Ok(None),
      DocRead::Parsed(document) => Ok(Some(document)),
      DocRead::Broken(reason) => Err(reason.to_string()),
    }
  }

  #[test]
  fn an_edit_reaches_the_core_at_each_level_of_its_path() {
    let document = json!({ "a": 1, "b": { "c": "x", "d": [1] }, "e": null, "f": "oops" });
    let set = |path: &[&str]| {
      edit_read(
        DocRead::Parsed(object(document.clone())),
        path,
        &KeyEdit::Set(json!(true)),
      )
      .map(|(written, replaced)| (Value::Object(written), replaced))
      .map_err(|error| error.to_string())
    };
    assert_eq!(
      (
        set(&["b", "c"]),
        set(&["e", "g"]),
        set(&["f", "g"]),
        edit_read(DocRead::Missing, &["x", "y"], &KeyEdit::Remove)
          .map_err(|error| error.to_string()),
        edit_read(
          DocRead::Broken(BrokenDocument::Unreadable(anyhow::anyhow!("unparsed"))),
          &["a"],
          &KeyEdit::Remove
        )
        .map_err(|error| error.to_string()),
      ),
      (
        Ok((
          json!({ "a": 1, "b": { "c": true, "d": [1] }, "e": null, "f": "oops" }),
          Some(json!("x"))
        )),
        Ok((
          json!({ "a": 1, "b": { "c": "x", "d": [1] }, "e": { "g": true }, "f": "oops" }),
          None
        )),
        Err("`f` is not an object, so `f.g` cannot be written".to_string()),
        Ok((Map::new(), None)),
        Err("unparsed".to_string()),
      )
    );
  }

  #[test]
  fn a_read_is_missing_parsed_or_broken() {
    assert_eq!(shown(read_document(None)), Ok(None));
    assert_eq!(
      shown(read_document(Some("{\"a\": 1}"))),
      Ok(Some(object(json!({ "a": 1 }))))
    );
    assert_eq!(
      shown(read_document(Some("[]"))),
      Err("the document is not a JSON object".to_string())
    );
    assert_eq!(
      shown(read_document(Some("{\"a\": 1,}"))),
      Err("trailing comma at line 1 column 9".to_string())
    );
  }
}
