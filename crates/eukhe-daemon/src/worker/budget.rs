use std::sync::{Arc, Mutex};

use eukhe_core::durable::budget::{BudgetError, BudgetGate};
use eukhe_core::durable::cvar_agent::CvarLineScope;
use eukhe_core::settings::cvar::table;
use eukhe_core::settings::BudgetLimitsMode;
use eukhe_types::budget::{BudgetAmounts, RunKind, RunLimits};
use eukhe_types::daemon::{
  BudgetAudit, BudgetAuditReply, BudgetLimitsReply, BudgetReply, SessionEvent,
};
use serde_json::Value;

use super::input::PromptError;
use super::{
  emit_event_locked, lock_core, CommandResult, EventPump, HostedSession, SessionCore, Worker,
};
use crate::setting_switches::{CvarReply, SwitchError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CreateBudget {
  Keep,
  Set(RunLimits),
  Share { source: String },
}

/// # Errors
pub(crate) async fn apply_create_budget(
  hosted: &HostedSession,
  budget: &CreateBudget,
) -> Result<(), String> {
  if *budget == CreateBudget::Keep {
    return Ok(());
  }
  let gate = hosted
    .session()
    .map_err(|error| error.to_string())?
    .budget();
  let budget = budget.clone();
  tokio::task::spawn_blocking(move || match budget {
    CreateBudget::Keep => Ok(()),
    CreateBudget::Set(limits) => gate
      .set_standing(limits)
      .map(|_| ())
      .map_err(|error| error.to_string()),
    CreateBudget::Share { source } => match gate.ledger().join(&source) {
      Ok(_) | Err(BudgetError::NoBudget(_) | BudgetError::AlreadyOpen(_)) => Ok(()),
      Err(error) => Err(error.to_string()),
    },
  })
  .await
  .map_err(|error| error.to_string())?
}

impl Worker {
  pub(crate) async fn follow_budget(&self, hosted: Option<&HostedSession>) {
    let epoch = {
      let mut core = lock_core(&self.core);
      core.budget_epoch += 1;
      core.budget_epoch
    };
    let task = hosted
      .and_then(|hosted| hosted.session().ok())
      .map(|session| {
        let budget = forward_budget(
          session.budget(),
          epoch,
          Arc::clone(&self.core),
          Arc::clone(&self.events),
        );
        let checks = super::checks::forward_checks(
          session.checks(),
          epoch,
          Arc::clone(&self.core),
          Arc::clone(&self.events),
        );
        tokio::spawn(async move {
          tokio::join!(budget, checks);
        })
      });
    super::lifecycle::replace_forwarder(&self.budget_updates, task).await;
  }

  /// # Errors
  pub(super) async fn begin_message_run(
    &self,
    hosted: &HostedSession,
    text: &str,
  ) -> Result<String, PromptError> {
    let joins = self.run_live();
    let session = hosted
      .session()
      .map_err(|error| PromptError::Message(error.to_string()))?;
    let gate = session.budget();
    let text = text.to_owned();
    tokio::task::spawn_blocking(move || gate.begin_message(RunKind::Interactive, joins, &text))
      .await
      .map_err(|error| {
        PromptError::Message(format!("the budget ledger call did not finish: {error}"))
      })?
      .map_err(|error| PromptError::PrefixRefused(error.to_string()))
  }

  pub(crate) async fn handle_get_budget(&self) -> CommandResult {
    self
      .answer_budget(|gate| {
        Ok(BudgetReply {
          budget: gate.report(),
        })
      })
      .await
  }

  pub(crate) async fn handle_set_budget(&self, payload: &Value) -> CommandResult {
    let limits: RunLimits = field(payload, "limits")?;
    let standing = payload
      .get("standing")
      .and_then(Value::as_bool)
      .unwrap_or(false);
    let live = self.run_live();
    self
      .answer_budget(move |gate| {
        let report = if standing {
          gate.set_standing(limits)?
        } else if live {
          gate.set(limits)?
        } else {
          gate.set_next(limits)?
        };
        Ok(BudgetReply {
          budget: Some(report),
        })
      })
      .await
  }

  pub(super) async fn handle_set_budget_limits(&self, payload: &Value) -> CvarReply {
    let on = field(payload, "on").map_err(|error| SwitchError::Message(error.to_string()))?;
    self.answer_budget_limits(on).await
  }

  pub(super) async fn answer_budget_limits(&self, on: bool) -> CvarReply {
    let mode = if on {
      BudgetLimitsMode::On
    } else {
      BudgetLimitsMode::Off
    };
    self
      .write_cvar(&table::BUDGET_LIMITS, mode.word(), CvarLineScope::Global)
      .await?;
    let text = if on {
      let hosted = self
        .ready_session()
        .map_err(|error| SwitchError::Message(error.to_string()))?;
      let session = hosted
        .session()
        .map_err(|error| SwitchError::Message(error.to_string()))?;
      let auth = session.budget().auth();
      let settings = hosted.deps().settings.manager();
      crate::limits_text::on_line(
        auth,
        settings.get_budget_plan_reserve(),
        &settings.get_budget_profile(),
      )
    } else {
      crate::limits_text::LIMITS_OFF.to_owned()
    };
    Ok(serde_json::to_value(BudgetLimitsReply { text }).ok())
  }

  pub(crate) async fn handle_add_budget(&self, payload: &Value) -> CommandResult {
    let amounts: BudgetAmounts = field(payload, "amounts")?;
    let live = self.run_live();
    self
      .answer_budget(move |gate| {
        let report = if live {
          gate.add(amounts)?
        } else {
          gate.add_next(amounts)?
        };
        Ok(BudgetReply {
          budget: Some(report),
        })
      })
      .await
  }

  fn run_live(&self) -> bool {
    lock_core(&self.core).is_busy()
  }

  pub(crate) async fn handle_audit_budget(&self) -> CommandResult {
    self
      .answer_budget(|gate| {
        let audit = gate.audit()?;
        Ok(BudgetAuditReply {
          audit: BudgetAudit {
            records: audit.records,
            settled: audit.settled,
            spent: audit.spent,
            exact: audit.exact(),
            first_mismatch: audit.first_mismatch,
          },
        })
      })
      .await
  }

  async fn answer_budget<T: serde::Serialize + Send + 'static>(
    &self,
    call: impl FnOnce(&BudgetGate) -> anyhow::Result<T> + Send + 'static,
  ) -> CommandResult {
    let hosted = self.ready_session()?;
    let session = hosted.session()?;
    let gate = session.budget();
    let reply = tokio::task::spawn_blocking(move || call(&gate))
      .await
      .map_err(|error| anyhow::anyhow!("the budget ledger call did not finish: {error}"))??;
    Ok(Some(serde_json::to_value(reply)?))
  }
}

fn field<T: serde::de::DeserializeOwned>(payload: &Value, key: &str) -> anyhow::Result<T> {
  let Some(value) = payload.get(key) else {
    return Err(::core::convert::Into::into(anyhow::anyhow!(
      "{key} is required"
    )));
  };
  serde::Deserialize::deserialize(value).map_err(|error| anyhow::anyhow!("invalid {key}: {error}"))
}

#[tracing::instrument(skip_all)]
async fn forward_budget(
  gate: Arc<BudgetGate>,
  epoch: u64,
  core: Arc<Mutex<SessionCore>>,
  events: Arc<EventPump>,
) {
  let mut updates = gate.watch();
  let mut notices = gate.plan_notices();
  let mut budget = match tokio::task::spawn_blocking(move || gate.report()).await {
    Ok(budget) => budget,
    Err(error) => {
      eprintln!("eukhe-daemon worker: reading the session's budget did not finish: {error}");
      return;
    }
  };
  loop {
    {
      let mut core = lock_core(&core);
      if core.budget_epoch != epoch {
        return;
      }
      if core.budget != budget {
        core.budget.clone_from(&budget);
        emit_event_locked(
          &mut core,
          &events,
          SessionEvent::BudgetUpdate {
            budget: budget.clone(),
          },
        );
      }
    }
    tokio::select! {
        changed = updates.changed() => {
            if changed.is_err() {
                return;
            }
            budget.clone_from(&updates.borrow_and_update());
        }
        notice = notices.recv() => match notice {
            Ok(notice) => {
                let text = crate::limits_text::plan_usage_line(
                    &notice.window,
                    notice.reserve_percent,
                    crate::util::now_ms(),
                    &crate::limits_text::local_clock,
                );
                let mut core = lock_core(&core);
                if core.budget_epoch != epoch {
                    return;
                }
                emit_event_locked(&mut core, &events, SessionEvent::PlanUsage { notice, text });
            }
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
            Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
        },
    }
  }
}

#[cfg(test)]
mod tests;
