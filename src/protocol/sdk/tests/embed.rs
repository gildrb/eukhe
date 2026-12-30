use std::sync::Arc;
use std::time::Duration;

use eukhe_ai::providers::faux::FauxResponseStep;
use eukhe_ai::providers::faux_script::{
  create_faux_script_models, parse_faux_script, FauxScriptProvider,
};
use eukhe_sdk::budget::{
  BudgetAmounts, BudgetLimits, BudgetReport, BudgetSources, LimitSource, LimitValue, RunKind,
};
use eukhe_sdk::context::BACKGROUND_CONTEXT;
use eukhe_sdk::{
  add_budget, audit_budget, available_models, budget_report, new_session_id, open_session, prompt,
  set_budget, turn_diff, undo_turn, watch, watch_budget, AcceptanceLabel, AgentEvent, BudgetAudit,
  BudgetScope, CheckSpec, DiffScope, ModelRequest, SessionConfig, SessionStorage,
};
use futures::FutureExt;

#[tokio::test]
async fn a_host_opens_a_session_prompts_it_and_reads_its_events() {
  let cx = &*BACKGROUND_CONTEXT;
  let dir = tempfile::TempDir::new().unwrap();
  let script =
    parse_faux_script(&serde_json::json!({ "responses": ["hello from faux"] }).to_string())
      .unwrap();
  let model_id = script.model.id.to_string();
  let (models, _provider) = create_faux_script_models(script);
  let listed: Vec<(String, String)> = available_models(&models)
    .await
    .unwrap()
    .into_iter()
    .map(|model| (model.provider.as_str().to_owned(), model.id.to_string()))
    .collect();
  assert_eq!(listed, [("faux".to_owned(), model_id.clone())]);

  let mut config = SessionConfig::new(
    dir.path().join("agent"),
    dir.path(),
    new_session_id(),
    SessionStorage::Memory,
  );
  config.models = Some(models);
  config.model = Some(ModelRequest {
    provider: Some("faux".to_owned()),
    pattern: model_id,
  });
  let session = open_session(config, cx).await.unwrap();
  let conversation = session.main();
  let mut events = watch(&session, &conversation, cx).await.unwrap();
  prompt(&session, &conversation, "hi", cx).await.unwrap();
  events.delivered().await;
  events.stop().await;

  let mut framing = Vec::new();
  let mut answers = Vec::new();
  while let Some(batch) = events.try_next() {
    for event in batch.iter() {
      if matches!(
        event,
        AgentEvent::RunStart { .. }
          | AgentEvent::TurnStart
          | AgentEvent::TurnEnd
          | AgentEvent::RunEnd { .. }
      ) {
        framing.push(event.kind());
      }
      if !matches!(event, AgentEvent::MessageEnd { .. }) {
        continue;
      }
      let event = serde_json::to_value(event).unwrap();
      if event["entry"]["kind"] == "pi.assistant" {
        answers.extend(
          event["entry"]["model"][0]["content"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|block| block["text"].as_str().map(str::to_owned)),
        );
      }
    }
  }
  session.close(cx).await.unwrap();
  assert_eq!(
    (framing, answers),
    (
      vec!["run_start", "turn_start", "turn_end", "run_end"],
      vec!["hello from faux".to_owned()]
    )
  );
}

#[tokio::test]
async fn a_host_sets_watches_adds_to_reads_and_audits_a_sessions_budget() {
  let cx = &*BACKGROUND_CONTEXT;
  let dir = tempfile::TempDir::new().unwrap();
  let script =
    parse_faux_script(&serde_json::json!({ "responses": ["unused"] }).to_string()).unwrap();
  let model_id = script.model.id.to_string();
  let (models, _provider) = create_faux_script_models(script);
  let session_id = new_session_id();
  let mut config = SessionConfig::new(
    dir.path().join("agent"),
    dir.path(),
    session_id.clone(),
    SessionStorage::Memory,
  );
  config.models = Some(models);
  config.model = Some(ModelRequest {
    provider: Some("faux".to_owned()),
    pattern: model_id,
  });
  let session = open_session(config, cx).await.unwrap();

  let amounts = |tokens| BudgetAmounts {
    tokens,
    ..BudgetAmounts::default()
  };
  let limits = |tokens| BudgetLimits {
    tokens: Some(tokens),
    ..BudgetLimits::default()
  };
  let mut changes = watch_budget(&session);
  let before = budget_report(&session).await.unwrap();
  let set = set_budget(&session, limits(100_000), BudgetScope::Standing, cx)
    .await
    .unwrap();
  tokio::time::timeout(Duration::from_secs(20), changes.changed())
    .await
    .expect("the set budget reaches the watch")
    .unwrap();
  let watched = changes.borrow_and_update().clone();
  let again = set_budget(&session, limits(9_000), BudgetScope::Standing, cx)
    .await
    .unwrap();
  let added = add_budget(&session, amounts(25_000)).await.unwrap();
  let read = budget_report(&session).await.unwrap();
  let audit = audit_budget(&session).await.unwrap();
  session.close(cx).await.unwrap();

  let report = |tokens| BudgetReport {
    session_id: session_id.clone(),
    agent_session_id: session_id.clone(),
    limits: limits(tokens),
    free: amounts(tokens),
    kind: Some(RunKind::Sdk),
    sources: BudgetSources {
      tokens: LimitSource::Set,
      ..BudgetSources::default()
    },
    ..BudgetReport::default()
  };
  assert_eq!(
    (before, set, watched, again, added, read, audit),
    (
      None,
      report(100_000),
      Some(report(100_000)),
      report(9_000),
      report(34_000),
      Some(report(34_000)),
      BudgetAudit {
        records: 3,
        settled: BudgetAmounts::default(),
        spent: BudgetAmounts::default(),
        exact: true,
        first_mismatch: None,
      },
    )
  );
}

#[tokio::test]
async fn a_run_budget_set_while_idle_caps_the_next_prompt_and_a_standing_one_every_prompt() {
  let cx = &*BACKGROUND_CONTEXT;
  let dir = tempfile::TempDir::new().unwrap();
  let script = parse_faux_script(
    &serde_json::json!({ "responses": ["ok"], "repeatLastResponse": true }).to_string(),
  )
  .unwrap();
  let model_id = script.model.id.to_string();
  let (models, _provider) = create_faux_script_models(script);
  let mut config = SessionConfig::new(
    dir.path().join("agent"),
    dir.path(),
    new_session_id(),
    SessionStorage::Memory,
  );
  config.models = Some(models);
  config.model = Some(ModelRequest {
    provider: Some("faux".to_owned()),
    pattern: model_id,
  });
  let session = open_session(config, cx).await.unwrap();
  let conversation = session.main();
  let calls = |calls| BudgetLimits {
    tool_calls: Some(calls),
    ..BudgetLimits::default()
  };
  let mut ran = Vec::new();
  let next = set_budget(&session, calls(40), BudgetScope::Run, cx)
    .await
    .unwrap();
  for text in ["one", "two"] {
    prompt(&session, &conversation, text, cx).await.unwrap();
    ran.push(budget_report(&session).await.unwrap().expect("a budget"));
  }
  set_budget(&session, calls(30), BudgetScope::Standing, cx)
    .await
    .unwrap();
  for text in ["three", "four"] {
    prompt(&session, &conversation, text, cx).await.unwrap();
    ran.push(budget_report(&session).await.unwrap().expect("a budget"));
  }
  session.close(cx).await.unwrap();
  assert_eq!(
    (
      next.limits,
      next.next.map(|next| next.limits.tool_calls),
      ran
        .iter()
        .map(|report| (
          report.limits.tool_calls,
          report.sources.tool_calls.clone(),
          report.next.is_some()
        ))
        .collect::<Vec<_>>(),
    ),
    (
      BudgetLimits::default(),
      Some(Some(LimitValue::At(40))),
      vec![
        (Some(40), LimitSource::Set, false),
        (None, LimitSource::UntilFinished, false),
        (Some(30), LimitSource::Set, false),
        (Some(30), LimitSource::Set, false),
      ],
    )
  );
}

fn admission_fixture(
  dir: &tempfile::TempDir,
  storage: SessionStorage,
) -> anyhow::Result<(SessionConfig, FauxScriptProvider)> {
  let script = parse_faux_script(r#"{"responses":["first","second"]}"#)?;
  let mut config = SessionConfig::new(
    dir.path().join("agent"),
    dir.path(),
    new_session_id(),
    storage,
  );
  config.model = Some(ModelRequest {
    provider: Some("faux".to_owned()),
    pattern: script.model.id.to_string(),
  });
  let (models, provider) = create_faux_script_models(script);
  config.models = Some(models);
  Ok((config, provider))
}

#[tokio::test]
async fn identical_ids_do_not_transfer_authority_between_sessions() -> anyhow::Result<()> {
  let cx = &*BACKGROUND_CONTEXT;
  let dir = tempfile::TempDir::new()?;
  let (config, _) = admission_fixture(&dir, SessionStorage::Memory)?;
  let first = open_session(config.clone(), cx).await?;
  let second = open_session(config, cx).await?;
  let local = first.main();
  let foreign = second.root();
  assert_eq!(first.id(), second.id());
  assert_eq!(first.conversation_id(&local)?, foreign.id());
  assert!(first.conversation_id(&foreign).is_err());
  let before = second.acceptance_state(&foreign, cx).await?;
  let assigned = first
    .set_acceptance(&local, vec![eukhe_sdk::CheckSpec::intent()], Some(2), cx)
    .await?;
  assert_ne!(assigned, before);
  assert!(first
    .set_acceptance(&foreign, Vec::new(), None, cx)
    .await
    .is_err());
  assert_eq!(first.acceptance_state(&local, cx).await?, assigned);
  assert_eq!(second.acceptance_state(&foreign, cx).await?, before);
  first.close(cx).await?;
  second.close(cx).await?;
  Ok(())
}

#[tokio::test]
async fn acceptance_report_is_session_local_and_keeps_the_bend_exit() -> anyhow::Result<()> {
  let cx = &*BACKGROUND_CONTEXT;
  let dir = tempfile::TempDir::new()?;
  let (config, _) = admission_fixture(&dir, SessionStorage::Memory)?;
  let first = open_session(config.clone(), cx).await?;
  let second = open_session(config, cx).await?;
  let local = first.main();
  let foreign = second.root();
  assert_eq!(local.id(), foreign.id());
  let state = first
    .set_acceptance(&local, vec![CheckSpec::intent()], Some(2), cx)
    .await?;
  let refused = first.acceptance_report(&foreign, 0, cx).await;
  assert!(matches!(refused, Err(error) if error.to_string().contains("another session")));
  let read = first.acceptance_state(&local, cx).await?;
  let zero = first.acceptance_report(&local, 0, cx).await?;
  let nonzero = first.acceptance_report(&local, 7, cx).await?;
  assert_eq!(
    (
      state.label,
      read.state,
      read.label,
      zero.acceptance.state,
      zero.acceptance.label,
      zero.exit_code,
      nonzero.acceptance.state,
      nonzero.acceptance.label,
      nonzero.exit_code,
    ),
    (
      AcceptanceLabel::Unverified,
      state.state,
      state.label,
      state.state,
      state.label,
      1,
      state.state,
      state.label,
      7,
    )
  );
  first.close(cx).await?;
  second.close(cx).await?;
  Ok(())
}

#[tokio::test]
async fn a_foreign_conversation_cannot_spend_either_sessions_budget() -> anyhow::Result<()> {
  let cx = &*BACKGROUND_CONTEXT;
  let dir = tempfile::TempDir::new()?;
  let (one, first_provider) = admission_fixture(&dir, SessionStorage::Memory)?;
  let (two, second_provider) = admission_fixture(&dir, SessionStorage::Memory)?;
  let first = open_session(one, cx).await?;
  let second = open_session(two, cx).await?;
  let limits = BudgetLimits {
    tool_calls: Some(7),
    ..BudgetLimits::default()
  };
  let queued = set_budget(&first, limits, BudgetScope::Run, cx).await?;
  let before = audit_budget(&first).await?;
  let stream = watch(&first, &second.main(), cx).await;
  assert!(matches!(stream, Err(error) if error.to_string().contains("another session")));
  let foreign = second.main();
  let effects = eukhe_sdk::unknown_effects(&first, &foreign, cx).await;
  assert!(matches!(effects, Err(error) if error.to_string().contains("another session")));
  let resolution =
    eukhe_sdk::resolve_unknown_effect(&first, &foreign, "e1", eukhe_sdk::EffectResolution::Ran, cx)
      .await;
  assert!(matches!(resolution, Err(error) if error.to_string().contains("another session")));
  let updates = eukhe_sdk::watch_unknown_effects(&first, &foreign, cx);
  assert!(matches!(updates, Err(error) if error.to_string().contains("another session")));
  let state = first.acceptance_state(&foreign, cx).await;
  assert!(matches!(state, Err(error) if error.to_string().contains("another session")));
  let checks = first.set_acceptance(&foreign, Vec::new(), None, cx).await;
  assert!(matches!(checks, Err(error) if error.to_string().contains("another session")));
  let changes = first.watch_acceptance_updates(&foreign, cx);
  assert!(matches!(changes, Err(error) if error.to_string().contains("another session")));
  let switched = first.set_main(&second.main(), cx).await;
  assert!(matches!(switched, Err(error) if error.to_string().contains("another session")));
  let refused = prompt(&first, &second.main(), "/b calls=9 wrong target", cx).await;
  assert!(matches!(refused, Err(error) if error.to_string().contains("another session")));
  assert_eq!(budget_report(&first).await?, Some(queued));
  assert_eq!(audit_budget(&first).await?, before);
  assert_eq!(first_provider.call_count(), 0);
  assert_eq!(second_provider.call_count(), 0);
  prompt(&first, &first.main(), "continue", cx).await?;
  assert_eq!(
    budget_report(&first)
      .await?
      .and_then(|r| r.limits.tool_calls),
    Some(7)
  );
  first.close(cx).await?;
  second.close(cx).await?;
  Ok(())
}

#[tokio::test]
async fn refused_prefix_preserves_the_next_run_and_never_calls_the_provider() -> anyhow::Result<()>
{
  let cx = &*BACKGROUND_CONTEXT;
  let dir = tempfile::TempDir::new()?;
  let (config, provider) = admission_fixture(&dir, SessionStorage::Memory)?;
  let session = open_session(config, cx).await?;
  let limits = BudgetLimits {
    tool_calls: Some(7),
    ..BudgetLimits::default()
  };
  let queued = set_budget(&session, limits, BudgetScope::Run, cx).await?;
  let before = audit_budget(&session).await?;
  let main = session.main();
  let refusal = prompt(&session, &main, "/b cost=abc do not send", cx).await;
  assert!(matches!(refusal, Err(error) if error.to_string().contains("expected dollars")));
  assert_eq!(provider.call_count(), 0);
  assert_eq!(budget_report(&session).await?, Some(queued));
  assert_eq!(audit_budget(&session).await?, before);
  prompt(&session, &main, "continue", cx).await?;
  let used = budget_report(&session).await?;
  session.close(cx).await?;
  assert_eq!(provider.call_count(), 1);
  assert_eq!(used.and_then(|report| report.limits.tool_calls), Some(7));
  Ok(())
}

#[tokio::test]
async fn reopening_does_not_repeat_a_settled_prompt_or_reuse_its_prefix() -> anyhow::Result<()> {
  let cx = &*BACKGROUND_CONTEXT;
  let dir = tempfile::TempDir::new()?;
  let storage = SessionStorage::Jsonl {
    dir: dir.path().join("session"),
    fsync: false,
  };
  let (config, provider) = admission_fixture(&dir, storage)?;
  let session = open_session(config.clone(), cx).await?;
  prompt(&session, &session.main(), "/b calls=9 first task", cx).await?;
  let first = budget_report(&session).await?;
  assert_eq!(first.and_then(|report| report.limits.tool_calls), Some(9));
  let audit = audit_budget(&session).await?;
  session.close(cx).await?;
  drop(session);

  let reopened = open_session(config, cx).await?;
  reopened.main().wait_for_idle(cx).await?;
  assert_eq!(provider.call_count(), 1);
  assert_eq!(audit_budget(&reopened).await?, audit);
  prompt(&reopened, &reopened.main(), "second task", cx).await?;
  let second = budget_report(&reopened).await?;
  reopened.close(cx).await?;
  assert_eq!(provider.call_count(), 2);
  assert_eq!(second.map(|report| report.limits.tool_calls), Some(None));
  Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn undo_turn_is_refused_while_a_run_is_going() {
  let cx = &*BACKGROUND_CONTEXT;
  let dir = tempfile::TempDir::new().unwrap();
  let workspace = dir.path().join("ws");
  std::fs::create_dir_all(&workspace).unwrap();
  std::fs::write(workspace.join("a.txt"), "one\n").unwrap();
  let script =
    parse_faux_script(&serde_json::json!({ "responses": ["unused"] }).to_string()).unwrap();
  let model_id = script.model.id.to_string();
  let (models, provider) = create_faux_script_models(script);
  let (reached, mut reached_rx) = tokio::sync::watch::channel(false);
  provider.set_responses(vec![FauxResponseStep::Factory(Arc::new(
    move |_, options, _, _| {
      reached.send_replace(true);
      let signal = options.and_then(|options| options.stream.request.signal.clone());
      async move {
        match signal {
          Some(signal) => Err(signal.cancelled().await),
          None => futures::future::pending().await,
        }
      }
      .boxed()
    },
  ))]);
  let session_id = new_session_id();
  let mut config = SessionConfig::new(
    dir.path().join("agent"),
    &workspace,
    session_id.clone(),
    SessionStorage::Jsonl {
      dir: dir.path().join("sessions").join(&session_id),
      fsync: false,
    },
  );
  config.models = Some(models);
  config.model = Some(ModelRequest {
    provider: Some("faux".to_owned()),
    pattern: model_id,
  });
  let session = Arc::new(open_session(config, cx).await.unwrap());
  let idle = undo_turn(&session, cx)
    .await
    .map_err(|error| error.to_string());
  let run = tokio::spawn({
    let session = Arc::clone(&session);
    async move {
      let main = session.main();
      prompt(&session, &main, "edit", &BACKGROUND_CONTEXT).await
    }
  });
  tokio::time::timeout(
    Duration::from_secs(20),
    reached_rx.wait_for(|reached| *reached),
  )
  .await
  .expect("the run starts")
  .unwrap();
  let refused = undo_turn(&session, cx)
    .await
    .map_err(|error| error.to_string());
  let diff = turn_diff(&session, DiffScope::Turn)
    .await
    .map(|reply| reply.paths)
    .map_err(|error| error.to_string());
  let after = std::fs::read_to_string(workspace.join("a.txt")).unwrap();
  session.close(cx).await.unwrap();
  drop(run.await);
  assert_eq!(
    (idle.map(drop), refused.map(drop), diff, after),
    (
      Err("Nothing to undo".to_owned()),
      Err("A run is going: /undo is refused until it ends".to_owned()),
      Ok(Vec::new()),
      "one\n".to_owned(),
    )
  );
}
