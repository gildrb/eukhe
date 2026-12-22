//! A child's task prompt and report delivery around a busy spawning call:
//! a call that spawns and then waits on the child sees it run, a user
//! message ends that wait while the child runs on, a queued report an
//! abort withdraws is delivered again, once, and one a close's abort
//! withdraws is left to the reopened session; a report the parent read
//! itself never wakes it.

use eukhe_chord::json::from_json;

use super::super::notice::ChildReport;
use super::super::task::{report_step, ChildCheckpoint, Fate, ReportStep};
use super::*;

/// The `spawn_collect_hold` tool's shared state: what its waits returned,
/// the cue for its call to read the child, and the gate that ends its
/// call.
#[derive(Default)]
pub(super) struct HeldSpawn {
  collected: Mutex<Option<Value>>,
  read_back: Mutex<Option<Value>>,
  ignore_messages: AtomicBool,
  read: tokio::sync::Notify,
  gate: tokio::sync::Notify,
}

/// A tool whose single call spawns a child, waits for it to settle
/// (`rlm.collect` with a timeout, as a detached job of its cell does: that
/// wait reads for nobody, so the child's report stays owed), records the
/// result, then holds the parent's turn until the gate opens or the call
/// is aborted. On the read cue the call itself collects the child (the
/// parent reads its outcome).
pub(super) fn spawn_collect_hold_tool(
  requests: HostRequestRegistry,
  held: Arc<HeldSpawn>,
) -> Arc<Extension> {
  let parameters: TSchema = Type::object(Vec::<(String, TSchema)>::new());
  let tool = define_tool(ToolRegistration::new(
    "spawn_collect_hold",
    "Spawn one RLM child, wait for it, then hold",
    parameters,
    move |_args, api, cx| {
      let spawn = requests.get("rlm.run").expect("rlm.run is registered");
      let collect = requests.get("rlm.collect").expect("rlm.collect");
      let held = Arc::clone(&held);
      async move {
        let handle = spawn(HostCall {
          data: json!({ "prompt": PROMPT, "kwargs": {} }),
          cell_source_code: None,
          call: Some(std::sync::Arc::clone(&api)),
          signal: None,
        })
        .await
        .unwrap();
        let targets = json!({
          "targets": [handle["rlm_child_id"]],
          "timeout_ms": 30_000,
          "ignore_messages": held.ignore_messages.load(Ordering::SeqCst),
        });
        let collected = collect(HostCall {
          data: targets.clone(),
          cell_source_code: None,
          call: None,
          signal: None,
        })
        .await
        .unwrap();
        *lock(&held.collected) = Some(collected);
        let aborted = async {
          match cx.abort_signal() {
            Some(signal) => {
              signal.cancelled().await;
            }
            None => std::future::pending().await,
          }
        };
        tokio::pin!(aborted);
        loop {
          tokio::select! {
              () = held.gate.notified() => break,
              () = &mut aborted => break,
              () = held.read.notified() => {
                  let read = collect(HostCall {
                      data: targets.clone(),
                      cell_source_code: None,
                      call: Some(std::sync::Arc::clone(&api)),
                      signal: None,
                  })
                  .await
                  .unwrap();
                  *lock(&held.read_back) = Some(read);
              }
          }
        }
        Ok(ToolExecutionResult::default())
      }
    },
  ));
  define_extension(Extension {
    tools: vec![tool],
    ..Extension::named("test.spawn_collect_hold")
  })
}

/// Submit `text` as a user input to the root conversation.
async fn submit_input(opened: &Opened, text: &str) {
  opened
    .root
    .submit(
      InputSubmissionDraft {
        request_id: None,
        content: UserContent::Text(text.to_owned()),
        when_busy: None,
        origin: eukhe_types::input_origin::InputOrigin::User,
        entry: None,
      },
      cx(),
    )
    .await
    .unwrap();
}

fn call_spawn_collect_hold() -> FauxResponseStep {
  FauxResponseStep::Message(Box::new(faux_assistant_message(
    faux_tool_call("spawn_collect_hold", JsonObject::new(), None),
    FauxAssistantMessageOptions {
      stop_reason: Some(StopReason::ToolUse),
      ..FauxAssistantMessageOptions::default()
    },
  )))
}

/// Wait until the held call's `rlm.collect` returned; the child's row.
async fn spawned_and_collected(opened: &Opened, host: &FakeHost) -> ChildRow {
  // The task prompt goes out while the spawning call still runs (the
  // regression: it waited for that call, so the call's own wait on the
  // child could never see it run).
  eventually(|| async { !host.prompt_keys().is_empty() }).await;
  let row = read_children(&opened.harness, ROOT_CONVERSATION_ID, cx())
    .await
    .unwrap()
    .children
    .values()
    .last()
    .cloned()
    .expect("the spawn admitted a child");
  host.settle(
    &row.session_id,
    RlmChildRunState::Answered {
      answer_preview: Some("found it".to_owned()),
    },
    None,
  );
  eventually(|| async { lock(&opened.held.collected).is_some() }).await;
  let collected = lock(&opened.held.collected).clone().unwrap();
  assert_eq!(collected["results"][0]["status"], "done", "{collected}");
  assert_eq!(collected["results"][0]["settled"], true, "{collected}");
  row
}

/// One kernel call that spawns a child and then waits for it sees the
/// child run and settle, and the report reaches the parent once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_that_spawns_then_waits_sees_the_child_settle() {
  let setup = setup();
  let host = FakeHost::new();
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  setup.faux.append_responses(vec![
    call_spawn_collect_hold(),
    answer("held"),
    answer("noted"),
  ]);
  submit_input(&opened, "go").await;
  let row = spawned_and_collected(&opened, &host).await;
  opened.held.gate.notify_one();
  let task = TaskId::<Value>::from_number(row.task_id);
  opened.harness.wait_for_task(task, cx()).await.unwrap();
  opened.root.wait_for_idle(cx()).await.unwrap();
  assert_eq!(
        user_texts(&opened.root, "[child-exited").await,
        [format!(
            "[child-exited: no-reply child:{}]\n\nResume your work using the result below.\n\nLast assistant text: found it",
            row.session_name
        )]
    );
  opened.harness.close(cx()).await.unwrap();
}

/// T10: a user message queued while the parent waits on a running child
/// (`rlm.collect`, which `jobs.wait(child)` runs) ends the wait with
/// `end: "message"`. The child keeps running, unread, and its report
/// reaches the parent once it settles.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_user_message_ends_the_wait_and_the_child_reports_later() {
  let setup = setup();
  let host = FakeHost::new();
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  setup.faux.append_responses(vec![
    call_spawn_collect_hold(),
    answer("heard"),
    answer("noted"),
  ]);
  submit_input(&opened, "go").await;
  eventually(|| async { !host.prompt_keys().is_empty() }).await;
  submit_input(&opened, "how is it going?").await;
  eventually(|| async { lock(&opened.held.collected).is_some() }).await;
  let collected = lock(&opened.held.collected).clone().unwrap();
  assert_eq!(
    (
      &collected["end"],
      &collected["arrived"],
      &collected["results"][0]["status"],
      &collected["results"][0]["settled"],
    ),
    (
      &json!("message"),
      &json!([]),
      &json!("running"),
      &json!(false)
    ),
    "{collected}"
  );
  let row = read_children(&opened.harness, ROOT_CONVERSATION_ID, cx())
    .await
    .unwrap()
    .children
    .values()
    .last()
    .cloned()
    .expect("the spawn admitted a child");
  assert_eq!((row.status, row.read), (ChildStatus::Running, false));

  host.settle(
    &row.session_id,
    RlmChildRunState::Answered {
      answer_preview: Some("found it".to_owned()),
    },
    None,
  );
  opened.held.gate.notify_one();
  let task = TaskId::<Value>::from_number(row.task_id);
  opened.harness.wait_for_task(task, cx()).await.unwrap();
  opened.root.wait_for_idle(cx()).await.unwrap();
  assert_eq!(
        user_texts(&opened.root, "[child-exited").await,
        [format!(
            "[child-exited: no-reply child:{}]\n\nResume your work using the result below.\n\nLast assistant text: found it",
            row.session_name
        )]
    );
  assert_eq!(
    user_texts(&opened.root, "how is it going?").await,
    ["how is it going?"]
  );
  opened.harness.close(cx()).await.unwrap();
}

/// `ignore_messages: true` keeps `rlm.collect` waiting on the child even
/// when a parent input is queued; the message stays queued while the
/// child runs to its verdict.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ignore_messages_waits_for_the_child_to_settle() {
  let setup = setup();
  let host = FakeHost::new();
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  opened.held.ignore_messages.store(true, Ordering::SeqCst);
  setup.faux.append_responses(vec![
    call_spawn_collect_hold(),
    answer("heard"),
    answer("noted"),
  ]);
  submit_input(&opened, "go").await;
  eventually(|| async { !host.prompt_keys().is_empty() }).await;
  submit_input(&opened, "how is it going?").await;
  eventually(|| async {
    opened
      .harness
      .inspect(cx())
      .await
      .unwrap()
      .submissions
      .iter()
      .any(|submission| {
        submission.conversation_id == ROOT_CONVERSATION_ID
          && submission.request_id.is_none()
          && submission.state.status() == SubmissionStatus::Queued
      })
  })
  .await;
  assert!(
    lock(&opened.held.collected).is_none(),
    "collect returned while the child ran"
  );
  let row = read_children(&opened.harness, ROOT_CONVERSATION_ID, cx())
    .await
    .unwrap()
    .children
    .values()
    .last()
    .cloned()
    .expect("the spawn admitted a child");
  host.settle(
    &row.session_id,
    RlmChildRunState::Answered {
      answer_preview: Some("found it".to_owned()),
    },
    None,
  );
  eventually(|| async { lock(&opened.held.collected).is_some() }).await;
  let collected = lock(&opened.held.collected).clone().unwrap();
  assert_eq!(
    (&collected["end"], &collected["results"][0]["status"]),
    (&Value::Null, &json!("done")),
    "{collected}"
  );
  opened.held.gate.notify_one();
  let task = TaskId::<Value>::from_number(row.task_id);
  opened.harness.wait_for_task(task, cx()).await.unwrap();
  opened.root.wait_for_idle(cx()).await.unwrap();
  assert_eq!(
    user_texts(&opened.root, "how is it going?").await,
    ["how is it going?"]
  );
  opened.harness.close(cx()).await.unwrap();
}

/// A report queued behind a busy parent turn that an abort withdraws (the
/// user's) is submitted again under the next request id and reaches the
/// parent once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_withdrawn_report_is_delivered_again_once() {
  let setup = setup();
  let host = FakeHost::new();
  let storage = Arc::new(MemoryStorage::new());
  let opened = open(
    Arc::clone(&storage) as Arc<dyn Storage>,
    &setup,
    Arc::clone(&host),
  )
  .await;
  setup.faux.append_responses(vec![call_spawn_collect_hold()]);
  submit_input(&opened, "go").await;
  let row = spawned_and_collected(&opened, &host).await;
  let task = TaskId::from_number(row.task_id);
  let submission = |ordinal| {
    let storage = Arc::clone(&storage);
    async move {
      storage
        .submission_by_request(
          ROOT_CONVERSATION_ID,
          &report_request_id(task, ordinal),
          cx(),
        )
        .await
        .unwrap()
    }
  };
  eventually(|| async { submission(1).await.is_some() }).await;

  // The abort withdraws the queued report.
  setup.faux.append_responses(vec![answer("noted")]);
  opened
    .root
    .abort(ConversationAbortOptions::default(), cx())
    .await
    .unwrap();
  let withdrawn = submission(1).await.unwrap();
  assert_eq!(withdrawn.state.status(), SubmissionStatus::Unanswered);
  assert_eq!(withdrawn.state.entry(), None);

  opened
    .harness
    .wait_for_task(TaskId::<Value>::from_number(row.task_id), cx())
    .await
    .unwrap();
  opened.root.wait_for_idle(cx()).await.unwrap();
  assert_eq!(
    submission(2).await.unwrap().state.status(),
    SubmissionStatus::Done
  );
  assert_eq!(
        user_texts(&opened.root, "[child-exited").await,
        [format!(
            "[child-exited: no-reply child:{}]\n\nResume your work using the result below.\n\nLast assistant text: found it",
            row.session_name
        )]
    );
  assert!(lock(&setup.reports).is_empty());
  opened.harness.close(cx()).await.unwrap();
}

/// Regression (bench `fanout`, eukhe run 4): a parent that read its
/// settled child's outcome in its own turn (`rlm.collect` in a cell of
/// its tool call) still had the no-reply notice queued behind that turn.
/// The notice woke it after it had answered, and that extra turn's answer
/// ("the results were already in my last reply") replaced the real one.
/// The read withdraws the queued notice: the turn's answer stays the last
/// and no notice turn runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_report_the_parent_read_never_wakes_it() {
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
    .append_responses(vec![call_spawn_collect_hold(), answer("held")]);
  submit_input(&opened, "go").await;
  let row = spawned_and_collected(&opened, &host).await;
  let task = TaskId::from_number(row.task_id);
  let notice = || {
    let storage = Arc::clone(&storage);
    async move {
      storage
        .submission_by_request(ROOT_CONVERSATION_ID, &report_request_id(task, 1), cx())
        .await
        .unwrap()
    }
  };
  // The notice waits behind the busy turn.
  eventually(|| async {
    notice()
      .await
      .is_some_and(|notice| notice.state.status() == SubmissionStatus::Queued)
  })
  .await;

  opened.held.read.notify_one();
  eventually(|| async { lock(&opened.held.read_back).is_some() }).await;
  let withdrawn = notice().await.unwrap();
  assert_eq!(withdrawn.state.status(), SubmissionStatus::Unanswered);
  assert_eq!(withdrawn.state.entry(), None);

  opened.held.gate.notify_one();
  opened
    .harness
    .wait_for_task(TaskId::<Value>::from_number(row.task_id), cx())
    .await
    .unwrap();
  opened.root.wait_for_idle(cx()).await.unwrap();
  assert_eq!(
    user_texts(&opened.root, "[child-exited").await,
    Vec::<String>::new()
  );
  assert!(storage
    .submission_by_request(ROOT_CONVERSATION_ID, &report_request_id(task, 2), cx())
    .await
    .unwrap()
    .is_none());
  assert_eq!(
    row_of(&opened.harness, row.task_id).await.unwrap(),
    ChildRow {
      status: ChildStatus::Done,
      answer_preview: Some("found it".to_owned()),
      settled: true,
      read: true,
      ..row.clone()
    }
  );
  assert!(lock(&setup.reports).is_empty());
  opened.harness.close(cx()).await.unwrap();
}

/// The compiled core's report rule ends a report the parent read, under
/// any id (`ChildMove`, law `child_ffi_answers`).
#[test]
fn a_read_report_ends_the_report_phase() {
  assert_eq!(
    report_step::<()>(2, Some(Fate::Read)).unwrap(),
    ReportStep::Done
  );
}

/// Regression (H5, found by `bend/child.bend`): a stop of the parent with
/// its background work withdraws the queued report and aborts the task
/// that owes it, before its report phase sees the withdrawal. The abort
/// hands the report on, and the one report rule submits it again under
/// the next request id, after every such stop: the parent's next run
/// places it once. The old abort found the withdrawn id known and ended
/// with no report delivered; a stop that withdrew a resubmitted report
/// lost it too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_report_withdrawn_as_its_task_aborts_is_delivered_once() {
  let setup = setup();
  let host = FakeHost::new();
  let storage = Arc::new(MemoryStorage::new());
  let opened = open(
    Arc::clone(&storage) as Arc<dyn Storage>,
    &setup,
    Arc::clone(&host),
  )
  .await;
  setup.faux.append_responses(vec![call_spawn_collect_hold()]);
  submit_input(&opened, "go").await;
  let row = spawned_and_collected(&opened, &host).await;
  let task = TaskId::from_number(row.task_id);
  let submission = |ordinal| {
    let storage = Arc::clone(&storage);
    async move {
      storage
        .submission_by_request(
          ROOT_CONVERSATION_ID,
          &report_request_id(task, ordinal),
          cx(),
        )
        .await
        .unwrap()
    }
  };
  eventually(|| async { submission(1).await.is_some() }).await;

  // The first stop withdraws report 1 and aborts its task; the task the
  // report goes on to submits it again under id 2, on the idle parent,
  // whose run then hangs in its model call.
  let hang: FauxResponseStep =
    FauxResponseStep::Factory(Arc::new(|_, _, _, _| Box::pin(std::future::pending())));
  setup.faux.append_responses(vec![hang]);
  opened
    .root
    .abort(ConversationAbortOptions { background: true }, cx())
    .await
    .unwrap();
  assert_eq!(submission(1).await.unwrap().state.entry(), None);
  eventually(|| async {
    submission(2)
      .await
      .is_some_and(|record| record.state.entry().is_some())
  })
  .await;
  // The second stop aborts that run and the task waiting on report 2:
  // the report goes on again; id 2 is known and placed, so nothing more
  // is submitted.
  opened
    .root
    .abort(ConversationAbortOptions { background: true }, cx())
    .await
    .unwrap();
  eventually(|| async {
    row_of(&opened.harness, row.task_id)
      .await
      .is_some_and(|row| row.settled)
  })
  .await;
  opened.harness.wait_for_idle(cx()).await.unwrap();
  assert_eq!(
        user_texts(&opened.root, "[child-exited").await,
        [format!(
            "[child-exited: no-reply child:{}]\n\nResume your work using the result below.\n\nLast assistant text: found it",
            row.session_name
        )]
    );
  assert!(submission(3).await.is_none());
  assert!(lock(&setup.reports).is_empty());
  opened.harness.close(cx()).await.unwrap();
}

/// A report the close's abort withdraws (the worker's close for a daemon
/// shutdown or a session switch begins closing, then aborts the parent)
/// is not submitted again on the closing session, where its run would
/// outlive the abort, and the reopened session delivers it once. The
/// regression: the closing session ran a turn for it, so the reopened one
/// never answered it.
///
/// Paused clock: the sleep before the close ends only once every runnable
/// task parked, so the closing session had every chance to resubmit.
#[tokio::test(start_paused = true)]
async fn a_report_the_close_withdraws_is_delivered_by_the_reopened_session() {
  let setup = setup();
  let host = FakeHost::new();
  // Its close leaves the records to the reopened Harness.
  let storage = Arc::new(GatedStorage {
    inner: Arc::new(MemoryStorage::new()),
    refuse_terminal: AtomicBool::new(false),
    refused: AtomicUsize::new(0),
  });
  let opened = open(
    Arc::clone(&storage) as Arc<dyn Storage>,
    &setup,
    Arc::clone(&host),
  )
  .await;
  setup.faux.append_responses(vec![call_spawn_collect_hold()]);
  submit_input(&opened, "go").await;
  let row = spawned_and_collected(&opened, &host).await;
  let task = TaskId::from_number(row.task_id);
  let submission = |ordinal| {
    let storage = Arc::clone(&storage.inner);
    async move {
      storage
        .submission_by_request(
          ROOT_CONVERSATION_ID,
          &report_request_id(task, ordinal),
          cx(),
        )
        .await
        .unwrap()
    }
  };
  eventually(|| async { submission(1).await.is_some() }).await;

  // The close: closing begins, then the abort withdraws the queued report.
  setup.faux.append_responses(vec![answer("noted")]);
  opened.closing.begin().await;
  opened
    .root
    .abort(ConversationAbortOptions::default(), cx())
    .await
    .unwrap();
  eventually(|| async {
    let record = opened.harness.get_task(task, cx()).await.unwrap().unwrap();
    let checkpoint = record.state.checkpoint().expect("a live task's checkpoint");
    matches!(
      from_json(checkpoint).unwrap(),
      ChildCheckpoint::Report { withdrawn: 1, .. }
    )
  })
  .await;
  tokio::time::sleep(Duration::from_millis(1)).await;
  opened.harness.close(cx()).await.unwrap();
  assert!(submission(2).await.is_none());

  let reopened = open(
    Arc::clone(&storage) as Arc<dyn Storage>,
    &setup,
    Arc::clone(&host),
  )
  .await;
  reopened
    .harness
    .wait_for_task(TaskId::<Value>::from_number(row.task_id), cx())
    .await
    .unwrap();
  reopened.root.wait_for_idle(cx()).await.unwrap();
  assert_eq!(
    submission(2).await.unwrap().state.status(),
    SubmissionStatus::Done
  );
  assert_eq!(
        user_texts(&reopened.root, "[child-exited").await,
        [format!(
            "[child-exited: no-reply child:{}]\n\nResume your work using the result below.\n\nLast assistant text: found it",
            row.session_name
        )]
    );
  assert!(lock(&setup.reports).is_empty());
  reopened.harness.close(cx()).await.unwrap();
}

/// Checkpoints stored before these changes still decode: a `prompt`
/// checkpoint's dropped `waited` flag is ignored, and a `report` one
/// without `withdrawn` has had none withdrawn.
#[test]
fn checkpoints_stored_before_report_redelivery_decode() {
  let prompt: ChildCheckpoint =
    serde_json::from_value(json!({ "phase": "prompt", "waited": true })).unwrap();
  assert_eq!(prompt, ChildCheckpoint::Prompt);
  let report = ChildCheckpoint::Report {
    report: ChildReport::Cancelled {
      session_name: "kid".to_owned(),
      reason: None,
      handback: None,
    },
    withdrawn: 0,
  };
  let mut stored = serde_json::to_value(&report).unwrap();
  stored.as_object_mut().unwrap().remove("withdrawn");
  assert_eq!(
    serde_json::from_value::<ChildCheckpoint>(stored).unwrap(),
    report
  );
}
