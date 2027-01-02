use std::sync::Arc;

use eukhe_ai::types::RequestAccount;
use eukhe_ai::utils::event_stream::WeakAssistantMessageEventStream;
use eukhe_ai::utils::retry::{server_retry_after_ms, FailureFacts};
use eukhe_bend::rules::fallback::Why;
use eukhe_bend::rules::retry::{Switch, Tried};
use eukhe_chord::context::AbortSignal;
use eukhe_types::model_roles::ModelRole;
use eukhe_types::pi_ai::{
  AssistantMessageEvent, DiagnosticKind, DoneReason, ErrorReason, Modality, Model, StopReason,
  TranscriptContext,
};
use futures::{FutureExt as _, StreamExt as _};

use super::{
  account_turn, admits, context_has_images, failover_chain, failover_note, failover_policy,
  fallback, final_error_of, finish_error, finish_failure, image_route, lasting,
  login_failed_message, login_failed_stream, mark_dead_login, model_move, model_reference,
  next_switch, original_dispatch, poisoned, provider_dead_login, record_switch, resume_if_parked,
  retry_limit, sticky_backup, take_login_failure, terminal_message, timing, waited_out,
  AccountRoute, AccountSwitch, AccountTurn, CarriedOptions, DeadLogin, ImageRoute, Inner, Move,
  MoveRequest, OriginalDispatch, ProviderWireEvent, Transmission,
};

async fn pulled<S>(
  events: &mut S,
  cancelled: Option<&tokio_util::sync::CancellationToken>,
) -> Option<Option<AssistantMessageEvent>>
where
  S: futures::Stream<Item = AssistantMessageEvent> + Unpin,
{
  let Some(cancelled) = cancelled else {
    return Some(events.next().await);
  };
  let next = events.next();
  tokio::pin!(next);
  tokio::select! {
      next = &mut next => Some(next),
      () = cancelled.cancelled() => None,
  }
}

pub(super) async fn run_request(
  inner: Arc<Inner>,
  model: Model,
  context: TranscriptContext,
  original: OriginalDispatch,
  carried: CarriedOptions,
  simple: bool,
  out: WeakAssistantMessageEventStream,
) {
  let settings = inner.deps.settings.manager();
  let scope = super::FallbackScope::for_session(&inner, &settings);
  let epoch = inner
    .routing_epoch
    .load(std::sync::atomic::Ordering::Relaxed);
  let primary_lasting = lasting(&inner, &model);
  let launch = Transmission {
    durable: carried.launch.is_some(),
    primary_lasting,
    candidate_lasting: primary_lasting,
    unsent: true,
    emitted: false,
    status: None,
  };
  let (session_reference, model) = sticky_backup(&inner, model, launch);
  let images = context_has_images(&context);
  let primary = match image_route::resolve(
    images,
    &model,
    || crate::providers::models::roles::role_model(settings.cvars(), ModelRole::Image),
    &inner.models,
  ) {
    ImageRoute::None => model,
    ImageRoute::Route(routed) if admits(&inner, &routed, launch) => routed,
    ImageRoute::Route(_) => {
      finish_error(
        &out,
        ErrorReason::Error,
        terminal_message(
          &model,
          StopReason::Error,
          Some("Image routing cannot change this request's deduplication target".to_owned()),
        ),
      );
      return;
    }
    ImageRoute::Refuse(text) => {
      finish_error(
        &out,
        ErrorReason::Error,
        terminal_message(&model, StopReason::Error, Some(text)),
      );
      return;
    }
  };
  let primary_reference = model_reference(&primary);
  let mut timing_clock =
    timing::RequestTimingWiring::enabled(settings.get_request_timing()).then(|| {
      let mut clock = timing::start(Arc::clone(&inner.timing), &primary_reference);
      clock.request_sent();
      clock
    });
  let mut failover = failover_policy(&settings);
  if lasting(&inner, &primary) {
    failover.enabled = false;
  }
  let mut primary_route = AccountRoute::default();
  let mut alternate_route = AccountRoute::default();
  let alternate = |model: &Model, route: &mut AccountRoute| {
    *route = AccountRoute::default();
    let mut next = carried.alternate();
    let provider = model.provider.as_str();
    if provider == crate::providers::auth::OPENAI_CODEX_PROVIDER_ID {
      let accounts = inner.accounts.accounts(provider);
      if let Some(account) = inner.accounts.for_model(provider, &model.id, &accounts) {
        route.account = RequestAccount::Stored(Arc::from(account.identity.as_str()));
        next.account = route.account.clone();
      }
    }
    original_dispatch(&inner, model, next, simple)
  };
  let mut dispatch = if session_reference == primary_reference {
    primary_route.account = carried.account.clone();
    original
  } else {
    alternate(&primary, &mut primary_route)
  };
  let mut primary_dispatch = Arc::clone(&dispatch);
  let mut chain: Vec<Model> = Vec::new();
  let mut serving_at = 0;
  let mut tried: Vec<Tried> = Vec::new();
  let mut switches = 0u32;
  let mut keep_replacement = false;
  let mut primary_failure = None;
  let mut backup_failures: Vec<(String, String)> = Vec::new();
  let mut moved = Vec::new();
  let mut left_for = None;
  let mut account_waits = retry_limit(&settings);
  let dead = provider_dead_login(&inner, &primary.provider).filter(|dead| {
    scope == super::FallbackScope::Automatic
      && failover.enabled
      && (!images || dead.moved_to.input.contains(&Modality::Image))
      && admits(&inner, &dead.moved_to, launch)
  });
  if let Some(dead) = dead {
    let _recorded = take_login_failure(&inner.logins, &primary.provider, &primary_route.account);
    primary_failure = Some(login_failed_message(&primary, &dead.error));
    left_for = Some(Why::Login);
    dispatch = alternate(&dead.moved_to, &mut alternate_route);
    moved.push(dead.moved_to);
  }
  loop {
    let serving = moved
      .last()
      .or_else(|| chain.get(serving_at))
      .unwrap_or(&primary);
    let route = if moved.is_empty() && serving_at == 0 {
      &mut primary_route
    } else {
      &mut alternate_route
    };
    if carried.signal.as_ref().is_some_and(AbortSignal::aborted) {
      finish_error(
        &out,
        ErrorReason::Aborted,
        terminal_message(serving, StopReason::Aborted, None),
      );
      return;
    }
    // Each attempt opens with its own `start`, which drops the failed
    // attempt's partial downstream (the event protocol). A provider
    // whose login refresh just failed gets no send on the stale login.
    let response =
      if let Some(error) = take_login_failure(&inner.logins, &serving.provider, &route.account) {
        login_failed_stream(serving, &error)
      } else {
        dispatch(serving, &context)
      };
    let mut events = response.events();
    let cancelled = carried.signal.as_ref().map(AbortSignal::cancellation_token);
    let mut emitted = false;
    let mut message = loop {
      let event = match pulled(&mut events, cancelled.as_ref()).await {
        None => {
          finish_error(
            &out,
            ErrorReason::Aborted,
            terminal_message(serving, StopReason::Aborted, None),
          );
          return;
        }
        Some(Some(event)) => event,
        Some(None) => {
          if let Some(message) = response.result().now_or_never() {
            break message;
          }
          out.end(None);
          return;
        }
      };
      if let Some(clock) = timing_clock.as_mut() {
        clock.event(&event);
      }
      match event {
        AssistantMessageEvent::Done { message, .. }
        | AssistantMessageEvent::Error { error: message, .. } => break message,
        AssistantMessageEvent::PromptProgress { progress, .. } => {
          emitted = true;
          let _ = inner
            .events
            .send(ProviderWireEvent::PromptProgress(progress));
          out.push(event);
        }
        AssistantMessageEvent::Start { .. } => out.push(event),
        AssistantMessageEvent::TextStart { .. }
        | AssistantMessageEvent::TextDelta { .. }
        | AssistantMessageEvent::TextEnd { .. }
        | AssistantMessageEvent::ThinkingStart { .. }
        | AssistantMessageEvent::ThinkingDelta { .. }
        | AssistantMessageEvent::ThinkingEnd { .. }
        | AssistantMessageEvent::ToolCallStart { .. }
        | AssistantMessageEvent::ToolCallDelta { .. }
        | AssistantMessageEvent::ToolCallEnd { .. } => {
          emitted = true;
          out.push(event);
        }
      }
    };
    if crate::session::admission::is_admission_capacity_failure(&message) {
      finish_error(&out, ErrorReason::Error, message);
      return;
    }
    let done = match message.stop_reason {
      StopReason::Stop => Some(DoneReason::Stop),
      StopReason::Length => Some(DoneReason::Length),
      StopReason::ToolUse => Some(DoneReason::ToolUse),
      StopReason::Deferred => Some(DoneReason::Deferred),
      StopReason::Aborted => {
        finish_error(&out, ErrorReason::Aborted, message);
        return;
      }
      StopReason::Error | StopReason::Pending => None,
    };
    if let Some(reason) = done {
      if !route.rejected.is_empty() {
        if let RequestAccount::Stored(identity) = &route.account {
          inner
            .accounts
            .routes
            .served(serving.provider.as_str(), &serving.id, identity);
        }
      }
      if keep_replacement {
        let mut serving_models = inner.backup_serving.lock().unwrap_or_else(poisoned);
        if inner
          .routing_epoch
          .load(std::sync::atomic::Ordering::Relaxed)
          == epoch
        {
          serving_models.insert(session_reference.clone(), serving.clone());
        }
      }
      if switches > 0 {
        let _ = inner.events.send(ProviderWireEvent::AutoRetryEnd {
          success: true,
          attempt: switches,
          final_error: None,
          restored_model: (!keep_replacement && left_for != Some(Why::Login))
            .then(|| primary_reference.clone()),
        });
      }
      if let Some(clock) = timing_clock.as_mut() {
        clock.done(&message);
      }
      if moved.is_empty() {
        inner
          .failures
          .lock()
          .unwrap_or_else(poisoned)
          .remove(&primary_reference);
      } else if left_for == Some(Why::Login) {
        for (_, dead) in inner
          .dead_logins
          .lock()
          .unwrap_or_else(poisoned)
          .iter_mut()
          .filter(|((provider, _), _)| *provider == primary.provider.as_str())
        {
          dead.moved_to = serving.clone();
        }
      }
      resume_if_parked(&inner).await;
      out.push(AssistantMessageEvent::Done { reason, message });
      return;
    }

    let mut failure = FailureFacts::of(&message);
    let transmission = Transmission {
      unsent: message
        .diagnostics
        .iter()
        .flatten()
        .any(|diagnostic| diagnostic.kind == DiagnosticKind::LoginExpired),
      emitted: emitted || !message.content.is_empty() || message.response_id.is_some(),
      status: failure.and_then(|facts| facts.status),
      ..launch
    };
    if !admits(&inner, serving, transmission) {
      if let Some(clock) = timing_clock.as_mut() {
        clock.failed(&message);
      }
      finish_error(&out, ErrorReason::Error, message);
      return;
    }
    let reference = model_reference(serving);
    let on_primary = reference == primary_reference;
    if matches!(route.account, RequestAccount::Stored(_))
      && (!on_primary || session_reference != primary_reference || route.account != carried.account)
      && failure
        .is_some_and(|facts| facts.kind == Some(eukhe_types::pi_ai::StreamFailureKind::Auth))
    {
      message = login_failed_message(serving, final_error_of(&message));
      failure = FailureFacts::of(&message);
    }
    if on_primary {
      primary_failure = None;
    } else {
      let error = final_error_of(&message).to_owned();
      if let Some((_, latest)) = backup_failures
        .iter_mut()
        .find(|(tried, _)| *tried == reference)
      {
        *latest = error;
      } else {
        backup_failures.push((reference, error));
      }
    }
    let mut start_retry = |model: &Model, delay_ms, error_message| {
      switches += 1;
      let _ = inner.events.send(ProviderWireEvent::AutoRetryStart {
        attempt: switches,
        max_attempts: failover.max_switches,
        delay_ms,
        error_message,
        backup_model: model_reference(model),
      });
    };
    let accounts_out =
      match account_turn(&inner, &settings, serving, route, &message, account_waits) {
        AccountTurn::Go {
          delay_ms,
          switch,
          cause,
          notify,
        } => {
          if delay_ms > 0 {
            account_waits = account_waits.saturating_sub(1);
          }
          if notify {
            start_retry(
              serving,
              delay_ms,
              switch.as_ref().map_or(cause, AccountSwitch::text),
            );
          }
          if let Some(switch) = switch {
            record_switch(&inner, switch);
          }
          if waited_out(&carried, delay_ms).await {
            message.stop_reason = StopReason::Aborted;
            finish_error(&out, ErrorReason::Aborted, message);
            return;
          }
          let mut next = if on_primary && session_reference == primary_reference {
            carried.clone()
          } else {
            carried.alternate()
          };
          next.account = route.account.clone();
          dispatch = original_dispatch(&inner, serving, next, simple);
          if on_primary {
            primary_dispatch = Arc::clone(&dispatch);
          }
          continue;
        }
        AccountTurn::Out(why) => Some(why),
        AccountTurn::Stays => None,
      };
    let retryable = failure.is_some_and(FailureFacts::retryable);
    if retryable && failover.enabled && moved.is_empty() && accounts_out.is_none() {
      if chain.is_empty() {
        chain = failover_chain(&inner, &primary, &settings, &carried, scope, images).await;
      }
      #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a server wait is a whole, positive number of ms"
      )]
      let server_wait_ms = server_retry_after_ms(&message).map(|ms| ms.max(0.0).ceil() as u64);
      tried.push(Tried {
        at: serving_at,
        server_wait_ms,
      });
      if let Some(Switch { to, delay_ms }) = next_switch(chain.len(), &tried, &failover)
        .filter(|switch| admits(&inner, &chain[switch.to], transmission))
      {
        let candidate = &chain[to];
        start_retry(candidate, delay_ms, final_error_of(&message).to_owned());
        if waited_out(&carried, delay_ms).await {
          message.stop_reason = StopReason::Aborted;
          finish_error(&out, ErrorReason::Aborted, message);
          return;
        }
        dispatch = if to == 0 {
          Arc::clone(&primary_dispatch)
        } else {
          alternate(candidate, &mut alternate_route)
        };
        serving_at = to;
        primary_failure.get_or_insert(message);
        continue;
      }
    }

    if failover.enabled {
      let (failing, failure) = if let Some(model) = moved.last() {
        (model, &message)
      } else {
        (&primary, primary_failure.as_ref().unwrap_or(&message))
      };
      let request = MoveRequest {
        primary: &primary,
        primary_reference: &primary_reference,
        session_reference: &session_reference,
        epoch,
        scope,
        moved: &moved,
        failed_backups: &backup_failures,
        images,
        accounts_out: accounts_out.filter(|_| on_primary || !moved.is_empty()),
        transmission,
      };
      match model_move(&inner, &settings, &carried, &request, failing, failure).await {
        Move::To {
          model,
          reason,
          why,
          sticky,
        } => {
          if why == Why::Login && route.rejected.is_empty() {
            mark_dead_login(
              &inner,
              &failing.provider,
              &DeadLogin {
                error: final_error_of(failure).to_owned(),
                moved_to: (*model).clone(),
              },
            );
          }
          keep_replacement |= sticky;
          start_retry(&model, 0, reason);
          dispatch = alternate(&model, &mut alternate_route);
          left_for.get_or_insert(why);
          moved.push(*model);
          primary_failure.get_or_insert(message);
          continue;
        }
        Move::Stays => {}
        Move::Ends(cause) => {
          if on_primary {
            left_for = Some(cause);
          }
        }
      }
    }
    let mut message = primary_failure.unwrap_or(message);
    let backups = failover_note(&backup_failures);
    if let Some(report) =
      left_for.and_then(|why| fallback::end_report(why, &primary, final_error_of(&message)))
    {
      message.error_message = Some(report);
    }
    finish_failure(inner, out, timing_clock, message, backups, &settings).await;
    return;
  }
}

#[cfg(test)]
#[path = "request_tests.rs"]
mod tests;
