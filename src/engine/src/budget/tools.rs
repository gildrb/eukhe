use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use eukhe_budget::{Use, PROGRAM_LABEL, TOOL_MIN_MS};
use eukhe_chord::context::{with_cancel, Context};
use eukhe_durable::harness::types::{ToolExecute, ToolExecutionResult};
use eukhe_types::budget::BudgetAmounts;
use futures::FutureExt as _;

use super::notices::{self, NoticeKind};
use super::{Admission, BudgetGate};
use crate::execution::tool_contract;

const TOOL_CANCEL_GRACE: Duration = Duration::from_secs(2);

pub(super) const TOOL_OFFER: BudgetAmounts = BudgetAmounts {
  cost_micros: 0,
  tokens: 0,
  time_ms: 24 * 60 * 60 * 1000,
  tool_calls: 1,
  requests: 0,
};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ToolOutcome<T> {
  Ran(T),
  Refused(String),
}

impl BudgetGate {
  pub(crate) async fn gated_call<T, F, Fut>(
    self: &Arc<Self>,
    label: String,
    cx: Context,
    run: F,
  ) -> ToolOutcome<T>
  where
    F: FnOnce(Context) -> Fut,
    Fut: Future<Output = T>,
  {
    let offer = TOOL_OFFER;
    let one_call = BudgetAmounts {
      time_ms: 0,
      ..offer
    };
    let reserved = self
      .reserve(
        Use::Work,
        label,
        None,
        self.keep(),
        vec![offer],
        TOOL_MIN_MS,
      )
      .await;
    let (held, report) = match reserved {
      Ok(Admission::Pass) => return ToolOutcome::Ran(run(cx).await),
      Err(error) => {
        return ToolOutcome::Refused(notices::ledger_failed("this tool call was not run", &error))
      }
      Ok(Admission::Refused { short, .. }) => {
        return ToolOutcome::Refused(notices::tool_refused(short))
      }
      Ok(Admission::Granted { held, report, .. }) => (held, report),
    };
    if held.reservation.low {
      let keep = self.keep();
      self.tell(NoticeKind::Low, &report, || {
        notices::low_text(&report, keep)
      });
    }
    let outcome = if report.deadline_ms.is_none() {
      ToolOutcome::Ran(run(cx).await)
    } else {
      let stop_after = Duration::from_millis(held.reservation.amount.time_ms);
      let (stoppable, stop) = with_cancel(&cx);
      let call = run(stoppable);
      tokio::pin!(call);
      tokio::select! {
          biased;
          result = &mut call => ToolOutcome::Ran(result),
          () = tokio::time::sleep(stop_after) => {
              stop.cancel(None);
              drop(tokio::time::timeout(TOOL_CANCEL_GRACE, call).await);
              ToolOutcome::Refused(notices::TOOL_STOPPED.to_owned())
          }
      }
    };
    held.settle(one_call).await;
    outcome
  }

  pub(crate) fn wrap_tool(self: &Arc<Self>, name: &str, execute: ToolExecute) -> ToolExecute {
    let gate = Arc::clone(self);
    let label = tool_label(name);
    Arc::new(move |args, api, cx| {
      if !gate.fills_runs() && !gate.ledger.exists() {
        return execute(args, api, cx);
      }
      let gate = Arc::clone(&gate);
      let label = label.clone();
      let execute = Arc::clone(&execute);
      async move {
        match gate
          .gated_call(label, cx, |cx| execute(args, api, cx))
          .await
        {
          ToolOutcome::Ran(result) => result,
          ToolOutcome::Refused(text) => Ok(ToolExecutionResult {
            is_error: Some(true),
            ..tool_contract::output(text, [])
          }),
        }
      }
      .boxed()
    })
  }
}

pub(super) fn tool_label(name: &str) -> String {
  if let "bash" | crate::execution::rlm::PYTHON_TOOL_NAME = name {
    format!("{PROGRAM_LABEL}{name}")
  } else {
    format!("tool:{name}")
  }
}

#[cfg(test)]
#[tokio::test(start_paused = true)]
async fn an_unresponsive_tool_cannot_block_deadline_settlement() {
  let dir = tempfile::tempdir().expect("budget directory");
  let gate = BudgetGate::open(dir.path(), "session", None).expect("budget gate");
  gate
    .set(eukhe_types::budget::BudgetLimits {
      time_ms: Some(60_000),
      ..Default::default()
    })
    .expect("deadline");
  let call = gate.gated_call(
    "tool:probe".to_owned(),
    eukhe_chord::context::BACKGROUND_CONTEXT.clone(),
    |_cx| std::future::pending::<()>(),
  );
  let outcome = tokio::time::timeout(Duration::from_secs(63), call)
    .await
    .expect("the cancelled tool cannot hold the reservation indefinitely");
  assert_eq!(
    outcome,
    ToolOutcome::Refused(notices::TOOL_STOPPED.to_owned())
  );
}
