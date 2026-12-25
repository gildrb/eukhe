use super::*;
use crate::transports;
use serde_json::json;

fn asset(models: impl AsRef<[serde_json::Value]>) -> String {
  serde_json::to_string_pretty(&json!({"schemaVersion": 1, "models": models.as_ref()})).unwrap()
}

fn entry(id: &str, provider: &str) -> serde_json::Value {
  let compiled = transports::compiled_models();
  let template = compiled
    .iter()
    .find(|m| m.provider == provider)
    .expect("compiled provider");
  json!({
      "id": id,
      "name": id,
      "api": template.api,
      "provider": template.provider,
      "baseUrl": template.base_url,
      "reasoning": false,
      "input": ["text"],
      "cost": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0},
      "contextWindow": 128_000,
      "maxTokens": 4_096,
  })
}

#[test]
fn loads_and_pins_only_the_asset_entries() {
  let asset = asset(vec![entry("m1", "anthropic"), entry("m2", "openai")]);
  let models = load_bundled_models(&asset, &PinnedTemplates::from_compiled()).expect("loaded");
  let keys: Vec<(&str, &str)> = models
    .iter()
    .map(|model| (model.provider.as_str(), model.id.as_ref()))
    .collect();
  assert_eq!(keys, [("anthropic", "m1"), ("openai", "m2")]);
}

#[test]
fn damaged_asset_reports_its_defect() {
  let not_json = "{\"not json";
  let json_error = serde_json::from_str::<serde_json::Value>(not_json).unwrap_err();
  assert_eq!(
    load_bundled_models(not_json, &PinnedTemplates::from_compiled())
      .unwrap_err()
      .to_string(),
    BundledModelsDefect::InvalidJson(json_error).to_string()
  );
  let damaged = asset(vec![json!({"id": "broken"})]);
  let schema_error = parse_model_catalog(
    &serde_json::from_str(&damaged).unwrap(),
    InvalidEntries::Reject,
  )
  .unwrap_err();
  assert_eq!(
    load_bundled_models(&damaged, &PinnedTemplates::from_compiled())
      .unwrap_err()
      .to_string(),
    BundledModelsDefect::InvalidCatalog(schema_error).to_string()
  );
}

#[test]
fn from_dir_reads_assets() {
  let dir = tempfile::tempdir().unwrap();
  let assets = BundledAssets::from_dir(dir.path());
  assert_eq!(assets.read_models().unwrap(), None);
  assert_eq!(assets.dir(), dir.path());
}
