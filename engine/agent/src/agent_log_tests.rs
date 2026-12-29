use super::*;

#[test]
fn entries_carry_the_reserved_keys_after_the_caller_fields() {
  let dir = tempfile::tempdir().expect("temp dir");
  let path = dir.path().join("logs").join("agent.jsonl");
  let log = AgentLog::at(&path, "coding-agent.test");
  let mut fields = Map::new();
  fields.insert("level".to_string(), json!("spoofed"));
  fields.insert("path".to_string(), json!("/x.json"));
  log.log(AgentLogLevel::Warn, "theme failed", fields);
  let raw = std::fs::read_to_string(&path).expect("log written");
  let mut entry: Value = serde_json::from_str(raw.trim()).expect("one JSON line");
  let object = entry.as_object_mut().expect("object entry");
  assert!(object.remove("ts").is_some_and(|ts| ts.is_string()));
  assert_eq!(
    entry,
    json!({
        "level": "warn",
        "component": "coding-agent.test",
        "msg": "theme failed",
        "pid": std::process::id(),
        "path": "/x.json",
    })
  );
}
