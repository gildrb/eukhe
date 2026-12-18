//! One wrapped provider request, from image routing to its terminal reply.

use std::sync::Arc;

use eukhe_ai::utils::event_stream::AssistantMessageEventStream;
use eukhe_ai::utils::retry::{is_retryable_assistant_error, server_retry_after_ms};
use eukhe_bend::rules::fallback::Why;
use eukhe_bend::rules::retry::{Switch, Tried};
use eukhe_chord::context::AbortSignal;
use eukhe_types::model_roles::ModelRole;
use eukhe_types::pi_ai::{
    AssistantMessageEvent, DoneReason, ErrorReason, Modality, Model, StopReason, TranscriptContext,
};
use futures::StreamExt;

use super::{
    account_turn, context_has_images, failover_chain, failover_note, failover_policy, fallback,
    final_error_of, finish_error, finish_failure, image_route, login_failed_message,
    login_failed_stream, mark_dead_login, model_move, model_reference, next_switch,
    original_dispatch, poisoned, provider_dead_login, record_switch, resume_if_parked, retry_limit,
    sticky_backup, take_login_failure, terminal_message, timing, waited_out, AccountSwitch,
    AccountTurn, CarriedOptions, DeadLogin, ImageRoute, Inner, Move, MoveRequest, OriginalDispatch,
    ProviderWireEvent,
};

/// Pull the provider's next event, unless the run is aborted meanwhile.
/// Racing the two is what lets an interrupt land while the model is
/// thinking or between tool calls, instead of on the provider's next frame
/// seconds later.
///
/// `None` is the abort; `Some(None)` is the provider's stream ending.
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

/// The wrapped request's driver.
pub(super) async fn run_request(
    inner: Arc<Inner>,
    model: Model,
    context: TranscriptContext,
    original: OriginalDispatch,
    carried: CarriedOptions,
    simple: bool,
    out: AssistantMessageEventStream,
) {
    let settings = inner.deps.settings.manager();
    // Sticky `model.backups` serving: a session a dead end moved to a
    // backup keeps asking for the model it failed on; the backup answers
    // for it until `/model` resets the choice.
    let (session_reference, model) = sticky_backup(&inner, model);
    // Image-model routing: images on a text-only session model route to
    // the image role's model (`imageModel`, else `modelRoles.all`) or fail
    // with the actionable refusal.
    let images = context_has_images(&context);
    let primary = match image_route::resolve(
        images,
        &model,
        || crate::models::roles::role_model(settings.cvars(), ModelRole::Image),
        &inner.models,
    ) {
        ImageRoute::None => model,
        ImageRoute::Route(routed) => routed,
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
    let mut timing_clock = timing::RequestTimingWiring::enabled(settings.get_request_timing())
        .then(|| {
            let mut clock = timing::start(Arc::clone(&inner.timing), &primary_reference);
            clock.request_sent();
            clock
        });
    let mut failover = failover_policy(&settings);
    // A request to a provider that drops every repeat of its key may go
    // out again after a crash (spec O7): every send of it must reach that
    // provider, so it never fails over to another.
    if inner
        .models
        .get_provider(primary.provider.as_str())
        .is_some_and(|provider| provider.dedups_requests)
    {
        failover.enabled = false;
    }
    let mut primary_dispatch = Arc::clone(&original);
    let mut dispatch = original;
    // The request's chain (the primary, then its failover candidates),
    // built at its first retryable failure, and its failed attempts,
    // oldest first (H3): the walk never sends the request back at once
    // to a provider it left.
    let mut chain: Vec<Model> = Vec::new();
    // The chain has one slot per provider; account changes keep that slot.
    let mut serving_at = 0;
    let mut tried: Vec<Tried> = Vec::new();
    let mut switches = 0u32;
    // A request that left its primary and gives up surfaces the primary's
    // own latest failure (its quota block is the one that parks), with one
    // line naming each backup tried and that backup's latest error.
    let mut primary_failure = None;
    let mut backup_failures: Vec<(String, String)> = Vec::new();
    // The configured models the request moved to after its own model could
    // not go on, in order (`laws/fallback.bend`); after the first move the
    // sibling walk is over. `left_for`: why the request left its own model.
    let mut moved = Vec::new();
    let mut left_for = None;
    // The waits for an account's reset the request may still take: the
    // run's retries.
    let mut account_waits = retry_limit(&settings);
    // A provider whose every account login this run found unusable is not
    // tried again: the request starts on the model the run went on with,
    // as one whose login just failed would move there ([`DeadLogin`]). A
    // provider with an account left goes on with it (`laws/account.bend`).
    let dead = provider_dead_login(&inner, &primary.provider).filter(|dead| {
        failover.enabled && (!images || dead.moved_to.input.contains(&Modality::Image))
    });
    if let Some(dead) = dead {
        let _recorded = take_login_failure(&inner.logins, &primary.provider);
        primary_failure = Some(login_failed_message(&primary, &dead.error));
        left_for = Some(Why::Login);
        dispatch = original_dispatch(&inner, &dead.moved_to, carried.clone(), simple);
        moved.push(dead.moved_to);
    }
    loop {
        let serving = moved
            .last()
            .or_else(|| chain.get(serving_at))
            .unwrap_or(&primary);
        // Each attempt opens with its own `start`, which drops the failed
        // attempt's partial downstream (the event protocol). A provider
        // whose login refresh just failed gets no send on the stale login.
        let mut events = match take_login_failure(&inner.logins, &serving.provider) {
            Some(error) => login_failed_stream(serving, &error),
            None => dispatch(serving, &context),
        }
        .events();
        let cancelled = carried.signal.as_ref().map(AbortSignal::cancellation_token);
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
                    // The provider ended without a terminal event.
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
                    let _ = inner
                        .events
                        .send(ProviderWireEvent::PromptProgress(progress));
                    out.push(event);
                }
                AssistantMessageEvent::Start { .. }
                | AssistantMessageEvent::TextStart { .. }
                | AssistantMessageEvent::TextDelta { .. }
                | AssistantMessageEvent::TextEnd { .. }
                | AssistantMessageEvent::ThinkingStart { .. }
                | AssistantMessageEvent::ThinkingDelta { .. }
                | AssistantMessageEvent::ThinkingEnd { .. }
                | AssistantMessageEvent::ToolCallStart { .. }
                | AssistantMessageEvent::ToolCallDelta { .. }
                | AssistantMessageEvent::ToolCallEnd { .. } => out.push(event),
            }
        };
        // The message, not the event envelope, determines the outcome.
        // Only errors and pending terminals enter the failure walk.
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
            // A switched request reports recovered only for a real answer.
            if switches > 0 {
                let _ = inner.events.send(ProviderWireEvent::AutoRetryEnd {
                    success: true,
                    attempt: switches,
                    final_error: None,
                    restored_model: Some(primary_reference.clone()),
                });
            }
            if let Some(clock) = timing_clock.as_mut() {
                clock.done(&message);
            }
            // The model the request asked for answered (or its sibling for
            // it): its failures in a row are over. A request that left a
            // dead login: the run goes on with the model that answered.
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

        let reference = model_reference(serving);
        let on_primary = reference == primary_reference;
        if on_primary {
            // This attempt owns the latest failure until a move actually happens.
            primary_failure = None;
        } else {
            let error = final_error_of(&message).to_owned();
            match backup_failures
                .iter_mut()
                .find(|(tried, _)| *tried == reference)
            {
                Some((_, latest)) => *latest = error,
                None => backup_failures.push((reference, error)),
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
        // Accounts first: a usage or rate limit, or a login that cannot
        // refresh, moves the request to another account of the same
        // provider and the same model before any other model
        // (`laws/account.bend`); with every account out, the model
        // fallback takes the request for why they are out.
        let accounts_out = match account_turn(
            &inner,
            &settings,
            &serving.provider,
            &message,
            account_waits,
        ) {
            AccountTurn::Go {
                delay_ms,
                switch,
                cause,
            } => {
                if delay_ms > 0 {
                    account_waits = account_waits.saturating_sub(1);
                }
                start_retry(
                    serving,
                    delay_ms,
                    switch.as_ref().map_or(cause, AccountSwitch::text),
                );
                if let Some(switch) = switch {
                    record_switch(&inner, switch);
                }
                if waited_out(&carried, delay_ms).await {
                    message.stop_reason = StopReason::Aborted;
                    finish_error(&out, ErrorReason::Aborted, message);
                    return;
                }
                // The account's credential resolves anew; the primary's
                // own options carried the account before.
                dispatch = original_dispatch(&inner, serving, carried.clone(), simple);
                if on_primary {
                    primary_dispatch = Arc::clone(&dispatch);
                }
                continue;
            }
            AccountTurn::Out(why) => Some(why),
            AccountTurn::Stays => None,
        };
        let retryable =
            message.stop_reason == StopReason::Error && is_retryable_assistant_error(&message);
        if retryable && failover.enabled && moved.is_empty() && accounts_out.is_none() {
            if chain.is_empty() {
                chain = failover_chain(&inner, &primary, &settings, &carried).await;
            }
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a server wait is a whole, positive number of ms"
            )]
            let server_wait_ms =
                server_retry_after_ms(&message).map(|ms| ms.max(0.0).ceil() as u64);
            tried.push(Tried {
                at: serving_at,
                server_wait_ms,
            });
            if let Some(Switch { to, delay_ms }) = next_switch(chain.len(), &tried, &failover) {
                let candidate = &chain[to];
                start_retry(candidate, delay_ms, final_error_of(&message).to_owned());
                // A return to a provider the request left waits its backoff; an
                // abort during the wait ends the request.
                if waited_out(&carried, delay_ms).await {
                    message.stop_reason = StopReason::Aborted;
                    finish_error(&out, ErrorReason::Aborted, message);
                    return;
                }
                // The primary keeps the caller's own request options; a sibling
                // dispatches through its provider's original stream function
                // (never its wrapper).
                dispatch = if to == 0 {
                    Arc::clone(&primary_dispatch)
                } else {
                    original_dispatch(&inner, candidate, carried.clone(), simple)
                };
                serving_at = to;
                primary_failure.get_or_insert(message);
                continue;
            }
        }

        // The model cannot go on: the request moves to another model
        // the user configured or another signed-in provider's
        // default, unless its provider keeps every send (failover
        // off). A wait or an end surfaces the failure; an end with
        // a fix surfaces its report in place of the failure's text;
        // the park of a usage limit is `finish_failure`'s.
        let mut report = None;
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
                moved: &moved,
                images,
                accounts_out,
            };
            match model_move(&inner, &settings, &carried, &request, failing, failure).await {
                Move::To {
                    model,
                    reason,
                    why,
                    sticky,
                } => {
                    // A login found unusable stays so for the run.
                    if why == Why::Login {
                        mark_dead_login(
                            &inner,
                            &failing.provider,
                            &DeadLogin {
                                error: final_error_of(failure).to_owned(),
                                moved_to: (*model).clone(),
                            },
                        );
                    }
                    if sticky {
                        inner
                            .backup_serving
                            .lock()
                            .unwrap_or_else(poisoned)
                            .insert(session_reference.clone(), (*model).clone());
                    }
                    start_retry(&model, 0, reason);
                    dispatch = original_dispatch(&inner, &model, carried.clone(), simple);
                    left_for.get_or_insert(why);
                    moved.push(*model);
                    primary_failure.get_or_insert(message);
                    continue;
                }
                Move::Stays => {}
                Move::Ends(text) => report = Some(text),
            }
        }
        // Every backup follows a primary failure (including a dead login).
        // Surface the primary's latest failure and name the backups tried.
        let mut message = primary_failure.unwrap_or(message);
        let backups = failover_note(&backup_failures);
        // A request that left its own model and found no other to
        // answer ends on the reason it left, reported with its fix.
        let report = report.or_else(|| {
            left_for
                .filter(|_| backups.is_some())
                .and_then(|why| fallback::end_report(why, &primary, final_error_of(&message)))
        });
        if let Some(report) = report {
            message.error_message = Some(report);
        }
        finish_failure(inner, out, timing_clock, message, backups, &settings).await;
        return;
    }
}

#[cfg(test)]
mod tests {
    use super::pulled;
    use eukhe_chord::context::AbortController;
    use eukhe_types::pi_ai::AssistantMessageEvent;
    use std::time::Duration;

    /// Regression: an interrupt must not wait for the provider to speak.
    /// The request loop used to await the provider's next frame before it
    /// looked at the run's abort, so Escape on a thinking model appeared
    /// to do nothing for seconds.
    #[tokio::test]
    async fn an_abort_ends_a_silent_stream_at_once() {
        let controller = AbortController::new();
        let token = controller.signal().cancellation_token();
        // `pending` never yields: the pull can only end through the abort.
        let mut events = futures::stream::pending::<AssistantMessageEvent>();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            controller.abort(None);
        });
        let pulled =
            tokio::time::timeout(Duration::from_secs(5), pulled(&mut events, Some(&token)))
                .await
                .expect("an abort must not wait for the provider's next frame");
        assert!(pulled.is_none(), "a silent stream must end on the abort");
    }

    /// An abort signal that never fires leaves the pull to the stream, and
    /// a stream that ends is not an abort.
    #[tokio::test]
    async fn a_live_signal_still_reports_the_streams_end() {
        let controller = AbortController::new();
        let token = controller.signal().cancellation_token();
        let mut events = futures::stream::iter(Vec::<AssistantMessageEvent>::new());
        assert_eq!(pulled(&mut events, Some(&token)).await, Some(None));
    }

    /// A request without an abort signal pulls the stream directly.
    #[tokio::test]
    async fn a_request_without_a_signal_just_pulls() {
        let mut events = futures::stream::iter(Vec::<AssistantMessageEvent>::new());
        assert_eq!(pulled(&mut events, None).await, Some(None));
    }
}
