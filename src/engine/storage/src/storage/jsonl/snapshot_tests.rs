use eukhe_chord::context::BACKGROUND_CONTEXT;
use serde_json::{json, Value};

use super::*;
use crate::documents::{DocDefinition, SessionDoc};
use crate::ids::mint;
use crate::storage::jsonl::{open_native_jsonl_storage, JsonlCorruptionError, JsonlStorageOptions};
use crate::types::{DocumentId, Storage, StorageWrite, ROOT_CONVERSATION_ID};

fn write(value: Value) -> StorageWrite {
  from_json(&JsonValue::from(value)).expect("storage write")
}

fn document(version: u64) -> SessionDoc<Value> {
  SessionDoc::define(DocDefinition {
    kind: "test.document",
    version,
    initial: || json!({}),
    migrate: None,
    checkpoint_when: None,
  })
  .expect("document definition")
}

async fn open(dir: &str) -> JsonlSnapshot {
  JsonlSnapshot::open(dir, &BACKGROUND_CONTEXT)
    .await
    .expect("snapshot")
    .expect("existing log")
}

async fn collect(
  view: &JsonlSnapshot,
  id: ConversationId,
) -> Result<Vec<EntryRecord>, StorageError> {
  let mut entries = Vec::new();
  view
    .visit_entries(id, &BACKGROUND_CONTEXT, |entry| {
      entries.push(entry);
      true
    })
    .await?;
  Ok(entries)
}

#[tokio::test]
async fn missing_is_not_corruption_and_neither_creates_a_store() {
  let (_root, path) = crate::storage::test_support::store_path();
  let dir = path.to_str().expect("utf-8");
  assert!(JsonlSnapshot::open(dir, &BACKGROUND_CONTEXT)
    .await
    .expect("missing")
    .is_none());
  assert!(!path.exists());
  fs::create_dir(&path).expect("empty directory");
  assert!(JsonlSnapshot::open(dir, &BACKGROUND_CONTEXT)
    .await
    .expect("no log")
    .is_none());
  let main = path.join(MAIN_FILE);
  for partial in [b"".as_slice(), b"no complete marker"] {
    fs::write(&main, partial).expect("partial log");
    assert!(JsonlSnapshot::open(dir, &BACKGROUND_CONTEXT)
      .await
      .expect("no commit")
      .is_none());
    assert_eq!(fs::read(&main).expect("unchanged log"), partial);
  }
  let damaged = b"not JSON\npartial";
  fs::write(&main, damaged).expect("corrupt log");
  let error = JsonlSnapshot::open(dir, &BACKGROUND_CONTEXT)
    .await
    .expect_err("complete invalid line");
  assert!(matches!(error, StorageError::Failed(cause) if cause.is::<JsonlCorruptionError>()));
  let writer =
    open_native_jsonl_storage(dir, &BACKGROUND_CONTEXT, JsonlStorageOptions::default()).await;
  assert!(matches!(writer, Err(StorageError::Failed(cause)) if cause.is::<JsonlCorruptionError>()));
  assert_eq!(fs::read(main).expect("unchanged log"), damaged);
}

#[tokio::test]
async fn pending_records_and_torn_tails_are_repaired_only_by_a_writer() {
  let (_root, path) = crate::storage::test_support::store_path();
  let dir = path.to_str().expect("utf-8");
  let cx = &BACKGROUND_CONTEXT;
  let writer = crate::storage::test_support::jsonl(&path).await;
  let root = ROOT_CONVERSATION_ID.get();
  let mut batch = vec![write(json!({"type":"conversation", "value":{"id":root}}))];
  for id in 1000..1260 {
    batch.push(write(json!({
      "type":"entry", "value":{"id":id, "conversationId":root, "kind":"turn"}
    })));
  }
  writer.commit(&batch, cx).await.expect("entries");
  let before = open(dir).await;
  let main = path.join(MAIN_FILE);
  let committed = fs::read(&main).expect("committed");
  let id: DocumentId = mint(&*writer).await.expect("mint");
  let create = write(json!({
    "type":"document.create",
    "record":{"id":id.get(), "kind":"test.document", "scope":{"kind":"session"}},
    "content":{"kind":"base", "version":2, "value":{"count":1}}
  }));
  writer.commit(&[create], cx).await.expect("document");
  writer.close(cx).await.expect("close");
  assert_eq!(
    before
      .document(&document(2), (), cx)
      .await
      .expect("old document"),
    None
  );
  let after = open(dir).await;
  assert_eq!(
    after
      .document(&document(2), (), cx)
      .await
      .expect("document"),
    Some(json!({"count":1}))
  );
  assert!(after.document(&document(1), (), cx).await.is_err());
  let mut torn = committed.clone();
  torn.extend_from_slice(b"{\"format\":1");
  fs::write(&main, &torn).expect("lost marker");
  let sidecar = path.join(format!("doc-{id}.jsonl"));
  let unconfirmed = fs::read(&sidecar).expect("sidecar");
  let reclaim = path.join(format!("doc-{id}.jsonl.reclaim"));
  fs::write(&reclaim, b"unpublished").expect("scratch");
  let view = open(dir).await;
  assert_eq!(
    view.document(&document(2), (), cx).await.expect("pending"),
    None
  );
  let entries = collect(&view, ROOT_CONVERSATION_ID).await.expect("entries");
  assert!(entries.iter().map(|entry| entry.id.get()).eq(1000..1260));
  assert_eq!(fs::read(&main).expect("log"), torn);
  assert_eq!(fs::read(&sidecar).expect("pending"), unconfirmed);
  assert_eq!(fs::read(&reclaim).expect("scratch"), b"unpublished");
  let repaired = open_native_jsonl_storage(dir, cx, JsonlStorageOptions::default())
    .await
    .expect("recover");
  repaired.close(cx).await.expect("close");
  assert_eq!(fs::read(main).expect("repaired"), committed);
  assert_eq!(fs::metadata(sidecar).expect("truncated").len(), 0);
  assert!(!reclaim.exists());
}

#[tokio::test]
async fn snapshot_visits_indexed_fork_entries_in_order_and_stops_before_the_rest() {
  let (_root, path) = crate::storage::test_support::store_path();
  let dir = path.to_str().expect("utf-8");
  let cx = &BACKGROUND_CONTEXT;
  let writer = crate::storage::test_support::jsonl(&path).await;
  let root = ROOT_CONVERSATION_ID.get();
  let fork = ConversationId::from_number(5);
  let entry = |id: u64, conversation: u64, data: &str| {
    write(json!({
      "type": "entry", "value": {"id": id, "kind": "turn", "conversationId": conversation, "data": data}
    }))
  };
  let long = "α".repeat(40_000);
  writer
    .commit(
      &[
        write(json!({"type":"conversation", "value":{"id":root}})),
        entry(3, root, &long),
        entry(2, root, "first"),
        entry(4, root, "after fork"),
        write(
          json!({"type":"conversation","value":{"id":5,"parent":{"conversationId":root,"at":3}}}),
        ),
        entry(6, 5, "child"),
      ],
      cx,
    )
    .await
    .expect("fork");
  let before = open(dir).await;
  writer
    .commit(&[entry(7, 5, "later")], cx)
    .await
    .expect("append");
  let mut seen = Vec::new();
  before
    .visit_entries(fork, cx, |record| {
      seen.push(record.id.get());
      record.id.get() != 3
    })
    .await
    .expect("visit");
  assert_eq!(seen, [2, 3]);
  let entries = collect(&before, fork).await.expect("old generation");
  assert!(entries.iter().map(|record| record.id.get()).eq([2, 3, 6]));
  assert_eq!(
    entries[1].data.as_ref().and_then(JsonValue::as_str),
    Some(long.as_str())
  );
  let docs = JsonlSnapshot::open_documents(dir, cx)
    .await
    .expect("documents")
    .expect("log");
  assert!(collect(&docs, fork).await.is_err());
  let after = open(dir).await;
  assert!(collect(&after, fork)
    .await
    .expect("new generation")
    .iter()
    .map(|record| record.id.get())
    .eq([2, 3, 6, 7]));
}

#[tokio::test]
async fn replay_reopens_interleaved_sidecars_and_distinguishes_torn_from_complete_utf8() {
  let (_root, path) = crate::storage::test_support::store_path();
  let dir = path.to_str().expect("utf-8");
  let cx = &BACKGROUND_CONTEXT;
  let writer = crate::storage::test_support::jsonl(&path).await;
  let mut creates = Vec::new();
  let mut changes = Vec::new();
  for id in 2..16 {
    creates.push(write(json!({
      "type":"document.create", "record":{"id":id,"kind":format!("test.doc{id}"),"scope":{"kind":"session"}},
      "content":{"kind":"base","version":1,"value":{"n":0}}
    })));
    changes.push(write(json!({
      "type":"document.change", "id":id,
      "content":{"kind":"delta","version":1,"ops":[["s",["n"],id]]}
    })));
  }
  writer.commit(&creates, cx).await.expect("create");
  writer.commit(&changes, cx).await.expect("change");
  writer.close(cx).await.expect("close");
  let sidecar = path.join("doc-10.jsonl");
  let mut bytes = fs::read(&sidecar).expect("sidecar");
  let committed = bytes.len();
  bytes.resize(committed + 130_000, 0xff);
  bytes.push(b'\n');
  fs::write(&sidecar, &bytes).expect("corrupt");
  let error = JsonlSnapshot::open_documents(dir, cx)
    .await
    .expect_err("bad complete line");
  assert!(error
    .to_string()
    .contains("Invalid UTF-8 in complete doc-10.jsonl line 3"));
  bytes.pop();
  fs::write(&sidecar, &bytes).expect("torn");
  let reopened = open_native_jsonl_storage(dir, cx, JsonlStorageOptions::default())
    .await
    .expect("recover");
  assert_eq!(
    fs::metadata(&sidecar).expect("repaired").len(),
    committed as u64
  );
  for id in 2..16 {
    let stored = reopened
      .document(DocumentId::from_number(id), DocumentPoint::Current, cx)
      .await
      .expect("read")
      .expect("confirmed document");
    assert_eq!(stored.value.get("n"), Some(&JsonValue::from(json!(id))));
  }
}

#[tokio::test]
async fn recovery_keeps_the_entire_confirmed_suffix_after_an_interrupted_reclamation() {
  let (_root, path) = crate::storage::test_support::store_path();
  let dir = path.to_str().expect("utf-8");
  let cx = &BACKGROUND_CONTEXT;
  let writer = crate::storage::test_support::jsonl(&path).await;
  let sidecar = path.join("doc-2.jsonl");
  let create = write(json!({
    "type": "document.create", "record": {"id": 2, "kind":"test.document", "scope":{"kind":"session"}},
    "content": {"kind":"base", "version":1, "value":{"obsolete":true}}
  }));
  writer.commit(&[create], cx).await.expect("create");
  let mut interrupted = fs::read(&sidecar).expect("old base");
  let change = |content: Value| write(json!({"type":"document.change", "id":2, "content":content}));
  let text = "abcd".repeat(40_000);
  writer
    .commit(
      &[change(json!({
        "kind":"base", "version":2, "value":{"text":text, "n":0}
      }))],
      cx,
    )
    .await
    .expect("replace");
  writer
    .commit(
      &[change(json!({
        "kind":"delta", "version":2, "ops":[["s",["n"],1]]
      }))],
      cx,
    )
    .await
    .expect("delta");
  writer.close(cx).await.expect("close");
  let confirmed = fs::read(&sidecar).expect("confirmed suffix");
  interrupted.extend_from_slice(&confirmed);
  interrupted.extend_from_slice(b"{\"format\":1");
  fs::write(&sidecar, &interrupted).expect("restore old prefix and torn tail");
  let view = JsonlSnapshot::open_documents(dir, cx)
    .await
    .expect("snapshot")
    .expect("log");
  assert_eq!(
    view
      .document(&document(2), (), cx)
      .await
      .expect("current document"),
    Some(json!({"text": text, "n":1}))
  );
  assert_eq!(fs::read(&sidecar).expect("read-only"), interrupted);
  let recovered = open_native_jsonl_storage(dir, cx, JsonlStorageOptions::default())
    .await
    .expect("reclaim");
  recovered.close(cx).await.expect("close recovered");
  assert_eq!(fs::read(sidecar).expect("reclaimed"), confirmed);
}
