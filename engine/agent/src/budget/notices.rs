use std::sync::{Arc, PoisonError, Weak};

use eukhe_budget::Refusal;
use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_durable::harness::define::{define_extension, hook};
use eukhe_durable::harness::types::{
  Extension, GenerationHooks, HookApi, PlaceQueued, SubmissionDraft, WriteSubmissionDraft,
};
use eukhe_durable::harness::GENERATION_TASK;
use eukhe_types::budget::{
  BudgetAmounts, BudgetDimension, BudgetLimits, BudgetReport, LimitSource, PlanShare,
};
use futures::FutureExt as _;

use super::runs::BelowFloor;
use super::BudgetGate;
use crate::execution::rlm::CustomNotice;
use crate::lifecycle::deps::{HarnessCell, SessionClosing};
use crate::lifecycle::HostDeps;
use crate::storage::main_conversation::{main_conversation, main_conversation_id};

pub const BUDGET_NOTICE_CUSTOM_TYPE: &str = "eukhe.budget";

pub const BUDGET_STATUS_CUSTOM_TYPE: &str = "eukhe.budget.status";

pub(super) const REQUEST_STOPPED: &str =
  "Budget exhausted (time): the request was stopped at its granted time.";

pub(super) const TOOL_STOPPED: &str = "Budget exhausted (time): the tool call was stopped.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NoticeKind {
  Set,
  Low,
  WrapUp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Notice {
  pub kind: NoticeKind,
  pub request_id: String,
  pub text: String,
}

pub(super) type NoticeSink = Arc<dyn Fn(Notice) + Send + Sync>;

#[derive(Debug, Default)]
pub(super) struct Told {
  set: bool,
  low: bool,
  wrap_up: bool,
  due: Vec<Notice>,
}

impl BudgetGate {
  pub(super) fn deliver_notices(&self, sink: NoticeSink) {
    let _ = self.notices.set(sink);
  }

  fn give(
    &self,
    kind: NoticeKind,
    report: &BudgetReport,
    text: impl FnOnce() -> String,
  ) -> Option<Notice> {
    let slug = {
      let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
      let (given, slug) = match kind {
        NoticeKind::Set => (&mut told.set, "set"),
        NoticeKind::Low => (&mut told.low, "low"),
        NoticeKind::WrapUp => (&mut told.wrap_up, "wrap-up"),
      };
      if std::mem::replace(given, true) {
        return None;
      }
      slug
    };
    let budget: Vec<String> = BudgetDimension::ALL
      .into_iter()
      .map(|dimension| report.limits.get(dimension))
      .chain([report.deadline_ms])
      .map(|limit| limit.map_or_else(|| "-".to_owned(), |limit| limit.to_string()))
      .collect();
    Some(Notice {
      kind,
      request_id: format!("budget:{}:{slug}:{}", self.agent(), budget.join(":")),
      text: text(),
    })
  }

  pub(super) fn tell(
    &self,
    kind: NoticeKind,
    report: &BudgetReport,
    text: impl FnOnce() -> String,
  ) {
    let Some(sink) = self.notices.get() else {
      return;
    };
    if let Some(notice) = self.give(kind, report, text) {
      sink(notice);
    }
  }

  pub(super) fn tell_next(
    &self,
    kind: NoticeKind,
    report: &BudgetReport,
    text: impl FnOnce() -> String,
  ) {
    if let Some(notice) = self.give(kind, report, text) {
      self
        .told
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .due
        .push(notice);
    }
  }

  pub(super) fn may_have_due(&self) -> bool {
    let told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
    !told.set || !told.due.is_empty()
  }

  pub(super) fn due(&self) -> Vec<Notice> {
    let mut due = Vec::new();
    let set = self.told.lock().unwrap_or_else(PoisonError::into_inner).set;
    if !set {
      if let Err(error) = self.ensure_run() {
        tracing::warn!(%error, "the budget notice waits: no run started");
      } else if let Some(report) = self.report() {
        if report.limits.is_unlimited() {
          // Nothing to tell until the budget is set or added to.
          self.told.lock().unwrap_or_else(PoisonError::into_inner).set = true;
        } else {
          due.extend(self.give(NoticeKind::Set, &report, || set_text(&report)));
        }
      } else {
        self.told.lock().unwrap_or_else(PoisonError::into_inner).set = true;
      }
    }
    due.append(&mut self.told.lock().unwrap_or_else(PoisonError::into_inner).due);
    due
  }
}

pub(super) fn remaining(report: &BudgetReport) -> String {
  shown(&report.limits, report.free)
}

fn shown(limits: &BudgetLimits, amounts: BudgetAmounts) -> String {
  let left: Vec<String> = BudgetDimension::ALL
    .into_iter()
    .filter(|dimension| limits.get(*dimension).is_some())
    .map(|dimension| {
      let left = amounts.get(dimension);
      match dimension {
        BudgetDimension::Cost if left < 1_000_000 => format!("$0.{:04}", left / 100),
        BudgetDimension::Cost => {
          format!("${}.{:02}", left / 1_000_000, left % 1_000_000 / 10_000)
        }
        BudgetDimension::Tokens if left < 1_000 => format!("{left} tokens"),
        BudgetDimension::Tokens if left < 1_000_000 => {
          format!("{}.{}k tokens", left / 1_000, left % 1_000 / 100)
        }
        BudgetDimension::Tokens => {
          format!(
            "{}.{}M tokens",
            left / 1_000_000,
            left % 1_000_000 / 100_000
          )
        }
        BudgetDimension::Time => {
          let seconds = left / 1_000;
          if seconds < 60 {
            format!("{seconds}s")
          } else if seconds < 3_600 {
            format!("{}m {}s", seconds / 60, seconds % 60)
          } else {
            format!("{}h {}m", seconds / 3_600, seconds % 3_600 / 60)
          }
        }
        BudgetDimension::ToolCalls if left == 1 => "1 tool call".to_owned(),
        BudgetDimension::ToolCalls => format!("{left} tool calls"),
        BudgetDimension::Requests if left == 1 => "1 request".to_owned(),
        BudgetDimension::Requests => format!("{left} requests"),
      }
    })
    .collect();
  if left.is_empty() {
    "no limit".to_owned()
  } else {
    left.join(", ")
  }
}

pub(super) fn set_text(report: &BudgetReport) -> String {
  format!(
        "[budget] This task has a budget: {}. Every model request and tool call reserves its worst case before it runs: plan your work to fit. In the Python kernel (the python tool) `await budget.status()` returns what is left.",
        remaining(report)
    )
}

pub(super) fn low_text(report: &BudgetReport, keep: BudgetAmounts) -> String {
  let unspent = BudgetDimension::ALL
    .into_iter()
    .filter(|dimension| *dimension != BudgetDimension::Time)
    .fold(report.free, |sum, dimension| {
      sum.with(
        dimension,
        sum
          .get(dimension)
          .saturating_add(report.held.get(dimension)),
      )
    });
  format!(
        "[budget] Low: {} left, of which the final answer keeps {}. Two more steps of the largest size so far would not fit. Finish what matters most; when the work budget is used up you get one final answer without tools.",
        shown(&report.limits, unspent),
        shown(&report.limits, keep)
    )
}

pub(super) fn wrap_up_text(short: &str, report: &BudgetReport, cap: u64) -> String {
  format!(
        "[budget] The {short} budget of this task is used up for work: {} left, too little for another step beside the final answer. Tools are no longer available. Give your final answer now: what is done, what is left, and that the {short} limit ended the work. At most {cap} output tokens.",
        remaining(report)
    )
}

pub(super) fn short_label(refusal: Refusal, report: &BudgetReport) -> &'static str {
  if let Refusal::Short(dimension) = refusal {
    dimension.label()
  } else {
    report.short.map_or("work", BudgetDimension::label)
  }
}

pub(super) fn request_refused(short: &str) -> String {
  format!("Budget exhausted ({short}): the request was not sent.")
}

pub(super) fn tool_refused(short: &str) -> String {
  format!("Budget exhausted ({short}): this tool call was not run. Give your final answer now.")
}

pub(super) fn ledger_failed(refused: &str, error: &dyn std::fmt::Display) -> String {
  format!("Budget ledger failed: {refused}. {error}")
}

fn floor_amount(dimension: BudgetDimension, amount: u64) -> String {
  match dimension {
    BudgetDimension::Cost | BudgetDimension::Time => shown(
      &BudgetLimits::default().with(dimension, Some(1)),
      BudgetAmounts::default().with(dimension, amount),
    ),
    BudgetDimension::Tokens | BudgetDimension::ToolCalls | BudgetDimension::Requests => {
      amount.to_string()
    }
  }
}

pub(super) fn floor_text(
  short: BudgetDimension,
  limits: &BudgetLimits,
  first: BudgetAmounts,
  keep: BudgetAmounts,
) -> String {
  format!(
        "Budget too small for the run's first request: {} limit {}; the request needs {} and the final answer keeps {}. Nothing was sent: the run ended before its first request.",
        short.label(),
        floor_amount(short, limits.get(short).unwrap_or_default()),
        floor_amount(short, first.get(short)),
        floor_amount(short, keep.get(short)),
    )
}

impl std::fmt::Display for BelowFloor {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    let from = match &self.source {
      LimitSource::UntilFinished | LimitSource::Set => String::new(),
      LimitSource::LimitsProfile => " (limits profile)".to_owned(),
      LimitSource::Profile => " (budget.profile)".to_owned(),
      LimitSource::Preset(name) => format!(" (/b {name})"),
    };
    write!(
            f,
            "Below the floor of one request: {} limit {}{from}; the run's first request needs at least {} and the final answer keeps {}. The budget is as it was.",
            self.dimension.label(),
            floor_amount(self.dimension, self.limit),
            floor_amount(self.dimension, self.request),
            floor_amount(self.dimension, self.keep),
        )
  }
}

pub(super) fn plan_wrap_text(plan: &PlanShare, cap: u64) -> String {
  let (label, used) = plan.windows.get(plan.wrapped_by).map_or(("", 0), |window| {
    (window.label.as_str(), window.used_permille / 10)
  });
  format!(
        "[budget] Plan usage of the {label} window is at {used} % (limits on keep {} % of the window for the user): this run ends here. Tools are no longer available. Give your final answer now: what is done, what is left, and that the plan's {label} window ended the work. At most {cap} output tokens.",
        plan.reserve_percent
    )
}

fn row(notice: Notice) -> Option<SubmissionDraft> {
  let custom_type = if matches!(notice.kind, NoticeKind::WrapUp) {
    BUDGET_NOTICE_CUSTOM_TYPE
  } else {
    BUDGET_STATUS_CUSTOM_TYPE
  };
  (CustomNotice::new(custom_type, notice.text, true, None).draft()).map_or_else(
    |error| {
      tracing::warn!(%error, "budget notice row not built");
      None
    },
    |entry| {
      Some(SubmissionDraft::Write(WriteSubmissionDraft {
        request_id: Some(notice.request_id),
        entry,
      }))
    },
  )
}

#[tracing::instrument(skip_all, fields(kind = ?notice.kind, request_id = %notice.request_id))]
pub(super) async fn deliver(harness: HarnessCell, closing: SessionClosing, notice: Notice) {
  let Some(harness) = harness.get() else {
    tracing::warn!("budget notice dropped: the session's Harness is not open");
    return;
  };
  let Some(draft) = row(notice) else {
    return;
  };
  let submitted = closing
    .admit(|| async {
      let conversation = main_conversation(&harness, &BACKGROUND_CONTEXT).await?;
      conversation
        .submit(draft, &BACKGROUND_CONTEXT)
        .await
        .map(drop)
    })
    .await;
  if let Some(Err(error)) = submitted {
    tracing::warn!(%error, "budget notice not delivered");
  }
}

const BUDGET_EXTENSION: &str = "eukhe.budget.notices";

pub(crate) fn extension(deps: &Arc<HostDeps>) -> Arc<Extension> {
  let deps: Weak<HostDeps> = Arc::downgrade(deps);
  let notices = hook(
    &*GENERATION_TASK,
    GenerationHooks {
      before_prepare: Some(Arc::new(move |api: &HookApi, cx: &Context| {
        let (deps, conversation_id, cx) = (Weak::clone(&deps), api.conversation_id(), cx.clone());
        async move {
          let Some(deps) = deps.upgrade() else {
            return Ok(None);
          };
          if !deps.budget.may_have_due() {
            return Ok(None);
          }
          let harness = deps.harness.require()?;
          if main_conversation_id(&harness, &cx).await? != conversation_id {
            return Ok(None);
          }
          let gate = Arc::clone(&deps.budget);
          let due = match tokio::task::spawn_blocking(move || gate.due()).await {
            Ok(due) => due,
            Err(error) => {
              tracing::warn!(%error, "budget notices not read");
              return Ok(None);
            }
          };
          let Some(conversation) = harness.conversation(conversation_id, &cx).await? else {
            return Ok(None);
          };
          let mut written = false;
          for draft in due.into_iter().filter_map(row) {
            if let Err(error) = conversation.submit(draft, &cx).await {
              tracing::warn!(%error, "budget notice not written");
            } else {
              written = true;
            }
          }
          Ok(written.then_some(PlaceQueued))
        }
        .boxed()
      })),
      ..GenerationHooks::default()
    },
  );
  define_extension(Extension {
    name: BUDGET_EXTENSION.to_owned(),
    hooks: vec![notices],
    ..Extension::default()
  })
}
