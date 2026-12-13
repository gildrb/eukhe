//! The RPC command surface, the budget: `get_budget`, `set_budget`,
//! `add_budget` and `audit_budget` over the live session's budget gate,
//! with the daemon wire's reply shapes ([`BudgetReply`],
//! [`BudgetAuditReply`]). Each change of the budget also goes out as one
//! `budget_update` frame (the event pump's budget watch).

use std::sync::Arc;

use eukhe_core::durable::budget::{BudgetGate, RunError};
use eukhe_types::budget::{BudgetAmounts, BudgetReport, RunLimits};
use eukhe_types::daemon::{BudgetAudit, BudgetAuditReply, BudgetReply};
use serde_json::Value;

use super::commands::RpcState;
use super::error::RpcCommandError;
use super::protocol::ResponseData;
use super::reads::{is_busy, rpc_context};

/// `get_budget`: the session's budget, `budget` null without one.
///
/// # Errors
///
/// The ledger read did not finish.
pub(crate) async fn get_budget(state: &Arc<RpcState>) -> Result<ResponseData, RpcCommandError> {
    reply(state, |gate| {
        Ok::<_, eukhe_core::durable::budget::BudgetError>(BudgetReply {
            budget: gate.report(),
        })
    })
    .await
}

/// `set_budget { limits }`: the limits of the session's running run, or,
/// while it runs nothing, of its next run; a number or `unlimited` per
/// dimension.
///
/// # Errors
///
/// A missing `limits`, the ledger's refusal or failure.
pub(crate) async fn set_budget(
    state: &Arc<RpcState>,
    payload: &Value,
) -> Result<ResponseData, RpcCommandError> {
    let limits: RunLimits = field("set_budget", payload, "limits")?;
    change_budget(state, limits, BudgetGate::set, BudgetGate::set_next).await
}

/// `add_budget { amounts }`: more budget (`timeMs` moves the deadline) for
/// the session's running run, or, while it runs nothing, for its next
/// run; a session without a budget gets `amounts` as its budget.
///
/// # Errors
///
/// A missing `amounts`, the ledger's refusal or failure.
pub(crate) async fn add_budget(
    state: &Arc<RpcState>,
    payload: &Value,
) -> Result<ResponseData, RpcCommandError> {
    let amounts: BudgetAmounts = field("add_budget", payload, "amounts")?;
    change_budget(state, amounts, BudgetGate::add, BudgetGate::add_next).await
}

type BudgetChange<T> = fn(&BudgetGate, T) -> Result<BudgetReport, RunError>;

/// A change targets the running run if one is live, otherwise the next run.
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

/// `audit_budget`: the ledger replayed record by record, and its settled
/// spends against the total it reports.
///
/// # Errors
///
/// The session has no budget, or the ledger does not read.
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

/// What `call` reads from or does to the live session's budget, on the
/// blocking pool (ledger file IO), as the response data.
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

/// The field `key` of the budget command `command`.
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
