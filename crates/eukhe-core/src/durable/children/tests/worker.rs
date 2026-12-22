//! Main's worker tools: the first `worker_assign` creates the worker with
//! the user's words verbatim; a later one re-tasks the settled worker
//! under a new task (its own prompt key, report ids and watch), carrying
//! only the messages since the last hand-over. Images and file references
//! go along with the words they came with.

use eukhe_types::pi_ai::ImageContent;

use super::*;
use crate::durable::children::host::PauseAction;
use crate::durable::children::requests::delete_child_row;
use crate::durable::children::worker_queue::{self, QueueTarget};
use crate::durable::children::{pause_workers, ChildMessageKind};

pub(super) fn call_tool(name: &str) -> FauxResponseStep {
  call_tool_with(name, JsonObject::new())
}

fn call_tool_with(name: &str, arguments: JsonObject) -> FauxResponseStep {
  FauxResponseStep::Message(Box::new(faux_assistant_message(
    faux_tool_call(name, arguments, None),
    FauxAssistantMessageOptions {
      stop_reason: Some(StopReason::ToolUse),
      ..FauxAssistantMessageOptions::default()
    },
  )))
}

pub(super) async fn say(opened: &Opened, text: &str) {
  say_content(opened, UserContent::Text(text.to_owned())).await;
}

async fn say_content(opened: &Opened, content: UserContent) {
  let submission = opened
    .root
    .submit(
      InputSubmissionDraft {
        request_id: None,
        content,
        when_busy: None,
        origin: eukhe_types::input_origin::InputOrigin::User,
        entry: None,
      },
      cx(),
    )
    .await
    .unwrap();
  submission.wait(cx()).await.unwrap();
}

/// What the host was asked to prompt: (key, prompt, kind, row id).
fn prompts(host: &FakeHost) -> Vec<(String, String, ChildMessageKind, String)> {
  lock(&host.state)
    .prompts
    .iter()
    .map(|prompt| {
      (
        prompt.idempotency_key.clone(),
        prompt.prompt.clone(),
        prompt.kind,
        prompt.row_id.clone(),
      )
    })
    .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn assign_creates_then_re_tasks_the_worker_with_the_users_words_once() {
  let setup = setup();
  let host = FakeHost::new();
  let storage = Arc::new(MemoryStorage::new());
  let opened = open(
    Arc::clone(&storage) as Arc<dyn Storage>,
    &setup,
    Arc::clone(&host),
  )
  .await;

  setup
    .faux
    .append_responses(vec![call_tool("worker_assign"), answer("handed")]);
  say(&opened, "build  the thing\nexactly so").await;
  let first = read_children(&opened.harness, ROOT_CONVERSATION_ID, cx())
    .await
    .unwrap()
    .children
    .values()
    .last()
    .cloned()
    .expect("the worker");
  assert_eq!(
    (first.session_name.as_str(), first.worker),
    ("worker", true)
  );
  assert!(lock(&host.state).spawns[0].worker);
  eventually(|| async { !prompts(&host).is_empty() }).await;

  // The worker's task ends; its report reaches main.
  setup.faux.append_responses(vec![answer("noted")]);
  host.settle(
    &first.session_id,
    RlmChildRunState::Answered {
      answer_preview: Some("built".to_owned()),
    },
    None,
  );
  eventually(|| async {
    row_of(&opened.harness, first.task_id)
      .await
      .is_some_and(|row| row.settled)
  })
  .await;
  opened.root.wait_for_idle(cx()).await.unwrap();

  // A second task: only the new message goes, under a new task.
  host.settle(&first.session_id, RlmChildRunState::Running, None);
  setup
    .faux
    .append_responses(vec![call_tool("worker_assign"), answer("handed again")]);
  say(&opened, "now the docs").await;
  let row = row_of(&opened.harness, first.task_id).await.unwrap();
  let second = row.task.expect("the re-task's task");
  assert_ne!(second, first.task_id);
  assert_eq!(
    (row.status, row.settled, row.worker),
    (ChildStatus::Running, false, true)
  );
  eventually(|| async { prompts(&host).len() == 2 }).await;
  assert_eq!(
    prompts(&host),
    vec![
      (
        format!("rlm:{}:prompt", first.task_id),
        "build  the thing\nexactly so".to_owned(),
        ChildMessageKind::Task,
        format!("spawn:{}", first.rlm_child_id),
      ),
      (
        format!("rlm:{second}:prompt"),
        "now the docs".to_owned(),
        ChildMessageKind::Task,
        format!("task:{second}"),
      ),
    ]
  );

  // The re-task reports under its own request ids.
  setup.faux.append_responses(vec![answer("noted again")]);
  host.settle(
    &first.session_id,
    RlmChildRunState::Answered {
      answer_preview: Some("documented".to_owned()),
    },
    None,
  );
  opened
    .harness
    .wait_for_task(TaskId::<Value>::from_number(second), cx())
    .await
    .unwrap();
  opened.root.wait_for_idle(cx()).await.unwrap();
  let reported = user_texts(&opened.root, "").await;
  assert!(
    reported.iter().any(|text| text.contains("documented")),
    "{reported:?}"
  );
  assert!(
    storage
      .submission_by_request(
        ROOT_CONVERSATION_ID,
        &report_request_id(TaskId::from_number(second), 1),
        cx(),
      )
      .await
      .unwrap()
      .is_some(),
    "the re-task's report goes under its own task id"
  );
  opened.harness.close(cx()).await.unwrap();
}

/// A finished worker reports its outcome, not idle, and the next task
/// re-tasks it instead of spawning another.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_finished_worker_reports_finished_and_the_next_task_reuses_it() {
  let setup = setup();
  let host = FakeHost::new();
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  setup
    .faux
    .append_responses(vec![call_tool("worker_assign"), answer("handed")]);
  say(&opened, "build it").await;
  let worker = read_children(&opened.harness, ROOT_CONVERSATION_ID, cx())
    .await
    .unwrap()
    .children
    .values()
    .last()
    .cloned()
    .expect("the worker");
  eventually(|| async { !prompts(&host).is_empty() }).await;
  setup.faux.append_responses(vec![answer("noted")]);
  host.settle(
    &worker.session_id,
    RlmChildRunState::Answered {
      answer_preview: Some("built".to_owned()),
    },
    None,
  );
  eventually(|| async {
    row_of(&opened.harness, worker.task_id)
      .await
      .is_some_and(|row| row.settled)
  })
  .await;
  opened.root.wait_for_idle(cx()).await.unwrap();
  let listed = crate::durable::children::list_workers(&opened.harness, ROOT_CONVERSATION_ID, cx())
    .await
    .unwrap();
  assert_eq!(
    listed.iter().map(|row| row.state).collect::<Vec<_>>(),
    vec![eukhe_types::daemon::WorkerRunState::Finished]
  );

  setup
    .faux
    .append_responses(vec![call_tool("worker_assign"), answer("handed again")]);
  say(&opened, "now the docs").await;
  let rows: Vec<String> = read_children(&opened.harness, ROOT_CONVERSATION_ID, cx())
    .await
    .unwrap()
    .children
    .values()
    .map(|row| row.session_name.clone())
    .collect();
  assert_eq!(
    (rows, host.spawn_keys().len(), prompts(&host).len()),
    (vec!["worker".to_owned()], 1, 2)
  );
  opened.harness.close(cx()).await.unwrap();
}

/// A fresh worker is another root: the first worker keeps its task while
/// the second starts on its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fresh_worker_runs_beside_a_busy_one() {
  let setup = setup();
  let host = FakeHost::new();
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  setup
    .faux
    .append_responses(vec![call_tool("worker_assign"), answer("handed")]);
  say(&opened, "build it").await;
  let mut fresh = JsonObject::new();
  fresh.insert("fresh".to_owned(), json!(true));
  setup.faux.append_responses(vec![
    call_tool_with("worker_assign", fresh),
    answer("started"),
  ]);
  say(&opened, "and something else").await;
  let rows: Vec<String> = read_children(&opened.harness, ROOT_CONVERSATION_ID, cx())
    .await
    .unwrap()
    .children
    .values()
    .map(|row| row.session_name.clone())
    .collect();
  let spawn = lock(&host.state).spawns[0].clone();
  assert_eq!(
    (rows, host.spawn_keys().len(), spawn.tree, spawn.workspace),
    (
      vec!["worker".to_owned(), "worker-2".to_owned()],
      2,
      Some(crate::durable::children::tree::root_place()),
      crate::child_workspace::WorkspaceMode::Shared,
    )
  );
  opened.root.wait_for_idle(cx()).await.unwrap();
  opened.harness.close(cx()).await.unwrap();
}

fn image(data: &str, mime_type: &str) -> ImageContent {
  ImageContent {
    data: data.to_owned(),
    mime_type: mime_type.to_owned(),
  }
}

/// The user's text block, then its images, as a prompt with pasted images
/// arrives.
fn words_with(text: &str, images: &[ImageContent]) -> UserContent {
  let mut blocks = vec![UserContentBlock::Text(TextContent::new(text.to_owned()))];
  blocks.extend(images.iter().cloned().map(UserContentBlock::Image));
  UserContent::Blocks(blocks)
}

/// What the worker was handed: (prompt, images), in order.
fn handed(host: &FakeHost) -> Vec<(String, Vec<ImageContent>)> {
  lock(&host.state)
    .prompts
    .iter()
    .map(|prompt| (prompt.prompt.clone(), prompt.images.clone()))
    .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hand_over_carries_the_users_images_and_file_references_once_in_order() {
  let setup = setup();
  let host = FakeHost::new();
  let opened = open(
    Arc::new(MemoryStorage::new()) as Arc<dyn Storage>,
    &setup,
    Arc::clone(&host),
  )
  .await;
  let (first, second, third) = (
    image("Zmlyc3Q=", "image/png"),
    image("c2Vjb25k", "image/jpeg"),
    image("dGhpcmQ=", "image/png"),
  );

  // The first task: one message with a file reference and an image (the
  // task's prompt reads the image back from main's transcript).
  setup
    .faux
    .append_responses(vec![call_tool("worker_assign"), answer("handed")]);
  say_content(
    &opened,
    words_with("fix @src/lib.rs like  this", std::slice::from_ref(&first)),
  )
  .await;
  eventually(|| async { handed(&host).len() == 1 }).await;

  // The running work gets two more images and a second reference as
  // context: only the new message's, in their order.
  let mut context = JsonObject::new();
  context.insert("kind".to_owned(), json!("context"));
  setup.faux.append_responses(vec![
    call_tool_with("worker_forward", context),
    answer("sent"),
  ]);
  say_content(
    &opened,
    words_with("and @docs/a.md:3-9 too", &[second.clone(), third.clone()]),
  )
  .await;
  eventually(|| async { handed(&host).len() == 2 }).await;
  assert_eq!(
    handed(&host),
    vec![
      (
        "fix @src/lib.rs like  this\n[image: image/png]".to_owned(),
        vec![first],
      ),
      (
        "and @docs/a.md:3-9 too\n[image: image/jpeg]\n[image: image/png]".to_owned(),
        vec![second, third],
      ),
    ]
  );
  // The rows show what went: each message's text, verbatim, and how many
  // images rode them (the TUI's forwarded rows read exactly this).
  let details: Vec<_> = lock(&host.state)
    .prompts
    .iter()
    .map(|prompt| prompt.details.clone().map(serde_json::Value::Object))
    .collect();
  assert_eq!(
    details,
    vec![
      Some(json!({
          "deliveryKind": "task",
          "userMessages": ["fix @src/lib.rs like  this\n[image: image/png]"],
          "images": 1,
          "worker": "worker",
      })),
      Some(json!({
          "deliveryKind": "context",
          "userMessages": ["and @docs/a.md:3-9 too\n[image: image/jpeg]\n[image: image/png]"],
          "images": 2,
          "worker": "worker",
      })),
    ]
  );
  opened.harness.close(cx()).await.unwrap();
}

/// `/auto` and `/autonomous` typed on main run on its worker, as typed;
/// before main has a worker there is none to run them on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn main_directors_run_on_the_worker() {
  use crate::durable::children::worker_session_command;
  let setup = setup();
  let host = FakeHost::new();
  let opened = open(
    Arc::new(MemoryStorage::new()) as Arc<dyn Storage>,
    &setup,
    Arc::clone(&host),
  )
  .await;
  let before = worker_session_command(
    &opened.harness,
    host.as_ref(),
    ROOT_CONVERSATION_ID,
    "/auto ship it",
    cx(),
  )
  .await
  .unwrap();
  assert_eq!(before, None);

  setup
    .faux
    .append_responses(vec![call_tool("worker_assign"), answer("handed")]);
  say(&opened, "build it").await;
  let worker = read_children(&opened.harness, ROOT_CONVERSATION_ID, cx())
    .await
    .unwrap()
    .children
    .values()
    .last()
    .cloned()
    .expect("the worker");
  for text in ["/auto ship it", "/autonomous on"] {
    let ran = worker_session_command(
      &opened.harness,
      host.as_ref(),
      ROOT_CONVERSATION_ID,
      text,
      cx(),
    )
    .await
    .unwrap();
    assert_eq!(ran.as_deref(), Some("worker"));
  }
  assert_eq!(
    lock(&host.state).commands,
    ["/auto ship it", "/autonomous on"]
      .map(|text| RlmChildCommandRequest {
        session_id: worker.session_id.clone(),
        text: text.to_owned(),
      })
      .to_vec()
  );
  opened.harness.close(cx()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_busy_worker_queues_the_next_task_and_runs_it_when_the_first_reports() {
  let setup = setup();
  let host = FakeHost::new();
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  setup
    .faux
    .append_responses(vec![call_tool("worker_assign"), answer("handed")]);
  say(&opened, "build it").await;
  eventually(|| async { prompts(&host).len() == 1 }).await;
  let worker = read_children(&opened.harness, ROOT_CONVERSATION_ID, cx())
    .await
    .unwrap()
    .children
    .values()
    .last()
    .cloned()
    .expect("the worker");

  setup
    .faux
    .append_responses(vec![call_tool("worker_assign"), answer("queued")]);
  say(&opened, "then the docs").await;
  let queued = worker_queue::read_state(&opened.harness, ROOT_CONVERSATION_ID, cx())
    .await
    .unwrap();
  assert_eq!(queued.queue.len(), 1);
  assert_eq!(queued.queue[0].target, QueueTarget::Any);
  assert_eq!(prompts(&host).len(), 1);

  setup.faux.append_responses(vec![answer("noted")]);
  host.settle(
    &worker.session_id,
    RlmChildRunState::Answered {
      answer_preview: Some("built".to_owned()),
    },
    None,
  );
  eventually(|| async { prompts(&host).len() == 2 }).await;
  assert_eq!(prompts(&host)[1].1, "then the docs");
  assert_eq!(
    worker_queue::read_state(&opened.harness, ROOT_CONVERSATION_ID, cx())
      .await
      .unwrap()
      .queue
      .len(),
    0
  );
  opened.root.wait_for_idle(cx()).await.unwrap();
  opened.harness.close(cx()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_paused_worker_tree_holds_the_queue_until_resume() {
  let setup = setup();
  let host = FakeHost::new();
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  setup
    .faux
    .append_responses(vec![call_tool("worker_assign"), answer("handed")]);
  say(&opened, "build it").await;
  eventually(|| async { prompts(&host).len() == 1 }).await;
  let worker = read_children(&opened.harness, ROOT_CONVERSATION_ID, cx())
    .await
    .unwrap()
    .children
    .values()
    .last()
    .cloned()
    .expect("the worker");
  setup.faux.append_responses(vec![answer("noted")]);
  host.settle(
    &worker.session_id,
    RlmChildRunState::Answered {
      answer_preview: Some("built".to_owned()),
    },
    None,
  );
  eventually(|| async {
    row_of(&opened.harness, worker.task_id)
      .await
      .is_some_and(|row| row.settled)
  })
  .await;
  opened.root.wait_for_idle(cx()).await.unwrap();

  pause_workers(
    &opened.harness,
    host.as_ref(),
    ROOT_CONVERSATION_ID,
    PauseAction::Pause,
    cx(),
  )
  .await
  .unwrap();
  setup
    .faux
    .append_responses(vec![call_tool("worker_assign"), answer("queued")]);
  say(&opened, "then the docs").await;
  assert_eq!(
    worker_queue::read_state(&opened.harness, ROOT_CONVERSATION_ID, cx())
      .await
      .unwrap()
      .queue
      .len(),
    1
  );
  assert_eq!(prompts(&host).len(), 1);

  pause_workers(
    &opened.harness,
    host.as_ref(),
    ROOT_CONVERSATION_ID,
    PauseAction::Resume,
    cx(),
  )
  .await
  .unwrap();
  eventually(|| async { prompts(&host).len() == 2 }).await;
  assert_eq!(prompts(&host)[1].1, "then the docs");
  opened.root.wait_for_idle(cx()).await.unwrap();
  opened.harness.close(cx()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_queued_spawn_returns_its_assignment_to_the_queue() {
  let setup = setup();
  let host = FakeHost::new();
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  pause_workers(
    &opened.harness,
    host.as_ref(),
    ROOT_CONVERSATION_ID,
    PauseAction::Pause,
    cx(),
  )
  .await
  .unwrap();
  let mut fresh = JsonObject::new();
  fresh.insert("fresh".to_owned(), json!(true));
  setup.faux.append_responses(vec![
    call_tool_with("worker_assign", fresh),
    answer("queued"),
  ]);
  say(&opened, "build it").await;
  assert_eq!(
    worker_queue::read_state(&opened.harness, ROOT_CONVERSATION_ID, cx())
      .await
      .unwrap()
      .queue
      .len(),
    1
  );
  lock(&host.state).spawn_error = Some("host down".to_owned());
  pause_workers(
    &opened.harness,
    host.as_ref(),
    ROOT_CONVERSATION_ID,
    PauseAction::Resume,
    cx(),
  )
  .await
  .unwrap();
  eventually(|| async {
    let queue = worker_queue::read_state(&opened.harness, ROOT_CONVERSATION_ID, cx())
      .await
      .unwrap();
    let children = read_children(&opened.harness, ROOT_CONVERSATION_ID, cx())
      .await
      .unwrap();
    host.spawn_keys().len() == 1
      && queue.queue.len() == 1
      && queue.queue[0].target == QueueTarget::Fresh
      && children.children.is_empty()
  })
  .await;
  lock(&host.state).spawn_error = None;
  pause_workers(
    &opened.harness,
    host.as_ref(),
    ROOT_CONVERSATION_ID,
    PauseAction::Pause,
    cx(),
  )
  .await
  .unwrap();
  pause_workers(
    &opened.harness,
    host.as_ref(),
    ROOT_CONVERSATION_ID,
    PauseAction::Resume,
    cx(),
  )
  .await
  .unwrap();
  eventually(|| async { prompts(&host).len() == 1 }).await;
  assert_eq!(prompts(&host)[0].1, "build it");
  opened.root.wait_for_idle(cx()).await.unwrap();
  opened.harness.close(cx()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deleting_a_worker_retargets_its_queue_to_a_fresh_worker() {
  let setup = setup();
  let host = FakeHost::new();
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  setup
    .faux
    .append_responses(vec![call_tool("worker_assign"), answer("handed")]);
  say(&opened, "build it").await;
  eventually(|| async { prompts(&host).len() == 1 }).await;
  let worker = read_children(&opened.harness, ROOT_CONVERSATION_ID, cx())
    .await
    .unwrap()
    .children
    .values()
    .last()
    .cloned()
    .expect("the worker");
  setup.faux.append_responses(vec![answer("noted")]);
  host.settle(
    &worker.session_id,
    RlmChildRunState::Answered {
      answer_preview: Some("built".to_owned()),
    },
    None,
  );
  eventually(|| async {
    row_of(&opened.harness, worker.task_id)
      .await
      .is_some_and(|row| row.settled)
  })
  .await;
  opened.root.wait_for_idle(cx()).await.unwrap();
  pause_workers(
    &opened.harness,
    host.as_ref(),
    ROOT_CONVERSATION_ID,
    PauseAction::Pause,
    cx(),
  )
  .await
  .unwrap();

  let mut targeted = JsonObject::new();
  targeted.insert("worker".to_owned(), json!("worker"));
  setup.faux.append_responses(vec![
    call_tool_with("worker_assign", targeted),
    answer("queued"),
  ]);
  say(&opened, "then the docs").await;
  assert!(matches!(
    worker_queue::read_state(&opened.harness, ROOT_CONVERSATION_ID, cx())
      .await
      .unwrap()
      .queue[0]
      .target,
    QueueTarget::Worker { .. }
  ));

  delete_child_row(
    &opened.harness,
    host.as_ref(),
    ROOT_CONVERSATION_ID,
    "worker",
    cx(),
  )
  .await
  .unwrap();
  let after_delete = worker_queue::read_state(&opened.harness, ROOT_CONVERSATION_ID, cx())
    .await
    .unwrap();
  assert_eq!(after_delete.queue.len(), 1);
  assert_eq!(after_delete.queue[0].target, QueueTarget::Any);
  assert_eq!(prompts(&host).len(), 1);

  pause_workers(
    &opened.harness,
    host.as_ref(),
    ROOT_CONVERSATION_ID,
    PauseAction::Resume,
    cx(),
  )
  .await
  .unwrap();
  eventually(|| async { prompts(&host).len() == 2 }).await;
  assert_eq!(prompts(&host)[1].1, "then the docs");
  assert_eq!(host.spawn_keys().len(), 2);
  assert!(prompts(&host)
    .iter()
    .all(|(_, _, _, row_id)| !row_id.contains(&worker.session_id)));
  opened.root.wait_for_idle(cx()).await.unwrap();
  opened.harness.close(cx()).await.unwrap();
}

/// A re-task with `items` replaces the worker's item list and keeps its
/// account: S2, accounted done in the first task, stays done; N1, new,
/// is left, so the second task hands back stopped with N1 only.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_re_task_replaces_the_items_and_keeps_the_account() {
  let setup = setup();
  let host = FakeHost::new();
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  setup
    .faux
    .append_responses(vec![call_tool("worker_assign"), answer("handed")]);
  say(&opened, "build the thing").await;
  let first = read_children(&opened.harness, ROOT_CONVERSATION_ID, cx())
    .await
    .unwrap()
    .children
    .values()
    .last()
    .cloned()
    .expect("the worker");
  eventually(|| async { !prompts(&host).is_empty() }).await;
  lock(&host.state).items.insert(
    first.session_id.clone(),
    ItemAccount {
      items: [("S2".to_owned(), ItemMark::Done)].into_iter().collect(),
    },
  );
  setup.faux.append_responses(vec![answer("noted")]);
  host.settle(
    &first.session_id,
    RlmChildRunState::Answered {
      answer_preview: Some("built".to_owned()),
    },
    None,
  );
  eventually(|| async {
    row_of(&opened.harness, first.task_id)
      .await
      .is_some_and(|row| row.settled)
  })
  .await;
  opened.root.wait_for_idle(cx()).await.unwrap();
  assert_eq!(
    row_of(&opened.harness, first.task_id).await.unwrap().status,
    ChildStatus::Done
  );

  host.settle(&first.session_id, RlmChildRunState::Running, None);
  let mut items = JsonObject::new();
  items.insert("items".to_owned(), json!(["S2", "N1"]));
  setup.faux.append_responses(vec![
    call_tool_with("worker_assign", items),
    answer("handed again"),
  ]);
  say(&opened, "now the docs").await;
  let second = row_of(&opened.harness, first.task_id)
    .await
    .unwrap()
    .task
    .expect("the re-task's task");
  eventually(|| async { prompts(&host).len() == 2 }).await;
  assert!(
    prompts(&host)[1]
      .1
      .starts_with("now the docs\n\nItems: S2, N1.\n"),
    "{:?}",
    prompts(&host)[1]
  );
  setup.faux.append_responses(vec![answer("noted again")]);
  host.settle(
    &first.session_id,
    RlmChildRunState::Answered {
      answer_preview: Some("documented".to_owned()),
    },
    None,
  );
  opened
    .harness
    .wait_for_task(TaskId::<Value>::from_number(second), cx())
    .await
    .unwrap();
  opened.root.wait_for_idle(cx()).await.unwrap();
  let row = row_of(&opened.harness, first.task_id).await.unwrap();
  assert_eq!(
    (row.status, row.stopped.map(|stopped| stopped.summary())),
    (
      ChildStatus::Stopped,
      Some("stopped: 1 of 2 items left: N1 (no account)".to_owned())
    )
  );
  opened.harness.close(cx()).await.unwrap();
}

async fn await_prompts(host: &FakeHost, count: usize) -> std::time::Duration {
  let start = std::time::Instant::now();
  while lock(&host.state).prompts.len() < count {
    assert!(
      start.elapsed() < std::time::Duration::from_secs(10),
      "prompts did not reach {count}"
    );
    tokio::time::sleep(std::time::Duration::from_micros(200)).await;
  }
  start.elapsed()
}

async fn wait_queue_len(harness: &Harness, len: usize) {
  eventually(|| async {
    worker_queue::read_state(harness, ROOT_CONVERSATION_ID, cx())
      .await
      .unwrap()
      .queue
      .len()
      == len
  })
  .await;
}

fn fresh_assign() -> JsonObject {
  let mut params = JsonObject::new();
  params.insert("fresh".to_owned(), json!(true));
  params
}

fn named_assign(worker: &str) -> JsonObject {
  let mut params = JsonObject::new();
  params.insert("worker".to_owned(), json!(worker));
  params
}

fn prompt_of(host: &FakeHost, index: usize) -> (String, String) {
  let prompts = &lock(&host.state).prompts;
  (
    prompts[index].prompt.clone(),
    prompts[index].session_id.clone(),
  )
}

fn completed() -> RlmChildRunState {
  RlmChildRunState::Answered {
    answer_preview: Some("done".to_owned()),
  }
}

/// Work conservation: a worker settling takes the oldest queued assignment it
/// can run in that same commit (skipping assignments pinned to a busy worker),
/// and no eligible assignment stays queued while a worker is free.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_settled_worker_takes_the_oldest_eligible_assignment_at_once() {
  let setup = setup();
  let host = FakeHost::new();
  lock(&host.state).fresh_prompt = true;
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  say_with(&setup, &opened, "first", call_tool("worker_assign")).await;
  await_prompts(&host, 1).await;
  say_with(
    &setup,
    &opened,
    "second",
    call_tool_with("worker_assign", fresh_assign()),
  )
  .await;
  await_prompts(&host, 2).await;
  let first = lock(&host.state).spawns[0].child.session_id.clone();
  let second = lock(&host.state).spawns[1].child.session_id.clone();

  say_with(
    &setup,
    &opened,
    "third",
    call_tool_with("worker_assign", named_assign("worker-2")),
  )
  .await;
  wait_queue_len(&opened.harness, 1).await;
  say_with(&setup, &opened, "fourth", call_tool("worker_assign")).await;
  wait_queue_len(&opened.harness, 2).await;
  say_with(&setup, &opened, "fifth", call_tool("worker_assign")).await;
  wait_queue_len(&opened.harness, 3).await;

  // Worker 1 frees up: the head (pinned to busy worker-2) stays; the next
  // eligible one runs on worker 1 in the same settle.
  setup.faux.append_responses(vec![answer("noted")]);
  host.settle(&first, completed(), None);
  await_prompts(&host, 3).await;
  assert_eq!(prompt_of(&host, 2), ("fourth".to_owned(), first.clone()));
  wait_queue_len(&opened.harness, 2).await;

  // Worker 2 frees up: it takes its own pinned assignment.
  setup.faux.append_responses(vec![answer("noted")]);
  host.settle(&second, completed(), None);
  await_prompts(&host, 4).await;
  assert_eq!(prompt_of(&host, 3), ("third".to_owned(), second.clone()));
  wait_queue_len(&opened.harness, 1).await;

  // Worker 1 finishes again: the last queued assignment starts at once.
  setup.faux.append_responses(vec![answer("noted")]);
  host.settle(&first, completed(), None);
  await_prompts(&host, 5).await;
  assert_eq!(prompt_of(&host, 4), ("fifth".to_owned(), first.clone()));
  wait_queue_len(&opened.harness, 0).await;

  setup
    .faux
    .append_responses(vec![answer("noted"), answer("noted")]);
  host.settle(&first, completed(), None);
  host.settle(&second, completed(), None);
  opened.root.wait_for_idle(cx()).await.unwrap();
  opened.harness.close(cx()).await.unwrap();
}

async fn say_with(setup: &Setup, opened: &Opened, text: &str, step: FauxResponseStep) {
  setup.faux.append_responses(vec![step, answer("noted")]);
  say(opened, text).await;
}

struct Schedule {
  latencies: Vec<std::time::Duration>,
  makespan: std::time::Duration,
}

/// One queued task starts per worker settle; measures the settle-to-prompt
/// latency and the makespan of draining `queued` tasks over `workers`.
async fn schedule_measurement(workers: usize, queued: usize) -> Schedule {
  let setup = setup();
  let host = FakeHost::new();
  lock(&host.state).fresh_prompt = true;
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  for index in 0..workers {
    let params = if index == 0 {
      JsonObject::new()
    } else {
      fresh_assign()
    };
    say_with(
      &setup,
      &opened,
      &format!("head {index}"),
      call_tool_with("worker_assign", params),
    )
    .await;
    await_prompts(&host, index + 1).await;
  }
  let sessions: Vec<String> = lock(&host.state)
    .spawns
    .iter()
    .map(|spawn| spawn.child.session_id.clone())
    .collect();
  for index in 0..queued {
    say_with(
      &setup,
      &opened,
      &format!("q{index}"),
      call_tool("worker_assign"),
    )
    .await;
    wait_queue_len(&opened.harness, index + 1).await;
  }
  let start = std::time::Instant::now();
  let mut latencies = Vec::with_capacity(queued);
  for index in 0..queued {
    let worker = &sessions[index % workers];
    setup.faux.append_responses(vec![answer("noted")]);
    let released = std::time::Instant::now();
    host.settle(worker, completed(), None);
    await_prompts(&host, workers + index + 1).await;
    assert_eq!(prompt_of(&host, workers + index).0, format!("q{index}"));
    latencies.push(released.elapsed());
  }
  let makespan = start.elapsed();
  setup
    .faux
    .append_responses((0..workers).map(|_| answer("noted")).collect());
  for session in &sessions {
    host.settle(session, completed(), None);
  }
  opened.root.wait_for_idle(cx()).await.unwrap();
  opened.harness.close(cx()).await.unwrap();
  Schedule {
    latencies,
    makespan,
  }
}

/// Measurement, not a gate: dispatch latency and makespan of a drained worker
/// queue. Run with `cargo nextest run -p eukhe-core --run-ignored only -E 'test(measure_worker_queue)' --no-capture`.
#[ignore = "measurement: prints scheduling latency and makespan; not a correctness gate"]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn measure_worker_queue_dispatch_latency_and_makespan() {
  for (workers, queued) in [(1usize, 6usize), (2, 6)] {
    let schedule = schedule_measurement(workers, queued).await;
    let mut sorted = schedule.latencies.clone();
    sorted.sort();
    let micros = |d: std::time::Duration| d.as_secs_f64() * 1e6;
    eprintln!(
      "workers={workers} queued={queued} dispatch_us min={:.0} median={:.0} max={:.0} makespan_ms={:.2}",
      micros(sorted[0]),
      micros(sorted[sorted.len() / 2]),
      micros(*sorted.last().unwrap()),
      schedule.makespan.as_secs_f64() * 1e3
    );
    assert_eq!(schedule.latencies.len(), queued);
  }
}
