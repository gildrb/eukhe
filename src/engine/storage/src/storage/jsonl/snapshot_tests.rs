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
  let entries = view
    .entries(ROOT_CONVERSATION_ID, cx)
    .await
    .expect("entries");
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
