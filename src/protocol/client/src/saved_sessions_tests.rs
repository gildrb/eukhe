use serde_json::json;

use super::*;

#[test]
fn only_root_rows_list_with_a_name_and_a_title() {
  let row = |id: &str, depth: u32, parent: Option<&str>, name: Option<&str>, first: &str| {
    json!({
        "path": format!("/s/{id}.jsonl"), "id": id, "cwd": "/home/u",
        "rlmDepth": depth, "parentSessionPath": parent,
        "modified": "2026-10-15T08:00:00Z", "name": name, "firstMessage": first,
    })
  };
  let legacy = format!("{LEGACY_SIGNAL_HEADER}\n\n  ask");
  let quoted = format!("{LEGACY_SIGNAL_HEADER} is obsolete");
  let data = json!({ "sessions": [
            row("a", 0, None, Some("named"), "hello"),
            row("b", 1, Some("/s/a.jsonl"), None, "child"),
            row("c", 0, None, Some("  "), "first words"),
            row("d", 0, None, None, " "),
            row("e", 0, None, None, &legacy),
            row("f", 0, None, None, LEGACY_SIGNAL_HEADER),
            row("g", 0, None, None, "[Signal reply rules: mine] kept"),
            row("h", 0, None, None, &quoted),
        ] });
  let session = |id: &str, name: Option<&str>, title: Option<&str>| SavedSession {
    id: id.to_string(),
    path: format!("/s/{id}.jsonl"),
    cwd: "/home/u".to_string(),
    name: name.map(str::to_string),
    title: title.map(str::to_string),
    modified: "2026-10-15T08:00:00Z".to_string(),
  };
  assert_eq!(
    root_sessions(&data).unwrap(),
    vec![
      session("a", Some("named"), Some("named")),
      session("c", None, Some("first words")),
      session("d", None, None),
      session("e", None, Some("  ask")),
      session("f", None, None),
      session("g", None, Some("[Signal reply rules: mine] kept")),
      session("h", None, Some(&quoted)),
    ]
  );
}
