use std::future::Future;

use super::*;

#[test]
fn a_public_turn_id_does_not_share_or_disclose_the_worker_cancellation_token() {
  let public = new_acp_admission();
  let first = worker_admission(uuid::Uuid::from_u128(1), &public);
  let second = worker_admission(uuid::Uuid::from_u128(2), &public);
  assert_ne!(first, second);
  assert_eq!(acp_admission(&first), Some(public.as_str()));
  assert_eq!(acp_admission(&second), Some(public.as_str()));
  assert_eq!(
    acp_admission(&worker_admission(uuid::Uuid::from_u128(3), "private")),
    None
  );
}

#[test]
fn late_cancellation_cannot_cancel_a_reused_public_id() {
  let previous = uuid::Uuid::from_u128(1);
  let current = uuid::Uuid::from_u128(2);
  let mut state = PromptAdmission::Routed {
    worker_id: "worker".to_owned(),
    token: current,
  };
  state.record_cancel(previous, Some("cancelled"));
  assert!(matches!(state.cancel(), PromptAdmission::Routed { token, .. } if token == current));
  state.record_cancel(current, Some("owned"));
  assert!(matches!(state.cancel(), PromptAdmission::Owned));
}

#[test]
fn rekey_moves_a_live_admission_under_the_new_session_id() {
  let table = PromptAdmissionTable::default();
  table
    .register("stale-id", "adm-1")
    .expect("register admission");
  let old_key = prompt_admission_key("stale-id", "adm-1");
  let new_key = prompt_admission_key("current-id", "adm-1");
  assert!(table.rekey(&old_key, &new_key));
  assert!(table.with(&old_key, |_| ()).is_none());
  assert!(table.with(&new_key, |_| ()).is_some());
  // A settled (already-removed) admission stays absent.
  table.remove(&new_key);
  assert!(!table.rekey(&new_key, &old_key));
  assert!(table.with(&old_key, |_| ()).is_none());
}

#[test]
fn rekey_never_overwrites_an_occupied_destination() {
  let table = PromptAdmissionTable::default();
  table.register("stale-id", "adm-1").expect("register");
  table.register("current-id", "adm-1").expect("register");
  let from = prompt_admission_key("stale-id", "adm-1");
  let to = prompt_admission_key("current-id", "adm-1");
  assert!(!table.rekey(&from, &to));
  assert!(table.with(&from, |_| ()).is_some());
  assert!(table.with(&to, |_| ()).is_some());
}

#[test]
fn sole_admission_id_match_resolves_but_ambiguity_stays_unknown() {
  let table = PromptAdmissionTable::default();
  table.register("sess-a", "adm-1").expect("register");
  assert_eq!(
    table.cancel_sole("adm-1").map(|(key, _)| key),
    Some(prompt_admission_key("sess-a", "adm-1"))
  );
  // The same admission id under a second session is ambiguous: no
  // last-resort match.
  table.register("sess-b", "adm-1").expect("register");
  assert!(table.cancel_sole("adm-1").is_none());
  assert!(table.cancel_sole("").is_none());
}

#[test]
fn a_nul_in_either_key_half_is_refused_at_registration() {
  let table = PromptAdmissionTable::default();
  assert_eq!(
    table
      .register("sess-a", "prefix\0target")
      .map_err(|error| error.to_string()),
    Err("admissionId must not contain NUL".to_string())
  );
  assert_eq!(
    table
      .register("s\0t", "u")
      .map_err(|error| error.to_string()),
    Err("activeSessionId must not contain NUL".to_string())
  );
  // Both refusals left nothing registered, so neither forged key
  // exists under any half-split.
  assert!(table.cancel_sole("target").is_none());
  assert!(table.cancel_sole("t\0u").is_none());
}

async fn admitted_ticket() -> PromptTicket {
  use crate::durable_test_support::{created_worker, cx};
  use eukhe_core::session::submission::hosted::Placement;
  use eukhe_core::session::submission::{HostedPrompt, PromptReply};
  use eukhe_durable::harness::types::InputSubmissionDraft;

  let (_dir, worker) = created_worker("ticket", json!(["ready"])).await;
  let hosted = worker.ready_session().expect("ready");
  let session = hosted.session().expect("session");
  let store = WorkerInputs::new(&hosted, &worker.core, &worker.events).expect("input store");
  let (sender, ticket) = tokio::sync::oneshot::channel();
  session
    .submit_hosted(
      HostedPrompt {
        input: InputSubmissionDraft::new("/b calls=9 first"),
        preceding: None,
        reply: PromptReply::Wait,
        title: Box::new(|title| assert_eq!(title, "first")),
      },
      store,
      move |accepted| {
        sender
          .send(accepted)
          .map_err(|_| "placement receiver closed")
          .expect("the owner receives its ticket");
        None::<()>
      },
      std::future::ready(()),
      hosted.events_delivered(),
    )
    .await
    .expect("the prompt is admitted")
    .expect("the prompt is answered");
  let Placement::Admitted(ticket) = ticket.await.expect("a placed prompt has a ticket") else {
    panic!("an unpaused prompt was parked");
  };
  assert!(matches!(
    ticket.clone().withdraw(cx()).await,
    Ok(Withdrawal::Settled)
  ));
  worker.close_hosted_session().await;
  ticket
}

/// A `cancelOwned` cancel answers what the admission became: one that
/// has not started (its prompt waits at the run gate) is withdrawn at
/// once and never starts; a starting one is waited for until it is
/// queued, held or gone; a running command answers itself and clears
/// when it ends. A plain cancel before the commit refuses the prompt.
#[tokio::test]
async fn a_cancel_owned_answers_what_the_admission_became() {
  let admissions = WorkerAdmissions::new();
  let at_gate = admissions
    .register("at-gate")
    .commit()
    .expect("a waiting admission commits");
  assert_eq!(
    admissions.cancel("at-gate", CancelScope::Owned).await,
    Cancellation::Cancelled
  );
  assert_eq!(at_gate.start().err(), Some(AdmissionCancelled));

  let starting = |admission_id: &str| {
    admissions
      .register(admission_id)
      .commit()
      .and_then(CommittedAdmission::start)
      .expect("a waiting admission starts")
  };
  let failed = starting("failed");
  let cancel = admissions.cancel("failed", CancelScope::Owned);
  tokio::pin!(cancel);
  assert!(futures::poll!(&mut cancel).is_pending());
  drop(failed);
  assert_eq!(cancel.await, Cancellation::Unknown);

  let submission = admitted_ticket().await;
  let queued = starting("queued");
  let cancel = admissions.cancel("queued", CancelScope::Owned);
  tokio::pin!(cancel);
  assert!(futures::poll!(&mut cancel).is_pending());
  let queued = queued.admitted(submission.clone());
  assert_eq!(
    cancel.await,
    Cancellation::Admitted(Arc::from("queued"), submission)
  );
  drop(queued);

  let held = starting("held");
  let cancel = admissions.cancel("held", CancelScope::Owned);
  tokio::pin!(cancel);
  assert!(futures::poll!(&mut cancel).is_pending());
  held.held();
  assert_eq!(cancel.await, Cancellation::Held(Arc::from("held")));

  let mut command = admissions
    .register("command")
    .commit()
    .expect("a waiting admission commits");
  assert_eq!(command.command(), Ok(()));
  assert_eq!(
    admissions.cancel("command", CancelScope::Owned).await,
    Cancellation::Ran
  );
  drop(command);
  assert_eq!(
    admissions.cancel("command", CancelScope::Owned).await,
    Cancellation::Unknown
  );

  let early = admissions.register("early");
  assert_eq!(
    admissions.cancel("early", CancelScope::Waiting).await,
    Cancellation::Cancelled
  );
  assert_eq!(early.commit().err(), Some(AdmissionCancelled));
}

#[tokio::test]
async fn replacement_does_not_inherit_the_first_prompts_cancel_or_cleanup(
) -> Result<(), AdmissionCancelled> {
  let admissions = WorkerAdmissions::new();
  let first = admissions.register("retry").commit()?.start()?;
  let cancel = admissions.cancel("retry", CancelScope::Owned);
  tokio::pin!(cancel);
  assert!(futures::poll!(&mut cancel).is_pending());
  let mut next = admissions.register("retry").commit()?;
  assert_eq!(cancel.await, Cancellation::Unknown);
  drop(first.admitted(admitted_ticket().await));
  assert_eq!(next.command(), Ok(()));
  assert_eq!(
    admissions.cancel("retry", CancelScope::Owned).await,
    Cancellation::Ran
  );
  Ok(())
}

async fn cancel_owned(worker: &Worker, admission_id: &str) -> Option<Value> {
  worker
    .dispatch(
      "cancel_prompt_admission",
      &json!({ "admissionId": admission_id, "cancelOwned": true }),
    )
    .await
    .data
}

fn status(status: &str) -> Option<Value> {
  Some(json!({ "status": status }))
}

/// Drive `prompt` until its admission commits (it may wait on the
/// session's own writes first).
async fn until_committed<F: Future>(
  worker: &Worker,
  mut prompt: std::pin::Pin<&mut F>,
  admission_id: &str,
) {
  while worker.prompt_admissions.lock().get(admission_id) != Some(&WorkerAdmission::Committed) {
    assert!(futures::poll!(prompt.as_mut()).is_pending());
    tokio::task::yield_now().await;
  }
}

/// A `cancelOwned` cancel that arrives while a restart decision holds
/// the run gate closed answers at once, and the prompts waiting at the
/// gate (a typed prompt and a `/compact`) never run: the cancels finish
/// before the gate opens.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancel_owned_behind_a_closed_run_gate_answers_at_once() {
  let (_dir, worker) = crate::durable_test_support::created_worker_with(
    "cancel-gate",
    json!(["ran"]),
    json!({ "noSession": true }),
  )
  .await;
  let set = worker
    .dispatch("set_budget", &json!({ "limits": { "toolCalls": 7 } }))
    .await;
  assert!(set.success, "{set:?}");
  assert!(worker.dispatch("worker_quiesce", &json!({})).await.success);
  let typed_payload = json!({ "message": "/b calls=9 withdraw me", "admissionId": "adm-typed" });
  let typed = worker.dispatch("prompt_and_wait", &typed_payload);
  tokio::pin!(typed);
  let compact_payload = json!({ "message": "/compact", "admissionId": "adm-compact" });
  let compact = worker.dispatch("prompt_and_wait", &compact_payload);
  tokio::pin!(compact);
  // Each prompt commits its admission, then waits at the closed gate.
  until_committed(&worker, typed.as_mut(), "adm-typed").await;
  until_committed(&worker, compact.as_mut(), "adm-compact").await;

  assert_eq!(
    cancel_owned(&worker, "adm-typed").await,
    status("cancelled")
  );
  assert_eq!(
    cancel_owned(&worker, "adm-compact").await,
    status("cancelled")
  );
  assert!(worker.dispatch("worker_release", &json!({})).await.success);
  for answered in [typed.await, compact.await] {
    assert_eq!(
      answered.error.as_deref(),
      Some("Prompt admission was cancelled."),
      "{answered:?}"
    );
  }
  let answers = crate::durable_test_support::worker_rows(&worker, "pi.assistant").await;
  assert!(answers.is_empty(), "a cancelled prompt ran: {answers:?}");
  assert_eq!(
    worker.dispatch("get_budget", &json!({})).await.data,
    set.data
  );
}

/// A `cancelOwned` cancel of a prompt an input-pause lease parked
/// withdraws it from the held inputs, and answers `notWithdrawn` for
/// one a queue clear already dropped: never `owned` with nothing
/// withdrawn. Neither runs once the lease is released.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancel_owned_withdraws_a_held_prompt() {
  let (_dir, worker) = crate::durable_test_support::created_worker_with(
    "cancel-held",
    json!(["next answer"]),
    json!({ "noSession": true }),
  )
  .await;
  let pause = worker
    .dispatch(
      "acquire_session_input_pause",
      &json!({ "leaseKey": "stop", "clientId": "acp" }),
    )
    .await;
  let pause_id = pause.data.expect("a pause id")["pauseId"].clone();
  for admission_id in ["adm-held", "adm-cleared"] {
    let parked = worker
      .dispatch(
        "prompt",
        &json!({ "message": admission_id, "admissionId": admission_id }),
      )
      .await;
    assert!(parked.success, "{parked:?}");
  }
  let held = || -> Vec<String> {
    crate::worker::lock_core(&worker.core)
      .held
      .iter()
      .map(|input| input.text.clone())
      .collect()
  };
  assert_eq!(held(), ["adm-held", "adm-cleared"]);

  assert_eq!(cancel_owned(&worker, "adm-held").await, status("owned"));
  assert_eq!(held(), ["adm-cleared"]);
  assert!(
    worker
      .dispatch("abort_and_clear_queue", &json!({}))
      .await
      .success
  );
  assert_eq!(
    cancel_owned(&worker, "adm-cleared").await,
    status("notWithdrawn")
  );

  let released = worker
    .dispatch(
      "release_session_input_pause",
      &json!({ "pauseId": pause_id, "clientId": "acp" }),
    )
    .await;
  assert!(released.success, "{released:?}");
  // Nothing withdrawn is delivered: the next prompt is the only one
  // the session placed.
  let next = worker
    .dispatch("prompt_and_wait", &json!({ "message": "next" }))
    .await;
  assert!(next.success, "{next:?}");
  let users = crate::durable_test_support::worker_rows(&worker, "pi.user").await;
  assert_eq!(users.len(), 1, "{users:?}");
  assert!(users[0].to_string().contains("next"), "{users:?}");
}

/// A prompt that runs as a typed session command or a `/budget` toggle
/// answers `ran` to a `cancelOwned` cancel while it runs (there is
/// nothing to withdraw), and its admission clears once it ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancel_owned_of_a_session_command_answers_that_it_ran() {
  let (_dir, worker) = crate::durable_test_support::created_worker_with(
    "cancel-command",
    json!([]),
    json!({ "noSession": true }),
  )
  .await;
  // The admission as a command prompt holds it while the command runs.
  let mut running = worker
    .prompt_admissions
    .register("adm-running")
    .commit()
    .expect("a waiting admission commits");
  assert_eq!(running.command(), Ok(()));
  assert_eq!(cancel_owned(&worker, "adm-running").await, status("ran"));
  drop(running);
  assert_eq!(
    cancel_owned(&worker, "adm-running").await,
    status("unknown")
  );

  for (message, admission_id) in [("/accept", "adm-accept"), ("/budget off", "adm-budget")] {
    let _ = worker
      .dispatch(
        "prompt_and_wait",
        &json!({ "message": message, "admissionId": admission_id }),
      )
      .await;
    assert_eq!(
      cancel_owned(&worker, admission_id).await,
      status("unknown"),
      "{message}"
    );
  }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn owned_cancellation_follows_suspension_and_a_held_to_live_transfer() {
  let (_dir, worker) = crate::durable_test_support::created_worker(
    "cancel-replayed",
    json!([{ "text":"busy", "delayMs":600_000 }]),
  )
  .await;
  let prompt = worker.dispatch("prompt", &json!({"message":"work"})).await;
  assert!(prompt.success, "{prompt:?}");
  let pause = worker
    .dispatch("acquire_session_input_pause", &json!({"leaseKey":"pause"}))
    .await;
  let id = pause.data.expect("pause id")["pauseId"].clone();
  let parked = worker
    .dispatch(
      "prompt",
      &json!({"message":"withdraw", "admissionId":"adm"}),
    )
    .await;
  assert!(parked.success, "{parked:?}");
  let hosted = worker.ready_session().expect("ready");
  let found = worker
    .prompt_admissions
    .cancel("adm", CancelScope::Owned)
    .await;
  assert!(matches!(found, Cancellation::Held(_)));
  let released = worker
    .dispatch("release_session_input_pause", &json!({"pauseId":id}))
    .await;
  assert!(released.success, "{released:?}");
  assert_eq!(
    crate::durable_test_support::worker_inbox(&worker)
      .await
      .len(),
    1
  );
  assert_eq!(
    worker
      .withdraw_owned(&hosted, found)
      .await
      .expect("withdraw replay"),
    "owned"
  );
  assert_eq!(
    crate::durable_test_support::worker_inbox(&worker).await,
    [] as [(String, String); 0]
  );
  let queued = worker
    .dispatch(
      "prompt",
      &json!({"message":"withdraw later", "admissionId":"live"}),
    )
    .await;
  assert!(queued.success, "{queued:?}");
  let live = worker
    .prompt_admissions
    .cancel("live", CancelScope::Owned)
    .await;
  assert!(matches!(live, Cancellation::Admitted(_, _)));
  let pause = worker
    .dispatch("acquire_session_input_pause", &json!({"leaseKey":"again"}))
    .await;
  let id = pause.data.expect("pause id")["pauseId"].clone();
  assert_eq!(
    worker
      .withdraw_owned(&hosted, live)
      .await
      .expect("withdraw reparked"),
    "owned"
  );
  let parked = worker
    .dispatch(
      "prompt",
      &json!({"message":"suspended", "admissionId":"next"}),
    )
    .await;
  assert!(parked.success, "{parked:?}");
  assert!(worker.dispatch("abort", &json!({})).await.success);
  assert_eq!(cancel_owned(&worker, "next").await, status("owned"));
  let released = worker
    .dispatch("release_session_input_pause", &json!({"pauseId":id}))
    .await;
  assert!(released.success, "{released:?}");
  assert!(!worker.dispatch("resume_queue", &json!({})).await.success);
  assert_eq!(
    crate::durable_test_support::worker_rows(&worker, "pi.user")
      .await
      .len(),
    1
  );
}
