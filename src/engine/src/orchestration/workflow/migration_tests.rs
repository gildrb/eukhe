use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eukhe_ai::models::{create_models, CreateModelsOptions};
use eukhe_ai::providers::faux::{
  faux_assistant_message, faux_provider, FauxAssistantMessageOptions, FauxProviderHandle,
  FauxResponseStep, RegisterFauxProviderOptions,
};
use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_chord::json::{from_json, to_json, JsonValue};
use eukhe_durable::codemode::sandbox::{CodemodeSandbox, CodemodeSandboxOptions};
use eukhe_durable::codemode::{
  run_codemode_task, ClassifierDefault, CodemodeJournal, CodemodeModels, CodemodeRunState,
  CodemodeStore, CodemodeToolOptions, CODEMODE_JOURNAL_DOC, CODEMODE_RUN_DOC, CODEMODE_STORE_DOC,
};
use eukhe_durable::harness::define::define_extension;
use eukhe_durable::harness::registry::create_registry;
use eukhe_durable::harness::types::{
  AgentChange, Extension, FieldChange, HarnessOptions, ModelRef,
};
use eukhe_durable::harness::{Conversation, ConversationEntryQuery, Harness, RootOptions};
use eukhe_durable::session::SessionError;
use eukhe_durable::storage::jsonl::{open_native_jsonl_storage, JsonlStorageOptions};
use eukhe_durable::tasks::{define_task, TaskDefinition};
use eukhe_durable::types::TaskId;
use eukhe_types::workflow::{WorkflowAgentStatus, WorkflowLimits, WorkflowRunState, WorkflowSize};
use futures::FutureExt;
use serde_json::{json, Value};

use super::globals::{self, resume_key, WorkflowServices};
use super::meta::WorkflowMeta;
use super::run_doc::{read_runs, tx_put_run, AgentRow, RunRecord};
use super::run_task::{self, RunCheckpoint, RunServices, RunTask, RunTaskInput, RUN_TASK_KIND};
use crate::session::deps::{HarnessCell, HostRequestRegistry, SessionClosing};

const V3_PRELUDE: &str = include_str!("fixtures/v3/prelude.js");
const BODY: &str = r#"const cached = await agent("cached", { label: "cached" });
const finished = await agent("finished", { label: "finished" });
store("preserve", "original");
store("rewrite", "same");
store("resurrect", undefined);
store("localOnly", "script-value");
void agent("reader", { label: "reader" }).then(() => {
  store("new", "drained");
  store("rewrite", "same");
  store("deleteMe", undefined);
  store("loadedFromReplay", load("localOnly"));
  store("drainCount", (load("drainCount") ?? 0) + 1);
});
void agent("queued", { label: "queued" });
void agent("writer", { label: "writer", scope: ["part.rs"] });"#;

#[derive(Clone, Copy)]
enum Boundary {
  Pending,
  NominalCompletion,
}

impl Boundary {
  fn source(self) -> String {
    let ending = match self {
      Self::Pending => {
        "const barrier = await agent(\"barrier\", { label: \"barrier\" });\nreturn { cached, finished, barrier };"
      }
      Self::NominalCompletion => "return { cached, finished };",
    };
    format!(
      "// eukhe workflow v3\nconst args = \"upgrade\";\nconst __wfLimits = Object.freeze({{ size: \"small\", concurrency: 1, maxAgents: 5, writers: 4 }});\n{V3_PRELUDE}\nconst __wfResult = await (async () => {{\n{BODY}\n{ending}\n}})();\nawait __wfSettled();\nreturn __wfResult;"
    )
  }

  fn spawned_labels(self) -> BTreeSet<String> {
    let mut labels: BTreeSet<_> = ["finished", "reader", "queued", "writer"]
      .into_iter()
      .map(str::to_owned)
      .collect();
    if matches!(self, Self::Pending) {
      labels.insert("barrier".to_owned());
    }
    labels
  }
}

#[derive(Clone, Copy)]
enum Runner {
  Historical,
  HoldAfterDrain,
  Current,
}

#[derive(Default)]
struct Children {
  labels: BTreeMap<String, String>,
  spawns: Vec<String>,
  collects: Vec<String>,
  handback_error: Option<String>,
}

struct Host {
  children: Mutex<Children>,
  released: tokio::sync::watch::Sender<bool>,
  nominal_complete: AtomicBool,
  drain_complete: AtomicBool,
}

impl Host {
  fn new() -> Arc<Self> {
    Arc::new(Self {
      children: Mutex::new(Children::default()),
      released: tokio::sync::watch::Sender::new(false),
      nominal_complete: AtomicBool::new(false),
      drain_complete: AtomicBool::new(false),
    })
  }

  fn requests(self: &Arc<Self>) -> HostRequestRegistry {
    let requests = HostRequestRegistry::default();
    let host = Arc::clone(self);
    requests.register(
      "rlm.run",
      Arc::new(move |call| {
        let host = Arc::clone(&host);
        async move {
          let name = call.data["kwargs"]["name"]
            .as_str()
            .expect("child name")
            .to_owned();
          let label = call.data["kwargs"]["label"]
            .as_str()
            .expect("child label")
            .to_owned();
          let mut children = host.children.lock().unwrap();
          assert!(
            children.labels.insert(name.clone(), label).is_none(),
            "duplicate spawn: {name}"
          );
          children.spawns.push(name);
          Ok(json!({}))
        }
        .boxed()
      }),
    );
    let host = Arc::clone(self);
    requests.register(
      "rlm.answer",
      Arc::new(move |call| {
        let host = Arc::clone(&host);
        async move {
          let name = call.data["target"].as_str().expect("answer target");
          let children = host.children.lock().unwrap();
          let label = children
            .labels
            .get(name)
            .ok_or_else(|| anyhow::anyhow!("No direct RLM child matches {name}"))?;
          let settled = label == "finished" || *host.released.borrow();
          if let Some(error) = &children.handback_error {
            return Ok(json!({
              "sessionId": format!("child-{name}"),
              "settled": true,
              "status": "error",
              "answer": "finished in the checkout",
              "error": error,
              "failure": { "cause": "handback" },
            }));
          }
          Ok(json!({
            "sessionId": format!("child-{name}"),
            "settled": settled,
            "status": if settled { "done" } else { "running" },
            "answer": format!("answer:{label}"),
          }))
        }
        .boxed()
      }),
    );
    let host = Arc::clone(self);
    requests.register(
      "rlm.collect",
      Arc::new(move |call| {
        let host = Arc::clone(&host);
        async move {
          let name = call.data["targets"][0]
            .as_str()
            .expect("collect target")
            .to_owned();
          host.children.lock().unwrap().collects.push(name);
          let mut released = host.released.subscribe();
          loop {
            let ready = *released.borrow_and_update();
            if ready {
              break;
            }
            released.changed().await?;
          }
          Ok(json!({}))
        }
        .boxed()
      }),
    );
    requests.register(
      "rlm.tree_facts",
      Arc::new(|_| async { Ok(json!({ "path": "", "writeScope": [""] })) }.boxed()),
    );
    requests
  }
}

struct Opened {
  harness: Harness,
  root: Conversation,
  definition: RunTask,
  faux: FauxProviderHandle,
}

fn historical_options(options: &Arc<CodemodeToolOptions>) -> Arc<CodemodeToolOptions> {
  let mut options = options.as_ref().clone();
  for global in &mut options.globals {
    let execute = Arc::clone(&global.execute);
    let batch = global.name == "wf.batch";
    global.execute = Arc::new(move |args, api, cx| {
      let execute = Arc::clone(&execute);
      async move {
        let args = if batch {
          let mut args = serde_json::to_value(args).map_err(SessionError::other)?;
          let writing = args
            .as_object_mut()
            .expect("v3 batch object")
            .remove("writing")
            .expect("v3 writing count");
          args["active"] = writing;
          args["slots"] = json!(4);
          Some(to_json(&args)?)
        } else {
          args
        };
        let reply = execute(args, api, cx).await?;
        reply
          .map(|reply| {
            let mut reply = serde_json::to_value(reply).map_err(SessionError::other)?;
            if let Some(object) = reply.as_object_mut() {
              object.remove("protocolVersion");
              object.remove("ok");
            }
            to_json(&reply).map_err(SessionError::from)
          })
          .transpose()
      }
      .boxed()
    });
  }
  Arc::new(options)
}

fn historical_task(options: Arc<CodemodeToolOptions>, host: Arc<Host>) -> RunTask {
  define_task(
    TaskDefinition::new(
      RUN_TASK_KIND,
      1,
      |_: &RunTaskInput| Ok(RunCheckpoint::Run),
      |_, _, _| async { Err(SessionError::error("historical task unexpectedly aborted")) },
    )
    .phase("run", move |task, runtime, cx: Context| {
      let options = Arc::clone(&options);
      let host = Arc::clone(&host);
      async move {
        let RunTaskInput::Run { code } = &task.input else {
          return Err(SessionError::error("historical run input"));
        };
        run_codemode_task(options, Arc::clone(runtime.backend()), cx.clone(), code).await?;
        host.nominal_complete.store(true, Ordering::SeqCst);
        let signal = cx.abort_signal().expect("task invocation signal");
        Err(SessionError::Aborted(signal.cancelled().await))
      }
    }),
  )
}

fn migrated_task(services: Arc<RunServices>, host: Arc<Host>) -> RunTask {
  define_task(
    TaskDefinition::new(
      RUN_TASK_KIND,
      1,
      |_: &RunTaskInput| Ok(RunCheckpoint::Run),
      |_, _, _| async { Err(SessionError::error("migration task unexpectedly aborted")) },
    )
    .phase("run", move |task, runtime, cx: Context| {
      let services = Arc::clone(&services);
      let host = Arc::clone(&host);
      async move {
        let RunTaskInput::Run { code } = &task.input else {
          return Err(SessionError::error("migration run input"));
        };
        run_task::script(&services, &task, &runtime, code, &cx).await?;
        host.drain_complete.store(true, Ordering::SeqCst);
        let signal = cx.abort_signal().expect("task invocation signal");
        Err(SessionError::Aborted(signal.cancelled().await))
      }
    }),
  )
}

async fn open(path: &Path, host: &Arc<Host>, runner: Runner) -> Opened {
  let faux = faux_provider(RegisterFauxProviderOptions::default());
  let models = create_models(CreateModelsOptions::default());
  models.set_provider(faux.provider.clone());
  let harness_cell = HarnessCell::default();
  let services = Arc::new(WorkflowServices {
    host_requests: host.requests(),
    harness: harness_cell.clone(),
  });
  let options = Arc::new(CodemodeToolOptions {
    models: CodemodeModels::Excluded,
    classifier: ClassifierDefault::Unset,
    globals: globals::globals(&services),
    ..CodemodeToolOptions::new(CodemodeSandbox::new(CodemodeSandboxOptions::default()))
  });
  let run_services = Arc::new(RunServices {
    options: Arc::clone(&options),
    harness: harness_cell.clone(),
    closing: SessionClosing::default(),
  });
  let definition = match runner {
    Runner::Historical => historical_task(historical_options(&options), Arc::clone(host)),
    Runner::HoldAfterDrain => migrated_task(run_services, Arc::clone(host)),
    Runner::Current => run_task::run_task(&run_services),
  };
  let registry = create_registry();
  registry
    .install(define_extension(Extension {
      name: "test.workflow-v3".to_owned(),
      tasks: vec![definition.erase()],
      ..Extension::default()
    }))
    .unwrap();
  let storage = open_native_jsonl_storage(
    path.to_str().expect("UTF-8 test path"),
    &BACKGROUND_CONTEXT,
    JsonlStorageOptions::default(),
  )
  .await
  .unwrap();
  let harness = Harness::open(
    Arc::new(storage),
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
  Opened {
    harness,
    root,
    definition,
    faux,
  }
}

fn record(name: &str, resume: Option<String>) -> RunRecord {
  let mut record = RunRecord::start(
    WorkflowMeta {
      name: name.to_owned(),
      description: "v3 replay".to_owned(),
      phases: Vec::new(),
    },
    WorkflowSize::Small,
    WorkflowLimits { concurrency: 1 },
    0.0,
    resume,
    "test".to_owned(),
  );
  record.replay_version = 0;
  record
}

async fn start(opened: &Opened, source: String) -> TaskId {
  let conversation_id = opened.root.id();
  let definition = opened.definition.as_definition_ref();
  opened
    .root
    .commit(
      move |tx| async move {
        tx.doc(&CODEMODE_STORE_DOC, conversation_id).await?.set(
          "values",
          to_json(&json!({ "resurrect": "initial", "deleteMe": "initial" }))?,
        )?;
        let mut cached = record("earlier", None);
        cached.state = WorkflowRunState::Done;
        cached.settled = true;
        cached.agents.insert(
          1,
          AgentRow {
            ordinal: 1,
            label: "cached".to_owned(),
            phase: None,
            status: WorkflowAgentStatus::Done,
            key: resume_key("cached", &json!({ "label": "cached" }), 0),
            child_name: Some("earlier-child".to_owned()),
            retries: Vec::new(),
            child_session_id: Some("earlier-session".to_owned()),
            result: Some(Value::Null),
            note: None,
            batch: None,
          },
        );
        tx_put_run(&tx, conversation_id, "999", &mut cached).await?;
        let task = run_task::create_background_task(
          &tx,
          definition,
          conversation_id,
          &RunTaskInput::Run { code: source },
        )
        .await?;
        tx_put_run(
          &tx,
          conversation_id,
          &task.to_string(),
          &mut record("upgrade", Some("999".to_owned())),
        )
        .await?;
        Ok(task)
      },
      &BACKGROUND_CONTEXT,
    )
    .await
    .unwrap()
}

async fn stored(opened: &Opened) -> Value {
  let value = opened
    .harness
    .snapshot(&CODEMODE_STORE_DOC, opened.root.id(), &BACKGROUND_CONTEXT)
    .await
    .unwrap()
    .expect("conversation store");
  let store: CodemodeStore = from_json(&JsonValue::Object(value)).unwrap();
  serde_json::to_value(store.values).unwrap()
}

async fn external_store(opened: &Opened, values: Value) {
  let conversation_id = opened.root.id();
  opened
    .root
    .commit(
      move |tx| async move {
        tx.doc(&CODEMODE_STORE_DOC, conversation_id)
          .await?
          .set("values", to_json(&values)?)?;
        Ok(())
      },
      &BACKGROUND_CONTEXT,
    )
    .await
    .unwrap();
}

async fn replay(opened: &Opened, task: TaskId) -> (CodemodeRunState, CodemodeJournal) {
  let run = opened
    .harness
    .snapshot(&CODEMODE_RUN_DOC, task, &BACKGROUND_CONTEXT)
    .await
    .unwrap()
    .expect("code mode start");
  let journal = opened
    .harness
    .snapshot(&CODEMODE_JOURNAL_DOC, task, &BACKGROUND_CONTEXT)
    .await
    .unwrap()
    .expect("original journal");
  (
    from_json(&JsonValue::Object(run)).unwrap(),
    from_json(&JsonValue::Object(journal)).unwrap(),
  )
}

async fn eventually<F, Fut>(opened: &Opened, task: TaskId, boundary: &str, mut ready: F)
where
  F: FnMut() -> Fut,
  Fut: Future<Output = bool>,
{
  let waited = tokio::time::timeout(Duration::from_secs(10), async {
    while !ready().await {
      tokio::time::sleep(Duration::from_millis(5)).await;
    }
  })
  .await;
  if waited.is_err() {
    let task_state = opened
      .harness
      .get_task(task, &BACKGROUND_CONTEXT)
      .await
      .map(|task| task.map(|task| task.state));
    let runs = read_runs(&opened.harness, opened.root.id(), &BACKGROUND_CONTEXT).await;
    let run = opened
      .harness
      .snapshot(&CODEMODE_RUN_DOC, task, &BACKGROUND_CONTEXT)
      .await;
    let journal = opened
      .harness
      .snapshot(&CODEMODE_JOURNAL_DOC, task, &BACKGROUND_CONTEXT)
      .await;
    let store = opened
      .harness
      .snapshot(&CODEMODE_STORE_DOC, opened.root.id(), &BACKGROUND_CONTEXT)
      .await;
    panic!("{boundary} timed out: task={task_state:?}, workflow={runs:?}, codemode={run:?}, journal={journal:?}, store={store:?}");
  }
}

async fn reports(opened: &Opened) -> Vec<String> {
  let entries = opened
    .root
    .entries(
      ConversationEntryQuery::default(),
      100,
      None,
      &BACKGROUND_CONTEXT,
    )
    .await
    .unwrap();
  let entries = serde_json::to_value(entries.items).unwrap();
  entries
    .as_array()
    .unwrap()
    .iter()
    .filter_map(|entry| entry["model"].as_array())
    .flatten()
    .filter_map(|message| message["content"].as_str())
    .filter(|text| text.starts_with("[job-settled job:workflow-"))
    .map(str::to_owned)
    .collect()
}

async fn upgrade(boundary: Boundary) {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("session");
  let host = Host::new();
  let old = open(&path, &host, Runner::Historical).await;
  let source = boundary.source();
  let task = start(&old, source.clone()).await;
  old.harness.resume().unwrap();
  match boundary {
    Boundary::Pending => {
      eventually(&old, task, "historical agents running", || async {
        let children = host.children.lock().unwrap();
        children.labels.values().any(|label| label == "writer") && children.collects.len() >= 2
      })
      .await;
    }
    Boundary::NominalCompletion => {
      eventually(&old, task, "historical nominal result", || async {
        host.nominal_complete.load(Ordering::SeqCst)
      })
      .await;
    }
  }
  if matches!(boundary, Boundary::Pending) {
    eventually(
      &old,
      task,
      "historical journal acknowledgements",
      || async {
        let (_, journal) = replay(&old, task).await;
        journal.entries.len() >= 2
          && journal
            .entries
            .iter()
            .all(|entry| entry.issued_after.is_some())
      },
    )
    .await;
  }
  let (original_run, original_journal) = replay(&old, task).await;
  assert_eq!(original_journal.first_issued, Some(1));
  assert_eq!(original_journal.entries[0].issued_after, Some(2));
  match boundary {
    Boundary::Pending => assert_eq!(original_journal.entries[1].issued_after, Some(4)),
    Boundary::NominalCompletion => {
      assert_eq!(original_journal.entries.len(), 2);
      assert_eq!(original_journal.entries[1].issued_after, None);
      assert_eq!(original_run.result.as_ref().unwrap().is_error, Some(false));
      assert_eq!(
        host
          .children
          .lock()
          .unwrap()
          .labels
          .values()
          .cloned()
          .collect::<BTreeSet<_>>(),
        BTreeSet::from(["finished".to_owned()])
      );
    }
  }
  assert_eq!(
    original_journal.entries[0].global.as_ref().unwrap().name,
    "wf.agent"
  );
  assert_eq!(
    original_journal.entries[1].global.as_ref().unwrap().name,
    "wf.agent"
  );
  assert_eq!(
    original_journal.entries[0].global.as_ref().unwrap().args,
    Some(
      to_json(&json!({
        "ordinal": 1, "occurrence": 0, "prompt": "cached", "options": { "label": "cached" },
      }))
      .unwrap()
    )
  );
  if matches!(boundary, Boundary::Pending) {
    assert_eq!(original_journal.entries.len(), 3);
    let batch = original_journal.entries[2].global.as_ref().unwrap();
    assert_eq!(batch.name, "wf.batch");
    assert_eq!(original_journal.entries[2].issued_after, Some(5));
    let args = serde_json::to_value(batch.args.as_ref().unwrap()).unwrap();
    assert_eq!(args["writing"], 0);
    assert!(args.get("active").is_none());
    assert!(args.get("slots").is_none());
  }
  assert_eq!(
    original_run.result.is_some(),
    matches!(boundary, Boundary::NominalCompletion)
  );
  let before = read_runs(&old.harness, old.root.id(), &BACKGROUND_CONTEXT)
    .await
    .unwrap();
  assert_eq!(
    before.runs[&task.to_string()].agents[&1].status,
    WorkflowAgentStatus::Cached
  );
  assert_eq!(
    before.runs[&task.to_string()].agents[&2].status,
    WorkflowAgentStatus::Done
  );
  let collects = host.children.lock().unwrap().collects.len();
  if matches!(boundary, Boundary::NominalCompletion) {
    assert_eq!(
      stored(&old).await,
      json!({
        "deleteMe": "initial",
        "preserve": "original",
        "rewrite": "same",
        "localOnly": "script-value",
      })
    );
    external_store(
      &old,
      json!({
        "preserve": "external",
        "rewrite": "external",
        "resurrect": "restored",
        "deleteMe": "external",
        "localOnly": "external-local",
        "externalOnly": "untouched",
      }),
    )
    .await;
  }
  old.harness.close(&BACKGROUND_CONTEXT).await.unwrap();
  drop(old);

  let runner = match boundary {
    Boundary::Pending => Runner::Current,
    Boundary::NominalCompletion => Runner::HoldAfterDrain,
  };
  let mut current = open(&path, &host, runner).await;
  assert_eq!(
    replay(&current, task).await,
    (original_run.clone(), original_journal.clone())
  );
  assert_eq!(
    serde_json::to_value(
      current
        .harness
        .get_task(task, &BACKGROUND_CONTEXT)
        .await
        .unwrap()
        .unwrap()
        .input
    )
    .unwrap()["code"],
    source
  );
  current
    .faux
    .append_responses(vec![FauxResponseStep::Message(Box::new(
      faux_assistant_message(
        "workflow report consumed",
        FauxAssistantMessageOptions::default(),
      ),
    ))]);
  current.harness.resume().unwrap();
  eventually(&current, task, "resumed child collection", || async {
    host.children.lock().unwrap().collects.len() > collects
  })
  .await;
  let (continued, journal) = replay(&current, task).await;
  assert_eq!(continued.start, original_run.start);
  assert_eq!(journal.first_issued, original_journal.first_issued);
  let mut expected_entries = original_journal.entries.clone();
  if matches!(boundary, Boundary::NominalCompletion) {
    expected_entries[1].issued_after = Some(4);
  }
  assert_eq!(
    &journal.entries[..original_journal.entries.len()],
    expected_entries.as_slice()
  );
  assert!(continued.result.is_none());
  host.released.send_replace(true);
  let mut expected_store = match boundary {
    Boundary::Pending => json!({
      "preserve": "original",
      "rewrite": "same",
      "localOnly": "script-value",
      "new": "drained",
      "loadedFromReplay": "script-value",
      "drainCount": 1,
    }),
    Boundary::NominalCompletion => json!({
      "preserve": "external",
      "rewrite": "same",
      "resurrect": "restored",
      "localOnly": "external-local",
      "externalOnly": "untouched",
      "new": "drained",
      "loadedFromReplay": "script-value",
      "drainCount": 1,
    }),
  };
  if matches!(boundary, Boundary::NominalCompletion) {
    eventually(&current, task, "migrated drain result", || async {
      host.drain_complete.load(Ordering::SeqCst)
    })
    .await;
    assert_eq!(stored(&current).await, expected_store);
    let drained = replay(&current, task).await;
    assert!(drained.0.result.is_some());
    assert_eq!(drained.0.start, original_run.start);
    expected_store = json!({
      "preserve": "after-drain",
      "rewrite": "after-drain",
      "resurrect": "restored-again",
      "deleteMe": "restored-again",
      "localOnly": "after-drain",
      "externalOnly": "still-newer",
      "new": "after-drain",
      "loadedFromReplay": "after-drain",
      "drainCount": 41,
    });
    external_store(&current, expected_store.clone()).await;
    current.harness.close(&BACKGROUND_CONTEXT).await.unwrap();
    current = open(&path, &host, Runner::Current).await;
    assert_eq!(replay(&current, task).await, drained);
    assert_eq!(stored(&current).await, expected_store);
    current
      .faux
      .append_responses(vec![FauxResponseStep::Message(Box::new(
        faux_assistant_message(
          "workflow report consumed",
          FauxAssistantMessageOptions::default(),
        ),
      ))]);
    current.harness.resume().unwrap();
  }
  tokio::time::timeout(
    Duration::from_secs(10),
    current.harness.wait_for_task(task, &BACKGROUND_CONTEXT),
  )
  .await
  .unwrap()
  .unwrap();
  current
    .harness
    .wait_for_idle(&BACKGROUND_CONTEXT)
    .await
    .unwrap();
  assert_eq!(stored(&current).await, expected_store);

  let runs = read_runs(&current.harness, current.root.id(), &BACKGROUND_CONTEXT)
    .await
    .unwrap();
  let run = &runs.runs[&task.to_string()];
  assert_eq!(run.state, WorkflowRunState::Done, "{run:?}");
  assert!(run.settled);
  assert!(run.problems.is_empty(), "{run:?}");
  assert_eq!(run.agents[&1].status, WorkflowAgentStatus::Cached);
  assert_eq!(run.agents[&1].result, Some(Value::Null));
  for agent in run.agents.values().skip(1) {
    assert_eq!(agent.status, WorkflowAgentStatus::Done, "{agent:?}");
    let answer = format!("answer:{}", agent.label);
    assert_eq!(
      agent.result,
      Some(if agent.label == "writer" {
        json!({ "result": answer, "conflicts": [] })
      } else {
        json!(answer)
      })
    );
  }
  {
    let children = host.children.lock().unwrap();
    assert_eq!(
      children.labels.values().cloned().collect::<BTreeSet<_>>(),
      boundary.spawned_labels()
    );
    assert_eq!(children.spawns.len(), boundary.spawned_labels().len());
    assert_eq!(
      children.spawns.iter().collect::<BTreeSet<_>>().len(),
      children.spawns.len()
    );
  }
  let delivered = reports(&current).await;
  assert_eq!(delivered.len(), 1, "{delivered:?}");
  assert!(
    delivered[0]
      .lines()
      .next()
      .unwrap()
      .ends_with(" status:ok]"),
    "{}",
    delivered[0]
  );
  assert!(delivered[0].contains("(upgrade): done"), "{}", delivered[0]);
  let output: Value =
    serde_json::from_str(delivered[0].split_once("Output:").unwrap().1.trim()).unwrap();
  let expected = match boundary {
    Boundary::Pending => {
      json!({ "cached": null, "finished": "answer:finished", "barrier": "answer:barrier" })
    }
    Boundary::NominalCompletion => json!({ "cached": null, "finished": "answer:finished" }),
  };
  assert_eq!(output, expected);
  current.harness.close(&BACKGROUND_CONTEXT).await.unwrap();
  drop(current);

  let reopened = open(&path, &host, Runner::Current).await;
  reopened.harness.resume().unwrap();
  reopened
    .harness
    .wait_for_idle(&BACKGROUND_CONTEXT)
    .await
    .unwrap();
  assert_eq!(reports(&reopened).await, delivered);
  assert_eq!(
    host.children.lock().unwrap().spawns.len(),
    boundary.spawned_labels().len()
  );
  assert_eq!(stored(&reopened).await, expected_store);
  reopened.harness.close(&BACKGROUND_CONTEXT).await.unwrap();
}

#[tokio::test]
async fn resume_rejects_a_legacy_success_with_a_failed_handback_and_reports_the_new_error() {
  let dir = tempfile::tempdir().unwrap();
  let host = Host::new();
  let reason = format!("handing back {}: permission denied", "deep/".repeat(40));
  host.children.lock().unwrap().handback_error = Some(reason.clone());
  let opened = open(&dir.path().join("session"), &host, Runner::Current).await;
  let source = super::source(
    &record("upgrade", Some("999".to_owned())),
    true,
    "",
    r#"return await agent("edit", { label: "writer", scope: ["part.rs"] });"#,
  );
  let task = start(&opened, source).await;
  let conversation_id = opened.root.id();
  opened
    .root
    .commit(
      move |tx| async move {
        let mut old = super::run_doc::required_run(&tx, conversation_id, "999").await?;
        let agent = old.agents.get_mut(&1).unwrap();
        agent.key = resume_key(
          "edit",
          &json!({ "label": "writer", "scope": ["part.rs"] }),
          0,
        );
        agent.batch = Some(1);
        agent.result = Some(json!({ "result": "done", "conflicts": [] }));
        tx_put_run(&tx, conversation_id, "999", &mut old).await?;
        let child = serde_json::from_value(json!({
          "taskId": 998,
          "rlmChildId": "old-writer",
          "sessionId": "earlier-session",
          "sessionName": "earlier-child",
          "label": "writer",
          "startedAt": 0.0,
          "status": "done",
          "settled": true,
          "handback": { "kind": "failed", "error": "failed to integrate" },
        }))
        .unwrap();
        crate::orchestration::children::tx_put_row(&tx, conversation_id, &child).await
      },
      &BACKGROUND_CONTEXT,
    )
    .await
    .unwrap();
  opened
    .faux
    .append_responses(vec![FauxResponseStep::Message(Box::new(
      faux_assistant_message("noted", FauxAssistantMessageOptions::default()),
    ))]);
  opened.harness.resume().unwrap();
  tokio::time::timeout(
    Duration::from_secs(10),
    opened.harness.wait_for_task(task, &BACKGROUND_CONTEXT),
  )
  .await
  .unwrap()
  .unwrap();
  opened
    .harness
    .wait_for_idle(&BACKGROUND_CONTEXT)
    .await
    .unwrap();
  let runs = read_runs(&opened.harness, conversation_id, &BACKGROUND_CONTEXT)
    .await
    .unwrap();
  let run = &runs.runs[&task.to_string()];
  assert!(matches!(run.state, WorkflowRunState::Failed { .. }));
  assert_eq!(run.agents[&1].status, WorkflowAgentStatus::Failed);
  assert_eq!(run.reusable(), 0);
  assert_eq!(host.children.lock().unwrap().spawns.len(), 1);
  let delivered = reports(&opened).await;
  assert_eq!(delivered.len(), 1);
  assert!(delivered[0].contains("status:error]"), "{}", delivered[0]);
  assert!(delivered[0].contains(&reason), "{}", delivered[0]);
  opened.harness.close(&BACKGROUND_CONTEXT).await.unwrap();
}

#[tokio::test]
async fn original_v3_pending_journal_reopens_without_lost_or_duplicated_agents() {
  upgrade(Boundary::Pending).await;
}

#[tokio::test]
async fn original_v3_nominal_result_reopens_and_drains_queued_work_once() {
  upgrade(Boundary::NominalCompletion).await;
}
