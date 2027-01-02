use super::*;
use eukhe_core::resources::SystemPromptInput;

#[test]
fn create_cannot_select_another_storage_through_the_session_id() {
  let dir = tempfile::tempdir().unwrap();
  let sessions = dir.path().join("sessions");
  let mut payload = json!({"cwd": dir.path(), "sessionDir": sessions});
  for id in [
    ".",
    "..",
    "../other",
    "/other",
    "other/chat",
    "other\\chat",
    "a\0b",
  ] {
    payload["sessionId"] = json!(id);
    assert!(matches!(
      CreateParams::parse(&payload, dir.path()),
      Err(CreatePayloadError::InvalidSessionId)
    ));
  }
  payload["sessionId"] = json!("café-1");
  let params = CreateParams::parse(&payload, dir.path()).unwrap();
  assert_eq!(
    params.storage().1.directory().as_deref(),
    Some(sessions.join("café-1").as_path())
  );

  let explicit = dir.path().join("other/chat");
  payload["sessionId"] = json!("ignored/name");
  payload["sessionPath"] = json!(explicit);
  let params = CreateParams::parse(&payload, dir.path()).unwrap();
  assert_eq!(
    params.storage().1.directory().as_deref(),
    Some(explicit.as_path())
  );
}

/// A string is prompt text and `{"file": ...}` is a file, in the
/// order given; any other shape is an error, not a dropped input.
#[test]
fn create_payload_prompt_inputs_are_typed() {
  let agent_dir = tempfile::tempdir().expect("tempdir");
  // The worker refuses a cwd that does not exist.
  let cwd = tempfile::tempdir().expect("cwd");
  let payload = json!({
      "cwd": cwd.path(),
      "systemPrompt": { "file": "/work/SYSTEM.md" },
      "appendSystemPrompt": ["One.", { "file": "/notes/extra.md" }],
  });
  let params = CreateParams::parse(&payload, agent_dir.path()).expect("parse");
  assert_eq!(
    (
      params.prompt.custom_system_prompt,
      params.prompt.append_system_prompt
    ),
    (
      Some(SystemPromptInput::File {
        file: PathBuf::from("/work/SYSTEM.md"),
      }),
      vec![
        SystemPromptInput::Text("One.".to_string()),
        SystemPromptInput::File {
          file: PathBuf::from("/notes/extra.md"),
        },
      ],
    )
  );
  let bad = json!({ "cwd": cwd.path(), "systemPrompt": 5 });
  let Err(error) = CreateParams::parse(&bad, agent_dir.path()) else {
    panic!("a number is not a system prompt input");
  };
  let error = error.to_string();
  assert!(error.starts_with("Invalid systemPrompt: "), "{error}");
}

/// An in-process worker over `dir` whose sessions run a faux script
/// with the chat memory.
fn chat_worker(dir: &Path) -> Arc<Worker> {
  std::fs::create_dir_all(dir.join("agent")).expect("agent dir");
  Arc::new(Worker::new(
    super::super::WorkerConfig {
      socket_path: dir.join("worker.sock"),
      supervisor_socket_path: PathBuf::new(),
      token: "token".to_string(),
      worker_instance_id: String::new(),
      active_session_id: "worker-child".to_string(),
      agent_dir: dir.join("agent"),
      recovery_journal_path: dir.join("recovery.jsonl"),
      script: Some(json!({ "modelId": "faux-1", "chatMemory": true, "responses": ["ack"] })),
    },
    None,
  ))
}

#[tokio::test]
async fn a_blocked_legacy_worker_reopens_with_its_name_after_recovery() -> anyhow::Result<()> {
  let dir = tempfile::tempdir()?;
  let worker = chat_worker(dir.path());
  let id = "0192a000-0000-7000-8000-00000000c0de";
  let sessions = dir.path().join("sessions");
  let storage = sessions.join(id);
  std::fs::create_dir_all(&storage)?;
  let file = storage.with_added_extension("jsonl");
  let header = json!({
    "type": "session", "version": 3, "id": id, "cwd": dir.path(),
    "timestamp": "2026-01-01T00:00:00.000Z",
  });
  let name = json!({
    "type": "session_info", "id": "n", "name": "recovered", "parentId": null,
    "timestamp": "2026-01-01T00:00:01.000Z",
  });
  let history = format!("{header}\n{name}\n");
  std::fs::write(&file, &history)?;
  let payload = json!({ "cwd": dir.path(), "sessionPath": storage });
  let refused = worker.dispatch("create", &payload).await;
  assert!(!refused.success, "{refused:?}");
  assert!(refused
    .error
    .as_deref()
    .is_some_and(|error| error.contains("already exists")));
  std::fs::remove_dir(&storage)?;
  let opened = worker.dispatch("create", &payload).await;
  assert!(opened.success, "{opened:?}");
  let hosted = worker
    .session
    .get()
    .ok_or_else(|| anyhow::anyhow!("no hosted session"))?;
  assert_eq!(
    meta::read_session_meta(hosted.harness(), &BACKGROUND_CONTEXT)
      .await?
      .name
      .as_deref(),
    Some("recovered")
  );
  assert_eq!(std::fs::read_to_string(file)?, history);
  let closed = worker.dispatch("kill", &json!({})).await;
  assert!(closed.success, "{closed:?}");
  Ok(())
}

/// Whether the session `worker` hosts is main's worker: it has the chat
/// view (a memory tree) and the worker doctrine.
async fn is_main_worker(worker: &Worker) -> (bool, bool) {
  let tree = worker.dispatch("get_memory_tree", &json!({})).await;
  let prompt = worker.dispatch("get_system_prompt", &json!({})).await;
  assert!(tree.success && prompt.success, "{tree:?} {prompt:?}");
  (
    !tree.data.expect("tree")["tree"].is_null(),
    prompt.data.expect("prompt")["systemPrompt"]
      .as_str()
      .expect("systemPrompt")
      .contains("You are the worker:"),
  )
}

/// A stopped worker woken by a message reopens from its storage alone
/// (the wake's create names no lineage): it is still main's worker.
#[tokio::test]
async fn a_stopped_worker_woken_again_keeps_its_worker_flag() {
  let dir = tempfile::tempdir().expect("tempdir");
  let sessions = dir.path().join("sessions");
  let session_id = "0192a000-0000-7000-8000-00000000c0de";
  let spawned = chat_worker(dir.path());
  let created = spawned
    .dispatch(
      "create",
      &json!({
          "cwd": dir.path(),
          "sessionDir": sessions,
          "sessionId": session_id,
          "rlmDepth": 1,
          "rlmMaxDepth": 3,
          "parentSessionPath": dir.path().join("main-session"),
          "runtimeMetadata": {
              "kind": "subagent",
              "rlmChildId": "sub-0000c0de",
              "parentActiveSessionId": "main-live",
              "rlmDepth": 1,
              "worker": true,
          },
      }),
    )
    .await;
  assert!(created.success, "create failed: {created:?}");
  let spawned_flag = is_main_worker(&spawned).await;
  let stopped = spawned.dispatch("kill", &json!({})).await;
  assert!(stopped.success, "kill failed: {stopped:?}");

  // The wake's create: the stored session and its depth, nothing else.
  let woken = chat_worker(dir.path());
  let reopened = woken
    .dispatch(
      "create",
      &json!({
          "sessionPath": sessions.join(session_id),
          "cwd": dir.path(),
          "rlmDepth": 1,
      }),
    )
    .await;
  assert!(reopened.success, "wake create failed: {reopened:?}");
  let woken_parent = lock_core(&woken.core).parent();
  assert_eq!(
    (spawned_flag, is_main_worker(&woken).await, woken_parent),
    ((true, true), (true, true), Some("main-live".to_owned()))
  );
}

/// A tree node's spawn metadata reaches its role and its summary: the
/// role, scope and path, and the status of a node that has not run.
#[tokio::test]
async fn a_tree_node_create_carries_its_place_to_the_summary() {
  let dir = tempfile::tempdir().expect("tempdir");
  let worker = chat_worker(dir.path());
  let place = TreePlace {
    role: eukhe_types::daemon::agent_tree::TreeRole::Left,
    scope: vec!["crates/eukhe-tui".to_string()],
    path: "L".to_string(),
    deadline: None,
  };
  let mut metadata = json!({
      "kind": "subagent",
      "rlmChildId": "sub-0000c0de",
      "parentActiveSessionId": "main-live",
  });
  for (key, value) in serde_json::to_value(&place)
    .expect("place")
    .as_object()
    .expect("object")
  {
    metadata[key] = value.clone();
  }
  let payload = json!({
      "cwd": dir.path(),
      "sessionDir": dir.path().join("sessions"),
      "rlmDepth": 1,
      "parentSessionPath": dir.path().join("main-session"),
      "runtimeMetadata": metadata,
  });
  let params = CreateParams::parse(&payload, &dir.path().join("agent")).expect("parse");
  assert_eq!(params.tree, Some(place.clone()));
  let created = worker.dispatch("create", &payload).await;
  assert!(created.success, "create failed: {created:?}");
  let summary = {
    let core = lock_core(&worker.core);
    worker.summary_snapshot_locked(&core)
  }
  .finish();
  assert_eq!(
    (
      summary.tree_role,
      summary.tree_scope,
      summary.tree_path,
      summary.tree_status
    ),
    (
      Some(place.role),
      Some(place.scope),
      Some(place.path),
      Some(eukhe_types::daemon::agent_tree::TreeStatus::Finished)
    )
  );
}
