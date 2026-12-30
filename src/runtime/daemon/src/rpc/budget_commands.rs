use std::sync::Arc;

use eukhe_core::budget::{BudgetChange, BudgetChangeError, BudgetGate, BudgetScope};
use eukhe_types::budget::{BudgetAmounts, RunLimits};
use eukhe_types::daemon::{BudgetAudit, BudgetAuditReply, BudgetReply};
use serde_json::Value;

use super::commands::RpcState;
use super::error::{DocReadError, RpcCommandError};
use super::protocol::ResponseData;
use super::reads::rpc_context;

/// # Errors
pub(crate) async fn get_budget(state: &Arc<RpcState>) -> Result<ResponseData, RpcCommandError> {
  reply(state, |gate| {
    Ok::<_, eukhe_core::budget::BudgetError>(BudgetReply {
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
  change_budget(state, BudgetChange::Set(limits, BudgetScope::Run)).await
}

/// # Errors
pub(crate) async fn add_budget(
  state: &Arc<RpcState>,
  payload: &Value,
) -> Result<ResponseData, RpcCommandError> {
  let amounts: BudgetAmounts = field("add_budget", payload, "amounts")?;
  change_budget(state, BudgetChange::Add(amounts)).await
}

async fn change_budget(
  state: &Arc<RpcState>,
  change: BudgetChange,
) -> Result<ResponseData, RpcCommandError> {
  let session = state.session.session().await;
  let report = session
    .change_budget(change, &rpc_context())
    .await
    .map_err(|error| match error {
      BudgetChangeError::Session(source) => RpcCommandError::DocRead(DocReadError::Session(source)),
      BudgetChangeError::Decode(source) => RpcCommandError::DocRead(DocReadError::Decode(source)),
      BudgetChangeError::Run(source) => RpcCommandError::Run(source),
      BudgetChangeError::Task(source) => RpcCommandError::BudgetTask(source),
    })?;
  ResponseData::serialized(BudgetReply {
    budget: Some(report),
  })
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
