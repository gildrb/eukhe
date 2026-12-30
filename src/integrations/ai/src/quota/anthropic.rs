use reqwest::header::HeaderMap;
use serde_json::Value;

use super::parse::{epoch_ms, header_number, iso_ms, number, permille, reading};
use super::{PlanCredential, PlanQuota, UsageEndpoint};
use super::{QuotaSource, QuotaWindow};
use crate::api::anthropic_messages::client_version::PINNED;
use crate::auth::oauth::http::FetchRequest;

pub(super) const PROVIDER: &str = "anthropic";
const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
const OAUTH_BETA: &str = "oauth-2025-04-20";

const HEADER_WINDOWS: [(&str, &str, u64); 3] = [
  ("5h", "5h", 300),
  ("7d", "7d", 10_080),
  ("7d_oi", "7d fable", 10_080),
];

pub(crate) fn record_headers(provider: &str, token: &str, headers: &HeaderMap) {
  super::record_headers(provider, token, headers, parse_headers);
}

pub(super) fn parse_headers(provider: &str, headers: &HeaderMap, now_ms: u64) -> Option<PlanQuota> {
  let windows: Vec<QuotaWindow> = HEADER_WINDOWS
    .iter()
    .filter_map(|(infix, label, minutes)| {
      let prefix = format!("anthropic-ratelimit-unified-{infix}-");
      Some(QuotaWindow {
        label: (*label).to_owned(),
        window_minutes: Some(*minutes),
        used_permille: header_number(headers, &format!("{prefix}utilization"))
          .and_then(|used| permille(used * 100.0))?,
        resets_at_ms: header_number(headers, &format!("{prefix}reset")).and_then(epoch_ms),
      })
    })
    .collect();
  reading(provider, None, windows, now_ms, QuotaSource::Headers)
}

pub(super) fn endpoint(credential: &PlanCredential<'_>) -> UsageEndpoint {
  let request = FetchRequest::get(USAGE_URL)
    .header("accept", "application/json")
    .header("anthropic-beta", OAUTH_BETA)
    .header("user-agent", format!("claude-cli/{PINNED} (external, cli)"))
    .header("authorization", format!("Bearer {}", credential.access));
  UsageEndpoint {
    request,
    parse: parse_usage,
  }
}

fn bucket(label: &str, minutes: u64, entry: &Value, field: &str) -> Option<QuotaWindow> {
  Some(QuotaWindow {
    label: label.to_owned(),
    window_minutes: Some(minutes),
    used_permille: number(entry.get(field)).and_then(permille)?,
    resets_at_ms: iso_ms(entry.get("resets_at")),
  })
}

pub(super) fn parse_usage(body: &Value, now_ms: u64) -> Option<PlanQuota> {
  let limits: &[Value] = body
    .get("limits")
    .and_then(Value::as_array)
    .map_or(&[], Vec::as_slice);
  let legacy = |field: &str, label: &str, minutes, kind: Option<&str>| {
    body
      .get(field)
      .and_then(|entry| bucket(label, minutes, entry, "utilization"))
      .or_else(|| {
        kind.and_then(|kind| {
          limits
            .iter()
            .find(|entry| entry.get("kind").and_then(Value::as_str) == Some(kind))
            .and_then(|entry| bucket(label, minutes, entry, "percent"))
        })
      })
  };
  let mut windows: Vec<QuotaWindow> = [
    legacy("five_hour", "5h", 300, Some("session")),
    legacy("seven_day", "7d", 10_080, Some("weekly_all")),
    legacy("seven_day_opus", "7d opus", 10_080, None),
    legacy("seven_day_sonnet", "7d sonnet", 10_080, None),
  ]
  .into_iter()
  .flatten()
  .collect();
  for entry in limits {
    let Some(name) = (entry.get("kind").and_then(Value::as_str) == Some("weekly_scoped"))
      .then_some(
        entry
          .pointer("/scope/model/display_name")
          .and_then(Value::as_str)
          .map(str::trim)
          .filter(|name| !name.is_empty()),
      )
      .flatten()
    else {
      continue;
    };
    let label = format!("7d {}", name.to_lowercase());
    if let Some(window) = (!windows.iter().any(|window| window.label == label))
      .then_some(bucket(&label, 10_080, entry, "percent"))
      .flatten()
    {
      windows.push(window);
    }
  }
  reading(PROVIDER, None, windows, now_ms, QuotaSource::UsageEndpoint)
}
