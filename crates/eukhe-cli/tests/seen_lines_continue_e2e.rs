use std::path::Path;

use serde_json::{json, Value};

#[path = "support/eukhe.rs"]
mod eukhe;
use eukhe::eukhe_command;

#[path = "support/durable_store.rs"]
mod durable_store;
use durable_store::{read_transcript, session_dirs};

fn run_turn(home: &Path, args: &[&str], script: &Value) {
  let output = eukhe_command()
    .args(args)
    .env("HOME", home)
    .env("EUKHE_FAUX_SCRIPT", script.to_string())
    .env("EUKHE_OFFLINE", "1")
    .env_remove("EUKHE_CODING_AGENT_DIR")
    .env_remove("EUKHE_SESSION_DIR")
    .env_remove("EUKHE_CODING_AGENT_SESSION_DIR")
    .env_remove("EUKHE_DAEMON_SOCKET")
    .env_remove("RLM_DEPTH")
    .current_dir(home)
    .output()
    .expect("binary present");
  assert_eq!(
    output.status.code(),
    Some(0),
    "stderr: {}",
    String::from_utf8_lossy(&output.stderr)
  );
}

fn call(name: &str, arguments: &Value, id: &str) -> Value {
  json!({
      "content": [{ "type": "toolCall", "name": name, "arguments": arguments, "id": id }],
      "stopReason": "toolUse",
  })
}

fn last_tool_result(home: &Path) -> (bool, String) {
  let dirs = session_dirs(&home.join(".eukhe/sessions"));
  assert_eq!(dirs.len(), 1, "one session: {dirs:?}");
  let transcript = read_transcript(&dirs[0]);
  let result = transcript
    .entries
    .iter()
    .filter_map(|entry| entry["model"].as_array())
    .flatten()
    .rfind(|message| message["role"] == "toolResult")
    .expect("a tool result")
    .clone();
  (
    result["isError"] == true,
    result["content"][0]["text"]
      .as_str()
      .unwrap_or_default()
      .to_owned(),
  )
}

fn first_turn() -> tempfile::TempDir {
  let home = tempfile::TempDir::new().unwrap();
  let source = "alpha\nbeta\ngamma\n";
  std::fs::write(home.path().join("notes.txt"), source).unwrap();
  let tag = eukhe_docs::file_hash(source);
  let script = json!({ "responses": [
      call("read", &json!({ "i": "Reading notes", "path": "notes.txt" }), "call-read"),
      call(
          "edit",
          &json!({ "i": "Fixing beta", "input": format!("[notes.txt#{tag}]\nPUT 2.=2:\n+BETA") }),
          "call-edit",
      ),
      "first done",
  ]});
  run_turn(home.path(), &["-p", "fix beta"], &script);
  assert_eq!(
    std::fs::read_to_string(home.path().join("notes.txt")).unwrap(),
    "alpha\nBETA\ngamma\n"
  );
  home
}

fn second_turn(home: &Path, text: &str) {
  let tag = eukhe_docs::file_hash(text);
  let script = json!({ "responses": [
      call(
          "edit",
          &json!({ "i": "Fixing gamma", "input": format!("[notes.txt#{tag}]\nPUT 3.=3:\n+GAMMA") }),
          "call-edit-2",
      ),
      "second done",
  ]});
  run_turn(home, &["-p", "-c", "now gamma"], &script);
}

#[test]
fn a_continued_turn_edits_the_lines_the_last_turn_showed() {
  let home = first_turn();
  second_turn(home.path(), "alpha\nBETA\ngamma\n");
  let (is_error, text) = last_tool_result(home.path());
  assert_eq!(
    (
      is_error,
      std::fs::read_to_string(home.path().join("notes.txt")).unwrap()
    ),
    (false, "alpha\nBETA\nGAMMA\n".to_owned()),
    "{text}"
  );
}

#[test]
fn a_continued_turn_cannot_edit_a_file_changed_since() {
  let home = first_turn();
  let changed = "alpha\nchanged elsewhere\ngamma\n";
  std::fs::write(home.path().join("notes.txt"), changed).unwrap();
  second_turn(home.path(), changed);
  let (is_error, text) = last_tool_result(home.path());
  assert_eq!(
    (
      is_error,
      text.contains("never displayed"),
      std::fs::read_to_string(home.path().join("notes.txt")).unwrap()
    ),
    (true, true, changed.to_owned()),
    "{text}"
  );
}
