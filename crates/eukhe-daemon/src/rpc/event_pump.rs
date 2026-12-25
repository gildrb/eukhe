use std::sync::{Arc, Mutex, PoisonError};

use eukhe_chord::context::Context;
use eukhe_core::durable::acceptance::watch_acceptance_updates;
use eukhe_core::durable::budget::BudgetGate;
use eukhe_core::durable::loop_mode::watch_loop_updates;
use eukhe_core::durable::EukheSession;
use eukhe_durable::harness::{watch_events, AgentEventBatch, AgentEventStream};
use eukhe_durable::session::SessionResult;
use eukhe_types::budget::BudgetReport;
use eukhe_types::daemon::SessionEvent;
use eukhe_types::loop_mode::LoopStatus;
use futures::future::{self, FutureExt};
use tokio::task::JoinHandle;

use super::session::ConnectionOutputs;
use crate::worker::durable_host::translator::{CoalesceMode, EventTranslator};

struct Translation {
  translator: EventTranslator,
}

impl Translation {
  fn frames(&mut self, batch: &AgentEventBatch) -> Vec<SessionEvent> {
    self.translator.translate_batch(batch)
  }
}

pub(crate) struct EventPump {
  stream: AgentEventStream,
  translation: Arc<Mutex<Translation>>,
  outputs: ConnectionOutputs,
  loops: JoinHandle<()>,
  budgets: JoinHandle<()>,
  acceptance: JoinHandle<()>,
  checks: JoinHandle<()>,
}

fn changed<T: PartialEq + Clone>(last: &Mutex<T>, next: &T) -> bool {
  let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
  if *last == *next {
    false
  } else {
    last.clone_from(next);
    true
  }
}

impl EventPump {
  /// # Errors
  pub(crate) async fn attach(
    session: &EukheSession,
    outputs: &ConnectionOutputs,
    last_loop: &Arc<Mutex<LoopStatus>>,
    last_budget: &Arc<Mutex<Option<BudgetReport>>>,
    cx: &Context,
  ) -> SessionResult<Self> {
    let conversation_id = session.main().id();
    let stream = watch_events(session.harness(), conversation_id, cx).await?;
    let translation = Arc::new(Mutex::new(Translation {
      translator: EventTranslator::new(stream.snapshot(), CoalesceMode::Immediate),
    }));
    let listener_translation = Arc::clone(&translation);
    let listener_outputs = outputs.clone();
    stream.start(Arc::new(move |batch: AgentEventBatch, _cx: Context| {
      let frames = listener_translation
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .frames(&batch);
      listener_outputs.write_events(frames);
      future::ready(Ok(())).boxed()
    }))?;
    let mut loop_updates = watch_loop_updates(session.harness(), conversation_id, cx)?;
    let loop_outputs = outputs.clone();
    let last_loop = Arc::clone(last_loop);
    let loops = tokio::spawn(async move {
      while let Some(status) = loop_updates.next().await {
        if changed(&last_loop, &status) {
          loop_outputs.write_events([SessionEvent::LoopUpdate { r#loop: status }]);
        }
      }
    });
    let budgets = tokio::spawn(forward_budget(
      session.budget(),
      outputs.clone(),
      Arc::clone(last_budget),
    ));
    let mut changes = watch_acceptance_updates(session.harness(), conversation_id, cx)?;
    let acceptance_outputs = outputs.clone();
    let acceptance = tokio::spawn(async move {
      if changes.next().await.is_none() {
        return;
      }
      while let Some(acceptance) = changes.next().await {
        acceptance_outputs.write_events([SessionEvent::AcceptanceUpdate { acceptance }]);
      }
    });
    let mut reports = session.checks();
    let check_outputs = outputs.clone();
    let checks = tokio::spawn(async move {
      loop {
        match reports.recv().await {
          Ok(check) => {
            let text = check.text();
            check_outputs.write_events([SessionEvent::CheckUpdate { check, text }]);
          }
          Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
          Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
        }
      }
    });
    Ok(Self {
      stream,
      translation,
      outputs: outputs.clone(),
      loops,
      budgets,
      acceptance,
      checks,
    })
  }

  pub(crate) async fn stop(self) {
    let _end = self.stream.stop().await;
    let held = self
      .translation
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .translator
      .flush();
    self.outputs.write_events(held);
    self.loops.abort();
    self.budgets.abort();
    self.acceptance.abort();
    self.checks.abort();
  }
}

#[tracing::instrument(skip_all)]
#[expect(
  clippy::assigning_clones,
  reason = "a changed budget was moved into its event: nothing to clone into"
)]
async fn forward_budget(
  gate: Arc<BudgetGate>,
  outputs: ConnectionOutputs,
  last: Arc<Mutex<Option<BudgetReport>>>,
) {
  let mut updates = gate.watch();
  let mut budget = match tokio::task::spawn_blocking(move || gate.report()).await {
    Ok(budget) => budget,
    Err(error) => {
      eprintln!("eukhe rpc: reading the session's budget did not finish: {error}");
      return;
    }
  };
  loop {
    if changed(&last, &budget) {
      outputs.write_events([SessionEvent::BudgetUpdate { budget }]);
    }
    if updates.changed().await.is_err() {
      return;
    }
    budget = updates.borrow_and_update().clone();
  }
}
