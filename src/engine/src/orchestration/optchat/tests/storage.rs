use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use eukhe_chord::context::{with_cancel, Context};
use eukhe_durable::errors::StorageError;
use eukhe_durable::session::SessionError;
use eukhe_durable::storage::MemoryStorage;
use eukhe_durable::types::{
  AnyTaskRecord, ContextEdit, ContextEditAction, ConversationId, ConversationOwnership,
  ConversationQuery, ConversationRecord, Cursor, DocumentAddress, DocumentId, DocumentPoint,
  DocumentQuery, DocumentRecord, EntryDraft, EntryHead, EntryId, EntryQuery, EntryRecord, Page,
  Seq, Storage, StorageWrite, StoredDocument, StoredEntry, SubmissionId, SubmissionQuery,
  SubmissionRecord, TaskId, TaskQuery,
};
use eukhe_types::pi_ai::Message;
use futures::future::BoxFuture;
use futures::FutureExt;

use super::{
  answer, chat_lines, cx, describe, memory_peer, pinned_call, user, Kind, Logging, MemoryRole,
  Requests, Setup,
};

#[derive(Default)]
pub(super) struct CountingStorage {
  inner: MemoryStorage,
  rows: AtomicUsize,
  range_rows: AtomicUsize,
  range_pages: AtomicUsize,
}

impl CountingStorage {
  pub(super) fn take_counts(&self) -> (usize, usize, usize) {
    (
      self.rows.swap(0, Ordering::SeqCst),
      self.range_rows.swap(0, Ordering::SeqCst),
      self.range_pages.swap(0, Ordering::SeqCst),
    )
  }
}

impl Storage for CountingStorage {
  fn commit<'a>(
    &'a self,
    writes: &'a [StorageWrite],
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Seq, StorageError>> {
    self.inner.commit(writes, cx)
  }

  fn mint_id(&self) -> BoxFuture<'_, Result<u64, StorageError>> {
    self.inner.mint_id()
  }

  fn conversation<'a>(
    &'a self,
    id: ConversationId,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<ConversationRecord>, StorageError>> {
    self.inner.conversation(id, cx)
  }

  fn scan_conversations<'a>(
    &'a self,
    query: &'a ConversationQuery,
    limit: usize,
    cursor: Option<&'a Cursor>,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Page<ConversationRecord>, StorageError>> {
    self.inner.scan_conversations(query, limit, cursor, cx)
  }

  fn entry<'a>(
    &'a self,
    id: EntryId,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<StoredEntry>, StorageError>> {
    self.inner.entry(id, cx)
  }

  fn entry_in<'a>(
    &'a self,
    conversation_id: ConversationId,
    id: EntryId,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<StoredEntry>, StorageError>> {
    self.inner.entry_in(conversation_id, id, cx)
  }

  fn find_latest_head_marker<'a>(
    &'a self,
    conversation_id: ConversationId,
    at_or_before_entry_id: Option<EntryId>,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<EntryRecord>, StorageError>> {
    self
      .inner
      .find_latest_head_marker(conversation_id, at_or_before_entry_id, cx)
  }

  fn scan_entries<'a>(
    &'a self,
    query: &'a EntryQuery,
    limit: usize,
    cursor: Option<&'a Cursor>,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Page<EntryRecord>, StorageError>> {
    async move {
      let page = self.inner.scan_entries(query, limit, cursor, cx).await?;
      self.rows.fetch_add(page.items.len(), Ordering::SeqCst);
      if limit > 1 {
        self
          .range_rows
          .fetch_add(page.items.len(), Ordering::SeqCst);
        self.range_pages.fetch_add(1, Ordering::SeqCst);
      }
      Ok(page)
    }
    .boxed()
  }

  fn task<'a>(
    &'a self,
    id: TaskId,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<AnyTaskRecord>, StorageError>> {
    self.inner.task(id, cx)
  }

  fn scan_tasks<'a>(
    &'a self,
    query: &'a TaskQuery,
    limit: usize,
    cursor: Option<&'a Cursor>,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Page<AnyTaskRecord>, StorageError>> {
    self.inner.scan_tasks(query, limit, cursor, cx)
  }

  fn submission<'a>(
    &'a self,
    id: SubmissionId,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<SubmissionRecord>, StorageError>> {
    self.inner.submission(id, cx)
  }

  fn scan_submissions<'a>(
    &'a self,
    query: &'a SubmissionQuery,
    limit: usize,
    cursor: Option<&'a Cursor>,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Page<SubmissionRecord>, StorageError>> {
    self.inner.scan_submissions(query, limit, cursor, cx)
  }

  fn submission_by_request<'a>(
    &'a self,
    conversation_id: ConversationId,
    request_id: &'a str,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<SubmissionRecord>, StorageError>> {
    self
      .inner
      .submission_by_request(conversation_id, request_id, cx)
  }

  fn find_document<'a>(
    &'a self,
    address: &'a DocumentAddress,
    at: DocumentPoint,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<DocumentRecord>, StorageError>> {
    self.inner.find_document(address, at, cx)
  }

  fn document<'a>(
    &'a self,
    id: DocumentId,
    at: DocumentPoint,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<StoredDocument>, StorageError>> {
    self.inner.document(id, at, cx)
  }

  fn scan_documents<'a>(
    &'a self,
    query: &'a DocumentQuery,
    limit: usize,
    cursor: Option<&'a Cursor>,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Page<DocumentRecord>, StorageError>> {
    self.inner.scan_documents(query, limit, cursor, cx)
  }

  fn close<'a>(&'a self, cx: &'a Context) -> BoxFuture<'a, Result<(), StorageError>> {
    self.inner.close(cx)
  }
}

#[tokio::test]
async fn subagent_state_edits_extend_the_shared_range_without_stale_request_bytes() {
  let setup = Setup::new(MemoryRole::Subagent).await;
  let storage = Arc::new(CountingStorage::default());
  let session = setup.open(storage.clone(), Logging::Off).await;
  let root = session.root.id();
  let state = session
    .root
    .commit(
      move |tx| async move {
        for _ in 0..256 {
          tx.append_entry(root, EntryDraft::new("display")).await?;
        }
        tx.append_entry(
          root,
          EntryDraft {
            model: Some(vec![user("task", 1)]),
            ..EntryDraft::new("pi.user")
          },
        )
        .await?;
        tx.append_entry(
          root,
          EntryDraft {
            model: Some(vec![user("state A", 2)]),
            ..EntryDraft::new("state")
          },
        )
        .await
      },
      cx(),
    )
    .await
    .unwrap();
  let messages = vec![user("task", 1), user("state A", 2)];
  let initial = setup
    .chat
    .side_request(root, messages.clone(), cx())
    .await
    .unwrap();
  assert_eq!(
    initial.iter().map(describe).collect::<Vec<_>>(),
    ["user:task[cache]", "user:state A"]
  );
  storage.take_counts();
  for _ in 0..8 {
    let shaped = setup
      .chat
      .side_request(root, messages.clone(), cx())
      .await
      .unwrap();
    assert_eq!(
      serde_json::to_vec(&shaped).unwrap(),
      serde_json::to_vec(&initial).unwrap()
    );
  }
  assert_eq!(storage.take_counts(), (8, 0, 0));
  session
    .root
    .commit(
      move |tx| async move {
        tx.append_entry(
          root,
          EntryDraft {
            edits: Some(vec![ContextEdit {
              target: state.id,
              action: ContextEditAction::Replace {
                messages: vec![user("state B", 2)],
              },
            }]),
            ..EntryDraft::new("edit")
          },
        )
        .await
      },
      cx(),
    )
    .await
    .unwrap();
  storage.take_counts();
  let changed = setup
    .chat
    .side_request(root, vec![user("task", 1), user("state B", 2)], cx())
    .await
    .unwrap();
  assert_eq!(
    storage.take_counts(),
    (2, 1, 1),
    "only the new edit is scanned"
  );
  assert_eq!(
    changed.iter().map(describe).collect::<Vec<_>>(),
    ["user:task[cache]", "user:state B"]
  );
  assert_ne!(
    serde_json::to_vec(&changed).unwrap(),
    serde_json::to_vec(&initial).unwrap()
  );
  session
    .root
    .commit(
      move |tx| async move {
        tx.append_entry(
          root,
          EntryDraft {
            head: Some(EntryHead::SelfEntry),
            model: Some(vec![user("new task", 3)]),
            ..EntryDraft::new("pi.user")
          },
        )
        .await?;
        tx.append_entry(
          root,
          EntryDraft {
            model: Some(vec![user("state C", 4)]),
            ..EntryDraft::new("state")
          },
        )
        .await
      },
      cx(),
    )
    .await
    .unwrap();
  storage.take_counts();
  let reset = setup
    .chat
    .side_request(root, vec![user("new task", 3), user("state C", 4)], cx())
    .await
    .unwrap();
  assert_eq!(
    storage.take_counts(),
    (3, 2, 1),
    "a changed head derives its new range"
  );
  assert_eq!(
    reset.iter().map(describe).collect::<Vec<_>>(),
    ["user:new task[cache]", "user:state C"]
  );
  session.close(&setup).await;
}

#[tokio::test]
async fn held_back_suffixes_are_not_materialized_again_on_wake_or_flush() {
  let setup = Setup::new(MemoryRole::Root).await;
  let (entered, release) = setup.hold_before_prepare();
  setup
    .faux
    .set_responses(vec![Requests::default().step(answer("done"))]);
  let storage = Arc::new(CountingStorage::default());
  let session = setup.open(storage.clone(), Logging::On).await;
  session.submit("held").await;
  entered.notified().await;
  let root = session.root.id();
  session
    .root
    .commit(
      move |tx| async move {
        for index in 0..256 {
          tx.append_entry(
            root,
            EntryDraft {
              model: Some(vec![Message::Assistant(answer(&format!("held {index}")))]),
              ..EntryDraft::new("pi.assistant")
            },
          )
          .await?;
        }
        Ok(())
      },
      cx(),
    )
    .await
    .unwrap();
  setup.chat.flush(cx()).await.unwrap();
  storage.take_counts();
  for _ in 0..8 {
    setup.chat.wake();
    setup.chat.flush(cx()).await.unwrap();
  }
  let (rows, range_rows, _) = storage.take_counts();
  assert!(
    rows <= 16,
    "only one tail row per pass may be materialized: {rows}"
  );
  assert_eq!(range_rows, 0, "the held suffix must not be scanned");
  assert_eq!(
    chat_lines(&setup.chat_dir()),
    Vec::<(Kind, String)>::new(),
    "the run's unpinned suffix must not reach memory"
  );
  release.notify_one();
  session.root.wait_for_idle(cx()).await.unwrap();
  setup.chat.flush(cx()).await.unwrap();
  let lines = chat_lines(&setup.chat_dir());
  assert_eq!(lines.first(), Some(&(Kind::User, "held".to_string())));
  assert_eq!(lines.last(), Some(&(Kind::Eukhe, "done".to_string())));
  assert_eq!(
    lines[1..257],
    (0..256)
      .map(|index| (Kind::Eukhe, format!("held {index}")))
      .collect::<Vec<_>>()
  );
  session.close(&setup).await;
}

#[tokio::test]
async fn closing_after_a_cold_open_checkpoints_the_entire_session_once() {
  let setup = Setup::scoped();
  let seed = setup.open(setup.jsonl().await, Logging::Off).await;
  let root = seed.root.id();
  seed
    .root
    .commit(
      move |tx| async move {
        for index in 0..257 {
          tx.append_entry(
            root,
            EntryDraft {
              model: Some(vec![Message::Assistant(answer(&format!("row {index}")))]),
              ..EntryDraft::new("pi.assistant")
            },
          )
          .await?;
        }
        Ok(())
      },
      cx(),
    )
    .await
    .unwrap();
  seed.close(&setup).await;
  let opened = setup.open(setup.jsonl().await, Logging::On).await;
  opened.close(&setup).await;
  let resumed = setup.open(setup.jsonl().await, Logging::On).await;
  assert_eq!(resumed.cursor().await.lines, 257);
  setup.chat.flush(cx()).await.unwrap();
  assert_eq!(setup.memory.status().await.unwrap().messages, 257);
  assert_eq!(
    setup.memory.zoom(256, 1).await.unwrap().text,
    "256+0|eukhe: row 256"
  );
  resumed.close(&setup).await;
}

#[tokio::test]
async fn parked_keyed_appends_survive_flush_cancellation_and_ordered_follow_flush_stop() {
  let dir = tempfile::tempdir().unwrap();
  let mut peer = memory_peer::MemoryPeer::open(&dir.path().join("chat")).await;
  let setup = Setup::with_memory(MemoryRole::Root, dir, peer.memory.clone());
  let (entered, _release) = setup.hold_before_prepare();
  let storage = Arc::new(CountingStorage::default());
  let mut session = setup.open(storage.clone(), Logging::On).await;
  let root = session.root.id();
  storage.take_counts();
  session
    .root
    .commit(
      move |tx| async move {
        for index in 0..520 {
          tx.append_entry(
            root,
            EntryDraft {
              model: Some(vec![Message::Assistant(answer(&format!("row {index}")))]),
              ..EntryDraft::new("pi.assistant")
            },
          )
          .await?;
        }
        Ok(())
      },
      cx(),
    )
    .await
    .unwrap();
  peer.wait_for_append().await;
  let other = session
    .harness
    .create_conversation(
      eukhe_durable::harness::types::ConversationCreateOptions::new(
        ConversationOwnership::Ownerless,
      ),
      cx(),
    )
    .await
    .unwrap();
  let other_id = other.id();
  session
    .harness
    .commit(
      move |tx| async move {
        for (conversation, text) in [(root, "late"), (other_id, "other")] {
          tx.append_entry(
            conversation,
            EntryDraft {
              model: Some(vec![Message::Assistant(answer(text))]),
              ..EntryDraft::new("pi.assistant")
            },
          )
          .await?;
        }
        Ok(())
      },
      cx(),
    )
    .await
    .unwrap();
  session.submit("held by the new run").await;
  entered.notified().await;
  assert!(pinned_call(&session.harness, root, cx())
    .await
    .unwrap()
    .is_none());
  for _ in 0..1_000 {
    setup.chat.wake();
  }
  let mut flush = Box::pin(setup.chat.flush(cx()));
  assert!(futures::poll!(flush.as_mut()).is_pending());
  let (cancelled_cx, cancel) = with_cancel(cx());
  let mut cancelled = std::pin::pin!(setup.chat.flush(&cancelled_cx));
  assert!(futures::poll!(cancelled.as_mut()).is_pending());
  cancel.cancel(None);
  assert!(
    matches!(
      futures::poll!(cancelled.as_mut()),
      std::task::Poll::Ready(Err(SessionError::Aborted(_)))
    ),
    "cancelling the caller must not wait for the parked append"
  );
  let mut stopped = session.logger.take().unwrap().stop();
  assert!(futures::poll!(stopped.as_mut()).is_pending());
  peer.release();
  flush.await.unwrap();
  stopped.await;
  let requests = peer.requests();
  let appends: Vec<_> = requests
    .iter()
    .filter(|request| request["op"] == "append")
    .collect();
  assert_eq!(appends.len(), 522);
  for (seq, request) in appends[..521].iter().enumerate() {
    let expected = if seq == 520 {
      "late".to_string()
    } else {
      format!("row {seq}")
    };
    assert_eq!(request["text"], expected);
    assert_eq!(
      request["key"],
      serde_json::json!({ "scope": format!("session/{root}"), "seq": seq })
    );
  }
  assert_eq!(appends[521]["text"], "other");
  assert_eq!(
    appends[521]["key"],
    serde_json::json!({ "scope": format!("session/{other_id}"), "seq": 0 })
  );
  let (rows, range_rows, _) = storage.take_counts();
  assert_eq!(range_rows, 522, "each eligible entry is materialized once");
  assert!(rows < 550, "redundant wakes must not add scans: {rows}");
  assert_eq!(session.cursor().await.lines, 521);
  session.close(&setup).await;
}
