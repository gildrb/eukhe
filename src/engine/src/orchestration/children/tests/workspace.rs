use super::*;
use crate::orchestration::children::registry::HandbackOutcome;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_finished_split_child_hands_back_its_scope() {
  let setup = setup();
  let host = FakeHost::new();
  let handback = RlmChildHandback {
    handback: ScopedHandback {
      taken: vec!["a/x.txt".to_owned()],
      outside: vec!["b/y.txt".to_owned()],
      conflicts: Vec::new(),
      kept: Some("/workspaces/kept".to_owned()),
      patch: vec![None, Some(1), None],
    },
    child_check: CheckRun::None,
    parent_check: CheckRun::None,
  };
  lock(&host.state).handback = Some(handback.clone());
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  let [left, _right] = split_children(&opened, &setup, &["a"], &["b"]).await;
  eventually(|| async { host.prompt_keys().len() == 2 }).await;

  setup.faux.append_responses(vec![answer("noted")]);
  host.settle(
    &left.session_id,
    RlmChildRunState::Answered {
      answer_preview: Some("done".to_owned()),
    },
    None,
  );
  opened
    .harness
    .wait_for_task(TaskId::<Value>::from_number(left.task_id), cx())
    .await
    .unwrap();
  opened.root.wait_for_idle(cx()).await.unwrap();

  let outcome = HandbackOutcome::Done {
    handback: Box::new(handback.clone()),
  };
  let row = row_of(&opened.harness, left.task_id).await.unwrap();
  assert_eq!(
    (row, lock(&host.state).handbacks.clone()),
    (
      ChildRow {
        run: ChildRun::Done {
          answer_preview: Some("done".to_owned()),
          acceptance: left.run.acceptance().cloned(),
          error: None,
          settled: true,
          read: left.read(),
        },
        handback: Some(outcome.clone()),
        ..left.clone()
      },
      vec![RlmChildHandbackRequest {
        session_id: left.session_id.clone(),
        rlm_child_id: left.rlm_child_id.clone(),
        units: vec![String::new(), "a".to_owned(), "b".to_owned()],
        scope: vec![false, true, false],
      }],
    )
  );
  assert_eq!(
        user_texts(&opened.root, "[child-exited").await,
        [format!(
            "[child-exited: no-reply child:{}]\n\nResume your work using the result below.\n\nLast assistant text: done\n\n{}",
            left.session_name,
            handback.text()
        )]
    );
  let collected = handle(
    &opened,
    "rlm.collect",
    json!({ "targets": [left.rlm_child_id] }),
  )
  .await
  .unwrap();
  assert_eq!(
    collected["results"][0]["handback"],
    Value::from(outcome.text())
  );
  opened.harness.close(cx()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn uncertified_and_missing_verdicts_keep_the_patch_without_applying_it() {
  use eukhe_bend::rules::agent_tree::{Dir, Status};
  use eukhe_types::acceptance::AcceptanceLabel;

  let setup = setup();
  let host = FakeHost::new();
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  let reply = request_turn(
    &opened,
    &setup,
    "rlm.split",
    json!({
      "left": { "scope": ["a"], "task": "edit a", "name": "left", "accept": [] },
      "right": { "scope": ["b"], "task": "edit b", "name": "right", "accept": [] },
    }),
  )
  .await;
  assert!(!reply.starts_with("error:"), "{reply}");
  eventually(|| async { host.prompt_keys().len() == 2 }).await;
  let children = read_children(&opened.harness, ROOT_CONVERSATION_ID, cx())
    .await
    .unwrap();
  for (name, dir, reason) in [
    ("left", Dir::Left, "checks passed, not certified"),
    ("right", Dir::Right, "no verdict"),
  ] {
    let row = children
      .children
      .values()
      .find(|row| row.session_name == name)
      .unwrap();
    let patch = if dir == Dir::Left {
      vec![None, Some(1), None]
    } else {
      vec![None, None, Some(1)]
    };
    {
      let mut state = lock(&host.state);
      state.patch = Some(patch.clone());
      state
        .answers
        .insert(row.session_id.clone(), "partial work".to_owned());
      if dir == Dir::Left {
        state.verdicts.insert(
          row.session_id.clone(),
          RlmChildVerdict {
            label: AcceptanceLabel::ChecksPassedNotCertified,
            confirmed: 1,
            checks: 1,
            open: Vec::new(),
          },
        );
      }
    }
    setup.faux.append_responses(vec![answer("noted")]);
    host.settle(
      &row.session_id,
      RlmChildRunState::Answered {
        answer_preview: Some("partial".to_owned()),
      },
      None,
    );
    opened
      .harness
      .wait_for_task(TaskId::<Value>::from_number(row.task_id), cx())
      .await
      .unwrap();
    opened.root.wait_for_idle(cx()).await.unwrap();
    let state = handle(&opened, "rlm.answer", json!({ "target": row.rlm_child_id }))
      .await
      .unwrap();
    assert_eq!(state["status"], "error");
    assert_eq!(state["failure"], json!({ "cause": "acceptance" }));
    assert_eq!(state["answer"], "partial work");
    assert_eq!(state["patch"], json!(patch));
    assert!(state["error"].as_str().unwrap().contains(reason), "{state}");
    let local = super::super::tree::read_local(&opened.harness, ROOT_CONVERSATION_ID, cx())
      .await
      .unwrap()
      .unwrap();
    assert_eq!(
      local.crown().tree.at(&[dir]).unwrap().info().status,
      Status::Failed
    );
  }
  assert_eq!(
    user_texts(&opened.root, "[child-failed: acceptance")
      .await
      .len(),
    2
  );
  assert_eq!(
    user_texts(&opened.root, "[child-exited").await,
    Vec::<String>::new()
  );
  assert_eq!(lock(&host.state).handbacks.len(), 2);
  assert_eq!(lock(&host.state).checks, []);
  assert_eq!(lock(&host.state).closes, []);
  opened.harness.close(cx()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_handback_keeps_the_answer_and_fails_the_split_even_after_a_reply() {
  use eukhe_bend::rules::agent_tree::{Dir, Status};

  let setup = setup();
  let host = FakeHost::new();
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  let [left, right] = split_children(&opened, &setup, &["a"], &["b"]).await;
  eventually(|| async { host.prompt_keys().len() == 2 }).await;
  let reason = "cannot apply a/x.txt: permission denied";
  for (row, error) in [(&left, Some(reason)), (&right, None)] {
    assert!(mark_child_replied(
      &opened.harness,
      ROOT_CONVERSATION_ID,
      vec![row.session_id.clone()],
    )
    .await
    .unwrap());
    {
      let mut state = lock(&host.state);
      state.handback_error = error.map(str::to_owned);
      state.patch = error.map(|_| vec![None, Some(1), None]);
      state
        .answers
        .insert(row.session_id.clone(), "changed my file".to_owned());
    }
    setup.faux.append_responses(vec![answer("noted")]);
    host.settle(
      &row.session_id,
      RlmChildRunState::Answered {
        answer_preview: Some("changed…".to_owned()),
      },
      None,
    );
    opened
      .harness
      .wait_for_task(TaskId::<Value>::from_number(row.task_id), cx())
      .await
      .unwrap();
    opened.root.wait_for_idle(cx()).await.unwrap();
    let state = handle(&opened, "rlm.answer", json!({ "target": row.rlm_child_id }))
      .await
      .unwrap();
    assert_eq!(state["status"], "error");
    assert_eq!(state["failure"], json!({ "cause": "handback" }));
    assert_eq!(state["answer"], "changed my file");
    assert!(state["scopedHandback"].is_null());
    if let Some(reason) = error {
      assert_eq!(state["error"], reason);
      assert_eq!(state["patch"], json!([null, 1, null]));
    } else {
      assert_eq!(state["error"], "the isolated writer's workspace is missing");
    }
  }
  let reports = user_texts(&opened.root, "[child-failed: handback").await;
  assert_eq!(reports.len(), 2);
  for (row, cause) in [(&left, reason), (&right, "workspace is missing")] {
    let header = format!("[child-failed: handback child:{}]", row.session_name);
    assert!(
      reports
        .iter()
        .any(|report| report.starts_with(&header) && report.contains(cause)),
      "{reports:?}"
    );
  }
  let collected = handle(
    &opened,
    "rlm.collect",
    json!({ "targets": [left.rlm_child_id] }),
  )
  .await
  .unwrap();
  assert_eq!(collected["results"][0]["status"], "error");
  assert_eq!(collected["results"][0]["error"], reason);
  assert_eq!(collected["results"][0]["answer_preview"], "changed…");
  let local = super::super::tree::read_local(&opened.harness, ROOT_CONVERSATION_ID, cx())
    .await
    .unwrap()
    .unwrap();
  let node = local.crown().tree.at(&[Dir::Left]).unwrap().info();
  assert_eq!(node.status, Status::Failed);
  assert_eq!(node.patch, vec![None, Some(1), None]);
  assert_eq!(
    local.crown().tree.at(&[Dir::Right]).unwrap().info().status,
    Status::Failed
  );
  assert_eq!(host.prompt_keys().len(), 2);
  assert_eq!(lock(&host.state).checks, []);
  assert_eq!(lock(&host.state).closes, []);
  opened.harness.close(cx()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_writers_hand_back_shows_before_its_checks_end() {
  let setup = setup();
  let host = FakeHost::new();
  let handback = RlmChildHandback {
    handback: ScopedHandback {
      taken: vec!["a/x.txt".to_owned()],
      outside: Vec::new(),
      conflicts: Vec::new(),
      kept: None,
      patch: vec![None, Some(1), None],
    },
    child_check: CheckRun::Ran {
      command: "./check.sh".to_owned(),
      outcome: crate::orchestration::child_workspace::CheckOutcome::Passed,
      output: String::new(),
      duration_ms: 1_800_000,
      workspace: crate::orchestration::child_workspace::WorkspaceDrift::Held,
    },
    parent_check: CheckRun::Ran {
      command: "./check.sh".to_owned(),
      outcome: crate::orchestration::child_workspace::CheckOutcome::Failed { code: Some(1) },
      output: "FMT FAILED\n".to_owned(),
      duration_ms: 900,
      workspace: crate::orchestration::child_workspace::WorkspaceDrift::Held,
    },
  };
  lock(&host.state).handback = Some(handback.clone());
  host.checks_open.send_replace(false);
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  let [left, _right] = split_children(&opened, &setup, &["a"], &["b"]).await;
  eventually(|| async { host.prompt_keys().len() == 2 }).await;

  setup.faux.append_responses(vec![answer("noted")]);
  host.settle(
    &left.session_id,
    RlmChildRunState::Answered {
      answer_preview: Some("done".to_owned()),
    },
    None,
  );
  eventually(|| async {
    row_of(&opened.harness, left.task_id)
      .await
      .is_some_and(|row| row.handback.is_some())
  })
  .await;
  let integrated = HandbackOutcome::Done {
    handback: Box::new(RlmChildHandback {
      child_check: CheckRun::Pending,
      parent_check: CheckRun::Pending,
      ..handback.clone()
    }),
  };
  let collected = handle(
    &opened,
    "rlm.collect",
    json!({ "targets": [left.rlm_child_id] }),
  )
  .await
  .unwrap();
  assert_eq!(
    (
      row_of(&opened.harness, left.task_id)
        .await
        .and_then(|row| row.handback),
      collected["results"][0]["handback"].clone(),
      lock(&host.state).checks.len(),
    ),
    (Some(integrated.clone()), Value::from(integrated.text()), 0)
  );

  host.checks_open.send_replace(true);
  opened
    .harness
    .wait_for_task(TaskId::<Value>::from_number(left.task_id), cx())
    .await
    .unwrap();
  opened.root.wait_for_idle(cx()).await.unwrap();
  assert_eq!(
    row_of(&opened.harness, left.task_id)
      .await
      .and_then(|row| row.handback),
    Some(HandbackOutcome::Done {
      handback: Box::new(handback),
    })
  );
  opened.harness.close(cx()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_abort_during_the_checks_keeps_the_integration() {
  let setup = setup();
  let host = FakeHost::new();
  let handback = RlmChildHandback {
    handback: ScopedHandback {
      taken: vec!["a/x.txt".to_owned()],
      outside: Vec::new(),
      conflicts: Vec::new(),
      kept: None,
      patch: vec![None, Some(1), None],
    },
    child_check: CheckRun::None,
    parent_check: CheckRun::None,
  };
  lock(&host.state).handback = Some(handback.clone());
  host.checks_open.send_replace(false);
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
  let [left, _right] = split_children(&opened, &setup, &["a"], &["b"]).await;
  eventually(|| async { host.prompt_keys().len() == 2 }).await;
  host.settle(
    &left.session_id,
    RlmChildRunState::Answered {
      answer_preview: Some("done".to_owned()),
    },
    None,
  );
  eventually(|| async {
    row_of(&opened.harness, left.task_id)
      .await
      .is_some_and(|row| row.handback.is_some())
  })
  .await;

  crate::orchestration::children::cancel_tree(&opened.harness, ROOT_CONVERSATION_ID, cx())
    .await
    .unwrap();
  opened
    .harness
    .wait_for_task(TaskId::<Value>::from_number(left.task_id), cx())
    .await
    .unwrap();
  let row = row_of(&opened.harness, left.task_id).await.unwrap();
  let node =
    crate::orchestration::children::tree::read_local(&opened.harness, ROOT_CONVERSATION_ID, cx())
      .await
      .unwrap()
      .and_then(|local| {
        local
          .crown()
          .tree
          .at(&[eukhe_bend::rules::agent_tree::Dir::Left])
          .map(|node| (node.info().status, node.info().patch.clone()))
      });
  let not_run = || CheckRun::NotRun {
    error: "an abort stopped the checks after the integration".to_owned(),
  };
  assert_eq!(
    (
      row.status(),
      row.handback,
      row.patch,
      node,
      lock(&host.state).closes.clone(),
    ),
    (
      ChildStatus::Done,
      Some(HandbackOutcome::Done {
        handback: Box::new(RlmChildHandback {
          child_check: not_run(),
          parent_check: not_run(),
          ..handback
        }),
      }),
      None,
      Some((
        eukhe_bend::rules::agent_tree::Status::Finished,
        vec![None, Some(1), None]
      )),
      vec![RlmChildHandbackRequest {
        session_id: left.session_id.clone(),
        rlm_child_id: left.rlm_child_id.clone(),
        units: vec![String::new(), "a".to_owned(), "b".to_owned()],
        scope: vec![false, true, false],
      }],
    )
  );
  opened.root.wait_for_idle(cx()).await.unwrap();
  opened.harness.close(cx()).await.unwrap();
}
#[test]
fn a_run_outcome_without_progress_decodes() {
  let outcome: crate::orchestration::children::host::RlmChildOutcome =
    serde_json::from_value(json!({ "state": "running" })).unwrap();
  assert_eq!(
    outcome,
    crate::orchestration::children::host::RlmChildOutcome::Running {
      progress: None,
      paused: false,
    }
  );
}

#[derive(Default)]
struct PassingChecks {
  commands: Mutex<Vec<String>>,
}

impl crate::orchestration::autonomous::config::GateCommandRunner for PassingChecks {
  fn run_gate(
    &self,
    command: &str,
    _timeout_ms: u64,
  ) -> std::pin::Pin<
    Box<
      dyn Future<
          Output = anyhow::Result<crate::orchestration::autonomous::config::ChildProcessResult>,
        > + Send
        + '_,
    >,
  > {
    lock(&self.commands).push(command.to_owned());
    Box::pin(async {
      Ok(
        crate::orchestration::autonomous::config::ChildProcessResult {
          status: Some(0),
          stdout: "2 passed".to_owned(),
          ..crate::orchestration::autonomous::config::ChildProcessResult::default()
        },
      )
    })
  }
}

struct NoJudge;

impl crate::acceptance::Judge for NoJudge {
  fn judge(
    &self,
    _request: crate::acceptance::JudgeRequest,
    _cx: &Context,
  ) -> BoxFuture<'_, crate::acceptance::JudgeReply> {
    async { crate::acceptance::JudgeReply::Unavailable("no judge".to_owned()) }.boxed()
  }
}

struct StrongBreaker;

impl crate::acceptance::Breaker for StrongBreaker {
  fn measure<'a>(
    &'a self,
    _probe: crate::acceptance::Probe,
    _cx: &'a Context,
  ) -> BoxFuture<'a, eukhe_durable::session::SessionResult<crate::acceptance::Measurement>> {
    async {
      Ok(crate::acceptance::Measurement {
        caught: 4,
        ran: 4,
        planned: 4,
        survivors: Vec::new(),
        note: None,
      })
    }
    .boxed()
  }
}

struct UnrunAttacker;

impl crate::acceptance::Attacker for UnrunAttacker {
  fn attack<'a>(
    &'a self,
    probe: crate::acceptance::AttackProbe,
    _cx: &'a Context,
  ) -> BoxFuture<'a, eukhe_durable::session::SessionResult<eukhe_types::acceptance::AttackMark>> {
    async move {
      Ok(eukhe_types::acceptance::AttackMark {
        outcome: eukhe_types::acceptance::AttackOutcome::Unrun,
        at: probe.at,
        path: String::new(),
        witness: String::new(),
        required: String::new(),
        got: String::new(),
        note: "no attacker".to_owned(),
        attacked_at: 0,
      })
    }
    .boxed()
  }
}

fn child_tools(requests: HostRequestRegistry, replies: Arc<Mutex<Vec<String>>>) -> Arc<Extension> {
  let parameters = || -> TSchema { Type::object(Vec::<(String, TSchema)>::new()) };
  let drop_checks = define_tool(ToolRegistration::new(
    "drop_checks",
    "Drop the acceptance checks",
    parameters(),
    move |_args, api, _cx| {
      let handler = requests
        .get("acceptance.set")
        .expect("acceptance.set is registered");
      let replies = Arc::clone(&replies);
      async move {
        let reply = handler(HostCall {
          data: json!({ "type": "acceptance.set", "checks": [] }),
          cell_source_code: None,
          call: Some(api),
          signal: None,
        })
        .await;
        let text = match reply {
          Ok(value) => value.to_string(),
          Err(error) => format!("error: {error:#}"),
        };
        lock(&replies).push(text.clone());
        Ok(ToolExecutionResult {
          output: Some(vec![UserContentBlock::Text(TextContent::new(text))]),
          ..ToolExecutionResult::default()
        })
      }
    },
  ));
  let work = define_tool(ToolRegistration::new(
    "work",
    "Fix the test",
    parameters(),
    |_args, _api, _cx| async {
      Ok(ToolExecutionResult {
        output: Some(vec![UserContentBlock::Text(TextContent::new("fixed"))]),
        ..ToolExecutionResult::default()
      })
    },
  ));
  define_extension(Extension {
    tools: vec![drop_checks, work],
    ..Extension::named("test.child_tools")
  })
}

fn call_tool(name: &str) -> FauxResponseStep {
  FauxResponseStep::Message(Box::new(faux_assistant_message(
    faux_tool_call(name, JsonObject::new(), None),
    FauxAssistantMessageOptions {
      stop_reason: Some(StopReason::ToolUse),
      ..FauxAssistantMessageOptions::default()
    },
  )))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_parent_sets_its_childs_checks_and_reads_its_verdict() {
  use eukhe_types::acceptance::{AcceptanceLabel, AcceptanceSeed, CheckSpec};

  let setup = setup();
  let host = FakeHost::new();
  let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;

  let refused = spawn_turn(
    &opened,
    &setup,
    PROMPT,
    json!({
        "name": "broken",
        "accept": [{ "kind": "command", "cmd": "pytest -q" }],
    }),
  )
  .await;
  assert!(
    refused.starts_with("error: rlm.spawn accept[0] has the unknown key \"cmd\""),
    "{refused}"
  );
  let refused = spawn_turn(
    &opened,
    &setup,
    PROMPT,
    json!({ "name": "broken", "accept_returns": 2 }),
  )
  .await;
  assert!(
    refused.starts_with("error: rlm.spawn accept_returns needs accept"),
    "{refused}"
  );
  assert_eq!(host.spawn_keys().len(), 0);

  let spawned = spawn_turn(
    &opened,
    &setup,
    PROMPT,
    json!({
        "name": "fixer",
        "accept": [{ "kind": "command", "command": "pytest -q", "timeout_ms": 60000 }],
        "accept_intent": false, "accept_returns": 1,
    }),
  )
  .await;
  assert!(!spawned.starts_with("error:"), "{spawned}");
  let check = CheckSpec::Command {
    command: "pytest -q".to_owned(),
    expect: 0,
    timeout_ms: Some(60_000),
    protect: Vec::new(),
    strength: None,
  };
  let seed = AcceptanceSeed {
    checks: vec![check.clone()],
    max_returns: Some(1),
    intent: false,
  };
  let spawn = lock(&host.state).spawns[0].clone();
  assert_eq!(spawn.acceptance.as_ref(), Some(&seed));
  let row = read_children(&opened.harness, ROOT_CONVERSATION_ID, cx())
    .await
    .unwrap()
    .children
    .values()
    .last()
    .cloned()
    .expect("the spawn admitted a child");
  assert_eq!(
    crate::orchestration::children::children_verdicts(&opened.harness, ROOT_CONVERSATION_ID, cx())
      .await
      .unwrap(),
    ["child fixer: unverified (0/1 checks confirmed on its final state); it has not ended yet"]
  );

  let config: AcceptanceSeed =
    serde_json::from_value(serde_json::to_value(&spawn.acceptance).unwrap()).unwrap();
  let child_faux = faux_provider(RegisterFauxProviderOptions::default());
  let child_models = create_models(CreateModelsOptions::default());
  child_models.set_provider(child_faux.provider.clone());
  let child_cell = HarnessCell::default();
  let child_requests = HostRequestRegistry::default();
  let checks = Arc::new(PassingChecks::default());
  let replies = Arc::new(Mutex::new(Vec::new()));
  let dir = tempfile::tempdir().unwrap();
  let registry = create_registry();
  registry
    .install(crate::acceptance::acceptance_extension(
      child_cell.clone(),
      crate::acceptance::Services {
        runner: Arc::clone(&checks)
          as Arc<dyn crate::orchestration::autonomous::config::GateCommandRunner>,
        judge: Arc::new(NoJudge),
        breaker: Arc::new(StrongBreaker),
        attacker: Arc::new(UnrunAttacker),
      },
      dir.path().to_path_buf(),
      &child_requests,
      None,
    ))
    .unwrap();
  registry
    .install(child_tools(child_requests.clone(), Arc::clone(&replies)))
    .unwrap();
  let child = Harness::open(
    Arc::new(MemoryStorage::new()),
    HarnessOptions::new(child_models, Arc::new(registry)),
    cx(),
  )
  .await
  .unwrap();
  let child_root = child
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
      cx(),
    )
    .await
    .unwrap();
  child_cell.set(child.clone(), child_root.clone());
  assert!(
    crate::acceptance::seed_acceptance(&child, child_root.id(), &config, dir.path(), cx())
      .await
      .unwrap()
  );
  let set = crate::acceptance::acceptance_state(&child, child_root.id(), cx())
    .await
    .unwrap();
  assert_eq!(
    (
      set
        .checks
        .iter()
        .map(|item| item.spec.clone())
        .collect::<Vec<_>>(),
      set.max_returns,
      set.revision
    ),
    (vec![check.clone()], 1, 1)
  );

  child_faux.set_responses(vec![
    call_tool("drop_checks"),
    call_tool("work"),
    answer("fixed"),
  ]);
  let submission = child_root
    .submit(
      InputSubmissionDraft {
        request_id: None,
        content: UserContent::Text("[task from parent]\n\nFix the flaky test".to_owned()),
        when_busy: None,
        origin: eukhe_types::input_origin::InputOrigin::User,
        entry: None,
      },
      cx(),
    )
    .await
    .unwrap();
  submission.wait(cx()).await.unwrap();
  child.wait_for_idle(cx()).await.unwrap();
  let refusals = lock(&replies).clone();
  assert_eq!(refusals.len(), 1);
  assert!(
    refusals[0].contains("only the task's owner sets its acceptance checks"),
    "{refusals:?}"
  );
  let judged = crate::acceptance::acceptance_state(&child, child_root.id(), cx())
    .await
    .unwrap();
  assert_eq!(
    (judged.revision, judged.checks.len(), judged.label),
    (1, 1, AcceptanceLabel::ChecksPassedUnconfined)
  );
  assert_eq!(lock(&checks.commands).clone(), ["pytest -q"]);
  let verdict = RlmChildVerdict::of(&judged).expect("the child has checks");
  assert_eq!(
    verdict,
    RlmChildVerdict {
      label: AcceptanceLabel::ChecksPassedUnconfined,
      confirmed: 1,
      checks: 1,
      open: Vec::new(),
    }
  );
  child.close(cx()).await.unwrap();

  lock(&host.state)
    .verdicts
    .insert(row.session_id.clone(), verdict);
  setup.faux.append_responses(vec![answer("noted")]);
  host.settle(
    &row.session_id,
    RlmChildRunState::Answered {
      answer_preview: Some("fixed".to_owned()),
    },
    None,
  );
  let task_id = row.task_id;
  eventually(|| async {
    row_of(&opened.harness, task_id)
      .await
      .is_some_and(|row| row.settled())
  })
  .await;
  opened.root.wait_for_idle(cx()).await.unwrap();
  assert_eq!(
    crate::orchestration::children::children_verdicts(&opened.harness, ROOT_CONVERSATION_ID, cx())
      .await
      .unwrap(),
    ["child fixer: checks passed, unconfined (1/1 checks confirmed on its final state)"]
  );
  let reports = user_texts(&opened.root, "[child-exited: no-reply child:fixer]").await;
  assert_eq!(reports.len(), 1, "{reports:?}");
  assert!(
        reports[0].ends_with(
            "Last assistant text: fixed\n\nAcceptance, checked by the harness on the child's final state: checks passed, unconfined (1/1 checks confirmed on its final state)"
        ),
        "{reports:?}"
    );
  let collected = handle(&opened, "rlm.collect", json!({})).await.unwrap();
  assert_eq!(
    collected["results"][0]["acceptance"],
    json!("checks passed, unconfined (1/1 checks confirmed on its final state)")
  );
  opened.harness.close(cx()).await.unwrap();
}
