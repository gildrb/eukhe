#![allow(clippy::large_futures)]
#![allow(
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]
// The fn-length threshold is a style gate, not correctness; the structure
// campaign owns the god-fn splits as a follow-up.
#![allow(clippy::too_many_lines)]
// API-shape opinions, not defects; the surfaces are deliberate.
#![allow(
  clippy::unnecessary_wraps,
  clippy::zero_sized_map_values,
  clippy::struct_excessive_bools,
  clippy::struct_field_names
)]
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

#[path = "support/command_client.rs"]
mod command_client;
#[path = "support/supervisor.rs"]
mod supervisor;
use supervisor::process::Daemon;
use supervisor::spawn_supervisor;

#[path = "../../../apps/cli/tests/support/durable_store.rs"]
mod durable_store;

type Client = command_client::Client<300, 300>;

struct Harness {
  dir: tempfile::TempDir,
  _supervisor: Daemon,
  client: Client,
  session_id: String,
}

fn setup(name: &str) -> Harness {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let session_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&session_dir).expect("session dir");
  let responses: Vec<Value> = (0..8)
    .map(|index| json!({ "text": format!("scripted reply {index}") }))
    .collect();
  let script = dir.path().join("faux.json");
  std::fs::write(
    &script,
    json!({ "engine": "faux", "responses": responses }).to_string(),
  )
  .expect("write faux script");
  let socket = dir.path().join(format!("{name}.sock"));
  let supervisor = spawn_supervisor(&socket, &agent_dir);
  let mut client = Client::connect_checked(&socket);
  client.send_command(
    "c1",
    &json!({
        "type": "create",
        "config": {
            "cwd": dir.path().to_string_lossy(),
            "sessionDir": session_dir.to_string_lossy(),
            "script": script.to_string_lossy(),
            "name": name,
        },
    }),
  );
  let created = client.read_response("c1");
  assert_eq!(created["success"], true, "create failed: {created}");
  let session_id = created["data"]["activeSessionId"]
    .as_str()
    .or_else(|| created["data"]["id"].as_str())
    .expect("active session id")
    .to_string();
  Harness {
    dir,
    _supervisor: supervisor,
    client,
    session_id,
  }
}

fn grown_fixture(dir: &Path, turns: usize) -> PathBuf {
  let fixture = dir.join("grown-import.jsonl");
  let mut lines = vec![json!({
      "type": "session",
      "id": "grown-import",
      "version": 3,
      "timestamp": "2026-01-01T00:00:00.000Z",
      "cwd": dir.to_string_lossy(),
      "rlmDepth": 0,
  })
  .to_string()];
  let mut parent: Option<String> = None;
  for turn in 0..turns {
    for (kind, id) in [
      ("user", format!("u{turn}")),
      ("assistant", format!("a{turn}")),
      ("tool_result", format!("t{turn}")),
    ] {
      let message = match kind {
        "user" => json!({
            "role": "user",
            "content": [{ "type": "text", "text": format!("please do task number {turn}") }],
            "timestamp": 1_789_976_028_471i64 + turn as i64,
        }),
        "assistant" => json!({
            "role": "assistant",
            "content": [
                { "type": "thinking", "thinking": format!("task {turn}: run the corpus command") },
                { "type": "text", "text": format!("Running the tool for task {turn}.") },
            ],
            "toolCalls": [{
                "id": format!("call-{turn}"),
                "name": "python",
                "arguments": { "code": format!("print('corpus {turn}')") },
            }],
            "api": "openai-completions",
            "provider": "local-inference",
            "model": "mock-1",
            "usage": {
                "input": 100, "output": 20, "cacheRead": 10, "cacheWrite": 0,
                "totalTokens": 130,
                "cost": { "input": 0.1, "output": 0.02, "cacheRead": 0, "cacheWrite": 0, "total": 0.12 },
            },
            "stopReason": "tool_calls",
            "timestamp": 1_789_976_028_471i64 + turn as i64,
        }),
        _ => json!({
            "role": "toolResult",
            "toolCallId": format!("call-{turn}"),
            "content": [{ "type": "text", "text": format!("corpus {turn}\n[0, 1, 2]\n") }],
            "isError": false,
            "timestamp": 1_789_976_028_471i64 + turn as i64,
        }),
      };
      let entry = json!({
          "type": "message",
          "id": id,
          "parentId": parent,
          "timestamp": "2026-01-01T00:00:01.000Z",
          "message": message,
      });
      parent = Some(id);
      lines.push(entry.to_string());
    }
  }
  std::fs::write(&fixture, lines.join("\n") + "\n").expect("write fixture");
  fixture
}

fn imported_transcript(harness: &Harness) -> durable_store::Transcript {
  durable_store::read_transcript(
    &harness
      .dir
      .path()
      .join("agent")
      .join("sessions")
      .join("grown-import"),
  )
}

fn entry_id(value: &Value) -> Option<String> {
  value.as_u64().map(|id| id.to_string())
}

#[test]
fn imported_session_compacts() {
  let mut harness = setup("import-compact");
  let fixture = grown_fixture(harness.dir.path(), 1200);

  harness.client.send_command(
    "i-1",
    &json!({
        "type": "import_jsonl",
        "activeSessionId": harness.session_id,
        "inputPath": fixture.to_string_lossy(),
        "cwdOverride": harness.dir.path().to_string_lossy(),
    }),
  );
  let imported = harness.client.read_response("i-1");
  assert_eq!(imported["success"], true, "import failed: {imported}");
  assert_eq!(imported["data"], json!({ "cancelled": false }));

  let transcript = imported_transcript(&harness);
  for kind in ["pi.user", "pi.assistant", "pi.tool-result"] {
    assert_eq!(
      transcript.of_kind(kind).len(),
      1200,
      "the imported {kind} rows persist"
    );
  }
  assert!(
    transcript
      .of_kind("pi.assistant")
      .iter()
      .all(|entry| entry["model"][0]["content"]
        .as_array()
        .is_some_and(|blocks| blocks.iter().any(|block| block["text"]
          .as_str()
          .is_some_and(|text| text.starts_with("Running the tool for task"))))),
    "the foreign-shape assistant rows survive the import with their content"
  );

  harness.client.send_command(
    "p-1",
    &json!({
        "type": "prompt_and_wait",
        "activeSessionId": harness.session_id,
        "message": "one turn on the imported session",
    }),
  );
  let turned = harness.client.read_response("p-1");
  assert_eq!(turned["success"], true, "prompt failed: {turned}");

  harness.client.send_command(
    "cp-1",
    &json!({ "type": "compact", "activeSessionId": harness.session_id }),
  );
  let compact = harness.client.read_response("cp-1");
  assert_eq!(
    compact["success"], true,
    "the imported session must compact: {compact}"
  );
  assert!(
    compact["data"]["summary"].is_string(),
    "the compact answers the TS result shape: {compact}"
  );
  let first_kept = compact["data"]["firstKeptEntryId"]
    .as_str()
    .unwrap_or_default()
    .to_owned();
  let transcript = imported_transcript(&harness);
  let position_of =
    |predicate: &dyn Fn(&Value) -> bool| transcript.entries.iter().position(predicate);
  let kept_at = position_of(&|entry| entry_id(&entry["id"]).as_deref() == Some(&first_kept))
    .unwrap_or_else(|| panic!("the kept entry is in the transcript: {compact}"));
  let first_turn_end = position_of(&|entry| {
    entry["kind"] == "pi.tool-result" && entry["model"][0]["toolCallId"] == "call-0"
  })
  .expect("the first imported turn's tool result");
  let prompt_at = position_of(&|entry| {
    entry["kind"] == "pi.user"
      && entry["model"][0]["content"][0]["text"] == "one turn on the imported session"
  })
  .expect("the post-import prompt");
  assert!(
    first_turn_end < kept_at && kept_at < prompt_at,
    "the cut keeps the recent tail of the imported transcript: {compact}"
  );

  let compactions = transcript.of_kind("pi.compaction");
  assert_eq!(
    compactions.len(),
    1,
    "the durable compaction entry: {compactions:?}"
  );
  assert_eq!(
    entry_id(&compactions[0]["head"]),
    Some(first_kept),
    "the durable entry records the same cut: {compactions:?}"
  );
}
