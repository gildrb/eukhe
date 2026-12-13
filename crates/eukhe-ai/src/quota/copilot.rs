//! GitHub Copilot plan quota: the quota snapshots of
//! `api.<domain>/copilot_internal/user`, read with the login's GitHub token
//! on the host its Copilot token exchange already uses.

use serde_json::Value;

use super::parse::{iso_ms, number, permille, reading};
use super::{PlanCredential, PlanQuota, QuotaSource, QuotaWindow, UsageEndpoint};
use crate::auth::oauth::github_copilot::{copilot_request, normalize_domain};
use crate::auth::oauth::http::FetchRequest;

pub(super) const PROVIDER: &str = "github-copilot";

/// The metered snapshots: field, window label.
const SNAPSHOTS: [(&str, &str); 3] = [
    ("premium_interactions", "month premium"),
    ("chat", "month chat"),
    ("completions", "month completions"),
];

/// The plan usage endpoint on the login's GitHub host.
pub(super) fn endpoint(credential: &PlanCredential<'_>) -> UsageEndpoint {
    let github_token = credential.refresh.unwrap_or(credential.access);
    let domain = credential
        .enterprise_url
        .and_then(normalize_domain)
        .unwrap_or_else(|| "github.com".to_owned());
    let request = copilot_request(
        FetchRequest::get(format!("https://api.{domain}/copilot_internal/user"))
            .header("Accept", "application/json")
            .header("Authorization", format!("Bearer {github_token}")),
    );
    UsageEndpoint {
        request,
        parse: parse_usage,
    }
}

/// The endpoint's body as a reading; `None` when every snapshot is
/// unlimited or missing.
pub(super) fn parse_usage(body: &Value, now_ms: u64) -> Option<PlanQuota> {
    let resets_at_ms = iso_ms(body.get("quota_reset_date"));
    let snapshots = body.get("quota_snapshots")?;
    let windows: Vec<QuotaWindow> = SNAPSHOTS
        .iter()
        .filter_map(|(field, label)| {
            let snapshot = snapshots.get(*field)?;
            if snapshot.get("unlimited").and_then(Value::as_bool) != Some(false) {
                return None;
            }
            let entitlement = number(snapshot.get("entitlement")).filter(|e| *e > 0.0)?;
            let remaining = number(snapshot.get("remaining"))?;
            Some(QuotaWindow {
                label: (*label).to_owned(),
                window_minutes: None,
                used_permille: permille((entitlement - remaining) / entitlement * 100.0)?,
                resets_at_ms,
            })
        })
        .collect();
    reading(
        PROVIDER,
        body.get("copilot_plan"),
        windows,
        now_ms,
        QuotaSource::UsageEndpoint,
    )
}
