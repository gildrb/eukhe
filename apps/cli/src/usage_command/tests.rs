use eukhe_ai::quota::{PlanQuota, QuotaError, QuotaSource, QuotaWindow};
use serde_json::json;

use super::{render_json, Answer};

const NOW: u64 = 1_785_000_000_000;
const HOUR: u64 = 3_600_000;

fn window(label: &str, minutes: Option<u64>, permille: u32, resets: Option<u64>) -> QuotaWindow {
  QuotaWindow {
    label: label.to_owned(),
    window_minutes: minutes,
    used_permille: permille,
    resets_at_ms: resets,
  }
}

fn answers() -> Vec<(String, Answer)> {
  vec![
    (
      "anthropic".to_owned(),
      Answer::Quota(PlanQuota {
        provider: "anthropic".to_owned(),
        plan: None,
        windows: vec![
          window("5h", Some(300), 370, Some(NOW + 2 * HOUR + 15 * 60_000)),
          window("7d", Some(10_080), 640, Some(NOW + 51 * HOUR)),
          window("7d opus", Some(10_080), 815, None),
        ],
        read_at_ms: NOW,
        source: QuotaSource::UsageEndpoint,
      }),
    ),
    (
      "github-copilot".to_owned(),
      Answer::Quota(PlanQuota {
        provider: "github-copilot".to_owned(),
        plan: Some("individual_pro".to_owned()),
        windows: vec![window("month premium", None, 820, Some(NOW + 240 * HOUR))],
        read_at_ms: NOW,
        source: QuotaSource::UsageEndpoint,
      }),
    ),
    ("openai".to_owned(), Answer::ApiKey),
    ("xai".to_owned(), Answer::NoQuota),
    (
      "openai-codex".to_owned(),
      Answer::Failed(QuotaError::Status { status: 401 }),
    ),
  ]
}

#[test]
fn json_carries_each_reading_with_utc_resets_or_why_there_is_none() {
  let printed: serde_json::Value =
    serde_json::from_str(&render_json(&answers()[2..])).expect("json");
  assert_eq!(
    printed,
    json!({ "providers": [
            { "provider": "openai", "quota": null, "credential": "api_key" },
            { "provider": "xai", "quota": null },
            { "provider": "openai-codex", "quota": null, "error": "usage endpoint answered HTTP 401" },
        ] })
  );
  let printed: serde_json::Value =
    serde_json::from_str(&render_json(&answers()[..1])).expect("json");
  assert_eq!(
    printed,
    json!({ "providers": [
            { "provider": "anthropic", "quota": {
                "provider": "anthropic",
                "windows": [
                    { "label": "5h", "windowMinutes": 300, "usedPermille": 370,
                      "resetsAtMs": NOW + 8_100_000, "resetsAt": "2026-07-25T19:35:00.000Z" },
                    { "label": "7d", "windowMinutes": 10_080, "usedPermille": 640,
                      "resetsAtMs": NOW + 51 * HOUR, "resetsAt": "2026-07-27T20:20:00.000Z" },
                    { "label": "7d opus", "windowMinutes": 10_080, "usedPermille": 815 },
                ],
                "readAtMs": NOW,
                "source": "usage_endpoint",
            } },
        ] })
  );
}
