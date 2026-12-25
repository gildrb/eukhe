use std::sync::Arc;

use eukhe_core::durable::budget::{BudgetGate, RunError};
use eukhe_types::budget::{BudgetAmounts, BudgetReport, RunLimits};
use eukhe_types::daemon::{BudgetAudit, BudgetAuditReply, BudgetReply};
use serde_json::Value;

use super::commands::RpcState;
use super::error::RpcCommandError;
use super::protocol::ResponseData;
use super::reads::{is_busy, rpc_context};

/// # Errors
pub(crate) async fn get_budget(state: &Arc<RpcState>) -> Result<ResponseData, RpcCommandError> {
  reply(state, |gate| {
    Ok::<_, eukhe_core::durable::budget::BudgetError>(BudgetReply {
      budget: gate.report(),
    })
  })
  .await
}

/// # Errors
pub(crate) async fn set_budget(
  state: &Arc<RpcState>,
  payload: &Value,
) -> Result<ResponseData, RpcCommandError> {
  let limits: RunLimits = field("set_budget", payload, "limits")?;
  change_budget(state, limits, BudgetGate::set, BudgetGate::set_next).await
}

/// # Errors
pub(crate) async fn add_budget(
  state: &Arc<RpcState>,
  payload: &Value,
) -> Result<ResponseData, RpcCommandError> {
  let amounts: BudgetAmounts = field("add_budget", payload, "amounts")?;
  change_budget(state, amounts, BudgetGate::add, BudgetGate::add_next).await
}

type BudgetChange<T> = fn(&BudgetGate, T) -> Result<BudgetReport, RunError>;

async fn change_budget<T: Send + 'static>(
  state: &Arc<RpcState>,
  value: T,
  current: BudgetChange<T>,
  next: BudgetChange<T>,
) -> Result<ResponseData, RpcCommandError> {
  let live = {
    let handle = state.session.handle().await;
    let session = &handle.session;
    is_busy(session.harness(), session.main().id(), &rpc_context()).await?
  };
  let change = if live { current } else { next };
  reply(state, move |gate| {
    change(gate, value).map(|report| BudgetReply {
      budget: Some(report),
    })
  })
  .await
}

/// # Errors
pub(crate) async fn audit_budget(state: &Arc<RpcState>) -> Result<ResponseData, RpcCommandError> {
  reply(state, |gate| {
    gate.audit().map(|audit| BudgetAuditReply {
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

async fn reply<T: serde::Serialize + Send + 'static, E: Send + 'static>(
  state: &Arc<RpcState>,
  call: impl FnOnce(&BudgetGate) -> Result<T, E> + Send + 'static,
) -> Result<ResponseData, RpcCommandError>
where
  RpcCommandError: From<E>,
{
  let gate = state.session.session().await.budget();
  let reply = tokio::task::spawn_blocking(move || call(&gate)).await??;
  ResponseData::serialized(reply)
}

fn field<T: serde::de::DeserializeOwned>(
  command: &str,
  payload: &Value,
  key: &'static str,
) -> Result<T, RpcCommandError> {
  payload
    .get(key)
    .and_then(|value| serde_json::from_value(value.clone()).ok())
    .ok_or_else(|| RpcCommandError::missing(command, key))
}
