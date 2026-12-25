mod anthropic;
mod codex;
mod copilot;
mod parse;

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};

pub use eukhe_types::quota::{PlanQuota, QuotaSource, QuotaWindow};
use sha2::{Digest, Sha256};
use tokio::sync::broadcast;

use crate::api::anthropic_messages::is_oauth_token;
use crate::auth::oauth::http::FetchRequest;

pub(crate) use anthropic::record_headers as record_anthropic_headers;
pub(crate) use codex::{
  record_frame as record_codex_frame, record_headers as record_codex_headers,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CredentialId(String);

impl CredentialId {
  #[must_use]
  pub fn of(token: &str) -> Self {
    let digest = Sha256::digest(token.as_bytes());
    Self(hex::encode(&digest[..8]))
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialKind {
  OAuth,
  ApiKey,
}

#[derive(Debug, Clone, Copy)]
pub struct PlanCredential<'a> {
  pub kind: CredentialKind,
  pub access: &'a str,
  pub refresh: Option<&'a str>,
  pub account_id: Option<&'a str>,
  pub enterprise_url: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum QuotaError {
  #[error("usage endpoint answered HTTP {status}")]
  Status { status: u16 },
  #[error("usage endpoint unreachable: {message}")]
  Transport { message: String },
  #[error("usage endpoint answered with no quota in it")]
  Unreadable,
}

struct Board {
  readings: Mutex<HashMap<(String, CredentialId), PlanQuota>>,
  updates: broadcast::Sender<PlanQuota>,
}

static BOARD: LazyLock<Board> = LazyLock::new(|| Board {
  readings: Mutex::new(HashMap::new()),
  updates: broadcast::channel(64).0,
});

pub struct QuotaBoard;

impl QuotaBoard {
  #[must_use]
  pub fn latest(provider: &str) -> Option<PlanQuota> {
    Self::readings()
      .iter()
      .filter(|((name, _), _)| name == provider)
      .map(|(_, reading)| reading)
      .max_by_key(|reading| reading.read_at_ms)
      .cloned()
  }

  #[must_use]
  pub fn latest_for(provider: &str, credential: &CredentialId) -> Option<PlanQuota> {
    Self::readings()
      .get(&(provider.to_owned(), credential.clone()))
      .cloned()
  }

  pub fn record(credential: &CredentialId, reading: PlanQuota) {
    let key = (reading.provider.clone(), credential.clone());
    {
      let mut readings = Self::readings();
      if readings
        .get(&key)
        .is_some_and(|kept| kept.read_at_ms > reading.read_at_ms)
      {
        return;
      }
      readings.insert(key, reading.clone());
    }
    let _ = BOARD.updates.send(reading);
  }

  #[must_use]
  pub fn subscribe() -> broadcast::Receiver<PlanQuota> {
    BOARD.updates.subscribe()
  }

  fn readings() -> std::sync::MutexGuard<'static, HashMap<(String, CredentialId), PlanQuota>> {
    BOARD
      .readings
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
  }
}

pub(super) fn record_reading(credential: &CredentialId, reading: Option<PlanQuota>) {
  if let Some(reading) = reading {
    QuotaBoard::record(credential, reading);
  }
}

pub(super) fn record_headers(
  provider: &str,
  token: &str,
  headers: &reqwest::header::HeaderMap,
  parse: fn(&str, &reqwest::header::HeaderMap, u64) -> Option<PlanQuota>,
) {
  record_reading(
    &CredentialId::of(token),
    parse(provider, headers, crate::utils::now_ms()),
  );
}

struct UsageEndpoint {
  request: FetchRequest,
  parse: fn(&serde_json::Value, u64) -> Option<PlanQuota>,
}

/// # Errors
pub async fn fetch_plan_quota(
  provider: &str,
  credential: &PlanCredential<'_>,
) -> Result<Option<PlanQuota>, QuotaError> {
  if credential.kind == CredentialKind::ApiKey
    && !(provider == anthropic::PROVIDER && is_oauth_token(credential.access))
  {
    return Ok(None);
  }
  let endpoint = match provider {
    anthropic::PROVIDER => anthropic::endpoint(credential),
    codex::PROVIDER => codex::endpoint(credential)?,
    copilot::PROVIDER => copilot::endpoint(credential),
    _ => return Ok(None),
  };
  let body = parse::get_json(endpoint.request).await?;
  let reading = (endpoint.parse)(&body, crate::utils::now_ms());
  if let Some(reading) = &reading {
    QuotaBoard::record(&CredentialId::of(credential.access), reading.clone());
  }
  Ok(reading)
}

#[cfg(test)]
mod tests;
