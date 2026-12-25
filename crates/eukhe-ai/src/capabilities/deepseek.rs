use eukhe_types::pi_ai::JsonValue;

use super::http::{items, required_auth, send, unexpected, unversioned_root, Body, Call};
use super::{AccountUsage, Balance};
use crate::types::{Model, ProviderRequestOptions};
use crate::utils::diagnostics::Thrown;

const LABEL: &str = "DeepSeek";

/// The account's balances.
pub(crate) async fn usage(
  model: &Model,
  options: &ProviderRequestOptions,
) -> Result<AccountUsage, Thrown> {
  let defaults = required_auth(model, options)?;
  let body = send(
    model,
    options,
    Call {
      label: LABEL,
      url: format!("{}/user/balance", unversioned_root(&model.base_url)),
      defaults,
      body: Body::Get,
    },
  )
  .await?;
  let balances = items(LABEL, "balance", body.get("balance_infos"), |info| {
    let text = |field: &str| {
      info
        .get(field)
        .and_then(JsonValue::as_str)
        .map(str::to_owned)
    };
    Some(Balance {
      currency: text("currency")?,
      total: text("total_balance")?,
      granted: text("granted_balance")?,
      topped_up: text("topped_up_balance")?,
    })
  })?;
  Ok(AccountUsage::Balance {
    available: body
      .get("is_available")
      .and_then(JsonValue::as_bool)
      .ok_or_else(|| unexpected(LABEL, "balance"))?,
    balances,
  })
}

#[cfg(test)]
#[path = "deepseek_tests.rs"]
mod tests;
