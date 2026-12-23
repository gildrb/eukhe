//! The agent tree over the children: a split spawns both children in their
//! own copies with their places, a split child's own first request states
//! the split rule and its place, a refused split names its first failing
//! check, a split whose children cannot start fails and shows it once, a
//! help leaf works read-only in the parent's directory, a failed split
//! child runs again once, and an abort of the turn cancels the subtree.

use eukhe_ai::utils::text::get_system_message_text;
use eukhe_ai::utils::transcript::get_current_system_message;
use eukhe_types::daemon::agent_tree::{TreePlace, TreeRole};

use super::*;
use crate::child_workspace::WorkspaceMode;
use crate::durable::deps::{ParentLink, SessionRole};
use crate::durable::{open_session, SessionConfig, SessionStorage};

/// The places and workspaces the host was asked to spawn, by tree path:
/// a split's two children spawn concurrently, in either order.
fn spawned(host: &FakeHost) -> Vec<(Option<TreePlace>, WorkspaceMode)> {
  let mut spawns: Vec<_> = lock(&host.state)
    .spawns
    .iter()
    .map(|spawn| (spawn.tree.clone(), spawn.workspace))
    .collect();
  spawns.sort_by(|(left, _), (right, _)| {
    let path = |place: &Option<TreePlace>| place.as_ref().map(|place| place.path.clone());
    path(left).cmp(&path(right))
  });
  spawns
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_split_spawns_both_children_in_their_own_copies() {
  let setup = setup();
  let host = FakeHost::new();
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  split_children(&opened, &setup, &["src/a"], &["src/b", "docs"]).await;
  let place = |role, scope: &[&str], path: &str| TreePlace {
    role,
    scope: scope.iter().map(|path| (*path).to_owned()).collect(),
    path: path.to_owned(),
    deadline: None,
  };
  assert_eq!(
    spawned(&host),
    vec![
      (
        Some(place(TreeRole::Left, &["src/a"], "L")),
        WorkspaceMode::Isolated
      ),
      (
        Some(place(TreeRole::Right, &["src/b", "docs"], "R")),
        WorkspaceMode::Isolated
      ),
    ]
  );
  opened.root.wait_for_idle(cx()).await.unwrap();
  opened.harness.close(cx()).await.unwrap();
}

/// The system prompt of the first request of a child session opened at
/// `place`, as the daemon opens a spawned child (its place from the
/// spawn's metadata, a child host to split through).
async fn first_system_prompt(place: TreePlace, host: Arc<FakeHost>) -> String {
  first_request(place, host).await.0
}

async fn first_request(place: TreePlace, host: Arc<FakeHost>) -> (String, Vec<String>) {
  let _env_lock = crate::kernel::bootstrap::KERNEL_ENV_LOCK.lock().await;
  let dir = tempfile::tempdir().expect("tempdir");
  let (agent_dir, cwd) = (dir.path().join("agent"), dir.path().join("project"));
  std::fs::create_dir_all(&agent_dir).expect("agent dir");
  std::fs::create_dir_all(&cwd).expect("cwd");
  let faux = faux_provider(RegisterFauxProviderOptions::default());
  let models = create_models(CreateModelsOptions::default());
  models.set_provider(faux.provider.clone());
  let sent = Arc::new(Mutex::new(None));
  let capture = Arc::clone(&sent);
  faux.set_responses(vec![FauxResponseStep::factory(move |context, _, _, _| {
    let system = get_current_system_message(context.messages()).expect("a system prompt");
    let tools = system
      .tools_added
      .as_deref()
      .unwrap_or_default()
      .iter()
      .map(|tool| tool.name.clone())
      .collect();
    *lock(&capture) = Some((get_system_message_text(&system), tools));
    Ok(faux_assistant_message(
      "done",
      FauxAssistantMessageOptions::default(),
    ))
  })]);
  let model = faux.get_model();
  let mut config = SessionConfig::new(
    &agent_dir,
    &cwd,
    "0192a000-0000-7000-8000-0000000000c1",
    SessionStorage::Memory,
  );
  config.models = Some(models);
  config.model = Some(
    ModelRef {
      provider: model.provider.as_str().to_owned(),
      model_id: model.id.to_string(),
    }
    .into(),
  );
  config.role = SessionRole {
    rlm_depth: 1,
    rlm_max_depth: 3,
    parent: Some(ParentLink {
      session_id: PARENT_SESSION_ID.to_owned(),
      task_id: None,
      agent_name: None,
      spawned_by_request_id: None,
    }),
    worker: false,
    tree: Some(place),
  };
  config.children = Some(host as Arc<dyn RlmSubagentHost>);
  let session = open_session(config, cx()).await.expect("open");
  session
    .root()
    .submit(InputSubmissionDraft::new("do the left half"), cx())
    .await
    .expect("submitted");
  session.root().wait_for_idle(cx()).await.expect("idle");
  session.close(cx()).await.expect("close");
  let system = lock(&sent).take();
  system.expect("the request was captured")
}

/// The parent's task text says nothing of splitting: the child's own
/// system prompt carries the split rule, its scope and its room to split.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_split_childs_first_request_states_the_split_rule_and_its_scope() {
  let setup = setup();
  let host = FakeHost::new();
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  split_children(&opened, &setup, &["src/a", "docs"], &["src/b"]).await;
  opened.root.wait_for_idle(cx()).await.unwrap();
  opened.harness.close(cx()).await.unwrap();
  let left = spawned(&host)
    .into_iter()
    .find_map(|(place, _)| place.filter(|place| place.role == TreeRole::Left));
  let system = first_system_prompt(left.expect("the left child's place"), host).await;
  assert!(
    system.contains("Split when two halves write disjoint files"),
    "{system}"
  );
  assert!(
    system.contains(
      "Agent tree: you are node L (`src/a`, `docs`; write only there). \
             You may split into two children with disjoint non-empty write scopes."
    ),
    "{system}"
  );
}

/// Regression: a workflow's writing agent is a node of its session's
/// tree. Alone in its batch, the root's agent was told it is the root;
/// it is node L, below the root, in its own copy.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_workflow_agent_of_the_root_is_a_node_below_it() {
  use crate::durable::workflow::{batch, tree as workflow_tree};

  let setup = setup();
  let host = FakeHost::new();
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  let reply = request_turn(&opened, &setup, "rlm.tree_facts", json!({})).await;
  let facts =
    workflow_tree::facts(&serde_json::from_str(&reply).expect("facts JSON")).expect("facts");
  let writers = [(1, vec!["src/a".to_owned()])];
  let planned = batch::plan(facts.room, &facts.write_scope, &[], &writers, None).expect("plan");
  let crowned = batch::crown(&planned).expect("crown");
  let leaf = batch::place(&planned, &crowned, 1).expect("the agent's place");
  let kwargs = Value::Object(workflow_tree::leaf_kwargs(&planned, &leaf));
  let spawned_reply = spawn_turn(&opened, &setup, "do src/a", kwargs).await;
  assert!(!spawned_reply.starts_with("error:"), "{spawned_reply}");
  opened.root.wait_for_idle(cx()).await.unwrap();
  opened.harness.close(cx()).await.unwrap();
  let place = spawned(&host)
    .into_iter()
    .find_map(|(place, _)| place)
    .expect("the agent's place");
  let system = first_system_prompt(place, host).await;
  assert!(
    system.contains(
      "Agent tree: you are node L (`src/a`; write only there). \
             You may split into two children with disjoint non-empty write scopes. Your workspace is your own \
             copy: `git status` and `git diff` show your changes since your start."
    ),
    "{system}"
  );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_split_names_its_first_failing_check_and_spawns_nothing() {
  let setup = setup();
  let host = FakeHost::new();
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  let split = |left: &str, right: &str| {
    json!({
        "left": { "scope": [left], "task": "l" },
        "right": { "scope": [right], "task": "r" },
    })
  };
  let overlapping = request_turn(&opened, &setup, "rlm.split", split("src", "src/a")).await;
  let empty = request_turn(
    &opened,
    &setup,
    "rlm.split",
    json!({ "left": { "scope": [], "task": "l" }, "right": { "scope": ["b"], "task": "r" } }),
  )
  .await;
  let spawns_after_refusals = host.spawn_keys().len();
  split_children(&opened, &setup, &["a"], &["b"]).await;
  let again = request_turn(&opened, &setup, "rlm.split", split("c", "d")).await;
  assert_eq!(
    (overlapping, empty, spawns_after_refusals, again),
    (
      "error: own, left and right must split the node's scope exactly, each half non-empty"
        .to_owned(),
      "error: rlm.split left scope must be a non-empty list of paths".to_owned(),
      0,
      "error: the node has already split".to_owned(),
    )
  );
  opened.root.wait_for_idle(cx()).await.unwrap();
  opened.harness.close(cx()).await.unwrap();
}

/// A split whose children cannot be created fails, never a success with
/// no children: the model reads both children's errors as the tool's
/// result, and the user sees the failure once, as one display-only row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_split_whose_children_cannot_start_fails_and_shows_it_once() {
  let setup = setup();
  let host = FakeHost::new();
  lock(&host.state).spawn_error = Some("the worker socket cannot be bound".to_owned());
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  let reply = request_turn(
    &opened,
    &setup,
    "rlm.split",
    json!({
        "left": { "scope": ["a"], "task": "l", "name": "left" },
        "right": { "scope": ["b"], "task": "r", "name": "right" },
    }),
  )
  .await;
  opened.root.wait_for_idle(cx()).await.unwrap();
  let notices: Vec<String> = opened
    .root
    .entries(ConversationEntryQuery::default(), 1000, None, cx())
    .await
    .unwrap()
    .items
    .into_iter()
    .filter_map(|entry| {
      crate::durable::entries::CUSTOM_ENTRY
        .narrow(entry)
        .expect("eukhe.custom data")
    })
    .map(|entry| entry.data().clone())
    .filter(|data| {
      data.custom_type == eukhe_types::custom_type::SPAWN_FAILED_NOTICE_CUSTOM_TYPE && data.display
    })
    .map(|data| match data.content {
      Some(UserContent::Text(text)) => text,
      other => panic!("the notice is text: {other:?}"),
    })
    .collect();
  assert!(reply.starts_with("error: "), "{reply}");
  assert_eq!(
    reply.matches("the worker socket cannot be bound").count(),
    2,
    "both children's errors reach the model: {reply}"
  );
  assert_eq!(notices.len(), 1, "{notices:?}");
  assert!(
    notices[0].starts_with("rlm.split failed: ")
      && notices[0].contains("the worker socket cannot be bound"),
    "{notices:?}"
  );
  // The failed admission rolled back: the node splits again with the
  // same names and scopes, and this time the children start.
  lock(&host.state).spawn_error = None;
  let spawns_before_retry = host.spawn_keys().len();
  let retry = request_turn(
    &opened,
    &setup,
    "rlm.split",
    json!({
        "left": { "scope": ["a"], "task": "l", "name": "left" },
        "right": { "scope": ["b"], "task": "r", "name": "right" },
    }),
  )
  .await;
  assert!(
    !retry.starts_with("error: "),
    "the node splits again after the rolled-back attempt: {retry}"
  );
  opened.root.wait_for_idle(cx()).await.unwrap();
  assert_eq!(
    host.spawn_keys().len(),
    spawns_before_retry + 2,
    "the retry spawned both children"
  );
  opened.harness.close(cx()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_help_leaf_works_read_only_in_the_parents_directory() {
  let setup = setup();
  let host = FakeHost::new();
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  spawn_child(&opened, &setup).await;
  assert_eq!(
    spawned(&host),
    vec![(
      Some(TreePlace {
        role: TreeRole::Help,
        scope: Vec::new(),
        path: String::new(),
        deadline: None,
      }),
      WorkspaceMode::Shared
    )]
  );
  opened.root.wait_for_idle(cx()).await.unwrap();
  opened.harness.close(cx()).await.unwrap();
}

/// Completed research keeps its answers for later writing and synthesis.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn completed_research_preserves_later_workflow_stages() {
  use crate::durable::workflow::{batch, tree as workflow_tree};

  let setup = setup();
  let host = FakeHost::new();
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  for ordinal in 1..=16 {
    let reply = spawn_turn(
      &opened,
      &setup,
      PROMPT,
      json!({ "name": format!("research-{ordinal}"), "report": "silent" }),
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
      .expect("the research child");
    host.settle(
      &row.session_id,
      RlmChildRunState::Answered {
        answer_preview: Some("research result".to_owned()),
      },
      None,
    );
    opened
      .harness
      .wait_for_task(TaskId::<Value>::from_number(row.task_id), cx())
      .await
      .unwrap();
  }
  let reply = handle(&opened, "rlm.tree_facts", json!({})).await.unwrap();
  let facts = workflow_tree::facts(&reply).expect("workflow facts");
  let writers = (1..=4)
    .map(|ordinal| (ordinal, vec![format!("docs/{ordinal}.md")]))
    .collect::<Vec<_>>();
  let planned =
    batch::plan(facts.room, &facts.write_scope, &[], &writers, None).expect("writing batch");
  assert_eq!(planned.leaves.len(), 4);
  let synthesis = spawn_turn(
    &opened,
    &setup,
    "Synthesize the research",
    json!({ "report": "silent" }),
  )
  .await;
  assert!(synthesis.contains("rlm_child_id"), "{synthesis}");
  opened.root.wait_for_idle(cx()).await.unwrap();
  opened.harness.close(cx()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deep_writing_node_can_split_and_delegate_research() {
  let setup = setup();
  let host = FakeHost::new();
  let place = TreePlace {
    role: TreeRole::Left,
    scope: vec!["src".to_owned()],
    path: "LLLLLLLL".to_owned(),
    deadline: None,
  };
  let opened = open_at(
    Arc::new(MemoryStorage::new()),
    &setup,
    Arc::clone(&host),
    place,
  )
  .await;
  split_children(&opened, &setup, &["src/a"], &["src/b"]).await;
  let help = spawn_turn(&opened, &setup, "Research the integration", json!({})).await;
  assert!(help.contains("rlm_child_id"), "{help}");
  let children = spawned(&host);
  assert!(children.iter().any(|(place, workspace)| {
    place
      .as_ref()
      .is_some_and(|place| place.path == "LLLLLLLLL" && place.scope == vec!["src/a"])
      && *workspace == WorkspaceMode::Isolated
  }));
  assert!(children.iter().any(|(place, workspace)| {
    place
      .as_ref()
      .is_some_and(|place| place.role == TreeRole::Help && place.scope.is_empty())
      && *workspace == WorkspaceMode::Shared
  }));
  opened.root.wait_for_idle(cx()).await.unwrap();
  opened.harness.close(cx()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_help_agent_delegates_readonly_work_but_cannot_admit_writers() {
  use crate::durable::workflow::{batch, tree as workflow_tree};

  let setup = setup();
  let host = FakeHost::new();
  let place = TreePlace {
    role: TreeRole::Help,
    scope: Vec::new(),
    path: "LRLRLRLR".to_owned(),
    deadline: None,
  };
  let opened = open_at(
    Arc::new(MemoryStorage::new()),
    &setup,
    Arc::clone(&host),
    place.clone(),
  )
  .await;
  let reply = spawn_turn(&opened, &setup, "Research a subproblem", json!({})).await;
  assert!(reply.contains("rlm_child_id"), "{reply}");
  assert_eq!(spawned(&host), vec![(Some(place), WorkspaceMode::Shared)]);
  let reply = handle(&opened, "rlm.tree_facts", json!({})).await.unwrap();
  let facts = workflow_tree::facts(&reply).unwrap();
  assert_eq!(facts.write_scope, Vec::<String>::new());
  assert!(batch::plan(
    facts.room,
    &facts.write_scope,
    &[],
    &[(1, vec!["src/a".to_owned()])],
    None,
  )
  .is_err());
  let split = request_turn(
    &opened,
    &setup,
    "rlm.split",
    json!({
      "left": { "scope": ["src/a"], "task": "left" },
      "right": { "scope": ["src/b"], "task": "right" },
    }),
  )
  .await;
  assert_eq!(
    split,
    "error: own, left and right must split the node's scope exactly, each half non-empty"
  );
  assert_eq!(host.spawn_keys().len(), 1);
  opened.root.wait_for_idle(cx()).await.unwrap();
  opened.harness.close(cx()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_help_agents_roster_exposes_only_readonly_tools_and_workflow() {
  let place = TreePlace {
    role: TreeRole::Help,
    scope: Vec::new(),
    path: "LLLLLLLL".to_owned(),
    deadline: None,
  };
  let (system, mut tools) = first_request(place, FakeHost::new()).await;
  tools.sort();
  assert_eq!(tools, vec!["glob", "grep", "read", "workflow"]);
  assert!(system.contains("Use `workflow` to delegate further read-only work"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_split_child_runs_again_once_then_reports_its_failure() {
  let setup = setup();
  let host = FakeHost::new();
  lock(&host.state).patch = Some(vec![None, Some(1), None]);
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  let [left, _right] = split_children(&opened, &setup, &["a"], &["b"]).await;
  eventually(|| async { host.prompt_keys().len() == 2 }).await;
  let failed = || RlmChildRunState::Failed {
    failure: eukhe_types::input_origin::ChildFailure::Aborted,
    error: "boom".to_owned(),
  };
  host.settle(&left.session_id, failed(), None);
  let redo = format!("rlm:{}:redo", left.task_id);
  eventually(|| async { host.prompt_keys().contains(&redo) }).await;
  let running = row_of(&opened.harness, left.task_id).await.unwrap().status;
  host.settle(&left.session_id, RlmChildRunState::Running, None);
  setup.faux.append_responses(vec![answer("noted")]);
  host.settle(&left.session_id, failed(), None);
  opened
    .harness
    .wait_for_task(TaskId::<Value>::from_number(left.task_id), cx())
    .await
    .unwrap();
  opened.root.wait_for_idle(cx()).await.unwrap();
  let row = row_of(&opened.harness, left.task_id).await.unwrap();
  assert_eq!(
    (
      running,
      row.status,
      row.patch,
      host
        .prompt_keys()
        .iter()
        .filter(|key| **key == redo)
        .count(),
    ),
    (
      ChildStatus::Running,
      ChildStatus::Error,
      Some(vec![None, Some(1), None]),
      1
    )
  );
  opened.harness.close(cx()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_abort_of_the_turn_cancels_every_child_of_the_subtree() {
  let setup = setup();
  let host = FakeHost::new();
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  let [left, right] = split_children(&opened, &setup, &["a"], &["b"]).await;
  eventually(|| async { host.prompt_keys().len() == 2 }).await;
  crate::durable::children::cancel_tree(&opened.harness, ROOT_CONVERSATION_ID, cx())
    .await
    .unwrap();
  for row in [&left, &right] {
    opened
      .harness
      .wait_for_task(TaskId::<Value>::from_number(row.task_id), cx())
      .await
      .unwrap();
  }
  // Each child's task reacts to its abort on its own, so the host hears
  // the two cancels in either order.
  let mut cancelled: Vec<String> = lock(&host.state)
    .cancels
    .iter()
    .map(|cancel| cancel.session_id.clone())
    .collect();
  cancelled.sort();
  let mut expected = vec![left.session_id.clone(), right.session_id.clone()];
  expected.sort();
  let statuses = [
    row_of(&opened.harness, left.task_id).await.unwrap().status,
    row_of(&opened.harness, right.task_id).await.unwrap().status,
  ];
  assert_eq!(
    (cancelled, statuses),
    (expected, [ChildStatus::Cancelled, ChildStatus::Cancelled])
  );
  opened.root.wait_for_idle(cx()).await.unwrap();
  opened.harness.close(cx()).await.unwrap();
}
