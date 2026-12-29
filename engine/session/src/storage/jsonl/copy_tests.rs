use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_chord::json::{from_json, JsonValue};
use serde_json::json;

use super::*;
use crate::ids::mint;
use crate::storage::jsonl::{open_native_jsonl_storage, JsonlStorageOptions};
use crate::types::{DocumentId, DocumentPoint, Storage, StorageWrite, ROOT_CONVERSATION_ID};

fn cx() -> &'static Context {
  &BACKGROUND_CONTEXT
}

#[tokio::test]
async fn rejects_same_length_replacement_during_copy() {
  let dir = tempfile::tempdir().expect("tempdir");
  let source = dir.path().join("source");
  let target = dir.path().join("target");
  std::fs::create_dir(&source).expect("source");
  let main = source.join(MAIN_FILE);
  std::fs::write(&main, "one\n").expect("first log");
  let published = copy_without_main(&source, &target, &main)
    .await
    .expect("copy");
  let replacement = dir.path().join("new");
  std::fs::write(&replacement, "two\n").expect("replacement");
  std::fs::rename(replacement, &main).expect("replace");
  assert_eq!(
    finish_copy(&main, &target, published).await.expect("copy"),
    Snapshot::Torn
  );
}

fn storage_write(value: serde_json::Value) -> StorageWrite {
  from_json(&JsonValue::from(value)).expect("storage write")
}

#[tokio::test]
async fn judges_a_copy_torn_by_a_commit_published_mid_copy() {
  let dir = tempfile::tempdir().expect("tempdir");
  let source = dir.path().join("source");
  let writer = open_native_jsonl_storage(
    source.to_str().expect("utf-8"),
    cx(),
    JsonlStorageOptions::default(),
  )
  .await
  .expect("source");
  let root = json!({ "type": "conversation", "value": { "id": ROOT_CONVERSATION_ID.get() } });
  writer
    .commit(&[storage_write(root)], cx())
    .await
    .expect("root");
  let id: DocumentId = mint(&writer).await.expect("mint");
  let create = json!({
      "type": "document.create",
      "record": { "id": id.get(), "kind": "test.document", "scope": { "kind": "session" } },
      "content": { "kind": "base", "version": 1, "value": { "count": 0 } },
  });
  writer
    .commit(&[storage_write(create)], cx())
    .await
    .expect("create");

  let torn = dir.path().join("torn");
  let main = source.join(MAIN_FILE);
  let published = copy_without_main(&source, &torn, &main)
    .await
    .expect("copy");
  let delta = json!({
      "type": "document.change",
      "id": id.get(),
      "content": { "kind": "delta", "version": 1, "ops": [["s", ["count"], 1]] },
  });
  writer
    .commit(&[storage_write(delta)], cx())
    .await
    .expect("delta");
  assert_eq!(
    finish_copy(&main, &torn, published).await.expect("copy"),
    Snapshot::Torn
  );
  let error = open_native_jsonl_storage(
    torn.to_str().expect("utf-8"),
    cx(),
    JsonlStorageOptions::default(),
  )
  .await
  .expect_err("the torn copy lacks a confirmed record");
  assert_eq!(
    error.to_string(),
    format!("Missing confirmed sidecar record doc-{id}.jsonl at sequence 3")
  );

  let whole = dir.path().join("whole");
  copy_jsonl_storage(&source, &whole).await.expect("copy");
  let copy = open_native_jsonl_storage(
    whole.to_str().expect("utf-8"),
    cx(),
    JsonlStorageOptions::default(),
  )
  .await
  .expect("the retaken copy opens");
  assert_eq!(
    copy
      .document(id, DocumentPoint::Current, cx())
      .await
      .expect("copy document"),
    writer
      .document(id, DocumentPoint::Current, cx())
      .await
      .expect("source document")
  );
  copy.close(cx()).await.expect("close copy");
  writer.close(cx()).await.expect("close source");
}
