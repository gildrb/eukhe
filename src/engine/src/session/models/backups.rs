use eukhe_ai::auth::CREDENTIAL_STORE_FAILED;
use eukhe_ai::utils::retry::{is_budget_refusal, FailureFacts};
use eukhe_bend::rules::fallback::Why;
use eukhe_types::pi_ai::{AssistantMessage, Model, StopReason, StreamFailureKind};
use eukhe_types::quota::PlanQuota;

use super::provider::{LOGIN_EXPIRED_DIAGNOSTIC, MISSING_KEY_PREFIX};
use crate::providers::models::registry::LOGIN_EXPIRED_REPORT;

#[cfg(test)]
#[path = "backups_tests.rs"]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
  UsageLimit,
  AuthRejected,
  ModelGone,
}

impl Trigger {
  #[must_use]
  pub fn text(self) -> &'static str {
    match self {
      Self::UsageLimit => "its usage limit was exhausted",
      Self::AuthRejected => "the provider rejected the sign-in",
      Self::ModelGone => "the requested model was unavailable on the signed-in accounts",
    }
  }
}

pub(super) fn login_rejected(failure: &AssistantMessage) -> bool {
  failure
    .diagnostics
    .iter()
    .flatten()
    .any(|diagnostic| diagnostic.kind.as_str() == LOGIN_EXPIRED_DIAGNOSTIC)
    || failure.error_message.as_deref().is_some_and(|error| {
      error.starts_with(MISSING_KEY_PREFIX)
        || error.contains(CREDENTIAL_STORE_FAILED)
        || error.contains(LOGIN_EXPIRED_REPORT)
    })
}

pub(super) fn unsupported_model(failure: &AssistantMessage) -> bool {
  failure.error_message.as_deref().is_some_and(|error| {
    error.contains("model is not supported when using Codex with a ChatGPT account")
  })
}

fn model_gone(failure: &AssistantMessage) -> bool {
  let details = failure
    .diagnostics
    .iter()
    .flatten()
    .rev()
    .find(|diagnostic| diagnostic.kind.as_str() == "provider_stream_failure")
    .and_then(|diagnostic| diagnostic.details.as_ref());
  details.is_some_and(|details| {
    details.get("status").and_then(serde_json::Value::as_u64) == Some(404)
      || details
        .get("providerErrorType")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|kind| kind.contains("not_found"))
  })
}

#[must_use]
pub fn trigger(failure: &AssistantMessage, accounts_out: Option<&Why>) -> Option<Trigger> {
  if is_budget_refusal(failure)
    || crate::session::admission::is_admission_capacity_failure(failure)
    || failure.stop_reason != StopReason::Error
  {
    return None;
  }
  if login_rejected(failure) {
    return Some(Trigger::AuthRejected);
  }
  match accounts_out {
    Some(Why::Quota { .. }) => return Some(Trigger::UsageLimit),
    Some(Why::Login) => return Some(Trigger::AuthRejected),
    Some(Why::Failed { .. } | Why::Unset) | None => {}
  }
  if unsupported_model(failure) || model_gone(failure) {
    return Some(Trigger::ModelGone);
  }
  let facts = FailureFacts::of(failure)?;
  if matches!(
    facts.kind,
    Some(StreamFailureKind::Auth | StreamFailureKind::Permission)
  ) {
    return Some(Trigger::AuthRejected);
  }
  if facts.limit
    && matches!(
      facts.kind,
      None | Some(StreamFailureKind::RateLimit | StreamFailureKind::PaymentRequired)
    )
  {
    return Some(Trigger::UsageLimit);
  }
  None
}

#[must_use]
pub fn quota_exhausted(reading: Option<&PlanQuota>, now_ms: u64) -> bool {
  let Some(reading) = reading else {
    return false;
  };
  reading.windows.iter().any(|window| {
    window.used_permille >= 1000 && window.resets_at_ms.is_none_or(|reset| reset > now_ms)
  })
}

// Independent facts the pick reads one by one, not a state machine.
#[allow(clippy::struct_excessive_bools)]
pub struct Entry<'a> {
  pub model: &'a Model,
  pub tried: bool,
  pub dead: bool,
  pub credentialed: bool,
  pub allowed: bool,
  pub images: bool,
  pub exhausted: bool,
}

impl Entry<'_> {
  #[must_use]
  pub fn usable(&self) -> bool {
    !self.tried && !self.dead && self.credentialed && self.allowed && self.images && !self.exhausted
  }
}

#[must_use]
pub fn pick<'a>(entries: &[Entry<'a>]) -> Option<&'a Model> {
  entries
    .iter()
    .find(|entry| entry.usable())
    .map(|entry| entry.model)
}

#[must_use]
pub fn switch_notice(to: &Model, why: Trigger) -> String {
  format!(
    "switched to {} ({}) because {}",
    to.id,
    to.provider,
    why.text()
  )
}
