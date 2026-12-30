use eukhe_types::ai::AccountOffer;
use serde_json::{json, Value};

use crate::worker::{CommandResult, Worker};

impl Worker {
  pub(crate) fn handle_get_model_catalog(&self) -> CommandResult {
    self.ready_session()?;
    Ok(Some(catalog_snapshot(&self.config.agent_dir)))
  }
}

pub(crate) fn catalog_snapshot(agent_dir: &std::path::Path) -> Value {
  let registry = eukhe_core::providers::models::ModelRegistry::create(
    eukhe_core::providers::auth::AuthStorage::create(agent_dir),
    agent_dir.join("models.json"),
  );
  let mut available = registry.get_available();
  available.sort_unstable_by_key(|model| &model.provider);
  available.dedup_by(|a, b| a.provider == b.provider);
  let providers = available
    .into_iter()
    .map(|model| Value::String(model.provider.clone()))
    .collect();
  let overlay = eukhe_core::providers::models::refresh::load_overlay(agent_dir);
  catalog_payload(&registry, providers, |provider, id| {
    overlay.account_offer(provider, id)
  })
}

fn catalog_payload(
  registry: &eukhe_core::providers::models::ModelRegistry,
  providers: Vec<Value>,
  offer: impl Fn(&str, &str) -> AccountOffer,
) -> Value {
  let mut entries: Vec<&eukhe_types::ai::Model> = registry.get_all().collect();
  entries.sort_by(|a, b| (&a.provider, &a.id).cmp(&(&b.provider, &b.id)));
  let models: Vec<Value> = entries
    .into_iter()
    .map(|model| {
      let mut value = serde_json::to_value(model).unwrap_or(Value::Null);
      if let Value::Object(object) = &mut value {
        object.insert(
          "thinkingLevels".to_owned(),
          json!(eukhe_ai::models::registry_thinking_levels(model)),
        );
        object.insert(
          "serviceTiers".to_owned(),
          json!(eukhe_ai::quirks::service_tiers(model.into())),
        );
        let account = offer(&model.provider, &model.id);
        if !account.is_not_refreshed() {
          object.insert("account".to_owned(), json!(account));
        }
      }
      value
    })
    .collect();
  Value::Object(serde_json::Map::from_iter([
    ("models".to_owned(), Value::Array(models)),
    ("configuredProviders".to_owned(), Value::Array(providers)),
    ("modelsJsonErrors".to_owned(), json!(registry.diagnostics())),
  ]))
}

#[cfg(test)]
mod tests;
