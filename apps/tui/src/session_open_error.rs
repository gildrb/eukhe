use serde_json::Value;
use std::fmt::Write;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionHolder {
  pub id: String,
  pub name: Option<String>,
  pub cwd: Option<String>,
  pub model: Option<String>,
}

#[must_use]
pub fn holder_from_roster(rows: &[Value], session_path: &Path) -> Option<SessionHolder> {
  let target = canonical_form(session_path);
  rows.iter().find_map(|row| {
    let file = row.get("sessionFile").and_then(Value::as_str)?;
    if canonical_form(Path::new(file)) != target {
      return None;
    }
    let id = row
      .get("activeSessionId")
      .or_else(|| row.get("id"))
      .and_then(Value::as_str)
      .filter(|id| !id.is_empty())?;
    Some(SessionHolder {
      id: single_line(id),
      name: row
        .get("sessionName")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .map(single_line),
      cwd: row.get("cwd").and_then(Value::as_str).map(single_line),
      model: row
        .get("model")
        .and_then(model_label)
        .as_deref()
        .map(single_line),
    })
  })
}

fn single_line(value: &str) -> String {
  value
    .chars()
    .map(|c| if c.is_control() { ' ' } else { c })
    .collect()
}

fn model_label(model: &Value) -> Option<String> {
  match model {
    Value::String(label) => Some(label.clone()),
    Value::Object(map) => map
      .get("id")
      .and_then(Value::as_str)
      .or_else(|| map.get("provider").and_then(Value::as_str))
      .map(str::to_string),
    _ => None,
  }
}

#[must_use]
pub fn holder_by_id(rows: &[Value], holder_id: &str) -> Option<SessionHolder> {
  rows.iter().find_map(|row| {
    let id = row
      .get("activeSessionId")
      .or_else(|| row.get("id"))
      .and_then(Value::as_str)
      .filter(|id| !id.is_empty())?;
    if id != holder_id {
      return None;
    }
    Some(SessionHolder {
      id: single_line(id),
      name: row
        .get("sessionName")
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .map(single_line),
      cwd: row.get("cwd").and_then(Value::as_str).map(single_line),
      model: row
        .get("model")
        .and_then(model_label)
        .as_deref()
        .map(single_line),
    })
  })
}

pub fn roster_rows(data: &Value) -> &[Value] {
  data
    .get("sessions")
    .and_then(Value::as_array)
    .map_or(&[], Vec::as_slice)
}

pub(crate) fn already_active_line(holder: &str, session_path: &Path) -> String {
  format!(
    "Session is already active in {holder}: {}",
    session_path.display()
  )
}

pub(crate) fn quoted_resume_arg(id: &str) -> String {
  format!("--resume '{}'", id.replace('\'', "'\\''"))
}

#[must_use]
pub fn already_active_error(holder: &SessionHolder, session_path: &Path) -> String {
  let mut lines = vec![already_active_line(&holder.id, session_path)];
  let mut identity = format!("Holder: session {}", holder.id);
  if let Some(name) = &holder.name {
    let _ = write!(identity, " \"{name}\"");
  }
  if let Some(cwd) = &holder.cwd {
    let _ = write!(identity, " - cwd {cwd}");
  }
  if let Some(model) = &holder.model {
    let _ = write!(identity, " - model {model}");
  }
  lines.push(identity);
  lines.push(format!(
    "Attach to it instead: eukhe {}",
    quoted_resume_arg(&holder.id)
  ));
  lines.push("Or wait: the file unlocks when that session exits.".to_string());
  lines.join("\n")
}

#[must_use]
pub fn decorate_interactive_refusal(
  original: &str,
  holder: Option<SessionHolder>,
  owner: &str,
) -> String {
  let first = original.lines().next().unwrap_or(original);
  let guidance = match holder {
        Some(h) => {
            let mut identity = format!("Holder: session {}", h.id);
            if let Some(name) = &h.name {
                let _ = write!(identity, " \"{name}\"");
            }
            if let Some(cwd) = &h.cwd {
                let _ = write!(identity, " - cwd {cwd}");
            }
            if let Some(model) = &h.model {
                let _ = write!(identity, " - model {model}");
            }
            format!(
                "{identity} - Attach instead: eukhe {} - The file unlocks when that session exits",
                quoted_resume_arg(&h.id)
            )
        }
        None if owner.starts_with("another process") => format!(
            "The holder is {owner} - It unlocks when that process exits - Browse live sessions: eukhe agents"
        ),
        None => format!(
            "Holder: session {owner} (no worker on this daemon serves it - another daemon's worker or a leftover process holds the file) - Restarting this daemon reaps same-socket leftovers - The file unlocks when that process exits"
        ),
    };
  format!("{first} - {guidance}")
}

fn canonical_form(path: &Path) -> std::path::PathBuf {
  if let Ok(canonical) = path.canonicalize() {
    canonical
  } else if let Some(Ok(parent)) = path.parent().map(Path::canonicalize) {
    parent.join(path.file_name().unwrap_or_default())
  } else {
    path.to_path_buf()
  }
}

#[cfg(test)]
#[path = "session_open_error_tests.rs"]
mod tests;

#[must_use]
pub fn owner_from_refusal(message: &str) -> Option<String> {
  const PREFIX: &str = "Session is already active in ";
  const SUFFIX: &str = ": ";
  let start = message.find(PREFIX)? + PREFIX.len();
  let rest = &message[start..];
  let end = rest.find(SUFFIX)?;
  let owner = &rest[..end];
  (!owner.is_empty()).then(|| owner.to_string())
}

#[cfg(test)]
#[path = "session_open_error_decorate_tests_tests.rs"]
mod decorate_tests;

#[cfg(test)]
#[path = "session_open_error_owner_tests_tests.rs"]
mod owner_tests;
