use eukhe_chord::json::{to_json, JsonValue};
use serde::{Deserialize, Serialize};

use super::*;
use crate::harness::types::ToolDiagnosticSeverity;
use crate::types::{ConversationId, EntryHead, EntryId};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Note {
  text: String,
}

static NOTE: Entry<Note> = if let Ok(token) = define_entry("t.note") {
  token
} else {
  panic!("invalid entry kind")
};
static MARKER: Entry = if let Ok(token) = Entry::define("t.marker") {
  token
} else {
  panic!("invalid entry kind")
};

fn record(kind: &str, data: Option<JsonValue>) -> EntryRecord {
  EntryRecord {
    model: None,
    data,
    edits: None,
    kind: kind.to_owned(),
    id: EntryId::from_number(3),
    conversation_id: ConversationId::from_number(1),
    head: None,
    by_task_id: None,
  }
}

#[test]
fn rejects_empty_entry_kinds() {
  assert_eq!(
    define_entry::<NoData>("").unwrap_err().to_string(),
    "Entry kind must be a non-empty string"
  );
}

#[test]
fn types_typed_entries() {
  let note = NOTE
    .narrow(record(
      "t.note",
      Some(JsonValue::parse(r#"{"text":"x"}"#).unwrap()),
    ))
    .unwrap()
    .unwrap();
  assert_eq!(note.data().text, "x");
  assert_eq!(note.kind, "t.note");
  assert!(NOTE.narrow(record("t.marker", None)).unwrap().is_none());
  assert!(NOTE.narrow(record("t.note", None)).is_err());
  let marker = MARKER.narrow(record("t.marker", None)).unwrap().unwrap();
  assert_eq!(*marker.data(), NoData);

  assert!(NOTE.is(Some(&record("t.note", None))));
  assert!(!NOTE.is(Some(&record("t.raw", None))));
  assert!(!NOTE.is(None));

  let draft = NOTE
    .draft(&TypedEntryDraft {
      model: None,
      data: Note {
        text: "x".to_owned(),
      },
      head: None,
      edits: None,
    })
    .unwrap();
  assert_eq!(
    to_json(&draft).unwrap().to_string(),
    r#"{"kind":"t.note","data":{"text":"x"}}"#
  );
  let draft = MARKER
    .draft(&TypedEntryDraft {
      head: Some(EntryHead::SelfEntry),
      ..TypedEntryDraft::default()
    })
    .unwrap();
  assert_eq!(
    to_json(&draft).unwrap().to_string(),
    r#"{"kind":"t.marker","head":"self"}"#
  );
}

#[test]
fn defines_built_in_entries() {
  let kinds = [
    USER_ENTRY.kind(),
    ASSISTANT_ENTRY.kind(),
    SYSTEM_ENTRY.kind(),
    TOOL_RESULT_ENTRY.kind(),
    RESET_ENTRY.kind(),
    COMPACTION_ENTRY.kind(),
    DROP_ENTRY.kind(),
  ];
  assert_eq!(
    kinds,
    [
      "pi.user",
      "pi.assistant",
      "pi.system",
      "pi.tool-result",
      "pi.reset",
      "pi.compaction",
      "pi.drop"
    ]
  );
  let data = r#"{"diagnostics":[{"severity":"warn","code":"truncated","message":"truncated"},{"severity":"info","message":"ok"}]}"#;
  let result = TOOL_RESULT_ENTRY
    .narrow(record(
      "pi.tool-result",
      Some(JsonValue::parse(data).unwrap()),
    ))
    .unwrap()
    .unwrap();
  assert_eq!(
    result.data().diagnostics[0].severity,
    ToolDiagnosticSeverity::Warn
  );
  assert_eq!(to_json(result.data()).unwrap().to_string(), data);
  let compaction = COMPACTION_ENTRY.narrow(record(
    "pi.compaction",
    Some(JsonValue::parse(r#"{"reason":"overflow"}"#).unwrap()),
  ));
  assert_eq!(
    compaction.unwrap().unwrap().data().reason,
    CompactionReason::Overflow
  );
}
