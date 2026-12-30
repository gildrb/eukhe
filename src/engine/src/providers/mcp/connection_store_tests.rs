use super::*;

/// Per-call-site served-path oracle: the registry write goes through the
/// real `write_records` writer and takes exactly one fsync branch (the
/// registry holds connection state that is not refetchable), landing
/// the exact serialized document bytes.
#[test]
fn registry_write_takes_exactly_one_fsync() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("connections.json");
  let record = McpConnectionRecord {
    connection_id: "c1".to_string(),
    service_id: "acme".to_string(),
    endpoint: "https://acme.example/mcp".to_string(),
    label: "Acme".to_string(),
    status: McpConnectionStatus::Connected,
    created_at: 1,
    updated_at: 1,
    verified_at: Some(2),
    tool_count: Some(3),
    last_error: None,
    attempt_id: None,
  };
  let mut records = HashMap::new();
  records.insert(record.connection_id.clone(), record);
  let doc = serde_json::json!({
      "version": FILE_VERSION,
      "connections": records.iter().collect::<std::collections::BTreeMap<&String, &McpConnectionRecord>>(),
  });
  let expected = serde_json::to_string_pretty(&doc).unwrap();
  let before = crate::resources::settings::storage::opt_in_fsync_calls();
  write_records(&path, &records).unwrap();
  assert_eq!(
    crate::resources::settings::storage::opt_in_fsync_calls(),
    before + 1,
    "the registry write must flush the temp file before the rename"
  );
  assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
}

fn record(connection_id: &str) -> McpConnectionRecord {
  McpConnectionRecord {
    connection_id: connection_id.to_string(),
    service_id: "acme".to_string(),
    endpoint: "https://acme.example/mcp".to_string(),
    label: "Acme".to_string(),
    status: McpConnectionStatus::Connected,
    created_at: 1,
    updated_at: 1,
    verified_at: None,
    tool_count: None,
    last_error: None,
    attempt_id: None,
  }
}

/// A file of another version (a newer build wrote it) is refused: the
/// read-only open reports it, and `remove` fails and writes nothing.
#[test]
fn another_version_is_refused_and_never_rewritten() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("mcp-connections.json");
  let content = serde_json::to_string_pretty(&serde_json::json!({
      "version": 2,
      "connections": { "a": record("a"), "b": record("b") },
  }))
  .unwrap();
  std::fs::write(&path, &content).unwrap();
  let reason = format!(
    "{} has version 2; this build reads only version 1",
    path.display()
  );

  let mut store = McpConnectionStore::open(&path);
  assert_eq!(
    (store.records(), store.load_error()),
    (Vec::new(), Some(reason.as_str()))
  );
  let error = store.remove("a").unwrap_err().to_string();
  assert_eq!(error, reason);
  assert_eq!(std::fs::read_to_string(&path).unwrap(), content);
}

/// A file that is not JSON is refused: `upsert` fails and writes
/// nothing.
#[test]
fn a_corrupt_file_is_refused_and_never_rewritten() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("mcp-connections.json");
  let content = "{\"version\": 1, \"connections\": {";
  std::fs::write(&path, content).unwrap();

  let mut store = McpConnectionStore::open(&path);
  assert!(store.load_error().is_some());
  assert!(store.upsert(&record("c")).is_err());
  assert_eq!(std::fs::read_to_string(&path).unwrap(), content);
}

/// A good file: `remove` changes only its own record.
#[test]
fn remove_keeps_every_other_record() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("mcp-connections.json");
  let mut store = McpConnectionStore::open(&path);
  store.upsert(&record("a")).unwrap();
  store.upsert(&record("b")).unwrap();

  let mut other = McpConnectionStore::open(&path);
  other.remove("a").unwrap();
  store.load();
  assert_eq!(
    (store.records(), store.load_error()),
    (vec![record("b")], None)
  );
}
