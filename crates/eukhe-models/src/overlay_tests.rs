use eukhe_types::pi_ai::Modality;
use serde_json::json;

use super::*;

fn model(provider: &str, id: &str, extra: &serde_json::Value) -> Model {
  let mut value = json!({
      "id": id,
      "name": id,
      "api": "openai-codex-responses",
      "provider": provider,
      "baseUrl": "https://chatgpt.com/backend-api",
      "reasoning": true,
      "input": ["text", "image"],
      "cost": {"input": 5, "output": 30, "cacheRead": 0.5, "cacheWrite": 0},
      "contextWindow": 272_000,
      "maxTokens": 128_000,
      "thinkingLevelMap": {"minimal": "low"},
      "compat": {"supportsOpenAIGrammarTools": true},
  });
  if let (Some(target), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
    target.extend(extra.clone());
  }
  serde_json::from_value(value).expect("a model")
}

fn listed(id: &str) -> ListedModel {
  ListedModel {
    id: id.to_owned(),
    ..ListedModel::default()
  }
}

#[test]
fn a_new_id_is_built_from_its_nearest_sibling_with_the_listing_values() {
  let pinned = vec![
    model("openai-codex", "gpt-5.5", &json!({})),
    model(
      "openai-codex",
      "gpt-6-sol",
      &json!({"contextWindow": 400_000, "name": "GPT-6 Sol"}),
    ),
    model("anthropic", "gpt-6-sol-x", &json!({})),
  ];
  let listing = ListedModel {
    id: "gpt-6-sol-pro".to_owned(),
    name: Some("GPT-6 Sol Pro".to_owned()),
    context_window: Some(100_000),
    max_output_tokens: None,
    reasoning: Some(false),
    input: Some(vec![Modality::Text]),
    chat: Some(true),
  };
  let expected = model(
    "openai-codex",
    "gpt-6-sol-pro",
    &json!({
        "name": "GPT-6 Sol Pro",
        "reasoning": false,
        "input": ["text"],
        "contextWindow": 100_000,
        "maxTokens": 100_000,
    }),
  );
  let expected = Model {
    thinking_level_map: None,
    ..expected
  };
  assert_eq!(
    provider_listing(
      &pinned,
      "openai-codex",
      &[listed("gpt-5.5"), listing, listed("gpt-5.5")]
    ),
    Some(ProviderListing {
      added: vec![expected],
      known: 1,
      offered: BTreeSet::from(["gpt-5.5".to_owned(), "gpt-6-sol-pro".to_owned()]),
    })
  );
}

#[test]
fn a_listing_without_values_takes_the_siblings() {
  let template = model("openai-codex", "gpt-5.5", &json!({}));
  assert_eq!(
    model_from_listing(&template, &listed("gpt-5.5-mini")),
    model("openai-codex", "gpt-5.5-mini", &json!({}),)
  );
}

#[test]
fn non_chat_listings_are_neither_added_nor_known() {
  let pinned = vec![model("openai", "gpt-5", &json!({}))];
  let entries = [
    listed("gpt-5"),
    listed("text-embedding-3-small"),
    listed("gpt-image-1"),
    listed("davinci-002"),
    listed("gpt-6"),
    ListedModel {
      chat: Some(false),
      ..listed("gpt-7")
    },
  ];
  let listing = provider_listing(&pinned, "openai", &entries).expect("a listing");
  assert_eq!(
    (
      listing
        .added
        .iter()
        .map(|model| model.id.as_ref())
        .collect::<Vec<_>>(),
      listing.known
    ),
    (vec!["gpt-6"], 1)
  );
}

#[test]
fn a_provider_without_catalog_models_has_no_listing() {
  assert_eq!(
    provider_listing(&[], "openai-codex", &[listed("gpt-6")]),
    None
  );
}

#[test]
fn the_pinned_catalog_wins_and_the_overlay_adds() {
  let pinned = vec![model("openai-codex", "gpt-5.5", &json!({"name": "Pinned"}))];
  let overlay = RefreshOverlay {
    refreshed_at: "2026-11-14T10:00:00.000Z".to_owned(),
    providers: BTreeMap::from([
      (
        "openai-codex".to_owned(),
        vec![
          model("openai-codex", "gpt-5.5", &json!({"name": "Overlay"})),
          model("openai-codex", "gpt-6.2", &json!({})),
          model("openai-codex", "gpt-6.2", &json!({"name": "Twice"})),
        ],
      ),
      (
        "anthropic".to_owned(),
        vec![model("anthropic", "claude-x", &json!({}))],
      ),
    ]),
    offered: BTreeMap::new(),
  };
  assert_eq!(
    overlay_models(&pinned, &overlay),
    vec![
      model("anthropic", "claude-x", &json!({})),
      model("openai-codex", "gpt-6.2", &json!({})),
    ]
  );
}

#[test]
fn a_provider_listing_replaces_its_models_and_offers_and_none_removes_them() {
  let overlay = RefreshOverlay {
    refreshed_at: "old".to_owned(),
    providers: BTreeMap::from([
      (
        "openai-codex".to_owned(),
        vec![model("openai-codex", "gpt-6.1", &json!({}))],
      ),
      (
        "anthropic".to_owned(),
        vec![model("anthropic", "claude-x", &json!({}))],
      ),
    ]),
    offered: BTreeMap::from([
      (
        "openai-codex".to_owned(),
        BTreeSet::from(["gpt-6.1".to_owned()]),
      ),
      (
        "anthropic".to_owned(),
        BTreeSet::from(["claude-x".to_owned()]),
      ),
    ]),
  };
  let replaced = with_provider_listing(
    overlay,
    "openai-codex",
    Some(ProviderListing {
      added: vec![model("openai-codex", "gpt-6.2", &json!({}))],
      known: 1,
      offered: BTreeSet::from(["gpt-6-luna".to_owned(), "gpt-6.2".to_owned()]),
    }),
    "new",
  );
  let removed = with_provider_listing(replaced.clone(), "anthropic", None, "newer");
  let codex_offered = BTreeSet::from(["gpt-6-luna".to_owned(), "gpt-6.2".to_owned()]);
  assert_eq!(
    (replaced, removed),
    (
      RefreshOverlay {
        refreshed_at: "new".to_owned(),
        providers: BTreeMap::from([
          (
            "openai-codex".to_owned(),
            vec![model("openai-codex", "gpt-6.2", &json!({}))],
          ),
          (
            "anthropic".to_owned(),
            vec![model("anthropic", "claude-x", &json!({}))],
          ),
        ]),
        offered: BTreeMap::from([
          ("openai-codex".to_owned(), codex_offered.clone()),
          (
            "anthropic".to_owned(),
            BTreeSet::from(["claude-x".to_owned()]),
          ),
        ]),
      },
      RefreshOverlay {
        refreshed_at: "newer".to_owned(),
        providers: BTreeMap::from([(
          "openai-codex".to_owned(),
          vec![model("openai-codex", "gpt-6.2", &json!({}))],
        )]),
        offered: BTreeMap::from([("openai-codex".to_owned(), codex_offered)]),
      },
    )
  );
}

#[test]
fn an_empty_listing_is_distinct_from_no_refresh() {
  let pinned = [model("openai-codex", "gpt-6.3-astra", &json!({}))];
  let provider = "openai-codex";
  let overlay = with_provider_listing(
    RefreshOverlay::default(),
    provider,
    provider_listing(&pinned, provider, &[]),
    "now",
  );
  assert_eq!(
    overlay.account_offer(provider, "gpt-6.3-astra"),
    AccountOffer::NotOffered
  );
}

#[test]
fn a_model_missing_from_its_providers_listing_is_not_offered() {
  let overlay: RefreshOverlay = serde_json::from_value(json!({
      "refreshedAt": "2026-11-14T10:00:00.000Z",
      "providers": {},
      "offered": { "openai-codex": ["gpt-6-luna"] },
  }))
  .expect("an overlay");
  let written_before_offers: RefreshOverlay = serde_json::from_value(json!({
      "refreshedAt": "2026-11-14T10:00:00.000Z",
      "providers": {},
  }))
  .expect("an overlay");
  assert_eq!(
    [
      overlay.account_offer("openai-codex", "gpt-6-luna"),
      overlay.account_offer("openai-codex", "gpt-6-sol"),
      overlay.account_offer("anthropic", "claude-haiku-5-5"),
      written_before_offers.account_offer("openai-codex", "gpt-6-sol"),
    ],
    [
      AccountOffer::Offered,
      AccountOffer::NotOffered,
      AccountOffer::NotRefreshed,
      AccountOffer::NotRefreshed,
    ]
  );
}
