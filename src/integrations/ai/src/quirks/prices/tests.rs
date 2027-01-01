use serde_json::json;

use crate::models::{apply_service_tier_pricing, calculate_cost};
use crate::quirks::{QuirksError, Rulebook};
use crate::types::{Model, Usage, UsageCost};

fn priced_model(provider: &str, api: &str, id: &str) -> serde_json::Result<Model> {
  serde_json::from_value(json!({
    "id": id, "name": id, "provider": provider, "api": api,
    "baseUrl": "https://example.invalid", "reasoning": false, "input": ["text"],
    "contextWindow": 2_000_000, "maxTokens": 16_384,
    "cost": {
      "input": 2, "output": 8, "cacheRead": 1, "cacheWrite": 3,
      "tiers": [
        { "inputTokensAbove": 1_000_000, "input": 8, "output": 32, "cacheRead": 4, "cacheWrite": 12 },
        { "inputTokensAbove": 500_000, "input": 4, "output": 16, "cacheRead": 2, "cacheWrite": 6 }
      ]
    }
  }))
}

#[test]
fn tier_prices_apply_only_on_the_selling_backend() -> serde_json::Result<()> {
  for (provider, api, id, flex, priority, fast) in [
    ("openai", "openai-responses", "gpt-5.5", 0.5, 2.5, 2.5),
    ("openai", "openai-completions", "gpt-5.5", 0.5, 2.5, 2.5),
    ("openai", "openai-completions", "gpt-5.4", 0.5, 2.0, 2.0),
    (
      "openai-codex",
      "openai-codex-responses",
      "gpt-5.5",
      0.5,
      2.5,
      1.0,
    ),
    ("openai", "openai-codex-responses", "gpt-5.5", 1.0, 1.0, 1.0),
    ("my-gateway", "openai-completions", "gpt-5.5", 1.0, 1.0, 1.0),
    ("my-gateway", "openai-responses", "gpt-5.5", 1.0, 1.0, 1.0),
  ] {
    let model = priced_model(provider, api, id)?;
    for (tier, factor) in [
      ("flex", flex),
      ("priority", priority),
      ("fast", fast),
      ("default", 1.0),
      ("auto", 1.0),
      ("scale", 1.0),
      ("unknown", 1.0),
    ] {
      let mut usage = Usage {
        cost: UsageCost {
          input: 2.0,
          output: 8.0,
          cache_read: 1.0,
          cache_write: 3.0,
          total: 14.0,
        },
        ..Usage::default()
      };
      apply_service_tier_pricing(&model, &mut usage, tier);
      assert_eq!(
        usage.cost,
        UsageCost {
          input: 2.0 * factor,
          output: 8.0 * factor,
          cache_read: factor,
          cache_write: 3.0 * factor,
          total: 14.0 * factor,
        },
        "{provider} {api} {id} {tier}"
      );
    }
  }
  Ok(())
}

#[test]
fn long_writes_use_the_selected_input_tier_only_for_claude() -> serde_json::Result<()> {
  for (provider, api, id, mixed) in [
    ("anthropic", "anthropic-messages", "claude-sonnet-4-5", 7.0),
    (
      "amazon-bedrock",
      "bedrock-converse-stream",
      "us.anthropic.claude-opus-4-6-v1",
      7.0,
    ),
    (
      "amazon-bedrock",
      "bedrock-converse-stream",
      "amazon.nova-pro-v1:0",
      6.0,
    ),
    ("my-gateway", "anthropic-messages", "unknown", 6.0),
  ] {
    let model = priced_model(provider, api, id)?;
    for (cache_write_1h, expected) in [(None, 6.0), (Some(0), 6.0), (Some(500_000), mixed)] {
      for (cache_read, scale, read_cost) in [(0, 1.0, 0.0), (1, 2.0, 0.000_004)] {
        let mut usage = Usage {
          cache_read,
          cache_write: 1_000_000,
          cache_write_1h,
          ..Usage::default()
        };
        assert_eq!(
          calculate_cost(&model, &mut usage),
          UsageCost {
            input: 0.0,
            output: 0.0,
            cache_read: read_cost,
            cache_write: expected * scale,
            total: read_cost + expected * scale,
          },
          "{id} {cache_read}"
        );
      }
    }
  }
  Ok(())
}

fn rulebook_with(section: &str) -> Result<Rulebook, Vec<QuirksError>> {
  Rulebook::from_json(&format!(
    r#"{{ "families": [], "hosts": [], "rules": [], {section} }}"#
  ))
}

#[test]
fn a_price_table_that_is_not_one_price_per_key_does_not_load() {
  let errors: Vec<String> = [
        r#""service_tier_prices": [
            { "provider": "openai", "api": "openai-responses", "tiers": ["flex"], "multiplier": 0.5 },
            { "provider": "openai", "api": "openai-responses", "tiers": ["priority", "flex"], "multiplier": 2.0 }
        ]"#,
        r#""service_tier_prices": [
            { "provider": "openai", "api": "openai-responses", "tiers": ["flex"], "multiplier": -0.5 }
        ]"#,
        r#""cache_write_1h_prices": [{ "match": [{ "number": { "after": ["claude-"], "at_least": 0 } }], "input_multiplier": 2.0 }]"#,
        r#""cache_write_1h_prices": [{ "match": [{ "contains": ["claude"] }], "input_multiplier": -2.0 }]"#,
    ]
    .into_iter()
    .map(|section| match rulebook_with(section) {
        Ok(_) => "loads".to_owned(),
        Err(errors) => errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; "),
    })
    .collect();
  assert_eq!(
    errors,
    [
      "the rulebook is not valid: service_tier_prices: two rows price tier `flex` of \
             openai/openai-responses (model None) at line 4 column 11",
      "the rulebook is not valid: service_tier_prices: the multiplier -0.5 of \
             openai/openai-responses is not a price at line 3 column 11",
      "the rulebook is not valid: cache_write_1h_prices: row 0: a `number` rule needs \
             `at_least` from 1 to 9, not 0 at line 1 column 166",
      "the rulebook is not valid: cache_write_1h_prices: the multiplier -2 of row 0 \
             is not a price at line 1 column 140",
    ]
  );
}
