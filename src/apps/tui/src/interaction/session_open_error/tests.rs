use super::*;
use serde_json::json;

fn row(file: &str, id: &str, name: Option<&str>, cwd: Option<&str>) -> Value {
  let mut row = json!({"sessionFile": file, "activeSessionId": id});
  if let Some(name) = name {
    row["sessionName"] = json!(name);
  }
  if let Some(cwd) = cwd {
    row["cwd"] = json!(cwd);
  }
  row
}

/// The first line stays byte-identical to the TS refusal message.
#[test]
fn the_first_line_matches_the_ts_refusal() {
  assert_eq!(
    already_active_line("abc123", Path::new("/s/a.jsonl")),
    "Session is already active in abc123: /s/a.jsonl"
  );
}

/// The roster identifies the holder row by canonical file path and
/// surfaces its identity fields; unrelated rows never answer.
#[test]
fn the_roster_names_the_holder() {
  let file = std::env::temp_dir().join("holder-probe.jsonl");
  std::fs::write(&file, "{}").unwrap();
  let rows = vec![
    row("/s/other.jsonl", "other", None, None),
    row(
      &file.display().to_string(),
      "holder-1",
      Some("lane work"),
      Some("/w"),
    ),
  ];
  let holder = holder_from_roster(&rows, &file).expect("the matching row answers");
  assert_eq!(holder.id, "holder-1");
  assert_eq!(holder.name.as_deref(), Some("lane work"));
  assert_eq!(holder.cwd.as_deref(), Some("/w"));
  let text = already_active_error(&holder, &file);
  assert!(text.starts_with(&format!(
    "Session is already active in holder-1: {}\n",
    file.display()
  )));
  assert!(text.contains("Holder: session holder-1 \"lane work\" - cwd /w"));
  assert!(text.contains("Attach to it instead: eukhe --resume 'holder-1'"));
  assert!(text.contains("the file unlocks when that session exits"));
}

/// A holder without optional identity fields renders the id-only
/// identity line.
#[test]
fn a_bare_holder_row_renders_the_id_only_identity() {
  let holder = SessionHolder {
    id: "live-9".to_string(),
    name: None,
    cwd: None,
    model: None,
  };
  let text = already_active_error(&holder, Path::new("/s/a.jsonl"));
  assert!(text.contains("Holder: session live-9\nAttach to it instead: eukhe --resume 'live-9'"));
}

/// The roster extraction tolerates the payload wrapper.
#[test]
fn roster_rows_reads_the_sessions_array() {
  let data = json!({"sessions": [row("/s/a.jsonl", "a", None, None)], "other": 1});
  assert_eq!(roster_rows(&data).len(), 1);
  assert_eq!(roster_rows(&json!({})).len(), 0);
}

/// The id-keyed fallback finds the holder when the caller's path
/// cannot canonicalize (a relative resume path): the refusal's own
/// holder id matches the live row.
#[test]
fn the_id_fallback_finds_the_holder() {
  let rows = vec![row(
    "/abs/other.jsonl",
    "holder-9",
    Some("lane work"),
    Some("/w"),
  )];
  let holder = holder_by_id(&rows, "holder-9").expect("the id row answers");
  assert_eq!(holder.name.as_deref(), Some("lane work"));
  assert_eq!(holder.cwd.as_deref(), Some("/w"));
  assert!(holder_by_id(&rows, "someone-else").is_none());
}

/// The roster's `model` rides as an object (`{id, provider}`): the
/// holder line still shows the model id.
#[test]
fn the_holder_reads_the_object_model_field() {
  let file = std::env::temp_dir().join("holder-model.jsonl");
  std::fs::write(&file, "{}").unwrap();
  let mut row = row(&file.display().to_string(), "h1", None, None);
  row["model"] = json!({"id": "z-ai/glm-5.3", "provider": "local-inference"});
  let holder = holder_from_roster(std::slice::from_ref(&row), &file).expect("the row answers");
  assert_eq!(holder.model.as_deref(), Some("z-ai/glm-5.3"));
  let text = already_active_error(&holder, &file);
  assert!(text.contains("- model z-ai/glm-5.3"), "{text}");
}

/// Roster-controlled fields cannot inject lines: every interpolated
/// value collapses its line breaks.
#[test]
fn roster_controlled_fields_cannot_inject_lines() {
  let file = std::env::temp_dir().join("holder-inject.jsonl");
  std::fs::write(&file, "{}").unwrap();
  let mut row = row(&file.display().to_string(), "h1", None, None);
  row["sessionName"] = json!("injected\nname");
  row["cwd"] = json!("/w\n/w2");
  let holder = holder_from_roster(std::slice::from_ref(&row), &file).expect("the row answers");
  let text = already_active_error(&holder, &file);
  // The identity stays ONE line: every break flattened to a space.
  let identity = text
    .lines()
    .find(|line| line.starts_with("Holder:"))
    .expect("the identity line renders");
  assert!(identity.contains("injected name"), "{identity}");
  assert!(identity.contains("cwd /w /w2"), "{identity}");
}
