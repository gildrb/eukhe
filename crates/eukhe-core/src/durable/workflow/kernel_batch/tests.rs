//! Background factory batches use the session's durable conversation, not
//! the Python tool invocation that happened to be active at dispatch.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use eukhe_ai::models::{create_models, CreateModelsOptions};
use eukhe_ai::providers::faux::{
  faux_assistant_message, faux_provider, faux_tool_call, FauxAssistantMessageOptions,
  FauxProviderHandle, FauxResponseStep, RegisterFauxProviderOptions,
};
use eukhe_ai::typebox::{TSchema, Type};
use eukhe_durable::harness::define::{define_extension, define_tool};
use eukhe_durable::harness::registry::create_registry;
use eukhe_durable::harness::types::{
  AgentChange, Extension, FieldChange, HarnessOptions, InputSubmissionDraft, ModelRef,
  ToolExecutionResult, ToolRegistration,
};
use eukhe_durable::harness::{Harness, RootOptions};
use eukhe_durable::storage::MemoryStorage;
use eukhe_durable::types::{TaskId, TaskStatus};
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::pi_ai::{JsonObject, StopReason, UserContent};

use super::*;
use crate::durable::budget::BudgetGate;
use crate::durable::children::{
  list_children, tx_put_row, unsettled_child_tasks, ChildRow, Children, ChildrenConfig,
  HandbackChecks, NoRlmChildren, RlmChildCancelRequest, RlmChildCheckRequest,
  RlmChildCommandRequest, RlmChildDeleteRequest, RlmChildHandbackRequest, RlmChildListing,
  RlmChildObservation, RlmChildPauseRequest, RlmChildPromptRequest, RlmChildRunState,
  RlmChildSession, RlmChildSpawnRequest, RlmChildWaitRequest, RlmHostFuture, RlmRenameRequest,
  RlmSubagentHost, RunPause,
};
use crate::durable::deps::{SessionClosing, SessionShape};
use crate::durable::settings::EukheSettings;
use crate::durable::workflow::batch::Batch;
use crate::durable::workflow::batch_doc::Batches;
use crate::durable::workflow::meta::WorkflowMeta;
use crate::durable::workflow::run_doc::{read_runs, tx_put_run, AgentRow, RunRecord};
use crate::durable::workflow::{cancel_agents, return_batches};
use crate::kernel::cancellation::AbortSignal;
use eukhe_types::input_origin::ChildFailure;
use eukhe_types::workflow::{WorkflowAgentStatus, WorkflowLimits, WorkflowSize};

struct Opened {
  harness: Harness,
  root: Conversation,
  requests: HostRequestRegistry,
  faux: FauxProviderHandle,
  staged: Arc<Mutex<Vec<Value>>>,
}

fn background(data: Value) -> HostCall {
  HostCall {
    data,
    cell_source_code: None,
    call: None,
    signal: None,
  }
}

fn request(key: &str) -> Value {
  json!({
    "key": key,
    "facts": { "path": "", "writeScope": [""] },
    "agents": [{ "scope": ["src.rs"] }],
  })
}

async fn invoke(opened: &Opened, kind: &str, data: Value) -> anyhow::Result<Value> {
  opened.requests.get(kind).expect("registered host request")(background(data)).await
}

async fn batches(opened: &Opened) -> Batches {
  let conversation_id = opened.root.id();
  opened
    .root
    .commit(
      move |tx| async move { tx_batches(&tx, conversation_id).await },
      &BACKGROUND_CONTEXT,
    )
    .await
    .unwrap()
}

async fn child(opened: &Opened, status: &str) {
  let row: ChildRow = serde_json::from_value(json!({
    "taskId": 1,
    "rlmChildId": "writer",
    "sessionId": "writer-session",
    "sessionName": "writer",
    "label": "write src.rs",
    "startedAt": 0.0,
    "status": status,
    "handback": {
      "kind": "done",
      "handback": {
        "handback": {
          "taken": ["src.rs"],
          "outside": ["outside.rs"],
          "conflicts": ["conflict.rs"],
          "patch": [1],
        },
        "childCheck": { "kind": "none" },
        "parentCheck": { "kind": "none" },
      },
    },
  }))
  .unwrap();
  let conversation_id = opened.root.id();
  opened
    .root
    .commit(
      move |tx| async move { tx_put_row(&tx, conversation_id, &row).await },
      &BACKGROUND_CONTEXT,
    )
    .await
    .unwrap();
}

fn ending(key: &str) -> Value {
  json!({
    "key": key,
    "ordinal": 1,
    "state": {
      "sessionId": "writer-session",
      "settled": true,
      "status": "done",
      "patch": [99],
    },
  })
}

/// The durable tool call belongs to a different open session. Kernel
/// dispatch may attach such an incidental API to background factory work.
fn unrelated_call(requests: HostRequestRegistry) -> Arc<Extension> {
  let tool = define_tool(ToolRegistration::new(
    "unrelated",
    "Run background factory requests during another call",
    Type::object(Vec::<(String, TSchema)>::new()),
    move |_args, api, _cx| {
      let requests = requests.clone();
      async move {
        for (kind, data) in [
          ("tree.batch", request("unrelated")),
          ("tree.batch_end", ending("unrelated")),
        ] {
          requests.get(kind).expect("registered host request")(HostCall {
            data,
            cell_source_code: None,
            call: Some(Arc::clone(&api)),
            signal: None,
          })
          .await
          .map_err(|error| SessionError::error(format!("{error:#}")))?;
        }
        Ok(ToolExecutionResult::default())
      }
    },
  ));
  define_extension(Extension {
    tools: vec![tool],
    ..Extension::named("test.unrelated")
  })
}

async fn open(unrelated: Option<HostRequestRegistry>) -> Opened {
  open_with_host(unrelated, None).await
}

async fn open_with_host(
  unrelated: Option<HostRequestRegistry>,
  host: Option<Arc<dyn RlmSubagentHost>>,
) -> Opened {
  let faux = faux_provider(RegisterFauxProviderOptions::default());
  let models = create_models(CreateModelsOptions::default());
  models.set_provider(faux.provider.clone());
  let harness_cell = HarnessCell::default();
  let requests = HostRequestRegistry::default();
  let absent = std::path::Path::new("/nonexistent/eukhe-kernel-batch-tests");
  let children = Children::new(ChildrenConfig {
    host,
    parent_session_id: "batch-parent".to_owned(),
    cwd: std::path::PathBuf::new(),
    rlm_depth: 0,
    rlm_max_depth: 2,
    harness: harness_cell.clone(),
    models: models.clone(),
    semantic_edges: None,
    progress_note: None,
    settings: Arc::new(EukheSettings::new(absent, absent)),
    closing: SessionClosing::default(),
    shape: SessionShape::Single,
    pause: Arc::new(RunPause::new(harness_cell.clone())),
    place: None,
    budget: BudgetGate::open(absent, "batch-parent", None),
    checks: tokio::sync::broadcast::Sender::new(16),
  });
  let registry = create_registry();
  registry.install(children.install(&requests)).unwrap();
  register(&requests, &harness_cell);
  let staged = Arc::new(Mutex::new(Vec::new()));
  registry
    .install(spawn_owned(requests.clone(), Arc::clone(&staged)))
    .unwrap();
  if let Some(requests) = unrelated {
    registry.install(unrelated_call(requests)).unwrap();
  }
  let harness = Harness::open(
    Arc::new(MemoryStorage::new()),
    HarnessOptions::new(models, Arc::new(registry)),
    &BACKGROUND_CONTEXT,
  )
  .await
  .unwrap();
  let root = harness
    .root(
      RootOptions {
        agent: Some(AgentChange {
          model: FieldChange::Set(ModelRef {
            provider: "faux".to_owned(),
            model_id: "faux-1".to_owned(),
          }),
          ..AgentChange::default()
        }),
        ..RootOptions::default()
      },
      &BACKGROUND_CONTEXT,
    )
    .await
    .unwrap();
  harness_cell.set(harness.clone(), root.clone());
  harness.resume().unwrap();
  Opened {
    harness,
    root,
    requests,
    faux,
    staged,
  }
}

#[tokio::test]
async fn dependent_writers_admit_and_settle_while_the_kernel_is_idle() {
  let opened = open(None).await;
  let first = invoke(&opened, "tree.batch", request("first"))
    .await
    .unwrap();
  assert_eq!(first["key"], "kernel:first");
  assert!(first.get("nodes").is_none());
  assert_eq!(
    first["leaves"][0]["kwargs"]["node"]["units"],
    json!(["src.rs"])
  );
  child(&opened, "done").await;
  let ended = invoke(&opened, "tree.batch_end", ending("first"))
    .await
    .unwrap();
  assert_eq!(
    ended,
    json!({ "conflicts": ["outside.rs", "conflict.rs"], "settled": true })
  );
  assert_eq!(
    invoke(&opened, "tree.batch_end", ending("first"))
      .await
      .unwrap(),
    ended
  );
  let first = batches(&opened)
    .await
    .batches
    .shift_remove("kernel:first")
    .unwrap();
  assert_eq!(first.ends[0].outcome, Outcome::Finished);
  assert_eq!(first.ends[0].patch, vec![Some(1)]);
  assert_eq!(first.ends.len(), 1);

  // The dependent stage owns the same file only after actual settlement.
  invoke(&opened, "tree.batch", request("dependent"))
    .await
    .unwrap();
  invoke(&opened, "tree.batch_end", ending("dependent"))
    .await
    .unwrap();
  assert!(batches(&opened).await.batches.values().all(Batch::settled));
  opened.harness.close(&BACKGROUND_CONTEXT).await.unwrap();
}

#[tokio::test]
async fn a_live_child_cannot_release_scope_with_a_supplied_settled_snapshot() {
  let opened = open(None).await;
  invoke(&opened, "tree.batch", request("live"))
    .await
    .unwrap();
  child(&opened, "running").await;
  let error = invoke(&opened, "tree.batch_end", ending("live"))
    .await
    .unwrap_err();
  assert!(error.to_string().contains("has not settled"), "{error:#}");
  assert!(invoke(&opened, "tree.batch", request("too-soon"))
    .await
    .is_err());
  assert_eq!(batches(&opened).await.batches["kernel:live"].ends.len(), 0);

  let mut unsettled = ending("live");
  unsettled["state"]["settled"] = json!(false);
  assert!(invoke(&opened, "tree.batch_end", unsettled).await.is_err());
  child(&opened, "done").await;
  invoke(&opened, "tree.batch_end", ending("live"))
    .await
    .unwrap();
  invoke(&opened, "tree.batch", request("after-settlement"))
    .await
    .unwrap();
  opened.harness.close(&BACKGROUND_CONTEXT).await.unwrap();
}

#[tokio::test]
async fn an_unrelated_active_call_never_becomes_the_background_batch_owner() {
  let owner = open(None).await;
  child(&owner, "done").await;
  let unrelated = open(Some(owner.requests.clone())).await;
  unrelated.faux.append_responses(vec![
    FauxResponseStep::Message(Box::new(faux_assistant_message(
      faux_tool_call("unrelated", JsonObject::new(), None),
      FauxAssistantMessageOptions {
        stop_reason: Some(StopReason::ToolUse),
        ..FauxAssistantMessageOptions::default()
      },
    ))),
    FauxResponseStep::Message(Box::new(faux_assistant_message(
      "done",
      FauxAssistantMessageOptions::default(),
    ))),
  ]);
  unrelated
    .root
    .submit(
      InputSubmissionDraft {
        request_id: None,
        content: UserContent::Text("go".to_owned()),
        when_busy: None,
        origin: InputOrigin::User,
        entry: None,
      },
      &BACKGROUND_CONTEXT,
    )
    .await
    .unwrap()
    .wait(&BACKGROUND_CONTEXT)
    .await
    .unwrap();
  assert!(batches(&owner).await.batches["kernel:unrelated"].settled());
  assert!(batches(&unrelated).await.batches.is_empty());
  unrelated.harness.close(&BACKGROUND_CONTEXT).await.unwrap();
  owner.harness.close(&BACKGROUND_CONTEXT).await.unwrap();
}

#[tokio::test]
async fn explicit_cancellation_refuses_admission_but_allows_unstarted_cleanup() {
  let opened = open(None).await;
  let mut cancelled = background(request("cancelled"));
  cancelled.signal = Some(AbortSignal::aborted());
  let error = opened.requests.get("tree.batch").unwrap()(cancelled)
    .await
    .unwrap_err();
  assert!(
    error.to_string().contains("admission cancelled"),
    "{error:#}"
  );
  assert!(batches(&opened).await.batches.is_empty());

  invoke(&opened, "tree.batch", request("unstarted"))
    .await
    .unwrap();
  invoke(&opened, "tree.batch_drop", json!({ "key": "unstarted" }))
    .await
    .unwrap();
  invoke(&opened, "tree.batch_drop", json!({ "key": "unstarted" }))
    .await
    .unwrap();
  invoke(&opened, "tree.batch_drop", json!({ "key": "unknown" }))
    .await
    .unwrap();
  invoke(&opened, "tree.batch", request("replacement"))
    .await
    .unwrap();
  let cancelled = json!({
    "key": "replacement", "ordinal": 1,
    "state": { "settled": true, "status": "cancelled" },
  });
  let ended = invoke(&opened, "tree.batch_end", cancelled).await.unwrap();
  assert_eq!(ended, json!({ "conflicts": [], "settled": true }));
  opened.harness.close(&BACKGROUND_CONTEXT).await.unwrap();
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
  mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn spawn_owned(requests: HostRequestRegistry, staged: Arc<Mutex<Vec<Value>>>) -> Arc<Extension> {
  let tool = define_tool(ToolRegistration::new(
    "spawn_owned",
    "Spawn the staged real durable child tasks",
    Type::object(Vec::<(String, TSchema)>::new()),
    move |_args, api, _cx| {
      let specs = std::mem::take(&mut *lock(&staged));
      let spawn = requests.get("rlm.run").expect("registered child spawner");
      async move {
        for data in specs {
          spawn(HostCall {
            data,
            cell_source_code: None,
            call: Some(Arc::clone(&api)),
            signal: None,
          })
          .await
          .map_err(|error| SessionError::error(format!("{error:#}")))?;
        }
        Ok(ToolExecutionResult::default())
      }
    },
  ));
  define_extension(Extension {
    tools: vec![tool],
    ..Extension::named("test.spawn-owned")
  })
}

static NO_RUNTIME: NoRlmChildren = NoRlmChildren;

/// The real child task owns lifecycle and registry transitions. This host
/// controls only the supervisor boundary, including delayed cancellation
/// acknowledgement; it never edits child rows or task states.
struct ControlledHost {
  states: tokio::sync::watch::Sender<BTreeMap<String, RlmChildRunState>>,
  prompted: tokio::sync::watch::Sender<BTreeSet<String>>,
  cancellations: tokio::sync::watch::Sender<Vec<String>>,
  allow_cancel: tokio::sync::watch::Sender<bool>,
}

impl ControlledHost {
  fn new() -> Arc<Self> {
    Arc::new(Self {
      states: tokio::sync::watch::Sender::new(BTreeMap::new()),
      prompted: tokio::sync::watch::Sender::new(BTreeSet::new()),
      cancellations: tokio::sync::watch::Sender::new(Vec::new()),
      allow_cancel: tokio::sync::watch::Sender::new(false),
    })
  }

  async fn acknowledge_cancel(&self, request: RlmChildCancelRequest) -> anyhow::Result<()> {
    self
      .cancellations
      .send_modify(|sessions| sessions.push(request.session_id.clone()));
    self
      .allow_cancel
      .subscribe()
      .wait_for(|allowed| *allowed)
      .await?;
    self.states.send_modify(|states| {
      states.insert(
        request.session_id,
        RlmChildRunState::Failed {
          failure: ChildFailure::Aborted,
          error: "cancelled at supervisor".to_owned(),
        },
      );
    });
    Ok(())
  }
}

impl RlmSubagentHost for ControlledHost {
  fn spawn(&self, request: RlmChildSpawnRequest) -> RlmHostFuture<'_, RlmChildSession> {
    self.states.send_modify(|states| {
      states
        .entry(request.child.session_id.clone())
        .or_insert(RlmChildRunState::Running);
    });
    Box::pin(async move {
      Ok(RlmChildSession {
        active_session_id: request.child.session_id.clone(),
        session_id: request.child.session_id,
        session_name: request.name,
        session_dir: "/children".to_owned(),
        model: request.model.unwrap_or_else(|| "faux/faux-1".to_owned()),
      })
    })
  }

  fn prompt(&self, request: RlmChildPromptRequest) -> RlmHostFuture<'_, ()> {
    self.prompted.send_modify(|sessions| {
      sessions.insert(request.session_id);
    });
    Box::pin(async { Ok(()) })
  }

  fn wait_settled(&self, request: RlmChildWaitRequest) -> RlmHostFuture<'_, RlmChildObservation> {
    Box::pin(async move {
      let mut changed = self.states.subscribe();
      let wait = async {
        loop {
          let state = changed
            .borrow_and_update()
            .get(&request.session_id)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("unknown controlled child"))?;
          if state != RlmChildRunState::Running {
            return Ok::<_, anyhow::Error>(state);
          }
          changed.changed().await?;
        }
      };
      let state = tokio::time::timeout(Duration::from_millis(request.timeout_ms), wait)
        .await
        .unwrap_or(Ok(RlmChildRunState::Running))?;
      let answer = match &state {
        RlmChildRunState::Answered { answer_preview } => answer_preview.clone(),
        RlmChildRunState::Running
        | RlmChildRunState::Idle { .. }
        | RlmChildRunState::Failed { .. } => None,
      };
      Ok(RlmChildObservation {
        state,
        usage: None,
        progress: None,
        answer,
        paused: false,
        acceptance: None,
        items: None,
      })
    })
  }

  fn cancel(&self, request: RlmChildCancelRequest) -> RlmHostFuture<'_, ()> {
    Box::pin(self.acknowledge_cancel(request))
  }

  fn stop(&self, request: RlmChildCancelRequest) -> RlmHostFuture<'_, ()> {
    Box::pin(self.acknowledge_cancel(request))
  }

  fn delete(&self, request: RlmChildDeleteRequest) -> RlmHostFuture<'_, ()> {
    NO_RUNTIME.delete(request)
  }

  fn list(&self) -> RlmHostFuture<'_, Vec<RlmChildListing>> {
    NO_RUNTIME.list()
  }

  fn rename(&self, request: RlmRenameRequest) -> RlmHostFuture<'_, ()> {
    NO_RUNTIME.rename(request)
  }

  fn hand_back(
    &self,
    request: RlmChildHandbackRequest,
  ) -> RlmHostFuture<'_, Option<crate::child_workspace::ScopedHandback>> {
    NO_RUNTIME.hand_back(request)
  }

  fn check(&self, request: RlmChildCheckRequest) -> RlmHostFuture<'_, Option<HandbackChecks>> {
    NO_RUNTIME.check(request)
  }

  fn close(&self, request: RlmChildHandbackRequest) -> RlmHostFuture<'_, ()> {
    NO_RUNTIME.close(request)
  }

  fn measure(
    &self,
    request: RlmChildHandbackRequest,
  ) -> RlmHostFuture<'_, Option<eukhe_bend::rules::agent_tree::Patch>> {
    NO_RUNTIME.measure(request)
  }

  fn pause(&self, request: RlmChildPauseRequest) -> RlmHostFuture<'_, ()> {
    NO_RUNTIME.pause(request)
  }

  fn session_command(&self, request: RlmChildCommandRequest) -> RlmHostFuture<'_, ()> {
    NO_RUNTIME.session_command(request)
  }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_workflow_rows_cancel_real_original_and_retry_tasks_before_scope_release() {
  let host = ControlledHost::new();
  let opened = open_with_host(None, Some(host.clone() as Arc<dyn RlmSubagentHost>)).await;
  let conversation_id = opened.root.id();
  let key = tree::batch_key("cleanup", 1);
  let batch = Batches::default()
    .admit(
      &tree::facts(&json!({ "path": "", "writeScope": [""] })).unwrap(),
      &[
        (1, vec!["src.rs".to_owned()]),
        (2, vec!["retry.rs".to_owned()]),
        (3, vec!["done.rs".to_owned()]),
      ],
    )
    .unwrap();
  let crowned = crown(&batch).unwrap();
  for (ordinal, name) in [
    (1, "cleanup-original"),
    (2, "cleanup-retry"),
    (3, "cleanup-done"),
  ] {
    let leaf = place(&batch, &crowned, ordinal).unwrap();
    let mut kwargs = tree::leaf_kwargs(&batch, &leaf);
    kwargs.insert("name".to_owned(), json!(name));
    kwargs.insert("report".to_owned(), json!("silent"));
    lock(&opened.staged).push(json!({ "prompt": name, "kwargs": kwargs }));
  }
  let reserved = batch.clone();
  let stored_key = key.clone();
  opened
    .root
    .commit(
      move |tx| async move { tx_put_batch(&tx, conversation_id, &stored_key, &reserved).await },
      &BACKGROUND_CONTEXT,
    )
    .await
    .unwrap();
  opened.faux.append_responses(vec![
    FauxResponseStep::Message(Box::new(faux_assistant_message(
      faux_tool_call("spawn_owned", JsonObject::new(), None),
      FauxAssistantMessageOptions {
        stop_reason: Some(StopReason::ToolUse),
        ..FauxAssistantMessageOptions::default()
      },
    ))),
    FauxResponseStep::Message(Box::new(faux_assistant_message(
      "children started",
      FauxAssistantMessageOptions::default(),
    ))),
  ]);
  opened
    .root
    .submit(
      InputSubmissionDraft {
        request_id: None,
        content: UserContent::Text("start children".to_owned()),
        when_busy: None,
        origin: InputOrigin::User,
        entry: None,
      },
      &BACKGROUND_CONTEXT,
    )
    .await
    .unwrap()
    .wait(&BACKGROUND_CONTEXT)
    .await
    .unwrap();
  let mut prompted = host.prompted.subscribe();
  tokio::time::timeout(
    Duration::from_secs(5),
    prompted.wait_for(|sessions| sessions.len() == 3),
  )
  .await
  .expect("all real child tasks prompt their supervisor")
  .unwrap();
  let mut tasks: BTreeMap<String, TaskId> = BTreeMap::new();
  for task_id in unsettled_child_tasks(&opened.harness, conversation_id, &BACKGROUND_CONTEXT)
    .await
    .unwrap()
  {
    let task = opened
      .harness
      .get_task(task_id, &BACKGROUND_CONTEXT)
      .await
      .unwrap()
      .unwrap();
    assert_eq!(task.conversation_id, conversation_id);
    assert!(
      task.owner.is_none(),
      "child tasks belong to the conversation, not the finished call"
    );
    assert!(task.background);
    assert_eq!(task.state.status(), TaskStatus::Running);
    let input = serde_json::to_value(&task.input).unwrap();
    tasks.insert(input["prompt"].as_str().unwrap().to_owned(), task_id);
  }
  assert_eq!(
    tasks.keys().cloned().collect::<Vec<_>>(),
    ["cleanup-done", "cleanup-original", "cleanup-retry"]
  );
  let done_session = invoke(&opened, "rlm.answer", json!({ "target": "cleanup-done" }))
    .await
    .unwrap()["sessionId"]
    .as_str()
    .unwrap()
    .to_owned();
  host.states.send_modify(|states| {
    states.insert(
      done_session.clone(),
      RlmChildRunState::Answered {
        answer_preview: Some("retained answer".to_owned()),
      },
    );
  });
  opened
    .harness
    .wait_for_task(tasks["cleanup-done"], &BACKGROUND_CONTEXT)
    .await
    .unwrap();
  let done_before = invoke(&opened, "rlm.answer", json!({ "target": "cleanup-done" }))
    .await
    .unwrap();
  assert_eq!(done_before["status"], "done");
  assert_eq!(done_before["answer"], "retained answer");
  let done_task_before = opened
    .harness
    .get_task(tasks["cleanup-done"], &BACKGROUND_CONTEXT)
    .await
    .unwrap()
    .unwrap();

  // Reproduce the persisted state an older cleanup left behind: the host
  // collection failed, so the workflow row says Failed, but both owned
  // children are still live. The terminal workflow row is not evidence
  // that either real durable child task stopped.
  opened.requests.register(
    "rlm.collect",
    Arc::new(|_| Box::pin(async { anyhow::bail!("collection transport unavailable") })),
  );
  let collection_error = invoke(
    &opened,
    "rlm.collect",
    json!({ "targets": ["cleanup-original"] }),
  )
  .await
  .unwrap_err();
  let mut record = RunRecord::start(
    WorkflowMeta {
      name: "cleanup".to_owned(),
      description: "failed collector".to_owned(),
      phases: Vec::new(),
    },
    WorkflowSize::Small,
    WorkflowLimits { concurrency: 2 },
    0.0,
    None,
    "finished-call".to_owned(),
  );
  record.agents.insert(
    1,
    AgentRow {
      ordinal: 1,
      label: "failed writer".to_owned(),
      phase: None,
      status: WorkflowAgentStatus::Failed,
      key: "failed".to_owned(),
      child_name: Some("cleanup-original".to_owned()),
      retries: vec!["cleanup-retry".to_owned()],
      child_session_id: None,
      result: None,
      note: Some(collection_error.to_string()),
      batch: Some(1),
    },
  );
  let finished = AgentRow {
    ordinal: 3,
    label: "finished writer".to_owned(),
    phase: None,
    status: WorkflowAgentStatus::Done,
    key: "done".to_owned(),
    child_name: Some("cleanup-done".to_owned()),
    retries: Vec::new(),
    child_session_id: Some(done_session),
    result: Some(json!("retained answer")),
    note: None,
    batch: Some(1),
  };
  record.agents.insert(3, finished.clone());
  let ended_key = key.clone();
  opened
    .root
    .commit(
      move |tx| async move {
        tx_put_run(&tx, conversation_id, "cleanup", &mut record).await?;
        tx_end(
          &tx,
          conversation_id,
          &ended_key,
          3,
          Outcome::Finished,
          vec![None; 3],
        )
        .await?;
        Ok(())
      },
      &BACKGROUND_CONTEXT,
    )
    .await
    .unwrap();
  let live = list_children(&opened.harness, conversation_id, &BACKGROUND_CONTEXT)
    .await
    .unwrap();
  for name in ["cleanup-original", "cleanup-retry"] {
    let child = live
      .iter()
      .find(|child| child.entry.session_name == name)
      .unwrap();
    assert_eq!(child.run_status, "running");
    assert!(!child.settled);
  }

  let harness = opened.harness.clone();
  let cleanup = tokio::spawn(async move {
    cancel_agents(&harness, conversation_id, "cleanup", &BACKGROUND_CONTEXT).await?;
    return_batches(&harness, conversation_id, "cleanup", &BACKGROUND_CONTEXT).await
  });
  let mut cancellations = host.cancellations.subscribe();
  tokio::time::timeout(
    Duration::from_secs(5),
    cancellations.wait_for(|sessions| !sessions.is_empty()),
  )
  .await
  .expect("cleanup reaches a real live child despite its failed workflow row")
  .unwrap();
  assert!(!batches(&opened).await.batches[&key].settled());
  assert!(invoke(&opened, "tree.batch", request("before-cancel-ack"))
    .await
    .is_err());
  for name in ["cleanup-original", "cleanup-retry"] {
    let task = opened
      .harness
      .get_task(tasks[name], &BACKGROUND_CONTEXT)
      .await
      .unwrap()
      .unwrap();
    assert_ne!(task.state.status(), TaskStatus::Terminal);
  }
  host.allow_cancel.send_replace(true);
  tokio::time::timeout(Duration::from_secs(5), cleanup)
    .await
    .expect("cleanup completes after supervisor acknowledgement")
    .unwrap()
    .unwrap();
  let after = list_children(&opened.harness, conversation_id, &BACKGROUND_CONTEXT)
    .await
    .unwrap();
  let mut cancelled_sessions = Vec::new();
  for name in ["cleanup-original", "cleanup-retry"] {
    let child = after
      .iter()
      .find(|child| child.entry.session_name == name)
      .unwrap();
    assert_eq!(child.run_status, "cancelled");
    assert!(child.settled);
    cancelled_sessions.push(child.entry.session_id.clone().unwrap());
    let task = opened
      .harness
      .get_task(tasks[name], &BACKGROUND_CONTEXT)
      .await
      .unwrap()
      .unwrap();
    assert_eq!(task.state.status(), TaskStatus::Terminal);
  }
  cancelled_sessions.sort();
  let mut observed = host.cancellations.borrow().clone();
  observed.sort();
  assert_eq!(observed, cancelled_sessions);
  let done_task_after = opened
    .harness
    .get_task(tasks["cleanup-done"], &BACKGROUND_CONTEXT)
    .await
    .unwrap()
    .unwrap();
  assert_eq!(done_task_after.state, done_task_before.state);
  assert!(!done_task_after.abort_requested);
  assert_eq!(
    invoke(&opened, "rlm.answer", json!({ "target": "cleanup-done" }))
      .await
      .unwrap(),
    done_before
  );
  let runs = read_runs(&opened.harness, conversation_id, &BACKGROUND_CONTEXT)
    .await
    .unwrap();
  assert_eq!(runs.runs["cleanup"].agents[&3], finished);
  let released = batches(&opened).await.batches.shift_remove(&key).unwrap();
  assert!(released.cancelled);
  assert_eq!(released.ends.len(), 1);
  assert_eq!(released.ends[0].outcome, Outcome::Finished);
  invoke(&opened, "tree.batch", request("after-cancel-ack"))
    .await
    .unwrap();
  opened.harness.close(&BACKGROUND_CONTEXT).await.unwrap();
}
