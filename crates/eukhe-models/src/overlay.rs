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
  let (added, offered) = listing.map_or_else(Default::default, |listing| {
    (listing.added, Some(listing.offered))
  });
  if added.is_empty() {
    overlay.providers.remove(provider);
  } else {
    overlay.providers.insert(provider.to_owned(), added);
  }
  if let Some(ids) = offered {
    overlay.offered.insert(provider.to_owned(), ids);
  } else {
    overlay.offered.remove(provider);
  }
  refreshed_at.clone_into(&mut overlay.refreshed_at);
  overlay
}

impl RefreshOverlay {
  #[must_use]
  pub fn account_offer(&self, provider: &str, id: &str) -> AccountOffer {
    self
      .offered
      .get(provider)
      .map_or(AccountOffer::NotRefreshed, |ids| {
        if ids.contains(id) {
          AccountOffer::Offered
        } else {
          AccountOffer::NotOffered
        }
      })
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
#[path = "overlay_tests.rs"]
mod tests;
