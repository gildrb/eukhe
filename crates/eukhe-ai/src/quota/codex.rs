//! `ChatGPT` plan (Codex login) quota: the `x-codex-{primary,secondary}-*`
//! headers of an SSE response, the `codex.rate_limits` frame of a response
//! stream, and the usage endpoint `chatgpt.com/backend-api/wham/usage`.

use reqwest::header::HeaderMap;
use serde_json::Value;

use super::parse::{epoch_ms, header_number, minutes, number, permille, reading, window_label};
use super::{CredentialId, PlanCredential, PlanQuota, QuotaError, UsageEndpoint};
use super::{QuotaSource, QuotaWindow};
use crate::api::openai_codex_responses::extract_account_id;
use crate::api::openai_responses_shared::tags::EventType;
use crate::auth::oauth::http::FetchRequest;
use crate::utils::pi_user_agent::get_pi_user_agent;
use crate::utils::wire_type::wire_type;

pub(super) const PROVIDER: &str = "openai-codex";
const USAGE_URL: &str = "https://chatgpt.com/backend-api/wham/usage";
/// Slot label in frames and headers, and the corresponding usage endpoint key.
const SLOTS: [(&str, &str); 2] = [
    ("primary", "primary_window"),
    ("secondary", "secondary_window"),
];

/// Record the rate-limit headers of a response to `provider`'s request.
pub(crate) fn record_headers(provider: &str, token: &str, headers: &HeaderMap) {
    super::record_headers(provider, token, headers, parse_headers);
}

/// Record a stream event of `provider`'s response when it is a
/// `codex.rate_limits` frame.
pub(crate) fn record_frame(provider: &str, credential: &CredentialId, event: &Value) {
    super::record_reading(
        credential,
        parse_frame(provider, event, crate::utils::now_ms()),
    );
}

/// The rate-limit headers as a reading; `None` without any.
pub(super) fn parse_headers(provider: &str, headers: &HeaderMap, now_ms: u64) -> Option<PlanQuota> {
    let windows: Vec<QuotaWindow> = SLOTS
        .into_iter()
        .filter_map(|(slot, _)| {
            header_number(headers, &format!("x-codex-{slot}-used-percent")).and_then(|used| {
                let window_minutes =
                    header_number(headers, &format!("x-codex-{slot}-window-minutes"))
                        .and_then(minutes);
                let reset =
                    header_number(headers, &format!("x-codex-{slot}-reset-at")).and_then(epoch_ms);
                slot_window(slot, window_minutes, used, reset)
            })
        })
        .collect();
    reading(provider, None, windows, now_ms, QuotaSource::Headers)
}

/// A `codex.rate_limits` frame as a reading; `None` for any other event.
pub(super) fn parse_frame(provider: &str, event: &Value, now_ms: u64) -> Option<PlanQuota> {
    (wire_type(event) == Some(EventType::CodexRateLimits))
        .then(|| event.get("rate_limits"))
        .flatten()
        .and_then(|limits| {
            let windows = SLOTS
                .into_iter()
                .filter_map(|(slot, _)| {
                    limits.get(slot).and_then(|window| {
                        let window_minutes = number(window.get("window_minutes")).and_then(minutes);
                        frame_window(slot, window, window_minutes, now_ms)
                    })
                })
                .collect();
            reading(
                provider,
                event.get("plan_type"),
                windows,
                now_ms,
                QuotaSource::StreamFrame,
            )
        })
}

/// The account-specific usage endpoint.
pub(super) fn endpoint(credential: &PlanCredential<'_>) -> Result<UsageEndpoint, QuotaError> {
    let account_id = credential
        .account_id
        .map(str::to_owned)
        .or_else(|| extract_account_id(credential.access).ok())
        .ok_or(QuotaError::Unreadable)?;
    let request = FetchRequest::get(USAGE_URL)
        .header("Authorization", format!("Bearer {}", credential.access))
        .header("chatgpt-account-id", account_id)
        .header("originator", "pi")
        .header("User-Agent", get_pi_user_agent())
        .header("Accept", "application/json");
    Ok(UsageEndpoint {
        request,
        parse: parse_usage,
    })
}

/// The usage endpoint's body as a reading; `None` when it meters no window.
pub(super) fn parse_usage(body: &Value, now_ms: u64) -> Option<PlanQuota> {
    let mut windows: Vec<_> = endpoint_windows(body, now_ms).collect();
    for extra in body
        .get("additional_rate_limits")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let name = ["limit_name", "metered_feature"]
            .iter()
            .find_map(|key| extra.get(*key).and_then(Value::as_str))
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_lowercase);
        let name = name.as_deref().unwrap_or("additional");
        windows.extend(endpoint_windows(extra, now_ms).map(|mut window| {
            window.label.push(' ');
            window.label.push_str(name);
            window
        }));
    }
    reading(
        PROVIDER,
        body.get("plan_type"),
        windows,
        now_ms,
        QuotaSource::UsageEndpoint,
    )
}

/// The `primary_window` / `secondary_window` of one `rate_limit` object.
fn endpoint_windows(body: &Value, now_ms: u64) -> impl Iterator<Item = QuotaWindow> + '_ {
    body.get("rate_limit")
        .into_iter()
        .flat_map(move |rate_limit| {
            SLOTS.into_iter().filter_map(move |(slot, field)| {
                rate_limit.get(field).and_then(|window| {
                    let window_minutes = number(window.get("limit_window_seconds"))
                        .and_then(|seconds| minutes(seconds / 60.0));
                    frame_window(slot, window, window_minutes, now_ms)
                })
            })
        })
}

/// One window object: `used_percent` plus `reset_at` (epoch seconds) or
/// `reset_after_seconds`.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "non-negative and finite, checked before the cast"
)]
fn frame_window(
    slot: &str,
    window: &Value,
    window_minutes: Option<u64>,
    now_ms: u64,
) -> Option<QuotaWindow> {
    number(window.get("used_percent")).and_then(|used| {
        let resets_at_ms = number(window.get("reset_at"))
            .and_then(epoch_ms)
            .or_else(|| {
                number(window.get("reset_after_seconds"))
                    .filter(|seconds| *seconds >= 0.0)
                    .map(|seconds| now_ms + (seconds * 1000.0) as u64)
            });
        slot_window(slot, window_minutes, used, resets_at_ms)
    })
}

fn slot_window(
    slot: &str,
    window_minutes: Option<u64>,
    used: f64,
    resets_at_ms: Option<u64>,
) -> Option<QuotaWindow> {
    permille(used).map(|used_permille| QuotaWindow {
        label: window_minutes.map_or_else(|| slot.to_owned(), window_label),
        window_minutes,
        used_permille,
        resets_at_ms,
    })
}
