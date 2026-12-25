use super::*;
use serde_json::json;

#[test]
fn streaming_live_targets_steer_and_idle_ones_take_the_plain_prompt() {
  let streaming = json!({ "activeSessionId": "w1", "isStreaming": true });
  let idle = json!({ "activeSessionId": "w1", "isStreaming": false });
  let saved = json!({ "sessionFile": "/s/w1.jsonl", "isStreaming": true });
  assert_eq!(
    [
      steer_when_streaming(&streaming),
      steer_when_streaming(&idle),
      steer_when_streaming(&saved),
    ],
    [Some(StreamingBehavior::Steer), None, None]
  );
}

/// The launch budget never rides a resume: the saved agent keeps its
/// own.
#[test]
fn the_resume_config_drops_an_existing_cwd_and_overrides_a_missing_one() {
  let base = json!({
      "cwd": "/view",
      "sessionDir": "/sessions",
      "budget": { "costMicros": 2_000_000 },
  });
  let dir = tempfile::TempDir::new().expect("temp dir");
  let existing = json!({ "cwd": dir.path().to_string_lossy() });
  assert_eq!(
    resume_config_for(&base, std::path::Path::new("/view"), &existing),
    (json!({ "sessionDir": "/sessions" }), None)
  );
  let missing = json!({ "cwd": "/gone/dir" });
  assert_eq!(
    resume_config_for(&base, std::path::Path::new("/view"), &missing),
    (
      json!({ "cwd": "/view", "sessionDir": "/sessions" }),
      Some("Original directory is missing (/gone/dir); opened in /view instead.".to_string())
    )
  );
}
