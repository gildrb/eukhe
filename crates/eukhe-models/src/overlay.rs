use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use eukhe_ai::capabilities::ListedModel;
use eukhe_types::ai::AccountOffer;
use serde::{Deserialize, Serialize};

use crate::Model;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshOverlay {
  pub refreshed_at: String,
  pub providers: BTreeMap<String, Vec<Model>>,
  #[serde(default)]
  pub offered: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProviderListing {
  pub added: Vec<Model>,
  pub known: usize,
  pub offered: BTreeSet<String>,
}

const NON_CHAT_MARKERS: [&str; 14] = [
  "embed",
  "whisper",
  "tts",
  "moderation",
  "transcribe",
  "speech",
  "image",
  "realtime",
  "audio",
  "dall-e",
  "rerank",
  "veo",
  "aqa",
  "search",
];

const OPENAI_CHAT_PREFIXES: [&str; 5] = ["gpt-", "o1", "o3", "o4", "chatgpt"];

fn is_chat_listing(provider: &str, listed: &ListedModel) -> bool {
  let id = listed.id.to_lowercase();
  listed.chat != Some(false)
    && !NON_CHAT_MARKERS.iter().any(|marker| id.contains(marker))
    && (provider != "openai"
      || OPENAI_CHAT_PREFIXES
        .iter()
        .any(|prefix| id.starts_with(prefix)))
}

fn common_prefix(left: &str, right: &str) -> usize {
  left
    .chars()
    .zip(right.chars())
    .take_while(|(a, b)| a == b)
    .count()
}

fn nearest_sibling<'a>(siblings: &[&'a Model], id: &str) -> Option<&'a Model> {
  siblings
    .iter()
    .copied()
    .rev()
    .max_by_key(|sibling| common_prefix(&sibling.id, id))
}

#[must_use]
pub fn model_from_listing(template: &Model, listed: &ListedModel) -> Model {
  let reasoning = listed.reasoning.unwrap_or(template.reasoning);
  let context_window = listed.context_window.unwrap_or(template.context_window);
  Model {
    id: Arc::from(listed.id.as_str()),
    name: Arc::from(listed.name.as_deref().unwrap_or(&listed.id)),
    reasoning,
    thinking_level_map: template
      .thinking_level_map
      .as_ref()
      .filter(|_| reasoning && template.reasoning)
      .cloned(),
    input: listed.input.as_ref().unwrap_or(&template.input).clone(),
    context_window,
    max_tokens: listed
      .max_output_tokens
      .unwrap_or(template.max_tokens)
      .min(context_window),
    max_tokens_explicit: false,
    featured: None,
    api: template.api.clone(),
    provider: template.provider.clone(),
    base_url: template.base_url.clone(),
    cost: template.cost,
    headers: template.headers.clone(),
    compat: template.compat.clone(),
    int: None,
    tps: None,
  }
}

#[must_use]
pub fn provider_listing(
  pinned: &[Model],
  provider: &str,
  listed: &[ListedModel],
) -> Option<ProviderListing> {
  let siblings: Vec<&Model> = pinned
    .iter()
    .filter(|model| model.provider == provider)
    .collect();
  if siblings.is_empty() {
    return None;
  }
  let known_ids: HashSet<&str> = siblings.iter().map(|model| model.id.as_ref()).collect();
  let mut seen: HashSet<&str> = HashSet::new();
  let chat = listed
    .iter()
    .filter(|entry| is_chat_listing(provider, entry))
    .filter(|entry| seen.insert(entry.id.as_str()));
  let added = chat
    .filter(|entry| !known_ids.contains(entry.id.as_str()))
    .filter_map(|entry| {
      nearest_sibling(&siblings, &entry.id).map(|template| model_from_listing(template, entry))
    })
    .collect::<Vec<_>>();
  let known = seen.len() - added.len();
  Some(ProviderListing {
    added,
    known,
    offered: listed.iter().map(|entry| entry.id.clone()).collect(),
  })
}

#[must_use]
pub fn with_provider_listing(
  mut overlay: RefreshOverlay,
  provider: &str,
  listing: Option<ProviderListing>,
  refreshed_at: &str,
) -> RefreshOverlay {
  let (added, offered) =
    listing.map_or_else(Default::default, |listing| (listing.added, listing.offered));
  if added.is_empty() {
    overlay.providers.remove(provider);
  } else {
    overlay.providers.insert(provider.to_owned(), added);
  }
  if offered.is_empty() {
    overlay.offered.remove(provider);
  } else {
    overlay.offered.insert(provider.to_owned(), offered);
  }
  refreshed_at.clone_into(&mut overlay.refreshed_at);
  overlay
}

impl RefreshOverlay {
  #[must_use]
  pub fn account_offer(&self, provider: &str, id: &str) -> AccountOffer {
    match self.offered.get(provider) {
      None => AccountOffer::NotRefreshed,
      Some(ids) if ids.contains(id) => AccountOffer::Offered,
      Some(_) => AccountOffer::NotOffered,
    }
  }
}

#[must_use]
pub fn overlay_models(pinned: &[Model], overlay: &RefreshOverlay) -> Vec<Model> {
  let mut taken: HashSet<(&str, &str)> = pinned
    .iter()
    .map(|model| (model.provider.as_str(), model.id.as_ref()))
    .collect();
  overlay
    .providers
    .values()
    .flatten()
    .filter(|model| taken.insert((model.provider.as_str(), model.id.as_ref())))
    .cloned()
    .collect()
}

#[cfg(test)]
mod tests {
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
}
