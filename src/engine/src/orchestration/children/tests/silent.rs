use super::*;
use eukhe_durable::storage::jsonl::{open_native_jsonl_storage, JsonlStorageOptions};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_silent_shared_child_retains_open_checks_without_claiming_success() {
  let setup = setup();
  let host = FakeHost::new();
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  let reply = spawn_turn(
    &opened,
    &setup,
    PROMPT,
    json!({ "report": "silent", "accept": [] }),
  )
  .await;
  assert!(reply.contains("rlm_child_id"), "{reply}");
  let children = read_children(&opened.harness, ROOT_CONVERSATION_ID, cx())
    .await
    .unwrap();
  let row = children.children.values().next().unwrap();
  eventually(|| async { !host.prompt_keys().is_empty() }).await;
  let mut verdict = RlmChildVerdict::pending(1);
  verdict.open.push("intent: stale".to_owned());
  lock(&host.state)
    .verdicts
    .insert(row.session_id.clone(), verdict);
  host.settle(
    &row.session_id,
    RlmChildRunState::Answered {
      answer_preview: Some("done".to_owned()),
    },
    None,
  );
  opened
    .harness
    .wait_for_task(TaskId::<Value>::from_number(row.task_id), cx())
    .await
    .unwrap();
  let result = handle(&opened, "rlm.collect", json!({})).await.unwrap();
  let child = &result["results"][0];
  assert_eq!(child["status"], "error");
  assert_eq!(child["answer_preview"], "done");
  assert!(child["acceptance"]
    .as_str()
    .unwrap()
    .contains("intent: stale"));
  assert_eq!(
    user_texts(&opened.root, "[child-").await,
    Vec::<String>::new()
  );
  opened.harness.close(cx()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_silent_child_settles_its_row_without_a_report() {
  let setup = setup();
  let host = FakeHost::new();
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  let reply = spawn_turn(
    &opened,
    &setup,
    PROMPT,
    json!({ "label": "scan api", "phase": "Scan", "report": "silent" }),
  )
  .await;
  assert!(reply.contains("rlm_child_id"), "{reply}");
  let row = read_children(&opened.harness, ROOT_CONVERSATION_ID, cx())
    .await
    .unwrap()
    .children
    .values()
    .last()
    .cloned()
    .expect("the spawn admitted a child");
  eventually(|| async { !host.prompt_keys().is_empty() }).await;
  let row = row_of(&opened.harness, row.task_id).await.unwrap();
  lock(&host.state)
    .answers
    .insert(row.session_id.clone(), "the full answer".to_owned());
  host.settle(
    &row.session_id,
    RlmChildRunState::Answered {
      answer_preview: Some("the full…".to_owned()),
    },
    None,
  );
  opened
    .harness
    .wait_for_task(TaskId::<Value>::from_number(row.task_id), cx())
    .await
    .unwrap();
  opened.root.wait_for_idle(cx()).await.unwrap();
  assert_eq!(
    super::super::child_activity(&opened.harness, ROOT_CONVERSATION_ID, cx())
      .await
      .unwrap(),
    super::super::ChildActivity {
      finished: 1,
      ..super::super::ChildActivity::default()
    }
  );
  assert_eq!(
    row_of(&opened.harness, row.task_id).await.unwrap(),
    ChildRow {
      label: "scan api".to_owned(),
      phase: Some("Scan".to_owned()),
      run: ChildRun::Done {
        answer_preview: Some("the full…".to_owned()),
        acceptance: row.run.acceptance().cloned(),
        error: None,
        settled: true,
        read: row.read(),
      },
      answer: None,
      ..row.clone()
    }
  );
  assert_eq!(
    user_texts(&opened.root, "[child-exited").await,
    Vec::<String>::new()
  );
  let answer = handle(&opened, "rlm.answer", json!({ "target": row.rlm_child_id }))
    .await
    .unwrap();
  assert_eq!(
    answer,
    json!({
        "status": "done",
        "settled": true,
        "sessionId": row.session_id,
        "answer": "the full answer",
        "error": null,
        "failure": null,
        "scopedHandback": null,
        "patch": null,
    })
  );
  opened.harness.close(cx()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_silent_child_posts_no_report() {
  let setup = setup();
  let host = FakeHost::new();
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  spawn_turn(&opened, &setup, PROMPT, json!({ "report": "silent" })).await;
  let row = read_children(&opened.harness, ROOT_CONVERSATION_ID, cx())
    .await
    .unwrap()
    .children
    .values()
    .last()
    .cloned()
    .expect("the spawn admitted a child");
  eventually(|| async { !host.prompt_keys().is_empty() }).await;
  host.settle(
    &row.session_id,
    RlmChildRunState::Failed {
      failure: eukhe_types::input_origin::ChildFailure::Aborted,
      error: "boom".to_owned(),
    },
    None,
  );
  opened
    .harness
    .wait_for_task(TaskId::<Value>::from_number(row.task_id), cx())
    .await
    .unwrap();
  opened.root.wait_for_idle(cx()).await.unwrap();
  let settled = row_of(&opened.harness, row.task_id).await.unwrap();
  assert_eq!(
    (
      settled.status(),
      settled.run.error().map(str::to_owned),
      settled.settled()
    ),
    (ChildStatus::Error, Some("boom".to_owned()), true)
  );
  assert_eq!(
    user_texts(&opened.root, "[child-").await,
    Vec::<String>::new()
  );
  opened.harness.close(cx()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn legacy_full_answers_migrate_without_promoting_previews_to_results() {
  async fn open_jsonl(path: &std::path::Path) -> Arc<dyn Storage> {
    Arc::new(
      open_native_jsonl_storage(
        path.to_str().expect("UTF-8 test path"),
        cx(),
        JsonlStorageOptions::default(),
      )
      .await
      .expect("the JSONL storage opens"),
    )
  }

  let setup = setup();
  let host = FakeHost::new();
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("session.jsonl");
  let opened = open(open_jsonl(&path).await, &setup, Arc::clone(&host)).await;
  spawn_turn(&opened, &setup, PROMPT, json!({ "report": "silent" })).await;
  let row = read_children(&opened.harness, ROOT_CONVERSATION_ID, cx())
    .await
    .unwrap()
    .children
    .values()
    .last()
    .cloned()
    .unwrap();
  host.settle(
    &row.session_id,
    RlmChildRunState::Answered {
      answer_preview: Some("only a preview".to_owned()),
    },
    None,
  );
  opened
    .harness
    .wait_for_task(TaskId::<Value>::from_number(row.task_id), cx())
    .await
    .unwrap();
  let target = json!({ "target": row.rlm_child_id });
  let missing = handle(&opened, "rlm.answer", target.clone()).await.unwrap();
  assert!(missing["answer"].is_null());

  let mut legacy =
    serde_json::to_value(row_of(&opened.harness, row.task_id).await.unwrap()).unwrap();
  legacy["answer"] = json!("legacy complete answer");
  let task_id = row.task_id;
  opened
    .harness
    .commit(
      move |tx| async move {
        tx.doc(&super::super::registry::CHILDREN_DOC, ROOT_CONVERSATION_ID)
          .await?
          .child("children")?
          .set(task_id.to_string(), eukhe_chord::json::to_json(&legacy)?)?;
        Ok(())
      },
      cx(),
    )
    .await
    .unwrap();
  let old = handle(&opened, "rlm.answer", target.clone()).await.unwrap();
  assert_eq!(old["answer"], "legacy complete answer");
  opened
    .harness
    .commit(
      move |tx| async move {
        super::super::registry::tx_update_row(
          &tx,
          ROOT_CONVERSATION_ID,
          TaskId::from_number(task_id),
          super::super::registry::ChildRow::mark_read,
        )
        .await?;
        Ok(())
      },
      cx(),
    )
    .await
    .unwrap();
  assert!(row_of(&opened.harness, task_id)
    .await
    .unwrap()
    .answer
    .is_none());
  opened.harness.close(cx()).await.unwrap();

  let reopened = open(open_jsonl(&path).await, &setup, host).await;
  let migrated = handle(&reopened, "rlm.answer", target).await.unwrap();
  assert_eq!(migrated["answer"], "legacy complete answer");
  assert_eq!(
    user_texts(&reopened.root, "[child-exited").await,
    Vec::<String>::new()
  );
  reopened.harness.close(cx()).await.unwrap();
}
