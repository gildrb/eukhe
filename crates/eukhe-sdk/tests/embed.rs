//! A host embeds the engine through the facade alone: it lists the models,
//! opens a session on the scripted faux provider, prompts it and reads the
//! answer from the conversation's event stream; it sets, watches, adds to,
//! reads and audits a session's budget; its `undo_turn` is refused while a
//! run is going.

use std::sync::Arc;
use std::time::Duration;

use eukhe_ai::providers::faux::FauxResponseStep;
use eukhe_ai::providers::faux_script::{create_faux_script_models, parse_faux_script};
use eukhe_sdk::budget::{
    BudgetAmounts, BudgetLimits, BudgetReport, BudgetSources, LimitSource, LimitValue, RunKind,
};
use eukhe_sdk::context::BACKGROUND_CONTEXT;
use eukhe_sdk::{
    add_budget, audit_budget, available_models, budget_report, new_session_id, open_session,
    prompt, set_budget, turn_diff, undo_turn, watch, watch_budget, AgentEvent, BudgetAudit,
    BudgetScope, DiffScope, ModelRequest, SessionConfig, SessionStorage,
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

/// A standing budget set through the facade is the session's: it reads
/// back with its limits free as the principal's for an SDK run, its change
/// reaches the watch, a second set replaces it, added budget raises it, and
/// its ledger replays exactly (B1, B6, B8, B9, B15, B19).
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

/// One meaning per scope (B15): [`BudgetScope::Run`] while the session is
/// idle limits the next prompt's run only, as `/budget set` does, and shows
/// as the next run's until then; [`BudgetScope::Standing`] limits every
/// prompt's run from then on, as a create's budget does.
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
            ran.iter()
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

/// The SDK's `undo_turn` is refused while a run is going, with the refusal
/// of every surface, and changes nothing; `turn_diff` still answers. Idle
/// before any turn it is not that refusal: nothing is left to undo.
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
    // A model request that only a cancel ends: the run stays going.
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
