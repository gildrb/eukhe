use reqwest::header::HeaderMap;
use serde_json::Value;

use super::{PlanQuota, QuotaError, QuotaSource, QuotaWindow};
use crate::api::bedrock_converse_stream::js_date_parse;
use crate::auth::oauth::http::{fetch, FetchRequest};

pub(super) fn reading(
  provider: &str,
  plan: Option<&Value>,
  windows: Vec<QuotaWindow>,
  read_at_ms: u64,
  source: QuotaSource,
) -> Option<PlanQuota> {
  (!windows.is_empty()).then(|| PlanQuota {
    provider: provider.to_owned(),
    plan: plan
      .and_then(Value::as_str)
      .filter(|plan| !plan.is_empty())
      .map(str::to_owned),
    windows,
    read_at_ms,
    source,
  })
}

#[allow(
  clippy::cast_possible_truncation,
  clippy::cast_sign_loss,
  reason = "clamped to 0..=u32::MAX before the cast"
)]
pub(super) fn permille(percent: f64) -> Option<u32> {
  percent
    .is_finite()
    .then(|| (percent * 10.0).round().clamp(0.0, f64::from(u32::MAX)) as u32)
}

fn finite_number(text: &str) -> Option<f64> {
  text
    .trim()
    .parse()
    .ok()
    .filter(|number: &f64| number.is_finite())
}

pub(super) fn number(value: Option<&Value>) -> Option<f64> {
  let value = value?;
  value
    .as_f64()
    .or_else(|| value.as_str().and_then(finite_number))
    .filter(|number| number.is_finite())
}

pub(super) fn header_number(headers: &HeaderMap, name: &str) -> Option<f64> {
  headers.get(name)?.to_str().ok().and_then(finite_number)
}

#[allow(
  clippy::cast_possible_truncation,
  clippy::cast_sign_loss,
  reason = "positive and finite, checked before the cast"
)]
pub(super) fn epoch_ms(value: f64) -> Option<u64> {
  if value <= 0.0 {
    return None;
  }
  Some(if value > 1e12 { value } else { value * 1000.0 } as u64)
}

#[allow(
  clippy::cast_possible_truncation,
  clippy::cast_sign_loss,
  reason = "positive and finite, checked before the cast"
)]
pub(super) fn iso_ms(value: Option<&Value>) -> Option<u64> {
  let ms = js_date_parse(value?.as_str()?.trim());
  (ms.is_finite() && ms > 0.0).then_some(ms as u64)
}

pub(super) fn window_label(minutes: u64) -> String {
  if minutes.is_multiple_of(1440) {
    format!("{}d", minutes / 1440)
  } else if minutes.is_multiple_of(60) {
    format!("{}h", minutes / 60)
  } else {
    format!("{minutes}m")
  }
}

#[allow(
  clippy::cast_possible_truncation,
  clippy::cast_sign_loss,
  reason = "positive and finite, checked before the cast"
)]
pub(super) fn minutes(value: f64) -> Option<u64> {
  (value >= 1.0).then(|| value.round() as u64)
}

pub(super) async fn get_json(request: FetchRequest) -> Result<Value, QuotaError> {
  let response = fetch(request, None)
    .await
    .map_err(|error| QuotaError::Transport {
      message: crate::utils::diagnostics::format_thrown_value(&error),
    })?;
  if !response.ok() {
    return Err(QuotaError::Status {
      status: response.status,
    });
  }
  response.json().map_err(|_| QuotaError::Unreadable)
}
