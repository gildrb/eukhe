use serde_json::json;

use super::*;

#[test]
fn the_report_reads_back_from_its_json() {
  let report = ModelsRefreshReport {
    refreshed_at: "2026-11-14T10:00:00.000Z".to_owned(),
    providers: vec![
      ProviderRefresh {
        provider: "openai-codex".to_owned(),
        outcome: RefreshOutcome::Refreshed {
          added: vec![AddedModel {
            id: "gpt-6.2".to_owned(),
            name: "GPT-6.2".to_owned(),
          }],
          known: 3,
        },
      },
      ProviderRefresh {
        provider: "xai".to_owned(),
        outcome: RefreshOutcome::Skipped {
          reason: SkipReason::NoListingEndpoint,
        },
      },
    ],
  };
  let value = serde_json::to_value(&report).expect("json");
  assert_eq!(
    (
      value.clone(),
      serde_json::from_value::<ModelsRefreshReport>(value).expect("report")
    ),
    (
      json!({
          "refreshedAt": "2026-11-14T10:00:00.000Z",
          "providers": [
              {
                  "provider": "openai-codex",
                  "status": "refreshed",
                  "added": [{ "id": "gpt-6.2", "name": "GPT-6.2" }],
                  "known": 3
              },
              { "provider": "xai", "status": "skipped", "reason": "no_listing_endpoint" }
          ]
      }),
      report
    )
  );
}
